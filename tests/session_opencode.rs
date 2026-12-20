//! The three session hooks as the OpenCode plugin runs them, against the
//! binary.
//!
//! The plugin writes the payload itself, so its shape is vivac's own: the
//! session id, the session's folder and, for the opening, where the session
//! comes from. The paths below are synthetic, the hook process runs in a folder
//! other than the workspace, and every test owns its `VIVAC_HOME`.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");
// The shape OpenCode 2.4.4 uses: `ses_`, twelve hex digits of time and
// fourteen random base-62 characters. Made up, but random-looking on purpose:
// the guard must take it for what it is and not for a secret.
const SESSION: &str = "ses_0a1b2c3d4e5fQx7Rk2Wm9TzP4v";

fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("vivac-ocp-{name}-{}-{n}-{ts}", std::process::id()))
}

/// A planted workspace, a folder elsewhere to run the hooks from, and a home
/// of its own.
struct Workspace {
    base: PathBuf,
    root: PathBuf,
    elsewhere: PathBuf,
    home: PathBuf,
}

impl Workspace {
    fn bare(name: &str) -> Workspace {
        let base = unique(name);
        let root = base.join("ws");
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        Workspace {
            home: base.join("home"),
            base,
            root,
            elsewhere,
        }
    }

    fn new(name: &str) -> Workspace {
        let workspace = Workspace::bare(name);
        let (out, code) = workspace.run(&workspace.root, &["init", "--yes"], None);
        assert_eq!(code, 0, "{out}");
        workspace
    }

    fn run(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> (String, i32) {
        let (out, err, code) = self.run_split(dir, args, stdin);
        (out + &err, code)
    }

    fn run_split(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> (String, String, i32) {
        use std::io::Write;
        let mut command = Command::new(BIN);
        command
            .current_dir(dir)
            .envs(common::isolation_at(&self.home))
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID")
            .env_remove("OPENCODE_SESSION_ID")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut child = command.spawn().unwrap();
        if let Some(text) = stdin {
            match child.stdin.take().unwrap().write_all(text.as_bytes()) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
                Err(e) => panic!("writing the payload: {e}"),
            }
        }
        let o = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            o.status.code().unwrap_or(-1),
        )
    }

    /// A hook as the plugin runs it: from a folder that is not the workspace.
    fn hook(&self, args: &[&str], payload: &str) -> (String, String, i32) {
        self.run_split(&self.elsewhere, args, Some(payload))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (out, code) = self.run(&self.root, args, None);
        assert_eq!(code, 0, "`vivac {}` failed:\n{out}", args.join(" "));
        out
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join(".vivac").join("events")).unwrap()
    }

    fn payload(&self, session: &str, extra: &str) -> String {
        let directory = serde_json::to_string(&self.root.display().to_string()).unwrap();
        format!(r#"{{"sessionID":"{session}","directory":{directory}{extra}}}"#)
    }

    fn start_from(&self, session: &str, source: &str) -> (String, String, i32) {
        self.hook(
            &["session", "start", "--hook", "--context", "opencode"],
            &self.payload(session, &format!(r#","source":"{source}""#)),
        )
    }

    fn start(&self, session: &str) -> (String, String, i32) {
        self.start_from(session, "unknown")
    }

    fn prompt(&self, session: &str) -> (String, String, i32) {
        self.hook(
            &["session", "prompt", "--hook", "--context", "opencode"],
            &self.payload(session, ""),
        )
    }

    fn end(&self, session: &str) -> (String, String, i32) {
        self.hook(
            &["session", "end", "--hook", "--context", "opencode"],
            &self.payload(session, ""),
        )
    }

    fn kept_folders(&self) -> Vec<String> {
        std::fs::read_dir(self.home.join("sessions"))
            .map(|dir| {
                dir.flatten()
                    .map(|e| std::fs::read_to_string(e.path()).unwrap())
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

#[test]
fn start_hands_over_the_brief_as_plain_text() {
    let w = Workspace::new("start-brief");
    let title = "Unicode mandate: acción 🧭 remains complete";
    w.ok(&[
        "add",
        title,
        "--root",
        "--type",
        "constraint",
        "--why",
        "Preserve the complete title",
    ]);
    let (expected, code) = w.run(&w.root, &["session", "start", "--hook"], Some("{}"));
    assert_eq!(code, 0, "{expected}");
    let before = w.log().matches("session.started").count();
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains(title), "{stdout}");
    assert!(stdout.contains("WRITE AT THESE SEAMS"), "{stdout}");
    assert!(
        !stdout.trim_start().starts_with('{'),
        "the plugin pushes the text as it is, so it is no envelope: {stdout}"
    );
    assert_eq!(
        common::mask_frame_id(stdout.trim_end()),
        common::mask_frame_id(expected.trim_end()),
        "the transport changed the opening text"
    );
    assert_eq!(w.log().matches("session.started").count(), before + 1);
}

#[test]
fn start_records_a_digest_of_the_session_and_never_the_id() {
    let w = Workspace::new("start-digest");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let log = w.log();
    assert!(!log.contains(SESSION), "{log}");
    let line = log
        .lines()
        .find(|l| l.contains("session.started"))
        .expect("a session.started event");
    let event: serde_json::Value = serde_json::from_str(line).unwrap();
    let session = event["payload"]["session"].as_str().expect("a session");
    assert_eq!(session.len(), 64, "{session}");
    assert!(session.bytes().all(|b| b.is_ascii_hexdigit()), "{session}");
}

#[test]
fn start_keeps_the_folder_of_the_directory_field_not_the_hook_process() {
    let w = Workspace::new("start-folder");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let kept = w.kept_folders();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let kept = PathBuf::from(kept[0].trim_end());
    assert_eq!(
        std::fs::canonicalize(&kept).unwrap(),
        std::fs::canonicalize(&w.root).unwrap(),
        "kept {kept:?}"
    );
}

#[test]
fn start_takes_the_source_from_the_payload_and_defaults_to_unknown() {
    let w = Workspace::new("start-source");
    let (stdout, stderr, code) = w.start_from(SESSION, "compact");
    assert_eq!(code, 0, "{stdout}{stderr}");
    let (stdout, stderr, code) = w.hook(
        &["session", "start", "--hook", "--context", "opencode"],
        &w.payload("ses_synthetic0002", ""),
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let sources: Vec<String> = w
        .log()
        .lines()
        .filter(|l| l.contains("session.started"))
        .map(|l| {
            let event: serde_json::Value = serde_json::from_str(l).unwrap();
            event["payload"]["source"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(sources, ["compact", "unknown"]);
}

#[test]
fn start_outside_a_tree_says_nothing_and_exits_zero() {
    let w = Workspace::bare("start-no-tree");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn start_with_unreadable_input_is_rejected_by_name_in_plain_text() {
    let w = Workspace::new("start-garbage");
    let before = w.log();
    // From inside the workspace: the payload names no folder to look in.
    let (stdout, stderr, code) = w.run_split(
        &w.root,
        &["session", "start", "--hook", "--context", "opencode"],
        Some("not json"),
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.contains("OpenCode"), "{stdout}");
    assert!(stdout.contains("rejected"), "{stdout}");
    assert!(stdout.contains("Native work can continue"), "{stdout}");
    // The person never sees what the plugin hands the model (f4231, d4232).
    assert!(
        stdout
            .trim_end()
            .ends_with("Tell the person this at the start of your reply."),
        "{stdout}"
    );
    assert!(!stdout.trim_start().starts_with('{'), "{stdout}");
    assert_eq!(w.log(), before);
}

#[test]
fn a_collision_tells_each_of_the_two_sessions_once_in_plain_text() {
    let notice = "Another session ran a hook in this lane";
    let w = Workspace::new("prompt-collision");
    let (first_opening, _, code) = w.start("first");
    assert_eq!(code, 0);
    assert!(!first_opening.contains(notice), "{first_opening}");
    // A session counts as working once it has had a turn.
    assert_eq!(w.prompt("first").2, 0);
    // The second one arrives to a lane that is already taken: its opening says so.
    let (second_opening, _, code) = w.start("second");
    assert_eq!(code, 0);
    assert!(second_opening.contains(notice), "{second_opening}");
    assert!(
        second_opening
            .contains("keep them apart. Tell the person this at the start of your reply."),
        "{second_opening}"
    );
    let (stdout, _, code) = w.prompt("second");
    assert_eq!(code, 0);
    assert!(!stdout.contains(notice), "{stdout}");
    // The first one is told on its next turn, in plain text.
    let (stdout, stderr, code) = w.prompt("first");
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains(notice), "{stdout}");
    // The TUI never shows this text to the person, so it asks the model to.
    assert!(
        stdout.contains("keep them apart. Tell the person this at the start of your reply."),
        "{stdout}"
    );
    assert!(!stdout.trim_start().starts_with('{'), "{stdout}");
    // Each is told once: neither has anything new on the turns after.
    for session in ["first", "second"] {
        let (stdout, _, code) = w.prompt(session);
        assert_eq!(code, 0);
        assert!(stdout.is_empty(), "{session}: {stdout}");
    }
}

#[test]
fn prompt_with_nothing_to_say_writes_nothing() {
    let w = Workspace::new("prompt-quiet");
    w.start(SESSION);
    let (stdout, stderr, code) = w.prompt(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn prompt_outside_a_tree_says_nothing_and_exits_zero() {
    let w = Workspace::bare("prompt-no-tree");
    let (stdout, stderr, code) = w.prompt(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn end_writes_nothing_to_stdout_and_closes_the_turn_with_an_automatic_stop() {
    let w = Workspace::new("end-stop");
    w.start(SESSION);
    w.ok(&["push", "Work in the turn", "--why", "A reason", "--root"]);
    let (stdout, stderr, code) = w.end(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(w.log().contains("vivac.created"), "{}", w.log());
}

#[test]
fn end_with_nothing_to_stop_still_writes_nothing() {
    let w = Workspace::new("end-nothing");
    w.start(SESSION);
    let (stdout, stderr, code) = w.end(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(!w.log().contains("vivac.created"));
}

#[test]
fn the_context_goes_only_with_a_hook() {
    let w = Workspace::new("context-needs-hook");
    for args in [
        vec!["session", "start", "--context", "opencode"],
        vec!["session", "prompt", "--context", "opencode"],
        vec!["session", "end", "--context", "opencode"],
    ] {
        let (out, code) = w.run(&w.root, &args, None);
        assert_eq!(code, 2, "{args:?}: {out}");
    }
}

#[test]
fn the_help_names_the_opencode_context() {
    let w = Workspace::new("help");
    let out = w.ok(&["help"]);
    assert!(out.contains("--context opencode"), "{out}");
}
