//! The client side of the team signing protocol in
//! `docs/LINUX-TEAM-SIGNING.md`: a trusted process of the provisioned account
//! asks the active custody session of one credential for one signature.
//!
//! The client checks its own message before it sends anything, and trusts the
//! reply only once the signature verifies against the public key of the
//! admission it opened itself. Nothing in the reply is adopted: no key, record
//! or context crosses the wire.

use crate::linux_current_admission::CurrentAdmission;
use crate::linux_endpoint_codec::TeamRequestFrame;
use crate::linux_endpoint_runtime::EndpointRuntime;
use crate::linux_ipc::registration::EndpointProofConnection;
use ed25519_dalek::{Signature, VerifyingKey};
use std::io;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};
use vivac_team_core::signing::{BoundTeamMessage, DeviceTeamMessage};
use vivac_team_core::{CredentialId, DeviceId};

/// From opening the admission to verifying the signature.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(20);

fn refused() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

/// Binds the message to the device and credential of the client's own
/// admission. A message that names another key refuses before connecting.
fn bind(admission: &CurrentAdmission, message: DeviceTeamMessage) -> io::Result<BoundTeamMessage> {
    let (device, credential) = admission.device_identity()?;
    bind_to(&device, &credential, message)
}

fn bind_to(
    device: &str,
    credential: &str,
    message: DeviceTeamMessage,
) -> io::Result<BoundTeamMessage> {
    let device = DeviceId::parse(device).map_err(|_| refused())?;
    let credential = CredentialId::parse(credential).map_err(|_| refused())?;
    message
        .check_self_binding(&device, &credential)
        .map_err(|_| refused())
}

/// Asks the active session of `credential` to sign one device-table message
/// with the device key. `bound`, when given, is an earlier end the caller
/// must keep, such as a transport handshake's: the request never outlives
/// it, nor the client's own 20 seconds.
///
/// Every refusal is the same refusal: the protocol never says which check
/// failed. Nothing here prompts, retries or starts custody.
pub(crate) fn sign_device_message(
    credential: &str,
    message: DeviceTeamMessage,
    bound: Option<Instant>,
) -> io::Result<[u8; 64]> {
    PreparedRequest::new(credential, message, bound)?.send()
}

/// A request the client has checked and would send: everything the client
/// refuses, it refuses here, before any connection.
pub(crate) struct PreparedRequest {
    admission: CurrentAdmission,
    message: BoundTeamMessage,
    request: Vec<u8>,
    public_key: [u8; 32],
    deadline: Instant,
}

impl PreparedRequest {
    pub(crate) fn new(
        credential: &str,
        message: DeviceTeamMessage,
        bound: Option<Instant>,
    ) -> io::Result<Self> {
        let opened = Instant::now();
        let admission = CurrentAdmission::open_fixed_namespace(credential)?;
        let own = opened + CLIENT_TIMEOUT;
        let deadline = bound.map_or(own, |bound| bound.min(own));
        let message = bind(&admission, message)?;
        let public_key = admission.expected_public_key()?;
        let request = TeamRequestFrame {
            code: message.code(),
            message: message.signed_bytes().to_vec(),
        }
        .encode()?;
        if Instant::now() >= deadline {
            return Err(refused());
        }
        Ok(Self {
            admission,
            message,
            request,
            public_key,
            deadline,
        })
    }

    /// Connects once to the credential's endpoint, sends the request and
    /// verifies the one reply.
    pub(crate) fn send(self) -> io::Result<[u8; 64]> {
        let Self {
            admission,
            message,
            request,
            public_key,
            deadline,
        } = self;
        let signature = admission.with_endpoint_location(|name, directory| {
            let runtime = EndpointRuntime::from_named_directory(directory, name)?;
            runtime.with_connection(deadline, |connected| {
                exchange(connected, &request, &message, &public_key, deadline)
            })
        })?;
        // The admission is checked again after the signature verifies.
        admission.validate()?;
        if admission.expected_public_key()? != public_key || Instant::now() >= deadline {
            return Err(refused());
        }
        Ok(signature)
    }
}

/// Sends the request on a connected endpoint socket and verifies the one
/// reply over the exact bytes sent.
fn exchange(
    connected: OwnedFd,
    request: &[u8],
    message: &BoundTeamMessage,
    public_key: &[u8; 32],
    deadline: Instant,
) -> io::Result<[u8; 64]> {
    let mut connection = EndpointProofConnection::new(connected, deadline)?;
    let signature = connection.request_signature(request, message.code())?;
    VerifyingKey::from_bytes(public_key)
        .map_err(|_| refused())?
        .verify_strict(message.signed_bytes(), &Signature::from_bytes(&signature))
        .map_err(|_| refused())?;
    if Instant::now() >= deadline {
        return Err(refused());
    }
    Ok(signature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_keys::team_vectors::{self, device_messages, CREDENTIAL, DEVICE};
    use crate::linux_endpoint_codec::TeamSignatureFrame;
    use ed25519_dalek::{Signer, SigningKey};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};

    const MODE: &str = "VIVAC_TEST_TEAM_CUSTODIAN";
    const SOCKET: &str = "VIVAC_TEST_TEAM_CUSTODIAN_SOCKET";

    fn seqpacket() -> OwnedFd {
        // SAFETY: socket returns a fresh descriptor or fails.
        let raw =
            unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
        assert!(raw >= 0);
        // SAFETY: the successful call returned one fresh descriptor.
        let socket = unsafe { OwnedFd::from_raw_fd(raw) };
        let enabled: libc::c_int = 1;
        // SAFETY: enabled is a correctly sized option value.
        assert_eq!(
            unsafe {
                libc::setsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_PASSCRED,
                    (&enabled as *const libc::c_int).cast(),
                    std::mem::size_of::<libc::c_int>() as _,
                )
            },
            0
        );
        socket
    }

    fn address(path: &Path) -> (libc::sockaddr_un, libc::socklen_t) {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: a zeroed sockaddr_un is valid before its fields are set.
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let bytes = path.as_os_str().as_bytes();
        assert!(bytes.len() < address.sun_path.len());
        for (target, byte) in address.sun_path.iter_mut().zip(bytes) {
            *target = *byte as libc::c_char;
        }
        let length = std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1;
        (address, length as libc::socklen_t)
    }

    /// The vector session message and its bound form, under the vector key.
    fn session() -> (BoundTeamMessage, Vec<u8>, [u8; 32]) {
        let (code, bytes, _, _) = device_messages()
            .into_iter()
            .find(|(code, ..)| *code == 4)
            .unwrap();
        let bound = DeviceTeamMessage::decode(&bytes)
            .unwrap()
            .check_self_binding(
                &DeviceId::parse(DEVICE).unwrap(),
                &CredentialId::parse(CREDENTIAL).unwrap(),
            )
            .unwrap();
        let request = TeamRequestFrame {
            code,
            message: bytes,
        }
        .encode()
        .unwrap();
        let public = SigningKey::from_bytes(&team_vectors::DEVICE_SEED)
            .verifying_key()
            .to_bytes();
        (bound, request, public)
    }

    struct Custodian {
        child: Child,
        directory: PathBuf,
    }

    impl Drop for Custodian {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.directory);
        }
    }

    /// Starts a test custodian in a child process and connects to it.
    fn connect_to(mode: &str) -> (Custodian, OwnedFd) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "vivac-team-custodian-{}-{mode}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("custodian.sock");
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "linux_team_signing::tests::test_custodian_child",
                "--test-threads=1",
            ])
            .env(MODE, mode)
            .env(SOCKET, &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let custodian = Custodian { child, directory };
        let (address, length) = address(&path);
        let started = Instant::now();
        loop {
            let socket = seqpacket();
            // SAFETY: address is initialized for its stated length.
            let result = unsafe {
                libc::connect(
                    socket.as_raw_fd(),
                    (&address as *const libc::sockaddr_un).cast(),
                    length,
                )
            };
            if result == 0 {
                return (custodian, socket);
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no custodian");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The test custodian: it answers one request as its mode says, shuts
    /// the connection down and stays alive, as a real supervisor does.
    #[test]
    fn test_custodian_child() {
        let (Some(mode), Some(path)) = (std::env::var(MODE).ok(), std::env::var_os(SOCKET)) else {
            return;
        };
        let listener = seqpacket();
        let (address, length) = address(Path::new(&path));
        // SAFETY: address is initialized for its stated length.
        assert_eq!(
            unsafe {
                libc::bind(
                    listener.as_raw_fd(),
                    (&address as *const libc::sockaddr_un).cast(),
                    length,
                )
            },
            0
        );
        // SAFETY: listen only marks the bound socket.
        assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 1) }, 0);
        // SAFETY: accept returns a fresh descriptor or fails.
        let raw = unsafe {
            libc::accept4(
                listener.as_raw_fd(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                libc::SOCK_CLOEXEC,
            )
        };
        assert!(raw >= 0);
        // SAFETY: the successful call returned one fresh descriptor.
        let connection = unsafe { OwnedFd::from_raw_fd(raw) };
        let mut request = [0u8; 512];
        // SAFETY: the buffer is writable for its length.
        let count = unsafe {
            libc::recv(
                connection.as_raw_fd(),
                request.as_mut_ptr().cast(),
                request.len(),
                0,
            )
        };
        assert!(count > 0);
        let frame = TeamRequestFrame::decode(&request[..count as usize]).unwrap();
        let key = SigningKey::from_bytes(&team_vectors::DEVICE_SEED);
        let mut signature = key.sign(&frame.message).to_bytes();
        let mut code = frame.code;
        match mode.as_str() {
            "forged" => signature[0] ^= 1,
            "code" => code = 5,
            "slow" => std::thread::sleep(Duration::from_secs(3)),
            _ => {}
        }
        let mut reply = TeamSignatureFrame { code, signature }
            .encode()
            .unwrap()
            .to_vec();
        match mode.as_str() {
            "short" => {
                reply.pop();
            }
            "long" => reply.push(0),
            "kind" => reply[9] = 1,
            "role" => reply[10] = 1,
            _ => {}
        }
        // SAFETY: the reply is readable for its length.
        let sent = unsafe {
            libc::send(
                connection.as_raw_fd(),
                reply.as_ptr().cast(),
                reply.len(),
                libc::MSG_NOSIGNAL,
            )
        };
        assert_eq!(sent as usize, reply.len());
        // SAFETY: shutdown affects only this connection.
        unsafe { libc::shutdown(connection.as_raw_fd(), libc::SHUT_RDWR) };
        std::thread::sleep(Duration::from_secs(10));
    }

    #[test]
    fn the_client_accepts_one_verified_signature_after_the_custodian_hangs_up() {
        let (bound, request, public) = session();
        let (_custodian, socket) = connect_to("valid");
        let signature = exchange(
            socket,
            &request,
            &bound,
            &public,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        let expected = device_messages()
            .into_iter()
            .find(|(code, ..)| *code == 4)
            .unwrap()
            .2;
        assert_eq!(signature.to_vec(), team_vectors::hex(expected));
    }

    #[test]
    fn the_client_refuses_every_other_reply() {
        let (bound, request, public) = session();
        // The valid reply first, so that a refusal below is the reply's and
        // not one the transport would give to anything.
        let (_custodian, socket) = connect_to("valid");
        exchange(
            socket,
            &request,
            &bound,
            &public,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        for mode in ["forged", "code", "short", "long", "kind", "role"] {
            let (_custodian, socket) = connect_to(mode);
            let result = exchange(
                socket,
                &request,
                &bound,
                &public,
                Instant::now() + Duration::from_secs(5),
            );
            assert!(result.is_err(), "{mode}");
        }
    }

    #[test]
    fn the_client_stops_waiting_at_the_end_it_was_given() {
        // The custodian holds a valid signature for three seconds; the
        // caller's end, such as a handshake's, comes first.
        let (bound, request, public) = session();
        let (_custodian, socket) = connect_to("valid");
        exchange(
            socket,
            &request,
            &bound,
            &public,
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        let (_custodian, socket) = connect_to("slow");
        let started = Instant::now();
        let bound_at = started + Duration::from_millis(1200);
        let result = exchange(socket, &request, &bound, &public, bound_at);
        let elapsed = started.elapsed();
        assert!(result.is_err());
        assert!(
            elapsed >= Duration::from_millis(1200) && elapsed < Duration::from_millis(2500),
            "{elapsed:?}"
        );
    }

    /// The product client against a live custody session, for the Linux
    /// acceptance machine. It reads the credential and the message in
    /// hexadecimal from the environment, optionally an end in milliseconds,
    /// and writes one line to stderr for the acceptance: the signature, or
    /// where the client refused.
    #[test]
    #[ignore = "runs against a live custody session on the acceptance machine"]
    fn live_custody_signature() {
        let credential = std::env::var("VIVAC_TEAM_SIGNING_CREDENTIAL").unwrap();
        let message = team_vectors::hex(&std::env::var("VIVAC_TEAM_SIGNING_MESSAGE").unwrap());
        let bound = std::env::var("VIVAC_TEAM_SIGNING_END_MS")
            .ok()
            .map(|millis| Instant::now() + Duration::from_millis(millis.parse().unwrap()));
        let started = Instant::now();
        let line = match DeviceTeamMessage::decode(&message) {
            Err(_) => "REFUSED before-connecting".to_owned(),
            Ok(message) => match PreparedRequest::new(&credential, message, bound) {
                Err(_) => "REFUSED before-connecting".to_owned(),
                Ok(prepared) => match prepared.send() {
                    Ok(signature) => format!("SIGNATURE {}", hex(&signature)),
                    Err(_) => "REFUSED sending".to_owned(),
                },
            },
        };
        eprintln!("{line} {}", started.elapsed().as_millis());
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn a_message_for_another_device_or_credential_is_refused_before_connecting() {
        // `bind` runs before any connection, with the identifiers the
        // admission names; `bind_to` is that check without the admission.
        for (code, bytes, _, binding) in device_messages() {
            assert!(bind_to(
                DEVICE,
                CREDENTIAL,
                DeviceTeamMessage::decode(&bytes).unwrap()
            )
            .is_ok());
            let Some((device_at, credential_at)) = binding else {
                continue;
            };
            for changed in [
                team_vectors::with_identifier(&bytes, device_at, team_vectors::OTHER_DEVICE),
                team_vectors::with_identifier(
                    &bytes,
                    credential_at,
                    team_vectors::OTHER_CREDENTIAL,
                ),
            ] {
                let message = DeviceTeamMessage::decode(&changed).unwrap();
                assert!(bind_to(DEVICE, CREDENTIAL, message).is_err(), "code {code}");
            }
        }
    }
}
