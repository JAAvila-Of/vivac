//! The client against a server written for each test, on loopback. Nothing here is specific
//! to one operating system, and the profile's vectors come from the profile.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, Stream};
use vivac_team_core::signed::v2::bound::ChangeRequestV3;
use vivac_team_core::signed::v2::{DeviceRequestV2, V2Action};
use vivac_team_core::transport::{
    CloseReason, Frame, Header, Notice, Pin, SessionTranscript, Verdict, REQUEST_BOUND_CHANGE,
    REQUEST_POLICY,
};
use vivac_team_core::{CredentialId, DeviceId, OperationId, OrganizationId, PrincipalId};

use crate::profile::{crypto, spki_pin, ALPN, EXPORTER_LABEL};
use crate::{
    Connection, DeviceSigner, Error, Identity, MemorySigner, Session, SignerRefused, Violation,
};

const SERVER_SEED: &str = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
const SERVER_PIN: &str = "824c89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6";
const SERVER_PIN_TEXT: &str = "g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0";
const DEVICE_SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const EXPORTER: &str = "e0e1e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeef";
const CHALLENGE: &str = "c0c1c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf";
const MESSAGE: &str = "76697661632e7465616d2e73657373696f6e2e76310030316a78303030303030\
3030303030303030303030303030726730316a78303030303030303030303030\
30303030303070726e6330316a78303030303030303030303030303030303030\
3064657630316a7830303030303030303030303030303030303063726564824c\
89aa8efb95ef93629b4519599129cace4adac9a6180daba31ceed41ecee6e0e1\
e2e3e4e5e6e7e8e9eaebecedeeefe0e1e2e3e4e5e6e7e8e9eaebecedeeefc0c1\
c2c3c4c5c6c7c8c9cacbcccdcecfc0c1c2c3c4c5c6c7c8c9cacbcccdcecf";
const SIGNATURE: &str = "d2a226c812771efe0e4c85ee86dfb83a642144738da35312d280e5d0660a2003\
10292ae94904e2157a83d5961f99af8ef476cfe5a5e8a51898f43708604b1d01";

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    let bytes: Vec<u8> = (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect();
    bytes.try_into().unwrap()
}

fn identity() -> Identity {
    Identity {
        organization: OrganizationId::parse("01jx00000000000000000000rg").unwrap(),
        principal: PrincipalId::parse("01jx000000000000000000prnc").unwrap(),
        device: DeviceId::parse("01jx0000000000000000000dev").unwrap(),
        credential: CredentialId::parse("01jx000000000000000000cred").unwrap(),
    }
}

fn device() -> MemorySigner {
    MemorySigner::from_seed(unhex(DEVICE_SEED))
}

/// A TLS identity over the profile's server key, or over a fresh one.
struct Certificate {
    der: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
}

impl Certificate {
    fn from_seed(seed: &[u8; 32]) -> Self {
        let mut pkcs8 = vec![
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22,
            0x04, 0x20,
        ];
        pkcs8.extend_from_slice(seed);
        let key = PrivatePkcs8KeyDer::from(pkcs8);
        let pair = rcgen::KeyPair::try_from(&key).unwrap();
        Self::sign(&pair, key)
    }

    fn fresh() -> Self {
        let pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let key = PrivatePkcs8KeyDer::from(pair.serialize_der());
        Self::sign(&pair, key)
    }

    fn sign(pair: &rcgen::KeyPair, key: PrivatePkcs8KeyDer<'static>) -> Self {
        let certificate = rcgen::CertificateParams::new(Vec::<String>::new())
            .and_then(|params| params.self_signed(pair))
            .unwrap();
        Self {
            der: certificate.der().clone(),
            key,
        }
    }

    fn pin(&self) -> Pin {
        spki_pin(&self.der).unwrap()
    }

    fn config(&self, chain: usize, alpn: bool) -> Arc<ServerConfig> {
        let mut config = ServerConfig::builder_with_provider(crypto())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![self.der.clone(); chain],
                PrivateKeyDer::Pkcs8(self.key.clone_key()),
            )
            .unwrap();
        if alpn {
            config.alpn_protocols = vec![ALPN.to_vec()];
        }
        Arc::new(config)
    }
}

/// The server's end of one connection.
struct Peer {
    tls: ServerConnection,
    socket: TcpStream,
    pin: Pin,
}

impl Peer {
    fn send(&mut self, frame: &Frame) {
        self.raw(&frame.encode().unwrap());
    }

    fn raw(&mut self, bytes: &[u8]) {
        let mut stream = Stream::new(&mut self.tls, &mut self.socket);
        stream.write_all(bytes).unwrap();
        stream.flush().unwrap();
    }

    /// The next frame, or `None` if the client closed or said something
    /// that is not a frame.
    fn recv(&mut self) -> Option<Frame> {
        let mut stream = Stream::new(&mut self.tls, &mut self.socket);
        let mut head = [0_u8; 4];
        stream.read_exact(&mut head).ok()?;
        let header = Header::parse(head).ok()?;
        let mut payload = vec![0_u8; usize::from(header.length)];
        stream.read_exact(&mut payload).ok()?;
        Frame::from_payload(header, &payload).ok()
    }

    /// Challenge, then a session whose signature is checked as the profile says.
    fn open_session(&mut self, revision: u64) {
        self.send(&Frame::Challenge([7; 32]));
        let Some(Frame::Authenticate(found)) = self.recv() else {
            panic!("expected Authenticate");
        };
        let who = identity();
        assert_eq!(
            (
                &found.organization,
                &found.principal,
                &found.device,
                &found.credential
            ),
            (
                &who.organization,
                &who.principal,
                &who.device,
                &who.credential
            )
        );
        let exporter: [u8; 32] = self
            .tls
            .export_keying_material([0_u8; 32], EXPORTER_LABEL, Some(&[]))
            .unwrap();
        let message = SessionTranscript {
            organization: &who.organization,
            principal: &who.principal,
            device: &who.device,
            credential: &who.credential,
            pin: &self.pin,
            channel_binding: &exporter,
            challenge: &[7; 32],
        }
        .message();
        VerifyingKey::from_bytes(&device().public_key())
            .unwrap()
            .verify_strict(&message, &Signature::from_bytes(&found.signature))
            .unwrap();
        self.send(&Frame::Session(notice(revision)));
    }
}

fn notice(revision: u64) -> Notice {
    Notice {
        revision,
        digest: [revision as u8; 32],
    }
}

/// Serves exactly one connection with `script`, whose result the test joins.
fn serve<T: Send + 'static>(
    certificate: &Certificate,
    config: Arc<ServerConfig>,
    script: impl FnOnce(&mut Peer) -> T + Send + 'static,
) -> (SocketAddr, Pin, JoinHandle<T>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let pin = certificate.pin();
    let handle = thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut peer = Peer {
            tls: ServerConnection::new(config).unwrap(),
            socket,
            pin,
        };
        script(&mut peer)
    });
    (address, pin, handle)
}

const SHORT: Duration = Duration::from_secs(5);

/// An open session against a server that, after `script`, reports the next
/// frame the client sent.
fn opened(
    revision: u64,
    script: impl FnOnce(&mut Peer) + Send + 'static,
) -> (Session, JoinHandle<Option<Frame>>) {
    let certificate = Certificate::fresh();
    let (address, pin, handle) = serve(&certificate, certificate.config(1, true), move |peer| {
        peer.open_session(revision);
        script(peer);
        peer.recv()
    });
    let connection = Connection::connect(address, pin, SHORT).unwrap();
    let session = Session::open(connection, &identity(), &device(), SHORT).unwrap();
    (session, handle)
}

fn closed_with(handle: JoinHandle<Option<Frame>>, reason: CloseReason) {
    match handle.join().unwrap() {
        Some(Frame::Close(found)) => assert_eq!(found, reason),
        other => panic!("expected Close, got {other:?}"),
    }
}

fn outcome_bytes(code: u8, revision: u64) -> Vec<u8> {
    let mut bytes = vec![5, 0, 0, 41, code];
    bytes.extend_from_slice(&revision.to_be_bytes());
    bytes.extend_from_slice(&[1; 32]);
    bytes
}

fn submit(session: &mut Session) -> Result<Verdict, Error> {
    session.submit(REQUEST_BOUND_CHANGE, vec![0; 8], [0; 64], SHORT)
}

/// A change request of version three, signed for a revision and a digest.
fn bound_request(revision: u64, digest: [u8; 32]) -> Vec<u8> {
    let who = identity();
    ChangeRequestV3 {
        request: DeviceRequestV2 {
            organization: who.organization,
            actor: who.principal.clone(),
            device: who.device,
            credential: who.credential,
            operation: OperationId::parse("01jx0000000000000000000p01").unwrap(),
            base_revision: revision,
            action: V2Action::SetOwnAdditionalDevice {
                principal: who.principal,
                enabled: true,
            },
        },
        expected_digest: digest,
    }
    .canonical_bytes()
}

fn submit_bound(session: &mut Session, at: Notice) -> Result<Verdict, Error> {
    session.submit(
        REQUEST_BOUND_CHANGE,
        bound_request(at.revision, at.digest),
        [0; 64],
        SHORT,
    )
}

#[test]
fn the_session_message_and_signature_are_the_profile_vectors() {
    let who = identity();
    let message = SessionTranscript {
        organization: &who.organization,
        principal: &who.principal,
        device: &who.device,
        credential: &who.credential,
        pin: &Pin::from_digest(unhex(SERVER_PIN)),
        channel_binding: &unhex(EXPORTER),
        challenge: &unhex(CHALLENGE),
    }
    .message();
    assert_eq!(message, unhex::<222>(MESSAGE));
    assert_eq!(device().sign(&message).unwrap(), unhex::<64>(SIGNATURE));
}

#[test]
fn the_pin_of_the_profile_certificate_is_the_profile_pin() {
    let pin = Certificate::from_seed(&unhex(SERVER_SEED)).pin();
    assert_eq!(pin.as_bytes(), &unhex::<32>(SERVER_PIN));
    assert_eq!(pin.display(), SERVER_PIN_TEXT);
}

#[test]
fn the_right_pin_reaches_a_session_whose_signature_the_server_accepts() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Session(notice(6)));
    });
    assert_eq!(session.opening(), notice(5));
    assert_eq!(session.query().unwrap(), notice(6));
    session.close();
    closed_with(handle, CloseReason::Normal);
}

#[test]
fn another_key_is_refused_before_any_frame() {
    let certificate = Certificate::fresh();
    let (address, _, handle) = serve(&certificate, certificate.config(1, true), |peer| {
        peer.recv()
    });
    let wrong = Certificate::from_seed(&unhex(SERVER_SEED)).pin();
    assert_eq!(
        Connection::connect(address, wrong, SHORT).err(),
        Some(Error::Untrusted)
    );
    assert!(handle.join().unwrap().is_none());
}

#[test]
fn a_chain_of_two_entries_is_refused_even_with_the_right_key() {
    let certificate = Certificate::fresh();
    let (address, pin, handle) = serve(&certificate, certificate.config(2, true), |peer| {
        peer.recv()
    });
    assert_eq!(
        Connection::connect(address, pin, SHORT).err(),
        Some(Error::Untrusted)
    );
    assert!(handle.join().unwrap().is_none());
}

#[test]
fn a_handshake_without_the_profile_alpn_closes_without_a_frame() {
    let certificate = Certificate::fresh();
    let (address, pin, handle) = serve(&certificate, certificate.config(1, false), |peer| {
        let first = peer.recv();
        (first, peer.recv())
    });
    assert_eq!(
        Connection::connect(address, pin, SHORT).err(),
        Some(Error::Alpn)
    );
    assert_eq!(handle.join().unwrap(), (None, None));
}

#[test]
fn a_server_that_cannot_be_reached_is_lost() {
    let address = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    let pin = Pin::from_digest([0; 32]);
    assert_eq!(
        Connection::connect(address, pin, SHORT).err(),
        Some(Error::Lost)
    );
}

#[test]
fn each_violation_is_answered_with_close_one() {
    type Script = fn(&mut Peer);
    let cases: Vec<(&str, Script, Violation)> = vec![
        (
            "unknown result code",
            |peer| peer.raw(&outcome_bytes(9, 5)),
            Violation::Malformed,
        ),
        (
            "code 5 with a revision",
            |peer| peer.raw(&outcome_bytes(5, 1)),
            Violation::Malformed,
        ),
        (
            "a client frame sent by the server",
            |peer| peer.send(&Frame::Query),
            Violation::Malformed,
        ),
        (
            "code 0 below the opening revision",
            |peer| peer.send(&Frame::Outcome(Verdict::Admitted(notice(4)))),
            Violation::Lowered,
        ),
        (
            "code 2 below the opening revision",
            |peer| peer.send(&Frame::Outcome(Verdict::Conflict(notice(4)))),
            Violation::Lowered,
        ),
        (
            "code 3 below the opening revision",
            |peer| peer.send(&Frame::Outcome(Verdict::Refused(notice(4)))),
            Violation::Lowered,
        ),
        (
            "code 4 below the opening revision",
            |peer| peer.send(&Frame::Outcome(Verdict::Unavailable(notice(4)))),
            Violation::Lowered,
        ),
        (
            "Advanced below the opening revision",
            |peer| peer.send(&Frame::Advanced(notice(4))),
            Violation::Lowered,
        ),
        (
            "Advanced with the opening revision and another digest",
            |peer| {
                peer.send(&Frame::Advanced(Notice {
                    revision: 5,
                    digest: [9; 32],
                }))
            },
            Violation::Conflicting,
        ),
        (
            "code 3 with the opening revision and another digest",
            |peer| {
                peer.send(&Frame::Outcome(Verdict::Refused(Notice {
                    revision: 5,
                    digest: [9; 32],
                })))
            },
            Violation::Conflicting,
        ),
        (
            "a Session answer where an Outcome is due",
            |peer| peer.send(&Frame::Session(notice(5))),
            Violation::Unexpected,
        ),
        (
            "a second Challenge",
            |peer| peer.send(&Frame::Challenge([1; 32])),
            Violation::Unexpected,
        ),
    ];
    for (name, script, expected) in cases {
        let (mut session, handle) = opened(5, move |peer| {
            assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
            script(peer);
        });
        assert_eq!(
            submit(&mut session).err(),
            Some(Error::Violation(expected)),
            "{name}"
        );
        closed_with(handle, CloseReason::ProtocolViolation);
        assert_eq!(session.query().err(), Some(Error::Lost), "{name}");
    }
}

#[test]
fn an_outcome_for_a_query_and_a_lower_session_answer_break_the_profile() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Outcome(Verdict::Admitted(notice(5))));
    });
    assert_eq!(
        session.query().err(),
        Some(Error::Violation(Violation::Unexpected))
    );
    closed_with(handle, CloseReason::ProtocolViolation);

    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Session(notice(3)));
    });
    assert_eq!(
        session.query().err(),
        Some(Error::Violation(Violation::Lowered))
    );
    closed_with(handle, CloseReason::ProtocolViolation);
}

#[test]
fn two_digests_for_one_revision_break_the_profile_but_one_digest_twice_does_not() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Session(notice(5)));
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Session(Notice {
            revision: 5,
            digest: [9; 32],
        }));
    });
    assert_eq!(session.query().unwrap(), notice(5));
    assert_eq!(
        session.query().err(),
        Some(Error::Violation(Violation::Conflicting))
    );
    closed_with(handle, CloseReason::ProtocolViolation);
}

#[test]
fn a_retry_or_an_unknown_commit_may_report_any_revision() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::ExactRetry(notice(1))));
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::CommitUnknown));
    });
    assert_eq!(submit(&mut session), Ok(Verdict::ExactRetry(notice(1))));
    assert_eq!(submit(&mut session), Ok(Verdict::CommitUnknown));
    session.close();
    closed_with(handle, CloseReason::Normal);
}

#[test]
fn a_ping_is_answered_and_the_latest_advanced_hint_is_kept_for_the_caller() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Ping([3; 8]));
        assert_eq!(peer.recv(), Some(Frame::Pong([3; 8])));
        peer.send(&Frame::Advanced(notice(6)));
        peer.send(&Frame::Advanced(notice(7)));
        peer.send(&Frame::Outcome(Verdict::Admitted(notice(7))));
        peer.send(&Frame::Ping([4; 8]));
        assert_eq!(peer.recv(), Some(Frame::Pong([4; 8])));
        peer.send(&Frame::Advanced(notice(8)));
    });
    assert_eq!(submit(&mut session), Ok(Verdict::Admitted(notice(7))));
    // The newer hint replaces the older one.
    assert_eq!(session.poll(Duration::ZERO).unwrap(), Some(notice(7)));
    assert_eq!(session.poll(SHORT).unwrap(), Some(notice(8)));
    assert_eq!(session.poll(Duration::from_millis(50)).unwrap(), None);
    session.close();
    closed_with(handle, CloseReason::Normal);
}

#[test]
fn a_silent_server_is_closed_with_reason_five() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
    });
    assert_eq!(
        session.query_within(Duration::from_millis(200)).err(),
        Some(Error::Liveness)
    );
    closed_with(handle, CloseReason::LivenessTimeout);
}

#[test]
fn a_submit_without_an_outcome_in_time_closes_the_session() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
    });
    assert_eq!(
        session
            .submit(
                REQUEST_BOUND_CHANGE,
                vec![0; 8],
                [0; 64],
                Duration::from_millis(200),
            )
            .err(),
        Some(Error::Liveness)
    );
    closed_with(handle, CloseReason::LivenessTimeout);
    assert_eq!(session.poll(Duration::ZERO).err(), Some(Error::Lost));
}

#[test]
fn a_close_from_the_server_ends_the_session_without_an_answer() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Query)));
        peer.send(&Frame::Close(CloseReason::ServerUnavailable));
    });
    assert_eq!(
        session.query().err(),
        Some(Error::Closed(CloseReason::ServerUnavailable))
    );
    assert_eq!(session.query().err(), Some(Error::Lost));
    // The server reads until the client goes away.
    drop(session);
    assert!(handle.join().unwrap().is_none());
}

#[test]
fn a_refused_authentication_is_the_servers_close() {
    let certificate = Certificate::fresh();
    let (address, pin, handle) = serve(&certificate, certificate.config(1, true), |peer| {
        peer.send(&Frame::Challenge([7; 32]));
        assert!(matches!(peer.recv(), Some(Frame::Authenticate(_))));
        peer.send(&Frame::Close(CloseReason::AuthenticationRefused));
    });
    let connection = Connection::connect(address, pin, SHORT).unwrap();
    assert_eq!(
        Session::open(connection, &identity(), &device(), SHORT).err(),
        Some(Error::Closed(CloseReason::AuthenticationRefused))
    );
    handle.join().unwrap();
}

struct Refuses;

impl DeviceSigner for Refuses {
    fn sign(&self, _message: &[u8; 222]) -> Result<[u8; 64], SignerRefused> {
        Err(SignerRefused)
    }
}

#[test]
fn a_signer_that_refuses_sends_nothing() {
    let certificate = Certificate::fresh();
    let (address, pin, handle) = serve(&certificate, certificate.config(1, true), |peer| {
        peer.send(&Frame::Challenge([7; 32]));
        peer.recv()
    });
    let connection = Connection::connect(address, pin, SHORT).unwrap();
    assert_eq!(
        Session::open(connection, &identity(), &Refuses, SHORT).err(),
        Some(Error::Signer)
    );
    assert!(handle.join().unwrap().is_none());
}

#[test]
fn a_request_of_a_kind_version_two_does_not_carry_is_not_sent() {
    let (mut session, handle) = opened(5, |_| {});
    assert_eq!(
        session
            .submit(REQUEST_POLICY, vec![0; 8], [0; 64], SHORT)
            .err(),
        Some(Error::Request)
    );
    // Nothing went out: the next thing the server reads is the close.
    session.close();
    closed_with(handle, CloseReason::Normal);
}

#[test]
fn the_newest_notice_keeps_its_revision_and_digest_together() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Advanced(notice(6)));
        peer.send(&Frame::Outcome(Verdict::Conflict(notice(7))));
    });
    assert_eq!(session.newest(), notice(5));
    assert_eq!(submit(&mut session), Ok(Verdict::Conflict(notice(7))));
    assert_eq!(session.newest(), notice(7));
    session.close();
    closed_with(handle, CloseReason::Normal);
}

#[test]
fn another_digest_at_the_signed_revision_is_a_fork_and_ends_the_session() {
    type Script = fn(&mut Peer);
    // The request is signed for revision 5 and digest 9; the opening notice was digest 5.
    let signed = Notice {
        revision: 5,
        digest: [9; 32],
    };
    let cases: Vec<(&str, Script)> = vec![
        ("code 3", |peer| {
            peer.send(&Frame::Outcome(Verdict::Refused(notice(5))));
        }),
        ("code 2", |peer| {
            peer.send(&Frame::Outcome(Verdict::Conflict(notice(5))));
        }),
        ("code 0", |peer| {
            peer.send(&Frame::Outcome(Verdict::Admitted(notice(5))));
        }),
        ("code 4", |peer| {
            peer.send(&Frame::Outcome(Verdict::Unavailable(notice(5))));
        }),
        ("a notice while waiting", |peer| {
            peer.send(&Frame::Advanced(notice(5)));
        }),
    ];
    for (name, script) in cases {
        let (mut session, handle) = opened(5, move |peer| {
            assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
            script(peer);
        });
        assert_eq!(
            submit_bound(&mut session, signed).err(),
            Some(Error::Fork),
            "{name}"
        );
        // The server showed one digest at that revision and still shows it, so
        // nothing broke the connection's own rule and the close is a normal one.
        closed_with(handle, CloseReason::Normal);
        assert_eq!(session.query().err(), Some(Error::Lost), "{name}");
    }
}

#[test]
fn a_fork_against_what_the_connection_already_shown_closes_with_reason_one() {
    let (mut session, handle) = opened(5, |peer| {
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::Refused(Notice {
            revision: 5,
            digest: [9; 32],
        })));
    });
    let at = session.newest();
    assert_eq!(submit_bound(&mut session, at).err(), Some(Error::Fork));
    closed_with(handle, CloseReason::ProtocolViolation);
}

#[test]
fn other_answers_are_not_a_fork() {
    let signed = Notice {
        revision: 5,
        digest: [5; 32],
    };
    let (mut session, handle) = opened(5, |peer| {
        // The digest it signed, at the revision it signed.
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::Refused(notice(5))));
        // A later revision, whatever its digest: an ordinary conflict.
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::Conflict(notice(6))));
        // A request that cannot be read was signed for nothing.
        assert!(matches!(peer.recv(), Some(Frame::Submit { .. })));
        peer.send(&Frame::Outcome(Verdict::Refused(notice(6))));
    });
    assert_eq!(
        submit_bound(&mut session, signed),
        Ok(Verdict::Refused(notice(5)))
    );
    assert_eq!(
        submit_bound(&mut session, signed),
        Ok(Verdict::Conflict(notice(6)))
    );
    assert_eq!(submit(&mut session), Ok(Verdict::Refused(notice(6))));
    session.close();
    closed_with(handle, CloseReason::Normal);
}
