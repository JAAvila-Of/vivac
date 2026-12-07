//! The listener, the connection counts and the stop.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::connection::{fixed_key, serve, Shared};
use super::identity::Identity;
use super::owner::{self, Handle, Reopen, Retain};
use super::{Limits, Log};
use crate::durable::Checkpoint;
use crate::failure::Failure;

const STOP_WITHIN: Duration = Duration::from_secs(10);

struct Counts {
    pre_session: usize,
    per_source: HashMap<IpAddr, usize>,
    active: usize,
    signals: HashMap<u64, UnixStream>,
}

/// The pre-session counts and the connections that are still running.
pub(super) struct Gates {
    counts: Mutex<Counts>,
    idle: Condvar,
    pre_session: usize,
    per_source: usize,
}

impl Gates {
    fn new(limits: &Limits) -> Self {
        Self {
            counts: Mutex::new(Counts {
                pre_session: 0,
                per_source: HashMap::new(),
                active: 0,
                signals: HashMap::new(),
            }),
            idle: Condvar::new(),
            pre_session: limits.pre_session,
            per_source: limits.per_source,
        }
    }

    fn admit(self: &Arc<Self>, source: IpAddr, id: u64, signal: UnixStream) -> Option<Pass> {
        let mut counts = self.counts.lock().ok()?;
        let from_source = counts.per_source.get(&source).copied().unwrap_or(0);
        if counts.pre_session >= self.pre_session || from_source >= self.per_source {
            return None;
        }
        counts.pre_session += 1;
        counts.per_source.insert(source, from_source + 1);
        counts.active += 1;
        counts.signals.insert(id, signal);
        Some(Pass {
            gates: Arc::clone(self),
            source,
            id,
            pre_session: true,
        })
    }

    fn signal_all(&self) {
        if let Ok(counts) = self.counts.lock() {
            for signal in counts.signals.values() {
                let _ = io::Write::write(&mut &*signal, &[1]);
            }
        }
    }

    fn wait_idle(&self, within: Duration) {
        let until = Instant::now() + within;
        let Ok(mut counts) = self.counts.lock() else {
            return;
        };
        while counts.active > 0 {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match self.idle.wait_timeout(counts, left) {
                Ok((next, _)) => counts = next,
                Err(_) => return,
            }
        }
    }

    fn release(&self, pass: &Pass) {
        let Ok(mut counts) = self.counts.lock() else {
            return;
        };
        if pass.pre_session {
            counts.pre_session -= 1;
            if let Some(count) = counts.per_source.get_mut(&pass.source) {
                *count -= 1;
                if *count == 0 {
                    counts.per_source.remove(&pass.source);
                }
            }
        }
        counts.signals.remove(&pass.id);
        counts.active -= 1;
        self.idle.notify_all();
    }
}

/// A connection's place in the counts, given back when it ends.
pub(super) struct Pass {
    gates: Arc<Gates>,
    source: IpAddr,
    id: u64,
    pre_session: bool,
}

impl Pass {
    /// Called once the connection reaches Session: it no longer counts
    /// against the pre-session counts.
    pub(super) fn promote(&mut self) {
        if !self.pre_session {
            return;
        }
        let Ok(mut counts) = self.gates.counts.lock() else {
            return;
        };
        counts.pre_session -= 1;
        if let Some(count) = counts.per_source.get_mut(&self.source) {
            *count -= 1;
            if *count == 0 {
                counts.per_source.remove(&self.source);
            }
        }
        self.pre_session = false;
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.gates.release(self);
    }
}

pub(crate) struct Server {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
    gates: Arc<Gates>,
    owner: Handle,
    accept_signal: UnixStream,
    accept: Option<JoinHandle<()>>,
    owner_thread: Option<JoinHandle<()>>,
}

impl Server {
    pub(crate) fn start(
        listener: TcpListener,
        identity: &Identity,
        open: Reopen,
        retain: Retain,
        log: Log,
        expected: Checkpoint,
        limits: Limits,
    ) -> Result<Self, Failure> {
        let fail = |message: &str| Failure(message.to_owned());
        let stopping = Arc::new(AtomicBool::new(false));
        let (owner, owner_thread) = owner::spawn(
            open,
            retain,
            log,
            expected,
            limits.sessions,
            Arc::clone(&stopping),
        )
        .map_err(|_| fail("cannot start the store owner"))?;
        let gates = Arc::new(Gates::new(&limits));
        let shared = Arc::new(Shared {
            owner: owner.clone(),
            config: identity.config()?,
            pin: identity.pin()?,
            limits,
            stopping: Arc::clone(&stopping),
            fixed: fixed_key(),
        });
        let address = listener
            .local_addr()
            .map_err(|_| fail("cannot read the listening address"))?;
        listener
            .set_nonblocking(true)
            .map_err(|_| fail("cannot configure the listener"))?;
        let (accept_signal, accept_receiver) =
            UnixStream::pair().map_err(|_| fail("cannot create the stop signal"))?;
        accept_signal
            .set_nonblocking(true)
            .and_then(|()| accept_receiver.set_nonblocking(true))
            .map_err(|_| fail("cannot create the stop signal"))?;
        let accept = {
            let gates = Arc::clone(&gates);
            thread::Builder::new()
                .name("vivac-accept".to_owned())
                .spawn(move || accept_loop(&listener, &accept_receiver, &shared, &gates))
                .map_err(|_| fail("cannot start the listener thread"))?
        };
        Ok(Self {
            address,
            stopping,
            gates,
            owner,
            accept_signal,
            accept: Some(accept),
            owner_thread: Some(owner_thread),
        })
    }

    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    /// Stops accepting, lets the admission in progress finish, closes every
    /// session with reason 4 and waits for the connection threads.
    pub(crate) fn stop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = io::Write::write(&mut &self.accept_signal, &[1]);
        self.gates.signal_all();
        self.owner.stop();
        if let Some(thread) = self.accept.take() {
            let _ = thread.join();
        }
        if let Some(thread) = self.owner_thread.take() {
            let _ = thread.join();
        }
        self.gates.signal_all();
        self.gates.wait_idle(STOP_WITHIN);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(
    listener: &TcpListener,
    receiver: &UnixStream,
    shared: &Arc<Shared>,
    gates: &Arc<Gates>,
) {
    let next = AtomicU64::new(1);
    while !shared.stopping.load(Ordering::SeqCst) {
        let mut fds = [
            libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: receiver.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: `fds` is a live array of exactly two `pollfd` entries.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        loop {
            let (socket, peer) = match listener.accept() {
                Ok(accepted) => accepted,
                Err(error) => {
                    if error.kind() != io::ErrorKind::WouldBlock {
                        thread::sleep(Duration::from_millis(50));
                    }
                    break;
                }
            };
            let id = next.fetch_add(1, Ordering::Relaxed);
            let Ok((signal, signal_end)) = UnixStream::pair() else {
                continue;
            };
            let Ok(for_owner) = signal.try_clone() else {
                continue;
            };
            if signal.set_nonblocking(true).is_err() || signal_end.set_nonblocking(true).is_err() {
                continue;
            }
            // Over a ceiling the connection goes away before any TLS work.
            let Some(mut pass) = gates.admit(peer.ip().to_canonical(), id, signal) else {
                continue;
            };
            let shared = Arc::clone(shared);
            let _ = thread::Builder::new()
                .name("vivac-connection".to_owned())
                .spawn(move || serve(&shared, &mut pass, id, socket, signal_end, for_owner));
        }
    }
}
