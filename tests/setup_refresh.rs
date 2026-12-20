//! `vivac setup --refresh`: what the setup this machine already has would
//! do under this version, listed and asked about once.
//!
//! Every run points `HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and
//! `VIVAC_HOME` at temporary folders, so no test here ever reads or writes
//! a real configuration or the real registry. Nobody answers a prompt: the
//! terminal path is made of the same pieces these tests check one by one.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const NOT_SET_UP: &str =
    "vivac is not set up anywhere on this machine yet: run vivac setup <harness> in a project.";
const NEED_YOU: &str =
    "These need you: setup there will not overwrite what it did not write. Run it there to see why:";
const NO_TERMINAL: &str = "In a terminal, vivac setup --refresh asks and does this for you.";
const DRY_RUN: &str = "Nothing written: --dry-run.";

struct Machine {
    base: PathBuf,
    claude: PathBuf,
    codex: PathBuf,
    home: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vivac-refresh-{name}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let machine = Machine {
            claude: base.join("claude"),
            codex: base.join("codex"),
            home: base.join("vivac-home"),
            base,
        };
        for dir in [&machine.claude, &machine.codex, &machine.home] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::create_dir_all(machine.base.join("xdg").join("opencode")).unwrap();
        machine
    }

    fn folder(&self, name: &str) -> PathBuf {
        let dir = self.base.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A folder with its own tree, ready for a harness to be set up in it.
    fn project(&self, name: &str) -> PathBuf {
        let dir = self.folder(name);
        self.ok(&dir, &["init", "--yes"]);
        dir
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> (String, i32) {
        let output = Command::new(BIN)
            .current_dir(cwd)
            .env("VIVAC_HOME", &self.home)
            .env("CLAUDE_CONFIG_DIR", &self.claude)
            .env("CODEX_HOME", &self.codex)
            .env("XDG_CONFIG_HOME", self.base.join("xdg"))
            .env("HOME", &self.base)
            .env("USERPROFILE", &self.base)
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr),
            output.status.code().unwrap_or(-1),
        )
    }

    fn ok(&self, cwd: &Path, args: &[&str]) -> String {
        let (text, code) = self.run(cwd, args);
        assert_eq!(
            code,
            0,
            "`vivac {}` failed with {code}:\n{text}",
            args.join(" ")
        );
        text
    }

    /// Everything a refresh could write, as bytes: the whole machine.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        let mut pending = vec![self.base.clone()];
        while let Some(next) = pending.pop() {
            for entry in std::fs::read_dir(next).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    files.push((path.clone(), std::fs::read(path).unwrap()));
                }
            }
        }
        files.sort();
        files
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

/// Takes the hooks of one event out of a JSON file, as a setup from before
/// that hook existed would have left it.
fn drop_hook_event(path: &Path, event: &str) {
    let mut root: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    root["hooks"].as_object_mut().unwrap().remove(event);
    std::fs::write(path, serde_json::to_string_pretty(&root).unwrap()).unwrap();
}

/// A Claude Code project whose setup lacks a hook the current one writes.
fn stale_claude_project(m: &Machine, name: &str) -> PathBuf {
    let dir = m.project(name);
    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    drop_hook_event(&dir.join(".claude").join("settings.json"), "Stop");
    dir
}

#[test]
fn a_machine_with_no_setup_says_so() {
    let m = Machine::new("nothing");
    let cwd = m.folder("anywhere");
    m.ok(&cwd, &["init", "--yes"]);
    let out = m.ok(&cwd, &["setup", "--refresh"]);
    assert_eq!(out.trim_end(), NOT_SET_UP, "{out}");
}

#[test]
fn a_project_just_set_up_is_current() {
    let m = Machine::new("current");
    let dir = m.project("fresh");
    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    let out = m.ok(&dir, &["setup", "--refresh"]);
    assert_eq!(
        out.trim_end(),
        "Setup is current in the one place vivac set it up.",
        "{out}"
    );
}

#[test]
fn every_place_is_counted_when_all_are_current() {
    let m = Machine::new("count");
    let dir = m.project("both");
    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    m.ok(&dir, &["setup", "codex", "--yes"]);
    let out = m.ok(&dir, &["setup", "--refresh"]);
    assert_eq!(
        out.trim_end(),
        "Setup is current in all 2 places vivac set it up.",
        "{out}"
    );
}

#[test]
fn an_old_setup_is_listed_and_nothing_is_written_without_a_terminal() {
    let m = Machine::new("stale");
    let dir = stale_claude_project(&m, "stale-project");
    let before = m.snapshot();

    let (out, code) = m.run(&dir, &["setup", "--refresh"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("vivac setup --refresh will, in "), "{out}");
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(row.contains("stale-project"), "{row}");
    assert!(
        row.contains("claude-code setup, written by an earlier vivac"),
        "{row}"
    );
    assert!(out.contains(NO_TERMINAL), "{out}");
    assert!(!out.contains(DRY_RUN), "{out}");
    assert_eq!(m.snapshot(), before, "a refresh without a terminal wrote");
}

#[test]
fn dry_run_shows_the_same_plan_and_closes_with_its_own_line() {
    let m = Machine::new("dry");
    let dir = stale_claude_project(&m, "dry-project");
    let before = m.snapshot();

    let (asked, _) = m.run(&dir, &["setup", "--refresh"]);
    let (out, code) = m.run(&dir, &["setup", "--refresh", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.trim_end().ends_with(DRY_RUN), "{out}");
    assert!(!out.contains(NO_TERMINAL), "{out}");
    let plan = |text: &str| {
        text.lines()
            .filter(|l| l.trim_start().starts_with("update"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(plan(&out), plan(&asked));
    assert_eq!(m.snapshot(), before);
}

#[test]
fn a_conflict_is_listed_with_its_command_and_never_planned() {
    let m = Machine::new("conflict");
    let stale = stale_claude_project(&m, "plain-stale");
    let blocked = m.project("blocked-project");
    m.ok(&blocked, &["setup", "claude-code", "--yes"]);
    std::fs::write(
        blocked
            .join(".claude")
            .join("skills")
            .join("vivac-migrate")
            .join("SKILL.md"),
        "A skill somebody wrote by hand.\n",
    )
    .unwrap();
    let before = m.snapshot();

    let (out, code) = m.run(&stale, &["setup", "--refresh"]);
    assert_eq!(code, 0, "{out}");
    let (plan, rest) = out.split_once(NEED_YOU).expect(&out);
    assert!(plan.contains("plain-stale"), "{out}");
    assert!(!plan.contains("blocked-project"), "{out}");
    let command = rest
        .lines()
        .find(|l| l.contains("blocked-project"))
        .unwrap_or_else(|| panic!("no command for the conflict:\n{out}"));
    assert!(command.trim_start().starts_with("cd "), "{command}");
    assert!(command.ends_with("&& vivac setup claude-code"), "{command}");
    assert!(!rest.contains("plain-stale"), "{out}");
    assert_eq!(m.snapshot(), before);
}

#[test]
fn a_conflict_alone_has_nothing_to_ask_about() {
    let m = Machine::new("conflict-alone");
    let blocked = m.project("only-blocked");
    m.ok(&blocked, &["setup", "claude-code", "--yes"]);
    std::fs::write(
        blocked
            .join(".claude")
            .join("skills")
            .join("vivac-migrate")
            .join("SKILL.md"),
        "A skill somebody wrote by hand.\n",
    )
    .unwrap();
    let out = m.ok(&blocked, &["setup", "--refresh"]);
    assert!(out.contains(NEED_YOU), "{out}");
    assert!(out.contains("only-blocked"), "{out}");
    assert!(!out.contains("update"), "{out}");
    assert!(!out.contains(NO_TERMINAL), "{out}");
}

#[test]
fn an_old_user_level_setup_is_listed_as_user_level() {
    let m = Machine::new("user");
    let cwd = m.folder("elsewhere");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    drop_hook_event(&m.codex.join("hooks.json"), "Stop");
    let before = m.snapshot();

    let out = m.ok(&cwd, &["setup", "--refresh"]);
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(
        row.contains("codex user-level setup, written by an earlier vivac"),
        "{row}"
    );
    assert!(row.contains("codex"), "{row}");
    assert!(out.contains(NO_TERMINAL), "{out}");
    assert_eq!(m.snapshot(), before);
}

#[test]
fn a_registry_that_cannot_be_read_is_said_and_the_user_level_is_still_checked() {
    let m = Machine::new("registry");
    let cwd = m.folder("elsewhere");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    drop_hook_event(&m.codex.join("hooks.json"), "Stop");
    std::fs::write(m.home.join("projects"), "not json").unwrap();

    let out = m.ok(&cwd, &["setup", "--refresh"]);
    assert!(
        out.contains(
            "The registry of known trees could not be read, so project setups were not looked for."
        ),
        "{out}"
    );
    assert!(out.contains("codex user-level setup"), "{out}");
}

#[test]
fn it_refuses_yes_since_it_asks_a_person() {
    let m = Machine::new("yes");
    let cwd = m.folder("anywhere");
    let (out, code) = m.run(&cwd, &["setup", "--refresh", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains(
            "--refresh can write in other projects too, so it asks a person: run it in a terminal."
        ),
        "{out}"
    );
}

#[test]
fn it_refuses_a_harness_user_or_undo() {
    let m = Machine::new("target");
    let cwd = m.folder("anywhere");
    for extra in [&["codex"][..], &["--user"][..], &["--undo"][..]] {
        let mut args = vec!["setup", "--refresh"];
        args.extend_from_slice(extra);
        let (out, code) = m.run(&cwd, &args);
        assert_eq!(code, 2, "{extra:?}: {out}");
        assert!(
            out.contains(
                "--refresh looks at every setup on this machine; it takes no harness, --user or --undo."
            ),
            "{extra:?}: {out}"
        );
    }
}

#[test]
fn the_help_announces_it() {
    let m = Machine::new("help");
    let cwd = m.folder("anywhere");
    let out = m.ok(&cwd, &["--help"]);
    assert!(out.contains("vivac setup --refresh [--dry-run]"), "{out}");
    assert!(out.contains("and offers the setup the"), "{out}");
}

#[test]
fn an_old_opencode_user_level_setup_is_listed_as_user_level() {
    let m = Machine::new("opencode-user");
    let cwd = m.folder("elsewhere");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let config = m.base.join("xdg").join("opencode").join("opencode.json");
    std::fs::write(&config, "{}\n").unwrap();
    let before = m.snapshot();

    let out = m.ok(&cwd, &["setup", "--refresh"]);
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(
        row.contains("opencode user-level setup, written by an earlier vivac"),
        "{row}"
    );
    assert!(out.contains(NO_TERMINAL), "{out}");
    assert_eq!(m.snapshot(), before);
}

#[test]
fn a_claude_setup_without_the_session_end_hook_is_listed_for_refresh_and_a_refresh_adds_it() {
    let m = Machine::new("session-end-project");
    let dir = m.project("no-end-hook");
    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    let settings = dir.join(".claude").join("settings.json");
    drop_hook_event(&settings, "SessionEnd");
    let before = m.snapshot();

    let out = m.ok(&dir, &["setup", "--refresh"]);
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(row.contains("no-end-hook"), "{row}");
    assert_eq!(m.snapshot(), before, "a refresh without a terminal wrote");

    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    let text = std::fs::read_to_string(&settings).unwrap();
    assert_eq!(
        text.matches("vivac session ended --hook").count(),
        1,
        "{text}"
    );
    let out = m.ok(&dir, &["setup", "--refresh"]);
    assert!(out.contains("Setup is current"), "{out}");
}

#[test]
fn a_user_level_claude_setup_without_the_session_end_hook_is_listed_for_refresh() {
    let m = Machine::new("session-end-user");
    let cwd = m.folder("elsewhere");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    drop_hook_event(&m.claude.join("settings.json"), "SessionEnd");
    let out = m.ok(&cwd, &["setup", "--refresh"]);
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(
        row.contains("claude-code user-level setup, written by an earlier vivac"),
        "{row}"
    );
}

#[test]
fn a_claude_setup_with_the_earlier_tool_matcher_is_listed_for_refresh() {
    let m = Machine::new("old-tool-matcher");
    let dir = m.project("old-matcher");
    m.ok(&dir, &["setup", "claude-code", "--yes"]);
    let current = m.ok(&dir, &["setup", "--refresh"]);
    assert!(current.contains("Setup is current"), "{current}");
    let settings = dir.join(".claude").join("settings.json");
    let mut root: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    root["hooks"]["PreToolUse"][0]["matcher"] =
        serde_json::json!("Read|Write|Edit|MultiEdit|NotebookEdit");
    std::fs::write(&settings, serde_json::to_string_pretty(&root).unwrap()).unwrap();
    let out = m.ok(&dir, &["setup", "--refresh"]);
    let row = out
        .lines()
        .find(|l| l.trim_start().starts_with("update"))
        .unwrap_or_else(|| panic!("no update row:\n{out}"));
    assert!(
        row.contains("claude-code setup, written by an earlier vivac"),
        "{row}"
    );
}
