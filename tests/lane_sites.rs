//! Manual commands answering for their session's folder, and the sites a
//! lane leaves work in (`d4165`, `d4159`).
//!
//! Every fixture owns its `VIVAC_HOME`: the kept folders of a session live
//! there, and the real one is never read or written.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");
const CLAUDE: &str = "CLAUDE_CODE_SESSION_ID";
const CODEX: &str = "CODEX_THREAD_ID";
const ANTIGRAVITY: &str = "ANTIGRAVITY_CONVERSATION_ID";
const OPENCODE: &str = "OPENCODE_SESSION_ID";

fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "vivac-sites-{name}-{}-{n}-{ts}",
        std::process::id()
    ))
}

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Runs the binary with exactly the harness variables given and no others.
fn run(dir: &Path, home: &Path, args: &[&str], vars: &[(&str, &str)]) -> (String, i32) {
    run_stdin(dir, home, args, vars, None)
}

fn run_stdin(
    dir: &Path,
    home: &Path,
    args: &[&str],
    vars: &[(&str, &str)],
    stdin: Option<&str>,
) -> (String, i32) {
    use std::io::Write;
    let mut command = Command::new(BIN);
    command
        .current_dir(dir)
        .envs(common::isolation_at(home))
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove(CLAUDE)
        .env_remove(CODEX)
        .env_remove(ANTIGRAVITY)
        .env_remove(OPENCODE)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for (k, v) in vars {
        command.env(k, v);
    }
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
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

/// A repository with one commit and a planted tree, in `base/root`, with
/// room beside it for linked worktrees.
struct Fixture {
    base: PathBuf,
    root: PathBuf,
    home: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let base = unique(name);
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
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
        let (out, code) = run(&fixture.root, &fixture.home, &["init", "--yes"], &[]);
        assert_eq!(code, 0, "{out}");
        fixture
    }

    /// `git worktree add ../<name>`, with one commit of its own so that its
    /// sha is not the checkout's.
    fn worktree(&self, name: &str) -> PathBuf {
        let dir = self.base.join(name);
        git(
            &self.root,
            &["worktree", "add", "-q", &dir.display().to_string()],
        );
        std::fs::write(dir.join("own.txt"), name).unwrap();
        git(&dir, &["add", "own.txt"]);
        git(
            &dir,
            &[
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "own",
            ],
        );
        dir
    }

    /// The first fresh start of a session, run from the root: the hook that
    /// keeps its folder.
    fn start(&self, session: &str) {
        let payload = format!(
            r#"{{"hook_event_name":"SessionStart","source":"startup","session_id":"{session}"}}"#
        );
        let (out, code) = run_stdin(
            &self.root,
            &self.home,
            &["session", "start", "--hook"],
            &[],
            Some(&payload),
        );
        assert_eq!(code, 0, "{out}");
    }

    /// The same start as Antigravity runs it: from the `.agents` folder, with
    /// the workspace in the payload's `cwd` field.
    fn start_antigravity(&self, session: &str) {
        let agents = self.root.join(".agents");
        std::fs::create_dir_all(&agents).unwrap();
        let cwd = serde_json::to_string(&self.root.display().to_string()).unwrap();
        let payload = format!(
            r#"{{"conversationId":"{session}","cwd":{cwd},"hookEventName":"SessionStart","rootConversationId":"{session}","workspacePaths":[{cwd}]}}"#
        );
        let (out, code) = run_stdin(
            &agents,
            &self.home,
            &["session", "start", "--hook", "--context", "antigravity"],
            &[],
            Some(&payload),
        );
        assert_eq!(code, 0, "{out}");
    }

    /// The same start as the OpenCode plugin runs it: from wherever the
    /// plugin process stands, with the session's folder in the payload.
    fn start_opencode(&self, session: &str) {
        let directory = serde_json::to_string(&self.root.display().to_string()).unwrap();
        let payload =
            format!(r#"{{"sessionID":"{session}","directory":{directory},"source":"unknown"}}"#);
        let (out, code) = run_stdin(
            &self.base,
            &self.home,
            &["session", "start", "--hook", "--context", "opencode"],
            &[],
            Some(&payload),
        );
        assert_eq!(code, 0, "{out}");
    }

    fn stop_from(&self, dir: &Path, session: &str) {
        let payload = format!(r#"{{"hook_event_name":"Stop","session_id":"{session}"}}"#);
        let (out, code) = run_stdin(
            dir,
            &self.home,
            &["session", "end", "--hook"],
            &[],
            Some(&payload),
        );
        assert_eq!(code, 0, "{out}");
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.root.join(".vivac").join("events")).unwrap()
    }

    /// The `anchors` of the newest stop, as written in the log.
    fn last_anchors(&self) -> Vec<serde_json::Value> {
        let log = self.log();
        let line = log
            .lines()
            .rev()
            .find(|l| l.contains("\"type\":\"vivac.created\""))
            .expect("no stop in the log");
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        v["payload"]["anchors"].as_array().unwrap().clone()
    }

    fn count(&self, needle: &str) -> usize {
        self.log().matches(needle).count()
    }

    /// The name of the unique folder everything lives under: a path
    /// leaking into an output would carry it.
    fn leak_marker(&self) -> String {
        self.base
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

fn sessions_snapshot(home: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
    let mut rows: Vec<_> = std::fs::read_dir(home.join("sessions"))
        .map(|dir| {
            dir.flatten()
                .map(|e| {
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read(e.path()).unwrap(),
                        e.metadata().unwrap().modified().unwrap(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    rows.sort();
    rows
}

// ---------------------------------------------------------------------------
// A: a manual command answers for its session's folder.
// ---------------------------------------------------------------------------

fn adds_into_the_sessions_lane(variable: &str, name: &str) {
    let fixture = Fixture::new(name);
    let site_dir = fixture.worktree("wt-one");
    fixture.start("s");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Seen from a site", "--why", "w"],
        &[(variable, "s")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        !site_dir.join(".vivac").join("lane").exists(),
        "the worktree joined a lane of its own"
    );
    let line = fixture
        .log()
        .lines()
        .find(|l| l.contains("Seen from a site"))
        .expect("the node was not written to the root's log")
        .to_string();
    assert!(line.contains("\"lane\":\"main\""), "{line}");
    assert_eq!(fixture.count("\"type\":\"lane.declared\""), 1);
}

#[test]
fn a_manual_command_in_a_worktree_writes_to_the_claude_sessions_lane() {
    adds_into_the_sessions_lane(CLAUDE, "a-claude");
}

#[test]
fn a_manual_command_in_a_worktree_writes_to_the_codex_sessions_lane() {
    adds_into_the_sessions_lane(CODEX, "a-codex");
}

#[test]
fn a_manual_command_in_a_worktree_writes_to_the_antigravity_sessions_lane() {
    let fixture = Fixture::new("a-antigravity");
    let site_dir = fixture.worktree("wt-one");
    fixture.start_antigravity("c");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Seen from a site", "--why", "w"],
        &[(ANTIGRAVITY, "c")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        !site_dir.join(".vivac").join("lane").exists(),
        "the worktree joined a lane of its own"
    );
    let line = fixture
        .log()
        .lines()
        .find(|l| l.contains("Seen from a site"))
        .expect("the node was not written to the root's log")
        .to_string();
    assert!(line.contains("\"lane\":\"main\""), "{line}");
    assert_eq!(fixture.count("\"type\":\"lane.declared\""), 1);
}

#[test]
fn with_the_antigravity_id_and_another_harness_id_a_worktree_joins_as_it_always_did() {
    let fixture = Fixture::new("a-antigravity-and-claude");
    let site_dir = fixture.worktree("wt-one");
    fixture.start_antigravity("c");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Ambiguous", "--why", "w"],
        &[(ANTIGRAVITY, "c"), (CLAUDE, "c")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        site_dir.join(".vivac").join("lane").exists(),
        "two ids must not resolve a session"
    );
}

#[test]
fn a_manual_command_in_a_worktree_writes_to_the_opencode_sessions_lane() {
    let fixture = Fixture::new("a-opencode");
    let site_dir = fixture.worktree("wt-one");
    fixture.start_opencode("c");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Seen from a site", "--why", "w"],
        &[(OPENCODE, "c")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        !site_dir.join(".vivac").join("lane").exists(),
        "the worktree joined a lane of its own"
    );
    let line = fixture
        .log()
        .lines()
        .find(|l| l.contains("Seen from a site"))
        .expect("the node was not written to the root's log")
        .to_string();
    assert!(line.contains("\"lane\":\"main\""), "{line}");
    assert_eq!(fixture.count("\"type\":\"lane.declared\""), 1);
}

#[test]
fn with_the_opencode_id_and_another_harness_id_a_worktree_joins_as_it_always_did() {
    let fixture = Fixture::new("a-opencode-and-claude");
    let site_dir = fixture.worktree("wt-one");
    fixture.start_opencode("c");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Ambiguous", "--why", "w"],
        &[(OPENCODE, "c"), (CLAUDE, "c")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        site_dir.join(".vivac").join("lane").exists(),
        "two ids must not resolve a session"
    );
}

#[test]
fn with_both_harness_ids_a_worktree_joins_as_it_always_did() {
    let fixture = Fixture::new("a-both");
    let site_dir = fixture.worktree("wt-one");
    fixture.start("s");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Ambiguous", "--why", "w"],
        &[(CLAUDE, "s"), (CODEX, "s")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        site_dir.join(".vivac").join("lane").exists(),
        "two ids must not resolve a session"
    );
}

#[test]
fn a_session_kept_in_another_tree_leaves_the_command_in_its_own_folder() {
    let fixture = Fixture::new("a-other");
    let site_dir = fixture.worktree("wt-one");
    let other = fixture.base.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let (out, code) = run(&other, &fixture.home, &["init", "--yes"], &[]);
    assert_eq!(code, 0, "{out}");
    let payload = r#"{"hook_event_name":"SessionStart","source":"startup","session_id":"t"}"#;
    let (out, code) = run_stdin(
        &other,
        &fixture.home,
        &["session", "start", "--hook"],
        &[],
        Some(payload),
    );
    assert_eq!(code, 0, "{out}");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Stays here", "--why", "w"],
        &[(CLAUDE, "t")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(site_dir.join(".vivac").join("lane").exists());
    let other_log = std::fs::read_to_string(other.join(".vivac").join("events")).unwrap();
    assert!(!other_log.contains("Stays here"), "{other_log}");
}

#[test]
fn a_session_with_nothing_kept_leaves_the_command_in_its_own_folder() {
    let fixture = Fixture::new("a-unkept");
    let site_dir = fixture.worktree("wt-one");
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["add", "Unkept", "--why", "w"],
        &[(CLAUDE, "never-started")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(site_dir.join(".vivac").join("lane").exists());
}

#[test]
fn a_manual_command_never_creates_or_refreshes_a_kept_folder() {
    let fixture = Fixture::new("a-readonly");
    let site_dir = fixture.worktree("wt-one");
    fixture.start("s");
    let before = sessions_snapshot(&fixture.home);
    assert_eq!(before.len(), 1, "{before:?}");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    for args in [
        &["brief"][..],
        &["add", "Read only", "--why", "w"][..],
        &["stack"][..],
    ] {
        let (out, code) = run(&site_dir, &fixture.home, args, &[(CLAUDE, "s")]);
        assert_eq!(code, 0, "{out}");
    }
    let (_, code) = run(
        &site_dir,
        &fixture.home,
        &["brief"],
        &[(CODEX, "never-started")],
    );
    assert_eq!(code, 0);
    assert_eq!(sessions_snapshot(&fixture.home), before);
}

#[test]
fn init_setup_doctor_and_relocate_ignore_the_harness_id() {
    let fixture = Fixture::new("a-exempt");
    let site_dir = fixture.worktree("wt-one");
    fixture.start("s");
    for args in [
        &["doctor"][..],
        &["setup", "claude-code", "--dry-run"][..],
        &["relocate", "../moved"][..],
    ] {
        let without = run(&site_dir, &fixture.home, args, &[]);
        let with = run(&site_dir, &fixture.home, args, &[(CLAUDE, "s")]);
        assert_eq!(with, without, "{args:?} read the harness id");
    }
    assert!(
        fixture.root.join(".vivac").exists(),
        "relocate moved the tree"
    );
    let (out, code) = run(
        &site_dir,
        &fixture.home,
        &["init", "--yes"],
        &[(CLAUDE, "s")],
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        site_dir.join(".vivac").join("lane").exists(),
        "init in the worktree did not answer for the worktree"
    );
}

// ---------------------------------------------------------------------------
// B: the site a stop was written from.
// ---------------------------------------------------------------------------

fn fixture_with_work(name: &str) -> (Fixture, PathBuf) {
    let fixture = Fixture::new(name);
    let site_dir = fixture.worktree("wt-one");
    fixture.start("s");
    let (out, code) = run(
        &fixture.root,
        &fixture.home,
        &["push", "Work", "--why", "w"],
        &[],
    );
    assert_eq!(code, 0, "{out}");
    (fixture, site_dir)
}

#[test]
fn a_stop_hook_run_from_a_worktree_anchors_the_worktree_as_a_site() {
    let (fixture, site_dir) = fixture_with_work("b-site");
    let where_changed = fixture.count("\"type\":\"where.changed\"");
    fixture.stop_from(&site_dir, "s");
    let anchors = fixture.last_anchors();
    assert_eq!(anchors.len(), 1, "{anchors:?}");
    let a = &anchors[0];
    assert_eq!(a["site"], "wt-one", "{a}");
    assert_eq!(a["sha"], git(&site_dir, &["rev-parse", "HEAD"]), "{a}");
    assert_ne!(a["sha"], git(&fixture.root, &["rev-parse", "HEAD"]), "{a}");
    assert_eq!(a["branch"], "wt-one", "{a}");
    assert!(a.get("site_withheld").is_none(), "{a}");
    assert_eq!(
        fixture.count("\"type\":\"where.changed\""),
        where_changed,
        "visiting a site moved the lane"
    );
}

#[test]
fn a_stop_hook_run_from_the_main_copy_carries_no_site() {
    let (fixture, _site_dir) = fixture_with_work("b-checkout");
    fixture.stop_from(&fixture.root, "s");
    let anchors = fixture.last_anchors();
    let a = &anchors[0];
    assert!(
        a.get("site").is_none() && a.get("site_withheld").is_none(),
        "{a}"
    );
    assert_eq!(a["sha"], git(&fixture.root, &["rev-parse", "HEAD"]), "{a}");
}

#[test]
fn a_site_name_the_guard_refuses_is_withheld_and_the_sha_stays() {
    let fixture = Fixture::new("b-withheld");
    let secret = "ghp_16C7e42F292c6912E7710c838347Ae178B4a";
    let site_dir = fixture.worktree(secret);
    fixture.start("s");
    let (out, code) = run(
        &fixture.root,
        &fixture.home,
        &["push", "Work", "--why", "w"],
        &[],
    );
    assert_eq!(code, 0, "{out}");
    fixture.stop_from(&site_dir, "s");
    let anchors = fixture.last_anchors();
    let a = &anchors[0];
    assert!(a.get("site").is_none(), "{a}");
    assert_eq!(a["site_withheld"], true, "{a}");
    assert_eq!(a["sha"], git(&site_dir, &["rev-parse", "HEAD"]), "{a}");
    assert!(
        !fixture.log().contains("ghp_16C7"),
        "the name reached the log"
    );
}

// ---------------------------------------------------------------------------
// C: the sites in the brief and in reconcile.
// ---------------------------------------------------------------------------

#[test]
fn the_brief_shows_a_site_while_its_worktree_exists_and_not_after() {
    let (fixture, site_dir) = fixture_with_work("c-brief");
    fixture.stop_from(&site_dir, "s");
    let sha = git(&site_dir, &["rev-parse", "--short=7", "HEAD"]);
    // Twice: the second read is the one that comes from the derived index.
    for _ in 0..2 {
        let (out, code) = run(&fixture.root, &fixture.home, &["brief"], &[]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains(" SITES"), "{out}");
        let row = out
            .lines()
            .find(|l| l.contains("wt-one"))
            .unwrap_or_else(|| panic!("no site row:\n{out}"));
        assert!(row.contains(&sha) && row.contains("last stop v"), "{row}");
        assert!(!out.contains(&fixture.leak_marker()), "{out}");
    }
    git(
        &fixture.root,
        &[
            "worktree",
            "remove",
            "--force",
            &site_dir.display().to_string(),
        ],
    );
    let (out, code) = run(&fixture.root, &fixture.home, &["brief"], &[]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("wt-one") && !out.contains(" SITES"), "{out}");
}

#[test]
fn reconcile_lists_what_changed_in_a_site_by_its_name() {
    let (fixture, site_dir) = fixture_with_work("c-reconcile");
    fixture.stop_from(&site_dir, "s");
    std::fs::write(site_dir.join("site-only.txt"), "new").unwrap();
    let (out, code) = run(&fixture.root, &fixture.home, &["reconcile"], &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("wt-one") && out.contains("site-only.txt"),
        "{out}"
    );
    assert!(
        !out.contains(" -> "),
        "the site read as a moved branch:\n{out}"
    );
    assert!(!out.contains(&fixture.leak_marker()), "{out}");
    let (json, code) = run(&fixture.root, &fixture.home, &["reconcile", "--json"], &[]);
    assert_eq!(code, 0, "{json}");
    assert!(json.contains("site-only.txt"), "{json}");
    assert!(!json.contains(&fixture.leak_marker()), "{json}");
}

/// A fixture with fifty worktrees and fifty stops, `sites` of them written in
/// a worktree and the rest at the main copy.
#[cfg(not(debug_assertions))]
fn fixture_with_stops(name: &str, sites: usize) -> Fixture {
    let fixture = Fixture::new(name);
    fixture.start("s");
    let (out, code) = run(
        &fixture.root,
        &fixture.home,
        &["push", "Work", "--why", "w"],
        &[],
    );
    assert_eq!(code, 0, "{out}");
    let worktrees: Vec<PathBuf> = (0..50)
        .map(|i| fixture.worktree(&format!("site-{i:02}")))
        .collect();
    for (i, site_dir) in worktrees.iter().enumerate() {
        let (dir, vars): (&Path, &[(&str, &str)]) = if i < sites {
            (site_dir, &[(CLAUDE, "s")])
        } else {
            (&fixture.root, &[])
        };
        let (out, code) = run(dir, &fixture.home, &["save", "stop"], vars);
        assert_eq!(code, 0, "{out}");
    }
    // The first read writes the derived index, so the timed ones find it.
    let (out, code) = run(&fixture.root, &fixture.home, &["brief"], &[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.matches("last stop v").count(), sites.min(5), "{out}");
    fixture
}

/// Release only: `cargo test --release --test lane_sites -- --ignored --nocapture`.
///
/// Three fixtures with the same fifty stops and the same fifty worktrees: a
/// control with no site, one with five, one with fifty. Each round times
/// `vivac brief` once per fixture, in a fresh process with the derived index
/// in place, and rotates which fixture goes first, so a spike on the machine
/// lands on all three alike. The cost of the sites is the paired difference
/// against the control, round by round. It measures and asserts
/// nothing about time: noise on the machine would make that a flaky test.
#[test]
#[ignore = "Run in release mode to measure the brief with many sites"]
fn the_brief_with_many_sites_is_measured_against_a_control() {
    #[cfg(debug_assertions)]
    panic!("Run this benchmark in release mode.");
    #[cfg(not(debug_assertions))]
    {
        const WARMUP: usize = 5;
        const ROUNDS: usize = 250;
        let cases = [
            ("control", fixture_with_stops("c-bench-0", 0)),
            ("5 sites", fixture_with_stops("c-bench-5", 5)),
            ("50 sites", fixture_with_stops("c-bench-50", 50)),
        ];
        let mut times: Vec<Vec<f64>> = vec![vec![]; cases.len()];
        for round in 0..WARMUP + ROUNDS {
            for step in 0..cases.len() {
                let case = (round + step) % cases.len();
                let fixture = &cases[case].1;
                let start = std::time::Instant::now();
                let (out, code) = run(&fixture.root, &fixture.home, &["brief"], &[]);
                let elapsed = start.elapsed().as_secs_f64() * 1e3;
                assert_eq!(code, 0, "{out}");
                if round >= WARMUP {
                    times[case].push(elapsed);
                }
            }
        }
        // Nearest rank, as the other measurements in this crate do.
        let rank = |sorted: &[f64], percent: usize| {
            sorted[(percent * sorted.len()).div_ceil(100).max(1) - 1]
        };
        let sorted = |values: &[f64]| {
            let mut v = values.to_vec();
            v.sort_by(f64::total_cmp);
            v
        };
        eprintln!("method=paired rotating warmup={WARMUP} rounds={ROUNDS} stops=50");
        for ((label, _), values) in cases.iter().zip(&times) {
            let v = sorted(values);
            eprintln!(
                "{label}: p50_ms={:.1} p95_ms={:.1} p99_ms={:.1} max_ms={:.1}",
                rank(&v, 50),
                rank(&v, 95),
                rank(&v, 99),
                v.last().unwrap()
            );
        }
        for case in 1..cases.len() {
            let differences: Vec<f64> = times[case]
                .iter()
                .zip(&times[0])
                .map(|(with, control)| with - control)
                .collect();
            let v = sorted(&differences);
            eprintln!(
                "{} against control, paired: median_ms={:.2} p25_ms={:.2} p75_ms={:.2}",
                cases[case].0,
                rank(&v, 50),
                rank(&v, 25),
                rank(&v, 75)
            );
        }
    }
}
