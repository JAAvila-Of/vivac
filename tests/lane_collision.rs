//! The notice that another session is working in the same lane (`d4167`).
//!
//! Every fixture owns its `VIVAC_HOME`, where the kept folders of the
//! sessions live: the real one is never read or written. The other
//! sessions are planted by running their own start hook and then setting the
//! time of the file it kept, so the tests never depend on how a file is named.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");
const NOTICE: &str = "  Another session ran a hook in this lane 10 min ago: stack and focus are shared. If it is still open, start each agent in its own worktree to keep them apart.";
/// What the person sees in Claude Code and Codex, as the hook's `systemMessage` (`d4243`).
const SHOWN: &str = "vivac: another session ran a hook in this lane 10 min ago and shares its stack and focus. If it is still open, start each agent in its own worktree to keep them apart.";

fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "vivac-collision-{name}-{}-{n}-{ts}",
        std::process::id()
    ))
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run(dir: &Path, home: &Path, args: &[&str], stdin: &str) -> (String, i32) {
    use std::io::Write;
    let mut child = Command::new(BIN)
        .current_dir(dir)
        .envs(common::isolation_at(home))
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("CODEX_THREAD_ID")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(e) => panic!("writing the payload: {e}"),
    }
    let o = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

/// A repository with a planted tree in `base/root` and a subfolder of it.
struct Fixture {
    base: PathBuf,
    root: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let base = unique(name);
        let root = base.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.email", "t@example.com"]);
        git(&root, &["config", "user.name", "t"]);
        std::fs::write(root.join("f.txt"), "x").unwrap();
        git(&root, &["add", "."]);
        git(&root, &["commit", "-q", "-m", "first"]);
        let fixture = Fixture {
            home: base.join("home"),
            base,
            root,
        };
        let (out, code) = run(&fixture.root, &fixture.home, &["init", "--yes"], "");
        assert_eq!(code, 0, "{out}");
        fixture
    }

    /// A second tree of its own, sharing this fixture's `VIVAC_HOME`.
    fn other_tree(&self) -> PathBuf {
        let dir = self.base.join("other");
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        let (out, code) = run(&dir, &self.home, &["init", "--yes"], "");
        assert_eq!(code, 0, "{out}");
        dir
    }

    fn kept(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.home.join("sessions"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.len() == 64)
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
    /// Starts `session` from `dir`, which keeps its folder, gives it one
    /// turn, then sets the modified time of the file it kept to `age` ago.
    fn plant(&self, session: &str, dir: &Path, age: Duration) {
        self.plant_session(session, dir, age, true, None);
    }

    /// [`Fixture::plant`] with the transcript path the harness puts in every
    /// payload of the session.
    fn plant_with_transcript(&self, session: &str, dir: &Path, age: Duration, record: &Path) {
        self.plant_session(session, dir, age, true, Some(record));
    }

    /// [`Fixture::plant`] without the turn: a session the harness started
    /// and nobody ever wrote to.
    fn plant_quiet(&self, session: &str, dir: &Path, age: Duration) {
        self.plant_session(session, dir, age, false, None);
    }

    fn plant_session(
        &self,
        session: &str,
        dir: &Path,
        age: Duration,
        turn: bool,
        record: Option<&Path>,
    ) {
        let before = self.kept();
        let (out, code) = run(
            dir,
            &self.home,
            &["session", "start", "--hook"],
            &payload_with("SessionStart", Some("startup"), Some(session), record),
        );
        assert_eq!(code, 0, "{out}");
        let added: Vec<String> = self
            .kept()
            .into_iter()
            .filter(|n| !before.contains(n))
            .collect();
        assert_eq!(added.len(), 1, "{added:?}");
        if turn {
            let (out, code) = run(
                dir,
                &self.home,
                &["session", "prompt", "--hook"],
                &payload_with("UserPromptSubmit", None, Some(session), record),
            );
            assert_eq!(code, 0, "{out}");
        }
        std::fs::File::options()
            .write(true)
            .open(self.home.join("sessions").join(&added[0]))
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    fn start(&self, session: Option<&str>) -> String {
        let (out, code) = run(
            &self.root,
            &self.home,
            &["session", "start", "--hook"],
            &payload("SessionStart", Some("startup"), session),
        );
        assert_eq!(code, 0, "{out}");
        out
    }

    fn prompt(&self, session: Option<&str>) -> String {
        let (out, code) = run(
            &self.root,
            &self.home,
            &["session", "prompt", "--hook"],
            &payload("UserPromptSubmit", None, session),
        );
        assert_eq!(code, 0, "{out}");
        out
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

fn payload(event: &str, source: Option<&str>, session: Option<&str>) -> String {
    payload_with(event, source, session, None)
}

fn payload_with(
    event: &str,
    source: Option<&str>,
    session: Option<&str>,
    record: Option<&Path>,
) -> String {
    let mut v = serde_json::json!({ "hook_event_name": event });
    if let Some(record) = record {
        v["transcript_path"] = record.to_str().unwrap().into();
    }
    if let Some(source) = source {
        v["source"] = source.into();
    }
    if let Some(session) = session {
        v["session_id"] = session.into();
    }
    v.to_string()
}

/// A prompt hook's answer, split into what the person is shown and what
/// the model reads. Plain text is all for the model.
fn turn(out: &str) -> (Option<String>, String) {
    if !out.trim_start().starts_with('{') {
        return (None, out.to_owned());
    }
    let v: serde_json::Value = serde_json::from_str(out).unwrap();
    let shown = v["systemMessage"].as_str().map(str::to_owned);
    let model = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    (shown, model)
}

fn notice_count(out: &str) -> usize {
    out.matches("Another session ran a hook in this lane")
        .count()
}

const TEN_MINUTES: Duration = Duration::from_secs(10 * 60 + 20);

#[test]
fn the_opening_brief_carries_the_notice_with_the_minutes_since_the_other_session() {
    let f = Fixture::new("opening");
    f.plant("other", &f.root, TEN_MINUTES);
    let out = f.start(Some("own"));
    assert!(out.lines().any(|l| l == NOTICE), "{out}");
}

#[test]
fn the_minutes_come_from_the_newest_of_the_other_sessions() {
    let f = Fixture::new("most-recent");
    f.plant("old", &f.root, Duration::from_secs(25 * 60));
    f.plant("recent", &f.root.join("sub"), TEN_MINUTES);
    let out = f.start(Some("own"));
    assert!(out.lines().any(|l| l == NOTICE), "{out}");
    assert_eq!(notice_count(&out), 1, "{out}");
}

#[test]
fn a_session_idle_for_thirty_one_minutes_gives_no_notice() {
    let f = Fixture::new("stale");
    f.plant("other", &f.root, Duration::from_secs(31 * 60));
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
}

#[test]
fn a_session_in_another_lane_gives_no_notice() {
    let f = Fixture::new("other-lane");
    let elsewhere = f.other_tree();
    f.plant("other", &elsewhere, TEN_MINUTES);
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
}

#[test]
fn the_sessions_own_file_never_counts() {
    let f = Fixture::new("own");
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 0);
}

#[test]
fn a_payload_without_a_session_id_gives_no_notice() {
    let f = Fixture::new("anonymous");
    f.plant("other", &f.root, TEN_MINUTES);
    assert_eq!(notice_count(&f.start(None)), 0);
    assert_eq!(notice_count(&f.prompt(None)), 0);
}

#[test]
fn the_first_prompt_after_a_new_session_appears_carries_the_notice_and_the_second_does_not() {
    let f = Fixture::new("prompt");
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 0);
    f.plant("second", &f.root, TEN_MINUTES);
    let first = f.prompt(Some("own"));
    let (shown, model) = turn(&first);
    assert_eq!(shown.as_deref(), Some(SHOWN), "{first}");
    assert!(model.lines().any(|l| l == NOTICE), "{first}");
    for _ in 0..2 {
        let next = f.prompt(Some("own"));
        assert_eq!(notice_count(&next), 0, "{next}");
        assert_eq!(turn(&next).0, None, "{next}");
    }
}

#[test]
fn a_message_naming_work_brings_its_norms_in_the_context_the_notice_travels_in() {
    let f = Fixture::new("names-work");
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "prompt", "--hook"],
        r#"{"hook_event_name":"UserPromptSubmit","prompt":"Norm of branch"}"#,
    );
    assert_eq!(code, 0, "{out}");
    for args in [
        vec!["push", "Root goal", "--why", "seed"],
        vec!["push", "Branch", "--why", "branch", "--root"],
        vec![
            "add",
            "Norm of branch",
            "--parent",
            "g2",
            "--type",
            "constraint",
            "--why",
            "test",
            "--said",
            "Norm of branch",
        ],
        vec!["focus", "g1"],
    ] {
        let (out, code) = run(&f.root, &f.home, &args, "");
        assert_eq!(code, 0, "{out}");
    }
    f.start(Some("own"));
    f.plant("second", &f.root, TEN_MINUTES);
    let payload =
        r#"{"hook_event_name":"UserPromptSubmit","session_id":"own","prompt":"look at g2"}"#;
    let (out, code) = run(&f.root, &f.home, &["session", "prompt", "--hook"], payload);
    assert_eq!(code, 0, "{out}");
    let (shown, model) = turn(&out);
    assert_eq!(shown.as_deref(), Some(SHOWN), "{out}");
    assert!(model.lines().any(|l| l == NOTICE), "{out}");
    assert!(
        model.contains(
            "vivac: norms of the work this message names:
  c3     «Norm of branch»   (under g2 Branch)"
        ),
        "{out}"
    );
    // What the person is shown is only the notice.
    assert!(!shown.unwrap().contains("Norm of branch"));
}

#[test]
fn a_prompt_with_nothing_to_show_stays_plain_text() {
    let f = Fixture::new("plain");
    f.start(Some("own"));
    let out = f.prompt(Some("own"));
    assert!(!out.trim_start().starts_with('{'), "{out}");
}

#[test]
fn a_third_session_makes_the_next_prompt_warn_again() {
    let f = Fixture::new("third");
    f.start(Some("own"));
    f.plant("second", &f.root, TEN_MINUTES);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 1);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 0);
    f.plant("third", &f.root, TEN_MINUTES);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 1);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 0);
}

#[test]
fn a_session_the_opening_already_announced_is_not_announced_again_by_the_prompt() {
    let f = Fixture::new("announced");
    f.plant("other", &f.root, TEN_MINUTES);
    assert_eq!(notice_count(&f.start(Some("own"))), 1);
    // The model read it in the opening; the person has not been shown it yet.
    let first = f.prompt(Some("own"));
    assert_eq!(turn(&first).0.as_deref(), Some(SHOWN), "{first}");
    assert_eq!(notice_count(&first), 0, "{first}");
    let next = f.prompt(Some("own"));
    assert_eq!(turn(&next).0, None, "{next}");
}

#[test]
fn a_manual_brief_never_carries_the_notice() {
    let f = Fixture::new("manual");
    f.plant("other", &f.root, TEN_MINUTES);
    let (out, code) = run(&f.root, &f.home, &["brief"], "");
    assert_eq!(code, 0, "{out}");
    assert_eq!(notice_count(&out), 0);
}

#[test]
fn the_bounded_opening_carries_the_notice_for_a_session_and_not_for_a_subagent() {
    let f = Fixture::new("bounded");
    f.plant("other", &f.root, TEN_MINUTES);
    let args = ["session", "start", "--hook", "--context", "codex"];
    let (out, code) = run(
        &f.root,
        &f.home,
        &args,
        r#"{"hook_event_name":"SessionStart","source":"startup","session_id":"own"}"#,
    );
    assert_eq!(code, 0, "{out}");
    let response: serde_json::Value = serde_json::from_str(&out).unwrap();
    let context = response["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.lines().any(|l| l == NOTICE), "{context}");
    let (out, code) = run(
        &f.root,
        &f.home,
        &args,
        r#"{"hook_event_name":"SubagentStart","source":"startup","session_id":"own","agent_id":"child_1"}"#,
    );
    assert_eq!(code, 0, "{out}");
    assert_eq!(notice_count(&out), 0, "{out}");
}

#[test]
fn no_notice_names_a_session_or_a_folder() {
    let f = Fixture::new("leaks");
    f.plant("other-session-id", &f.root, TEN_MINUTES);
    let marker = f.base.file_name().unwrap().to_string_lossy().into_owned();
    let digests = f.kept();
    let out = f.start(Some("own-session-id"));
    let notice: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("Another session"))
        .collect();
    assert_eq!(notice.len(), 1, "{out}");
    for secret in ["session-id", marker.as_str()] {
        assert!(!notice[0].contains(secret), "{}", notice[0]);
    }
    for digest in &digests {
        assert!(!notice[0].contains(digest.as_str()), "{}", notice[0]);
    }
    f.plant("third-session-id", &f.root, TEN_MINUTES);
    let out = f.prompt(Some("own-session-id"));
    assert_eq!(notice_count(&out), 1, "{out}");
    assert!(turn(&out).0.is_some(), "{out}");
    assert!(!out.contains("session-id"), "{out}");
    assert!(!out.contains(&marker), "{out}");
}

/// `vivac session others` (`d4222`) run from `dir`, with `own` as the one
/// session the harness names in the environment, or none at all.
fn others(f: &Fixture, own: Option<&str>) -> String {
    let mut cmd = Command::new(BIN);
    cmd.current_dir(&f.root)
        .envs(common::isolation_at(&f.home))
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR");
    for name in [
        "CLAUDE_CODE_SESSION_ID",
        "CODEX_THREAD_ID",
        "ANTIGRAVITY_CONVERSATION_ID",
        "OPENCODE_SESSION_ID",
    ] {
        cmd.env_remove(name);
    }
    if let Some(own) = own {
        cmd.env("CLAUDE_CODE_SESSION_ID", own);
    }
    let o = cmd.args(["session", "others"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn session_files(f: &Fixture) -> Vec<(String, SystemTime)> {
    let mut files: Vec<(String, SystemTime)> = std::fs::read_dir(f.home.join("sessions"))
        .unwrap()
        .flatten()
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().unwrap().modified().unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn others_leaves_out_the_session_the_harness_names() {
    let f = Fixture::new("others-own");
    f.plant("own", &f.root, Duration::ZERO);
    f.plant("other", &f.root.join("sub"), TEN_MINUTES);
    assert_eq!(
        others(&f, Some("own")),
        "  1 other session in this lane ran a hook 10 min ago.\n"
    );
}

#[test]
fn others_lists_every_session_in_the_lane_when_no_harness_names_one() {
    let f = Fixture::new("others-anonymous");
    f.plant("old", &f.root, Duration::from_secs(25 * 60));
    f.plant("recent", &f.root, TEN_MINUTES);
    assert_eq!(
        others(&f, None),
        "  2 sessions in this lane ran a hook in the last 30 min: 10 and 25 min ago.\n  No harness names this shell's session, so its own may be counted here.\n"
    );
}

#[test]
fn others_counts_neither_a_quiet_session_nor_one_in_another_lane() {
    let f = Fixture::new("others-none");
    let elsewhere = f.other_tree();
    f.plant("own", &f.root, Duration::ZERO);
    f.plant("quiet", &f.root, Duration::from_secs(31 * 60));
    f.plant("elsewhere", &elsewhere, TEN_MINUTES);
    assert_eq!(
        others(&f, Some("own")),
        "  No other session in this lane ran a hook in the last 30 min.\n"
    );
    assert_eq!(
        others(&f, Some("quiet")),
        "  1 other session in this lane ran a hook 0 min ago.\n"
    );
}

#[test]
fn others_with_nothing_kept_says_so() {
    let f = Fixture::new("others-empty");
    assert_eq!(
        others(&f, None),
        "  No session in this lane ran a hook in the last 30 min.\n"
    );
}

#[test]
fn others_writes_nothing_and_leaves_the_next_prompt_its_notice() {
    let f = Fixture::new("others-reads");
    f.start(Some("own"));
    f.plant("other", &f.root, TEN_MINUTES);
    let before = session_files(&f);
    others(&f, Some("own"));
    assert_eq!(session_files(&f), before);
    assert_eq!(notice_count(&f.prompt(Some("own"))), 1);
}

#[test]
fn a_session_that_never_had_a_turn_is_not_counted_until_it_has_one() {
    let f = Fixture::new("quiet");
    f.plant_quiet("probe", &f.root, TEN_MINUTES);
    assert_eq!(notice_count(&f.start(Some("own"))), 0);
    assert_eq!(
        others(&f, Some("own")),
        "  No other session in this lane ran a hook in the last 30 min.\n"
    );
    let first = f.prompt(Some("own"));
    assert_eq!(notice_count(&first), 0, "{first}");
    assert_eq!(turn(&first).0, None, "{first}");
    // Its first turn is when it can start moving the stack and the focus.
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "prompt", "--hook"],
        &payload("UserPromptSubmit", None, Some("probe")),
    );
    assert_eq!(code, 0, "{out}");
    let next = f.prompt(Some("own"));
    assert_eq!(notice_count(&next), 1, "{next}");
    assert!(turn(&next).0.is_some(), "{next}");
}
/// A transcript file a harness would have written, inside the fixture.
fn transcript(f: &Fixture, name: &str) -> PathBuf {
    let path = f.base.join(name);
    std::fs::write(&path, "{}\n").unwrap();
    path
}

/// Where Antigravity keeps the record of conversation `id` in `product`, on
/// the fixture's machine: its user's home folder is where the harness looks.
fn antigravity_record(f: &Fixture, product: &str, id: &str) -> PathBuf {
    let home = common::isolation_at(&f.home)
        .into_iter()
        .find(|(name, _)| *name == "HOME")
        .unwrap()
        .1;
    home.join(".gemini")
        .join(product)
        .join("brain")
        .join(id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl")
}

fn write_record(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "{}\n").unwrap();
}

/// An Antigravity conversation's hook, as its payload names the record.
fn antigravity_hook(f: &Fixture, command: &str, id: &str, record: &Path) -> (String, i32) {
    let payload = serde_json::json!({
        "hookEventName": if command == "start" { "SessionStart" } else { "UserPromptSubmit" },
        "conversationId": id,
        "cwd": f.root.to_str().unwrap(),
        "invocationNum": 0,
        "transcriptPath": record.to_str().unwrap(),
    })
    .to_string();
    run(
        &f.root,
        &f.home,
        &["session", command, "--hook", "--context", "antigravity"],
        &payload,
    )
}

/// An Antigravity conversation that started and had a turn, last heard of
/// `age` ago.
fn plant_antigravity(f: &Fixture, id: &str, age: Duration, record: &Path) {
    let before = f.kept();
    for command in ["start", "prompt"] {
        let (out, code) = antigravity_hook(f, command, id, record);
        assert_eq!(code, 0, "{out}");
    }
    let added: Vec<String> = f
        .kept()
        .into_iter()
        .filter(|n| !before.contains(n))
        .collect();
    assert_eq!(added.len(), 1, "{added:?}");
    std::fs::File::options()
        .write(true)
        .open(f.home.join("sessions").join(&added[0]))
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

/// Every file the hooks keep in the store, whatever its name.
fn store_files(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(f.home.join("sessions"))
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn holds_a_record(f: &Fixture) -> bool {
    store_files(f)
        .iter()
        .any(|n| n.ends_with(".alive") || n.ends_with(".transcript"))
}

const ONE_OTHER: &str = "  1 other session in this lane ran a hook 10 min ago.\n";
const NO_OTHER: &str = "  No other session in this lane ran a hook in the last 30 min.\n";

#[test]
fn an_antigravity_session_whose_record_is_deleted_stops_counting_at_once() {
    for product in ["antigravity", "antigravity-ide", "antigravity-cli"] {
        let f = Fixture::new("alive-deleted");
        let record = antigravity_record(&f, product, "conv-1");
        write_record(&record);
        plant_antigravity(&f, "conv-1", TEN_MINUTES, &record);
        assert_eq!(others(&f, Some("own")), ONE_OTHER, "{product}");
        std::fs::remove_file(&record).unwrap();
        assert_eq!(others(&f, Some("own")), NO_OTHER, "{product}");
        let out = f.start(Some("own"));
        assert_eq!(notice_count(&out), 0, "{product}: {out}");
        let out = f.prompt(Some("own"));
        assert_eq!(notice_count(&out), 0, "{product}: {out}");
        assert_eq!(turn(&out).0, None, "{product}: {out}");
    }
}

#[test]
fn what_is_kept_for_an_antigravity_session_is_its_product_and_identifier_only() {
    let f = Fixture::new("alive-content");
    let record = antigravity_record(&f, "antigravity-ide", "conv-1");
    write_record(&record);
    plant_antigravity(&f, "conv-1", TEN_MINUTES, &record);
    let name = f.kept().pop().unwrap();
    let kept =
        std::fs::read_to_string(f.home.join("sessions").join(format!("{name}.alive"))).unwrap();
    assert_eq!(kept, "antigravity-ide\nconv-1\n");
    let home = record
        .to_str()
        .unwrap()
        .split(".gemini")
        .next()
        .unwrap()
        .to_owned();
    for file in store_files(&f) {
        let text = std::fs::read_to_string(f.home.join("sessions").join(&file)).unwrap();
        assert!(!text.contains("transcript.jsonl"), "{file}");
        assert!(!text.contains(".gemini"), "{file}");
        assert!(!text.contains(&home), "{file}");
    }
}

#[test]
fn a_record_that_is_not_where_antigravity_keeps_its_own_is_never_recorded() {
    let f = Fixture::new("alive-shape");
    let elsewhere = transcript(&f, "elsewhere.jsonl");
    plant_antigravity(&f, "a", TEN_MINUTES, &elsewhere);
    let other_product = antigravity_record(&f, "gemini-cli", "b");
    write_record(&other_product);
    plant_antigravity(&f, "b", TEN_MINUTES, &other_product);
    // The file of another conversation is not this one's.
    let other_session = antigravity_record(&f, "antigravity", "c");
    write_record(&other_session);
    plant_antigravity(&f, "d", TEN_MINUTES, &other_session);
    // An identifier that climbs out of its folder is no identifier.
    let upward = antigravity_record(&f, "antigravity", "../up");
    write_record(&upward);
    plant_antigravity(&f, "../up", TEN_MINUTES, &upward);
    assert!(!holds_a_record(&f), "{:?}", store_files(&f));
    // Without a record, the thirty minutes are all there is.
    for file in [&elsewhere, &other_product, &other_session, &upward] {
        std::fs::remove_file(file).unwrap();
    }
    assert!(
        others(&f, Some("own")).starts_with("  4 other sessions"),
        "{}",
        others(&f, Some("own"))
    );
}

#[test]
fn an_antigravity_record_not_written_yet_is_never_recorded_and_the_thirty_minutes_stay() {
    let f = Fixture::new("alive-not-yet");
    let record = antigravity_record(&f, "antigravity", "conv-1");
    plant_antigravity(&f, "conv-1", TEN_MINUTES, &record);
    assert!(!holds_a_record(&f), "{:?}", store_files(&f));
    assert_eq!(others(&f, Some("own")), ONE_OTHER);
    write_record(&record);
    std::fs::remove_file(&record).unwrap();
    assert_eq!(others(&f, Some("own")), ONE_OTHER);
    assert!(f.start(Some("own")).lines().any(|l| l == NOTICE));
    let g = Fixture::new("alive-not-yet-stale");
    let record = antigravity_record(&g, "antigravity", "conv-1");
    plant_antigravity(&g, "conv-1", Duration::from_secs(31 * 60), &record);
    assert_eq!(notice_count(&g.start(Some("own"))), 0);
}

#[test]
fn the_transcript_path_of_claude_code_and_codex_is_never_recorded() {
    let f = Fixture::new("alive-claude");
    let record = transcript(&f, "other.jsonl");
    f.plant_with_transcript("other", &f.root, TEN_MINUTES, &record);
    assert!(!holds_a_record(&f), "{:?}", store_files(&f));
    for file in store_files(&f) {
        let text = std::fs::read_to_string(f.home.join("sessions").join(&file)).unwrap();
        assert!(!text.contains("other.jsonl"), "{file}");
    }
    // Deleting it ends nothing: Claude Code ends through its own hook.
    std::fs::remove_file(&record).unwrap();
    assert_eq!(others(&f, Some("own")), ONE_OTHER);
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "start", "--hook", "--context", "codex"],
        &payload_with(
            "SessionStart",
            Some("startup"),
            Some("codex"),
            Some(&record),
        ),
    );
    assert_eq!(code, 0, "{out}");
    assert!(!holds_a_record(&f), "{:?}", store_files(&f));
}

fn ended(f: &Fixture, dir: &Path, session: &str) -> (String, i32) {
    run(
        dir,
        &f.home,
        &["session", "ended", "--hook"],
        &payload("SessionEnd", None, Some(session)),
    )
}

#[test]
fn session_ended_stops_the_session_counting_at_once_and_a_later_hook_counts_it_again() {
    let f = Fixture::new("ended");
    f.plant("other", &f.root, TEN_MINUTES);
    let (out, code) = ended(&f, &f.root, "other");
    assert_eq!((out.as_str(), code), ("", 0));
    assert_eq!(
        others(&f, Some("own")),
        "  No other session in this lane ran a hook in the last 30 min.\n"
    );
    let out = f.start(Some("own"));
    assert_eq!(notice_count(&out), 0, "{out}");
    // The conversation was picked up again: its next hook is the proof.
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "prompt", "--hook"],
        &payload("UserPromptSubmit", None, Some("other")),
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        !store_files(&f).iter().any(|n| n.ends_with(".ended")),
        "{:?}",
        store_files(&f)
    );
    assert_eq!(
        others(&f, Some("own")),
        "  1 other session in this lane ran a hook 0 min ago.\n"
    );
}

#[test]
fn session_ended_is_quiet_with_no_tree_no_store_no_session_or_garbage() {
    let f = Fixture::new("ended-quiet");
    let bare = f.base.join("no-tree");
    std::fs::create_dir_all(&bare).unwrap();
    let empty_home = f.base.join("empty-home");
    for (dir, home, input) in [
        (&bare, &empty_home, payload("SessionEnd", None, Some("x"))),
        (&f.root, &empty_home, payload("SessionEnd", None, Some("x"))),
        (&f.root, &f.home, payload("SessionEnd", None, None)),
        (
            &f.root,
            &f.home,
            payload("SessionEnd", None, Some("unknown")),
        ),
        (&f.root, &f.home, "not json".to_string()),
        (&f.root, &f.home, String::new()),
    ] {
        let (out, code) = run(dir, home, &["session", "ended", "--hook"], &input);
        assert_eq!((out.as_str(), code), ("", 0), "{input}");
    }
    assert!(!empty_home.join("sessions").exists());
    assert!(store_files(&f).is_empty(), "{:?}", store_files(&f));
}

#[test]
fn session_ended_is_a_hook_and_nothing_else() {
    let f = Fixture::new("ended-hook-only");
    let (out, code) = run(&f.root, &f.home, &["session", "ended"], "");
    assert_ne!(code, 0, "{out}");
}

#[test]
fn opencode_names_the_ended_session_in_its_own_field() {
    let f = Fixture::new("ended-opencode");
    f.plant("other", &f.root, TEN_MINUTES);
    // A payload in the other harness's shape names no session of ours.
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "ended", "--hook", "--context", "opencode"],
        &payload("SessionEnd", None, Some("other")),
    );
    assert_eq!((out.as_str(), code), ("", 0));
    assert_eq!(notice_count(&f.start(Some("own"))), 1);
    let (out, code) = run(
        &f.root,
        &f.home,
        &["session", "ended", "--hook", "--context", "opencode"],
        r#"{"sessionID":"other","directory":"."}"#,
    );
    assert_eq!((out.as_str(), code), ("", 0));
    assert_eq!(
        others(&f, Some("own")),
        "  No other session in this lane ran a hook in the last 30 min.\n"
    );
}
