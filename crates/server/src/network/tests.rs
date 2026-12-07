//! The service over real TLS on loopback, from the client's side.

use std::fs;
use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ed25519_dalek::{Signer, SigningKey};
use rustls::HandshakeKind;
use vivac_team_client::profile::crypto;
use vivac_team_client::{
    Connection, Error as ClientError, Hooks, Identity, MemorySigner, Received, Session,
};
use vivac_team_core::transport::{
    Authenticate, CloseReason, Frame, Notice, Pin, SessionTranscript, Verdict,
    REQUEST_BOUND_CHANGE, REQUEST_BOUND_REVOCATION, REQUEST_POLICY, REQUEST_REVOCATION,
};

use super::server::Server;
use super::tls::{spki_pin, ALPN};
use super::{identity, state, Limits};
use crate::durable::FaultPoint;
use crate::team_authority::signed::v2::bound::{ChangeRequestV3, RevocationRequestV2};
use crate::team_authority::signed::v2::registry::RevocationRequest;
use crate::team_authority::signed::v2::{DeviceRequestV2, V2Action};
use crate::team_authority::{
    Action, CredentialId, DeviceId, OperationId, OrganizationId, PrincipalId,
};

fn number(value: u64) -> String {
    format!("{value:026}")
}

fn seed(hex: &str) -> SigningKey {
    SigningKey::from_bytes(&std::array::from_fn(|index| {
        u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16).unwrap()
    }))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Published test seeds, RFC 8032 section 7.1: never credentials.
#[derive(Clone, Copy)]
enum Who {
    /// Principal 2, device 3, with every capability.
    First,
    /// The same principal, device 6.
    Second,
    /// Principal 10, device 8, not a member until added.
    Third,
}

impl Who {
    fn key(self) -> SigningKey {
        seed(match self {
            Who::First => "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            Who::Second => "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
            Who::Third => "c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7",
        })
    }

    fn numbers(self) -> (u64, u64, u64) {
        match self {
            Who::First => (2, 3, 4),
            Who::Second => (2, 6, 7),
            Who::Third => (10, 8, 9),
        }
    }

    fn signer(self) -> MemorySigner {
        MemorySigner::from_seed(self.key().to_bytes())
    }

    fn identity(self) -> Identity {
        let (principal, device, credential) = self.numbers();
        Identity {
            organization: OrganizationId::parse(&number(1)).unwrap(),
            principal: PrincipalId::parse(&number(principal)).unwrap(),
            device: DeviceId::parse(&number(device)).unwrap(),
            credential: CredentialId::parse(&number(credential)).unwrap(),
        }
    }
}

fn trust_text() -> String {
    let line = |who: Who| {
        let (principal, device, credential) = who.numbers();
        format!(
            "device {} {} {} {}\n",
            number(principal),
            number(device),
            number(credential),
            hex(&who.key().verifying_key().to_bytes())
        )
    };
    format!(
        "organization {}\nprincipal {}\npolicy-admin {}\n{}{}{}",
        number(1),
        number(2),
        number(2),
        line(Who::First),
        line(Who::Second),
        line(Who::Third)
    )
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// What the server wrote to its log, one entry for each line.
type Lines = Arc<Mutex<Vec<String>>>;

struct Harness {
    server: Option<Server>,
    pin: Pin,
    directory: PathBuf,
    lines: Lines,
}

#[derive(Default)]
struct Plan {
    limits: Option<Limits>,
    hook: Option<fn(FaultPoint) -> bool>,
    reopen_gate: Option<&'static AtomicBool>,
    /// Open the store without the exclusive lock.
    shared: bool,
    /// Where the server's log lines go; they are dropped without it.
    lines: Option<Lines>,
}

fn unique(prefix: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "{prefix}-{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

impl Harness {
    fn start() -> Self {
        Self::build(Plan::default())
    }

    fn limited(limits: Limits) -> Self {
        Self::build(Plan {
            limits: Some(limits),
            ..Plan::default()
        })
    }

    fn build(plan: Plan) -> Self {
        let directory = unique("vivac-service");
        let fixture = directory.with_extension("trust");
        fs::write(&fixture, trust_text()).unwrap();
        let pin = state::init(&directory, Some(&fixture)).unwrap();
        let lines = Lines::default();
        let server = Self::launch(
            &directory,
            Plan {
                lines: Some(Arc::clone(&lines)),
                ..plan
            },
        )
        .unwrap();
        let _ = fs::remove_file(&fixture);
        Self {
            server: Some(server),
            pin,
            directory,
            lines,
        }
    }

    /// Starts a server on an initialised state directory.
    fn launch(directory: &Path, plan: Plan) -> Result<Server, crate::failure::Failure> {
        let identity = identity::Identity::load(directory).unwrap();
        let (mut inner, retain, expected) = if plan.shared {
            state::open_shared(directory)?
        } else {
            state::open(directory)?
        };
        let hook = plan.hook;
        let gate = plan.reopen_gate;
        let opened = AtomicBool::new(false);
        let reopen: super::owner::Reopen = Box::new(move |expected| {
            let first = !opened.swap(true, Ordering::SeqCst);
            if !first && gate.is_some_and(|gate| !gate.load(Ordering::SeqCst)) {
                return Err(crate::durable::StoreError::Unavailable);
            }
            let mut store = inner(expected)?;
            store.set_fault_hook(hook);
            Ok(store)
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let log: super::Log = match plan.lines {
            Some(lines) => Box::new(move |line| lines.lock().unwrap().push(line.to_owned())),
            None => Box::new(|_| {}),
        };
        Server::start(
            listener,
            &identity,
            reopen,
            retain,
            log,
            expected,
            plan.limits.unwrap_or_default(),
        )
    }

    /// Stops the server and starts it again on the same state.
    fn restart(&mut self) -> Result<(), crate::failure::Failure> {
        self.stop();
        let plan = Plan {
            lines: Some(Arc::clone(&self.lines)),
            ..Plan::default()
        };
        self.server = Some(Self::launch(&self.directory, plan)?);
        Ok(())
    }

    /// The checkpoint the server last retained: after an Outcome of code 0 it
    /// is the one that admission made.
    fn at(&self) -> Notice {
        let retained = state::read_checkpoint(&self.directory).unwrap();
        Notice {
            revision: retained.revision,
            digest: retained.digest,
        }
    }

    fn log_lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    fn address(&self) -> SocketAddr {
        self.server.as_ref().unwrap().address()
    }

    fn connect(&self) -> Connection {
        Connection::connect(self.address(), self.pin, WITHIN).unwrap()
    }

    /// The client's own session, or the reason the server gave for refusing it.
    fn open(&self, who: Who) -> Result<Session, ClientError> {
        Session::open(self.connect(), &who.identity(), &who.signer(), WITHIN)
    }

    /// A connection that has completed its session, for tests that go on
    /// to send frames the profile forbids.
    fn session(&self, who: Who) -> Connection {
        self.open(who).unwrap().into_connection()
    }

    fn stop(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.stop();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn operation(value: u64) -> OperationId {
    OperationId::parse(&number(value)).unwrap()
}

/// The request of a policy change: version three, signed for the revision and
/// digest of `at`.
fn bound_change(who: Who, operation_number: u64, at: Notice, action: V2Action) -> ChangeRequestV3 {
    let identity = who.identity();
    ChangeRequestV3 {
        request: DeviceRequestV2 {
            organization: identity.organization,
            actor: identity.principal,
            device: identity.device,
            credential: identity.credential,
            operation: operation(operation_number),
            base_revision: at.revision,
            action,
        },
        expected_digest: at.digest,
    }
}

fn submit_policy(who: Who, operation_number: u64, at: Notice, action: V2Action) -> Frame {
    let bytes = bound_change(who, operation_number, at, action).canonical_bytes();
    Frame::Submit {
        kind: REQUEST_BOUND_CHANGE,
        signature: who.key().sign(&bytes).to_bytes(),
        request: bytes,
    }
}

fn own_device(enabled: bool) -> V2Action {
    V2Action::SetOwnAdditionalDevice {
        principal: PrincipalId::parse(&number(2)).unwrap(),
        enabled,
    }
}

fn submit_revocation(operation_number: u64, at: Notice, target: (u64, u64)) -> Frame {
    let identity = Who::First.identity();
    let request = RevocationRequestV2 {
        request: RevocationRequest {
            organization: identity.organization,
            actor: identity.principal,
            device: identity.device,
            credential: identity.credential,
            operation: operation(operation_number),
            base_revision: at.revision,
            target_device: DeviceId::parse(&number(target.0)).unwrap(),
            target_credential: CredentialId::parse(&number(target.1)).unwrap(),
        },
        expected_digest: at.digest,
    };
    let bytes = request.canonical_bytes();
    Frame::Submit {
        kind: REQUEST_BOUND_REVOCATION,
        signature: Who::First.key().sign(&bytes).to_bytes(),
        request: bytes,
    }
}

fn outcome(frame: Frame) -> Verdict {
    match frame {
        Frame::Outcome(verdict) => verdict,
        other => panic!("expected Outcome, got {:?}", other.kind()),
    }
}

const WITHIN: Duration = Duration::from_secs(5);

/// What the tests do with a bare connection.
trait Frames {
    fn recv(&mut self) -> Frame;
    fn challenge(&mut self) -> [u8; 32];
    /// The signature the profile asks for, over the given channel and
    /// challenge, which a test may take from somewhere else on purpose.
    fn sign(
        &self,
        who: &Identity,
        key: &SigningKey,
        exporter: &[u8; 32],
        challenge: &[u8; 32],
    ) -> [u8; 64];
    fn authenticate_with(&mut self, who: &Identity, signature: [u8; 64]);
    /// True once the server has said all it will say and closed.
    fn is_closed(&mut self) -> bool;
}

impl Frames for Connection {
    fn recv(&mut self) -> Frame {
        match self.recv_within(WITHIN) {
            Ok(Received::Frame(frame)) => frame,
            Ok(Received::Elapsed) => panic!("no frame arrived"),
            Err(error) => panic!("the connection ended: {error:?}"),
        }
    }

    fn challenge(&mut self) -> [u8; 32] {
        match self.recv() {
            Frame::Challenge(challenge) => challenge,
            other => panic!("expected Challenge, got {:?}", other.kind()),
        }
    }

    fn sign(
        &self,
        who: &Identity,
        key: &SigningKey,
        exporter: &[u8; 32],
        challenge: &[u8; 32],
    ) -> [u8; 64] {
        let message = SessionTranscript {
            organization: &who.organization,
            principal: &who.principal,
            device: &who.device,
            credential: &who.credential,
            pin: &self.pin(),
            channel_binding: exporter,
            challenge,
        }
        .message();
        key.sign(&message).to_bytes()
    }

    fn authenticate_with(&mut self, who: &Identity, signature: [u8; 64]) {
        self.send(&Frame::Authenticate(Authenticate {
            organization: who.organization.clone(),
            principal: who.principal.clone(),
            device: who.device.clone(),
            credential: who.credential.clone(),
            signature,
        }))
        .unwrap();
    }

    fn is_closed(&mut self) -> bool {
        self.recv_within(WITHIN).is_err()
    }
}

fn expect_close(client: &mut Connection, reason: CloseReason) {
    match client.recv() {
        Frame::Close(found) => assert_eq!(found, reason),
        other => panic!("expected Close, got {:?}", other.kind()),
    }
    assert!(client.is_closed());
}

fn reported(verdict: Verdict) -> Notice {
    match verdict {
        Verdict::Admitted(notice)
        | Verdict::ExactRetry(notice)
        | Verdict::Conflict(notice)
        | Verdict::Refused(notice)
        | Verdict::Unavailable(notice) => notice,
        Verdict::CommitUnknown => panic!("commit-unknown carries no revision"),
    }
}

fn revision(verdict: Verdict) -> u64 {
    reported(verdict).revision
}

#[test]
fn a_client_with_the_right_pin_reaches_a_session() {
    let harness = Harness::start();
    let client = harness.connect();
    assert_eq!(client.selected_alpn(), Some(ALPN));
    let session = Session::open(client, &Who::First.identity(), &Who::First.signer(), WITHIN);
    assert_eq!(session.unwrap().opening().revision, 0);
}

#[test]
fn a_client_with_the_wrong_pin_stops_before_any_frame() {
    let harness = Harness::start();
    let wrong = Pin::from_digest([7; 32]);
    assert!(Connection::connect(harness.address(), wrong, WITHIN).is_err());
}

#[test]
fn every_connection_runs_a_full_handshake_even_for_a_peer_that_asks_for_resumption() {
    let harness = Harness::start();
    let asks = Hooks::new(harness.pin, true, &[ALPN], true);
    for _ in 0..3 {
        let mut client = asks.connect(harness.address(), WITHIN).unwrap();
        assert_eq!(client.handshake_kind(), Some(HandshakeKind::Full));
        // Anything the server sent to resume with arrives before the first frame.
        let _ = client.challenge();
    }
}

#[test]
fn every_authentication_refusal_ends_in_the_same_close() {
    let harness = Harness::start();
    let mut admin = harness.session(Who::First);
    // Take the second device out so that its binding is known but dead.
    admin
        .send(&submit_revocation(50, harness.at(), (6, 7)))
        .unwrap();
    assert_eq!(revision(outcome(admin.recv())), 1);

    let unknown = Identity {
        device: DeviceId::parse(&number(99)).unwrap(),
        ..Who::First.identity()
    };
    let other_organization = Identity {
        organization: OrganizationId::parse(&number(98)).unwrap(),
        ..Who::First.identity()
    };
    let cases: Vec<(Identity, SigningKey, bool)> = vec![
        (unknown, Who::First.key(), true),
        (other_organization, Who::First.key(), true),
        (Who::Second.identity(), Who::Second.key(), true),
        // Principal 10 was never added.
        (Who::Third.identity(), Who::Third.key(), true),
        // A signature made over another connection's channel.
        (Who::First.identity(), Who::First.key(), false),
    ];
    let elsewhere = harness.connect();
    let foreign_channel = elsewhere.exporter().unwrap();
    for (identity, key, matching) in cases {
        let mut client = harness.connect();
        let challenge = client.challenge();
        let exporter = if matching {
            client.exporter().unwrap()
        } else {
            foreign_channel
        };
        let signature = client.sign(&identity, &key, &exporter, &challenge);
        client.authenticate_with(&identity, signature);
        expect_close(&mut client, CloseReason::AuthenticationRefused);
    }
}

#[test]
fn a_signature_over_the_wrong_challenge_is_refused() {
    let harness = Harness::start();
    let mut client = harness.connect();
    let _ = client.challenge();
    let who = Who::First.identity();
    let signature = client.sign(
        &who,
        &Who::First.key(),
        &client.exporter().unwrap(),
        &[9; 32],
    );
    client.authenticate_with(&who, signature);
    expect_close(&mut client, CloseReason::AuthenticationRefused);
}

#[test]
fn two_sessions_against_the_same_predecessor_get_admitted_and_conflict() {
    let harness = Harness::start();
    let mut first = harness.session(Who::First);
    let mut second = harness.session(Who::Second);
    let start = harness.at();
    first
        .send(&submit_policy(Who::First, 60, start, own_device(true)))
        .unwrap();
    let admitted = outcome(first.recv());
    assert!(matches!(admitted, Verdict::Admitted(_)));
    assert_eq!(revision(admitted), 1);
    // The other session is told, and its own request is now stale.
    assert!(matches!(second.recv(), Frame::Advanced(notice) if notice.revision == 1));
    second
        .send(&submit_policy(Who::Second, 61, start, own_device(true)))
        .unwrap();
    let stale = outcome(second.recv());
    assert!(matches!(stale, Verdict::Conflict(_)));
    assert_eq!(revision(stale), 1);
}

#[test]
fn an_exact_retry_a_refusal_and_changed_bytes_get_their_own_codes() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    let start = harness.at();
    let request = submit_policy(Who::First, 70, start, own_device(true));
    client.send(&request).unwrap();
    let first = reported(outcome(client.recv()));
    assert_eq!(first.revision, 1);
    // The same bytes again: an exact retry, at the checkpoint it was admitted.
    client.send(&request).unwrap();
    let retry = outcome(client.recv());
    assert!(matches!(retry, Verdict::ExactRetry(_)));
    assert_eq!(reported(retry), first);
    // Move on, then retry the first one: still reported at its own checkpoint.
    client
        .send(&submit_policy(Who::First, 71, first, own_device(false)))
        .unwrap();
    let second = reported(outcome(client.recv()));
    assert_eq!(second.revision, 2);
    client.send(&request).unwrap();
    assert_eq!(reported(outcome(client.recv())), first);
    // The same operation with other bytes is refused, at the current checkpoint.
    client
        .send(&submit_policy(Who::First, 70, second, own_device(false)))
        .unwrap();
    let changed = outcome(client.recv());
    assert!(matches!(changed, Verdict::Refused(_)));
    assert_eq!(reported(changed), second);
    // A request that speaks for another device is refused and the session lives.
    client
        .send(&submit_policy(Who::Second, 72, second, own_device(true)))
        .unwrap();
    assert!(matches!(outcome(client.recv()), Verdict::Refused(_)));
    client.send(&Frame::Query).unwrap();
    assert!(matches!(client.recv(), Frame::Session(notice) if notice.revision == 2));
}

#[test]
fn a_request_of_an_unknown_kind_or_that_does_not_decode_is_refused_and_the_session_stays() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    for kind in [
        9,
        REQUEST_POLICY,
        REQUEST_REVOCATION,
        REQUEST_BOUND_CHANGE,
        REQUEST_BOUND_REVOCATION,
    ] {
        let request = vec![1_u8; 20];
        client
            .send(&Frame::Submit {
                kind,
                request,
                signature: [0; 64],
            })
            .unwrap();
        assert!(matches!(outcome(client.recv()), Verdict::Refused(_)));
    }
    client.send(&Frame::Query).unwrap();
    assert!(matches!(client.recv(), Frame::Session(_)));
}

static COMMIT_LOST: AtomicBool = AtomicBool::new(false);
static REOPEN_OPEN: AtomicBool = AtomicBool::new(false);

fn drop_the_commit_once(point: FaultPoint) -> bool {
    point == FaultPoint::AfterCommit && !COMMIT_LOST.swap(true, Ordering::SeqCst)
}

#[test]
fn an_unknown_commit_closes_all_sessions_and_a_retry_reconciles_it() {
    let harness = Harness::build(Plan {
        hook: Some(drop_the_commit_once),
        reopen_gate: Some(&REOPEN_OPEN),
        ..Plan::default()
    });
    let mut author = harness.session(Who::First);
    let mut watcher = harness.session(Who::Second);
    let request = submit_policy(Who::First, 80, harness.at(), own_device(true));
    author.send(&request).unwrap();
    assert!(matches!(outcome(author.recv()), Verdict::CommitUnknown));
    expect_close(&mut author, CloseReason::ServerUnavailable);
    expect_close(&mut watcher, CloseReason::ServerUnavailable);
    // While the store is being read again, a newcomer is told to go away.
    let mut newcomer = harness.connect();
    let challenge = newcomer.challenge();
    let who = Who::First.identity();
    let signature = newcomer.sign(
        &who,
        &Who::First.key(),
        &newcomer.exporter().unwrap(),
        &challenge,
    );
    newcomer.authenticate_with(&who, signature);
    expect_close(&mut newcomer, CloseReason::ServerUnavailable);
    REOPEN_OPEN.store(true, Ordering::SeqCst);
    // Once it is back, the same bytes settle what happened.
    let mut again = retry_session(&harness, Who::First);
    again.send(&request).unwrap();
    let confirmed = outcome(again.recv());
    assert!(
        matches!(confirmed, Verdict::ExactRetry(_)),
        "the commit had admitted_at"
    );
    assert_eq!(revision(confirmed), 1);
}

/// Sessions are refused until the reopened store is ready.
fn retry_session(harness: &Harness, who: Who) -> Connection {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(session) = harness.open(who) {
            return session.into_connection();
        }
        assert!(Instant::now() < until, "the store never came back");
        std::thread::sleep(Duration::from_millis(50));
    }
}

static HOLD: AtomicBool = AtomicBool::new(true);
static HELD: AtomicBool = AtomicBool::new(false);

fn hold_after_insert(point: FaultPoint) -> bool {
    if point == FaultPoint::AfterInsert {
        HELD.store(true, Ordering::SeqCst);
        while HOLD.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    false
}

#[test]
fn a_second_submit_before_the_outcome_and_a_stop_during_an_admission() {
    let mut harness = Harness::build(Plan {
        hook: Some(hold_after_insert),
        ..Plan::default()
    });
    let mut client = harness.session(Who::First);
    let mut extra = harness.session(Who::Second);
    let start = harness.at();
    client
        .send(&submit_policy(Who::First, 90, start, own_device(true)))
        .unwrap();
    while !HELD.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The admission is stuck in the store, so this session's first `Submit`
    // has no Outcome yet and its second one breaks the profile.
    extra
        .send(&submit_policy(Who::Second, 91, start, own_device(true)))
        .unwrap();
    extra
        .send(&submit_policy(Who::Second, 92, start, own_device(true)))
        .unwrap();
    expect_close(&mut extra, CloseReason::ProtocolViolation);
    // Stopping the server waits for the admission and still reports it.
    let stop_thread = std::thread::spawn(move || {
        harness.stop();
        harness
    });
    std::thread::sleep(Duration::from_millis(200));
    HOLD.store(false, Ordering::SeqCst);
    assert!(matches!(outcome(client.recv()), Verdict::Admitted(_)));
    expect_close(&mut client, CloseReason::ServerUnavailable);
    let _harness = stop_thread.join().unwrap();
}

#[test]
fn a_session_is_closed_before_advanced_when_its_credential_is_revoked() {
    let harness = Harness::start();
    let mut admin = harness.session(Who::First);
    let mut watcher = harness.session(Who::First);
    let mut revoked = harness.session(Who::Second);
    admin
        .send(&submit_revocation(100, harness.at(), (6, 7)))
        .unwrap();
    assert!(matches!(outcome(admin.recv()), Verdict::Admitted(_)));
    // The closed session gets that close and nothing else.
    expect_close(&mut revoked, CloseReason::AuthenticationRefused);
    assert!(matches!(watcher.recv(), Frame::Advanced(notice) if notice.revision == 1));
}

#[test]
fn revoking_a_principal_closes_its_sessions() {
    let harness = Harness::start();
    let mut admin = harness.session(Who::First);
    let added = V2Action::Classic(Action::AddPrincipal {
        principal: PrincipalId::parse(&number(10)).unwrap(),
    });
    admin
        .send(&submit_policy(Who::First, 110, harness.at(), added))
        .unwrap();
    let added_at = reported(outcome(admin.recv()));
    assert_eq!(added_at.revision, 1);
    let mut member = harness.session(Who::Third);
    let revoked = V2Action::Classic(Action::RevokePrincipal {
        principal: PrincipalId::parse(&number(10)).unwrap(),
    });
    admin
        .send(&submit_policy(Who::First, 111, added_at, revoked))
        .unwrap();
    assert!(matches!(outcome(admin.recv()), Verdict::Admitted(_)));
    expect_close(&mut member, CloseReason::AuthenticationRefused);
    // And it cannot come back.
    assert_eq!(
        harness.open(Who::Third).err(),
        Some(ClientError::Closed(CloseReason::AuthenticationRefused))
    );
}

#[test]
fn malformed_frames_close_with_a_protocol_violation() {
    let harness = Harness::start();
    let notice = Notice {
        revision: 0,
        digest: [0; 32],
    };
    let mut wrong_length = vec![4, 0, 0, 77, 2, 0, 20];
    wrong_length.extend_from_slice(&[0; 74]);
    let cases: Vec<Vec<u8>> = vec![
        // A payload above the limit, announced and never sent.
        vec![4, 0, 0x40, 0x01],
        // A `Submit` whose request length disagrees with the payload.
        wrong_length,
        // An unknown type, a reserved byte and a wrong fixed size.
        vec![99, 0, 0, 0],
        vec![6, 1, 0, 0],
        vec![6, 0, 0, 1, 0],
        // Frames only the server may send.
        Frame::Advanced(notice).encode().unwrap(),
        Frame::Challenge([0; 32]).encode().unwrap(),
    ];
    for bytes in cases {
        let mut client = harness.session(Who::First);
        client.send_raw(&bytes).unwrap();
        expect_close(&mut client, CloseReason::ProtocolViolation);
    }
    // A client frame other than `Authenticate` before `Session`.
    let mut early = harness.connect();
    let _ = early.challenge();
    early.send(&Frame::Query).unwrap();
    expect_close(&mut early, CloseReason::ProtocolViolation);
}

fn plain_connect(address: SocketAddr) -> TcpStream {
    TcpStream::connect(address).unwrap()
}

/// Reads until the server closes, returning how many bytes arrived, or
/// `None` if it went quiet instead.
fn read_until_closed(mut socket: TcpStream, within: Duration) -> Option<usize> {
    socket.set_read_timeout(Some(within)).unwrap();
    let mut seen = 0;
    let mut buffer = [0_u8; 256];
    loop {
        match socket.read(&mut buffer) {
            Ok(0) => return Some(seen),
            Ok(count) => seen += count,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => return Some(seen),
            Err(_) => return None,
        }
    }
}

#[test]
fn the_pre_session_limits_close_without_any_frame() {
    let harness = Harness::limited(Limits {
        pre_session: 2,
        per_source: 8,
        ..Limits::default()
    });
    let held: Vec<TcpStream> = (0..2).map(|_| plain_connect(harness.address())).collect();
    std::thread::sleep(Duration::from_millis(200));
    let over = plain_connect(harness.address());
    assert_eq!(read_until_closed(over, Duration::from_secs(5)), Some(0));
    drop(held);

    let harness = Harness::limited(Limits {
        pre_session: 64,
        per_source: 1,
        ..Limits::default()
    });
    let held = plain_connect(harness.address());
    std::thread::sleep(Duration::from_millis(200));
    let over = plain_connect(harness.address());
    assert_eq!(read_until_closed(over, Duration::from_secs(5)), Some(0));
    drop(held);
}

#[test]
fn a_connection_that_reached_session_stops_counting_against_the_pre_session_limit() {
    let harness = Harness::limited(Limits {
        pre_session: 1,
        per_source: 1,
        ..Limits::default()
    });
    let _first = harness.session(Who::First);
    let _second = harness.session(Who::Second);
}

#[test]
fn the_session_limit_closes_with_reason_three_after_authentication() {
    let harness = Harness::limited(Limits {
        sessions: 1,
        ..Limits::default()
    });
    let _first = harness.session(Who::First);
    assert_eq!(
        harness.open(Who::Second).err(),
        Some(ClientError::Closed(CloseReason::LimitExceeded))
    );
}

#[test]
fn the_time_to_session_is_enforced_before_and_after_tls() {
    let harness = Harness::limited(Limits {
        session_within: Duration::from_millis(400),
        ..Limits::default()
    });
    // No TLS at all: closed without a frame.
    let silent = plain_connect(harness.address());
    assert_eq!(read_until_closed(silent, Duration::from_secs(5)), Some(0));
    // TLS done, no `Authenticate`: `Close` 3.
    let mut client = harness.connect();
    let _ = client.challenge();
    expect_close(&mut client, CloseReason::LimitExceeded);
}

#[test]
fn a_connection_without_the_alpn_value_gets_no_frame() {
    let harness = Harness::start();
    // Offering nothing: the handshake completes and the server just closes.
    let offers_none = Hooks::new(harness.pin, false, &[], false);
    let mut client = offers_none.connect(harness.address(), WITHIN).unwrap();
    assert_eq!(client.selected_alpn(), None);
    assert!(client.recv_within(WITHIN).is_err());
    // Offering another value: the handshake itself fails.
    let offers_other = Hooks::new(harness.pin, false, &[b"other/1"], false);
    assert!(offers_other.connect(harness.address(), WITHIN).is_err());
}

#[test]
fn the_server_sends_ping_to_a_quiet_session_and_closes_one_that_does_not_answer() {
    let harness = Harness::limited(Limits {
        ping_after: Duration::from_millis(300),
        pong_within: Duration::from_millis(400),
        ..Limits::default()
    });
    let mut client = harness.session(Who::First);
    for _ in 0..2 {
        match client.recv() {
            Frame::Ping(bytes) => client.send(&Frame::Pong(bytes)).unwrap(),
            other => panic!("expected Ping, got {:?}", other.kind()),
        }
    }
    assert!(matches!(client.recv(), Frame::Ping(_)));
    expect_close(&mut client, CloseReason::LivenessTimeout);

    let mut wrong = harness.session(Who::First);
    assert!(matches!(wrong.recv(), Frame::Ping(_)));
    wrong.send(&Frame::Pong([0; 8])).unwrap();
    expect_close(&mut wrong, CloseReason::ProtocolViolation);

    let mut unexpected = harness.session(Who::First);
    unexpected.send(&Frame::Pong([1; 8])).unwrap();
    expect_close(&mut unexpected, CloseReason::ProtocolViolation);
}

#[test]
fn a_clean_client_close_ends_the_session() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    client.send(&Frame::Close(CloseReason::Normal)).unwrap();
    assert!(client.is_closed());
}

#[test]
fn the_tls_settings_are_the_profiles() {
    let provider = crypto();
    let suites: Vec<String> = provider
        .cipher_suites
        .iter()
        .map(|suite| format!("{:?}", suite.suite()))
        .collect();
    assert_eq!(
        suites,
        [
            "TLS13_AES_128_GCM_SHA256",
            "TLS13_AES_256_GCM_SHA384",
            "TLS13_CHACHA20_POLY1305_SHA256"
        ]
    );
    let groups: Vec<String> = provider
        .kx_groups
        .iter()
        .map(|group| format!("{:?}", group.name()))
        .collect();
    assert_eq!(groups, ["X25519", "secp256r1"]);
}

#[test]
fn the_pin_of_the_published_server_key_matches_the_profile() {
    // The profile's server seed wrapped in the private key form that `ring` reads.
    let seed = seed("202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f");
    let mut der = vec![
        0x30, 0x53, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&seed.to_bytes());
    der.extend_from_slice(&[0xa1, 0x23, 0x03, 0x21, 0x00]);
    der.extend_from_slice(&seed.verifying_key().to_bytes());
    let key = rcgen::KeyPair::try_from(der.as_slice()).unwrap();
    let certificate = rcgen::CertificateParams::new(Vec::<String>::new())
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let pin = spki_pin(certificate.der()).unwrap();
    assert_eq!(
        pin.display(),
        "g968-kame-zeay-z4v2-kd2h-jpch-575c-wjpt-s6k1-g3db-mcee-xn0y-svk0"
    );
}

#[test]
fn init_makes_a_private_identity_and_does_not_overwrite_it() {
    let directory = unique("vivac-init");
    let pin = state::init(&directory, None).unwrap();
    let key = directory.join("tls-key.der");
    assert_eq!(
        fs::metadata(&key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        identity::Identity::load(&directory).unwrap().pin().unwrap(),
        pin
    );
    assert!(state::init(&directory, None).is_err());
    assert_eq!(
        identity::Identity::load(&directory).unwrap().pin().unwrap(),
        pin
    );
    let _ = fs::remove_dir_all(&directory);
}

fn memory() -> (u64, u64) {
    let text = fs::read_to_string("/proc/self/status").unwrap();
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// Recorded, not enforced: the profile asks that the time and memory of
/// one serialized owner be measured before any service is offered.
#[test]
fn the_latency_and_memory_of_admission_are_recorded() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    let (before, _) = memory();
    let mut micros = Vec::new();
    let count = std::env::var("VIVAC_MEASURE_ADMISSIONS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(200);
    let mut at = harness.at();
    for index in 0..count {
        let frame = submit_policy(Who::First, 1000 + index, at, own_device(index % 2 == 0));
        let started = Instant::now();
        client.send(&frame).unwrap();
        let Verdict::Admitted(next) = outcome(client.recv()) else {
            panic!("expected an admission");
        };
        at = next;
        micros.push(started.elapsed().as_micros() as u64);
    }
    let (after, high_water) = memory();
    // The median of the first and of the last ten: what an admission costs
    // on a short history and on a long one.
    let median = |window: &[u64]| {
        let mut sorted = window.to_vec();
        sorted.sort_unstable();
        sorted[sorted.len() / 2]
    };
    let width = micros.len().min(10);
    let (early, late) = (
        median(&micros[..width]),
        median(&micros[micros.len() - width..]),
    );
    micros.sort_unstable();
    let at = |rank: f64| micros[((micros.len() as f64 * rank) as usize).min(micros.len() - 1)];
    let text = format!(
        "admissions {count}\nfirst_ten_p50_us {early} last_ten_p50_us {late}\nlatency_us p50 {} p90 {} p99 {} max {}\nrss_kb before {before} after {after} high_water {high_water}\n",
        at(0.5),
        at(0.9),
        at(0.99),
        micros[micros.len() - 1]
    );
    let path: &Path = &std::env::temp_dir().join("vivac-admission-measurement.txt");
    fs::write(path, &text).unwrap();
    println!("{text}recorded in {}", path.display());
}

#[test]
fn a_stored_head_the_owner_did_not_write_stops_admissions_until_it_reads_the_store_again() {
    let harness = Harness::build(Plan {
        shared: true,
        ..Plan::default()
    });
    let store = harness.directory.join("store");
    let mut author = harness.session(Who::First);
    author
        .send(&submit_policy(
            Who::First,
            90,
            harness.at(),
            own_device(true),
        ))
        .unwrap();
    let first = reported(outcome(author.recv()));
    assert_eq!(first.revision, 1);
    crate::durable::execute_behind(&store, "UPDATE meta SET revision=revision+1").unwrap();
    author
        .send(&submit_policy(Who::First, 91, first, own_device(false)))
        .unwrap();
    assert!(matches!(outcome(author.recv()), Verdict::Unavailable(_)));
    expect_close(&mut author, CloseReason::ServerUnavailable);
    assert_eq!(
        state::read_checkpoint(&harness.directory).unwrap().revision,
        1
    );
    // Replaying the whole history refuses the diverged head, and accepts the real one.
    assert!(harness.open(Who::First).is_err());
    crate::durable::execute_behind(&store, "UPDATE meta SET revision=revision-1").unwrap();
    let mut again = retry_session(&harness, Who::First);
    again
        .send(&submit_policy(Who::First, 91, first, own_device(false)))
        .unwrap();
    assert_eq!(revision(outcome(again.recv())), 2);
}

#[test]
fn while_the_owner_runs_no_other_connection_can_write_to_the_store() {
    let harness = Harness::start();
    let store = harness.directory.join("store");
    assert!(crate::durable::execute_behind(&store, "BEGIN IMMEDIATE").is_err());
    first_admission(&harness);
    assert!(crate::durable::execute_behind(&store, "BEGIN IMMEDIATE").is_err());
}

fn first_admission(harness: &Harness) {
    let mut client = harness.session(Who::First);
    client
        .send(&submit_policy(
            Who::First,
            200,
            harness.at(),
            own_device(true),
        ))
        .unwrap();
    assert_eq!(revision(outcome(client.recv())), 1);
}

fn session_revision(harness: &Harness) -> u64 {
    harness.open(Who::First).unwrap().opening().revision
}

#[test]
fn a_restart_keeps_the_revision_and_retains_each_admission() {
    let mut harness = Harness::start();
    first_admission(&harness);
    assert_eq!(
        state::read_checkpoint(&harness.directory).unwrap().revision,
        1
    );
    harness.restart().unwrap();
    assert_eq!(session_revision(&harness), 1);
}

#[test]
fn an_older_copy_of_the_store_is_refused_at_start() {
    let mut harness = Harness::start();
    let database = harness.directory.join("store").join("authority.sqlite3");
    let bootstrap = state::read_checkpoint(&harness.directory).unwrap();
    harness.stop();
    let old = fs::read(&database).unwrap();
    harness.server = Some(Harness::launch(&harness.directory, Plan::default()).unwrap());
    first_admission(&harness);
    harness.stop();
    fs::write(&database, &old).unwrap();
    assert!(Harness::launch(&harness.directory, Plan::default()).is_err());
    // The copy itself is sound: it starts when nothing newer was retained.
    state::write_checkpoint(&harness.directory, bootstrap).unwrap();
    assert!(Harness::launch(&harness.directory, Plan::default()).is_ok());
}

#[test]
fn a_retained_checkpoint_from_another_history_is_refused() {
    let mut harness = Harness::start();
    first_admission(&harness);
    harness.stop();
    let mut forged = state::read_checkpoint(&harness.directory).unwrap();
    forged.digest[0] ^= 1;
    state::write_checkpoint(&harness.directory, forged).unwrap();
    assert!(Harness::launch(&harness.directory, Plan::default()).is_err());
    fs::remove_file(harness.directory.join("checkpoint")).unwrap();
    assert!(Harness::launch(&harness.directory, Plan::default()).is_err());
}

#[test]
fn a_store_newer_than_the_retained_checkpoint_starts_and_is_accepted() {
    let mut harness = Harness::start();
    let bootstrap = state::read_checkpoint(&harness.directory).unwrap();
    first_admission(&harness);
    harness.stop();
    // The process died after the commit and before the write.
    state::write_checkpoint(&harness.directory, bootstrap).unwrap();
    harness.server = Some(Harness::launch(&harness.directory, Plan::default()).unwrap());
    assert_eq!(session_revision(&harness), 1);
    assert_eq!(
        state::read_checkpoint(&harness.directory).unwrap().revision,
        1
    );
}

fn parts(frame: Frame) -> (u8, Vec<u8>, [u8; 64]) {
    match frame {
        Frame::Submit {
            kind,
            request,
            signature,
        } => (kind, request, signature),
        other => panic!("expected Submit, got {:?}", other.kind()),
    }
}

#[test]
fn a_client_session_can_submit_query_and_poll() {
    let harness = Harness::start();
    let mut author = harness.open(Who::First).unwrap();
    let mut watcher = harness.open(Who::Second).unwrap();
    let start = author.newest();
    let (kind, request, signature) = parts(submit_policy(Who::First, 300, start, own_device(true)));
    let admitted = author
        .submit(kind, request.clone(), signature, WITHIN)
        .unwrap();
    assert_eq!(revision(admitted), 1);
    assert!(matches!(admitted, Verdict::Admitted(_)));
    assert_eq!(watcher.poll(WITHIN).unwrap().map(|n| n.revision), Some(1));
    let retry = author.submit(kind, request, signature, WITHIN).unwrap();
    assert!(matches!(retry, Verdict::ExactRetry(_)));
    assert_eq!(author.query().unwrap().revision, 1);
    // This session built its request on revision 0, which is no longer current.
    let (kind, request, signature) =
        parts(submit_policy(Who::Second, 301, start, own_device(true)));
    let stale = watcher.submit(kind, request, signature, WITHIN).unwrap();
    assert!(matches!(stale, Verdict::Conflict(_)));
    author.close();
    watcher.close();
}

#[test]
fn the_client_session_answers_the_servers_ping_by_itself() {
    let harness = Harness::limited(Limits {
        ping_after: Duration::from_millis(300),
        pong_within: Duration::from_millis(400),
        ..Limits::default()
    });
    let mut session = harness.open(Who::First).unwrap();
    // Long enough for the server to ask twice, and to give up had nobody answered.
    assert_eq!(session.poll(Duration::from_millis(1500)).unwrap(), None);
    assert_eq!(session.query().unwrap().revision, 0);
}

#[test]
fn a_client_session_is_closed_when_its_credential_is_revoked() {
    let harness = Harness::start();
    let mut admin = harness.open(Who::First).unwrap();
    let mut revoked = harness.open(Who::Second).unwrap();
    let start = admin.newest();
    let (kind, request, signature) = parts(submit_revocation(310, start, (6, 7)));
    let verdict = admin.submit(kind, request, signature, WITHIN).unwrap();
    assert!(matches!(verdict, Verdict::Admitted(_)));
    assert_eq!(
        revoked.poll(WITHIN).err(),
        Some(ClientError::Closed(CloseReason::AuthenticationRefused))
    );
}

/// The same request of the earlier transport version, signed as that version asks.
fn earlier_version_requests(start: Notice) -> Vec<Frame> {
    let identity = Who::First.identity();
    let policy = DeviceRequestV2 {
        organization: identity.organization.clone(),
        actor: identity.principal.clone(),
        device: identity.device.clone(),
        credential: identity.credential.clone(),
        operation: operation(400),
        base_revision: start.revision,
        action: own_device(true),
    }
    .canonical_bytes();
    let revocation = RevocationRequest {
        organization: identity.organization,
        actor: identity.principal,
        device: identity.device,
        credential: identity.credential,
        operation: operation(401),
        base_revision: start.revision,
        target_device: DeviceId::parse(&number(6)).unwrap(),
        target_credential: CredentialId::parse(&number(7)).unwrap(),
    }
    .canonical_bytes();
    [(REQUEST_POLICY, policy), (REQUEST_REVOCATION, revocation)]
        .into_iter()
        .map(|(kind, request)| Frame::Submit {
            kind,
            signature: Who::First.key().sign(&request).to_bytes(),
            request,
        })
        .collect()
}

#[test]
fn the_server_offers_one_protocol_name_and_refuses_the_earlier_version() {
    let harness = Harness::start();
    assert_eq!(ALPN, b"vivac-team/2");
    // A client of the earlier version offers only its own name: no handshake.
    let earlier = Hooks::new(harness.pin, false, &[b"vivac-team/1"], false);
    assert!(earlier.connect(harness.address(), WITHIN).is_err());
    // Offering both still lands on the one name the server has.
    let both = Hooks::new(harness.pin, false, &[b"vivac-team/1", ALPN], true);
    let client = both.connect(harness.address(), WITHIN).unwrap();
    assert_eq!(client.selected_alpn(), Some(ALPN));
}

#[test]
fn requests_of_the_earlier_kinds_get_code_three_even_when_they_would_be_valid() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    let start = harness.at();
    for request in earlier_version_requests(start) {
        client.send(&request).unwrap();
        let verdict = outcome(client.recv());
        assert!(matches!(verdict, Verdict::Refused(_)));
        assert_eq!(reported(verdict), start);
    }
    assert_eq!(harness.at(), start);
    assert!(harness.log_lines().is_empty());
    // The same operation, in the version-two kind, is a new operation.
    client
        .send(&submit_policy(Who::First, 400, start, own_device(true)))
        .unwrap();
    assert_eq!(revision(outcome(client.recv())), 1);
    // Bytes of one version-two kind under the other kind are not read as it.
    let at = harness.at();
    let (_, change, signature) = parts(submit_policy(Who::First, 402, at, own_device(true)));
    client
        .send(&Frame::Submit {
            kind: REQUEST_BOUND_REVOCATION,
            request: change,
            signature,
        })
        .unwrap();
    assert!(matches!(outcome(client.recv()), Verdict::Refused(_)));
    assert_eq!(harness.at(), at);
}

/// A digest that no history of this server has.
fn other_digest(at: Notice) -> Notice {
    let mut digest = at.digest;
    digest[0] ^= 0x80;
    Notice {
        revision: at.revision,
        digest,
    }
}

#[test]
fn a_request_signed_for_another_digest_gets_code_three_and_the_log_says_why() {
    let harness = Harness::start();
    let mut client = harness.session(Who::First);
    let start = harness.at();
    // At the current revision: the fork the client can recognise.
    let at_current = other_digest(start);
    client
        .send(&submit_policy(
            Who::First,
            410,
            at_current,
            own_device(true),
        ))
        .unwrap();
    let verdict = outcome(client.recv());
    assert!(matches!(verdict, Verdict::Refused(_)));
    assert_eq!(reported(verdict), start);
    assert_eq!(harness.log_lines().len(), 1);
    assert_eq!(harness.at(), start);

    // After a step, the old revision with a digest it never had: stale, and a fork.
    client
        .send(&submit_policy(Who::First, 411, start, own_device(true)))
        .unwrap();
    let first = reported(outcome(client.recv()));
    assert_eq!(first.revision, 1);
    client
        .send(&submit_policy(
            Who::First,
            412,
            at_current,
            own_device(false),
        ))
        .unwrap();
    let stale = outcome(client.recv());
    assert!(matches!(stale, Verdict::Refused(_)), "not a conflict");
    assert_eq!(reported(stale), first);
    assert_eq!(harness.log_lines().len(), 2);

    // A revision the store has not reached, with any digest.
    let beyond = Notice {
        revision: 5,
        digest: first.digest,
    };
    client
        .send(&submit_policy(Who::First, 413, beyond, own_device(false)))
        .unwrap();
    let future = outcome(client.recv());
    assert!(matches!(future, Verdict::Refused(_)));
    assert_eq!(reported(future), first);
    assert_eq!(harness.log_lines().len(), 3);
    assert_eq!(harness.at(), first);

    // Each line names the reason and the count, and nothing of the request.
    let lines = harness.log_lines();
    for (index, line) in lines.iter().enumerate() {
        assert!(line.contains("another history"), "{line}");
        assert!(
            line.ends_with(&format!("since start: {})", index + 1)),
            "{line}"
        );
        for secret in [
            hex(&at_current.digest),
            hex(&first.digest),
            hex(&start.digest),
        ] {
            assert!(!line.contains(&secret), "{line}");
        }
        assert!(
            !line.contains(&number(413)) && !line.contains(&number(2)),
            "{line}"
        );
    }

    // Refusals that are not forks are not logged as forks: a conflict, a
    // changed repeat of an operation and another device's request.
    client
        .send(&submit_policy(Who::First, 414, start, own_device(false)))
        .unwrap();
    assert!(matches!(outcome(client.recv()), Verdict::Conflict(_)));
    client
        .send(&submit_policy(Who::First, 411, first, own_device(false)))
        .unwrap();
    assert!(matches!(outcome(client.recv()), Verdict::Refused(_)));
    client
        .send(&submit_policy(Who::Second, 415, first, own_device(true)))
        .unwrap();
    assert!(matches!(outcome(client.recv()), Verdict::Refused(_)));
    assert_eq!(harness.log_lines().len(), 3);
}

#[test]
fn a_client_that_signed_for_another_digest_stops_and_the_store_holds_nothing_of_it() {
    let harness = Harness::start();
    let mut session = harness.open(Who::First).unwrap();
    let start = session.newest();
    assert_eq!(start, harness.at());
    // What a coordinator that showed this client another history would have
    // got: a signature over a digest the store does not hold.
    let shown = other_digest(start);
    let (kind, request, signature) = parts(submit_policy(Who::First, 420, shown, own_device(true)));
    assert_eq!(
        session.submit(kind, request, signature, WITHIN).err(),
        Some(ClientError::Fork)
    );
    // The session is over, nothing was admitted and the one signature is the only one.
    assert_eq!(session.query().err(), Some(ClientError::Lost));
    assert_eq!(harness.at(), start);
    assert_eq!(harness.log_lines().len(), 1);
    // The same device signs again from the real notice, on a new session, and is admitted.
    let mut again = harness.open(Who::First).unwrap();
    let real = again.newest();
    assert_eq!(real, start);
    let (kind, request, signature) = parts(submit_policy(Who::First, 421, real, own_device(true)));
    let verdict = again.submit(kind, request, signature, WITHIN).unwrap();
    assert!(matches!(verdict, Verdict::Admitted(_)));
    assert_eq!(revision(verdict), 1);
}

#[test]
fn a_stale_fork_reaches_the_client_as_an_ordinary_refusal() {
    let harness = Harness::start();
    let mut session = harness.open(Who::First).unwrap();
    let start = session.newest();
    let (kind, request, signature) = parts(submit_policy(Who::First, 430, start, own_device(true)));
    assert!(matches!(
        session.submit(kind, request, signature, WITHIN).unwrap(),
        Verdict::Admitted(_)
    ));
    // The answer names the current revision, not the one signed for: the
    // client cannot tell a fork from a policy refusal, and does not claim to.
    let (kind, request, signature) = parts(submit_policy(
        Who::First,
        431,
        other_digest(start),
        own_device(false),
    ));
    let verdict = session.submit(kind, request, signature, WITHIN).unwrap();
    assert!(matches!(verdict, Verdict::Refused(_)));
    assert_eq!(revision(verdict), 1);
}

#[test]
fn an_exact_retry_reports_what_happened_to_a_request() {
    let harness = Harness::start();
    let start = harness.at();
    let mut first = harness.open(Who::First).unwrap();
    // This one is sent, and its answer is treated as lost: the session goes away.
    let (kind, sent, sent_signature) =
        parts(submit_policy(Who::First, 440, start, own_device(true)));
    let admitted = first
        .submit(kind, sent.clone(), sent_signature, WITHIN)
        .unwrap();
    let admitted_at = reported(admitted);
    drop(first);
    // This one is built and never sent.
    let (kind, pending, pending_signature) = parts(submit_policy(
        Who::First,
        441,
        admitted_at,
        own_device(false),
    ));

    let mut second = harness.open(Who::First).unwrap();
    // Code 1: the first attempt was admitted, at the checkpoint it made.
    let retry = second
        .submit(kind, sent.clone(), sent_signature, WITHIN)
        .unwrap();
    assert!(matches!(retry, Verdict::ExactRetry(_)));
    assert_eq!(reported(retry), admitted_at);
    // Code 0: it was not admitted, and it is now.
    let verdict = second
        .submit(kind, pending.clone(), pending_signature, WITHIN)
        .unwrap();
    assert!(matches!(verdict, Verdict::Admitted(_)));
    let now = reported(verdict);
    assert_eq!(now.revision, 2);
    // Code 2: a request built for a revision the history has moved past is stale.
    let (kind, behind, behind_signature) = parts(submit_policy(
        Who::First,
        442,
        admitted_at,
        own_device(true),
    ));
    let verdict = second
        .submit(kind, behind.clone(), behind_signature, WITHIN)
        .unwrap();
    assert!(matches!(verdict, Verdict::Conflict(_)));
    assert_eq!(reported(verdict), now);
    // Code 3: one signed for a history this store does not have is refused, and
    // asking again changes nothing.
    let (kind, forked, forked_signature) = parts(submit_policy(
        Who::First,
        443,
        other_digest(now),
        own_device(true),
    ));
    for _ in 0..2 {
        let verdict = second
            .submit(kind, forked.clone(), forked_signature, WITHIN)
            .err();
        assert_eq!(verdict, Some(ClientError::Fork));
        second = harness.open(Who::First).unwrap();
    }
    assert_eq!(harness.at(), now);
    // The stale request is still stale, and the admitted ones still answer code 1.
    let again = second
        .submit(kind, behind, behind_signature, WITHIN)
        .unwrap();
    assert!(matches!(again, Verdict::Conflict(_)));
    let repeat = second
        .submit(kind, pending, pending_signature, WITHIN)
        .unwrap();
    assert!(matches!(repeat, Verdict::ExactRetry(_)));
    assert_eq!(reported(repeat), now);
}

#[test]
fn init_with_a_fixture_makes_a_store_of_format_six() {
    use crate::durable::{AuthorityStoreBound, AuthorityStoreRegistered};

    let mut harness = Harness::start();
    harness.stop();
    let trust = super::fixture::parse(&trust_text()).unwrap();
    let bound = trust.bound_bootstrap_checkpoint().unwrap();
    let registered = trust.bootstrap_checkpoint().unwrap();
    assert_ne!(bound, registered);
    assert_eq!(harness.at().digest, bound.digest);
    let directory = harness.directory.join("store");
    let open = |expected| {
        let root = fs::File::open(&directory).unwrap();
        (root, expected)
    };
    // It is not a format-four store, and a format-six reader opens it.
    let (root, expected) = open(bound);
    assert!(AuthorityStoreRegistered::open_existing(root.into(), trust.clone(), expected).is_err());
    let (root, expected) = open(bound);
    assert!(AuthorityStoreBound::open_existing(root.into(), trust, expected).is_ok());
}
