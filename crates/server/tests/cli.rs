//! The command line of `vivac-server`, run as a process.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::{Command, Output};

fn server() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vivac-server"))
}

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("vivac-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    path
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn is_pin(line: &str) -> bool {
    let groups: Vec<&str> = line.split('-').collect();
    groups.len() == 13
        && groups.iter().all(|group| {
            group.len() == 4
                && group
                    .bytes()
                    .all(|byte| b"0123456789abcdefghjkmnpqrstvwxyz".contains(&byte))
        })
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

#[test]
fn init_prints_only_the_pin_and_refuses_to_run_twice() {
    let state = scratch("init");
    let first = server()
        .args(["init", "--state"])
        .arg(&state)
        .output()
        .unwrap();
    assert_eq!(code(&first), 0);
    let printed = text(&first.stdout);
    assert!(is_pin(printed.trim_end()), "unexpected output: {printed}");
    assert_eq!(printed.matches('\n').count(), 1);
    assert!(first.stderr.is_empty());

    let second = server()
        .args(["init", "--state"])
        .arg(&state)
        .output()
        .unwrap();
    assert_eq!(code(&second), 1);
    assert!(second.stdout.is_empty());
    assert!(text(&second.stderr).contains("already has a TLS identity"));
    let _ = std::fs::remove_dir_all(&state);
}

#[test]
fn bad_usage_is_rejected_with_status_two() {
    let state = scratch("usage");
    let cases: Vec<Vec<&str>> = vec![
        vec![],
        vec!["serve"],
        vec!["init"],
        vec!["run", "--state", "x"],
        vec!["run", "--state", "x", "--listen", "not-an-address"],
        vec![
            "run",
            "--state",
            "x",
            "--listen",
            "127.0.0.1:0",
            "--ping-secs",
            "0",
        ],
        vec!["init", "--state", "x", "--listen", "127.0.0.1:0"],
        vec!["init", "--state", "x", "--surprise", "1"],
    ];
    for arguments in cases {
        let output = server().args(&arguments).output().unwrap();
        assert_eq!(code(&output), 2, "{arguments:?}");
        assert!(output.stdout.is_empty());
        assert!(text(&output.stderr).contains("usage:"), "{arguments:?}");
    }
    assert!(!state.exists());
}

#[cfg(not(feature = "fixture-trust"))]
#[test]
fn the_fixture_flag_does_not_exist_in_a_build_without_the_feature() {
    let state = scratch("nofixture");
    let output = server()
        .args(["init", "--state"])
        .arg(&state)
        .args(["--fixture-trust", "somewhere"])
        .output()
        .unwrap();
    assert_eq!(code(&output), 2);
    assert!(!state.exists());
}

#[test]
fn run_without_a_store_fails_and_names_why() {
    let state = scratch("nostore");
    let init = server()
        .args(["init", "--state"])
        .arg(&state)
        .output()
        .unwrap();
    assert_eq!(code(&init), 0);
    let output = server()
        .args(["run", "--state"])
        .arg(&state)
        .args(["--listen", "127.0.0.1:0"])
        .output()
        .unwrap();
    assert_eq!(code(&output), 1);
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    let _ = std::fs::remove_dir_all(&state);
}

#[cfg(feature = "fixture-trust")]
#[test]
fn run_serves_until_it_is_told_to_stop_and_then_exits_cleanly() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpStream;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let state = scratch("serve");
    let trust = state.with_extension("trust");
    // The public half of the RFC 8032 section 7.1 TEST 1 key: published.
    let zero = |value: u64| format!("{value:026}");
    std::fs::write(
        &trust,
        format!(
            "organization {}\nprincipal {}\npolicy-admin {}\ndevice {} {} {} d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a\n",
            zero(1),
            zero(2),
            zero(2),
            zero(2),
            zero(3),
            zero(4)
        ),
    )
    .unwrap();
    let init = server()
        .args(["init", "--state"])
        .arg(&state)
        .arg("--fixture-trust")
        .arg(&trust)
        .output()
        .unwrap();
    assert_eq!(code(&init), 0, "{}", text(&init.stderr));
    let mut child = server()
        .args(["run", "--state"])
        .arg(&state)
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .strip_prefix("listening on ")
        .expect("the listening address is announced")
        .to_owned();
    drop(TcpStream::connect(&address).unwrap());
    let status = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let until = Instant::now() + Duration::from_secs(15);
    let exit = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            break exit;
        }
        assert!(Instant::now() < until, "the server did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(exit.code(), Some(0));
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_file(&trust);
}

#[cfg(feature = "fixture-trust")]
#[test]
fn a_fork_refusal_is_written_to_the_servers_own_log_without_the_request() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;

    use ed25519_dalek::{Signer, SigningKey};
    use vivac_team_client::{Connection, Error, Identity, MemorySigner, Session};
    use vivac_team_core::signed::v2::bound::ChangeRequestV3;
    use vivac_team_core::signed::v2::{DeviceRequestV2, V2Action};
    use vivac_team_core::transport::{Pin, REQUEST_BOUND_CHANGE};
    use vivac_team_core::{CredentialId, DeviceId, OperationId, OrganizationId, PrincipalId};

    let state = scratch("fork-log");
    let trust = state.with_extension("trust");
    let log = state.with_extension("log");
    let zero = |value: u64| format!("{value:026}");
    // The RFC 8032 section 7.1 TEST 1 key: published, never a credential.
    let seed = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];
    std::fs::write(
        &trust,
        format!(
            "organization {}\nprincipal {}\npolicy-admin {}\ndevice {} {} {} d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a\n",
            zero(1),
            zero(2),
            zero(2),
            zero(2),
            zero(3),
            zero(4)
        ),
    )
    .unwrap();
    let init = server()
        .args(["init", "--state"])
        .arg(&state)
        .arg("--fixture-trust")
        .arg(&trust)
        .output()
        .unwrap();
    assert_eq!(code(&init), 0, "{}", text(&init.stderr));
    let pin = Pin::parse(text(&init.stdout).trim_end()).unwrap();
    let mut child = server()
        .args(["run", "--state"])
        .arg(&state)
        .args(["--listen", "127.0.0.1:0"])
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&log).unwrap())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let address = line
        .trim()
        .strip_prefix("listening on ")
        .expect("the listening address is announced")
        .parse()
        .unwrap();

    let who = Identity {
        organization: OrganizationId::parse(&zero(1)).unwrap(),
        principal: PrincipalId::parse(&zero(2)).unwrap(),
        device: DeviceId::parse(&zero(3)).unwrap(),
        credential: CredentialId::parse(&zero(4)).unwrap(),
    };
    let key = SigningKey::from_bytes(&seed);
    let connection = Connection::connect(address, pin, Duration::from_secs(5)).unwrap();
    let mut session = Session::open(
        connection,
        &who,
        &MemorySigner::from_seed(seed),
        Duration::from_secs(5),
    )
    .unwrap();
    let forged = [0x6b_u8; 32];
    let request = ChangeRequestV3 {
        request: DeviceRequestV2 {
            organization: who.organization.clone(),
            actor: who.principal.clone(),
            device: who.device.clone(),
            credential: who.credential.clone(),
            operation: OperationId::parse(&zero(500)).unwrap(),
            base_revision: session.newest().revision,
            action: V2Action::SetOwnAdditionalDevice {
                principal: who.principal.clone(),
                enabled: true,
            },
        },
        expected_digest: forged,
    }
    .canonical_bytes();
    let signature = key.sign(&request).to_bytes();
    assert_eq!(
        session
            .submit(
                REQUEST_BOUND_CHANGE,
                request,
                signature,
                Duration::from_secs(5)
            )
            .err(),
        Some(Error::Fork)
    );

    let status = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(child.wait().unwrap().code(), Some(0));
    let written = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        written.lines().count(),
        1,
        "the log holds one line: {written}"
    );
    assert!(written.contains("refused a request bound to another history"));
    assert!(!written.contains("6b6b6b6b"));
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_file(&trust);
    let _ = std::fs::remove_file(&log);
}
