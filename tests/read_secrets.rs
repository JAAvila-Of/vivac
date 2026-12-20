//! The secrets an agent read (`d4600`): when a tool is about to read a file
//! that usually holds secrets, the tool hook keeps fingerprints of its values,
//! and a later write that repeats one is refused, by CLI and over MCP.
//!
//! Every value here is made up. Each test points the binary's temporary
//! folder at a folder of its own, because the store lives there.

mod common;
use common::Sandbox;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const SECRET: &str = "Fake7Pass!x9";
const RULE: &str = "value read from a secrets file";
const ENV_FILE: &str = "REDIS_PASSWORD=Fake7Pass!x9\nHOST=redis-01\nPORT=6379\n";

fn tmp_of(s: &Sandbox) -> PathBuf {
    let mut name = s.global_home().file_name().unwrap().to_os_string();
    name.push("-tmp");
    s.global_home().with_file_name(name)
}

fn command(s: &Sandbox) -> Command {
    let tmp = tmp_of(s);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut c = Command::new(BIN);
    c.current_dir(&s.0)
        .envs(s.isolation())
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR");
    for name in ["TMP", "TEMP", "TMPDIR"] {
        c.env(name, &tmp);
    }
    c
}

fn run(s: &Sandbox, args: &[&str]) -> (String, i32) {
    let o = command(s).args(args).output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

fn run_stdin(s: &Sandbox, args: &[&str], stdin: &str) -> (String, i32) {
    let mut child = command(s)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
    let o = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

fn tree(name: &str) -> Sandbox {
    let s = Sandbox::new_seeded(name);
    std::fs::create_dir_all(tmp_of(&s)).unwrap();
    s
}

fn write(s: &Sandbox, relative: &str, text: &str) -> PathBuf {
    let path = s.0.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// The tool hook, handed a payload of the harness `context` names.
fn hook(s: &Sandbox, context: Option<&str>, payload: Value) -> String {
    let mut args = vec!["session", "tool", "--hook"];
    if let Some(context) = context {
        args.extend(["--context", context]);
    }
    let (out, code) = run_stdin(s, &args, &payload.to_string());
    assert_eq!(code, 0, "the tool hook failed:\n{out}");
    out
}

fn cwd(s: &Sandbox) -> String {
    s.0.display().to_string()
}

fn claude(s: &Sandbox, tool: &str, input: Value) -> String {
    hook(
        s,
        None,
        json!({"session_id": "s1", "cwd": cwd(s), "hook_event_name": "PreToolUse",
            "tool_name": tool, "tool_input": input}),
    )
}

fn read_env(s: &Sandbox, relative: &str) {
    let path = s.0.join(relative).display().to_string();
    claude(s, "Read", json!({"file_path": path}));
}

/// A finding written the way an agent writes one.
fn add(s: &Sandbox, title: &str) -> (String, i32) {
    run(
        s,
        &["add", title, "--type", "finding", "--root", "--why", "seen"],
    )
}

fn stores(s: &Sandbox) -> Vec<PathBuf> {
    std::fs::read_dir(tmp_of(s).join("vivac"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("read-"))
        })
        .collect()
}

fn refused(out: &str, code: i32) {
    assert_eq!(code, 3, "{out}");
    assert!(out.contains(RULE), "{out}");
    assert!(!out.contains(SECRET), "the value is shown whole:\n{out}");
}

#[test]
fn a_value_read_from_an_env_file_is_refused_when_written() {
    let s = tree("rs-env");
    let note = format!("the redis one is {SECRET}");
    // The same text, before anything was read, passes the filter on its own.
    let (out, code) = add(&s, &note);
    assert_eq!(code, 0, "{out}");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let (out, code) = add(&s, &note);
    refused(&out, code);
    assert!(out.contains("(read from .env)"), "{out}");
    assert!(!out.contains(&s.0.display().to_string()), "{out}");
    // Inside a longer sentence, and in any field.
    let (out, code) = add(
        &s,
        &format!("kept {SECRET}, then the rest of a long sentence"),
    );
    refused(&out, code);
    let (out, code) = run(
        &s,
        &[
            "add",
            "plain title",
            "--type",
            "finding",
            "--root",
            "--why",
            SECRET,
        ],
    );
    refused(&out, code);
}

#[test]
fn a_value_that_names_no_credential_and_looks_ordinary_passes() {
    let s = tree("rs-host");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let (out, code) = add(&s, "the host is redis-01 on port 6379");
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_file_that_is_not_sensitive_leaves_nothing() {
    let s = tree("rs-config");
    write(&s, "config.json", ENV_FILE);
    read_env(&s, "config.json");
    assert!(stores(&s).is_empty());
    let (out, code) = add(&s, &format!("the redis one is {SECRET}"));
    assert_eq!(code, 0, "{out}");
}

#[test]
fn the_shell_and_the_tools_of_every_harness_take_the_fingerprint() {
    let note = format!("the redis one is {SECRET}");
    let env = |s: &Sandbox| s.0.join("config").join(".env").display().to_string();

    let s = tree("rs-claude-bash");
    write(&s, "config/.env", ENV_FILE);
    claude(
        &s,
        "Bash",
        json!({"command": "cat ./config/.env | head -3"}),
    );
    let (out, code) = add(&s, &note);
    refused(&out, code);

    // Codex names its shell `Bash` too, and edits through `apply_patch`.
    let s = tree("rs-codex");
    write(&s, "config/.env", ENV_FILE);
    claude(
        &s,
        "Bash",
        json!({"command": "sed -n 1,5p \"config/.env\""}),
    );
    let (out, code) = add(&s, &note);
    refused(&out, code);
    let s = tree("rs-codex-patch");
    write(&s, "config/.env", ENV_FILE);
    let diff = "*** Begin Patch\n*** Update File: config/.env\n@@\n-HOST=redis-01\n+HOST=redis-02\n*** End Patch";
    claude(&s, "apply_patch", json!({"command": diff}));
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-powershell");
    write(&s, "config/.env", ENV_FILE);
    claude(
        &s,
        "PowerShell",
        json!({"command": "Get-Content config\\.env"}),
    );
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-grep");
    write(&s, "config/.env", ENV_FILE);
    claude(&s, "Grep", json!({"pattern": "HOST", "path": env(&s)}));
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-opencode-shell");
    write(&s, "config/.env", ENV_FILE);
    let out = hook(
        &s,
        Some("opencode"),
        json!({"sessionID": "o1", "directory": cwd(&s), "tool": "shell",
            "command": "cat config/.env", "workdir": "relative"}),
    );
    assert_eq!(out, "", "the plugin prints nothing for a shell");
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-opencode-read");
    write(&s, "config/.env", ENV_FILE);
    hook(
        &s,
        Some("opencode"),
        json!({"sessionID": "o1", "directory": cwd(&s), "tool": "read", "path": "config/.env"}),
    );
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-antigravity-run");
    write(&s, "config/.env", ENV_FILE);
    let out = hook(
        &s,
        Some("antigravity"),
        json!({"conversationId": "a1", "cwd": cwd(&s), "hookEventName": "PreToolUse",
            "toolCall": {"name": "run_command", "args": {"CommandLine": "type config\\.env"}}}),
    );
    assert_eq!(out, "", "the hook prints nothing");
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-antigravity-read");
    write(&s, "config/.env", ENV_FILE);
    hook(
        &s,
        Some("antigravity"),
        json!({"conversationId": "a1", "cwd": cwd(&s), "hookEventName": "PreToolUse",
            "toolCall": {"name": "read_file", "args": {"Path": env(&s)}}}),
    );
    let (out, code) = add(&s, &note);
    refused(&out, code);
}

#[test]
fn a_password_in_a_connection_string_of_a_json_file_with_comments_is_refused() {
    let s = tree("rs-appsettings");
    let text = "{\n  // the database\n  \"ConnectionStrings\": {\n    \"Default\": \"Server=db1;User Id=app;Password=Fake5Word~s8;Timeout=30\"\n  },\n  /* more */\n  \"Logging\": { \"Level\": \"Warning\" }\n}\n";
    write(&s, "appsettings.Development.json", text);
    read_env(&s, "appsettings.Development.json");
    let (out, code) = add(&s, "the database one is Fake5Word~s8");
    assert_eq!(code, 3, "{out}");
    assert!(out.contains(RULE), "{out}");
    assert!(!out.contains("Fake5Word~s8"), "{out}");
    let (out, code) = add(&s, "the server is db1");
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_file_that_is_gone_refuses_and_one_that_lost_the_value_passes() {
    let note = format!("the redis one is {SECRET}");
    let s = tree("rs-gone");
    let path = write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    std::fs::remove_file(&path).unwrap();
    let (out, code) = add(&s, &note);
    refused(&out, code);

    let s = tree("rs-changed");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    write(&s, ".env", "REDIS_PASSWORD=Other8Pass!y1\nHOST=redis-01\n");
    let (out, code) = add(&s, &note);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_read_of_over_a_week_ago_no_longer_refuses() {
    let s = tree("rs-expiry");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let store = stores(&s).remove(0);
    let text = std::fs::read_to_string(&store).unwrap();
    let old = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 8 * 86_400;
    let older: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(at, line)| {
            if at == 0 {
                return line.to_string();
            }
            let mut record: Value = serde_json::from_str(line).unwrap();
            record["t"] = json!(old);
            record.to_string()
        })
        .collect();
    std::fs::write(&store, older.join("\n") + "\n").unwrap();
    let (out, code) = add(&s, &format!("the redis one is {SECRET}"));
    assert_eq!(code, 0, "{out}");
}

#[test]
fn the_store_never_holds_a_value() {
    let s = tree("rs-opaque");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let stores = stores(&s);
    assert_eq!(stores.len(), 1);
    let bytes = std::fs::read(&stores[0]).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    for value in [SECRET, "Fake7Pass", "redis-01"] {
        assert!(!text.contains(value), "{text}");
    }
    // Nor does the log of events, nor anything of the tree.
    let (_, code) = add(&s, &format!("the redis one is {SECRET}"));
    assert_eq!(code, 3);
    assert!(!s.log().contains("Fake7Pass"));
}

#[test]
fn outside_a_tree_and_with_nothing_to_read_no_store_is_made() {
    let lost = Sandbox::new_empty("rs-lost");
    write(&lost, ".env", ENV_FILE);
    let out = claude(
        &lost,
        "Read",
        json!({"file_path": lost.0.join(".env").display().to_string()}),
    );
    assert_eq!(out, "");
    assert!(stores(&lost).is_empty());

    let s = tree("rs-fast");
    for payload in [
        json!({"command": "ls -la src && cargo test"}),
        json!({"command": "echo environment"}),
    ] {
        assert_eq!(claude(&s, "Bash", payload), "");
    }
    assert!(stores(&s).is_empty());
    // A name that is not a file: nothing to read, nothing kept.
    claude(&s, "Bash", json!({"command": "ls .env"}));
    assert!(stores(&s).is_empty());
}

#[test]
fn a_file_over_the_limit_and_a_folder_are_ignored() {
    let s = tree("rs-big");
    let large = format!("REDIS_PASSWORD={SECRET}\n{}", "# padding\n".repeat(30_000));
    write(&s, ".env", &large);
    read_env(&s, ".env");
    std::fs::create_dir_all(s.0.join("dir").join(".env")).unwrap();
    read_env(&s, "dir/.env");
    assert!(stores(&s).is_empty());
}

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(s: &Sandbox) -> Server {
        let mut child = command(s)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut server = Server {
            child,
            input,
            output,
        };
        server.ask(&json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}));
        server
    }

    fn ask(&mut self, message: &Value) -> Value {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON-RPC: {e}\n{line}"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn over_mcp_the_same_write_is_refused_even_when_the_server_was_already_running() {
    let s = tree("rs-mcp");
    let mut server = Server::start(&s);
    let call = |server: &mut Server, title: &str| {
        server.ask(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"vivac_add","arguments":{
                "title": title, "type": "finding", "root": true, "why": "seen"}}}))
    };
    let note = format!("the redis one is {SECRET}");
    let r = call(&mut server, &note);
    assert_eq!(r["result"]["isError"], false, "{r}");
    // The hook runs in another process, after the server started.
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let r = call(&mut server, &note);
    assert_eq!(r["result"]["isError"], true, "{r}");
    let text = r.to_string();
    assert!(text.contains(RULE), "{text}");
    assert!(!text.contains(SECRET), "{text}");
}

// ---- setup ----------------------------------------------------------------

const OLD_CLAUDE_MATCHER: &str = "Read|Write|Edit|MultiEdit|NotebookEdit";
const NEW_CLAUDE_MATCHER: &str = "Read|Write|Edit|MultiEdit|NotebookEdit|Bash|PowerShell|Grep";

fn check_status(s: &Sandbox, harness: &str, name: &str) -> String {
    let (out, _) = s.run(&["doctor", harness, "--json"]);
    let report: Value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("{out}"));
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

fn json_of(path: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn save(path: &std::path::Path, value: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap() + "\n").unwrap();
}

fn tool_entries(root: &Value) -> Vec<&Value> {
    root["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .collect()
}

#[test]
fn claude_code_setup_writes_the_new_matcher_and_replaces_the_old_one() {
    let s = Sandbox::new_seeded("rs-setup-claude");
    s.ok(&["setup", "claude-code", "--yes"]);
    let settings = s.0.join(".claude").join("settings.json");
    let mut root = json_of(&settings);
    assert_eq!(tool_entries(&root)[0]["matcher"], NEW_CLAUDE_MATCHER);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "ok"
    );

    // What an earlier setup wrote, beside a hook of the person's own.
    root["hooks"]["PreToolUse"][0]["matcher"] = json!(OLD_CLAUDE_MATCHER);
    root["hooks"]["PreToolUse"]
        .as_array_mut()
        .unwrap()
        .push(json!({
        "matcher": "Task", "hooks": [{"type": "command", "command": "their-tool"}]}));
    save(&settings, &root);
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "warning"
    );
    let (plan, _) = s.run(&["setup", "claude-code", "--dry-run"]);
    assert!(plan.contains("the PreToolUse hook"), "{plan}");
    s.ok(&["setup", "claude-code", "--yes"]);
    let root = json_of(&settings);
    let entries = tool_entries(&root);
    assert_eq!(entries.len(), 2, "{root}");
    assert_eq!(
        entries
            .iter()
            .filter(|e| e["matcher"] == NEW_CLAUDE_MATCHER)
            .count(),
        1,
        "{root}"
    );
    assert!(entries.iter().any(|e| e["matcher"] == "Task"), "{root}");
    assert_eq!(
        check_status(&s, "claude-code", "claude-code PreToolUse"),
        "ok"
    );
    // A second run has nothing left to do, and undo takes only what it wrote.
    let (again, _) = s.run(&["setup", "claude-code", "--yes"]);
    assert!(again.contains("Nothing to write"), "{again}");
    s.ok(&["setup", "claude-code", "--undo", "--yes"]);
    let root = json_of(&settings);
    assert_eq!(tool_entries(&root).len(), 1, "{root}");
    assert_eq!(tool_entries(&root)[0]["matcher"], "Task");
}

#[test]
fn codex_setup_writes_the_new_matcher_and_replaces_the_old_one() {
    let s = Sandbox::new_seeded("rs-setup-codex");
    s.ok(&["setup", "codex", "--yes"]);
    let hooks = s.0.join(".codex").join("hooks.json");
    let mut root = json_of(&hooks);
    assert_eq!(tool_entries(&root)[0]["matcher"], "apply_patch|Bash");
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "ok");

    root["hooks"]["PreToolUse"][0]["matcher"] = json!("apply_patch");
    save(&hooks, &root);
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "warning");
    s.ok(&["setup", "codex", "--yes"]);
    let root = json_of(&hooks);
    assert_eq!(tool_entries(&root).len(), 1, "{root}");
    assert_eq!(tool_entries(&root)[0]["matcher"], "apply_patch|Bash");
    assert_eq!(check_status(&s, "codex", "codex PreToolUse"), "ok");
    s.ok(&["setup", "codex", "--undo", "--yes"]);
    assert!(!hooks.exists());
}

#[test]
fn the_opencode_plugin_hands_over_a_shell_or_a_search_and_the_old_one_is_replaced() {
    let s = Sandbox::new_seeded("rs-setup-opencode");
    s.ok(&["setup", "opencode", "--yes"]);
    let plugin = s.0.join(".opencode").join("plugins").join("vivac.ts");
    let text = std::fs::read_to_string(&plugin).unwrap();
    assert!(text.contains(r#"event.tool === "shell""#), "{text}");
    assert!(text.contains("workdir: event.input?.workdir"), "{text}");
    std::fs::write(
        &plugin,
        include_str!("data/opencode-plugin-without-secret-reads.ts"),
    )
    .unwrap();
    let (out, _) = s.run(&["doctor", "opencode", "--json"]);
    assert!(out.contains("an earlier version wrote"), "{out}");
    s.ok(&["setup", "opencode", "--yes"]);
    assert_eq!(std::fs::read_to_string(&plugin).unwrap(), text);
}

#[test]
fn antigravity_setup_writes_the_tool_hook_with_a_matcher_and_updates_the_old_group() {
    let s = Sandbox::new_seeded("rs-setup-antigravity");
    s.ok(&["setup", "antigravity", "--yes"]);
    let hooks = s.0.join(".agents").join("hooks.json");
    let mut root = json_of(&hooks);
    assert_eq!(
        root["vivac"]["PreToolUse"],
        json!([{"matcher": "read_file|run_command", "hooks": [{
            "type": "command",
            "command": "vivac session tool --hook --context antigravity",
            "timeout": 30}]}])
    );
    assert_eq!(
        check_status(&s, "antigravity", "antigravity PreToolUse"),
        "ok"
    );

    // The group an earlier setup wrote had the three flat events and no more.
    root["vivac"].as_object_mut().unwrap().remove("PreToolUse");
    save(&hooks, &root);
    assert_eq!(
        check_status(&s, "antigravity", "antigravity PreToolUse"),
        "warning"
    );
    let (plan, _) = s.run(&["setup", "antigravity", "--dry-run"]);
    assert!(plan.contains("PreToolUse"), "{plan}");
    s.ok(&["setup", "antigravity", "--yes"]);
    assert!(json_of(&hooks)["vivac"]["PreToolUse"].is_array());
    assert_eq!(
        check_status(&s, "antigravity", "antigravity PreToolUse"),
        "ok"
    );

    // Undo takes the old group away too.
    let mut root = json_of(&hooks);
    root["vivac"].as_object_mut().unwrap().remove("PreToolUse");
    save(&hooks, &root);
    s.ok(&["setup", "antigravity", "--undo", "--yes"]);
    assert!(!hooks.exists() || json_of(&hooks).get("vivac").is_none());
}

#[test]
fn the_user_level_setup_writes_the_new_matcher_and_replaces_the_old_one() {
    let s = Sandbox::new_empty("rs-setup-user");
    for (name, dir) in s.isolation() {
        if name == "CLAUDE_CONFIG_DIR" || name == "CODEX_HOME" {
            std::fs::create_dir_all(dir).unwrap();
        }
    }
    s.ok(&["setup", "claude-code", "--user", "--yes"]);
    let settings = s
        .isolation()
        .into_iter()
        .find(|(k, _)| *k == "CLAUDE_CONFIG_DIR")
        .unwrap()
        .1;
    let settings = settings.join("settings.json");
    let mut root = json_of(&settings);
    assert_eq!(tool_entries(&root)[0]["matcher"], NEW_CLAUDE_MATCHER);
    root["hooks"]["PreToolUse"][0]["matcher"] = json!(OLD_CLAUDE_MATCHER);
    save(&settings, &root);
    s.ok(&["setup", "claude-code", "--user", "--yes"]);
    let root = json_of(&settings);
    assert_eq!(tool_entries(&root).len(), 1, "{root}");
    assert_eq!(tool_entries(&root)[0]["matcher"], NEW_CLAUDE_MATCHER);

    s.ok(&["setup", "codex", "--user", "--yes"]);
    let hooks = s.0.join(".codex").join("hooks.json");
    let mut root = json_of(&hooks);
    assert_eq!(tool_entries(&root)[0]["matcher"], "apply_patch|Bash");
    root["hooks"]["PreToolUse"][0]["matcher"] = json!("apply_patch");
    save(&hooks, &root);
    s.ok(&["setup", "codex", "--user", "--yes"]);
    let root = json_of(&hooks);
    assert_eq!(tool_entries(&root).len(), 1, "{root}");
    assert_eq!(tool_entries(&root)[0]["matcher"], "apply_patch|Bash");
}

#[test]
fn an_import_whose_field_carries_a_value_that_was_read_is_refused() {
    let s = tree("rs-import");
    write(&s, ".env", ENV_FILE);
    read_env(&s, ".env");
    let nodes = |why: &str| {
        json!({"nodes": {"1": {"id": 1, "title": "Imported", "kind": "goal",
            "status": "active", "opened": "2026-01-02", "why": why}}})
        .to_string()
    };
    let file = write(
        &s,
        "tree.json",
        &nodes(&format!("the redis one is {SECRET}")),
    );
    let (out, code) = run(&s, &["import", &file.display().to_string()]);
    refused(&out, code);
    assert!(!s.log().contains("Imported"));
    write(&s, "tree.json", &nodes("nothing secret here"));
    let (out, code) = run(&s, &["import", &file.display().to_string()]);
    assert_eq!(code, 0, "{out}");
}

#[test]
fn a_subagent_of_antigravity_keeps_a_fingerprint_and_nothing_else() {
    let s = tree("rs-agy-subagent");
    write(&s, "config/.env", ENV_FILE);
    let env = s.0.join("config").join(".env").display().to_string();
    let out = hook(
        &s,
        Some("antigravity"),
        json!({"conversationId": "sub1", "rootConversationId": "root1", "cwd": cwd(&s),
            "hookEventName": "PreToolUse",
            "toolCall": {"name": "read_file", "args": {"Path": env}}}),
    );
    assert_eq!(out, "");
    let (out, code) = add(&s, &format!("the redis one is {SECRET}"));
    refused(&out, code);
    // It starts no session of its own: nothing of it is kept in the tree's state.
    assert!(
        !s.log().contains("sub1"),
        "the subagent was recorded:\n{}",
        s.log()
    );
}

#[test]
fn a_child_session_of_opencode_keeps_a_fingerprint_and_gets_no_notes() {
    let s = tree("rs-oc-child");
    s.ok(&["push", "Root goal", "--why", "seed"]);
    s.ok(&["push", "Build", "--why", "work", "--governs", "docs/**"]);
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
    s.ok(&["push", "Elsewhere", "--why", "other", "--root"]);
    write(&s, "docs/a.md", "text");
    write(&s, ".env", ENV_FILE);
    let governed =
        json!({"sessionID": "o1", "directory": cwd(&s), "tool": "read", "path": "docs/a.md"});
    let payload = |extra: Value| {
        let mut p = governed.clone();
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        hook(&s, Some("opencode"), p)
    };
    // The same call says something to a session, and nothing to a child.
    let noted = payload(json!({"path": s.0.join("docs").join("a.md").display().to_string()}));
    assert!(
        noted.contains("Never touch the generated folder"),
        "{noted}"
    );
    let silent = payload(json!({"child": true,
        "path": s.0.join("docs").join("a.md").display().to_string()}));
    assert_eq!(silent, "");
    payload(json!({"child": true, "path": ".env"}));
    let (out, code) = add(&s, &format!("the redis one is {SECRET}"));
    refused(&out, code);
}
