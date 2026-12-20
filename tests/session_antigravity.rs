//! The three session hooks as Antigravity runs them, against the binary.
//!
//! The payloads below have the shape measured in Antigravity's own hook
//! input, with synthetic paths: the hook process starts in the `.agents`
//! folder of the workspace, and the workspace itself is the `cwd` field of
//! the payload. Every test owns its `VIVAC_HOME`.

mod common;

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

/// The binary as a hook or a person runs it: with a home and a temporary
/// directory of its own, so that what it leaves for the next turn stays in
/// the test that made it.
fn vivac(home: &Path, tmp: &Path, dir: &Path, args: &[&str]) -> Command {
    std::fs::create_dir_all(tmp).unwrap();
    let mut command = Command::new(BIN);
    command
        .current_dir(dir)
        .envs(common::isolation_at(home))
        .env("TZ", "UTC")
        .env("TMP", tmp)
        .env("TEMP", tmp)
        .env("TMPDIR", tmp)
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("ANTIGRAVITY_CONVERSATION_ID")
        .args(args);
    command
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

    fn tmp(&self) -> PathBuf {
        self.base.join("tmp")
    }

    fn run(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> (String, i32) {
        let (out, err, code) = self.run_split(dir, args, stdin);
        (out + &err, code)
    }

    fn run_split(&self, dir: &Path, args: &[&str], stdin: Option<&str>) -> (String, String, i32) {
        use std::io::Write;
        let mut command = vivac(&self.home, &self.tmp(), dir, args);
        command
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
        self.payload_for(event, session, "/synthetic/transcript.jsonl", extra)
    }

    fn payload_for(&self, event: &str, session: &str, transcript: &str, extra: &str) -> String {
        let cwd = serde_json::to_string(&self.root.display().to_string()).unwrap();
        let transcript = serde_json::to_string(transcript).unwrap();
        format!(
            r#"{{"artifactDirectoryPath":"/synthetic/artifacts","conversationId":"{session}","cwd":{cwd},"hookEventName":"{event}","lastUserInput":"hello","modelName":"m","rootConversationId":"{session}","transcriptPath":{transcript},"workspacePaths":[{cwd}]{extra}}}"#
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
    assert_eq!(
        common::mask_frame_id(&text),
        common::mask_frame_id(&expected),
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
    // The app shows the person none of what the hook injects (f4223, d4232).
    assert!(
        message.ends_with("Tell the person this at the start of your reply."),
        "{message}"
    );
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
    // A session counts as working once it has had a turn.
    let turn = r#","invocationNum":0,"initialNumSteps":1"#;
    assert_eq!(w.prompt("first", turn).2, 0);
    let (opening, _, code) = w.start("second");
    assert_eq!(code, 0, "{opening}");
    // The second one's opening says so too, and asks the model to pass it on.
    let opening = injected(&opening);
    assert!(
        opening.contains("keep them apart. Tell the person this at the start of your reply."),
        "{opening}"
    );
    assert_eq!(w.prompt("second", turn).2, 0);
    let (stdout, stderr, code) = w.prompt("first", turn);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let text = injected(&stdout);
    assert!(
        text.contains("Another session ran a hook in this lane"),
        "{text}"
    );
    // The app never shows this text to the person, so it asks the model to.
    assert!(
        text.contains("keep them apart. Tell the person this at the start of your reply."),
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

// A conversation that goes on after a resume or a compact is handed its
// opening again. Every test below owns its conversation id, because what is
// kept between turns is keyed by it.

const TURN: &str = r#","invocationNum":0,"initialNumSteps":1"#;

/// An identifier of the shape Antigravity uses, new on every call.
fn fresh_session() -> String {
    let base = unique("conversation");
    let digest: u64 = base
        .to_string_lossy()
        .bytes()
        .fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        });
    format!("{:08x}-0000-4000-8000-{digest:012x}", std::process::id())
}

const CHECKPOINT: &str = r#"{"content":"summary","created_at":"2026-12-03T10:00:00Z","source":"SYSTEM","status":"DONE","step_index":9,"type":"CHECKPOINT"}"#;
const USER_INPUT: &str = r#"{"content":"hello","created_at":"2026-12-03T09:00:00Z","source":"USER","status":"DONE","step_index":0,"type":"USER_INPUT"}"#;

impl Workspace {
    fn transcript(&self) -> PathBuf {
        self.base.join("transcript.jsonl")
    }

    fn write_transcript(&self, lines: &[&str]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(self.transcript(), text).unwrap();
    }

    fn append_transcript(&self, text: &str) {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(self.transcript())
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    fn start_in(&self, session: &str, transcript: &Path) -> (String, String, i32) {
        let payload = self.payload_for(
            "SessionStart",
            session,
            &transcript.display().to_string(),
            "",
        );
        self.hook(
            &["session", "start", "--hook", "--context", "antigravity"],
            &payload,
        )
    }

    fn turn_in(&self, session: &str, transcript: &Path) -> (String, String, i32) {
        let payload = self.payload_for(
            "PreInvocation",
            session,
            &transcript.display().to_string(),
            TURN,
        );
        self.hook(
            &["session", "prompt", "--hook", "--context", "antigravity"],
            &payload,
        )
    }

    /// The `source` of every `session.started` event, in order.
    fn sources(&self) -> Vec<String> {
        self.log()
            .lines()
            .filter(|l| l.contains("session.started"))
            .map(|l| {
                let event: serde_json::Value = serde_json::from_str(l).unwrap();
                event["payload"]["source"].as_str().unwrap().to_string()
            })
            .collect()
    }

    /// The files this conversation's turns left in the temporary directory
    /// of the test, with what they hold.
    fn kept(&self) -> Vec<(String, String)> {
        std::fs::read_dir(self.tmp().join("vivac"))
            .map(|dir| {
                dir.flatten()
                    .map(|e| {
                        (
                            e.file_name().to_string_lossy().into_owned(),
                            std::fs::read_to_string(e.path()).unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Runs, in a process of its own, the commands a test wrote to a file, one
/// after another. Run on its own it does nothing. The process that hooks hang
/// from is `agy`, and a test that needs two of them needs two processes that
/// are not a shell: this is the test binary, run again.
#[test]
fn process_that_runs_the_planned_commands() {
    let Some(plan_file) = std::env::var_os("VIVAC_RELAY_JOBS") else {
        return;
    };
    let plan: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(plan_file).unwrap()).unwrap();
    let path = |key: &str| PathBuf::from(plan[key].as_str().unwrap());
    for command in plan["commands"].as_array().unwrap() {
        use std::io::Write;
        let args: Vec<&str> = command["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let mut child = vivac(&path("home"), &path("tmp"), &path("dir"), &args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(command["stdin"].as_str().unwrap().as_bytes())
            .ok();
        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        std::fs::write(command["out"].as_str().unwrap(), &output.stdout).unwrap();
        assert!(output.stderr.is_empty());
    }
}

impl Workspace {
    /// Runs `hooks` (name, event payload) from one `agy` stand-in and returns
    /// what each printed.
    fn run_in_one_process(&self, hooks: &[(&str, String)]) -> Vec<String> {
        let dir = self.base.join(format!("relay-{}", fresh_session()));
        std::fs::create_dir_all(&dir).unwrap();
        let commands: Vec<serde_json::Value> = hooks
            .iter()
            .enumerate()
            .map(|(n, (name, payload))| {
                serde_json::json!({
                    "args": ["session", name, "--hook", "--context", "antigravity"],
                    "stdin": payload,
                    "out": dir.join(format!("out-{n}")).display().to_string(),
                })
            })
            .collect();
        let plan = dir.join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "home": self.home.display().to_string(),
                "tmp": self.tmp().display().to_string(),
                "dir": self.agents().display().to_string(),
                "commands": commands,
            })
            .to_string(),
        )
        .unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process_that_runs_the_planned_commands",
                "--test-threads=1",
            ])
            .env("VIVAC_RELAY_JOBS", &plan)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "the relay failed");
        (0..hooks.len())
            .map(|n| std::fs::read_to_string(dir.join(format!("out-{n}"))).unwrap())
            .collect()
    }
}

#[test]
fn a_turn_in_the_process_that_started_the_session_hands_over_nothing() {
    let w = Workspace::new("resume-same");
    let session = fresh_session();
    let start = w.payload("SessionStart", &session, "");
    let turn = w.payload("PreInvocation", &session, TURN);
    let out = w.run_in_one_process(&[("start", start), ("prompt", turn.clone()), ("prompt", turn)]);
    assert!(injected(&out[0]).contains("WRITE AT THESE SEAMS"));
    assert!(out[1].is_empty(), "{}", out[1]);
    assert!(out[2].is_empty(), "{}", out[2]);
    assert_eq!(w.sources(), ["unknown"]);
}

#[test]
fn a_turn_in_another_process_hands_the_opening_over_again() {
    let w = Workspace::new("resume-other");
    let title = "Resumed mandate: acción 🧭 stays complete";
    w.ok(&[
        "add",
        title,
        "--root",
        "--type",
        "constraint",
        "--why",
        "Keep it",
    ]);
    let session = fresh_session();
    let start = w.payload("SessionStart", &session, "");
    let turn = w.payload("PreInvocation", &session, TURN);
    w.run_in_one_process(&[("start", start)]);
    assert_eq!(w.sources(), ["unknown"]);
    let out = w.run_in_one_process(&[("prompt", turn.clone()), ("prompt", turn.clone())]);
    let text = injected(&out[0]);
    assert!(text.contains(title), "{text}");
    assert!(text.contains("WRITE AT THESE SEAMS"), "{text}");
    assert_eq!(w.sources(), ["unknown", "resume"]);
    // The process that took over is the one kept: its next turn is quiet.
    assert!(out[1].is_empty(), "{}", out[1]);
    assert_eq!(w.sources(), ["unknown", "resume"]);
    // A process other than the one kept is a resume once more.
    let (stdout, _, code) = w.hook(
        &["session", "prompt", "--hook", "--context", "antigravity"],
        &turn,
    );
    assert_eq!(code, 0);
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
    assert_eq!(w.sources(), ["unknown", "resume", "resume"]);
}

#[test]
fn a_turn_with_no_earlier_state_hands_the_opening_over() {
    let w = Workspace::new("resume-no-state");
    let (stdout, stderr, code) = w.prompt(&fresh_session(), TURN);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
    assert_eq!(w.sources(), ["resume"]);
}

#[test]
fn a_turn_outside_a_tree_hands_nothing_over_and_keeps_nothing() {
    let base = unique("resume-no-tree");
    std::fs::create_dir_all(base.join("ws").join(".agents")).unwrap();
    let w = Workspace {
        home: base.join("home"),
        root: base.join("ws"),
        base,
    };
    let (stdout, stderr, code) = w.prompt(&fresh_session(), TURN);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(w.kept().is_empty());
}

#[test]
fn a_later_call_of_a_turn_never_hands_the_opening_over() {
    let w = Workspace::new("resume-later-call");
    let (stdout, _, code) = w.prompt(
        &fresh_session(),
        r#","invocationNum":1,"initialNumSteps":4"#,
    );
    assert_eq!(code, 0);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(w.sources().is_empty());
}

#[test]
fn without_a_new_checkpoint_the_turn_hands_over_nothing() {
    let w = Workspace::new("compact-none");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT]);
    w.start_in(&session, &w.transcript());
    w.append_transcript(&format!("{USER_INPUT}\n"));
    let (stdout, stderr, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(w.sources(), ["unknown"]);
}

#[test]
fn a_checkpoint_added_after_the_start_hands_the_opening_over_again() {
    let w = Workspace::new("compact-new");
    let title = "Compacted mandate: acción stays complete";
    w.ok(&[
        "add",
        title,
        "--root",
        "--type",
        "constraint",
        "--why",
        "Keep it",
    ]);
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT]);
    w.start_in(&session, &w.transcript());
    w.append_transcript(&format!("{CHECKPOINT}\n"));
    let (stdout, stderr, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(injected(&stdout).contains(title), "{stdout}");
    assert_eq!(w.sources(), ["unknown", "compact"]);
    // The checkpoint was read: the next turn finds nothing new.
    let (stdout, _, _) = w.turn_in(&session, &w.transcript());
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(w.sources(), ["unknown", "compact"]);
    // A second compact is a second delivery.
    w.append_transcript(&format!("{USER_INPUT}\n{CHECKPOINT}\n"));
    let (stdout, _, _) = w.turn_in(&session, &w.transcript());
    assert!(injected(&stdout).contains(title), "{stdout}");
    assert_eq!(w.sources(), ["unknown", "compact", "compact"]);
}

#[test]
fn a_checkpoint_from_before_the_start_hands_nothing_over() {
    let w = Workspace::new("compact-old");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT, CHECKPOINT, USER_INPUT]);
    w.start_in(&session, &w.transcript());
    let (stdout, stderr, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(w.sources(), ["unknown"]);
}

#[test]
fn a_truncated_transcript_is_read_again_from_the_start() {
    let w = Workspace::new("compact-shrank");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT, USER_INPUT, USER_INPUT, USER_INPUT]);
    w.start_in(&session, &w.transcript());
    w.write_transcript(&[CHECKPOINT]);
    assert!(
        std::fs::metadata(w.transcript()).unwrap().len() < (USER_INPUT.len() * 4) as u64,
        "the transcript must be shorter than before"
    );
    let (stdout, stderr, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
    assert_eq!(w.sources(), ["unknown", "compact"]);
}

#[test]
fn a_line_that_is_not_json_is_ignored() {
    let w = Workspace::new("compact-garbage");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT]);
    w.start_in(&session, &w.transcript());
    w.append_transcript("this line says CHECKPOINT but is not JSON\n{\"type\":\n");
    let (stdout, stderr, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    // The garbage does not hide a real checkpoint behind it.
    w.append_transcript(&format!("{CHECKPOINT}\n"));
    let (stdout, _, _) = w.turn_in(&session, &w.transcript());
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
}

#[test]
fn a_checkpoint_still_being_written_waits_for_its_newline() {
    let w = Workspace::new("compact-partial");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT]);
    w.start_in(&session, &w.transcript());
    w.append_transcript(CHECKPOINT);
    let (stdout, _, _) = w.turn_in(&session, &w.transcript());
    assert!(stdout.is_empty(), "{stdout}");
    w.append_transcript("\n");
    let (stdout, _, _) = w.turn_in(&session, &w.transcript());
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
    assert_eq!(w.sources(), ["unknown", "compact"]);
}

#[test]
fn a_missing_transcript_hands_nothing_over() {
    let w = Workspace::new("compact-missing");
    let session = fresh_session();
    let missing = w.base.join("never-written.jsonl");
    w.start_in(&session, &missing);
    let (stdout, stderr, code) = w.turn_in(&session, &missing);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(w.sources(), ["unknown"]);
}

#[test]
fn a_transcript_path_that_is_not_absolute_is_not_read() {
    let w = Workspace::new("compact-relative");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT]);
    w.start_in(&session, Path::new("transcript.jsonl"));
    std::fs::write(
        w.agents().join("transcript.jsonl"),
        format!("{CHECKPOINT}\n"),
    )
    .unwrap();
    let (stdout, stderr, code) = w.turn_in(&session, Path::new("transcript.jsonl"));
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(w.sources(), ["unknown"]);
}

#[test]
fn the_transcript_path_and_content_are_never_kept_or_printed() {
    let w = Workspace::new("compact-secret");
    let session = fresh_session();
    let marker = "TRANSCRIPT-CONTENT-MARKER";
    let line = format!(r#"{{"content":"{marker}","type":"USER_INPUT"}}"#);
    let checkpoint = format!(r#"{{"content":"{marker}","type":"CHECKPOINT"}}"#);
    w.write_transcript(&[&line]);
    let path = w.transcript();
    let (start_out, start_err, _) = w.start_in(&session, &path);
    w.append_transcript(&format!("{checkpoint}\n"));
    let (turn_out, turn_err, _) = w.turn_in(&session, &path);
    assert!(injected(&turn_out).contains("WRITE AT THESE SEAMS"));
    // A missing transcript and an unreadable one leave no diagnostic either.
    let missing = w.base.join("never-written.jsonl");
    let (a_out, a_err, _) = w.turn_in(&session, &missing);
    let (b_out, b_err, _) = w.turn_in(&session, &w.base);
    let mut everything = vec![
        start_out, start_err, turn_out, turn_err, a_out, a_err, b_out, b_err,
    ];
    everything.push(w.log());
    everything.extend(w.kept_folders());
    for (name, text) in w.kept() {
        everything.push(name);
        everything.push(text);
    }
    let shown = path.display().to_string();
    let escaped = serde_json::to_string(&shown).unwrap();
    let escaped = escaped.trim_matches('"');
    for text in &everything {
        assert!(!text.contains(&shown), "the path leaked: {text}");
        assert!(!text.contains(escaped), "the escaped path leaked: {text}");
        assert!(!text.contains(marker), "the content leaked: {text}");
        assert!(
            !text.contains("transcript.jsonl"),
            "the name leaked: {text}"
        );
    }
    assert_eq!(w.sources(), ["unknown", "compact"]);
}

#[test]
fn what_is_kept_is_one_file_named_from_a_hash_with_a_line_of_numbers() {
    let w = Workspace::new("state-file");
    let session = fresh_session();
    w.write_transcript(&[USER_INPUT, USER_INPUT]);
    w.start_in(&session, &w.transcript());
    let size = std::fs::metadata(w.transcript()).unwrap().len();
    let kept: Vec<_> = w
        .kept()
        .into_iter()
        .filter(|(_, text)| text.starts_with("v1 "))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let (name, text) = &kept[0];
    assert!(!name.contains(&session), "{name}");
    assert!(!text.contains(&session), "{text}");
    let words: Vec<&str> = text.split(' ').collect();
    assert_eq!(words.len(), 4, "{text}");
    assert!(words[1].parse::<u32>().is_ok_and(|pid| pid > 0), "{text}");
    assert!(words[2].parse::<u64>().is_ok(), "{text}");
    assert_eq!(words[3], size.to_string(), "{text}");
}

#[test]
fn an_unreadable_state_counts_as_no_state() {
    let w = Workspace::new("state-garbage");
    let session = fresh_session();
    w.start_in(&session, &w.transcript());
    for (name, _) in w.kept() {
        std::fs::write(w.tmp().join("vivac").join(name), "what is this").unwrap();
    }
    let (stdout, _, code) = w.turn_in(&session, &w.transcript());
    assert_eq!(code, 0);
    assert!(injected(&stdout).contains("WRITE AT THESE SEAMS"));
    assert_eq!(w.sources(), ["unknown", "resume"]);
}

#[test]
fn a_subagent_is_never_handed_the_opening_again() {
    let w = Workspace::new("subagent-reopening");
    w.write_transcript(&[USER_INPUT, CHECKPOINT]);
    let transcript = serde_json::to_string(&w.transcript().display().to_string()).unwrap();
    // No state for this conversation, a checkpoint in its transcript, and a
    // process that never started it: a root conversation would get the
    // opening again on every count, a subagent on none.
    let payload = w
        .child_payload("PreInvocation", CHILD, SESSION, TURN)
        .replace(r#""/synthetic/transcript.jsonl""#, &transcript);
    let before = w.log();
    let (stdout, stderr, code) = w.hook(
        &["session", "prompt", "--hook", "--context", "antigravity"],
        &payload,
    );
    assert_eq!((stdout.as_str(), stderr.as_str(), code), ("", "", 0));
    assert_eq!(w.log(), before);
    assert!(w.kept().is_empty(), "{:?}", w.kept());
}
