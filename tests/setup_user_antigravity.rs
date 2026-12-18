//! `vivac setup antigravity --user`: the same integration, installed once in
//! Antigravity's global configuration folder, `~/.gemini/config`.
//!
//! Every run points `HOME`, `USERPROFILE` and `VIVAC_HOME` at temporary
//! folders, so no test here ever reads or writes a real configuration.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const START: &str = "vivac session start --hook --context antigravity";
const PROMPT: &str = "vivac session prompt --hook --context antigravity";
const END: &str = "vivac session end --hook --context antigravity";
const SKILLS: [&str; 3] = ["vivac-migrate", "vivac-agents", "vivac-artifacts"];

/// A machine of its own: a home folder with Antigravity's configuration in
/// it, a vivac home and any number of working folders, all removed when it
/// goes.
struct Machine {
    base: PathBuf,
    config: PathBuf,
    vivac_home: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "vivac-user-agy-{name}-{}-{n}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let machine = Machine {
            config: base.join("home").join(".gemini").join("config"),
            vivac_home: base.join("vivac-home"),
            base,
        };
        for dir in [&machine.config, &machine.vivac_home] {
            std::fs::create_dir_all(dir).unwrap();
        }
        machine
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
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
            .env("VIVAC_HOME", &self.vivac_home)
            .env("CLAUDE_CONFIG_DIR", self.home().join(".claude"))
            .env("HOME", self.home())
            .env("USERPROFILE", self.home())
            .env("XDG_CONFIG_HOME", self.home().join(".config"))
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
        let mut args = vec!["setup", "antigravity", "--user"];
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

    fn mcp(&self) -> PathBuf {
        self.config.join("mcp_config.json")
    }

    fn hooks(&self) -> PathBuf {
        self.config.join("hooks.json")
    }

    fn skill(&self, name: &str) -> PathBuf {
        self.config.join("skills").join(name).join("SKILL.md")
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

fn commands(group: &serde_json::Value) -> Vec<String> {
    ["SessionStart", "PreInvocation", "Stop"]
        .iter()
        .map(|event| group[event][0]["command"].as_str().unwrap().to_string())
        .collect()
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

/// A file symlink from `link` to `target`, or `false` when this platform
/// will not make one here (Windows without the symlink privilege).
fn make_file_symlink(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    match made {
        Ok(()) => true,
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("File symlink fixture unsupported: Windows requires the symlink privilege.");
            false
        }
        Err(error) => panic!("creating file symlink fixture: {error}"),
    }
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .unwrap()
        .file_type()
        .is_symlink()
}

#[test]
fn it_writes_the_hooks_the_server_and_the_skills_into_the_global_config_and_nothing_in_the_folder()
{
    let m = Machine::new("writes");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);

    let hooks = json(&m.hooks());
    assert_eq!(hooks.as_object().unwrap().len(), 1);
    assert_eq!(hooks["vivac"]["enabled"], true);
    assert_eq!(commands(&hooks["vivac"]), vec![START, PROMPT, END]);
    assert_eq!(hooks["vivac"]["Stop"][0]["timeout"], 30);

    let mcp = json(&m.mcp());
    assert_eq!(mcp["mcpServers"]["vivac"]["command"], "vivac");
    assert_eq!(mcp["mcpServers"]["vivac"]["args"][0], "mcp");

    for skill in SKILLS {
        assert!(m.skill(skill).is_file(), "{skill}");
    }
    assert!(is_empty(&cwd), "the working folder must stay empty");
    for elsewhere in [
        m.home().join(".agents"),
        m.home().join(".gemini").join("antigravity"),
        m.base.join(".agents"),
    ] {
        assert!(!elsewhere.exists(), "{}", elsewhere.display());
    }
    let mut written: Vec<String> = tree_snapshot(&m.home())
        .into_iter()
        .map(|(path, _)| {
            path.strip_prefix(m.home())
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    written.sort();
    assert_eq!(
        written,
        vec![
            ".gemini/config/hooks.json",
            ".gemini/config/mcp_config.json",
            ".gemini/config/skills/vivac-agents/SKILL.md",
            ".gemini/config/skills/vivac-artifacts/SKILL.md",
            ".gemini/config/skills/vivac-migrate/SKILL.md",
        ]
    );
}

/// `d4547`: on Windows every harness reads `USERPROFILE`, so a stale `HOME`
/// pointing at another profile must not decide where the configuration goes.
#[cfg(windows)]
#[test]
fn on_windows_it_writes_where_userprofile_points_and_not_where_home_does() {
    let m = Machine::new("userprofile");
    let profile = m.folder("profile");
    let stale = m.folder("stale-home");
    std::fs::create_dir_all(profile.join(".gemini").join("config")).unwrap();
    let cwd = m.folder("no-tree");
    let before = tree_snapshot(&m.vivac_home);
    let output = m
        .command(&cwd, &["setup", "antigravity", "--user", "--yes"])
        .env("HOME", &stale)
        .env("USERPROFILE", &profile)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let config = profile.join(".gemini").join("config");
    assert!(config.join("hooks.json").is_file());
    assert!(config.join("mcp_config.json").is_file());
    assert!(is_empty(&stale), "nothing may appear under HOME");
    assert_eq!(
        tree_snapshot(&m.vivac_home),
        before,
        "the store is untouched"
    );
}

#[test]
fn what_it_writes_matches_what_project_setup_writes() {
    let m = Machine::new("same-as-project");
    let project = m.folder("project");
    m.ok(&project, &["init", "--yes"]);
    m.ok(&project, &["setup", "antigravity", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    m.ok(&elsewhere, &["setup", "antigravity", "--user", "--yes"]);
    assert_eq!(
        json(&m.hooks()),
        json(&project.join(".agents").join("hooks.json"))
    );
    // The server differs in its arguments alone (`d4551`).
    let mut user_mcp = json(&m.mcp());
    let project_mcp = json(&project.join(".agents").join("mcp_config.json"));
    assert_eq!(
        user_mcp["mcpServers"]["vivac"]["args"],
        serde_json::json!(USER_ARGS)
    );
    user_mcp["mcpServers"]["vivac"]["args"] = project_mcp["mcpServers"]["vivac"]["args"].clone();
    assert_eq!(user_mcp, project_mcp);
    for skill in SKILLS {
        assert_eq!(
            std::fs::read(m.skill(skill)).unwrap(),
            std::fs::read(
                project
                    .join(".agents")
                    .join("skills")
                    .join(skill)
                    .join("SKILL.md")
            )
            .unwrap(),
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
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert_eq!(tree_snapshot(&cwd), before);
}

#[test]
fn a_second_run_changes_nothing() {
    let m = Machine::new("again");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let before = tree_snapshot(&m.config);
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(out.contains("Nothing to write"), "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn it_adds_to_other_hook_groups_and_other_servers() {
    let m = Machine::new("merge");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.hooks(),
        r#"{
  "mine": {"enabled": true, "Stop": [{"type": "command", "command": "echo done"}]}
}
"#,
    )
    .unwrap();
    std::fs::write(
        m.mcp(),
        r#"{
  "mcpServers": {"other": {"command": "other"}}
}
"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);

    let hooks = json(&m.hooks());
    assert_eq!(hooks["mine"]["Stop"][0]["command"], "echo done");
    assert_eq!(commands(&hooks["vivac"]), vec![START, PROMPT, END]);
    let mcp = json(&m.mcp());
    assert_eq!(mcp["mcpServers"]["other"]["command"], "other");
    assert_eq!(mcp["mcpServers"]["vivac"]["command"], "vivac");
}

#[test]
fn an_empty_or_blank_server_file_is_accepted_and_filled() {
    for (name, content) in [("empty", ""), ("blank", "  \n\t\n")] {
        let m = Machine::new(name);
        let cwd = m.folder("no-tree");
        std::fs::write(m.mcp(), content).unwrap();
        let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
        assert!(out.contains("Written."), "{out}");
        let mcp = json(&m.mcp());
        assert_eq!(mcp["mcpServers"]["vivac"]["command"], "vivac", "{name}");
        assert_eq!(mcp.as_object().unwrap().len(), 1, "{name}");
        assert!(m.hooks().is_file(), "{name}");
    }
}

#[test]
fn it_refuses_a_file_that_is_not_json_and_writes_nothing() {
    for broken in ["hooks", "mcp"] {
        let m = Machine::new(&format!("broken-{broken}"));
        let cwd = m.folder("no-tree");
        let path = if broken == "hooks" {
            m.hooks()
        } else {
            m.mcp()
        };
        std::fs::write(&path, "{ not json").unwrap();
        let (out, code) = m.user(&cwd, &["--yes"]);
        assert_ne!(code, 0, "{out}");
        assert!(out.contains("Nothing written"), "{out}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        assert!(!m.config.join("skills").exists());
        let other = if broken == "hooks" {
            m.mcp()
        } else {
            m.hooks()
        };
        assert!(!other.exists());
    }
}

#[test]
fn it_refuses_a_foreign_vivac_group_and_a_foreign_vivac_server() {
    let m = Machine::new("foreign");
    let cwd = m.folder("no-tree");
    std::fs::write(m.hooks(), r#"{"vivac": {"enabled": true}}"#).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    std::fs::remove_file(m.hooks()).unwrap();
    std::fs::write(m.mcp(), r#"{"mcpServers": {"vivac": {"command": "x"}}}"#).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.hooks().exists());
}

#[test]
fn it_refuses_a_changed_skill_and_writes_nothing() {
    let m = Machine::new("changed-skill");
    let cwd = m.folder("no-tree");
    std::fs::create_dir_all(m.skill("vivac-migrate").parent().unwrap()).unwrap();
    std::fs::write(m.skill("vivac-migrate"), "mine\n").unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.hooks().exists());
    assert!(!m.mcp().exists());
}

#[test]
fn dry_run_writes_nothing_and_shows_the_plan() {
    let m = Machine::new("dry");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("mcp_config.json"), "{out}");
    assert!(out.contains("hooks.json"), "{out}");
    assert!(out.contains("skills/vivac-migrate/SKILL.md"), "{out}");
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert!(is_empty(&m.config));
    assert!(is_empty(&cwd));
}

#[test]
fn without_a_terminal_and_without_yes_it_asks_for_yes_and_writes_nothing() {
    let m = Machine::new("no-terminal");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &[]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("--yes"), "{out}");
    assert!(is_empty(&m.config));
}

#[test]
fn it_refuses_a_missing_config_folder_without_creating_it() {
    let m = Machine::new("missing");
    let cwd = m.folder("no-tree");
    std::fs::remove_dir_all(m.home().join(".gemini")).unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Nothing written"), "{out}");
    assert!(!m.home().join(".gemini").exists());
}

#[test]
fn the_closing_text_says_what_was_written_and_where_the_brief_arrives() {
    let m = Machine::new("closing");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(out.contains("Written."), "{out}");
    assert!(out.contains("new Antigravity conversation"), "{out}");
    assert!(out.contains("any folder"), "{out}");
    assert!(out.contains("brief"), "{out}");
    assert!(out.contains("The app and the IDE ask"), "{out}");
    assert!(out.contains("\"Yes, and always allow\""), "{out}");
}

#[test]
fn undo_removes_only_its_own_entries_and_keeps_both_files() {
    let m = Machine::new("undo");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.hooks(),
        r#"{"mine": {"enabled": true, "Stop": [{"type": "command", "command": "echo done"}]}}"#,
    )
    .unwrap();
    std::fs::write(
        m.mcp(),
        r#"{"mcpServers": {"other": {"command": "other"}}}"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);

    let hooks = json(&m.hooks());
    assert_eq!(hooks.as_object().unwrap().len(), 1);
    assert_eq!(hooks["mine"]["Stop"][0]["command"], "echo done");
    let mcp = json(&m.mcp());
    assert_eq!(mcp["mcpServers"].as_object().unwrap().len(), 1);
    assert_eq!(mcp["mcpServers"]["other"]["command"], "other");
    for skill in SKILLS {
        assert!(!m.skill(skill).exists(), "{skill}");
        assert!(!m.skill(skill).parent().unwrap().exists(), "{skill}");
    }
}

#[test]
fn undo_keeps_the_folder_and_both_files_even_when_nothing_else_is_left() {
    let m = Machine::new("undo-empty");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert!(m.config.is_dir());
    assert!(json(&m.hooks()).as_object().unwrap().is_empty());
    assert_eq!(json(&m.mcp()), serde_json::json!({"mcpServers": {}}));
}

#[test]
fn undo_keeps_an_edited_skill() {
    let m = Machine::new("undo-edited");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let mut text = std::fs::read_to_string(m.skill("vivac-agents")).unwrap();
    text.push_str("\nmine\n");
    std::fs::write(m.skill("vivac-agents"), &text).unwrap();
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert_eq!(
        std::fs::read_to_string(m.skill("vivac-agents")).unwrap(),
        text
    );
    assert!(!m.skill("vivac-migrate").exists());
}

#[test]
fn undo_is_not_held_back_by_codex_or_opencode_project_setup_elsewhere() {
    // The skills here are Antigravity's alone: a project that shares
    // `.agents/skills` between harnesses is not this folder's business.
    let m = Machine::new("undo-alone");
    let project = m.folder("project");
    m.ok(&project, &["init", "--yes"]);
    m.ok(&project, &["setup", "codex", "--yes"]);
    m.ok(&project, &["setup", "antigravity", "--user", "--yes"]);
    m.ok(
        &project,
        &["setup", "antigravity", "--user", "--undo", "--yes"],
    );
    for skill in SKILLS {
        assert!(!m.skill(skill).exists(), "{skill}");
    }
}

#[test]
fn undo_with_nothing_to_undo_says_so() {
    let m = Machine::new("undo-nothing");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert!(out.contains("Nothing to undo"), "{out}");
    assert!(is_empty(&m.config));
}

#[test]
fn undo_dry_run_writes_nothing() {
    let m = Machine::new("undo-dry");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let before = tree_snapshot(&m.config);
    let out = m.ok(
        &cwd,
        &["setup", "antigravity", "--user", "--undo", "--dry-run"],
    );
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert_eq!(tree_snapshot(&m.config), before);
}

#[test]
fn it_lists_a_registered_tree_with_the_antigravity_project_setup_and_never_touches_it() {
    let m = Machine::new("doubled");
    let twice = m.folder("doubled-tree");
    m.ok(&twice, &["init", "--yes"]);
    m.ok(&twice, &["setup", "antigravity", "--yes"]);
    let plain = m.folder("plain-tree");
    m.ok(&plain, &["init", "--yes"]);
    let codex_only = m.folder("codex-tree");
    m.ok(&codex_only, &["init", "--yes"]);
    m.ok(&codex_only, &["setup", "codex", "--yes"]);
    let elsewhere = m.folder("elsewhere");
    let before = tree_snapshot(&twice);

    let out = m.ok(&elsewhere, &["setup", "antigravity", "--user", "--yes"]);
    let listed: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("&& vivac setup antigravity --undo"))
        .collect();
    assert_eq!(listed.len(), 1, "{out}");
    assert!(listed[0].contains("doubled-tree"), "{out}");
    assert!(listed[0].trim_start().starts_with("cd "), "{out}");
    assert!(
        out.contains(
            "Until you remove it, the IDE and the app may show the vivac server twice there."
        ),
        "{out}"
    );
    assert!(!out.contains("hook runs twice"), "{out}");
    assert!(!out.contains("plain-tree"), "{out}");
    assert!(!out.contains("codex-tree"), "{out}");
    assert_eq!(tree_snapshot(&twice), before);

    let preview = m.ok(&elsewhere, &["setup", "antigravity", "--user", "--dry-run"]);
    assert!(preview.contains("doubled-tree"), "{preview}");
}

#[test]
fn a_tree_with_only_the_hook_group_or_only_the_server_is_listed_too() {
    let m = Machine::new("doubled-half");
    let only_server = m.folder("server-tree");
    m.ok(&only_server, &["init", "--yes"]);
    m.ok(&only_server, &["setup", "antigravity", "--yes"]);
    std::fs::remove_file(only_server.join(".agents/hooks.json")).unwrap();
    let only_hooks = m.folder("hooks-tree");
    m.ok(&only_hooks, &["init", "--yes"]);
    m.ok(&only_hooks, &["setup", "antigravity", "--yes"]);
    std::fs::remove_file(only_hooks.join(".agents/mcp_config.json")).unwrap();
    let elsewhere = m.folder("elsewhere");
    let out = m.ok(&elsewhere, &["setup", "antigravity", "--user", "--dry-run"]);
    assert!(out.contains("server-tree"), "{out}");
    assert!(out.contains("hooks-tree"), "{out}");
}

#[test]
fn an_unreadable_registry_is_one_line_and_not_a_failure() {
    let m = Machine::new("registry");
    let cwd = m.folder("no-tree");
    std::fs::write(m.vivac_home.join("projects"), "not json").unwrap();
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(
        out.contains("registry of known trees could not be read"),
        "{out}"
    );
    assert!(m.hooks().is_file());
}

#[test]
fn no_harness_refuses_user_mode_as_unavailable() {
    let m = Machine::new("others");
    let cwd = m.folder("no-tree");
    for harness in ["claude-code", "codex", "antigravity", "opencode"] {
        let (out, _) = m.run(&cwd, &["setup", harness, "--user", "--dry-run"]);
        assert!(!out.contains("not available"), "{harness}: {out}");
        assert!(!out.contains("no --user mode"), "{harness}: {out}");
    }
}

#[test]
fn the_moved_flags_are_still_refused_with_user() {
    let m = Machine::new("tombstone");
    let cwd = m.folder("no-tree");
    let (out, code) = m.user(&cwd, &["--new-tree"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac init's"), "{out}");
    assert!(is_empty(&m.config));
}

#[test]
fn a_link_pointing_at_the_server_file_still_resolves_after_setup_and_after_undo() {
    let m = Machine::new("link-to");
    let cwd = m.folder("no-tree");
    std::fs::write(m.mcp(), "").unwrap();
    let alias_dir = m.home().join(".gemini").join("antigravity");
    std::fs::create_dir_all(&alias_dir).unwrap();
    let alias = alias_dir.join("mcp_config.json");
    if !make_file_symlink(&m.mcp(), &alias) {
        return;
    }
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(is_symlink(&alias));
    assert!(!is_symlink(&m.mcp()));
    assert_eq!(
        json(&alias)["mcpServers"]["vivac"]["command"],
        "vivac",
        "through the link"
    );
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert!(is_symlink(&alias));
    assert_eq!(json(&alias), serde_json::json!({"mcpServers": {}}));
    assert_eq!(json(&m.mcp()), serde_json::json!({"mcpServers": {}}));
}

#[test]
fn a_file_that_is_itself_a_link_is_written_through_and_stays_a_link() {
    let m = Machine::new("link-is");
    let cwd = m.folder("no-tree");
    let real_dir = m.folder("real");
    let real_mcp = real_dir.join("mcp.json");
    let real_hooks = real_dir.join("hooks.json");
    std::fs::write(
        &real_mcp,
        r#"{"mcpServers": {"other": {"command": "other"}}}"#,
    )
    .unwrap();
    std::fs::write(&real_hooks, "{}").unwrap();
    if !make_file_symlink(&real_mcp, &m.mcp()) {
        return;
    }
    assert!(make_file_symlink(&real_hooks, &m.hooks()));

    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    for (link, real) in [(m.mcp(), &real_mcp), (m.hooks(), &real_hooks)] {
        assert!(is_symlink(&link), "{}", link.display());
        assert_eq!(json(&link), json(real));
    }
    assert_eq!(json(&real_mcp)["mcpServers"]["other"]["command"], "other");
    assert_eq!(json(&real_mcp)["mcpServers"]["vivac"]["command"], "vivac");
    assert_eq!(json(&real_hooks)["vivac"]["enabled"], true);

    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    for link in [m.mcp(), m.hooks()] {
        assert!(is_symlink(&link), "{}", link.display());
    }
    assert_eq!(
        json(&real_mcp),
        serde_json::json!({"mcpServers": {"other": {"command": "other"}}})
    );
    assert_eq!(json(&real_hooks), serde_json::json!({}));
}

#[test]
fn every_installed_hook_command_is_silent_and_exits_zero_outside_a_tree() {
    let m = Machine::new("hooks");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let found = commands(&json(&m.hooks())["vivac"]);
    assert_eq!(found.len(), 3);
    let payload = format!(
        r#"{{"conversationId":"c1","rootConversationId":"c1","cwd":{cwd},"hookEventName":"PreInvocation","lastUserInput":"hello","workspacePaths":[{cwd}]}}"#,
        cwd = serde_json::to_string(&cwd.to_string_lossy()).unwrap()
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
fn doctor_calls_a_user_level_antigravity_setup_user_level() {
    let m = Machine::new("doctor");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    let (before, _) = m.run(&cwd, &["doctor"]);
    assert!(
        before.contains("no project configuration found"),
        "{before}"
    );
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let (after, _) = m.run(&cwd, &["doctor"]);
    assert!(after.contains("user-level"), "{after}");
    assert!(after.contains("antigravity"), "{after}");
    assert!(!after.contains("no project configuration found"), "{after}");
}

#[test]
fn doctor_ignores_unrelated_agents_config_beside_a_user_level_setup() {
    let m = Machine::new("doctor-unrelated");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    std::fs::create_dir_all(cwd.join(".agents")).unwrap();
    std::fs::write(
        cwd.join(".agents/mcp_config.json"),
        r#"{"mcpServers":{"other":{"command":"other"}}}"#,
    )
    .unwrap();
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let (out, _) = m.run(&cwd, &["doctor"]);
    assert!(out.contains("user-level setup"), "{out}");
    assert!(!out.contains("is missing"), "{out}");
}

const USER_ARGS: [&str; 3] = ["mcp", "--context", "antigravity"];

fn args_of(server: &serde_json::Value) -> Vec<String> {
    server["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

/// The server entry an earlier vivac wrote at the user level (`d4551`).
fn write_old_user_server(m: &Machine) {
    std::fs::write(
        m.mcp(),
        r#"{"mcpServers": {"vivac": {"command": "vivac", "args": ["mcp"], "env": {"KEPT": "1"}}, "other": {"command": "other"}}}"#,
    )
    .unwrap();
}

#[test]
fn user_setup_writes_the_server_with_the_antigravity_context() {
    let m = Machine::new("user-args");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let mcp = json(&m.mcp());
    assert_eq!(mcp["mcpServers"]["vivac"]["command"], "vivac");
    assert_eq!(args_of(&mcp["mcpServers"]["vivac"]), USER_ARGS);
    // A second run finds it as written.
    let (again, code) = m.user(&cwd, &["--yes"]);
    assert_eq!(code, 0, "{again}");
    assert!(again.contains("Nothing to write"), "{again}");
}

#[test]
fn project_setup_keeps_the_plain_server_args() {
    let m = Machine::new("project-args");
    let project = m.folder("project");
    m.ok(&project, &["init", "--yes"]);
    m.ok(&project, &["setup", "antigravity", "--yes"]);
    let mcp = json(&project.join(".agents").join("mcp_config.json"));
    assert_eq!(args_of(&mcp["mcpServers"]["vivac"]), ["mcp"]);
}

#[test]
fn an_old_user_server_is_upgraded_without_a_conflict_and_keeps_the_rest() {
    let m = Machine::new("upgrade");
    let cwd = m.folder("no-tree");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    write_old_user_server(&m);

    let (dry, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{dry}");
    let line = dry
        .lines()
        .find(|l| l.contains("mcp_config.json"))
        .unwrap_or_else(|| panic!("{dry}"));
    assert!(line.trim_start().starts_with("update"), "{dry}");
    assert!(!dry.contains("does not run"), "{dry}");
    assert_eq!(
        args_of(&json(&m.mcp())["mcpServers"]["vivac"]),
        ["mcp"],
        "a dry run wrote"
    );

    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_eq!(code, 0, "{out}");
    let mcp = json(&m.mcp());
    assert_eq!(args_of(&mcp["mcpServers"]["vivac"]), USER_ARGS);
    assert_eq!(mcp["mcpServers"]["vivac"]["env"]["KEPT"], "1");
    assert_eq!(mcp["mcpServers"]["other"]["command"], "other");

    // And it goes away with --undo like the current form does.
    write_old_user_server(&m);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert!(json(&m.mcp())["mcpServers"].get("vivac").is_none());
}

#[test]
fn a_foreign_vivac_server_is_still_a_conflict_at_the_user_level() {
    let m = Machine::new("foreign-args");
    let cwd = m.folder("no-tree");
    std::fs::write(
        m.mcp(),
        r#"{"mcpServers": {"vivac": {"command": "vivac", "args": ["mcp", "--other"]}}}"#,
    )
    .unwrap();
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("does not run"), "{out}");
}

#[test]
fn doctor_and_refresh_flag_the_old_user_server() {
    let m = Machine::new("stale-user");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let (current, _) = m.run(&cwd, &["doctor"]);
    assert!(current.contains("no project files are needed"), "{current}");

    write_old_user_server(&m);
    let (doctor, _) = m.run(&cwd, &["doctor"]);
    assert!(!doctor.contains("no project files are needed"), "{doctor}");
    assert!(
        doctor.contains("antigravity") && doctor.contains("vivac setup antigravity --user"),
        "{doctor}"
    );

    let (refresh, code) = m.run(&cwd, &["setup", "--refresh", "--dry-run"]);
    assert_eq!(code, 0, "{refresh}");
    assert!(
        refresh
            .lines()
            .any(|l| l.trim_start().starts_with("update") && l.contains("antigravity")),
        "{refresh}"
    );
}

const RULES: [&str; 8] = [
    "mcp(vivac/vivac_add)",
    "mcp(vivac/vivac_decide)",
    "mcp(vivac/vivac_done)",
    "mcp(vivac/vivac_note)",
    "mcp(vivac/vivac_park)",
    "mcp(vivac/vivac_pop)",
    "mcp(vivac/vivac_push)",
    "mcp(vivac/vivac_save)",
];

/// Antigravity's CLI folder, a sibling of the configuration folder. It
/// exists only once the CLI has run, so each test makes it on purpose.
fn cli_settings(m: &Machine) -> PathBuf {
    m.home()
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json")
}

fn write_cli_settings(m: &Machine, text: &str) {
    let path = cli_settings(m);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn allow_of(m: &Machine) -> Vec<String> {
    json(&cli_settings(m))["permissions"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| rule.as_str().unwrap().to_string())
        .collect()
}

const MINE: &str =
    r#"{"trustedWorkspaces": ["x"], "permissions": {"allow": ["mcp(github/list_issues)"]}}"#;

#[test]
fn it_allows_the_tree_writing_tools_after_the_rules_already_there() {
    let m = Machine::new("allow");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, MINE);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let mut want = vec!["mcp(github/list_issues)".to_string()];
    want.extend(RULES.iter().map(|rule| rule.to_string()));
    assert_eq!(allow_of(&m), want);
    assert_eq!(json(&cli_settings(&m))["trustedWorkspaces"][0], "x");
    for never in [
        "vivac_agents",
        "vivac_arm",
        "vivac_artifacts",
        "vivac_declare",
        "*",
    ] {
        assert!(!allow_of(&m).iter().any(|r| r.contains(never)), "{never}");
    }
}

#[test]
fn a_second_run_leaves_the_allow_rules_alone() {
    let m = Machine::new("allow-again");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, MINE);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    let before = std::fs::read(cli_settings(&m)).unwrap();
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(out.contains("Nothing to write"), "{out}");
    assert!(out.contains("already allows"), "{out}");
    assert_eq!(std::fs::read(cli_settings(&m)).unwrap(), before);
}

#[test]
fn only_the_missing_rules_are_added_and_the_plan_lists_the_missing() {
    let m = Machine::new("allow-some");
    let cwd = m.folder("no-tree");
    write_cli_settings(
        &m,
        r#"{"permissions": {"allow": ["mcp(vivac/vivac_add)", "mcp(vivac/vivac_note)"]}}"#,
    );
    let (dry, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{dry}");
    let line = dry
        .lines()
        .find(|l| l.trim_start().starts_with("allow"))
        .unwrap_or_else(|| panic!("{dry}"));
    assert!(
        line.contains("decide, done, park, pop, push, save"),
        "{dry}"
    );
    assert!(!line.contains("add,") && !line.contains("note"), "{dry}");
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert_eq!(
        allow_of(&m),
        [
            "mcp(vivac/vivac_add)",
            "mcp(vivac/vivac_note)",
            "mcp(vivac/vivac_decide)",
            "mcp(vivac/vivac_done)",
            "mcp(vivac/vivac_park)",
            "mcp(vivac/vivac_pop)",
            "mcp(vivac/vivac_push)",
            "mcp(vivac/vivac_save)",
        ]
    );
}

#[test]
fn undo_takes_off_only_the_allow_rules_setup_wrote() {
    let m = Machine::new("allow-undo");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, MINE);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    assert_eq!(allow_of(&m), ["mcp(github/list_issues)"]);
    assert_eq!(json(&cli_settings(&m))["trustedWorkspaces"][0], "x");
}

#[test]
fn undo_drops_permissions_when_the_rules_are_all_it_holds_and_keeps_the_file() {
    let m = Machine::new("allow-undo-all");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, r#"{"trustedWorkspaces": ["x"]}"#);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert_eq!(allow_of(&m).len(), 8);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--undo", "--yes"]);
    let settings = json(&cli_settings(&m));
    assert!(settings.get("permissions").is_none(), "{settings}");
    assert_eq!(settings["trustedWorkspaces"][0], "x");
}

#[test]
fn undo_with_no_rules_of_ours_there_does_not_count_them() {
    let m = Machine::new("allow-undo-none");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, MINE);
    let (out, code) = m.user(&cwd, &["--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
    assert_eq!(std::fs::read_to_string(cli_settings(&m)).unwrap(), MINE);
}

#[test]
fn without_the_cli_folder_setup_works_and_creates_nothing_there() {
    let m = Machine::new("allow-no-cli");
    let cwd = m.folder("no-tree");
    let out = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(!out.contains("antigravity-cli"), "{out}");
    assert!(!m.home().join(".gemini").join("antigravity-cli").exists());
    let again = m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    assert!(again.contains("Nothing to write"), "{again}");
}

#[test]
fn rules_that_are_not_an_array_are_refused_and_nothing_is_written() {
    for text in [
        r#"{"permissions": {"allow": "mcp(x/y)"}}"#,
        r#"{"permissions": []}"#,
    ] {
        let m = Machine::new("allow-bad");
        let cwd = m.folder("no-tree");
        write_cli_settings(&m, text);
        let (out, code) = m.user(&cwd, &["--yes"]);
        assert_ne!(code, 0, "{out}");
        assert!(
            out.contains(
                "  ../antigravity-cli/settings.json has a \"permissions\" entry setup cannot read as rules, so setup will not add to it."
            ),
            "{out}"
        );
        assert!(out.contains("Nothing written"), "{out}");
        assert_eq!(std::fs::read_to_string(cli_settings(&m)).unwrap(), text);
        assert!(is_empty(&m.config));
    }
}

#[test]
fn a_settings_file_that_does_not_parse_is_refused_and_nothing_is_written() {
    let m = Machine::new("allow-broken");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, "{ not json");
    let (out, code) = m.user(&cwd, &["--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("../antigravity-cli/settings.json"), "{out}");
    assert!(is_empty(&m.config));
    assert_eq!(
        std::fs::read_to_string(cli_settings(&m)).unwrap(),
        "{ not json"
    );
}

#[test]
fn dry_run_shows_the_allow_item_and_writes_nothing() {
    let m = Machine::new("allow-dry");
    let cwd = m.folder("no-tree");
    write_cli_settings(&m, MINE);
    let (out, code) = m.user(&cwd, &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("../antigravity-cli/settings.json"), "{out}");
    assert!(
        out.contains("vivac's tree-writing tools, allowed without asking"),
        "{out}"
    );
    assert!(
        out.contains("add, decide, done, note, park, pop, push, save"),
        "{out}"
    );
    assert_eq!(std::fs::read_to_string(cli_settings(&m)).unwrap(), MINE);
}

#[test]
fn refresh_lists_a_user_setup_that_lacks_the_allow_rules() {
    let m = Machine::new("allow-refresh");
    let cwd = m.folder("tree");
    m.ok(&cwd, &["init", "--yes"]);
    m.ok(&cwd, &["setup", "antigravity", "--user", "--yes"]);
    write_cli_settings(&m, MINE);
    let (refresh, code) = m.run(&cwd, &["setup", "--refresh", "--dry-run"]);
    assert_eq!(code, 0, "{refresh}");
    assert!(
        refresh
            .lines()
            .any(|l| l.trim_start().starts_with("update") && l.contains("antigravity")),
        "{refresh}"
    );
    assert_eq!(allow_of(&m).len(), 1, "a dry run wrote");
}
