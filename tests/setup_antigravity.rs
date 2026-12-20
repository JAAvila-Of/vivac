//! `vivac setup antigravity`: the MCP server in `.agents/mcp_config.json`, the
//! three session hooks as one named group in `.agents/hooks.json`, and the
//! skills in `.agents/skills/`, which Codex reads from the same place.
//!
//! Every test runs in a sandbox of its own, with its own `VIVAC_HOME`: no
//! real harness configuration is read or written.

mod common;
use common::Sandbox;

const SESSION_START: &str = "vivac session start --hook --context antigravity";
const SESSION_PROMPT: &str = "vivac session prompt --hook --context antigravity";
const SESSION_END: &str = "vivac session end --hook --context antigravity";
const SESSION_TOOL: &str = "vivac session tool --hook --context antigravity";

fn mcp_path(c: &Sandbox) -> std::path::PathBuf {
    c.0.join(".agents").join("mcp_config.json")
}
fn hooks_path(c: &Sandbox) -> std::path::PathBuf {
    c.0.join(".agents").join("hooks.json")
}
fn skill_path(c: &Sandbox, name: &str) -> std::path::PathBuf {
    c.0.join(".agents")
        .join("skills")
        .join(name)
        .join("SKILL.md")
}
const SKILLS: [&str; 3] = ["vivac-migrate", "vivac-agents", "vivac-artifacts"];

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("reading {p:?}: {e}"))
}

fn json(p: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&read(p)).unwrap()
}

/// The bytes of every file setup writes, in a fixed order.
fn written_files(c: &Sandbox) -> Vec<Vec<u8>> {
    let mut paths = vec![mcp_path(c), hooks_path(c)];
    paths.extend(SKILLS.iter().map(|skill| skill_path(c, skill)));
    paths.iter().map(|p| std::fs::read(p).unwrap()).collect()
}

fn words(out: &str) -> String {
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn seeded(name: &str) -> Sandbox {
    let c = Sandbox::new_empty(name);
    c.ok(&["init", "--yes"]);
    c
}

fn expected_group() -> serde_json::Value {
    serde_json::json!({
        "enabled": true,
        "SessionStart": [{"type": "command", "command": SESSION_START, "timeout": 30}],
        "PreInvocation": [{"type": "command", "command": SESSION_PROMPT, "timeout": 30}],
        "Stop": [{"type": "command", "command": SESSION_END, "timeout": 30}],
        "PreToolUse": [{
            "matcher": "read_file|run_command",
            "hooks": [{"type": "command", "command": SESSION_TOOL, "timeout": 30}],
        }],
    })
}

fn expected_server() -> serde_json::Value {
    serde_json::json!({"command": "vivac", "args": ["mcp"]})
}

fn assert_plain_utf8_with_lf(p: &std::path::Path) {
    let bytes = std::fs::read(p).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "{p:?} has a BOM");
    assert!(!bytes.contains(&b'\r'), "{p:?} has a carriage return");
    assert_eq!(bytes.last(), Some(&b'\n'), "{p:?} has no final newline");
}

#[test]
fn dry_run_writes_nothing_and_names_every_file() {
    let c = seeded("agy-dry-run");
    let (out, code) = c.run(&["setup", "antigravity", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("vivac setup antigravity will, in"), "{out}");
    assert!(out.contains(".agents/mcp_config.json"), "{out}");
    assert!(out.contains(".agents/hooks.json"), "{out}");
    for skill in SKILLS {
        assert!(
            out.contains(&format!(".agents/skills/{skill}/SKILL.md")),
            "{out}"
        );
    }
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert!(!c.0.join(".agents").exists());
}

#[test]
fn a_clean_project_gets_the_server_the_hook_group_and_the_skills() {
    let c = seeded("agy-fresh");
    let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Written."), "{out}");
    assert!(out.contains("\"Yes, and always allow\""), "{out}");
    assert_eq!(
        json(&mcp_path(&c)),
        serde_json::json!({"mcpServers": {"vivac": expected_server()}})
    );
    assert_eq!(
        json(&hooks_path(&c)),
        serde_json::json!({"vivac": expected_group()})
    );
    assert_plain_utf8_with_lf(&mcp_path(&c));
    assert_plain_utf8_with_lf(&hooks_path(&c));
    for skill in SKILLS {
        assert!(skill_path(&c, skill).is_file(), "{skill}");
    }
    assert!(
        !read(&mcp_path(&c)).contains("eager"),
        "the server is lazy by default"
    );
}

#[test]
fn the_summary_says_the_brief_comes_back_again() {
    let c = seeded("agy-summary");
    let out = c.ok(&["setup", "antigravity", "--yes"]);
    let said = words(&out);
    assert!(said.contains("Antigravity"), "{out}");
    assert!(said.contains("resumed"), "{out}");
    assert!(said.contains("compacted"), "{out}");
    assert!(said.contains("gets the brief again"), "{out}");
    assert!(
        said.contains("neither its path nor its content is ever kept"),
        "{out}"
    );
}

#[test]
fn the_migration_skill_is_byte_for_byte_the_one_codex_writes() {
    let c = seeded("agy-skill");
    c.ok(&["setup", "antigravity", "--yes"]);
    let ours: Vec<_> = SKILLS
        .iter()
        .map(|s| std::fs::read(skill_path(&c, s)).unwrap())
        .collect();
    c.ok(&["setup", "codex", "--yes"]);
    let codex: Vec<_> = SKILLS
        .iter()
        .map(|s| std::fs::read(skill_path(&c, s)).unwrap())
        .collect();
    assert_eq!(ours, codex);
}

#[test]
fn foreign_content_is_kept_and_our_entries_are_added() {
    let c = seeded("agy-foreign");
    std::fs::create_dir_all(c.0.join(".agents")).unwrap();
    std::fs::write(
        mcp_path(&c),
        serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": {"other": {"command": "other-tool", "args": ["serve"]}},
            "note": 7
        }))
        .unwrap()
            + "\n",
    )
    .unwrap();
    std::fs::write(
        hooks_path(&c),
        serde_json::to_string_pretty(&serde_json::json!({
            "theirs": {"enabled": true, "Stop": [{"type": "command", "command": "other-tool"}]}
        }))
        .unwrap()
            + "\n",
    )
    .unwrap();
    c.ok(&["setup", "antigravity", "--yes"]);
    let mcp = json(&mcp_path(&c));
    assert_eq!(mcp["note"], 7);
    assert_eq!(mcp["mcpServers"]["other"]["command"], "other-tool");
    assert_eq!(mcp["mcpServers"]["vivac"], expected_server());
    let hooks = json(&hooks_path(&c));
    assert_eq!(hooks["theirs"]["Stop"][0]["command"], "other-tool");
    assert_eq!(hooks["vivac"], expected_group());
}

#[test]
fn a_second_run_changes_nothing() {
    let c = seeded("agy-twice");
    c.ok(&["setup", "antigravity", "--yes"]);
    let before = written_files(&c);
    let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Nothing to write: this project is already set up."),
        "{out}"
    );
    assert_eq!(before, written_files(&c));
}

#[test]
fn a_group_with_other_content_is_a_conflict_and_nothing_is_written() {
    for group in [
        serde_json::json!({"enabled": false, "Stop": []}),
        {
            let mut g = expected_group();
            g["Stop"][0]["command"] = "vivac session end --hook".into();
            g
        },
        serde_json::json!("not an object"),
    ] {
        let c = seeded("agy-group-conflict");
        std::fs::create_dir_all(c.0.join(".agents")).unwrap();
        std::fs::write(
            hooks_path(&c),
            serde_json::json!({"vivac": group}).to_string(),
        )
        .unwrap();
        let before = std::fs::read(hooks_path(&c)).unwrap();
        for args in [
            vec!["setup", "antigravity", "--dry-run"],
            vec!["setup", "antigravity", "--yes"],
        ] {
            let (out, code) = c.run(&args);
            assert_eq!(code, 1, "{out}");
            assert!(out.contains(".agents/hooks.json"), "{out}");
            assert!(out.contains("Nothing written."), "{out}");
        }
        assert_eq!(std::fs::read(hooks_path(&c)).unwrap(), before);
        assert!(!mcp_path(&c).exists());
        assert!(!skill_path(&c, "vivac-migrate").exists());
    }
}

#[test]
fn files_setup_cannot_read_as_an_object_are_conflicts_and_nothing_is_written() {
    let cases: [(&str, &str, &str); 5] = [
        ("mcp", "not json at all", ".agents/mcp_config.json"),
        ("mcp", "[1, 2]", ".agents/mcp_config.json"),
        ("hooks", "{\"vivac\": ", ".agents/hooks.json"),
        ("hooks", "[]", ".agents/hooks.json"),
        ("mcp", "{\"mcpServers\": 3}", ".agents/mcp_config.json"),
    ];
    for (which, text, label) in cases {
        let c = seeded("agy-unreadable");
        std::fs::create_dir_all(c.0.join(".agents")).unwrap();
        let path = if which == "mcp" {
            mcp_path(&c)
        } else {
            hooks_path(&c)
        };
        std::fs::write(&path, text).unwrap();
        let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
        assert_eq!(code, 1, "{text}: {out}");
        assert!(out.contains(label), "{out}");
        assert_eq!(read(&path), text);
        let other = if which == "mcp" {
            hooks_path(&c)
        } else {
            mcp_path(&c)
        };
        assert!(!other.exists(), "{text}: wrote the other file");
        assert!(!skill_path(&c, "vivac-migrate").exists());
    }
}

#[test]
fn a_server_called_vivac_that_runs_something_else_is_a_conflict() {
    let c = seeded("agy-server-conflict");
    std::fs::create_dir_all(c.0.join(".agents")).unwrap();
    let text = r#"{"mcpServers":{"vivac":{"command":"something-else"}}}"#;
    std::fs::write(mcp_path(&c), text).unwrap();
    let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("something-else"), "{out}");
    assert_eq!(read(&mcp_path(&c)), text);
    assert!(!hooks_path(&c).exists());
}

#[test]
fn a_hand_edited_skill_is_a_conflict() {
    let c = seeded("agy-skill-conflict");
    let path = skill_path(&c, "vivac-migrate");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "mine").unwrap();
    let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(read(&path), "mine");
    assert!(!hooks_path(&c).exists());
}

#[test]
fn without_a_tree_setup_refuses() {
    let c = Sandbox::new_empty("agy-no-tree");
    let (out, code) = c.run(&["setup", "antigravity", "--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(!c.0.join(".agents").exists());
}

#[test]
fn no_terminal_and_no_yes_refuses_and_writes_nothing() {
    let c = seeded("agy-no-terminal");
    let (out, code) = c.run(&["setup", "antigravity"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("vivac setup antigravity --dry-run"), "{out}");
    assert!(!c.0.join(".agents").exists());
    c.ok(&["setup", "antigravity", "--yes"]);
    let (out, code) = c.run(&["setup", "antigravity", "--undo"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("vivac setup antigravity --undo --dry-run"),
        "{out}"
    );
    assert!(hooks_path(&c).exists());
}

#[test]
fn undo_after_a_clean_setup_leaves_the_folder_as_it_was() {
    let c = seeded("agy-undo-clean");
    c.ok(&["setup", "antigravity", "--yes"]);
    let (out, code) = c.run(&["setup", "antigravity", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Undone. The tree in .vivac/ is untouched."),
        "{out}"
    );
    assert!(!mcp_path(&c).exists());
    assert!(!hooks_path(&c).exists());
    for skill in SKILLS {
        assert!(!skill_path(&c, skill).parent().unwrap().exists(), "{skill}");
    }
    assert!(c.0.join(".agents").exists(), "setup never removes .agents/");
    assert!(c.0.join(".vivac").exists());
}

#[test]
fn undo_over_foreign_files_returns_them_byte_for_byte() {
    let c = seeded("agy-undo-foreign");
    std::fs::create_dir_all(c.0.join(".agents")).unwrap();
    let mcp = serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {"other": {"command": "other-tool", "args": ["serve"]}},
        "note": 7
    }))
    .unwrap()
        + "\n";
    let hooks = serde_json::to_string_pretty(&serde_json::json!({
        "theirs": {"enabled": true, "Stop": [{"type": "command", "command": "other-tool"}]}
    }))
    .unwrap()
        + "\n";
    std::fs::write(mcp_path(&c), &mcp).unwrap();
    std::fs::write(hooks_path(&c), &hooks).unwrap();
    c.ok(&["setup", "antigravity", "--yes"]);
    assert_ne!(read(&mcp_path(&c)), mcp);
    assert_ne!(read(&hooks_path(&c)), hooks);
    let (out, code) = c.run(&["setup", "antigravity", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(read(&mcp_path(&c)), mcp);
    assert_eq!(read(&hooks_path(&c)), hooks);
}

#[test]
fn undo_keeps_a_group_or_a_server_it_did_not_write() {
    let c = seeded("agy-undo-theirs");
    std::fs::create_dir_all(c.0.join(".agents")).unwrap();
    let mcp = r#"{"mcpServers":{"vivac":{"command":"something-else"}}}"#;
    let hooks = r#"{"vivac":{"enabled":false}}"#;
    std::fs::write(mcp_path(&c), mcp).unwrap();
    std::fs::write(hooks_path(&c), hooks).unwrap();
    let (out, code) = c.run(&["setup", "antigravity", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
    assert_eq!(read(&mcp_path(&c)), mcp);
    assert_eq!(read(&hooks_path(&c)), hooks);
}

#[test]
fn undo_where_setup_never_ran_says_so() {
    let c = Sandbox::new_empty("agy-undo-never");
    let (out, code) = c.run(&["setup", "antigravity", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
}

#[test]
fn undo_of_one_harness_keeps_the_skills_the_other_still_uses() {
    for first in ["antigravity", "codex"] {
        let second = if first == "codex" {
            "antigravity"
        } else {
            "codex"
        };
        let c = seeded("agy-shared-skills");
        c.ok(&["setup", "codex", "--yes"]);
        c.ok(&["setup", "antigravity", "--yes"]);
        let (out, code) = c.run(&["setup", first, "--undo", "--yes"]);
        assert_eq!(code, 0, "{out}");
        for skill in SKILLS {
            assert!(skill_path(&c, skill).is_file(), "{first}: {skill}\n{out}");
        }
        assert!(
            words(&out).contains("still set up"),
            "the plan says why the skills stay: {out}"
        );
        let (out, code) = c.run(&["setup", second, "--undo", "--yes"]);
        assert_eq!(code, 0, "{out}");
        for skill in SKILLS {
            assert!(
                !skill_path(&c, skill).parent().unwrap().exists(),
                "{second}: {skill}\n{out}"
            );
        }
    }
}

#[test]
fn undo_of_codex_where_only_antigravity_is_set_up_leaves_the_skills() {
    let c = seeded("agy-shared-nothing");
    c.ok(&["setup", "antigravity", "--yes"]);
    let (out, code) = c.run(&["setup", "codex", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
    for skill in SKILLS {
        assert!(skill_path(&c, skill).is_file(), "{skill}");
    }
}

#[test]
fn setup_names_antigravity_among_the_harnesses_it_knows() {
    let c = Sandbox::new_empty("agy-names");
    for args in [vec!["setup"], vec!["setup", "nothing-we-know"]] {
        let (out, code) = c.run(&args);
        assert_eq!(code, 2, "{out}");
        assert!(out.contains("antigravity"), "{out}");
    }
}

#[test]
fn the_tree_flags_are_still_refused_and_point_at_init() {
    let c = seeded("agy-tombstone");
    let (out, code) = c.run(&["setup", "antigravity", "--name", "x"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac init --name"), "{out}");
    assert!(out.contains("vivac setup antigravity here"), "{out}");
}

#[test]
fn doctor_reads_a_clean_installation_as_configured() {
    let c = seeded("agy-doctor-ok");
    c.ok(&["setup", "antigravity", "--yes"]);
    let (out, code) = c.run(&["doctor", "antigravity", "--json"]);
    assert_eq!(code, 0, "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    let checks = report["checks"].as_array().unwrap();
    for name in [
        "antigravity SessionStart",
        "antigravity PreInvocation",
        "antigravity Stop",
        "antigravity MCP",
    ] {
        let found = checks
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}: {out}"));
        assert_eq!(found["status"], "ok", "{found}");
    }
}

#[test]
fn doctor_flags_a_changed_command_a_missing_server_and_a_missing_file() {
    let c = seeded("agy-doctor-bad");
    c.ok(&["setup", "antigravity", "--yes"]);
    let mut hooks = json(&hooks_path(&c));
    hooks["vivac"]["Stop"][0]["command"] = "vivac session end --hook".into();
    hooks["vivac"]["SessionStart"] = serde_json::json!([]);
    std::fs::write(hooks_path(&c), hooks.to_string()).unwrap();
    std::fs::remove_file(mcp_path(&c)).unwrap();
    let (out, code) = c.run(&["doctor", "antigravity", "--json"]);
    assert_eq!(code, 1, "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    let status = |name: &str| {
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .map(|c| c["status"].as_str().unwrap().to_string())
            .unwrap_or_else(|| panic!("missing {name}: {out}"))
    };
    assert_ne!(status("antigravity Stop"), "ok");
    assert_ne!(status("antigravity SessionStart"), "ok");
    assert_eq!(status(".agents/mcp_config.json"), "error");
}

#[test]
fn doctor_without_a_name_finds_the_installation_by_its_files() {
    let c = seeded("agy-doctor-found");
    c.ok(&["setup", "antigravity", "--yes"]);
    let (out, code) = c.run(&["doctor", "--json"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("antigravity SessionStart"), "{out}");
}
