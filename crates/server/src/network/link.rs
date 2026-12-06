//! Frames over one TLS connection, read and written by a single thread.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::ops::DerefMut;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::{ConnectionCommon, SideData};
use vivac_team_core::transport::{CloseReason, Frame, Header, Sender as Side, HEADER_BYTES};

/// What a wait produced.
pub(super) enum Wait {
    Frame(Frame),
    /// Another thread signalled this one.
    Signal,
    Elapsed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Broken {
    /// The peer broke the profile; the caller answers with Close 1.
    Violation,
    /// The connection is gone or unusable; nothing more can be said on it.
    Lost,
}

enum Ready {
    Socket,
    Signal,
    Elapsed,
}

pub(super) struct Link<C> {
    tls: C,
    socket: TcpStream,
    signal: Option<UnixStream>,
    abort: Option<Arc<AtomicBool>>,
    plain: Vec<u8>,
    peer: Side,
    ended: bool,
}

impl<C, D> Link<C>
where
    C: DerefMut<Target = ConnectionCommon<D>>,
    D: SideData,
{
    pub(super) fn new(tls: C, socket: TcpStream, peer: Side, signal: Option<UnixStream>) -> Self {
        Self {
            tls,
            socket,
            signal,
            abort: None,
            plain: Vec::new(),
            peer,
            ended: false,
        }
    }

    /// A handshake that is still running gives up once this flag is raised
    /// and the link is signalled.
    pub(super) fn abort_on(&mut self, flag: Arc<AtomicBool>) {
        self.abort = Some(flag);
    }

    pub(super) fn tls(&self) -> &ConnectionCommon<D> {
        &self.tls
    }

    pub(super) fn handshake(&mut self, deadline: Instant) -> Result<(), Broken> {
        loop {
            self.flush()?;
            if !self.tls.is_handshaking() {
                return Ok(());
            }
            match self.wait(Some(deadline))? {
                Ready::Socket => self.receive()?,
                Ready::Signal => {
                    if self
                        .abort
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::SeqCst))
                    {
                        return Err(Broken::Lost);
                    }
                }
                Ready::Elapsed => return Err(Broken::Lost),
            }
        }
    }

    pub(super) fn send(&mut self, frame: &Frame) -> Result<(), Broken> {
        let bytes = frame.encode().map_err(|_| Broken::Violation)?;
        self.tls
            .writer()
            .write_all(&bytes)
            .map_err(|_| Broken::Lost)?;
        self.flush()
    }

    /// Bytes that are not necessarily a valid frame, for tests that break the
    /// profile on purpose.
    #[cfg(test)]
    pub(super) fn send_raw(&mut self, bytes: &[u8]) -> Result<(), Broken> {
        self.tls
            .writer()
            .write_all(bytes)
            .map_err(|_| Broken::Lost)?;
        self.flush()
    }

    pub(super) fn next(&mut self, deadline: Option<Instant>) -> Result<Wait, Broken> {
        loop {
            self.drain()?;
            if let Some(frame) = self.parse()? {
                return Ok(Wait::Frame(frame));
            }
            if self.ended {
                return Err(Broken::Lost);
            }
            match self.wait(deadline)? {
                Ready::Socket => self.receive()?,
                Ready::Signal => return Ok(Wait::Signal),
                Ready::Elapsed => return Ok(Wait::Elapsed),
            }
        }
    }

    /// Sends Close, then `close_notify`, and gives the peer a moment to read
    /// both before the socket goes away.
    pub(super) fn close(&mut self, reason: CloseReason) {
        let _ = self.send(&Frame::Close(reason));
        self.finish();
    }

    /// `close_notify` without a frame.
    pub(super) fn finish(&mut self) {
        self.tls.send_close_notify();
        let _ = self.flush();
        let _ = self.socket.shutdown(Shutdown::Write);
        // Unread bytes at close would reset the connection and could drop
        // the `Close` that is still in flight, so read a little and drop it.
        let _ = self
            .socket
            .set_read_timeout(Some(Duration::from_millis(100)));
        let until = Instant::now() + Duration::from_secs(1);
        let mut sink = [0_u8; 4096];
        let mut total = 0;
        while Instant::now() < until && total < 65_536 {
            match self.socket.read(&mut sink) {
                Ok(0) | Err(_) => break,
                Ok(count) => total += count,
            }
        }
    }

    fn flush(&mut self) -> Result<(), Broken> {
        while self.tls.wants_write() {
            match self.tls.write_tls(&mut self.socket) {
                Ok(0) | Err(_) => return Err(Broken::Lost),
                Ok(_) => {}
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<(), Broken> {
        match self.tls.read_tls(&mut self.socket) {
            Ok(0) => return Err(Broken::Lost),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(()),
            Err(_) => return Err(Broken::Lost),
        }
        if self.tls.process_new_packets().is_err() {
            // The error it queued is worth sending; nothing else is.
            let _ = self.flush();
            return Err(Broken::Lost);
        }
        self.flush()
    }

    fn drain(&mut self) -> Result<(), Broken> {
        let mut buffer = [0_u8; 4096];
        loop {
            match self.tls.reader().read(&mut buffer) {
                Ok(0) => {
                    self.ended = true;
                    return Ok(());
                }
                Ok(count) => self.plain.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(_) => return Err(Broken::Lost),
            }
        }
    }

    fn parse(&mut self) -> Result<Option<Frame>, Broken> {
        let Some(head) = self.plain.get(..HEADER_BYTES) else {
            return Ok(None);
        };
        let header =
            Header::parse([head[0], head[1], head[2], head[3]]).map_err(|_| Broken::Violation)?;
        let total = HEADER_BYTES + usize::from(header.length);
        let Some(payload) = self.plain.get(HEADER_BYTES..total) else {
            return Ok(None);
        };
        let frame = Frame::from_payload(header, payload).map_err(|_| Broken::Violation)?;
        self.plain.drain(..total);
        let sender = frame.kind().sender();
        if sender != Side::Either && sender != self.peer {
            return Err(Broken::Violation);
        }
        Ok(Some(frame))
    }

    fn wait(&mut self, deadline: Option<Instant>) -> Result<Ready, Broken> {
        let mut fds = [
            libc::pollfd {
                fd: self.socket.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.signal.as_ref().map_or(-1, AsRawFd::as_raw_fd),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            let timeout = deadline.map_or(-1, |at| {
                let left = at.saturating_duration_since(Instant::now());
                let millis = left.as_micros().div_ceil(1000).min(i32::MAX as u128);
                millis as i32
            });
            // SAFETY: `fds` is a live array of exactly two `pollfd` entries.
            let count = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
            if count >= 0 {
                break;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Err(Broken::Lost);
            }
        }
        if fds[1].revents != 0 {
            self.silence();
            return Ok(Ready::Signal);
        }
        if fds[0].revents != 0 {
            return Ok(Ready::Socket);
        }
        Ok(Ready::Elapsed)
    }

    fn silence(&mut self) {
        let Some(mut signal) = self.signal.as_ref() else {
            return;
        };
        let mut sink = [0_u8; 64];
        loop {
            match signal.read(&mut sink) {
                Ok(0) => {
                    // Every writer is gone: nobody can signal this link again.
                    self.signal = None;
                    return;
                }
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }
}
