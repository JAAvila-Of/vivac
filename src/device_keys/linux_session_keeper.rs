//! The keeper of a Linux custody session: the main process of the user
//! service `vivac-custody-<credential>-<generation>.service`.
//!
//! Before it reports READY the keeper checks that it is the binary that
//! started the unit, creates the session cgroup, replaces an old session record
//! on kernel evidence or publishes a first one, and binds its control socket.
//! After the client's `Begin` it runs the opening, serves the active session
//! and, on every way out, kills the session cgroup, waits for the kernel to
//! report it empty and only then publishes the opening permit again.
//!
//! The keeper is single-threaded: the spawn owner of the session requires it.

#[path = "linux_session_keeper/active.rs"]
mod active;
#[path = "linux_session_keeper/closing.rs"]
mod closing;
#[path = "linux_session_keeper/opening.rs"]
mod opening;

use crate::linux_admission_storage::PublishError;
use crate::linux_current_admission::{CurrentAdmission, OpeningAuthority};
use crate::linux_endpoint_runtime::{EndpointRuntime, RuntimeRoot};
use crate::linux_ipc::registration::KeeperAdoptedOffer;
use crate::linux_reservation::StoreReservation;
use crate::linux_retained_removal::{
    entry_identity, remove_retained_entry, sync_directory, EntryIdentity,
};
use crate::linux_session_cgroup::{boot_id, SessionCgroup, UnitCgroup};
use crate::linux_session_control::{
    ClientFrame, ControlConnection, ControlListener, KeeperFrame, KeeperOutcome,
};
use crate::linux_session_record::{
    observe_evidence, SessionRecord, SessionRecords, StoredSessionRecord,
};
use crate::linux_spawn::{Receipt, SpawnOwner};
use crate::linux_user_manager::{SessionLimits, SessionUnit};
use std::ffi::{CStr, OsStr, OsString};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What a client waiting for `Opened` after the unlock secret must allow.
pub(crate) const OPENING_AFTER_SECRET_BUDGET: Duration = opening::AFTER_SECRET_BUDGET;

/// The client sends `Begin` within this budget after READY, or the keeper ends.
const BEGIN_TIMEOUT: Duration = Duration::from_secs(10);
/// A connected client sends its one request within this budget.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
/// The unit allows 30 seconds to stop; closing keeps five of them in reserve.
const CLOSE_BUDGET: Duration = Duration::from_secs(25);
const HANGUP: libc::c_short = libc::POLLHUP | libc::POLLERR | libc::POLLNVAL;

fn refused() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> i32 {
    let keeper = match start(arguments) {
        Ok(keeper) => keeper,
        Err(_) => {
            // The journal keeps this line; it carries no detail of the store.
            let _ = io::stderr()
                .lock()
                .write_all(b"Linux custody startup refused.\n");
            return 1;
        }
    };
    match keeper.serve() {
        KeeperOutcome::Closed => 0,
        _ => 1,
    }
}

struct KeeperArguments {
    unit: SessionUnit,
    identity: (u64, u64),
    limits: SessionLimits,
}

/// `<credential> <generation> <dev>:<ino> <idle-seconds> <maximum-seconds>`,
/// each in its one canonical form.
fn parse_arguments(arguments: impl Iterator<Item = OsString>) -> io::Result<KeeperArguments> {
    let values = arguments
        .take(6)
        .map(|value| value.into_string().map_err(|_| refused()))
        .collect::<io::Result<Vec<_>>>()?;
    let [credential, generation, identity, idle, maximum] =
        <[String; 5]>::try_from(values).map_err(|_| refused())?;
    let unit = SessionUnit::from_parts(&credential, &generation).map_err(|_| refused())?;
    let (device, inode) = identity.split_once(':').ok_or_else(refused)?;
    let identity = (canonical_number(device)?, canonical_number(inode)?);
    let limits = SessionLimits::from_values(Some(&idle), Some(&maximum)).map_err(|_| refused())?;
    Ok(KeeperArguments {
        unit,
        identity,
        limits,
    })
}

fn canonical_number(text: &str) -> io::Result<u64> {
    let value = text.parse::<u64>().map_err(|_| refused())?;
    if value.to_string() != text {
        return Err(refused());
    }
    Ok(value)
}

/// Refuses a binary replaced between `open-linux` and the unit start.
fn same_executable(expected: (u64, u64)) -> io::Result<()> {
    let metadata = std::fs::File::open("/proc/self/exe")?.metadata()?;
    if (metadata.dev(), metadata.ino()) != expected {
        return Err(refused());
    }
    Ok(())
}

/// Sends `READY=1` to the service manager's socket: a path, or a name with a
/// leading `@`.
fn notify_ready(socket: &OsStr) -> io::Result<()> {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let address = match socket.as_bytes().split_first() {
        Some((b'@', name)) => SocketAddr::from_abstract_name(name)?,
        Some((b'/', _)) => SocketAddr::from_pathname(Path::new(socket))?,
        _ => return Err(refused()),
    };
    let message = b"READY=1";
    if UnixDatagram::unbound()?.send_to_addr(message, &address)? != message.len() {
        return Err(io::Error::from(io::ErrorKind::WriteZero));
    }
    Ok(())
}

/// Blocks the stop signals and returns a descriptor that reports them.
/// Children start with a reset mask.
fn block_signals() -> io::Result<OwnedFd> {
    let mut set = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
    // SAFETY: sigemptyset initializes the complete signal set.
    if unsafe { libc::sigemptyset(set.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful sigemptyset initialized the complete value.
    let mut set = unsafe { set.assume_init() };
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: set is initialized and every listed signal is valid.
        if unsafe { libc::sigaddset(&mut set, signal) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: the signal set is initialized and no previous mask is requested.
    let code = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    // SAFETY: the initialized mask requests a new owned signal descriptor.
    let raw = unsafe { libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful signalfd returned a fresh exclusively owned descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Reads every pending signal and reports whether a stop was requested.
/// A hangup is consumed and ignored: the keeper has no terminal.
fn stop_requested(signals: &OwnedFd) -> io::Result<bool> {
    let mut stop = false;
    loop {
        // SAFETY: an all-zero siginfo record is a valid buffer.
        let mut information: libc::signalfd_siginfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::signalfd_siginfo>();
        // SAFETY: the record is writable for its whole size.
        let count = unsafe { libc::read(signals.as_raw_fd(), (&raw mut information).cast(), size) };
        if count < 0 {
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => return Ok(stop),
                _ => return Err(error),
            }
        }
        if count as usize != size {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let signal = information.ssi_signo as libc::c_int;
        stop |= signal == libc::SIGTERM || signal == libc::SIGINT;
    }
}

fn poll_timeout(deadline: Instant) -> libc::c_int {
    deadline
        .saturating_duration_since(Instant::now())
        .saturating_add(Duration::from_millis(1))
        .as_millis()
        .min(libc::c_int::MAX as u128) as libc::c_int
}

/// Waits until one of `descriptors` is ready or `deadline` passes.
fn poll_until(descriptors: &mut [libc::pollfd], deadline: Instant) -> io::Result<()> {
    loop {
        if Instant::now() >= deadline {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        for descriptor in descriptors.iter_mut() {
            descriptor.revents = 0;
        }
        // SAFETY: every entry is an initialized pollfd in this writable slice.
        let ready = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                descriptors.len() as libc::nfds_t,
                poll_timeout(deadline),
            )
        };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready > 0 {
            return Ok(());
        }
    }
}

fn watched(fd: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// Waits until `fd` has input or an error condition, never past `deadline`.
fn wait_readable(fd: RawFd, deadline: Instant) -> io::Result<()> {
    poll_until(&mut [watched(fd)], deadline)
}

/// The poll events `fd` reports right now, or zero.
fn ready_now(fd: RawFd) -> io::Result<libc::c_short> {
    let mut descriptor = watched(fd);
    loop {
        // SAFETY: descriptor is one initialized pollfd; zero timeout.
        let ready = unsafe { libc::poll(&mut descriptor, 1, 0) };
        if ready >= 0 {
            return Ok(if ready > 0 { descriptor.revents } else { 0 });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn short_request() -> Instant {
    Instant::now() + REQUEST_TIMEOUT
}

fn request_deadline(limit: Instant) -> Instant {
    short_request().min(limit)
}

/// The unit's runtime directory: exactly the given path, a directory the
/// account owns with mode 0700, opened without following a link.
fn open_runtime_directory(
    given: Option<&OsStr>,
    expected: &Path,
    uid: libc::uid_t,
) -> io::Result<OwnedFd> {
    if given != Some(expected.as_os_str()) {
        return Err(refused());
    }
    let directory: OwnedFd = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(expected)?
        .into();
    let metadata = std::fs::File::from(directory.try_clone()?).metadata()?;
    if !metadata.is_dir() || metadata.mode() & 0o7777 != 0o700 || metadata.uid() != uid {
        return Err(refused());
    }
    Ok(directory)
}

/// Open from the permit when there is one. Without it, only the record of a
/// session the kernel shows gone allows a reopening.
fn opening_authority(lost_record: bool, permit_absent: bool) -> io::Result<OpeningAuthority> {
    match (lost_record, permit_absent) {
        (_, false) => Ok(OpeningAuthority::Permit),
        (true, true) => Ok(OpeningAuthority::Reopened),
        (false, true) => Err(refused()),
    }
}

fn process_ids() -> (u32, u32) {
    // SAFETY: these calls only query this process's credentials.
    unsafe { (libc::geteuid(), libc::getegid()) }
}

/// A stale endpoint is a socket of this account with one link that refuses
/// connections: nobody listens on it any more.
fn stale_endpoint(
    identity: &EntryIdentity,
    ids: (u32, u32),
    connected: io::Result<()>,
) -> io::Result<()> {
    let socket = identity.mode & libc::S_IFMT == libc::S_IFSOCK
        && (identity.uid, identity.gid) == ids
        && identity.links == 1;
    match connected {
        Err(error) if socket && error.raw_os_error() == Some(libc::ECONNREFUSED) => Ok(()),
        _ => Err(refused()),
    }
}

/// How the endpoint name stands after the keeper tried to clear it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Endpoint {
    /// Nothing is left: it was absent or has been removed.
    Gone,
    /// Something else holds the name, a listener or an object that is not this
    /// account's socket. It stays, and it is not this session's.
    Foreign,
    /// A stale socket of this session that could not be removed, or one whose
    /// state could not be read. A later opening would refuse on it.
    Blocked,
}

/// What holds an endpoint name, from the entry's identity and, for this
/// account's own socket only, a connection attempt to it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EndpointHold {
    /// Nothing is there.
    Absent,
    /// A socket of this account that nobody listens on: a leftover.
    Stale,
    /// Something that is not this account's socket, or a socket that is
    /// answered. `live` says whether a process answers on it.
    Occupied { live: bool },
    /// This account's own socket, which could be shown neither stale nor
    /// answered: the connection failed in some other way.
    Unknown,
    /// The entry could not be read.
    Unreadable,
}

/// Decides what holds the name. The connection is made only for a socket of
/// this account with one link, as the entry itself reports it without
/// following anything: a symbolic link, another kind of object or another
/// owner's socket is never connected to, since the connection would reach
/// what the link points at or someone else's service.
fn endpoint_hold(
    identity: &EntryIdentity,
    ids: (u32, u32),
    connect: impl FnOnce() -> io::Result<()>,
) -> EndpointHold {
    let own_socket = identity.mode & libc::S_IFMT == libc::S_IFSOCK
        && (identity.uid, identity.gid) == ids
        && identity.links == 1;
    if !own_socket {
        return EndpointHold::Occupied { live: false };
    }
    match connect() {
        Ok(()) => EndpointHold::Occupied { live: true },
        Err(error) if error.raw_os_error() == Some(libc::ECONNREFUSED) => EndpointHold::Stale,
        // The entry went away between the look and the connection.
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => EndpointHold::Absent,
        Err(_) => EndpointHold::Unknown,
    }
}

/// One nonblocking connection attempt to a socket path with one socket type.
/// A listener whose backlog is full answers `EAGAIN`, which is a listener, so
/// the attempt can never wait on the peer.
fn connect_attempt(path: &Path, kind: libc::c_int) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: an all-zero sockaddr_un is a valid value to fill in.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.len() >= address.sun_path.len() {
        return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (slot, byte) in address.sun_path.iter_mut().zip(bytes) {
        *slot = *byte as libc::c_char;
    }
    // SAFETY: socket takes scalar arguments and returns a new descriptor.
    let raw = unsafe {
        libc::socket(
            libc::AF_UNIX,
            kind | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the successful call returned this descriptor, owned from here.
    let socket = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: connect reads the initialized address for its stated length.
    let connected = unsafe {
        libc::connect(
            socket.as_raw_fd(),
            (&raw const address).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if connected == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::EAGAIN | libc::EINPROGRESS) => Ok(()),
        _ => Err(error),
    }
}

/// Whether something answers on a socket path, without waiting for it. The
/// custody's own endpoint is a packet socket and a fixture may be a
/// stream socket; the kernel names the wrong type before it looks for a
/// listener, so the other type is tried when the first is the wrong one.
fn connect_state(path: &Path) -> io::Result<()> {
    match connect_attempt(path, libc::SOCK_SEQPACKET) {
        // Refused is the answer of a socket of the right type nobody listens
        // on. Any other failure may be the wrong type, so the other is tried.
        Err(error) if error.raw_os_error() != Some(libc::ECONNREFUSED) => {
            connect_attempt(path, libc::SOCK_STREAM)
        }
        other => other,
    }
}

/// Reads what holds the endpoint name, touching nothing.
pub(crate) fn inspect_endpoint(
    directory: &OwnedFd,
    name: &CStr,
) -> (EndpointHold, Option<EntryIdentity>) {
    let Ok(identity) = entry_identity(directory, name) else {
        return (EndpointHold::Unreadable, None);
    };
    let Some(identity) = identity else {
        return (EndpointHold::Absent, None);
    };
    // A plain connection, which does not wait: it says whether something
    // answers on the name, which the endpoint runtime's own connect would not,
    // since it also refuses a peer that is not a custody endpoint.
    let path = format!(
        "/proc/self/fd/{}/{}",
        directory.as_raw_fd(),
        name.to_string_lossy()
    );
    let hold = endpoint_hold(&identity, process_ids(), || connect_state(Path::new(&path)));
    if hold == EndpointHold::Absent {
        return (EndpointHold::Absent, None);
    }
    (hold, Some(identity))
}

/// Whether the permit may be published with the endpoint in this state: a
/// stale socket that is still there would refuse the next opening.
pub(super) fn endpoint_allows_permit(endpoint: Endpoint) -> bool {
    endpoint != Endpoint::Blocked
}

/// Clears the endpoint name of a session whose supervisor did not, and says
/// what is left.
fn clear_endpoint(directory: &OwnedFd, name: &CStr) -> Endpoint {
    match inspect_endpoint(directory, name) {
        (EndpointHold::Absent, _) => Endpoint::Gone,
        (EndpointHold::Occupied { .. }, _) => Endpoint::Foreign,
        (EndpointHold::Stale, Some(identity)) => {
            if remove_retained_entry(directory, name, &identity)
                .and_then(|()| sync_directory(directory))
                .is_ok()
            {
                Endpoint::Gone
            } else {
                Endpoint::Blocked
            }
        }
        // This account's own socket that could not be checked cannot be shown
        // to be a leftover, so it is not removed and no permit invites an
        // opening that it may refuse.
        _ => Endpoint::Blocked,
    }
}

/// Removes the old generation's endpoint socket, if any, after checking that
/// it is stale and still the object that was checked.
fn remove_stale_endpoint(directory: &OwnedFd, name: &CStr) -> io::Result<()> {
    let Some(identity) = entry_identity(directory, name)? else {
        return Ok(());
    };
    let connected = EndpointRuntime::from_named_directory(directory.try_clone()?, name)?
        .connect_once(Instant::now() + REQUEST_TIMEOUT)
        .map(drop);
    stale_endpoint(&identity, process_ids(), connected)?;
    remove_retained_entry(directory, name, &identity)?;
    sync_directory(directory)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn start(arguments: impl Iterator<Item = OsString>) -> io::Result<Keeper> {
    let KeeperArguments {
        unit,
        identity,
        limits,
    } = parse_arguments(arguments)?;
    same_executable(identity)?;
    let signals = block_signals()?;
    let unit_cgroup = UnitCgroup::current(&unit.name())?;
    let session = unit_cgroup.create_session()?;
    let (uid, _) = process_ids();
    let runtime = PathBuf::from(format!("/run/user/{uid}/{}", unit.runtime_name()));
    let runtime_directory = open_runtime_directory(
        std::env::var_os("RUNTIME_DIRECTORY").as_deref(),
        &runtime,
        uid,
    )?;
    let admission = CurrentAdmission::open_fixed_namespace(unit.credential())?;
    // Activation binds the endpoint in `endpoints-v1`; that collection must exist.
    admission.with_endpoint_location(|_, _| Ok(()))?;
    let record = SessionRecord {
        version: 1,
        credential_id: unit.credential().to_owned(),
        generation: unit.generation().to_owned(),
        unit: unit.name(),
        unit_cgroup: unit_cgroup.path().to_owned(),
        unit_cgroup_inode: unit_cgroup.identity().inode,
        session_cgroup_inode: session.identity().inode,
        boot_id: boot_id()?,
        admission_sha256: hex(&admission.admission_digest()?),
    };
    // Replacing an old record, or publishing a first one, happens under the
    // credential reservation: inode numbers are reused, so an identity check
    // alone cannot tell an old record from a new one. Every check comes first.
    let reservation = admission.reserve_package_directory()?;
    let records = SessionRecords::new(&admission);
    let old = records.read()?;
    if let Some(old) = &old {
        // An old record is replaced only on evidence that its session is gone.
        observe_evidence(&old.record)?.ok_or_else(refused)?;
    }
    let authority = opening_authority(old.is_some(), admission.opening_permit_absent()?)?;
    if authority == OpeningAuthority::Permit {
        admission.observe_opening_permit()?;
    }
    let published = match &old {
        Some(old) => {
            // The stale endpoint goes before the record, so a refusal on it
            // leaves the old record, and with it the evidence, in place.
            admission.with_endpoint_location(|name, directory| {
                remove_stale_endpoint(&directory, name)
            })?;
            records.replace(old, &record)
        }
        None => {
            // A leftover socket of an earlier session is cleared here too, so
            // the supervisor can bind. Something else on the name refuses.
            admission.with_endpoint_location(|name, directory| {
                remove_stale_endpoint(&directory, name)
            })?;
            records.publish(&record)
        }
    };
    let stored = published.map_err(|error| match error {
        PublishError::Unpublished(error) | PublishError::PublishedDurabilityUnknown(error) => error,
    })?;
    let ready = ControlListener::bind(&runtime_directory).and_then(|listener| {
        notify_ready(&std::env::var_os("NOTIFY_SOCKET").ok_or_else(refused)?)?;
        Ok(listener)
    });
    let mut keeper = Keeper {
        unit,
        limits,
        session,
        runtime,
        admission,
        record: stored,
        authority,
        reservation: Some(reservation),
        signals,
        listener: None,
    };
    match ready {
        Ok(listener) => {
            keeper.listener = Some(listener);
            Ok(keeper)
        }
        Err(error) => {
            keeper.abandon();
            Err(error)
        }
    }
}

/// What the keeper found at startup and holds for the whole session.
pub(super) struct Keeper {
    unit: SessionUnit,
    limits: SessionLimits,
    session: SessionCgroup,
    runtime: PathBuf,
    admission: CurrentAdmission,
    record: StoredSessionRecord,
    authority: OpeningAuthority,
    /// Held from before the record was published until the supervisor starts.
    reservation: Option<StoreReservation>,
    signals: OwnedFd,
    listener: Option<ControlListener>,
}

/// What the opening has started, kept for closing or for failure.
#[derive(Default)]
pub(super) struct Children {
    owner: Option<SpawnOwner>,
    supervisor: Option<(Receipt, OwnedFd)>,
    verifier: Option<(Receipt, OwnedFd)>,
    runtime: Option<RuntimeRoot>,
    adopted: Option<KeeperAdoptedOffer>,
}

impl Keeper {
    fn serve(mut self) -> KeeperOutcome {
        let Some(client) = self.await_begin() else {
            self.abandon();
            return KeeperOutcome::Refused;
        };
        // The supervisor takes the reservation itself, without waiting.
        self.reservation = None;
        let mut children = Children::default();
        if opening::open(&self, &client, &mut children).is_err() {
            return closing::fail_opening(&self, &mut children, Some(client));
        }
        drop(client);
        let (reason, client) = active::serve(&self, &mut children);
        closing::close_session(reason, client, &self, &mut children)
    }

    /// Ends before `Begin`. Nothing was consumed: a record beside its permit
    /// is removed, while a reopening keeps its record so that the next opening
    /// still finds the evidence once this unit has ended.
    fn abandon(&self) {
        if self.authority == OpeningAuthority::Permit {
            let _ = self.remove_record();
        }
    }

    /// Removes this keeper's record through a fresh admission: a failed
    /// publication leaves the admission that tried it invalid.
    fn remove_record(&self) -> io::Result<()> {
        let admission = CurrentAdmission::open_fixed_namespace(self.unit.credential())?;
        SessionRecords::new(&admission).remove(&self.record)
    }

    fn listener(&self) -> io::Result<&ControlListener> {
        self.listener.as_ref().ok_or_else(refused)
    }

    /// Accepts connections until one sends `Begin`. Any other request is
    /// answered `Refused`; a peer of another account, or one that fails, is
    /// dropped and the keeper keeps waiting.
    fn await_begin(&self) -> Option<ControlConnection> {
        let deadline = Instant::now() + BEGIN_TIMEOUT;
        let listener = self.listener().ok()?;
        loop {
            let mut descriptors = [
                watched(self.signals.as_raw_fd()),
                watched(listener.as_raw_fd()),
            ];
            poll_until(&mut descriptors, deadline).ok()?;
            if descriptors[0].revents != 0 && stop_requested(&self.signals).unwrap_or(true) {
                return None;
            }
            if descriptors[1].revents == 0 {
                continue;
            }
            while let Some(connection) = next_connection(listener) {
                match connection.receive_client(request_deadline(deadline)) {
                    Ok(ClientFrame::Begin) => return Some(connection),
                    Ok(_) => refuse_request(&connection, deadline),
                    Err(_) => {}
                }
            }
        }
    }
}

/// The next pending connection of this account. A foreign peer is dropped
/// and the next one taken; any other accept failure ends this round, and the
/// keeper keeps serving.
fn next_connection(listener: &ControlListener) -> Option<ControlConnection> {
    loop {
        match listener.accept() {
            Ok(connection) => return connection,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
            Err(_) => return None,
        }
    }
}

fn refuse_request(connection: &ControlConnection, deadline: Instant) {
    let _ = connection.send_keeper(
        KeeperFrame::Outcome(KeeperOutcome::Refused),
        request_deadline(deadline),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linux_retained_removal::EntryIdentity;
    use std::ffi::CString;
    use std::os::unix::net::UnixDatagram;
    use std::path::PathBuf;

    const CREDENTIAL: &str = "00000000000000000000000001";
    const GENERATION: &str = "00000000000000000000000002";

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let serial = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "vivac-keeper-{label}-{}-{serial}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn arguments(values: &[&str]) -> impl Iterator<Item = OsString> {
        values
            .iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn keeper_arguments_accept_only_canonical_values() {
        let parsed =
            parse_arguments(arguments(&[CREDENTIAL, GENERATION, "7:42", "43200", "60"])).unwrap();
        assert_eq!(parsed.unit.credential(), CREDENTIAL);
        assert_eq!(parsed.unit.generation(), GENERATION);
        assert_eq!(parsed.identity, (7, 42));
        assert_eq!(parsed.limits.idle, Duration::from_secs(43_200));
        assert_eq!(parsed.limits.maximum, Duration::from_secs(60));
        for values in [
            &[][..],
            &[CREDENTIAL, GENERATION, "7:42", "43200"][..],
            &[CREDENTIAL, GENERATION, "7:42", "43200", "604800", "x"][..],
            &[CREDENTIAL, "notanid", "7:42", "43200", "604800"][..],
            &[CREDENTIAL, GENERATION, "7", "43200", "604800"][..],
            &[CREDENTIAL, GENERATION, "07:42", "43200", "604800"][..],
            &[CREDENTIAL, GENERATION, "7:42:1", "43200", "604800"][..],
            &[CREDENTIAL, GENERATION, "7:+42", "43200", "604800"][..],
            &[CREDENTIAL, GENERATION, "7:42", "43201", "604800"][..],
            &[CREDENTIAL, GENERATION, "7:42", "43200", "604801"][..],
            &[CREDENTIAL, GENERATION, "7:42", "59", "604800"][..],
            &[CREDENTIAL, GENERATION, "7:42", "0600", "604800"][..],
        ] {
            assert!(parse_arguments(arguments(values)).is_err(), "{values:?}");
        }
    }

    #[test]
    fn keeper_refuses_a_different_executable_identity() {
        assert!(same_executable((0, 0)).is_err());
        let metadata = std::fs::File::open("/proc/self/exe")
            .unwrap()
            .metadata()
            .unwrap();
        use std::os::unix::fs::MetadataExt;
        same_executable((metadata.dev(), metadata.ino())).unwrap();
    }

    #[test]
    fn readiness_reaches_a_path_notification_socket() {
        let scratch = Scratch::new("notify");
        // Through the directory's descriptor, so the address does not grow
        // with the temporary root.
        let directory = std::fs::File::open(&scratch.0).unwrap();
        let path = PathBuf::from(format!("/proc/self/fd/{}/notify", directory.as_raw_fd()));
        let receiver = UnixDatagram::bind(&path).unwrap();
        notify_ready(path.as_os_str()).unwrap();
        let mut buffer = [0u8; 32];
        let count = receiver.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"READY=1");
        assert!(notify_ready(OsStr::new("relative")).is_err());
        assert!(notify_ready(OsStr::new("")).is_err());
    }

    #[test]
    fn readiness_reaches_an_abstract_notification_socket() {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::SocketAddr;
        let name = format!("vivac-keeper-notify-{}", std::process::id());
        let receiver =
            UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(name.as_bytes()).unwrap())
                .unwrap();
        notify_ready(OsStr::new(&format!("@{name}"))).unwrap();
        let mut buffer = [0u8; 32];
        let count = receiver.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..count], b"READY=1");
    }

    #[test]
    fn runtime_directory_must_be_the_private_unit_directory() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("runtime");
        let private = scratch.0.join("private");
        std::fs::create_dir(&private).unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o700)).unwrap();
        // SAFETY: geteuid only reads this process's credentials.
        let uid = unsafe { libc::geteuid() };
        open_runtime_directory(Some(private.as_os_str()), &private, uid).unwrap();
        assert!(open_runtime_directory(None, &private, uid).is_err());
        assert!(open_runtime_directory(Some(scratch.0.as_os_str()), &private, uid).is_err());
        assert!(open_runtime_directory(Some(private.as_os_str()), &private, uid + 1).is_err());
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(open_runtime_directory(Some(private.as_os_str()), &private, uid).is_err());
        let file = scratch.0.join("file");
        std::fs::write(&file, b"").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(open_runtime_directory(Some(file.as_os_str()), &file, uid).is_err());
    }

    #[test]
    fn opening_authority_follows_the_permit_and_the_retired_record() {
        assert_eq!(
            opening_authority(false, false).unwrap(),
            OpeningAuthority::Permit
        );
        assert_eq!(
            opening_authority(true, false).unwrap(),
            OpeningAuthority::Permit
        );
        assert_eq!(
            opening_authority(true, true).unwrap(),
            OpeningAuthority::Reopened
        );
        assert!(opening_authority(false, true).is_err());
    }

    #[test]
    fn only_a_refusing_socket_of_the_account_is_a_stale_endpoint() {
        let ids = (1000, 1000);
        let socket = EntryIdentity {
            device: 1,
            inode: 2,
            mode: libc::S_IFSOCK | 0o600,
            uid: 1000,
            gid: 1000,
            links: 1,
        };
        let refused = || Err(io::Error::from_raw_os_error(libc::ECONNREFUSED));
        stale_endpoint(&socket, ids, refused()).unwrap();
        assert!(stale_endpoint(&socket, ids, Ok(())).is_err());
        assert!(stale_endpoint(
            &socket,
            ids,
            Err(io::Error::from_raw_os_error(libc::ENOENT))
        )
        .is_err());
        assert!(stale_endpoint(&socket, (1000, 1001), refused()).is_err());
        let linked = EntryIdentity { links: 2, ..socket };
        assert!(stale_endpoint(&linked, ids, refused()).is_err());
        let file = EntryIdentity {
            mode: libc::S_IFREG | 0o600,
            ..socket
        };
        assert!(stale_endpoint(&file, ids, refused()).is_err());
    }

    fn raw_listener(path: &Path, kind: libc::c_int, backlog: libc::c_int) -> OwnedFd {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: an all-zero sockaddr_un is a valid value to fill in.
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (slot, byte) in address.sun_path.iter_mut().zip(path.as_os_str().as_bytes()) {
            *slot = *byte as libc::c_char;
        }
        // SAFETY: socket, bind and listen take scalars and an initialized address.
        unsafe {
            let raw = libc::socket(libc::AF_UNIX, kind | libc::SOCK_CLOEXEC, 0);
            assert!(raw >= 0);
            let owned = OwnedFd::from_raw_fd(raw);
            assert_eq!(
                libc::bind(
                    raw,
                    (&raw const address).cast(),
                    std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t
                ),
                0
            );
            assert_eq!(libc::listen(raw, backlog), 0);
            owned
        }
    }

    #[test]
    fn a_connection_probe_tells_a_listener_from_a_stale_socket_and_never_waits() {
        let directory = std::env::temp_dir().join(format!("vivac-probe-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let refused =
            |result: io::Result<()>| result.unwrap_err().raw_os_error() == Some(libc::ECONNREFUSED);
        for (name, kind) in [
            ("stream", libc::SOCK_STREAM),
            ("packet", libc::SOCK_SEQPACKET),
        ] {
            let path = directory.join(name);
            let listener = raw_listener(&path, kind, 4);
            // The listener of either type answers, whichever type is tried first.
            connect_state(&path).unwrap();
            drop(listener);
            // The file stays and nobody answers: a leftover, of either type.
            assert!(refused(connect_state(&path)), "{name}");
        }
        // A listener with no room in its backlog answers at once instead of
        // making the caller wait: nothing is ever accepted from it.
        let path = directory.join("full");
        let _listener = raw_listener(&path, libc::SOCK_STREAM, 0);
        let _first = std::os::unix::net::UnixStream::connect(&path).unwrap();
        let started = Instant::now();
        connect_state(&path).unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        // The same for the packet type the custody itself uses.
        let path = directory.join("full-packet");
        let _listener = raw_listener(&path, libc::SOCK_SEQPACKET, 0);
        connect_state(&path).unwrap();
        let started = Instant::now();
        connect_state(&path).unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    fn own_socket() -> EntryIdentity {
        EntryIdentity {
            device: 1,
            inode: 2,
            mode: libc::S_IFSOCK | 0o600,
            uid: 1000,
            gid: 1000,
            links: 1,
        }
    }

    #[test]
    fn a_connection_that_answers_is_a_listener_and_other_failures_are_not_guessed_at() {
        let ids = (1000, 1000);
        let socket = own_socket();
        let failing = |code| move || Err(io::Error::from_raw_os_error(code));
        let occupied = |live| EndpointHold::Occupied { live };
        assert_eq!(endpoint_hold(&socket, ids, || Ok(())), occupied(true));
        // Nobody listens: this account's own leftover.
        assert_eq!(
            endpoint_hold(&socket, ids, failing(libc::ECONNREFUSED)),
            EndpointHold::Stale
        );
        // It went away between the look and the connection: it is absent, not foreign.
        assert_eq!(
            endpoint_hold(&socket, ids, failing(libc::ENOENT)),
            EndpointHold::Absent
        );
        // This account's own socket that could not be checked is neither, and
        // is never called foreign.
        for code in [libc::EACCES, libc::EINVAL, libc::EPERM] {
            assert_eq!(
                endpoint_hold(&socket, ids, failing(code)),
                EndpointHold::Unknown
            );
        }
    }

    #[test]
    fn only_this_own_socket_is_ever_connected_to() {
        let ids = (1000, 1000);
        let linked = EntryIdentity {
            links: 2,
            ..own_socket()
        };
        let others = EntryIdentity {
            uid: 1001,
            ..own_socket()
        };
        let link = EntryIdentity {
            mode: libc::S_IFLNK | 0o777,
            ..own_socket()
        };
        let file = EntryIdentity {
            mode: libc::S_IFREG | 0o600,
            ..own_socket()
        };
        for identity in [linked, others, link, file] {
            let hold = endpoint_hold(&identity, ids, || {
                panic!("a connection was made to something that is not this account's socket")
            });
            assert_eq!(hold, EndpointHold::Occupied { live: false });
        }
    }

    #[test]
    fn a_symbolic_link_at_the_endpoint_name_never_reaches_the_listener_it_points_to() {
        use std::os::unix::net::UnixListener;
        let directory = std::env::temp_dir().join(format!("vivac-link-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let target = directory.join("ambient");
        let listener = UnixListener::bind(&target).unwrap();
        listener.set_nonblocking(true).unwrap();
        std::os::unix::fs::symlink(&target, directory.join("endpoint")).unwrap();
        let descriptor: OwnedFd = std::fs::File::open(&directory).unwrap().into();
        let name = CString::new("endpoint").unwrap();
        let (hold, _) = inspect_endpoint(&descriptor, &name);
        assert_eq!(hold, EndpointHold::Occupied { live: false });
        // Nothing connected to the socket the link points at, so a service that
        // starts on connection would not have been started.
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        // The same name holding a socket of this account is looked at and answered.
        std::fs::remove_file(directory.join("endpoint")).unwrap();
        let real = UnixListener::bind(directory.join("endpoint")).unwrap();
        let (hold, _) = inspect_endpoint(&descriptor, &name);
        assert_eq!(hold, EndpointHold::Occupied { live: true });
        drop(real);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_stale_endpoint_that_stays_blocks_the_permit_and_a_foreign_one_does_not() {
        assert!(endpoint_allows_permit(Endpoint::Gone));
        assert!(endpoint_allows_permit(Endpoint::Foreign));
        assert!(!endpoint_allows_permit(Endpoint::Blocked));
    }
}
