//! The one thread that owns the authority store.
//!
//! Connections never touch the store. They send commands here and read what
//! comes back from their own event channel, so everything a session sees is in
//! the order this thread produced it.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ed25519_dalek::VerifyingKey;
use vivac_team_core::transport::{
    CloseReason, Notice, Verdict, REQUEST_BOUND_CHANGE, REQUEST_BOUND_REVOCATION,
};

use super::Log;
use crate::durable::{
    Admitted, AuthorityStoreBound, BoundRequest, Checkpoint, Rejected, StoreError,
};
use crate::team_authority::signed::v2::bound::{
    ChangeRequestV3, RevocationRequestV2, SignedChangeV3, SignedRevocationV2,
};
use crate::team_authority::{Admission, CredentialId, DeviceId, OrganizationId, PrincipalId};

const EVENT_CAPACITY: usize = 4096;
const REOPEN_EVERY: Duration = Duration::from_secs(1);

/// What a session is told, in the order the owner decided it.
pub(super) enum Event {
    Session(Notice),
    Outcome(Verdict),
    Advanced(Notice),
    Close(CloseReason),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Binding {
    pub(super) organization: OrganizationId,
    pub(super) principal: PrincipalId,
    pub(super) device: DeviceId,
    pub(super) credential: CredentialId,
}

pub(super) enum Lookup {
    Found { key: VerifyingKey, active: bool },
    Absent,
    Unavailable,
}

pub(super) enum Opened {
    Session(Notice),
    Refused,
    Full,
    Unavailable,
}

/// The owner's way to reach one session: its event channel, and a byte on the pipe
/// its thread waits on.
pub(super) struct Notify {
    events: SyncSender<Event>,
    signal: UnixStream,
}

impl Notify {
    pub(super) fn new(events: SyncSender<Event>, signal: UnixStream) -> Self {
        Self { events, signal }
    }

    fn send(&self, event: Event) -> bool {
        if self.events.try_send(event).is_err() {
            return false;
        }
        // A full pipe already holds a signal the session has not read yet.
        let _ = (&self.signal).write(&[1]);
        true
    }
}

pub(super) fn event_channel() -> (SyncSender<Event>, mpsc::Receiver<Event>) {
    mpsc::sync_channel(EVENT_CAPACITY)
}

enum Command {
    Lookup(Binding, mpsc::Sender<Lookup>),
    Open {
        id: u64,
        binding: Binding,
        notify: Notify,
        reply: mpsc::Sender<Opened>,
    },
    Submit {
        id: u64,
        kind: u8,
        request: Vec<u8>,
        signature: [u8; 64],
    },
    Query(u64),
    Leave(u64),
    Stop,
}

#[derive(Clone)]
pub(super) struct Handle {
    commands: mpsc::Sender<Command>,
}

impl Handle {
    pub(super) fn lookup(&self, binding: &Binding) -> Lookup {
        let (reply, answer) = mpsc::channel();
        if self
            .commands
            .send(Command::Lookup(binding.clone(), reply))
            .is_err()
        {
            return Lookup::Unavailable;
        }
        answer.recv().unwrap_or(Lookup::Unavailable)
    }

    pub(super) fn open(&self, id: u64, binding: Binding, notify: Notify) -> Opened {
        let (reply, answer) = mpsc::channel();
        let command = Command::Open {
            id,
            binding,
            notify,
            reply,
        };
        if self.commands.send(command).is_err() {
            return Opened::Unavailable;
        }
        answer.recv().unwrap_or(Opened::Unavailable)
    }

    pub(super) fn submit(&self, id: u64, kind: u8, request: Vec<u8>, signature: [u8; 64]) {
        let _ = self.commands.send(Command::Submit {
            id,
            kind,
            request,
            signature,
        });
    }

    pub(super) fn query(&self, id: u64) {
        let _ = self.commands.send(Command::Query(id));
    }

    pub(super) fn leave(&self, id: u64) {
        let _ = self.commands.send(Command::Leave(id));
    }

    pub(super) fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }
}

/// Opens the store again from the checkpoint the owner last knew.
pub(super) type Reopen =
    Box<dyn FnMut(Checkpoint) -> Result<AuthorityStoreBound, StoreError> + Send>;

/// Writes the checkpoint the owner has accepted where the next run finds it.
pub(super) type Retain = Box<dyn FnMut(Checkpoint) -> std::io::Result<()> + Send>;

struct Session {
    binding: Binding,
    notify: Notify,
}

struct Owner {
    store: Option<AuthorityStoreBound>,
    reopen: Reopen,
    retain: Retain,
    log: Log,
    /// Requests refused as forks since the process started.
    forks: u64,
    /// An accepted checkpoint that could not be written yet.
    unwritten: Option<Checkpoint>,
    current: Checkpoint,
    sessions: BTreeMap<u64, Session>,
    ceiling: usize,
    stopping: Arc<AtomicBool>,
}

/// Starts the thread that owns the store. The store is opened on that
/// thread, because nothing else may ever hold it.
pub(super) fn spawn(
    mut open: Reopen,
    retain: Retain,
    log: Log,
    expected: Checkpoint,
    ceiling: usize,
    stopping: Arc<AtomicBool>,
) -> Result<(Handle, JoinHandle<()>), StoreError> {
    let (commands, receiver) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    let thread = thread::Builder::new()
        .name("vivac-owner".to_owned())
        .spawn(move || {
            let opened = open(expected).and_then(|store| {
                let current = store.retained_current()?;
                Ok((store, current))
            });
            let (store, current) = match opened {
                Ok(opened) => opened,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            let mut owner = Owner {
                store: Some(store),
                reopen: open,
                retain,
                log,
                forks: 0,
                unwritten: None,
                current,
                sessions: BTreeMap::new(),
                ceiling,
                stopping,
            };
            // The store may be ahead of what an earlier run retained, if that
            // run stopped between the commit and the write: catch up first.
            if (owner.retain)(current).is_err() {
                let _ = ready.send(Err(StoreError::Unavailable));
                return;
            }
            let _ = ready.send(Ok(()));
            owner.run(&receiver);
        })
        .map_err(|_| StoreError::Unavailable)?;
    started.recv().map_err(|_| StoreError::Unavailable)??;
    Ok((Handle { commands }, thread))
}

fn notice(checkpoint: Checkpoint) -> Notice {
    Notice {
        revision: checkpoint.revision,
        digest: checkpoint.digest,
    }
}

/// What a session is shown of a checkpoint in `Session` and `Advanced`. Outcomes
/// always carry the checkpoint itself.
fn shown(checkpoint: Checkpoint) -> Notice {
    #[cfg(feature = "fork-lab")]
    if super::forged_digest::active() {
        return super::forged_digest::forged_notice(notice(checkpoint));
    }
    notice(checkpoint)
}

impl Owner {
    fn run(&mut self, receiver: &mpsc::Receiver<Command>) {
        let mut last_attempt = Instant::now();
        loop {
            let command = if self.store.is_some() {
                match receiver.recv() {
                    Ok(command) => command,
                    Err(_) => return,
                }
            } else {
                match receiver.recv_timeout(REOPEN_EVERY) {
                    Ok(command) => command,
                    Err(RecvTimeoutError::Timeout) => {
                        self.reopen_store();
                        last_attempt = Instant::now();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            if self.store.is_none() && last_attempt.elapsed() >= REOPEN_EVERY {
                self.reopen_store();
                last_attempt = Instant::now();
            }
            match command {
                Command::Lookup(binding, reply) => {
                    let _ = reply.send(self.lookup(&binding));
                }
                Command::Open {
                    id,
                    binding,
                    notify,
                    reply,
                } => {
                    let _ = reply.send(self.open(id, binding, notify));
                }
                Command::Submit {
                    id,
                    kind,
                    request,
                    signature,
                } => self.submit(id, kind, &request, signature),
                Command::Query(id) => self.query(id),
                Command::Leave(id) => {
                    self.sessions.remove(&id);
                }
                Command::Stop => {
                    self.close_all(CloseReason::ServerUnavailable);
                    return;
                }
            }
        }
    }

    fn lookup(&self, binding: &Binding) -> Lookup {
        let Some(store) = self.store.as_ref() else {
            return Lookup::Unavailable;
        };
        match store.binding(
            &binding.organization,
            &binding.principal,
            &binding.device,
            &binding.credential,
        ) {
            Ok(Some(found)) => Lookup::Found {
                key: found.key,
                active: found.active,
            },
            Ok(None) => Lookup::Absent,
            Err(_) => Lookup::Unavailable,
        }
    }

    fn is_active(&self, binding: &Binding) -> Option<bool> {
        match self.lookup(binding) {
            Lookup::Found { active, .. } => Some(active),
            Lookup::Absent => Some(false),
            Lookup::Unavailable => None,
        }
    }

    fn open(&mut self, id: u64, binding: Binding, notify: Notify) -> Opened {
        if self.stopping.load(Ordering::SeqCst) {
            return Opened::Unavailable;
        }
        match self.is_active(&binding) {
            None => return Opened::Unavailable,
            Some(false) => return Opened::Refused,
            Some(true) => {}
        }
        if self.sessions.len() >= self.ceiling {
            return Opened::Full;
        }
        self.sessions.insert(id, Session { binding, notify });
        Opened::Session(shown(self.current))
    }

    fn query(&mut self, id: u64) {
        let event = Event::Session(shown(self.current));
        let up = self.store.is_some();
        self.tell(
            id,
            if up {
                event
            } else {
                Event::Close(CloseReason::ServerUnavailable)
            },
        );
    }

    fn tell(&mut self, id: u64, event: Event) {
        let delivered = self
            .sessions
            .get(&id)
            .is_none_or(|session| session.notify.send(event));
        if !delivered {
            // A session that stopped reading is dropped; its thread sees the
            // channel end after the events already in it.
            self.sessions.remove(&id);
        }
    }

    fn close_all(&mut self, reason: CloseReason) {
        for session in std::mem::take(&mut self.sessions).into_values() {
            session.notify.send(Event::Close(reason));
        }
    }

    fn submit(&mut self, id: u64, kind: u8, request: &[u8], signature: [u8; 64]) {
        let Some(binding) = self
            .sessions
            .get(&id)
            .map(|session| session.binding.clone())
        else {
            return;
        };
        if self.stopping.load(Ordering::SeqCst) || self.store.is_none() {
            self.tell(id, Event::Close(CloseReason::ServerUnavailable));
            self.sessions.remove(&id);
            return;
        }
        if self.unwritten.is_some() {
            self.retain_current();
            if self.unwritten.is_some() {
                let verdict = Verdict::Unavailable(notice(self.current));
                self.tell(id, Event::Outcome(verdict));
                return;
            }
        }
        let Some(request) = decode(kind, request, signature, &binding) else {
            let verdict = Verdict::Refused(notice(self.current));
            self.tell(id, Event::Outcome(verdict));
            return;
        };
        let Some(store) = self.store.as_mut() else {
            return;
        };
        match store.admit_verified(&request) {
            Ok(Admitted {
                outcome,
                checkpoint,
            }) => match outcome.admission {
                Admission::NewlyAdmitted => {
                    self.current = checkpoint;
                    self.retain_current();
                    self.tell(id, Event::Outcome(Verdict::Admitted(notice(checkpoint))));
                    self.advance(id);
                }
                Admission::Historical => {
                    self.tell(id, Event::Outcome(Verdict::ExactRetry(notice(checkpoint))));
                }
            },
            Err(Rejected::Conflict) => {
                let verdict = Verdict::Conflict(notice(self.current));
                self.tell(id, Event::Outcome(verdict));
            }
            Err(Rejected::Fork) => {
                self.forks = self.forks.saturating_add(1);
                let line = format!(
                    "refused a request bound to another history at revision {} (fork refusals since start: {})",
                    self.current.revision, self.forks
                );
                (self.log)(&line);
                let verdict = Verdict::Refused(notice(self.current));
                self.tell(id, Event::Outcome(verdict));
            }
            Err(Rejected::Store(StoreError::Refused)) => {
                let verdict = Verdict::Refused(notice(self.current));
                self.tell(id, Event::Outcome(verdict));
            }
            Err(Rejected::Store(StoreError::Unavailable | StoreError::Unpublished)) => {
                let verdict = Verdict::Unavailable(notice(self.current));
                self.tell(id, Event::Outcome(verdict));
                // A stored head the owner did not write: read everything again.
                if self
                    .store
                    .as_ref()
                    .is_some_and(AuthorityStoreBound::needs_reopen)
                {
                    self.recover();
                }
            }
            Err(Rejected::Store(StoreError::CommitUnknown)) => {
                self.tell(id, Event::Outcome(Verdict::CommitUnknown));
                self.recover();
            }
        }
    }

    fn retain_current(&mut self) {
        self.unwritten = match (self.retain)(self.current) {
            Ok(()) => None,
            Err(_) => Some(self.current),
        };
    }

    /// After a durable admission: sessions whose authority ended are closed
    /// first, and only then do the others learn that the revision moved.
    fn advance(&mut self, author: u64) {
        let ids: Vec<u64> = self.sessions.keys().copied().collect();
        for id in ids {
            let Some(binding) = self
                .sessions
                .get(&id)
                .map(|session| session.binding.clone())
            else {
                continue;
            };
            match self.is_active(&binding) {
                Some(true) => {}
                Some(false) => {
                    self.tell(id, Event::Close(CloseReason::AuthenticationRefused));
                    self.sessions.remove(&id);
                }
                None => {
                    self.tell(id, Event::Close(CloseReason::ServerUnavailable));
                    self.sessions.remove(&id);
                }
            }
        }
        let ids: Vec<u64> = self
            .sessions
            .keys()
            .copied()
            .filter(|id| *id != author)
            .collect();
        for id in ids {
            self.tell(id, Event::Advanced(shown(self.current)));
        }
    }

    /// The commit outcome is unknown: nobody keeps a session until the store
    /// has been read again from the checkpoint that was last known.
    fn recover(&mut self) {
        self.close_all(CloseReason::ServerUnavailable);
        self.store = None;
        self.reopen_store();
    }

    fn reopen_store(&mut self) {
        let Ok(store) = (self.reopen)(self.current) else {
            return;
        };
        let Ok(current) = store.retained_current() else {
            return;
        };
        self.current = current;
        self.store = Some(store);
    }
}

/// Decodes a request under the codec its kind names, and only if it speaks
/// for the session that sent it. Transport version 2 carries kinds 4 and 5;
/// every other kind, the earlier version's included, is not decoded at all.
fn decode(
    kind: u8,
    request: &[u8],
    signature: [u8; 64],
    session: &Binding,
) -> Option<BoundRequest> {
    let (organization, actor, device, credential, signed) = match kind {
        REQUEST_BOUND_CHANGE => {
            let parsed = ChangeRequestV3::parse_canonical(request).ok()?;
            let fields = &parsed.request;
            (
                fields.organization.clone(),
                fields.actor.clone(),
                fields.device.clone(),
                fields.credential.clone(),
                BoundRequest::Change(SignedChangeV3 {
                    request: parsed,
                    signature,
                }),
            )
        }
        REQUEST_BOUND_REVOCATION => {
            let parsed = RevocationRequestV2::parse_canonical(request).ok()?;
            let fields = &parsed.request;
            (
                fields.organization.clone(),
                fields.actor.clone(),
                fields.device.clone(),
                fields.credential.clone(),
                BoundRequest::Revoke(SignedRevocationV2 {
                    request: parsed,
                    signature,
                }),
            )
        }
        _ => return None,
    };
    let speaks = organization == session.organization
        && actor == session.principal
        && device == session.device
        && credential == session.credential;
    speaks.then_some(signed)
}
