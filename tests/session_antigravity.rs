//! The three session hooks as Antigravity runs them, against the binary.
//!
//! The payloads below have the shape measured in Antigravity's own hook
//! input, with synthetic paths: the hook process starts in the `.agents`
//! folder of the workspace, and the workspace itself is the `cwd` field of
//! the payload. Every test owns its `VIVAC_HOME`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");
const SESSION: &str = "93bfe895-7e67-4df6-bc8a-a73b0746f477";

fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("vivac-agy-{name}-{}-{n}-{ts}", std::process::id()))
}

/// A planted workspace with its `.agents` folder, and a home of its own.
struct Workspace {
    base: PathBuf,
    root: PathBuf,
    home: PathBuf,
}

impl Workspace {
    fn new(name: &str) -> Workspace {
        let base = unique(name);
        let root = base.join("ws");
        std::fs::create_dir_all(root.join(".agents")).unwrap();
        let workspace = Workspace {
            home: base.join("home"),
            base,
            root,
        };
        let (out, code) = workspace.run(&workspace.root, &["init", "--yes"], None);
        assert_eq!(code, 0, "{out}");
        workspace
    }

    fn agents(&self) -> PathBuf {
        self.root.join(".agents")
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
            .env("VIVAC_HOME", &self.home)
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("ANTIGRAVITY_CONVERSATION_ID")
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

    /// A hook as the harness runs it: from the `.agents` folder.
    fn hook(&self, args: &[&str], payload: &str) -> (String, String, i32) {
        self.run_split(&self.agents(), args, Some(payload))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (out, code) = self.run(&self.root, args, None);
        assert_eq!(code, 0, "`vivac {}` failed:\n{out}", args.join(" "));
        out
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join(".vivac").join("events")).unwrap()
    }

    fn payload(&self, event: &str, session: &str, extra: &str) -> String {
        let cwd = serde_json::to_string(&self.root.display().to_string()).unwrap();
        format!(
            r#"{{"artifactDirectoryPath":"/synthetic/artifacts","conversationId":"{session}","cwd":{cwd},"hookEventName":"{event}","lastUserInput":"hello","modelName":"m","rootConversationId":"{session}","transcriptPath":"/synthetic/transcript.jsonl","workspacePaths":[{cwd}]{extra}}}"#
        )
    }

    /// The payload a subagent's hook gets: its own conversation, and the
    /// conversation that started it as the root.
    fn child_payload(&self, event: &str, child: &str, root: &str, extra: &str) -> String {
        self.payload(event, child, extra).replace(
            &format!(r#""rootConversationId":"{child}""#),
            &format!(r#""rootConversationId":"{root}""#),
        )
    }

    fn start(&self, session: &str) -> (String, String, i32) {
        self.hook(
            &["session", "start", "--hook", "--context", "antigravity"],
            &self.payload("SessionStart", session, ""),
        )
    }

    fn prompt(&self, session: &str, extra: &str) -> (String, String, i32) {
        self.hook(
            &["session", "prompt", "--hook", "--context", "antigravity"],
            &self.payload("PreInvocation", session, extra),
        )
    }

    fn end(&self, session: &str) -> (String, String, i32) {
        self.hook(
            &["session", "end", "--hook", "--context", "antigravity"],
            &self.payload(
                "Stop",
                session,
                r#","continuationActive":false,"error":"","executionNum":0,"fullyIdle":true,"terminationReason":"NO_TOOL_CALL""#,
            ),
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

/// The text of the one `injectSteps` message in `stdout`.
fn injected(stdout: &str) -> String {
    let response: serde_json::Value = serde_json::from_str(stdout).expect("one JSON response");
    let steps = response["injectSteps"].as_array().expect("injectSteps");
    assert_eq!(steps.len(), 1, "{stdout}");
    assert_eq!(response.as_object().unwrap().len(), 1, "{stdout}");
    steps[0]["systemMessage"]["systemMessage"]
        .as_str()
        .expect("a systemMessage")
        .to_string()
}

#[test]
fn start_hands_over_the_brief_as_one_system_message() {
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
    let text = injected(&stdout);
    assert!(text.contains(title), "{text}");
    assert!(text.contains("WRITE AT THESE SEAMS"), "{text}");
    assert_eq!(text, expected, "the transport changed the opening text");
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
fn start_keeps_the_folder_of_the_cwd_field_not_the_hook_process() {
    let w = Workspace::new("start-folder");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let kept = w.kept_folders();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let kept = std::path::PathBuf::from(kept[0].trim_end());
    assert_eq!(
        std::fs::canonicalize(&kept).unwrap(),
        std::fs::canonicalize(&w.root).unwrap(),
        "kept {kept:?}"
    );
}

#[test]
fn start_does_not_read_the_paths_that_carry_a_home_folder() {
    let w = Workspace::new("start-no-paths");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let everything = format!("{stdout}{}", w.log());
    assert!(!everything.contains("/synthetic/"), "{everything}");
}

#[test]
fn start_outside_a_tree_says_nothing_and_exits_zero() {
    let base = unique("start-no-tree");
    std::fs::create_dir_all(base.join("ws").join(".agents")).unwrap();
    let w = Workspace {
        home: base.join("home"),
        root: base.join("ws"),
        base,
    };
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn start_with_a_foreign_event_name_is_rejected_by_name_without_a_receipt() {
    let w = Workspace::new("start-invalid");
    let before = w.log();
    let (stdout, stderr, code) = w.hook(
        &["session", "start", "--hook", "--context", "antigravity"],
        &w.payload("SubagentStart", SESSION, ""),
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    let message = injected(&stdout);
    assert!(message.contains("Antigravity"), "{message}");
    assert!(message.contains("rejected"), "{message}");
    assert!(message.contains("Native work can continue"), "{message}");
    assert_eq!(w.log(), before);
}

#[test]
fn start_with_unreadable_input_is_rejected_by_name() {
    let w = Workspace::new("start-garbage");
    let (stdout, stderr, code) = w.hook(
        &["session", "start", "--hook", "--context", "antigravity"],
        "not json",
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(injected(&stdout).contains("Antigravity"), "{stdout}");
}

#[test]
fn prompt_after_the_first_model_call_of_a_turn_says_nothing() {
    let w = Workspace::new("prompt-later");
    w.start("first");
    w.start("second");
    for extra in [
        r#","invocationNum":1,"initialNumSteps":3"#,
        r#","invocationNum":7,"initialNumSteps":9"#,
    ] {
        let (stdout, stderr, code) = w.prompt("first", extra);
        assert_eq!(code, 0, "{stdout}{stderr}");
        assert!(stdout.is_empty(), "{stdout}");
        assert!(stderr.is_empty(), "{stderr}");
    }
}

#[test]
fn prompt_without_an_invocation_number_says_nothing() {
    let w = Workspace::new("prompt-absent");
    w.start("first");
    w.start("second");
    let (stdout, stderr, code) = w.prompt("first", "");
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn prompt_on_the_first_call_of_a_turn_hands_over_what_there_is_to_say() {
    let w = Workspace::new("prompt-collision");
    w.start("first");
    w.start("second");
    let (stdout, stderr, code) = w.prompt("first", r#","invocationNum":0,"initialNumSteps":1"#);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let text = injected(&stdout);
    assert!(
        text.contains("Another session is working in this lane"),
        "{text}"
    );
    // The same notice is told once: the next turn has nothing new.
    let (stdout, _, code) = w.prompt("first", r#","invocationNum":0,"initialNumSteps":5"#);
    assert_eq!(code, 0);
    assert!(stdout.is_empty(), "{stdout}");
}

#[test]
fn prompt_on_the_first_call_with_nothing_to_say_writes_nothing() {
    let w = Workspace::new("prompt-quiet");
    w.start(SESSION);
    let (stdout, stderr, code) = w.prompt(SESSION, r#","invocationNum":0,"initialNumSteps":1"#);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn prompt_outside_a_tree_says_nothing_and_exits_zero() {
    let base = unique("prompt-no-tree");
    std::fs::create_dir_all(base.join("ws").join(".agents")).unwrap();
    let w = Workspace {
        home: base.join("home"),
        root: base.join("ws"),
        base,
    };
    let (stdout, stderr, code) = w.prompt(SESSION, r#","invocationNum":0"#);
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
        vec!["session", "start", "--context", "antigravity"],
        vec!["session", "prompt", "--context", "antigravity"],
        vec!["session", "end", "--context", "antigravity"],
    ] {
        let (out, code) = w.run(&w.root, &args, None);
        assert_eq!(code, 2, "{args:?}: {out}");
    }
}

#[test]
fn the_other_contexts_still_go_with_session_start_alone() {
    let w = Workspace::new("context-others");
    for args in [
        vec!["session", "prompt", "--hook", "--context", "codex"],
        vec!["session", "end", "--hook", "--context", "codex"],
        vec!["session", "end", "--hook", "--context", "claude-module"],
    ] {
        let (out, code) = w.run(&w.root, &args, Some("{}"));
        assert_eq!(code, 2, "{args:?}: {out}");
    }
}

#[test]
fn the_help_names_the_antigravity_context() {
    let w = Workspace::new("help");
    let out = w.ok(&["help"]);
    assert!(out.contains("--context antigravity"), "{out}");
}

const CHILD: &str = "5c1d2e3f-4a5b-4c6d-8e7f-90a1b2c3d4e5";
const FIRST_CALL: &str = r#","initialNumSteps":0,"invocationNum":0"#;

#[test]
fn a_subagent_opens_no_session_and_is_handed_nothing() {
    let w = Workspace::new("subagent-silent");
    let before = w.log();
    for (args, event, extra) in [
        (
            ["session", "start", "--hook", "--context", "antigravity"],
            "SessionStart",
            "",
        ),
        (
            ["session", "prompt", "--hook", "--context", "antigravity"],
            "PreInvocation",
            FIRST_CALL,
        ),
        (
            ["session", "end", "--hook", "--context", "antigravity"],
            "Stop",
            r#","executionNum":0,"fullyIdle":true,"terminationReason":"NO_TOOL_CALL""#,
        ),
    ] {
        let (stdout, stderr, code) = w.hook(&args, &w.child_payload(event, CHILD, SESSION, extra));
        assert_eq!(code, 0, "{event}: {stdout}{stderr}");
        assert_eq!(stdout, "", "{event}");
        assert_eq!(stderr, "", "{event}");
    }
    assert_eq!(w.log(), before, "a subagent writes nothing to the log");
    assert!(w.kept_folders().is_empty(), "{:?}", w.kept_folders());
}

#[test]
fn a_subagent_never_makes_a_collision_with_its_root() {
    let w = Workspace::new("subagent-collision");
    let (stdout, stderr, code) = w.start(SESSION);
    assert_eq!(code, 0, "{stdout}{stderr}");
    let (stdout, stderr, code) = w.hook(
        &["session", "start", "--hook", "--context", "antigravity"],
        &w.child_payload("SessionStart", CHILD, SESSION, ""),
    );
    assert_eq!((stdout.as_str(), code), ("", 0), "{stderr}");
    let (stdout, stderr, code) = w.prompt(SESSION, FIRST_CALL);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(!stdout.contains("Another session"), "{stdout}");
    let started = w.log().matches("session.started").count();
    assert_eq!(started, 1, "{}", w.log());
}

#[test]
fn a_payload_that_names_no_root_still_opens() {
    let w = Workspace::new("subagent-no-root");
    let payload = w
        .payload("SessionStart", SESSION, "")
        .replace(&format!(r#""rootConversationId":"{SESSION}","#), "");
    assert!(!payload.contains("rootConversationId"), "{payload}");
    let (stdout, stderr, code) = w.hook(
        &["session", "start", "--hook", "--context", "antigravity"],
        &payload,
    );
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(!injected(&stdout).is_empty(), "{stdout}");
}
