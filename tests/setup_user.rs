//! `vivac setup claude-code --user`: the same integration, installed once in
//! Claude Code's own configuration folder.
//!
//! Every run points `CLAUDE_CONFIG_DIR` and `VIVAC_HOME` at temporary
//! folders, so no test here ever reads or writes a real configuration.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const GUARD: &str = "vivac session guard --hook";
const END: &str = "vivac session end --hook";
const PROMPT: &str = "vivac session prompt --hook";
const TOOL: &str = "vivac session tool --hook";
const FALLBACK: &str = "vivac session start --hook --context claude-fallback";

/// A machine of its own: a configuration folder, a vivac home and any number
/// of working folders, all removed when it goes.
struct Machine {
    base: PathBuf,
    config: PathBuf,
    home: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vivac-user-{name}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let machine = Machine {
            config: base.join("config"),
            home: base.join("vivac-home"),
            base,
        };
        for dir in [&machine.config, &machine.home] {
            std::fs::create_dir_all(dir).unwrap();
        }
        machine
    }

    fn folder(&self, name: &str) -> PathBuf {
        let dir = self.base.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .current_dir(cwd)
            .env("VIVAC_HOME", &self.home)
            .env("CLAUDE_CONFIG_DIR", &self.config)
            .env("HOME", &self.base)
            .env("USERPROFILE", &self.base)
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .args(args);
        command
    }

    /// Both streams together, and the exit code. Nobody answers a prompt.
    fn run(&self, cwd: &Path, args: &[&str]) -> (String, i32) {
        let output = self
            .command(cwd, args)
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

    fn user(&self, cwd: &Path, extra: &[&str]) -> (String, i32) {
        let mut args = vec!["setup", "claude-code", "--user"];
        args.extend_from_slice(extra);
        self.run(cwd, &args)
    }

    /// Stdout alone and the exit code, with a hook payload on stdin.
    fn hook(&self, cwd: &Path, args: &[&str], payload: &str) -> (String, i32) {
        use std::io::Write;
        let mut child = self
            .command(cwd, args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(payload.as_bytes());
        let output = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            output.status.code().unwrap_or(-1),
        )
    }

    fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    fn bundle(&self) -> PathBuf {
        self.config.join("skills").join("vivac-opening")
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.base).ok();
    }
}

fn json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn commands(settings: &serde_json::Value) -> Vec<String> {
    let mut found = Vec::new();
    for groups in settings["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for handler in group["hooks"].as_array().unwrap() {
                found.push(handler["command"].as_str().unwrap().to_string());
            }
        }
    }
    found
}

fn is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir).unwrap().next().is_none()
}

fn tree_snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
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

#[test]
fn it_writes_hooks_skills_and_the_bundle_into_the_config_dir_and_nothing_in_the_folder() {
    let m = Machine::new("writes");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);

    let mut found = commands(&json(&m.settings()));
    found.sort();
    let mut expected = vec![GUARD, END, PROMPT, TOOL, FALLBACK, FALLBACK];
    expected.sort();
    assert_eq!(found, expected);

    for skill in ["vivac-migrate", "vivac-agents", "vivac-artifacts"] {
        let file = m.config.join("skills").join(skill).join("SKILL.md");
        assert!(file.is_file(), "{file:?}");
    }
    for file in [
        ".claude-plugin/plugin.json",
        "hooks/hooks.json",
        "hooks/register.mjs",
        ".vivac-owned.json",
    ] {
        assert!(m.bundle().join(file).is_file(), "{file}");
    }
    assert!(is_empty(&cwd), "the working folder must stay empty");
    assert!(!m.base.join(".claude.json").exists());
}

#[test]
fn the_bundle_server_entry_is_the_only_difference_from_the_project_bundle() {
    let m = Machine::new("plugin");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let mut written = json(&m.bundle().join(".claude-plugin/plugin.json"));
    assert_eq!(
        written["mcpServers"],
        serde_json::json!({"vivac": {"command": "vivac", "args": ["mcp"]}})
    );
    written.as_object_mut().unwrap().remove("mcpServers");
    let project: serde_json::Value = serde_json::from_str(include_str!(
        "../src/setup/claude-opening/.claude-plugin/plugin.json"
    ))
    .unwrap();
    assert_eq!(written, project);
    for (file, source) in [
        (
            "hooks/hooks.json",
            include_str!("../src/setup/claude-opening/hooks/hooks.json"),
        ),
        (
            "hooks/register.mjs",
            include_str!("../src/setup/claude-opening/hooks/register.mjs"),
        ),
    ] {
        assert_eq!(
            std::fs::read_to_string(m.bundle().join(file)).unwrap(),
            source
        );
    }
}

#[test]
fn the_receipt_digests_match_the_files_written() {
    let m = Machine::new("receipt");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let receipt = json(&m.bundle().join(".vivac-owned.json"));
    let files = receipt["files"].as_object().unwrap();
    assert_eq!(files.len(), 3);
    for (file, digest) in files {
        let bytes = std::fs::read(m.bundle().join(file)).unwrap();
        assert_eq!(
            digest.as_str().unwrap(),
            format!("{:x}", Sha256::digest(&bytes))
        );
    }
}

#[test]
fn it_runs_inside_a_tree_and_still_writes_nothing_there() {
    let m = Machine::new("in-tree");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let before = tree_snapshot(&cwd);
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    assert_eq!(tree_snapshot(&cwd), before);
    assert!(!cwd.join(".claude").exists());
    assert!(!cwd.join(".mcp.json").exists());
}

#[test]
fn a_second_run_changes_nothing() {
    let m = Machine::new("again");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let before = tree_snapshot(&m.config);
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    assert!(out.contains("Nothing to write"), "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn it_adds_to_an_existing_settings_file_and_keeps_what_was_there() {
    let m = Machine::new("merge");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.settings(),
        r#"{
  "theme": "dark",
  "hooks": {
    "Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}],
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo pre"}]}]
  }
}
"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let after = json(&m.settings());
    assert_eq!(after["theme"], "dark");
    let found = commands(&after);
    for kept in ["echo done", "echo pre"] {
        assert!(found.iter().any(|c| c == kept), "{kept} lost: {found:?}");
    }
    for ours in [GUARD, END, PROMPT, FALLBACK] {
        assert!(found.iter().any(|c| c == ours), "{ours} missing: {found:?}");
    }
}

#[test]
fn it_refuses_a_settings_file_that_is_not_json_and_writes_nothing() {
    let m = Machine::new("broken");
    let cwd = m.folder("no-tree");
    std::fs::write(m.settings(), "{ \"theme\": ").unwrap();
    let before = tree_snapshot(&m.config);
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn it_refuses_a_conflicting_hook_and_writes_nothing() {
    let m = Machine::new("conflict");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.settings(),
        r#"{"hooks": {"UserPromptSubmit": [{"hooks": [{"type": "command", "command": "vivac session guard --hook --other"}]}]}}"#,
    )
    .unwrap();
    let before = tree_snapshot(&m.config);
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn dry_run_writes_nothing_and_shows_the_plan() {
    let m = Machine::new("dry");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert!(out.contains("settings.json"), "{out}");
    assert!(is_empty(&m.config));
    assert!(is_empty(&cwd));
}

#[test]
fn without_a_terminal_and_without_yes_it_asks_for_yes_and_writes_nothing() {
    let m = Machine::new("no-terminal");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &[]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("--user --yes"), "{out}");
    assert!(is_empty(&m.config));
}

#[test]
fn it_refuses_a_missing_config_dir_without_creating_it() {
    let m = Machine::new("missing");
    let cwd = m.folder("no-tree");
    std::fs::remove_dir(&m.config).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(!m.config.exists());
}

#[test]
fn undo_removes_only_its_own_entries() {
    let m = Machine::new("undo");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.settings(),
        r#"{"theme": "dark", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}]}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(m.config.join("skills").join("mine")).unwrap();
    std::fs::write(
        m.config.join("skills").join("mine").join("SKILL.md"),
        "mine",
    )
    .unwrap();
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);

    let after = json(&m.settings());
    assert_eq!(after["theme"], "dark");
    assert_eq!(commands(&after), vec!["echo done".to_string()]);
    for gone in [
        "vivac-migrate",
        "vivac-agents",
        "vivac-artifacts",
        "vivac-opening",
    ] {
        assert!(!m.config.join("skills").join(gone).exists(), "{gone}");
    }
    assert_eq!(
        std::fs::read_to_string(m.config.join("skills").join("mine").join("SKILL.md")).unwrap(),
        "mine"
    );
}

#[test]
fn undo_keeps_the_config_dir_the_skills_dir_and_an_emptied_settings_file() {
    let m = Machine::new("undo-empty");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);
    assert!(m.config.is_dir());
    assert!(m.config.join("skills").is_dir());
    assert_eq!(json(&m.settings()), serde_json::json!({}));
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);
    assert!(out.contains("Nothing to undo"), "{out}");
}

#[test]
fn undo_keeps_an_edited_bundle_and_says_so() {
    let m = Machine::new("undo-edited");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let hooks = m.bundle().join("hooks").join("hooks.json");
    let mut edited = std::fs::read_to_string(&hooks).unwrap();
    edited.push('\n');
    std::fs::write(&hooks, &edited).unwrap();
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);
    assert!(out.contains("kept"), "{out}");
    assert_eq!(std::fs::read_to_string(&hooks).unwrap(), edited);
    assert!(!m.config.join("skills").join("vivac-agents").exists());
}

#[test]
fn undo_dry_run_writes_nothing() {
    let m = Machine::new("undo-dry");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let before = tree_snapshot(&m.config);
    let out = m.ok(
        &cwd,
        &["setup", "claude-code", "--user", "--undo", "--dry-run"],
    );
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn it_lists_a_registered_tree_with_project_files_and_never_touches_it() {
    let m = Machine::new("doubled");
    let twice = m.folder("doubled-tree");
    m.ok(&twice, &["init", "--yes"]);
    m.ok(&twice, &["setup", "claude-code", "--yes"]);
    let plain = m.folder("plain-tree");
    m.ok(&plain, &["init", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    let before = tree_snapshot(&twice);

    let out = m.ok(&elsewhere, &["setup", "claude-code", "--user", "--yes"]);
    let listed: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("&& vivac setup claude-code --undo"))
        .collect();
    assert_eq!(listed.len(), 1, "{out}");
    assert!(listed[0].contains("doubled-tree"), "{out}");
    assert!(listed[0].trim_start().starts_with("cd "), "{out}");
    assert!(out.contains("sees vivac's tools twice"), "{out}");
    // `f4284`: the cost a person meets first is the question in each
    // repository below, and the answer kept inside it.
    assert!(
        out.contains("keeps the answer inside that repository"),
        "{out}"
    );
    assert!(!out.contains("plain-tree"), "{out}");
    assert_eq!(tree_snapshot(&twice), before);

    let preview = m.ok(&elsewhere, &["setup", "claude-code", "--user", "--dry-run"]);
    assert!(preview.contains("doubled-tree"), "{preview}");
}

#[test]
fn an_unreadable_registry_is_one_line_and_not_a_failure() {
    let m = Machine::new("registry");
    let cwd = m.folder("no-tree");
    std::fs::write(m.home.join("projects"), "not json").unwrap();
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    assert!(
        out.contains("registry of known trees could not be read"),
        "{out}"
    );
    assert!(m.settings().is_file());
}

#[test]
fn opencode_has_no_user_mode() {
    let m = Machine::new("opencode");
    let cwd = m.folder("no-tree");
    let (out, code) = m.run(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("OpenCode already reads the project configuration of the parent folder, so run vivac setup opencode in the folder that holds the tree."),
        "{out}"
    );
    assert!(is_empty(&m.config));
}

#[test]
fn the_moved_flags_are_still_refused_with_user() {
    let m = Machine::new("tombstone");
    let cwd = m.folder("no-tree");
    let (out, code) = m.run(&cwd, &["setup", "claude-code", "--user", "--new-tree"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac init's"), "{out}");
    assert!(is_empty(&m.config));
}

#[test]
fn user_is_a_flag_of_setup_alone() {
    let m = Machine::new("init-user");
    let cwd = m.folder("no-tree");
    let (out, code) = m.run(&cwd, &["init", "--user", "--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(!cwd.join(".vivac").exists());
}

#[test]
fn every_installed_hook_command_is_silent_and_exits_zero_outside_a_tree() {
    let m = Machine::new("hooks");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let found = commands(&json(&m.settings()));
    assert_eq!(found.len(), 6);
    let payload = format!(
        r#"{{"hook_event_name":"UserPromptSubmit","session_id":"s1","cwd":{},"prompt":"hello","stop_hook_active":false}}"#,
        serde_json::to_string(&cwd.to_string_lossy()).unwrap()
    );
    for command in found {
        let mut words = command.split_whitespace();
        assert_eq!(words.next(), Some("vivac"), "{command}");
        let args: Vec<&str> = words.collect();
        let (stdout, code) = m.hook(&cwd, &args, &payload);
        assert_eq!(code, 0, "{command}: {stdout}");
        if command == GUARD {
            assert_eq!(stdout.trim_end(), r#"{"continue":true}"#, "{command}");
        } else {
            assert_eq!(stdout, "", "{command}");
        }
    }
}

#[test]
fn doctor_calls_a_user_level_setup_user_level() {
    let m = Machine::new("doctor");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let (before, _) = m.run(&cwd, &["doctor"]);
    assert!(
        before.contains("no project configuration found"),
        "{before}"
    );
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let (after, _) = m.run(&cwd, &["doctor"]);
    assert!(after.contains("user-level"), "{after}");
    assert!(!after.contains("no project configuration found"), "{after}");
}

#[test]
fn doctor_ignores_unrelated_project_settings_beside_a_user_level_setup() {
    let m = Machine::new("doctor-unrelated");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    std::fs::write(
        cwd.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"other@other":false},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let (out, _) = m.run(&cwd, &["doctor"]);
    assert!(out.contains("user-level setup"), "{out}");
    assert!(!out.contains("expected hook is missing"), "{out}");
    assert!(!out.contains(".mcp.json: file is missing"), "{out}");
}

#[test]
fn doctor_finds_no_setup_when_only_unrelated_project_settings_exist() {
    let m = Machine::new("doctor-unrelated-alone");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::create_dir_all(cwd.join(".claude")).unwrap();
    std::fs::write(
        cwd.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"other@other":false}}"#,
    )
    .unwrap();
    let (out, _) = m.run(&cwd, &["doctor"]);
    assert!(out.contains("no project configuration found"), "{out}");
    assert!(!out.contains("expected hook is missing"), "{out}");
}
