//! `vivac setup opencode --user`: the same integration, installed once in
//! OpenCode's own configuration folder.
//!
//! Every run points `XDG_CONFIG_HOME`, `HOME`, `USERPROFILE`,
//! `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `VIVAC_HOME` at temporary folders,
//! so no test here ever reads or writes a real configuration.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");
const PLUGIN: &str = include_str!("../src/setup/opencode_plugin.ts");
const SKILLS: [&str; 3] = ["vivac-migrate", "vivac-agents", "vivac-artifacts"];

/// A machine of its own: a home folder holding OpenCode's and Claude Code's
/// configuration, a vivac home and any number of working folders, all
/// removed when it goes.
struct Machine {
    base: PathBuf,
    opencode: PathBuf,
    home: PathBuf,
    claude: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vivac-user-opencode-{name}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let machine = Machine {
            opencode: base.join("xdg").join("opencode"),
            home: base.join("vivac-home"),
            claude: base.join(".claude"),
            base,
        };
        for dir in [&machine.opencode, &machine.home, &machine.claude] {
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
            .env("XDG_CONFIG_HOME", self.base.join("xdg"))
            .env("CLAUDE_CONFIG_DIR", &self.claude)
            .env("CODEX_HOME", self.base.join("codex"))
            .env("HOME", &self.base)
            .env("USERPROFILE", &self.base)
            .env("TZ", "UTC")
            .args(args);
        command
    }

    /// Both streams together, and the exit code. Nobody answers a prompt.
    fn run_with(&self, command: &mut Command) -> (String, i32) {
        let output = command.stdin(Stdio::null()).output().unwrap();
        (
            String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr),
            output.status.code().unwrap_or(-1),
        )
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> (String, i32) {
        self.run_with(&mut self.command(cwd, args))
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
        let mut args = vec!["setup", "opencode", "--user"];
        args.extend_from_slice(extra);
        self.run(cwd, &args)
    }

    /// Stdout alone and the exit code, with a payload on stdin.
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

    fn plugin(&self) -> PathBuf {
        self.opencode.join("plugins").join("vivac.ts")
    }

    fn config(&self) -> PathBuf {
        self.opencode.join("opencode.json")
    }

    fn skill(&self, name: &str) -> PathBuf {
        self.opencode.join("skills").join(name).join("SKILL.md")
    }

    fn claude_skill(&self, name: &str) -> PathBuf {
        self.claude.join("skills").join(name).join("SKILL.md")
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

fn our_server() -> serde_json::Value {
    serde_json::json!({"type": "local", "command": ["vivac", "mcp"]})
}

#[test]
fn it_writes_the_plugin_the_server_and_the_skills_into_the_opencode_config_folder_and_nothing_in_the_folder(
) {
    let m = Machine::new("writes");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert_eq!(std::fs::read_to_string(m.plugin()).unwrap(), PLUGIN);
    assert_eq!(json(&m.config())["mcp"]["vivac"], our_server());
    for name in SKILLS {
        assert!(m.skill(name).is_file(), "{name}");
    }
    assert!(is_empty(&cwd));
}

#[test]
fn it_falls_back_to_dot_config_opencode_in_the_home_folder() {
    let m = Machine::new("fallback");
    let cwd = m.folder("no-tree");
    let dot_config = m.base.join(".config").join("opencode");
    std::fs::create_dir_all(&dot_config).unwrap();
    let (out, code) = m.run_with(
        m.command(&cwd, &["setup", "opencode", "--user", "--yes"])
            .env_remove("XDG_CONFIG_HOME"),
    );
    assert_eq!(code, 0, "{out}");
    assert!(dot_config.join("plugins").join("vivac.ts").is_file());
    assert!(!m.plugin().exists());
}

#[test]
fn skills_opencode_already_reads_from_claude_are_not_copied() {
    let m = Machine::new("from-claude");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    for name in SKILLS {
        assert!(m.claude_skill(name).is_file(), "{name}");
    }
    let out = m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    for name in SKILLS {
        assert!(!m.skill(name).exists(), "{name}: {out}");
        // The plan names the file OpenCode reads, which is there, and not a
        // copy in its own folder, which is not.
        let line = out
            .lines()
            .find(|line| line.contains(&m.claude_skill(name).display().to_string()))
            .unwrap_or_else(|| panic!("{name}: {out}"));
        assert!(line.trim_start().starts_with("keep"), "{line}");
        assert!(
            line.contains("OpenCode reads it here, so setup does not copy it"),
            "{line}"
        );
        assert!(
            !out.lines().any(|line| line
                .split_whitespace()
                .nth(1)
                .is_some_and(|path| path == format!("skills/{name}/SKILL.md"))),
            "{name}: {out}"
        );
    }
    assert!(m.plugin().is_file());
}

#[test]
fn only_the_missing_skills_are_written() {
    let m = Machine::new("partial");
    let cwd = m.folder("no-tree");
    let shared = m
        .base
        .join(".agents")
        .join("skills")
        .join("vivac-agents")
        .join("SKILL.md");
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    std::fs::write(&shared, "---\nname: vivac-agents\n---\nmine\n").unwrap();
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert!(m.skill("vivac-migrate").is_file());
    assert!(m.skill("vivac-artifacts").is_file());
    assert!(!m.skill("vivac-agents").exists());
}

#[test]
fn a_skill_setup_did_not_write_still_counts_as_read() {
    let m = Machine::new("foreign-skill");
    let cwd = m.folder("no-tree");
    let own = m.claude_skill("vivac-agents");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    let text = "---\nname: vivac-agents\ndescription: my own\n---\nmine\n";
    std::fs::write(&own, text).unwrap();
    let out = m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert!(!m.skill("vivac-agents").exists(), "{out}");
    assert_eq!(std::fs::read_to_string(&own).unwrap(), text);
}

#[test]
fn skills_under_a_moved_claude_config_dir_are_copied() {
    let m = Machine::new("moved-claude");
    let cwd = m.folder("no-tree");
    let elsewhere = m.folder("elsewhere");
    let (out, code) = m.run_with(
        m.command(&cwd, &["setup", "claude-code", "--user", "--yes"])
            .env("CLAUDE_CONFIG_DIR", &elsewhere),
    );
    assert_eq!(code, 0, "{out}");
    assert!(elsewhere
        .join("skills")
        .join("vivac-agents")
        .join("SKILL.md")
        .is_file());
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    for name in SKILLS {
        assert!(m.skill(name).is_file(), "{name}");
    }
}

#[test]
fn a_second_run_changes_nothing() {
    let m = Machine::new("again");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let before = tree_snapshot(&m.opencode);
    let out = m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert!(out.contains("Nothing to write"), "{out}");
    assert_eq!(tree_snapshot(&m.opencode), before);
}

#[test]
fn it_keeps_what_opencode_json_had() {
    let m = Machine::new("merge");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.config(),
        "{\n  \"theme\": \"dark\",\n  \"mcp\": {\n    \"other\": {\"type\": \"local\", \"command\": [\"other\"]}\n  }\n}\n",
    )
    .unwrap();
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let config = json(&m.config());
    assert_eq!(config["theme"], "dark");
    assert_eq!(config["mcp"]["other"]["command"][0], "other");
    assert_eq!(config["mcp"]["vivac"], our_server());
}

#[test]
fn it_refuses_opencode_jsonc_and_a_foreign_vivac_server_and_writes_nothing() {
    let m = Machine::new("refuse");
    let cwd = m.folder("no-tree");
    std::fs::write(m.opencode.join("opencode.jsonc"), "{}\n").unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // With no opencode.json, nothing is "next to" it, and the way out is the
    // one that ends with the whole setup in place.
    assert!(!flat.contains("is next to opencode.json"), "{out}");
    assert!(
        flat.contains("opencode.jsonc is here, and setup does not edit it"),
        "{out}"
    );
    assert!(
        flat.contains("Move what it holds into opencode.json as plain JSON and remove it"),
        "{out}"
    );
    assert!(!m.plugin().exists());
    std::fs::remove_file(m.opencode.join("opencode.jsonc")).unwrap();

    let foreign = "{\"mcp\": {\"vivac\": {\"type\": \"local\", \"command\": [\"elsewhere\"]}}}\n";
    std::fs::write(m.config(), foreign).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.plugin().exists());
    assert_eq!(std::fs::read_to_string(m.config()).unwrap(), foreign);
}

#[test]
fn it_refuses_a_missing_config_folder_without_creating_it() {
    let m = Machine::new("missing");
    let cwd = m.folder("no-tree");
    std::fs::remove_dir_all(&m.opencode).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Run OpenCode once"), "{out}");
    assert!(!m.opencode.exists());
}

#[test]
fn dry_run_writes_nothing_and_shows_the_plan() {
    let m = Machine::new("dry");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("plugins/vivac.ts"), "{out}");
    assert!(out.contains("opencode.json"), "{out}");
    assert!(is_empty(&m.opencode));
}

#[test]
fn without_a_terminal_and_without_yes_it_asks_for_yes_and_writes_nothing() {
    let m = Machine::new("no-terminal");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &[]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("--yes"), "{out}");
    assert!(is_empty(&m.opencode));
}

#[test]
fn undo_removes_only_its_own_pieces_and_never_the_claude_skills() {
    let m = Machine::new("undo");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let claude_before = tree_snapshot(&m.claude.join("skills"));
    std::fs::write(m.config(), "{\"theme\": \"dark\"}\n").unwrap();
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--undo", "--yes"]);
    assert!(!m.plugin().exists());
    let config = json(&m.config());
    assert_eq!(config["theme"], "dark");
    assert!(config.get("mcp").is_none(), "{config}");
    assert_eq!(tree_snapshot(&m.claude.join("skills")), claude_before);
}

#[test]
fn undo_keeps_opencode_json_even_when_empty() {
    let m = Machine::new("undo-empty");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--undo", "--yes"]);
    assert!(m.config().is_file());
    assert!(!m.plugin().exists());
    for name in SKILLS {
        assert!(!m.skill(name).exists(), "{name}");
    }
    assert!(m.opencode.is_dir());
}

#[test]
fn undo_with_nothing_to_undo_says_so() {
    let m = Machine::new("undo-nothing");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "opencode", "--user", "--undo", "--yes"]);
    assert!(out.contains("Nothing to undo"), "{out}");
}

#[test]
fn it_lists_a_registered_tree_with_the_opencode_project_setup_and_never_touches_it() {
    let m = Machine::new("doubled");
    let twice = m.folder("doubled-tree");
    m.ok(&twice, &["init", "--yes"]);
    m.ok(&twice, &["setup", "opencode", "--yes"]);
    let plain = m.folder("plain-tree");
    m.ok(&plain, &["init", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    let before = tree_snapshot(&twice);

    let out = m.ok(&elsewhere, &["setup", "opencode", "--user", "--yes"]);
    let listed: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("&& vivac setup opencode --undo"))
        .collect();
    assert_eq!(listed.len(), 1, "{out}");
    assert!(listed[0].contains("doubled-tree"), "{out}");
    assert!(out.contains("the plugin runs twice"), "{out}");
    assert!(!out.contains("plain-tree"), "{out}");
    assert_eq!(tree_snapshot(&twice), before);
}

#[test]
fn every_plugin_command_is_silent_and_exits_zero_outside_a_tree() {
    let m = Machine::new("plugin-quiet");
    let cwd = m.folder("no-tree");
    let directory = serde_json::to_string(&cwd.to_string_lossy()).unwrap();
    let payloads = [
        (
            "start",
            format!(r#"{{"sessionID":"s1","directory":{directory},"source":"unknown"}}"#),
        ),
        (
            "prompt",
            format!(r#"{{"sessionID":"s1","directory":{directory},"prompt":"hello"}}"#),
        ),
        (
            "tool",
            format!(r#"{{"sessionID":"s1","directory":{directory},"tool":"read","path":"a.txt"}}"#),
        ),
        (
            "end",
            format!(r#"{{"sessionID":"s1","directory":{directory}}}"#),
        ),
    ];
    for (command, payload) in payloads {
        let (stdout, code) = m.hook(
            &cwd,
            &["session", command, "--hook", "--context", "opencode"],
            &payload,
        );
        assert_eq!(code, 0, "{command}: {stdout}");
        assert_eq!(stdout, "", "{command}");
    }
}

#[test]
fn a_copy_setup_made_goes_once_claude_holds_the_skills() {
    let m = Machine::new("copy-goes");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    for name in SKILLS {
        assert!(m.skill(name).is_file(), "{name}");
    }
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let out = m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    assert!(out.contains("OpenCode reads it from"), "{out}");
    for name in SKILLS {
        assert!(!m.skill(name).exists(), "{name}: {out}");
        assert!(
            !m.skill(name).parent().unwrap().exists(),
            "{name}: its emptied folder stays behind"
        );
        assert!(m.claude_skill(name).is_file(), "{name}");
    }
}

#[test]
fn a_refusal_names_opencode_configuration_folder_and_its_own_paths() {
    let m = Machine::new("refusal-folder");
    let cwd = m.folder("no-tree");
    let skill = m.skill("vivac-migrate");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(&skill, "---\nname: vivac-migrate\n---\nmine\n").unwrap();
    std::fs::write(m.config(), "{\"mcp\": 1}\n").unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(
        out.contains(&format!(
            "In OpenCode's configuration folder, {}:",
            m.opencode.display()
        )),
        "{out}"
    );
    assert!(out.contains("skills/vivac-migrate/SKILL.md"), "{out}");
    assert!(!out.contains(".agents/skills"), "{out}");
    assert!(out.contains("opencode.json has an \"mcp\" entry"), "{out}");
    assert!(!m.plugin().exists());
}

#[test]
fn claude_user_undo_takes_its_skills_and_says_how_opencode_gets_its_own() {
    let m = Machine::new("claude-undo-says");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);
    for name in SKILLS {
        assert!(!m.claude_skill(name).exists(), "{name}: {out}");
    }
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("OpenCode's user setup read these skills from here"),
        "{out}"
    );
    assert!(flat.contains("vivac setup opencode --user"), "{out}");

    // What refresh then offers is OpenCode's own copy, never Claude Code back.
    let (preview, _) = m.run(&cwd, &["setup", "--refresh", "--dry-run"]);
    assert!(
        !preview.contains("claude-code user-level setup"),
        "{preview}"
    );
    assert!(preview.contains("opencode user-level setup"), "{preview}");
}

#[test]
fn claude_user_setup_points_at_the_copies_opencode_holds() {
    let m = Machine::new("claude-after");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("OpenCode's user setup holds its own copy of these skills"),
        "{out}"
    );
    let (preview, _) = m.run(&cwd, &["setup", "--refresh", "--dry-run"]);
    assert!(preview.contains("opencode user-level setup"), "{preview}");
}

#[test]
fn claude_user_undo_takes_the_skills_even_from_a_stale_opencode_setup_and_says_so() {
    let m = Machine::new("claude-undo-stale");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "claude-code", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    std::fs::write(m.config(), "{}\n").unwrap();
    let out = m.ok(&cwd, &["setup", "claude-code", "--user", "--undo", "--yes"]);
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("OpenCode's user setup read these skills from here"),
        "{out}"
    );
}

#[test]
fn doctor_does_not_call_a_stale_user_setup_missing() {
    let m = Machine::new("doctor-stale");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    std::fs::write(m.config(), "{}\n").unwrap();
    let (out, _) = m.run(&cwd, &["doctor"]);
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        !flat.contains("OpenCode is installed on this machine"),
        "{out}"
    );
}

#[test]
fn claude_user_undo_takes_the_skills_when_opencode_has_its_own() {
    let m = Machine::new("claude-undo-takes");
    let cwd = m.folder("no-tree");
    let elsewhere = m.folder("elsewhere");
    let claude_elsewhere = |args: &[&str]| {
        let (out, code) = m.run_with(m.command(&cwd, args).env("CLAUDE_CONFIG_DIR", &elsewhere));
        assert_eq!(code, 0, "{out}");
        out
    };
    claude_elsewhere(&["setup", "claude-code", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    claude_elsewhere(&["setup", "claude-code", "--user", "--undo", "--yes"]);
    for name in SKILLS {
        assert!(
            !elsewhere
                .join("skills")
                .join(name)
                .join("SKILL.md")
                .exists(),
            "{name}"
        );
        assert!(m.skill(name).is_file(), "{name}");
    }
}

#[test]
fn doctor_calls_a_user_level_opencode_setup_user_level() {
    let m = Machine::new("doctor-user");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--user", "--yes"]);
    let (out, _) = m.run(&cwd, &["doctor"]);
    let line = out
        .lines()
        .find(|l| l.contains("opencode:"))
        .unwrap_or_else(|| panic!("no opencode line:\n{out}"));
    assert!(line.contains("[ok]"), "{out}");
    assert!(line.contains("user-level setup"), "{out}");
}

#[test]
fn doctor_warns_about_a_harness_installed_without_vivac() {
    let m = Machine::new("doctor-warns");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let (out, code) = m.run(&cwd, &["doctor"]);
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("OpenCode is installed on this machine and vivac is not set up for it"),
        "{out}"
    );
    assert!(out.contains("vivac setup opencode --user"), "{out}");
    // The folder was looked at: the line is a warning, not a check that could not be made.
    assert!(
        flat.contains("[warning] opencode: OpenCode is installed"),
        "{out}"
    );
    let (json_out, json_code) = m.run(&cwd, &["doctor", "--json"]);
    assert_eq!(json_code, code, "{json_out}");
    let report: serde_json::Value = serde_json::from_str(json_out.trim()).unwrap();
    let warning = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "opencode")
        .unwrap_or_else(|| panic!("{json_out}"));
    assert_eq!(warning["status"], "warning");

    // The warnings add no error and change no exit code: the same tree with
    // no harness installed reports the same errors.
    std::fs::remove_dir_all(&m.opencode).unwrap();
    std::fs::remove_dir_all(&m.claude).unwrap();
    let (bare_out, bare_code) = m.run(&cwd, &["doctor", "--json"]);
    let bare: serde_json::Value = serde_json::from_str(bare_out.trim()).unwrap();
    assert!(
        !bare_out.contains("is installed on this machine"),
        "{bare_out}"
    );
    assert_eq!(bare_code, code, "{bare_out}");
    assert_eq!(bare["errors"], report["errors"], "{bare_out}\n{json_out}");
    let names = |r: &serde_json::Value| {
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["status"] == "error")
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&bare), names(&report));
}

#[test]
fn doctor_never_sends_to_a_setup_that_refuses_beside_opencode_jsonc() {
    let m = Machine::new("doctor-jsonc");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::write(m.opencode.join("opencode.jsonc"), "// mine\n{}\n").unwrap();
    let (json_out, _) = m.run(&cwd, &["doctor", "--json"]);
    let report: serde_json::Value = serde_json::from_str(json_out.trim()).unwrap();
    let warning = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "opencode")
        .unwrap_or_else(|| panic!("{json_out}"));
    assert_eq!(warning["status"], "warning");
    let detail = warning["detail"].as_str().unwrap();
    assert!(
        detail.contains("setup does not write beside its opencode.jsonc"),
        "{detail}"
    );
    let fix = warning["fix"].as_str().unwrap();
    assert!(
        fix.starts_with(
            "Move what opencode.jsonc holds into opencode.json as plain JSON and remove it"
        ),
        "{fix}"
    );
    assert!(
        fix.ends_with("then run vivac setup opencode --user."),
        "{fix}"
    );
}

#[test]
fn doctor_does_not_warn_where_the_project_setup_is_present() {
    let m = Machine::new("doctor-project");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    m.ok(&cwd, &["setup", "opencode", "--yes"]);
    let (out, _) = m.run(&cwd, &["doctor"]);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        !out.contains("OpenCode is installed on this machine"),
        "{out}"
    );
}

#[test]
fn doctor_says_nothing_of_a_harness_that_is_not_installed() {
    let m = Machine::new("doctor-none");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::remove_dir_all(&m.opencode).unwrap();
    std::fs::remove_dir_all(&m.claude).unwrap();
    let (out, _) = m.run(&cwd, &["doctor"]);
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(!out.contains("is installed on this machine"), "{out}");
}
