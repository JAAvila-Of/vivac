//! One connection: handshake, authentication, then the open session.

use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::Instant;

use ed25519_dalek::{Signature, SigningKey, VerifyingKey};
use rustls::{ServerConfig, ServerConnection};
use vivac_team_core::transport::{
    Authenticate, CloseReason, Frame, Pin, Sender as Side, SessionTranscript,
};

use super::link::{Broken, Link, Wait};
use super::owner::{event_channel, Binding, Event, Handle, Lookup, Notify, Opened};
use super::server::Pass;
use super::tls::{ALPN, EXPORTER_LABEL};
use super::Limits;

/// Everything a connection thread shares with the rest of the server.
pub(super) struct Shared {
    pub(super) owner: Handle,
    pub(super) config: Arc<ServerConfig>,
    pub(super) pin: Pin,
    pub(super) limits: Limits,
    pub(super) stopping: Arc<AtomicBool>,
    /// A key nobody holds, so a failed lookup still costs one verification.
    pub(super) fixed: VerifyingKey,
}

pub(super) fn fixed_key() -> VerifyingKey {
    SigningKey::from_bytes(&[0x5a; 32]).verifying_key()
}

struct Leave<'a> {
    owner: &'a Handle,
    id: u64,
}

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.owner.leave(self.id);
    }
}

/// Runs one accepted connection to its end.
pub(super) fn serve(
    shared: &Shared,
    pass: &mut Pass,
    id: u64,
    socket: TcpStream,
    signal: UnixStream,
    signal_for_owner: UnixStream,
) {
    let deadline = Instant::now() + shared.limits.session_within;
    let _ = socket.set_nodelay(true);
    let _ = socket.set_write_timeout(Some(shared.limits.write_within));
    let Ok(tls) = ServerConnection::new(Arc::clone(&shared.config)) else {
        return;
    };
    let mut link = Link::new(tls, socket, Side::Client, Some(signal));
    link.abort_on(Arc::clone(&shared.stopping));
    if link.handshake(deadline).is_err() {
        return;
    }
    if link.tls().alpn_protocol() != Some(ALPN) {
        link.finish();
        return;
    }
    let Some(session) = authenticate(shared, &mut link, deadline) else {
        return;
    };
    pass.promote();
    let (events, receiver) = event_channel();
    let notify = Notify::new(events, signal_for_owner);
    let notice = match shared.owner.open(id, session, notify) {
        Opened::Session(notice) => notice,
        Opened::Refused => return link.close(CloseReason::AuthenticationRefused),
        Opened::Full => return link.close(CloseReason::LimitExceeded),
        Opened::Unavailable => return link.close(CloseReason::ServerUnavailable),
    };
    let _leave = Leave {
        owner: &shared.owner,
        id,
    };
    if Instant::now() >= deadline || link.send(&Frame::Session(notice)).is_err() {
        return link.close(CloseReason::LimitExceeded);
    }
    open_session(shared, id, &mut link, &receiver);
}

/// `Challenge`, then `Authenticate`, then the signature. Every refusal looks
/// the same from outside.
fn authenticate(
    shared: &Shared,
    link: &mut Link<ServerConnection>,
    deadline: Instant,
) -> Option<Binding> {
    let exporter = link
        .tls()
        .export_keying_material([0_u8; 32], EXPORTER_LABEL, Some(&[]))
        .ok()?;
    let mut challenge = [0_u8; 32];
    getrandom::getrandom(&mut challenge).ok()?;
    link.send(&Frame::Challenge(challenge)).ok()?;
    let attempt: Authenticate = loop {
        match link.next(Some(deadline)) {
            Ok(Wait::Frame(Frame::Authenticate(attempt))) => break attempt,
            Ok(Wait::Frame(Frame::Close(_))) | Err(Broken::Lost) => return None,
            Ok(Wait::Frame(_)) | Err(Broken::Violation) => {
                link.close(CloseReason::ProtocolViolation);
                return None;
            }
            Ok(Wait::Signal) => {
                if shared.stopping.load(Ordering::SeqCst) {
                    link.close(CloseReason::ServerUnavailable);
                    return None;
                }
            }
            Ok(Wait::Elapsed) => {
                link.close(CloseReason::LimitExceeded);
                return None;
            }
        }
    };
    let binding = Binding {
        organization: attempt.organization.clone(),
        principal: attempt.principal.clone(),
        device: attempt.device.clone(),
        credential: attempt.credential.clone(),
    };
    let (key, active) = match shared.owner.lookup(&binding) {
        Lookup::Found { key, active } => (key, active),
        Lookup::Absent => (shared.fixed, false),
        Lookup::Unavailable => {
            link.close(CloseReason::ServerUnavailable);
            return None;
        }
    };
    let message = SessionTranscript {
        organization: &attempt.organization,
        principal: &attempt.principal,
        device: &attempt.device,
        credential: &attempt.credential,
        pin: &shared.pin,
        channel_binding: &exporter,
        challenge: &challenge,
    }
    .message();
    let signature = Signature::from_bytes(&attempt.signature);
    let verified = key.verify_strict(&message, &signature).is_ok();
    if !(active && verified) {
        link.close(CloseReason::AuthenticationRefused);
        return None;
    }
    Some(binding)
}

struct Watch {
    last_frame: Instant,
    ping: Option<([u8; 8], Instant)>,
    waiting: bool,
}

fn open_session(
    shared: &Shared,
    id: u64,
    link: &mut Link<ServerConnection>,
    receiver: &std::sync::mpsc::Receiver<Event>,
) {
    let mut watch = Watch {
        last_frame: Instant::now(),
        ping: None,
        waiting: false,
    };
    loop {
        loop {
            match receiver.try_recv() {
                Ok(event) => {
                    if let Err(reason) = deliver(link, &mut watch, event) {
                        if let Some(reason) = reason {
                            link.close(reason);
                        }
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return link.close(CloseReason::LimitExceeded);
                }
            }
        }
        let due = match watch.ping {
            Some((_, by)) => by,
            None => watch.last_frame + shared.limits.ping_after,
        };
        match link.next(Some(due)) {
            Ok(Wait::Signal) => {}
            Ok(Wait::Elapsed) => {
                if watch.ping.is_some() {
                    return link.close(CloseReason::LivenessTimeout);
                }
                let mut bytes = [0_u8; 8];
                if getrandom::getrandom(&mut bytes).is_err()
                    || link.send(&Frame::Ping(bytes)).is_err()
                {
                    return;
                }
                watch.ping = Some((bytes, Instant::now() + shared.limits.pong_within));
            }
            Ok(Wait::Frame(frame)) => {
                watch.last_frame = Instant::now();
                match frame {
                    Frame::Close(_) => return,
                    Frame::Query => shared.owner.query(id),
                    Frame::Submit {
                        kind,
                        request,
                        signature,
                    } => {
                        if watch.waiting {
                            return link.close(CloseReason::ProtocolViolation);
                        }
                        watch.waiting = true;
                        shared.owner.submit(id, kind, request, signature);
                    }
                    Frame::Pong(bytes) => match watch.ping {
                        Some((sent, _)) if sent == bytes => watch.ping = None,
                        _ => return link.close(CloseReason::ProtocolViolation),
                    },
                    _ => return link.close(CloseReason::ProtocolViolation),
                }
            }
            Err(Broken::Violation) => return link.close(CloseReason::ProtocolViolation),
            Err(Broken::Lost) => return,
        }
    }
}

/// Writes one event. `Err(Some(reason))` ends the session with a Close,
/// `Err(None)` ends it because the connection is already lost.
fn deliver(
    link: &mut Link<ServerConnection>,
    watch: &mut Watch,
    event: Event,
) -> Result<(), Option<CloseReason>> {
    let frame = match event {
        Event::Session(notice) => Frame::Session(notice),
        Event::Advanced(notice) => Frame::Advanced(notice),
        Event::Outcome(verdict) => {
            watch.waiting = false;
            Frame::Outcome(verdict)
        }
        Event::Close(reason) => return Err(Some(reason)),
    };
    link.send(&frame).map_err(|_| None)
}
