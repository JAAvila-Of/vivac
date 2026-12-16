//! `vivac setup codex --user`: the same integration, installed once in
//! Codex's own home folder.
//!
//! Every run points `CODEX_HOME` and `VIVAC_HOME` at temporary folders, so no
//! test here ever reads or writes a real configuration.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const START: &str = "vivac session start --hook --context codex";
const END: &str = "vivac session end --hook";
const PROMPT: &str = "vivac session prompt --hook";
const TOOL: &str = "vivac session tool --hook";

/// A machine of its own: a Codex home, a vivac home and any number of
/// working folders, all removed when it goes.
struct Machine {
    base: PathBuf,
    codex: PathBuf,
    home: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vivac-user-codex-{name}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let machine = Machine {
            codex: base.join("codex"),
            home: base.join("vivac-home"),
            base,
        };
        for dir in [&machine.codex, &machine.home] {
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
            .env("CODEX_HOME", &self.codex)
            .env("CLAUDE_CONFIG_DIR", self.base.join(".claude"))
            .env("HOME", &self.base)
            .env("USERPROFILE", &self.base)
            .env("XDG_CONFIG_HOME", self.base.join(".config"))
            .env("TZ", "UTC")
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
        let mut args = vec!["setup", "codex", "--user"];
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

    fn config(&self) -> PathBuf {
        self.codex.join("config.toml")
    }

    fn hooks(&self) -> PathBuf {
        self.codex.join("hooks.json")
    }

    fn skill(&self, name: &str) -> PathBuf {
        self.codex.join("skills").join(name).join("SKILL.md")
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

fn commands(hooks: &serde_json::Value) -> Vec<String> {
    let mut found = Vec::new();
    for groups in hooks["hooks"].as_object().unwrap().values() {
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
fn it_writes_the_server_the_hooks_and_the_skills_into_codex_home_and_nothing_in_the_folder() {
    let m = Machine::new("writes");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);

    let config = std::fs::read_to_string(m.config()).unwrap();
    assert!(config.contains("[mcp_servers.vivac]"), "{config}");
    assert!(config.contains("command = \"vivac\""), "{config}");
    assert!(config.contains("args = [\"mcp\"]"), "{config}");
    assert!(config.contains("# added by vivac setup codex"), "{config}");
    assert!(
        config.contains("# end of what vivac setup codex added"),
        "{config}"
    );
    assert!(!config.contains("hooks.state"), "{config}");

    let hooks = json(&m.hooks());
    let mut found = commands(&hooks);
    found.sort();
    let mut expected = vec![START, START, END, PROMPT, TOOL];
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(
        hooks["hooks"]["SessionStart"][0]["matcher"],
        "startup|resume|clear|compact"
    );

    for skill in ["vivac-migrate", "vivac-agents", "vivac-artifacts"] {
        assert!(m.skill(skill).is_file(), "{skill}");
    }
    assert!(is_empty(&cwd), "the working folder must stay empty");
    assert!(!m.base.join(".agents").exists());
    assert!(!m.base.join(".codex").exists());
}

#[test]
fn the_hook_entries_match_what_project_setup_writes() {
    let m = Machine::new("same-as-project");
    let project = m.folder("project");
    m.ok(&project, &["init", "--yes"]);
    m.ok(&project, &["setup", "codex", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    m.ok(&elsewhere, &["setup", "codex", "--user", "--yes"]);
    assert_eq!(json(&m.hooks()), json(&project.join(".codex/hooks.json")));
    assert_eq!(
        std::fs::read_to_string(m.config()).unwrap(),
        std::fs::read_to_string(project.join(".codex/config.toml")).unwrap()
    );
    for skill in ["vivac-migrate", "vivac-agents", "vivac-artifacts"] {
        assert_eq!(
            std::fs::read(m.skill(skill)).unwrap(),
            std::fs::read(project.join(".agents/skills").join(skill).join("SKILL.md")).unwrap(),
            "{skill}"
        );
    }
}

#[test]
fn it_runs_inside_a_tree_and_still_writes_nothing_there() {
    let m = Machine::new("in-tree");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let before = tree_snapshot(&cwd);
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    assert_eq!(tree_snapshot(&cwd), before);
}

#[test]
fn it_falls_back_to_dot_codex_in_the_home_folder() {
    let m = Machine::new("fallback");
    let cwd = m.folder("no-tree");
    let fallback = m.base.join(".codex");
    std::fs::create_dir_all(&fallback).unwrap();
    let mut command = m.command(&cwd, &["setup", "codex", "--user", "--yes"]);
    command.env("CODEX_HOME", "");
    let output = command.stdin(Stdio::null()).output().unwrap();
    assert!(output.status.success());
    assert!(fallback.join("hooks.json").is_file());
    assert!(fallback.join("config.toml").is_file());
    assert!(is_empty(&m.codex));
}

#[test]
fn a_second_run_changes_nothing() {
    let m = Machine::new("again");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let before = tree_snapshot(&m.codex);
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    assert!(out.contains("Nothing to write"), "{out}");
    assert_eq!(tree_snapshot(&m.codex), before);
}

#[test]
fn it_adds_to_an_existing_config_and_hooks_file_and_keeps_what_was_there() {
    let m = Machine::new("merge");
    let cwd = m.folder("no-tree");
    let config = "model = \"some-model\"\n\n[mcp_servers.other]\ncommand = \"other\"\n\n[hooks.state]\nkept = true\n";
    std::fs::write(m.config(), config).unwrap();
    std::fs::write(
        m.hooks(),
        r#"{
  "hooks": {
    "Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}],
    "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "echo pre"}]}]
  }
}
"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);

    let after = std::fs::read_to_string(m.config()).unwrap();
    assert!(after.starts_with(config), "{after}");
    assert!(after.contains("[mcp_servers.vivac]"), "{after}");

    let found = commands(&json(&m.hooks()));
    for kept in ["echo done", "echo pre"] {
        assert!(found.iter().any(|c| c == kept), "{kept} lost: {found:?}");
    }
    for ours in [START, END, PROMPT] {
        assert!(found.iter().any(|c| c == ours), "{ours} missing: {found:?}");
    }
}

#[test]
fn it_refuses_a_hooks_file_that_is_not_json_and_writes_nothing() {
    let m = Machine::new("broken-json");
    let cwd = m.folder("no-tree");
    std::fs::write(m.hooks(), "{ not json").unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert_eq!(std::fs::read_to_string(m.hooks()).unwrap(), "{ not json");
    assert!(!m.config().exists());
    assert!(!m.codex.join("skills").exists());
}

#[test]
fn it_refuses_a_foreign_vivac_server_table_and_a_half_written_block() {
    let m = Machine::new("broken-toml");
    let cwd = m.folder("no-tree");
    for (text, needle) in [
        (
            "[mcp_servers.vivac]\ncommand = \"something-else\"\n",
            "[mcp_servers.vivac]",
        ),
        ("# added by vivac setup codex\n[x]\n", "closing"),
    ] {
        std::fs::write(m.config(), text).unwrap();
        let (out, code) = m.user(&cwd, &["--yes"]);
        assert_ne!(code, 0, "{out}");
        assert!(out.contains(needle), "{out}");
        assert!(out.contains("Nothing written"), "{out}");
        assert_eq!(std::fs::read_to_string(m.config()).unwrap(), text);
        assert!(!m.hooks().exists());
        assert!(!m.codex.join("skills").exists());
    }
}

#[test]
fn it_refuses_a_custom_opening_hook_and_writes_nothing() {
    let m = Machine::new("conflict");
    let cwd = m.folder("no-tree");
    let text = r#"{"hooks":{"SessionStart":[{"matcher":"startup","hooks":[{"type":"command","command":"vivac session start --hook --context codex","additionalContextLimit":0,"async":false}]}]}}"#;
    std::fs::write(m.hooks(), text).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("custom or duplicate settings"), "{out}");
    assert_eq!(std::fs::read_to_string(m.hooks()).unwrap(), text);
    assert!(!m.config().exists());
}

#[test]
fn it_refuses_a_changed_skill_and_writes_nothing() {
    let m = Machine::new("skill");
    let cwd = m.folder("no-tree");
    std::fs::create_dir_all(m.skill("vivac-agents").parent().unwrap()).unwrap();
    std::fs::write(m.skill("vivac-agents"), "mine\n").unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.config().exists());
    assert!(!m.hooks().exists());
}

#[test]
fn dry_run_writes_nothing_and_shows_the_plan() {
    let m = Machine::new("dry");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("config.toml"), "{out}");
    assert!(out.contains("hooks.json"), "{out}");
    assert!(out.contains("skills/vivac-migrate/SKILL.md"), "{out}");
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert!(is_empty(&m.codex));
    assert!(is_empty(&cwd));
}

#[test]
fn without_a_terminal_and_without_yes_it_asks_for_yes_and_writes_nothing() {
    let m = Machine::new("no-terminal");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &[]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("--yes"), "{out}");
    assert!(is_empty(&m.codex));
}

#[test]
fn it_refuses_a_missing_codex_home_without_creating_it() {
    let m = Machine::new("missing");
    let cwd = m.folder("no-tree");
    std::fs::remove_dir_all(&m.codex).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.codex.exists());
}

#[test]
fn the_closing_text_sends_the_person_to_codex_for_the_hooks_and_says_what_was_written() {
    let m = Machine::new("closing");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    assert!(out.contains("Written."), "{out}");
    assert!(out.contains("approve"), "{out}");
    assert!(out.contains("/hooks"), "{out}");
    assert!(out.contains("Codex"), "{out}");
    assert!(
        out.contains("vivac setup codex --user --undo"),
        "user-level undo is named: {out}"
    );
    assert!(!out.contains("trust_level"), "{out}");
    assert!(!out.contains("[projects."), "{out}");
    assert!(!out.contains("is trusted"), "{out}");
}

#[test]
fn undo_removes_only_its_own_entries() {
    let m = Machine::new("undo");
    let cwd = m.folder("no-tree");
    let config = "model = \"some-model\"\n\n[hooks.state]\nkept = true\n";
    std::fs::write(m.config(), config).unwrap();
    std::fs::write(
        m.hooks(),
        r#"{
  "hooks": {
    "Stop": [{"hooks": [{"type": "command", "command": "echo done"}]}]
  }
}
"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--undo", "--yes"]);
    assert!(out.contains("hooks.state"), "{out}");

    assert_eq!(std::fs::read_to_string(m.config()).unwrap(), config);
    assert_eq!(commands(&json(&m.hooks())), vec!["echo done".to_string()]);
    for skill in ["vivac-migrate", "vivac-agents", "vivac-artifacts"] {
        assert!(!m.skill(skill).exists(), "{skill}");
        assert!(!m.skill(skill).parent().unwrap().exists(), "{skill}");
    }
    assert!(m.codex.join("skills").is_dir());
}

#[test]
fn undo_keeps_codex_home_and_both_files_even_when_nothing_else_is_left() {
    let m = Machine::new("undo-empty");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "codex", "--user", "--undo", "--yes"]);
    assert!(m.codex.is_dir());
    assert!(m.config().is_file());
    assert!(m.hooks().is_file());
    assert!(!std::fs::read_to_string(m.config())
        .unwrap()
        .contains("vivac"));
    assert!(json(&m.hooks()).as_object().unwrap().is_empty());
    assert!(m.codex.join("skills").is_dir());
}

#[test]
fn undo_keeps_an_edited_skill() {
    let m = Machine::new("undo-edited");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let mut text = std::fs::read_to_string(m.skill("vivac-agents")).unwrap();
    text.push_str("\nmine\n");
    std::fs::write(m.skill("vivac-agents"), &text).unwrap();
    m.ok(&cwd, &["setup", "codex", "--user", "--undo", "--yes"]);
    assert_eq!(
        std::fs::read_to_string(m.skill("vivac-agents")).unwrap(),
        text
    );
    assert!(!m.skill("vivac-migrate").exists());
}

#[test]
fn undo_with_nothing_to_undo_says_so() {
    let m = Machine::new("undo-nothing");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--undo", "--yes"]);
    assert!(out.contains("Nothing to undo"), "{out}");
    assert!(is_empty(&m.codex));
}

#[test]
fn undo_dry_run_writes_nothing() {
    let m = Machine::new("undo-dry");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let before = tree_snapshot(&m.codex);
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--undo", "--dry-run"]);
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert_eq!(tree_snapshot(&m.codex), before);
}

#[test]
fn it_lists_a_registered_tree_with_the_codex_project_setup_and_never_touches_it() {
    let m = Machine::new("doubled");
    let twice = m.folder("doubled-tree");
    m.ok(&twice, &["init", "--yes"]);
    m.ok(&twice, &["setup", "codex", "--yes"]);
    let plain = m.folder("plain-tree");
    m.ok(&plain, &["init", "--yes"]);
    let claude_only = m.folder("claude-tree");
    m.ok(&claude_only, &["init", "--yes"]);
    m.ok(&claude_only, &["setup", "claude-code", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    let before = tree_snapshot(&twice);

    let out = m.ok(&elsewhere, &["setup", "codex", "--user", "--yes"]);
    let listed: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("&& vivac setup codex --undo"))
        .collect();
    assert_eq!(listed.len(), 1, "{out}");
    assert!(listed[0].contains("doubled-tree"), "{out}");
    assert!(listed[0].trim_start().starts_with("cd "), "{out}");
    assert!(out.contains("every vivac hook runs twice"), "{out}");
    assert!(out.contains("sees vivac's tools twice"), "{out}");
    assert!(!out.contains("plain-tree"), "{out}");
    assert!(!out.contains("claude-tree"), "{out}");
    assert_eq!(tree_snapshot(&twice), before);

    let preview = m.ok(&elsewhere, &["setup", "codex", "--user", "--dry-run"]);
    assert!(preview.contains("doubled-tree"), "{preview}");
}

#[test]
fn a_tree_with_only_the_marked_server_block_is_listed_too() {
    let m = Machine::new("doubled-block");
    let twice = m.folder("block-tree");
    m.ok(&twice, &["init", "--yes"]);
    m.ok(&twice, &["setup", "codex", "--yes"]);
    std::fs::remove_file(twice.join(".codex/hooks.json")).unwrap();
    let elsewhere = m.folder("elsewhere");
    let out = m.ok(&elsewhere, &["setup", "codex", "--user", "--dry-run"]);
    assert!(out.contains("block-tree"), "{out}");
}

#[test]
fn an_unreadable_registry_is_one_line_and_not_a_failure() {
    let m = Machine::new("registry");
    let cwd = m.folder("no-tree");
    std::fs::write(m.home.join("projects"), "not json").unwrap();
    let out = m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    assert!(
        out.contains("registry of known trees could not be read"),
        "{out}"
    );
    assert!(m.hooks().is_file());
}

#[test]
fn the_moved_flags_are_still_refused_with_user() {
    let m = Machine::new("tombstone");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--new-tree"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac init's"), "{out}");
    assert!(is_empty(&m.codex));
}

#[test]
fn every_installed_hook_command_is_silent_and_exits_zero_outside_a_tree() {
    let m = Machine::new("hooks");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let found = commands(&json(&m.hooks()));
    assert_eq!(found.len(), 5);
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
        assert_eq!(stdout, "", "{command}");
    }
}

#[test]
fn doctor_calls_a_user_level_codex_setup_user_level() {
    let m = Machine::new("doctor");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let (before, _) = m.run(&cwd, &["doctor"]);
    assert!(
        before.contains("no project configuration found"),
        "{before}"
    );
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let (after, _) = m.run(&cwd, &["doctor"]);
    assert!(after.contains("user-level"), "{after}");
    assert!(after.contains("codex"), "{after}");
    assert!(!after.contains("no project configuration found"), "{after}");
}

#[test]
fn doctor_ignores_unrelated_codex_config_beside_a_user_level_setup() {
    let m = Machine::new("doctor-unrelated");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::create_dir_all(cwd.join(".codex")).unwrap();
    std::fs::write(cwd.join(".codex/config.toml"), "model = \"x\"\n").unwrap();
    m.ok(&cwd, &["setup", "codex", "--user", "--yes"]);
    let (out, _) = m.run(&cwd, &["doctor"]);
    assert!(out.contains("user-level setup"), "{out}");
    assert!(!out.contains("is missing"), "{out}");
}
