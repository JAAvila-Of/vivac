//! A folder with no tree whose repositories belong to a project the registry
//! already tracks: the opening hook offers to join it, at most once a day.
//!
//! Every run here keeps apart the home, the store, the temporary folder and the
//! harness configuration folders, so nothing of the machine running the suite
//! is read or written.

mod common;
use common::Sandbox;
use std::path::{Path, PathBuf};

const OFFER_START: &str = "vivac: this folder is not in any tree, but ";

struct Run {
    stdout: String,
    stderr: String,
    code: i32,
}

/// One isolated machine: a store, a temporary folder and a home.
struct Machine {
    store: Sandbox,
    temp: Sandbox,
}

impl Machine {
    fn new(name: &str) -> Machine {
        Machine {
            store: Sandbox::new_empty(name),
            temp: Sandbox::new_empty(&format!("{name}-temp")),
        }
    }

    fn command(&self, folder: &Path, args: &[&str]) -> std::process::Command {
        let isolated = self.temp.0.join("home");
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_vivac"));
        command
            .current_dir(folder)
            .env_remove("CLAUDE_PROJECT_DIR")
            .env("VIVAC_HOME", self.store.global_home())
            .env("TMPDIR", self.temp.0.join("tmp"))
            .env("TEMP", self.temp.0.join("tmp"))
            .env("TMP", self.temp.0.join("tmp"))
            .env("HOME", &isolated)
            .env("USERPROFILE", &isolated)
            .env("CODEX_HOME", isolated.join(".codex"))
            .env("CLAUDE_CONFIG_DIR", isolated.join(".claude"))
            .env("XDG_CONFIG_HOME", isolated.join("xdg-config"))
            .env("XDG_DATA_HOME", isolated.join("xdg-data"))
            .env("XDG_STATE_HOME", isolated.join("xdg-state"))
            .env("XDG_CACHE_HOME", isolated.join("xdg-cache"))
            .env("TZ", "UTC")
            .args(args);
        command
    }

    fn marks_folder(&self) -> PathBuf {
        self.temp.0.join("tmp").join("vivac")
    }

    fn run(&self, folder: &Path, args: &[&str], stdin: &str) -> Run {
        use std::io::Write;
        std::fs::create_dir_all(self.temp.0.join("tmp")).unwrap();
        let mut child = self
            .command(folder, args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(e) => panic!("writing the payload to the child: {e}"),
        }
        let out = child.wait_with_output().unwrap();
        Run {
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            code: out.status.code().unwrap_or(-1),
        }
    }

    fn start(&self, folder: &Path) -> Run {
        self.run(folder, &["session", "start", "--hook"], "")
    }

    fn start_in(&self, folder: &Path, context: &str, stdin: &str) -> Run {
        self.run(
            folder,
            &["session", "start", "--hook", "--context", context],
            stdin,
        )
    }

    /// A project named after `folder_name`, holding one repository, and a
    /// clone of that repository in a folder with no tree.
    fn product_and_clone(&self, folder_name: &str) -> PathBuf {
        let first = self.store.0.join(folder_name);
        git_repo(&first.join("webapi"), "x");
        let planted = self.run(&first, &["init", "--yes"], "");
        assert_eq!(planted.code, 0, "{}{}", planted.stdout, planted.stderr);
        let second = self.store.0.join("clones");
        clone_repo(&first.join("webapi"), &second.join("webapi"));
        second
    }
}

fn git_repo(at: &Path, content: &str) {
    std::fs::create_dir_all(at).unwrap();
    // A commit can start git's own maintenance in the background, which writes a
    // lock under the objects folder while a snapshot is being taken.
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .arg("-C")
            .arg(at)
            .args(args)
            .output()
            .unwrap();
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "t@example.com"]);
    run(&["config", "user.name", "t"]);
    std::fs::write(at.join("f.txt"), content).unwrap();
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "first"]);
}

fn clone_repo(src: &Path, destination: &Path) {
    std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
    let status = std::process::Command::new("git")
        .args(["clone", "-q"])
        .arg(src)
        .arg(destination)
        .status()
        .unwrap();
    assert!(status.success());
}

fn snapshot(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    fn visit(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let bytes = if path.is_dir() {
                None
            } else {
                Some(std::fs::read(&path).unwrap())
            };
            files.push((path.strip_prefix(root).unwrap().to_path_buf(), bytes));
            if path.is_dir() {
                visit(root, &path, files);
            }
        }
    }
    let mut files = Vec::new();
    visit(root, root, &mut files);
    files.sort();
    files
}

type Files = Vec<(PathBuf, Option<Vec<u8>>)>;

/// Equal snapshots, or a failure that names the paths that differ rather
/// than printing every byte of both.
fn same_files(before: &Files, after: &Files) {
    let differ: Vec<&PathBuf> = before
        .iter()
        .chain(after.iter())
        .filter(|entry| !before.contains(entry) || !after.contains(entry))
        .map(|(path, _)| path)
        .collect();
    assert!(differ.is_empty(), "these paths differ: {differ:?}");
}

fn the_one_mark(machine: &Machine) -> PathBuf {
    let marks: Vec<PathBuf> = std::fs::read_dir(machine.marks_folder())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(marks.len(), 1, "{marks:?}");
    marks.into_iter().next().unwrap()
}

fn expected_text(repos: &str, verb: &str, name: &str, quoted: &str) -> String {
    format!(
        "vivac: this folder is not in any tree, but {repos} here {verb} to {name}, a project vivac tracks in another folder. Ask the person whether to add this folder to that tree as a lane of its own. On a yes, run:\n\n  vivac init --join {quoted} --yes\n\nand tell them the vivac tools reach this session once it restarts; until then the vivac command works. On a no, leave it: this is offered again tomorrow at the earliest."
    )
}

const SESSION: &str = r#"{"hook_event_name":"SessionStart","source":"startup","session_id":"s1"}"#;
const SUBAGENT: &str = r#"{"hook_event_name":"SubagentStart","agent_id":"a1"}"#;

#[test]
fn a_clone_of_a_known_product_gets_the_offer_once_and_writes_only_its_mark() {
    let m = Machine::new("join-offer-plain");
    let folder = m.product_and_clone("Prod");
    let folder_before = snapshot(&folder);
    let store_before = snapshot(m.store.global_home());

    let first = m.start(&folder);
    assert_eq!(first.code, 0, "{}{}", first.stdout, first.stderr);
    assert!(first.stderr.is_empty(), "{}", first.stderr);
    assert_eq!(
        first.stdout.trim_end(),
        expected_text("webapi", "belongs", "Prod", "Prod")
    );
    same_files(&folder_before, &snapshot(&folder));
    same_files(&store_before, &snapshot(m.store.global_home()));
    the_one_mark(&m);

    let second = m.start(&folder);
    assert_eq!(second.code, 0);
    assert!(second.stdout.is_empty(), "{}", second.stdout);
    assert!(second.stderr.is_empty(), "{}", second.stderr);
}

#[test]
fn a_mark_older_than_a_day_lets_the_offer_return() {
    let m = Machine::new("join-offer-old-mark");
    let folder = m.product_and_clone("Prod");
    assert!(m.start(&folder).stdout.starts_with(OFFER_START));
    let mark = the_one_mark(&m);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    std::fs::write(&mark, (now - 25 * 3600).to_string()).unwrap();
    assert!(m.start(&folder).stdout.starts_with(OFFER_START));
    std::fs::write(&mark, (now - 23 * 3600).to_string()).unwrap();
    assert!(m.start(&folder).stdout.is_empty());
}

#[test]
fn a_repository_that_matches_nothing_gets_silence() {
    let m = Machine::new("join-offer-no-match");
    m.product_and_clone("Prod");
    let other = m.store.0.join("elsewhere");
    git_repo(&other.join("unrelated"), "something else entirely");
    let before = snapshot(&other);
    let run = m.start(&other);
    assert_eq!(run.code, 0);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    same_files(&before, &snapshot(&other));
    the_one_mark(&m);
}

#[test]
fn the_offer_reaches_a_session_through_the_profile_and_never_a_subagent() {
    let m = Machine::new("join-offer-context");
    let folder = m.product_and_clone("Prod");

    let subagent = m.start_in(&folder, "codex", SUBAGENT);
    assert_eq!(subagent.code, 0);
    assert!(subagent.stdout.is_empty(), "{}", subagent.stdout);
    assert!(!m.marks_folder().exists());

    let session = m.start_in(&folder, "codex", SESSION);
    assert_eq!(session.code, 0, "{}", session.stderr);
    let response: serde_json::Value = serde_json::from_str(&session.stdout).unwrap();
    assert_eq!(
        response["hookSpecificOutput"]["hookEventName"],
        "SessionStart"
    );
    assert_eq!(
        response["hookSpecificOutput"]["additionalContext"],
        expected_text("webapi", "belongs", "Prod", "Prod")
    );

    let again = m.start_in(&folder, "codex", SESSION);
    assert!(again.stdout.is_empty(), "{}", again.stdout);
}

#[test]
fn an_invalid_input_stays_absent() {
    let m = Machine::new("join-offer-invalid");
    let folder = m.product_and_clone("Prod");
    let run = m.start_in(&folder, "claude-module", "not json");
    assert_eq!(run.code, 0);
    let response: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    assert_eq!(
        response,
        serde_json::json!({"protocol": "vivac.claude.opening.v1", "status": "absent"})
    );
    assert!(!m.marks_folder().exists());
}

#[test]
fn only_the_start_of_a_session_offers() {
    let m = Machine::new("join-offer-other-hooks");
    let folder = m.product_and_clone("Prod");
    for args in [
        &["session", "end", "--hook", "--context", "opencode"][..],
        &["session", "end", "--hook"][..],
    ] {
        let run = m.run(&folder, args, SESSION);
        assert_eq!(run.code, 0);
        assert!(run.stdout.is_empty(), "{}", run.stdout);
    }
    assert!(!m.marks_folder().exists());
}

#[test]
fn a_project_without_a_name_to_show_is_not_offered() {
    let m = Machine::new("join-offer-nameless");
    let folder = m.product_and_clone("someone@example.com");
    let run = m.start(&folder);
    assert_eq!(run.code, 0);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    the_one_mark(&m);
}

#[test]
fn several_repositories_are_named_in_order_and_the_verb_agrees() {
    let m = Machine::new("join-offer-several");
    let first = m.store.0.join("Prod Suite");
    git_repo(&first.join("webapi"), "a");
    git_repo(&first.join("infra"), "b");
    git_repo(&first.join("docs"), "c");
    assert_eq!(m.run(&first, &["init", "--yes"], "").code, 0);
    let second = m.store.0.join("clones");
    for name in ["webapi", "infra", "docs"] {
        clone_repo(&first.join(name), &second.join(name));
    }
    let run = m.start(&second);
    assert_eq!(
        run.stdout.trim_end(),
        expected_text(
            "docs, infra and webapi",
            "belong",
            "Prod Suite",
            "\"Prod Suite\""
        )
    );
}

/// A folder whose repository matches nothing yet, then a project planted
/// that does: only a detection that runs again can see it.
fn folder_then_a_project_that_matches(m: &Machine) -> PathBuf {
    m.product_and_clone("Prod");
    let other = m.store.0.join("elsewhere");
    git_repo(&other.join("later"), "found later");
    let run = m.start(&other);
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    the_one_mark(m);
    let late = m.store.0.join("Late");
    clone_repo(&other.join("later"), &late.join("later"));
    assert_eq!(m.run(&late, &["init", "--yes"], "").code, 0);
    other
}

#[test]
fn a_detection_that_found_nothing_is_not_repeated_within_the_day() {
    let m = Machine::new("join-offer-no-match-kept");
    let other = folder_then_a_project_that_matches(&m);
    let again = m.start(&other);
    assert_eq!(again.code, 0);
    assert!(again.stdout.is_empty(), "{}", again.stdout);
    std::fs::remove_file(the_one_mark(&m)).unwrap();
    assert!(m.start(&other).stdout.starts_with(OFFER_START));
}

#[test]
fn a_new_repository_in_the_folder_detects_again_at_once() {
    let m = Machine::new("join-offer-new-repo");
    let other = folder_then_a_project_that_matches(&m);
    git_repo(&other.join("added"), "something added");
    let run = m.start(&other);
    assert_eq!(run.code, 0);
    assert!(run.stdout.starts_with(OFFER_START), "{}", run.stdout);
}
