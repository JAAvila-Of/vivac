//! The norms of the files an agent reads or edits: the tool hook
//! (`vivac session tool --hook`) adds a note, once per norm and session, and
//! never denies anything. The payloads are the ones each harness sends.

mod common;
use common::Sandbox;

/// `g1` Root, `t2` Build governing `src/setup/**` with `c3` under it, `c4`
/// under `g1` governing `docs/**`, and the focus on another root so the brief
/// carries none of them.
fn governed(name: &str) -> Sandbox {
    let s = Sandbox::new_seeded(name);
    s.ok(&["push", "Root goal", "--why", "seed"]);
    s.ok(&[
        "push",
        "Build",
        "--why",
        "the work",
        "--governs",
        "src/setup/**",
    ]);
    s.norm_ok(&[
        "add",
        "Never touch the generated folder",
        "--parent",
        "t2",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    s.norm_ok(&[
        "add",
        "Docs are generated",
        "--parent",
        "g1",
        "--type",
        "constraint",
        "--why",
        "test",
        "--governs",
        "docs/**",
    ]);
    s.ok(&["push", "Elsewhere", "--why", "other", "--root"]);
    s
}

fn run(s: &Sandbox, extra: &[&str], payload: serde_json::Value) -> (String, i32) {
    let mut args = vec!["session", "tool", "--hook"];
    args.extend_from_slice(extra);
    s.run_stdin(&args, &payload.to_string())
}

fn absolute(s: &Sandbox, relative: &str) -> String {
    s.0.join(relative).display().to_string()
}

/// A Claude Code `PreToolUse` payload.
fn claude(s: &Sandbox, session: &str, tool: &str, input: serde_json::Value) -> (String, i32) {
    run(
        s,
        &[],
        serde_json::json!({
            "session_id": session,
            "cwd": s.0.display().to_string(),
            "hook_event_name": "PreToolUse",
            "tool_name": tool,
            "tool_input": input,
            "tool_use_id": "toolu_1",
        }),
    )
}

fn context_of(out: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(out).unwrap_or_else(|_| panic!("{out:?}"));
    assert_eq!(
        v["hookSpecificOutput"]["hookEventName"], "PreToolUse",
        "{out}"
    );
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn reading_a_governed_file_brings_its_work_norms() {
    let s = governed("tn-read");
    let (out, code) = claude(
        &s,
        "s1",
        "Read",
        serde_json::json!({"file_path": absolute(&s, "src/setup/demo.rs")}),
    );
    assert_eq!(code, 0, "{out}");
    let text = context_of(&out);
    assert!(
        text.starts_with("vivac: norms of the work that governs src/setup/demo.rs:\n"),
        "{text}"
    );
    assert!(
        text.contains("  c3     «Never touch the generated folder»   (under t2 Build)"),
        "{text}"
    );
    // The norms of the whole branch come, `c4` hanging from the root goal.
    assert!(text.contains("c4     «Docs are generated»"), "{text}");
}

#[test]
fn editing_a_file_governed_by_a_norm_brings_that_norm() {
    let s = governed("tn-edit");
    for (tool, key) in [("Edit", "file_path"), ("NotebookEdit", "notebook_path")] {
        let session = format!("s-{tool}");
        let (out, code) = claude(
            &s,
            &session,
            tool,
            serde_json::json!({ key: absolute(&s, "docs/guide.md") }),
        );
        assert_eq!(code, 0, "{out}");
        let text = context_of(&out);
        assert!(text.contains("c4     «Docs are generated»"), "{text}");
    }
}

#[test]
fn a_file_nobody_governs_prints_nothing() {
    let s = governed("tn-nobody");
    let (out, code) = claude(
        &s,
        "s1",
        "Write",
        serde_json::json!({"file_path": absolute(&s, "src/other/main.rs")}),
    );
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn a_path_outside_the_tree_prints_nothing() {
    let s = governed("tn-outside");
    let sibling =
        s.0.parent()
            .unwrap()
            .join("elsewhere")
            .join("src/setup/demo.rs");
    for path in [
        sibling.display().to_string(),
        format!("{}/../elsewhere/src/setup/demo.rs", s.0.display()),
        "/etc/src/setup/demo.rs".to_string(),
        "src/setup/relative.rs".to_string(),
    ] {
        let (out, code) = claude(&s, "s1", "Read", serde_json::json!({"file_path": path}));
        assert_eq!((out.as_str(), code), ("", 0), "{path}");
    }
}

#[test]
fn the_same_norm_comes_once_per_session_across_prompt_and_tool() {
    let s = governed("tn-once");
    let read = |session: &str| {
        claude(
            &s,
            session,
            "Read",
            serde_json::json!({"file_path": absolute(&s, "src/setup/demo.rs")}),
        )
        .0
    };
    assert!(read("s1").contains("c3"));
    assert_eq!(read("s1"), "");
    // The message names the branch, and the norm was already given.
    let (prompt, _) = s.run_stdin(
        &["session", "prompt", "--hook"],
        r#"{"session_id":"s1","prompt":"look at t2"}"#,
    );
    assert_eq!(prompt, "");
    // And the other way round: the message first, the file after.
    let (prompt, _) = s.run_stdin(
        &["session", "prompt", "--hook"],
        r#"{"session_id":"s2","prompt":"look at t2"}"#,
    );
    assert!(prompt.contains("c3"), "{prompt}");
    assert_eq!(read("s2"), "");
    // A new session gets it again.
    assert!(read("s3").contains("c3"));
}

#[test]
fn codex_diff_headers_name_every_path() {
    let s = governed("tn-codex");
    let diff = "*** Begin Patch\n*** Add File: src/setup/new.rs\n+// new\n*** Update File: docs/guide.md\n*** Move to: docs/moved.md\n@@\n-a\n+b\n*** Delete File: other/gone.rs\n*** End Patch\n";
    let (out, code) = run(
        &s,
        &[],
        serde_json::json!({
            "session_id": "c1",
            "turn_id": "t",
            "cwd": s.0.display().to_string(),
            "hook_event_name": "PreToolUse",
            "model": "gpt-5.5",
            "tool_name": "apply_patch",
            "tool_input": {"command": diff},
            "tool_use_id": "call_1",
        }),
    );
    assert_eq!(code, 0, "{out}");
    let text = context_of(&out);
    assert!(
        text.starts_with("vivac: norms of the work that governs src/setup/new.rs:\n"),
        "{text}"
    );
    assert!(text.contains("c3 "), "{text}");
    assert!(text.contains("c4 "), "{text}");
}

#[test]
fn a_shell_command_is_never_read_for_paths() {
    let s = governed("tn-shell");
    let (out, _) = claude(
        &s,
        "s1",
        "Bash",
        serde_json::json!({"command": "cat src/setup/demo.rs", "file_path": absolute(&s, "src/setup/demo.rs")}),
    );
    assert_eq!(out, "");
    let (out, code) = run(
        &s,
        &[],
        serde_json::json!({
            "session_id": "c1",
            "cwd": s.0.display().to_string(),
            "hook_event_name": "PreToolUse",
            "tool_name": "exec_command",
            "tool_input": {"command": "*** Update File: src/setup/demo.rs"},
        }),
    );
    assert_eq!((out.as_str(), code), ("", 0));
    let (out, _) = run(
        &s,
        &["--context", "opencode"],
        serde_json::json!({
            "sessionID": "o1",
            "directory": s.0.display().to_string(),
            "tool": "shell",
            "path": absolute(&s, "src/setup/demo.rs"),
        }),
    );
    assert_eq!(out, "");
}

#[test]
fn opencode_gets_plain_text() {
    let s = governed("tn-opencode");
    let (out, code) = run(
        &s,
        &["--context", "opencode"],
        serde_json::json!({
            "sessionID": "o1",
            "directory": s.0.display().to_string(),
            "tool": "read",
            "path": absolute(&s, "src/setup/demo.rs").replace('\\', "/"),
        }),
    );
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with("vivac: norms of the work that governs src/setup/demo.rs:\n"),
        "{out}"
    );
    assert!(!out.trim_start().starts_with('{'), "{out}");
}

#[test]
fn the_hook_never_blocks() {
    let s = governed("tn-never-denies");
    let mut outputs = Vec::new();
    for (n, input) in [
        serde_json::json!({"file_path": absolute(&s, "src/setup/demo.rs")}),
        serde_json::json!({"file_path": absolute(&s, "docs/a.md")}),
        serde_json::json!({}),
        serde_json::json!({"file_path": 7}),
    ]
    .into_iter()
    .enumerate()
    {
        outputs.push(claude(&s, &format!("s{n}"), "Edit", input));
    }
    let (garbage, code) = s.run_stdin(&["session", "tool", "--hook"], "not json at all");
    outputs.push((garbage, code));
    let (empty, code) = s.run_stdin(&["session", "tool", "--hook"], "");
    outputs.push((empty, code));
    for (out, code) in outputs {
        assert_eq!(code, 0, "{out}");
        assert!(!out.contains("permissionDecision"), "{out}");
        assert!(!out.contains("\"decision\""), "{out}");
    }
    // Outside any tree it is silent too.
    let lost = Sandbox::new_empty("tn-no-tree");
    let (out, code) = claude(
        &lost,
        "s1",
        "Read",
        serde_json::json!({"file_path": "x/y.rs"}),
    );
    assert_eq!((out.as_str(), code), ("", 0));
}

/// Every file under `dir` that holds `needle`.
fn files_containing(dir: &std::path::Path, needle: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_containing(&path, needle));
        } else if let Ok(bytes) = std::fs::read(&path) {
            if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                found.push(path);
            }
        }
    }
    found
}

#[test]
fn the_path_is_never_written() {
    let s = governed("tn-sentinel");
    let sentinel = format!("PATHMARK{}x", std::process::id());
    let relative = format!("src/setup/{sentinel}.rs");
    let (out, _) = claude(
        &s,
        "s1",
        "Read",
        serde_json::json!({"file_path": absolute(&s, &relative)}),
    );
    assert!(out.contains("c3"), "{out}");
    assert!(files_containing(&s.0.join(".vivac"), &sentinel).is_empty());
    assert!(files_containing(s.global_home(), &sentinel).is_empty());
    assert!(files_containing(&std::env::temp_dir().join("vivac"), &sentinel).is_empty());
}

/// The status of one named check in `vivac doctor <harness> --json`.
fn check_status(s: &Sandbox, harness: &str, name: &str) -> String {
    let (out, _) = s.run(&["doctor", harness, "--json"]);
    let report: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("{out}"));
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("missing {name}: {out}"))["status"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `file` with the `PreToolUse` event taken out, the way an installation
/// from before the tool hook looks.
fn without_tool_hook(file: &std::path::Path) {
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    v["hooks"].as_object_mut().unwrap().remove("PreToolUse");
    std::fs::write(file, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

#[test]
fn setup_adds_the_tool_hook_to_an_earlier_claude_installation_and_doctor_names_it() {
    let s = Sandbox::new_seeded("tn-claude-setup");
    s.ok(&["setup", "claude-code", "--yes"]);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "ok"
    );
    let settings = s.0.join(".claude").join("settings.json");
    without_tool_hook(&settings);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "warning"
    );
    let plan = s.ok(&["setup", "claude-code", "--dry-run"]);
    assert!(plan.contains("the PreToolUse hook"), "{plan}");
    s.ok(&["setup", "claude-code", "--yes"]);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "ok"
    );
    let text = std::fs::read_to_string(&settings).unwrap();
    assert_eq!(
        text.matches("vivac session tool --hook").count(),
        1,
        "{text}"
    );
    // Undo takes it away with the others.
    s.ok(&["setup", "claude-code", "--undo", "--yes"]);
    assert!(!settings.exists(), "the hooks were all that file held");
}

#[test]
fn setup_adds_the_tool_hook_to_an_earlier_codex_installation_and_doctor_names_it() {
    let s = Sandbox::new_seeded("tn-codex-setup");
    s.ok(&["setup", "codex", "--yes"]);
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "ok");
    let hooks = s.0.join(".codex").join("hooks.json");
    without_tool_hook(&hooks);
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "warning");
    let plan = s.ok(&["setup", "codex", "--dry-run"]);
    assert!(plan.contains("the PreToolUse hook"), "{plan}");
    s.ok(&["setup", "codex", "--yes"]);
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "ok");
    let text = std::fs::read_to_string(&hooks).unwrap();
    assert!(text.contains("\"matcher\": \"apply_patch|Bash\""), "{text}");
    s.ok(&["setup", "codex", "--undo", "--yes"]);
    assert!(!hooks.exists());
}

#[test]
fn doctor_names_a_claude_installation_that_lacks_the_session_end_hook() {
    let s = Sandbox::new_seeded("tn-claude-session-end");
    s.ok(&["setup", "claude-code", "--yes"]);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code SessionEnd"),
        "ok"
    );
    let settings = s.0.join(".claude").join("settings.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    v["hooks"].as_object_mut().unwrap().remove("SessionEnd");
    std::fs::write(&settings, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    assert_eq!(
        check_status(&s, "claude-code", "claude-code SessionEnd"),
        "warning"
    );
    let plan = s.ok(&["setup", "claude-code", "--dry-run"]);
    assert!(plan.contains("the SessionEnd hook"), "{plan}");
    s.ok(&["setup", "claude-code", "--yes"]);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code SessionEnd"),
        "ok"
    );
}

#[test]
fn undo_takes_the_session_end_hook_away_and_leaves_one_that_is_not_ours() {
    let s = Sandbox::new_seeded("tn-claude-session-end-undo");
    let settings = s.0.join(".claude").join("settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        r#"{"hooks":{"SessionEnd":[{"hooks":[{"type":"command","command":"echo bye"}]}]}}"#,
    )
    .unwrap();
    s.ok(&["setup", "claude-code", "--yes"]);
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(text.contains("echo bye") && text.contains("vivac session ended --hook"));
    s.ok(&["setup", "claude-code", "--undo", "--yes"]);
    let after = std::fs::read_to_string(&settings).unwrap();
    assert!(after.contains("echo bye"), "{after}");
    assert!(!after.contains("vivac session ended"), "{after}");
}
