//! `vivac setup opencode`: the plugin in `.opencode/plugins/vivac.ts`, the MCP
//! server in `opencode.json`, and the skills in `.agents/skills/`, which Codex
//! and Antigravity read from the same place.
//!
//! Every test runs in a sandbox of its own, with its own `VIVAC_HOME`: no
//! real harness configuration is read or written.

mod common;
use common::Sandbox;

const PLUGIN_TEXT: &str = include_str!("../src/setup/opencode_plugin.ts");
const ENTRY: &str = r#""vivac": {"type": "local", "command": ["vivac", "mcp"]}"#;
const SKILLS: [&str; 3] = ["vivac-migrate", "vivac-agents", "vivac-artifacts"];

fn plugin_path(c: &Sandbox) -> std::path::PathBuf {
    c.0.join(".opencode").join("plugins").join("vivac.ts")
}
fn config_path(c: &Sandbox) -> std::path::PathBuf {
    c.0.join("opencode.json")
}
fn skill_path(c: &Sandbox, name: &str) -> std::path::PathBuf {
    c.0.join(".agents")
        .join("skills")
        .join(name)
        .join("SKILL.md")
}

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("reading {p:?}: {e}"))
}

fn json(p: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&read(p)).unwrap()
}

/// The bytes of every file setup writes, in a fixed order.
fn written_files(c: &Sandbox) -> Vec<Vec<u8>> {
    let mut paths = vec![plugin_path(c), config_path(c)];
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

fn expected_server() -> serde_json::Value {
    serde_json::json!({"type": "local", "command": ["vivac", "mcp"]})
}

fn assert_plain_utf8_with_lf(p: &std::path::Path) {
    let bytes = std::fs::read(p).unwrap();
    assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "{p:?} has a BOM");
    assert!(!bytes.contains(&b'\r'), "{p:?} has a carriage return");
    assert_eq!(bytes.last(), Some(&b'\n'), "{p:?} has no final newline");
}

/// Nothing setup writes is in the folder.
fn assert_nothing_written(c: &Sandbox) {
    assert!(!c.0.join(".opencode").exists());
    assert!(!c.0.join(".agents").exists());
}

#[test]
fn dry_run_writes_nothing_and_names_every_file() {
    let c = seeded("ocp-dry-run");
    let (out, code) = c.run(&["setup", "opencode", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("vivac setup opencode will, in"), "{out}");
    assert!(out.contains(".opencode/plugins/vivac.ts"), "{out}");
    assert!(out.contains("opencode.json"), "{out}");
    for skill in SKILLS {
        assert!(
            out.contains(&format!(".agents/skills/{skill}/SKILL.md")),
            "{out}"
        );
    }
    assert!(out.contains("Nothing written: --dry-run."), "{out}");
    assert_nothing_written(&c);
    assert!(!config_path(&c).exists());
}

#[test]
fn a_clean_project_gets_the_plugin_the_server_and_the_skills() {
    let c = seeded("ocp-fresh");
    let (out, code) = c.run(&["setup", "opencode", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Written."), "{out}");
    assert_eq!(read(&plugin_path(&c)), PLUGIN_TEXT);
    assert_eq!(
        json(&config_path(&c)),
        serde_json::json!({"mcp": {"vivac": expected_server()}})
    );
    assert_plain_utf8_with_lf(&plugin_path(&c));
    assert_plain_utf8_with_lf(&config_path(&c));
    for skill in SKILLS {
        assert!(skill_path(&c, skill).is_file(), "{skill}");
    }
}

#[test]
fn the_summary_names_the_new_session_and_the_plugin() {
    let c = seeded("ocp-summary");
    let out = c.ok(&["setup", "opencode", "--yes"]);
    let said = words(&out);
    assert!(said.contains("OpenCode"), "{out}");
    assert!(said.contains(".opencode/plugins/vivac.ts"), "{out}");
}

#[test]
fn the_skills_are_byte_for_byte_the_ones_codex_writes() {
    let c = seeded("ocp-skills");
    c.ok(&["setup", "opencode", "--yes"]);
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
fn foreign_content_is_kept_and_our_entry_is_added() {
    let c = seeded("ocp-foreign");
    std::fs::write(
        config_path(&c),
        serde_json::to_string_pretty(&serde_json::json!({
            "$schema": "https://opencode.ai/config.json",
            "model": "provider/model",
            "mcp": {"other": {"type": "remote", "url": "https://example.invalid/mcp"}}
        }))
        .unwrap()
            + "\n",
    )
    .unwrap();
    c.ok(&["setup", "opencode", "--yes"]);
    let config = json(&config_path(&c));
    assert_eq!(config["$schema"], "https://opencode.ai/config.json");
    assert_eq!(config["model"], "provider/model");
    assert_eq!(config["mcp"]["other"]["url"], "https://example.invalid/mcp");
    assert_eq!(config["mcp"]["vivac"], expected_server());
}

#[test]
fn a_second_run_changes_nothing() {
    let c = seeded("ocp-twice");
    c.ok(&["setup", "opencode", "--yes"]);
    let before = written_files(&c);
    let (out, code) = c.run(&["setup", "opencode", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Nothing to write: this project is already set up."),
        "{out}"
    );
    assert_eq!(before, written_files(&c));
}

#[test]
fn the_three_config_conflicts_name_the_entry_to_add_and_write_nothing() {
    let cases: [(&str, &str, bool); 5] = [
        // Comments are not strict JSON.
        ("comments", "{\n  // mine\n  \"model\": \"x\"\n}\n", false),
        ("not-an-object", "[1, 2]", false),
        (
            "another-entry",
            r#"{"mcp":{"vivac":{"type":"local","command":["something-else"]}}}"#,
            false,
        ),
        ("jsonc-beside", "{\"model\": \"x\"}\n", true),
        ("mcp-not-an-object", r#"{"mcp": 3}"#, false),
    ];
    for (name, text, with_jsonc) in cases {
        let c = seeded(&format!("ocp-conflict-{name}"));
        std::fs::write(config_path(&c), text).unwrap();
        if with_jsonc {
            std::fs::write(c.0.join("opencode.jsonc"), "{}\n").unwrap();
        }
        for args in [
            vec!["setup", "opencode", "--dry-run"],
            vec!["setup", "opencode", "--yes"],
        ] {
            let (out, code) = c.run(&args);
            assert_eq!(code, 1, "{name}: {out}");
            assert!(out.contains("opencode.json"), "{name}: {out}");
            assert!(words(&out).contains(ENTRY), "{name}: {out}");
            assert!(out.contains("Nothing written."), "{name}: {out}");
        }
        assert_eq!(read(&config_path(&c)), text, "{name}");
        assert_nothing_written(&c);
    }
}

#[test]
fn a_foreign_plugin_in_vivac_ts_is_a_conflict_and_nothing_is_written() {
    let c = seeded("ocp-plugin-conflict");
    std::fs::create_dir_all(plugin_path(&c).parent().unwrap()).unwrap();
    std::fs::write(plugin_path(&c), "export default {}\n").unwrap();
    for args in [
        vec!["setup", "opencode", "--dry-run"],
        vec!["setup", "opencode", "--yes"],
    ] {
        let (out, code) = c.run(&args);
        assert_eq!(code, 1, "{out}");
        assert!(out.contains(".opencode/plugins/vivac.ts"), "{out}");
        assert!(out.contains("Nothing written."), "{out}");
    }
    assert_eq!(read(&plugin_path(&c)), "export default {}\n");
    assert!(!config_path(&c).exists());
    assert!(!c.0.join(".agents").exists());
}

#[test]
fn a_hand_edited_skill_is_a_conflict() {
    let c = seeded("ocp-skill-conflict");
    let path = skill_path(&c, "vivac-migrate");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "mine").unwrap();
    let (out, code) = c.run(&["setup", "opencode", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(read(&path), "mine");
    assert!(!plugin_path(&c).exists());
    assert!(!config_path(&c).exists());
}

#[test]
fn without_a_tree_setup_refuses() {
    let c = Sandbox::new_empty("ocp-no-tree");
    let (out, code) = c.run(&["setup", "opencode", "--yes"]);
    assert_ne!(code, 0, "{out}");
    assert_nothing_written(&c);
}

#[test]
fn no_terminal_and_no_yes_refuses_and_writes_nothing() {
    let c = seeded("ocp-no-terminal");
    let (out, code) = c.run(&["setup", "opencode"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("vivac setup opencode --dry-run"), "{out}");
    assert_nothing_written(&c);
    c.ok(&["setup", "opencode", "--yes"]);
    let (out, code) = c.run(&["setup", "opencode", "--undo"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("vivac setup opencode --undo --dry-run"),
        "{out}"
    );
    assert!(plugin_path(&c).exists());
}

#[test]
fn undo_after_a_clean_setup_leaves_the_folder_as_it_was() {
    let c = seeded("ocp-undo-clean");
    c.ok(&["setup", "opencode", "--yes"]);
    let (out, code) = c.run(&["setup", "opencode", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("Undone. The tree in .vivac/ is untouched."),
        "{out}"
    );
    assert!(!config_path(&c).exists());
    assert!(!c.0.join(".opencode").exists(), "the empty folders go");
    for skill in SKILLS {
        assert!(!skill_path(&c, skill).parent().unwrap().exists(), "{skill}");
    }
    assert!(c.0.join(".vivac").exists());
}

#[test]
fn undo_over_a_foreign_config_returns_it_byte_for_byte() {
    let c = seeded("ocp-undo-foreign");
    let config = serde_json::to_string_pretty(&serde_json::json!({
        "$schema": "https://opencode.ai/config.json",
        "mcp": {"other": {"type": "remote", "url": "https://example.invalid/mcp"}},
        "model": "provider/model"
    }))
    .unwrap()
        + "\n";
    std::fs::write(config_path(&c), &config).unwrap();
    c.ok(&["setup", "opencode", "--yes"]);
    assert_ne!(read(&config_path(&c)), config);
    let (out, code) = c.run(&["setup", "opencode", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(read(&config_path(&c)), config);
}

#[test]
fn undo_keeps_the_mcp_map_when_other_servers_are_in_it_and_the_folder_when_other_plugins_are() {
    let c = seeded("ocp-undo-siblings");
    c.ok(&["setup", "opencode", "--yes"]);
    let mut config = json(&config_path(&c));
    config["mcp"]["other"] =
        serde_json::json!({"type": "remote", "url": "https://example.invalid/mcp"});
    std::fs::write(config_path(&c), config.to_string() + "\n").unwrap();
    let sibling = c.0.join(".opencode").join("plugins").join("theirs.ts");
    std::fs::write(&sibling, "export default {}\n").unwrap();
    let (out, code) = c.run(&["setup", "opencode", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let config = json(&config_path(&c));
    assert!(config["mcp"].get("vivac").is_none());
    assert!(config["mcp"].get("other").is_some());
    assert!(!plugin_path(&c).exists());
    assert_eq!(read(&sibling), "export default {}\n");
}

#[test]
fn undo_keeps_a_plugin_or_a_server_it_did_not_write() {
    let c = seeded("ocp-undo-theirs");
    std::fs::create_dir_all(plugin_path(&c).parent().unwrap()).unwrap();
    let config = r#"{"mcp":{"vivac":{"type":"local","command":["something-else"]}}}"#;
    let plugin = format!("{PLUGIN_TEXT}// edited\n");
    std::fs::write(config_path(&c), config).unwrap();
    std::fs::write(plugin_path(&c), &plugin).unwrap();
    let (out, code) = c.run(&["setup", "opencode", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
    assert_eq!(read(&config_path(&c)), config);
    assert_eq!(read(&plugin_path(&c)), plugin);
}

#[test]
fn undo_where_setup_never_ran_says_so() {
    let c = Sandbox::new_empty("ocp-undo-never");
    let (out, code) = c.run(&["setup", "opencode", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Nothing to undo"), "{out}");
}

#[test]
fn undo_of_any_harness_keeps_the_skills_while_another_is_set_up() {
    let harnesses = ["codex", "antigravity", "opencode"];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in orders {
        let c = seeded("ocp-shared-skills");
        for harness in harnesses {
            c.ok(&["setup", harness, "--yes"]);
        }
        for (position, index) in order.into_iter().enumerate() {
            let harness = harnesses[index];
            let (out, code) = c.run(&["setup", harness, "--undo", "--yes"]);
            assert_eq!(code, 0, "{order:?} {harness}: {out}");
            let last = position == harnesses.len() - 1;
            for skill in SKILLS {
                assert_eq!(
                    skill_path(&c, skill).is_file(),
                    !last,
                    "{order:?} after undoing {harness}: {skill}\n{out}"
                );
            }
            if !last {
                assert!(
                    words(&out).contains("still set up"),
                    "the plan says why the skills stay: {out}"
                );
            }
        }
    }
}

#[test]
fn undo_of_codex_where_only_opencode_is_set_up_leaves_the_skills() {
    let c = seeded("ocp-shared-nothing");
    c.ok(&["setup", "opencode", "--yes"]);
    for harness in ["codex", "antigravity"] {
        let (out, code) = c.run(&["setup", harness, "--undo", "--yes"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("Nothing to undo"), "{out}");
    }
    for skill in SKILLS {
        assert!(skill_path(&c, skill).is_file(), "{skill}");
    }
}

#[test]
fn setup_names_opencode_among_the_harnesses_it_knows() {
    let c = Sandbox::new_empty("ocp-names");
    for args in [vec!["setup"], vec!["setup", "nothing-we-know"]] {
        let (out, code) = c.run(&args);
        assert_eq!(code, 2, "{out}");
        assert!(out.contains("opencode"), "{out}");
    }
}

#[test]
fn the_tree_flags_are_still_refused_and_point_at_init() {
    let c = seeded("ocp-tombstone");
    let (out, code) = c.run(&["setup", "opencode", "--name", "x"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac init --name"), "{out}");
    assert!(out.contains("vivac setup opencode here"), "{out}");
}

/// The plugin names the binary's four commands once, as one argument list
/// with the command left open, and `main` has to take each of them. Nothing
/// else ties the two together, so this does.
#[test]
fn the_plugin_runs_the_four_commands_main_accepts() {
    const ARGUMENTS: &str = r#"["session", command, "--hook", "--context", "opencode"]"#;
    assert!(
        PLUGIN_TEXT.contains(ARGUMENTS),
        "the plugin's arguments changed"
    );
    assert!(
        PLUGIN_TEXT.contains(r#"command: "start" | "prompt" | "tool" | "end""#),
        "the plugin's commands changed"
    );
    let c = Sandbox::new_empty("ocp-plugin-commands");
    for command in ["start", "prompt", "tool", "end"] {
        let (out, code) = c.run_stdin(
            &["session", command, "--hook", "--context", "opencode"],
            "{}",
        );
        assert_eq!(code, 0, "session {command}: {out}");
    }
}

#[test]
fn doctor_reads_a_clean_installation_as_configured() {
    let c = seeded("ocp-doctor-ok");
    c.ok(&["setup", "opencode", "--yes"]);
    let (out, code) = c.run(&["doctor", "opencode", "--json"]);
    assert_eq!(code, 0, "{out}");
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    let checks = report["checks"].as_array().unwrap();
    for name in ["opencode plugin", "opencode MCP", "opencode skill"] {
        let found = checks
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}: {out}"));
        assert_eq!(found["status"], "ok", "{found}");
    }
}

#[test]
fn doctor_flags_an_edited_plugin_and_a_missing_server() {
    let c = seeded("ocp-doctor-bad");
    c.ok(&["setup", "opencode", "--yes"]);
    std::fs::write(plugin_path(&c), format!("{PLUGIN_TEXT}// edited\n")).unwrap();
    std::fs::write(config_path(&c), "{}\n").unwrap();
    let (out, code) = c.run(&["doctor", "opencode", "--json"]);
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
    assert_ne!(status("opencode plugin"), "ok");
    assert_eq!(status("opencode MCP"), "error");
}

#[test]
fn doctor_flags_a_missing_plugin() {
    let c = seeded("ocp-doctor-missing");
    c.ok(&["setup", "opencode", "--yes"]);
    std::fs::remove_file(plugin_path(&c)).unwrap();
    let (out, code) = c.run(&["doctor", "opencode", "--json"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(".opencode/plugins/vivac.ts"), "{out}");
}

#[test]
fn doctor_without_a_name_finds_the_installation_by_its_files() {
    let c = seeded("ocp-doctor-found");
    c.ok(&["setup", "opencode", "--yes"]);
    let (out, code) = c.run(&["doctor", "--json"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("opencode plugin"), "{out}");
}

/// The plugin as it was before it sent the text of the message.
const PLUGIN_WITHOUT_MESSAGE_TEXT: &str =
    include_str!("data/opencode-plugin-without-message-text.ts");

#[test]
fn the_plugin_passes_the_message_text_to_the_prompt_hook() {
    assert!(
        PLUGIN_TEXT.contains(
            r#"vivac("prompt", { sessionID: event.sessionID, directory: s.directory, prompt: event.prompt?.text })"#
        ),
        "the prompt hook does not hand the text over"
    );
    assert!(!PLUGIN_WITHOUT_MESSAGE_TEXT.contains("event.prompt"));
}

#[test]
fn the_plugin_without_the_message_text_is_an_earlier_version_and_setup_replaces_it() {
    let c = seeded("ocp-plugin-earlier");
    c.ok(&["setup", "opencode", "--yes"]);
    std::fs::write(plugin_path(&c), PLUGIN_WITHOUT_MESSAGE_TEXT).unwrap();
    let (out, _) = c.run(&["doctor", "opencode", "--json"]);
    let report: serde_json::Value = serde_json::from_str(&out).unwrap();
    let plugin = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "opencode plugin")
        .unwrap_or_else(|| panic!("missing the plugin check: {out}"));
    assert_eq!(plugin["status"], "warning", "{plugin}");
    assert!(
        plugin["detail"]
            .as_str()
            .is_some_and(|m| m.contains("an earlier version wrote")),
        "{plugin}"
    );
    c.ok(&["setup", "opencode", "--yes"]);
    assert_eq!(read(&plugin_path(&c)), PLUGIN_TEXT);
}

/// The plugin as it was before it brought the notes for the files an agent
/// reads or edits.
const PLUGIN_WITHOUT_TOOL_NOTES: &str = include_str!("data/opencode-plugin-without-tool-notes.ts");

#[test]
fn the_plugin_appends_the_file_notes_to_the_tool_result() {
    assert!(PLUGIN_TEXT.contains(r#"ctx.tool.hook("execute.after""#));
    assert!(PLUGIN_TEXT.contains(r#"new Set(["read", "write", "edit"])"#));
    assert!(PLUGIN_TEXT.contains("event.input?.path"));
    assert!(!PLUGIN_WITHOUT_TOOL_NOTES.contains("execute.after"));
}

#[test]
fn the_plugin_without_the_file_notes_is_an_earlier_version_and_setup_replaces_it() {
    let c = seeded("ocp-plugin-earlier-notes");
    c.ok(&["setup", "opencode", "--yes"]);
    std::fs::write(plugin_path(&c), PLUGIN_WITHOUT_TOOL_NOTES).unwrap();
    let (out, _) = c.run(&["doctor", "opencode", "--json"]);
    assert!(out.contains("an earlier version wrote"), "{out}");
    c.ok(&["setup", "opencode", "--yes"]);
    assert_eq!(read(&plugin_path(&c)), PLUGIN_TEXT);
}

/// A quoted string in the plugin that runs into a line break stops OpenCode
/// from loading it at all ("Unterminated string literal"), and then nothing of
/// vivac reaches the session. No parser for the language runs here, so this walks
/// the text the way one would: comments, template literals and quoted strings,
/// and fails on a line break inside a `"..."` or `'...'` string.
#[test]
fn no_quoted_string_in_the_plugin_crosses_a_line() {
    #[derive(PartialEq)]
    enum At {
        Code,
        LineComment,
        BlockComment,
        Quoted(char),
        Template,
    }
    let mut at = At::Code;
    let mut line = 1;
    let mut chars = PLUGIN_TEXT.chars().peekable();
    while let Some(c) = chars.next() {
        match at {
            At::Code => match c {
                '/' if chars.peek() == Some(&'/') => at = At::LineComment,
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    at = At::BlockComment;
                }
                '"' | '\'' => at = At::Quoted(c),
                '`' => at = At::Template,
                _ => {}
            },
            At::LineComment if c == '\n' => at = At::Code,
            At::BlockComment if c == '*' && chars.peek() == Some(&'/') => {
                chars.next();
                at = At::Code;
            }
            At::Quoted(_) | At::Template if c == '\\' => {
                chars.next();
            }
            At::Quoted(q) if c == q => at = At::Code,
            At::Quoted(_) if c == '\n' => {
                panic!("a quoted string in opencode_plugin.ts runs past line {line}")
            }
            At::Template if c == '`' => at = At::Code,
            _ => {}
        }
        if c == '\n' {
            line += 1;
        }
    }
    assert!(
        at == At::Code || at == At::LineComment,
        "the plugin ends inside a string or comment"
    );
}
