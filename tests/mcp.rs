//! `vivac mcp` — the tree as tools an agent can call.
//!
//! `d100` is why this exists: the memory store this replaces is reachable
//! over MCP, and taking its place means being reachable through the same
//! door, in the tool list, with a schema. `INTEGRATION.md` §4 is why it does not claim more than that --
//! tools are voluntary, and an agent under task pressure does not call them.
//!
//! The rule the whole thing hangs from: **standard output is the protocol**.
//! One stray `println!` in a path the server touches does not read as untidy,
//! it corrupts the channel and the client hangs up. That is what
//! `nothing_but_json_rpc_reaches_standard_output` is for.

mod common;
use common::Sandbox;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Server {
    fn start(c: &Sandbox) -> Server {
        let mut child = Command::new(BIN)
            .current_dir(&c.0)
            .envs(c.isolation())
            .env("CODEX_HOME", c.0.join(".codex"))
            .env("TZ", "UTC")
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            input,
            output,
        }
    }

    /// Writes a line and reads the one line that answers it.
    fn ask(&mut self, line: &str) -> Value {
        self.notify(line);
        let mut buf = String::new();
        self.output.read_line(&mut buf).unwrap();
        assert!(!buf.is_empty(), "the server closed without answering");
        serde_json::from_str(&buf).unwrap_or_else(|e| panic!("this is not JSON-RPC: {e}\n{buf}"))
    }

    /// Writes a line and expects nothing back.
    fn notify(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
        self.input.flush().unwrap();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;

fn hello(c: &Sandbox) -> Server {
    let mut s = Server::start(c);
    s.ask(HELLO);
    s.notify(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    s
}

fn seeded(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    c.ok(&[
        "add",
        "Guard the commit messages",
        "--why",
        "a malformed one does not count",
        "--type",
        "task",
    ]);
    c
}

fn text_of(reply: &Value) -> String {
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text content in {reply}"))
        .to_string()
}

#[test]
fn initialize_answers_with_the_server_and_its_version() {
    let c = seeded("init");
    let mut s = Server::start(&c);
    let r = s.ask(HELLO);
    assert_eq!(r["jsonrpc"], "2.0");
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["serverInfo"]["name"], "vivac");
    assert_eq!(
        r["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(r["result"]["capabilities"]["tools"].is_object(), "{r}");
}

/// A client that speaks only MCP, with no hook to open its session, learns
/// from the answer to `initialize` where to start and where to write.
#[test]
fn initialize_tells_a_client_with_no_hooks_where_to_start() {
    let c = seeded("init-instructions");
    let mut s = Server::start(&c);
    let r = s.ask(HELLO);
    let text = r["result"]["instructions"].as_str().unwrap_or_default();
    for tool in [
        "vivac_brief",
        "vivac_rules",
        "vivac_find",
        "vivac_push",
        "vivac_decide",
        "vivac_add",
        "vivac_park",
        "vivac_pop",
    ] {
        assert!(text.contains(tool), "{tool} is not named in: {text}");
    }
}

/// Every tool costs context in every session the agent opens. The declared
/// list includes the core reads and writes, agent custody and artifact custody.
#[test]
fn the_tool_list_has_only_the_declared_tools() {
    let c = seeded("list");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "vivac_add",
            "vivac_agents",
            "vivac_arm",
            "vivac_artifacts",
            "vivac_attest",
            "vivac_brief",
            "vivac_decide",
            "vivac_declare",
            "vivac_done",
            "vivac_find",
            "vivac_note",
            "vivac_open",
            "vivac_park",
            "vivac_pop",
            "vivac_push",
            "vivac_rules",
            "vivac_save",
            "vivac_why",
        ]
    );
    for t in &tools {
        assert!(
            t["description"]
                .as_str()
                .map(|d| d.len() > 20)
                .unwrap_or(false),
            "a tool with no description is a tool nobody calls: {t}"
        );
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
    }
}

/// `d422`: an agent that finds no pillar and no rule needs telling what to
/// do about it, not just told the tree is empty.
#[test]
fn vivac_rules_description_requires_approved_mapping_when_nothing_governs() {
    let c = seeded("rules-desc");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":19,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let rules_tool = tools
        .iter()
        .find(|t| t["name"] == "vivac_rules")
        .expect("vivac_rules is in the tool list");
    let description = rules_tool["description"].as_str().unwrap();
    assert!(
        description.contains(
            "If the tree lacks governance but project instructions define it, propose the pillar/rule mapping, obtain approval, then record it."
        ),
        "{description}"
    );
}

/// A finding that asks nothing of anyone is born closed as a record, and
/// the description says so and names the argument that keeps one open.
#[test]
fn vivac_add_description_says_a_finding_is_born_closed() {
    let c = seeded("add-record-schema");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":51,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let add_tool = tools
        .iter()
        .find(|t| t["name"] == "vivac_add")
        .expect("vivac_add is in the tool list");
    let description = add_tool["description"].as_str().unwrap();
    assert!(
        description.contains("a finding is born closed as a record; pending keeps it open"),
        "{description}"
    );
    let properties = &add_tool["inputSchema"]["properties"];
    assert_eq!(properties["title"]["type"], "string", "{add_tool}");
    assert_eq!(properties["parent"]["type"], "string", "{add_tool}");
    assert!(
        properties["title"]["description"]
            .as_str()
            .unwrap()
            .contains("words"),
        "{add_tool}"
    );
    assert!(
        properties["parent"]["description"]
            .as_str()
            .unwrap()
            .contains("Parent node"),
        "{add_tool}"
    );
}

/// `add` of a finding answers `Recorded` unless `pending` keeps it open.
#[test]
fn a_finding_added_over_mcp_is_recorded_and_a_pending_one_is_added() {
    let c = seeded("add-recorded");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":52,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"A leak","why":"seen","type":"finding"}}}"#,
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["op"], "Recorded", "{v}");
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":53,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Another","why":"seen","type":"finding","pending":true}}}"#,
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["op"], "Added", "{v}");
}

#[test]
fn the_brief_comes_back_as_the_prose_it_is() {
    let c = seeded("brief");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
    );
    let t = text_of(&r);
    assert!(t.contains("Ship the release apparatus"), "{t}");
}

/// `t594`: a resident server's own `stderr` reaches
/// nobody, so its seat for the copy warning is the brief -- recalculated
/// fresh on every `vivac_brief` call, never shown once and then withheld.
/// Two calls in the same session, both carrying the notice, is what tells
/// that apart from a guard that would silently drop the second one.
#[test]
fn mcp_brief_carries_the_copy_notice_on_every_call() {
    let original = Sandbox::new_seeded("mcp-copy-orig");
    original.ok(&["push", "a goal", "--why", "so the log has a first event"]);
    let copy = Sandbox::new_empty_in("mcp-copy-copy", original.global_home());
    std::fs::create_dir_all(copy.0.join(".vivac")).unwrap();
    std::fs::copy(
        original.0.join(".vivac").join("events"),
        copy.0.join(".vivac").join("events"),
    )
    .unwrap();

    let mut s = hello(&copy);
    let first = s.ask(
        r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
    );
    let second = s.ask(
        r#"{"jsonrpc":"2.0","id":31,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
    );
    assert!(
        text_of(&first).contains("COPY OF ANOTHER TREE"),
        "{}",
        text_of(&first)
    );
    assert!(
        text_of(&second).contains("COPY OF ANOTHER TREE"),
        "the second call dropped the notice, as though something governed it once per \
         session:\n{}",
        text_of(&second)
    );
}

/// `t594`'s other half, and the one nothing but a
/// dead-code lint used to defend: a resident server never echoes the copy
/// warning on `stderr`,
/// however much it writes. That stream reaches nobody once the server is
/// running headless -- not a terminal a person reads, not the stream an
/// agent parses -- so the brief is its seat instead, which the test above
/// pins.
///
/// A write and no `vivac_brief` anywhere near it, on purpose: with a brief
/// called first `store::shown` would keep `stderr` quiet on its own, and
/// this would pass whether or not the server ever knew it was resident.
/// The write itself is checked too, so the silence is a decision and not
/// the sound of nothing having happened.
#[test]
fn a_resident_server_writing_from_a_copy_says_nothing_on_stderr() {
    let original = Sandbox::new_seeded("mcp-copy-quiet-orig");
    original.ok(&["push", "a goal", "--why", "so the log has a first event"]);
    let copy = Sandbox::new_empty_in("mcp-copy-quiet-copy", original.global_home());
    std::fs::create_dir_all(copy.0.join(".vivac")).unwrap();
    std::fs::copy(
        original.0.join(".vivac").join("events"),
        copy.0.join(".vivac").join("events"),
    )
    .unwrap();

    let mut child = Command::new(BIN)
        .current_dir(&copy.0)
        .envs(copy.isolation())
        .env("TZ", "UTC")
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        // Dropped at the end of this block, which is what ends the
        // server's own read loop and lets it reach the one place the
        // warning could still be printed from.
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{HELLO}").unwrap();
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        writeln!(
            input,
            r#"{{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{{"name":"vivac_push","arguments":{{"title":"Written from a copy over the server","why":"the copy warning must not reach this stream"}}}}}}"#
        )
        .unwrap();
        input.flush().unwrap();
    }
    let finished = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&finished.stderr).into_owned();

    let log = std::fs::read_to_string(copy.0.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains("Written from a copy over the server"),
        "the write this test is about never landed:\n{log}"
    );
    assert!(
        !stderr.contains("COPY OF ANOTHER TREE"),
        "a resident server echoed the copy warning on a stream that reaches nobody:\n{stderr}"
    );
}

/// `f882`, `d883`: the old loop read lines with `lines()`, which turns a
/// chunk of bytes that is not valid UTF-8 into an `InvalidData` error
/// indistinguishable from a broken pipe, and that ended the server outright.
/// A bad line now gets the same JSON-RPC error a non-JSON line already gets,
/// and the request right after it still gets its normal reply.
#[test]
fn a_line_that_is_not_utf8_gets_an_rpc_error_and_the_server_keeps_going() {
    let c = seeded("mcp-bad-utf8");
    let mut s = Server::start(&c);
    s.input.write_all(&[0xff, 0xfe, b'\n']).unwrap();
    s.input.flush().unwrap();
    let mut buf = String::new();
    s.output.read_line(&mut buf).unwrap();
    let bad: Value =
        serde_json::from_str(&buf).unwrap_or_else(|e| panic!("not JSON-RPC: {e}\n{buf}"));
    assert_eq!(bad["error"]["code"], -32700, "{bad}");
    assert_eq!(bad["error"]["message"], "that line is not UTF-8", "{bad}");

    let r = s.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    assert!(
        r["result"]["tools"].is_array(),
        "the request right after the bad line should still get its own reply: {r}"
    );
}

/// `f882`, `d883`: a non-JSON line already answered with a JSON-RPC error
/// and kept the server running before this fix -- pinned here so the
/// rewrite of the read loop does not quietly change that.
#[test]
fn a_line_that_is_not_json_still_answers_with_an_rpc_error_and_the_server_keeps_going() {
    let c = seeded("mcp-bad-json");
    let mut s = Server::start(&c);
    let bad = s.ask("not json at all");
    assert_eq!(bad["error"]["code"], -32700, "{bad}");
    assert!(
        bad["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("that line is not JSON:"),
        "{bad}"
    );

    let r = s.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    assert!(
        r["result"]["tools"].is_array(),
        "the request right after the bad line should still get its own reply: {r}"
    );
}

/// `f882`, `d883`: the client closing its end of the pipe is how this loop
/// is meant to end, and it used to end silently. Now the server's own exit
/// says why, on the one stream that reaches the client's own log.
#[test]
fn closing_stdin_ends_the_server_cleanly_with_its_own_line_on_stderr() {
    let c = seeded("mcp-stdin-close");
    let mut child = Command::new(BIN)
        .current_dir(&c.0)
        .envs(c.isolation())
        .env("TZ", "UTC")
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdin.take().unwrap());
    let finished = child.wait_with_output().unwrap();
    assert!(
        finished.status.success(),
        "closing stdin should exit cleanly: {finished:?}"
    );
    let stderr = String::from_utf8_lossy(&finished.stderr).into_owned();
    assert_eq!(stderr, "vivac mcp: the client closed its end, stopping.\n");
}

#[test]
fn find_comes_back_as_the_json_the_cli_would_print() {
    let c = seeded("find");
    let cli_text = c.ok(&["find", "malformed", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"malformed"}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(v, cli, "the MCP tool and `find --json` disagree:\n{t}");
}

/// `t411`: `vivac_rules` is the same pull `rules --json` already answers,
/// through the second door.
#[test]
fn rules_comes_back_as_the_json_the_cli_would_print() {
    let c = seeded("rules");
    std::fs::create_dir(c.0.join("vivac")).unwrap();
    c.norm_ok(&[
        "add",
        "Security",
        "--type",
        "pillar",
        "--why",
        "vetoes on the spot",
    ]);
    c.norm_ok(&[
        "add",
        "Never store a secret",
        "--parent",
        "3",
        "--type",
        "rule",
        "--arm",
        "cargo test --bin vivac redact::tests",
        "--arm-dir",
        "vivac",
        "--why",
        "the mechanical half",
    ]);
    let cli_text = c.ok(&["rules", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"vivac_rules","arguments":{}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(v, cli, "the MCP tool and `rules --json` disagree:\n{t}");
}

/// `d273`'s second half, on `vivac_find`: `everywhere` fans the search out
/// over the registry instead of the resident project alone, and it has to
/// answer exactly what `find --everywhere --json` does -- `d172`'s tie,
/// carried past one project.
#[test]
fn find_with_everywhere_returns_what_the_cli_returns() {
    let a = seeded("mcp-ew-a");
    let b = Sandbox::new_seeded_in("mcp-ew-b", a.global_home());
    b.ok(&[
        "push",
        "Guard the release notes",
        "--why",
        "the version was a hand edit",
    ]);
    b.ok(&["stack"]);

    let cli_text = b.ok(&["find", "hand edit", "--everywhere", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");

    let mut s = hello(&b);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"hand edit","everywhere":true}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(
        v, cli,
        "the MCP tool and `find --everywhere --json` disagree:\n{t}"
    );
}

/// `t465`: `path` stopped carrying the node itself -- it already travels
/// whole in `node`, so `g1` is both the first step and the last one here,
/// never `t2`.
#[test]
fn why_carries_the_path_down_from_the_goal() {
    let c = seeded("why");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"t2"}}}"#,
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["node"]["title"], "Guard the commit messages");
    let path = v["path"].as_array().unwrap();
    assert_eq!(
        path.last().unwrap()["alias"],
        "g1",
        "the last path step should be the node's own parent:\n{v}"
    );
    assert_eq!(
        path[0]["alias"], "g1",
        "the first path step should be the root:\n{v}"
    );
}

/// The MCP tool's own payload has to equal `why --json`'s, value for value,
/// not just at the fields the tests above happen to reach into.
#[test]
fn why_comes_back_as_the_json_the_cli_would_print() {
    let c = seeded("why-json");
    let cli_text = c.ok(&["why", "t2", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"t2"}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(v, cli, "the MCP tool and `why --json` disagree:\n{t}");
}

/// `f547`, `d651`: `why` also opens a stop's own alias, not only a node's,
/// and it has to answer that the same way on both doors. `seeded`'s own
/// first `push` already froze one stop, `v1`.
#[test]
fn why_on_a_stops_alias_matches_the_cli_over_mcp_too() {
    let c = seeded("why-vivac-json");
    let cli_text = c.ok(&["why", "v1", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    assert_eq!(
        cli["kind"], "push",
        "the fixture's first stop moved:\n{cli}"
    );
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"v1"}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(
        v, cli,
        "the MCP tool and `why --json` disagree on a stop:\n{t}"
    );
}

/// `d273`'s second half, on `vivac_why`: `project` opens a node that lives
/// in another tree, and it has to answer exactly what `why --project --json`
/// does on the CLI.
#[test]
fn why_with_project_returns_what_the_cli_returns() {
    let a = seeded("mcp-wp-a");
    let name_a = a.0.file_name().unwrap().to_string_lossy().into_owned();
    let b = Sandbox::new_seeded_in("mcp-wp-b", a.global_home());

    let cli_text = b.ok(&["why", "t2", "--project", &name_a, "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");

    let mut s = hello(&b);
    let r = s.ask(&format!(
        r#"{{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{{"name":"vivac_why","arguments":{{"id":"t2","project":"{name_a}"}}}}}}"#
    ));
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(
        v, cli,
        "the MCP tool and `why --project --json` disagree:\n{t}"
    );
}

/// `d771`: `full` is `vivac_why`'s own door to `why --full --json` -- with
/// it, the tool has to answer exactly what the CLI does with the same flag,
/// caps lifted and all three extra fields included.
#[test]
fn why_with_full_returns_what_why_full_json_returns() {
    let c = seeded("why-full-mcp");
    let cli_text = c.ok(&["why", "t2", "--full", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"t2","full":true}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(
        v, cli,
        "the MCP tool with full and `why --full --json` disagree:\n{t}"
    );
}

/// `d771`: `full` reads the whole log, and a foreign project's log is never
/// read that way -- the same refusal the CLI gives `why --project --full`,
/// so the two doors do not let through what the other refuses.
#[test]
fn why_with_project_and_full_together_is_refused() {
    let a = seeded("why-project-full-a");
    let name_a = a.0.file_name().unwrap().to_string_lossy().into_owned();
    let b = Sandbox::new_seeded_in("why-project-full-b", a.global_home());

    let (cli_text, cli_code) = b.run(&["why", "t2", "--project", &name_a, "--full"]);
    assert_ne!(cli_code, 0, "the CLI should have refused this:\n{cli_text}");

    let mut s = hello(&b);
    let r = s.ask(&format!(
        r#"{{"jsonrpc":"2.0","id":28,"method":"tools/call","params":{{"name":"vivac_why","arguments":{{"id":"t2","project":"{name_a}","full":true}}}}}}"#
    ));
    assert_eq!(
        r["result"]["isError"], true,
        "project and full together should be refused: {r}"
    );
    let t = text_of(&r);
    assert!(
        t.contains("does not take --full"),
        "the refusal should read like the CLI's own: {t}"
    );
}

/// `d771`: the schema is where an agent learns the tool takes `full` at
/// all, and where the cap it lifts is spelled out.
#[test]
fn tools_list_announces_full_for_vivac_why() {
    let c = seeded("why-full-schema");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":29,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let why_tool = tools
        .iter()
        .find(|t| t["name"] == "vivac_why")
        .expect("vivac_why is in the tool list");
    let full_property = &why_tool["inputSchema"]["properties"]["full"];
    assert_eq!(full_property["type"], "boolean", "{why_tool}");
    assert_eq!(
        full_property["description"],
        "All open branches and historical anchors/governance; conflicts with project.",
        "{why_tool}"
    );
    assert!(
        why_tool["description"].as_str().unwrap().contains(
            "Default caps open children/siblings at eight each, retaining blockers; newest three notes are whole, earlier notes counted. full includes all"
        ),
        "{why_tool}"
    );
}

/// `t411` §13: a read that reaches into another project's log and finds a
/// line only a newer vivac could have written comes back as the error, not
/// a half-built answer.
#[test]
fn why_with_project_over_an_unknown_event_returns_the_error_not_a_half_answer() {
    let a = seeded("mcp-nv-a");
    let name_a = a.0.file_name().unwrap().to_string_lossy().into_owned();
    a.append_unknown_event_type();
    let b = Sandbox::new_seeded_in("mcp-nv-b", a.global_home());

    let mut s = hello(&b);
    let r = s.ask(&format!(
        r#"{{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{{"name":"vivac_why","arguments":{{"id":"t2","project":"{name_a}"}}}}}}"#
    ));
    assert!(
        r["error"].is_null(),
        "it answered at the protocol level: {r}"
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("This tree was written by a newer vivac"),
        "{r}"
    );
}

/// `f800`: the gap the test above did not close -- a resident server that
/// already answered fine, over its OWN log, finding on its next call that
/// the log underneath it now holds a line only a newer vivac could have
/// written. A read has to refuse instead of serving a half-built answer
/// built before the reload; a write has to refuse before it ever appends,
/// leaving the log's bytes untouched; and a further read still has to
/// refuse, not silently forget what it just saw.
#[test]
fn a_resident_log_that_gains_an_unknown_event_refuses_every_call_after_it() {
    let c = seeded("mcp-resident-nv");

    let mut s = hello(&c);
    let first = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    assert_eq!(first["result"]["isError"], false, "{first}");

    c.append_unknown_event_type();
    let before = c.log();

    let read = s.ask(
        r#"{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    assert_eq!(read["result"]["isError"], true, "{read}");
    assert!(
        text_of(&read).contains("This tree was written by a newer vivac"),
        "{read}"
    );

    let write = s.ask(
        r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"vivac_note","arguments":{"note":"trying to write past it"}}}"#,
    );
    assert_eq!(write["result"]["isError"], true, "{write}");
    assert!(
        text_of(&write).contains("This tree was written by a newer vivac"),
        "{write}"
    );
    assert_eq!(before, c.log(), "a refused write still changed the log");

    let again = s.ask(
        r#"{"jsonrpc":"2.0","id":43,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    assert_eq!(again["result"]["isError"], true, "{again}");
}

#[test]
fn open_lists_the_fronts() {
    let c = seeded("open");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert!(!v["fronts"].as_array().unwrap().is_empty(), "{v}");
}

/// What has gone thirty days without a touch is counted apart from the
/// open fronts, and the same count comes out of the CLI.
#[test]
fn vivac_open_counts_dormant_apart() {
    let c = seeded("open-dormant");
    c.stamp_events(None, "2026-01-01T12:00:00Z");
    c.ok(&["add", "Fresh", "--why", "w", "--type", "task"]);
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(v["dormant"], 1, "{v}");
    assert_eq!(v["total"], 1, "{v}");
    let cli: Value = serde_json::from_str(&c.ok(&["open", "--json"])).unwrap();
    assert_eq!(v, cli);
}

/// Without arguments the tool returns the first ten and the counts, as
/// `open --json` does; `all` returns every front.
#[test]
fn open_returns_the_cut_and_all_returns_every_front() {
    let c = seeded("open-cut");
    for i in 1..=11 {
        c.ok(&[
            "add",
            &format!("Front {i}"),
            "--parent",
            "1",
            "--why",
            "one of many",
        ]);
    }
    let mut s = hello(&c);
    let cut: Value = serde_json::from_str(&text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    )))
    .unwrap();
    assert_eq!(cut["fronts"].as_array().unwrap().len(), 10, "{cut}");
    assert_eq!(cut["shown"], 10, "{cut}");
    assert_eq!(cut["total"], 12, "{cut}");
    let all: Value = serde_json::from_str(&text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":52,"method":"tools/call","params":{"name":"vivac_open","arguments":{"all":true}}}"#,
    )))
    .unwrap();
    assert_eq!(all["fronts"].as_array().unwrap().len(), 12, "{all}");
    assert_eq!(all["shown"], 12, "{all}");
    assert_eq!(all["total"], 12, "{all}");
    let cli: Value = serde_json::from_str(&c.ok(&["open", "--json", "--all"])).unwrap();
    assert_eq!(all, cli, "the tool and `open --json --all` disagree");
}

#[test]
fn open_comes_back_as_the_json_the_cli_would_print() {
    let c = seeded("open-json");
    let cli_text = c.ok(&["open", "--json"]);
    let cli: Value = serde_json::from_str(&cli_text).expect("the CLI payload is not JSON");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":17,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    let t = text_of(&r);
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(v, cli, "the MCP tool and `open --json` disagree:\n{t}");
}

/// A refusal the model can read and act on, not a protocol error that only
/// the client ever sees. `isError` is the difference.
#[test]
fn a_node_that_does_not_exist_is_an_error_the_model_can_read() {
    let c = seeded("missing");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"t999"}}}"#,
    );
    assert!(
        r["error"].is_null(),
        "it answered at the protocol level: {r}"
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(text_of(&r).contains("t999"), "{r}");
}

#[test]
fn a_search_with_no_query_is_an_error_the_model_can_read() {
    let c = seeded("noquery");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"vivac_find","arguments":{}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
}

#[test]
fn an_unknown_method_gets_a_json_rpc_error() {
    let c = seeded("unknown");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":9,"method":"resources/list"}"#);
    assert_eq!(r["error"]["code"], -32601, "{r}");
}

/// A notification has no id and gets no answer. Answering one would leave a
/// line on the wire nobody is waiting for, and everything after it would be
/// read as the reply to something else.
#[test]
fn a_notification_gets_no_answer() {
    let c = seeded("notify");
    let mut s = hello(&c);
    s.notify(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{}}"#);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":10,"method":"tools/list"}"#);
    assert_eq!(
        r["id"], 10,
        "an answer to the notification was still in the pipe: {r}"
    );
}

/// The one that guards the rule the design hangs from.
#[test]
fn nothing_but_json_rpc_reaches_standard_output() {
    let c = seeded("clean");
    let mut s = hello(&c);
    for line in [
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"g1"}}}"#,
    ] {
        let r = s.ask(line);
        assert_eq!(r["jsonrpc"], "2.0", "{r}");
    }
}

/// The server outlives the calls, and something else writes the same log --
/// the agent through the CLI, another session. A tree kept from the first
/// call would answer this question with the tree from the last one.
#[test]
fn a_node_written_while_the_server_runs_is_seen_by_the_next_call() {
    let c = seeded("fresh");
    let mut s = hello(&c);
    let before = text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"parrot"}}}"#,
    ));
    assert!(!before.contains("parrot"), "{before}");

    c.ok(&[
        "add",
        "A parrot appeared",
        "--why",
        "written from outside the server",
        "--type",
        "finding",
    ]);

    let after = text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"parrot"}}}"#,
    ));
    assert!(
        after.contains("A parrot appeared"),
        "the tree was stale:\n{after}"
    );
}

/// The staleness check the resident write path relies on: a write from
/// outside the server, sitting between two writes the server itself does,
/// has to be picked up rather than overwritten. Silently ignoring it would
/// not just lose the CLI's node -- it would append the server's own next
/// event at a `seq` the CLI already claimed, corrupting the log for every
/// reader from then on.
#[test]
fn a_write_from_another_process_between_two_mcp_writes_is_picked_up() {
    let c = seeded("interleave");
    let mut s = hello(&c);

    let first = s.ask(
        r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"From MCP, before","why":"first"}}}"#,
    );
    assert_eq!(first["result"]["isError"], false, "{first}");

    c.ok(&[
        "add",
        "From the CLI, in between",
        "--why",
        "written while the server was up",
    ]);

    let second = s.ask(
        r#"{"jsonrpc":"2.0","id":31,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"From MCP, after","why":"second"}}}"#,
    );
    assert_eq!(second["result"]["isError"], false, "{second}");

    let mcp_open: Value = serde_json::from_str(&text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":32,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    )))
    .unwrap();
    let cli_open: Value = serde_json::from_str(&c.ok(&["open", "--json"])).unwrap();
    assert_eq!(
        mcp_open, cli_open,
        "the server's resident tree disagrees with a fresh fold of the same log"
    );

    let titles: Vec<&str> = mcp_open["fronts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert!(
        titles.contains(&"From MCP, before")
            && titles.contains(&"From the CLI, in between")
            && titles.contains(&"From MCP, after"),
        "one of the three writes is missing: {titles:?}"
    );

    // All three were added with no `--parent` of their own, so all three
    // should have landed under the same focus. If the CLI's write did not,
    // the resident tree treated it as attaching somewhere else instead of
    // picking it up where it was actually written.
    let find_by_title = |title: &str| {
        mcp_open["fronts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["title"] == title)
            .unwrap_or_else(|| panic!("{title} is not in the tree: {mcp_open}"))
            .clone()
    };
    let sibling = find_by_title("From MCP, before");
    let cli_node = find_by_title("From the CLI, in between");
    assert_eq!(
        cli_node["parent"], sibling["parent"],
        "the CLI's node did not land where it should: {cli_node}"
    );
}

/// `t192`'s own guarantee -- the resident tree never disagrees with a fresh
/// fold of its own log -- has to survive `d273`'s second half untouched.
/// `vivac_why`'s `project` argument reads a tree that is not the server's
/// own, through the local index rather than the resident `Project`, and
/// nothing about answering that foreign read may disturb the fold this
/// server actually holds.
#[test]
fn a_foreign_project_read_leaves_the_resident_tree_untouched() {
    let c = seeded("foreign-untouched");
    let foreign = Sandbox::new_seeded_in("foreign-untouched-other", c.global_home());
    foreign.ok(&[
        "push",
        "Foreign root",
        "--why",
        "lives in another tree entirely",
    ]);
    foreign.ok(&["stack"]);
    let foreign_name = foreign
        .0
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let mut s = hello(&c);

    let before = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Before the foreign read","why":"a"}}}"#,
    );
    assert_eq!(before["result"]["isError"], false, "{before}");

    let cross = s.ask(&format!(
        r#"{{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{{"name":"vivac_why","arguments":{{"id":"1","project":"{foreign_name}"}}}}}}"#
    ));
    assert_eq!(cross["result"]["isError"], false, "{cross}");
    assert!(text_of(&cross).contains("Foreign root"), "{cross}");

    let after = s.ask(
        r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"After the foreign read","why":"b"}}}"#,
    );
    assert_eq!(after["result"]["isError"], false, "{after}");

    let mcp_open: Value = serde_json::from_str(&text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":43,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    )))
    .unwrap();
    let cli_open: Value = serde_json::from_str(&c.ok(&["open", "--json"])).unwrap();
    assert_eq!(
        mcp_open, cli_open,
        "a foreign read disturbed the resident tree's fold"
    );

    let titles: Vec<&str> = mcp_open["fronts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    assert!(
        titles.contains(&"Before the foreign read") && titles.contains(&"After the foreign read"),
        "one of the two resident writes went missing around the foreign read: {titles:?}"
    );
}

/// Every tool is a command the CLI already has.
///
/// `INTEGRATION.md` §8 listed five that no command implements -- `ask`,
/// `answer`, `assume`, `verify`, `refute` -- and a function reachable from one
/// surface only leaves half the audience outside it, which the DX pillar
/// refuses by name. The tool is the command with `vivac_` in front of it, so
/// the two surfaces cannot drift apart without this going red.
#[test]
fn every_tool_is_a_command_the_cli_already_has() {
    let c = seeded("mirror");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":17,"method":"tools/list"}"#);
    for t in r["result"]["tools"].as_array().unwrap() {
        let name = t["name"].as_str().unwrap();
        let command = name
            .strip_prefix("vivac_")
            .unwrap_or_else(|| panic!("a tool not named after its command: {name}"));
        let (out, _) = c.run(&[command]);
        assert!(
            !out.contains("unknown command"),
            "{name} mirrors nothing: `vivac {command}` is not a command
{out}"
        );
    }
}

/// `abandon` and `restore` never reach `tools/list`. That is a security
/// veto, not a gap left for later: `abandon` discards a node and every
/// descendant it has, and doing that from a tool call would happen with
/// nobody watching a terminal. `restore` rewrites the stack and sits on the
/// same side of that line. If this test goes red because one of the two
/// got added to `TOOLS`, that is the veto being crossed, not closed.
#[test]
fn abandon_and_restore_are_never_in_the_tool_list() {
    let c = seeded("veto");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":18,"method":"tools/list"}"#);
    let names: Vec<&str> = r["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for word in ["vivac_abandon", "vivac_restore"] {
        assert!(!names.contains(&word), "{word} reached the tool list");
    }
}

/// `d436`: a pillar's title carries what it restricts, and vivac keeps no
/// menu of powers, so neither tool that writes a pillar offers one.
#[test]
fn the_add_and_push_schemas_offer_no_power() {
    let c = seeded("no-power-schema");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":23,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    for name in ["vivac_add", "vivac_push"] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{name} is in the tool list"));
        assert!(
            tool["inputSchema"]["properties"].get("power").is_none(),
            "{name} offers power: {tool}"
        );
    }
}

/// Every tool, called with every argument its own schema declares, one
/// value per declared type. An agent sends only what a schema lists, so a
/// call that reads anything else depends on an argument nobody can see
/// (`f452`); a debug build stops on that read, and the server dies here
/// instead of answering.
/// The five tools that only read, by name. Everything else writes.
const READS: [&str; 5] = [
    "vivac_brief",
    "vivac_find",
    "vivac_why",
    "vivac_open",
    "vivac_rules",
];

/// `f897`: none of the fifteen said what it does to the tree, so a client
/// deciding what to run unasked could not tell a read from a write except by
/// the name. MCP has fields for it, and here every answer is plain: five
/// tools only read, the other ten append to a log that never loses anything,
/// and none of them leaves the machine.
#[test]
fn every_tool_carries_a_title_and_says_what_it_does_to_the_tree() {
    let c = seeded("annotations");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":40,"method":"tools/list"}"#);
    for t in r["result"]["tools"].as_array().unwrap() {
        let name = t["name"].as_str().unwrap();
        let title = t["title"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} has no title"));
        assert!(!title.trim().is_empty(), "{name} has an empty title");
        let a = &t["annotations"];
        let read = READS.contains(&name);
        assert_eq!(a["readOnlyHint"], json!(read), "{name}: readOnlyHint");
        assert_eq!(
            a["destructiveHint"],
            json!(name == "vivac_agents"),
            "{name}: destructiveHint"
        );
        assert_eq!(a["openWorldHint"], json!(false), "{name}: openWorldHint");
        if !read {
            assert_eq!(a["idempotentHint"], json!(false), "{name}: idempotentHint");
        }
    }
}

/// What keeps `readOnlyHint` a fact rather than a claim: every tool that
/// declares it is called, with only what it requires, and the log comes out
/// the same bytes it went in.
#[test]
fn a_tool_that_says_it_only_reads_leaves_the_log_as_it_was() {
    let c = seeded("read-only-reads");
    let mut s = hello(&c);
    let open = s.ask(
        r#"{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    );
    let fronts: Value = serde_json::from_str(&text_of(&open)).unwrap();
    let alias = fronts["fronts"][0]["alias"].as_str().unwrap().to_string();
    let r = s.ask(r#"{"jsonrpc":"2.0","id":42,"method":"tools/list"}"#);
    let before = c.log();
    let mut called = 0;
    for (i, t) in r["result"]["tools"].as_array().unwrap().iter().enumerate() {
        if t["annotations"]["readOnlyHint"] != json!(true) {
            continue;
        }
        let name = t["name"].as_str().unwrap();
        let mut arguments = serde_json::Map::new();
        for required in t["inputSchema"]["required"].as_array().unwrap() {
            let required = required.as_str().unwrap();
            let value = match required {
                "id" => json!(alias),
                "query" => json!("release"),
                other => panic!("{name} requires {other}, which this test does not know"),
            };
            arguments.insert(required.to_string(), value);
        }
        let reply = s.ask(
            &json!({
                "jsonrpc": "2.0",
                "id": 300 + i as i64,
                "method": "tools/call",
                "params": { "name": name, "arguments": arguments },
            })
            .to_string(),
        );
        assert_ne!(
            reply["result"]["isError"],
            json!(true),
            "{name} failed, so it proves nothing about what it writes: {reply}"
        );
        called += 1;
    }
    assert_eq!(called, READS.len(), "every read was called");
    assert_eq!(
        c.log(),
        before,
        "a tool that says it only reads wrote to the log"
    );
}

#[test]
fn every_tool_answers_a_call_built_from_only_its_own_schema() {
    let c = seeded("schema-reads");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":30,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    for (i, t) in tools.iter().enumerate() {
        let name = t["name"].as_str().unwrap();
        let mut arguments = serde_json::Map::new();
        for (arg_name, property) in t["inputSchema"]["properties"].as_object().unwrap() {
            let value = match property["type"].as_str().unwrap() {
                "boolean" => json!(true),
                "array" => json!(["a value"]),
                _ => json!("a value"),
            };
            arguments.insert(arg_name.clone(), value);
        }
        let id = 200 + i as i64;
        let call = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments },
        })
        .to_string();
        s.notify(&call);
        let mut buf = String::new();
        s.output.read_line(&mut buf).unwrap();
        assert!(
            !buf.is_empty(),
            "{name} crashed the server instead of answering a call built from its own schema"
        );
        let reply: Value = serde_json::from_str(&buf)
            .unwrap_or_else(|e| panic!("{name} did not reply JSON-RPC: {e}\n{buf}"));
        assert_eq!(reply["id"], id, "{name} answered a different call: {reply}");
    }
}

/// `f438`/`d880`: MCP used to read arguments by name and ignore anything
/// else, so `vivac_add` with a `power` it does not declare created the node
/// anyway and answered `isError: false`. The mirror on the CLI side is
/// `tests/pillars_and_rules.rs`'s `power_is_an_unknown_flag_on_add_and_writes_nothing`;
/// the two doors now refuse the same argument the same way.
#[test]
fn power_is_an_unknown_argument_on_vivac_add_and_writes_nothing() {
    let c = seeded("mcp-power-unknown-add");
    let mut s = hello(&c);
    let before = c.log();
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Security","why":"arbiter","power":"veto"}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    let text = text_of(&r);
    assert_eq!(
        text,
        "vivac_add does not take power.\n\n  \
         It takes: title parent why type blocks pending ref governs arm arm_dir against root supersedes said"
    );
    assert_eq!(before, c.log(), "a refused vivac_add still wrote:\n{text}");
}

/// The refusal is not a write-only thing: a read tool answers an argument
/// its schema does not declare the same way a write tool does.
#[test]
fn an_unknown_argument_on_vivac_why_is_refused_the_same_way() {
    let c = seeded("mcp-power-unknown-why");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"vivac_why","arguments":{"id":"t2","power":"veto"}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert_eq!(
        text_of(&r),
        "vivac_why does not take power.\n\n  It takes: id project full only"
    );
}

/// The refusal only fires on what a schema does not list: a call built
/// from arguments a tool actually declares still goes through.
#[test]
fn a_call_with_only_arguments_its_schema_declares_still_works() {
    let c = seeded("mcp-known-args-add");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":52,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Security","why":"arbiter"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
}

/// `arm` and `arm_dir` are the pair an agent following `vivac_add`'s own
/// schema has to be able to send (`f452`).
#[test]
fn vivac_add_arms_a_rule_using_only_its_own_declared_schema() {
    let c = Sandbox::new_seeded("add-arm-schema");
    std::fs::create_dir(c.0.join("vivac")).unwrap();
    c.say("Never store a secret, said the person");
    let mut s = hello(&c);
    let call = json!({
        "jsonrpc": "2.0",
        "id": 31,
        "method": "tools/call",
        "params": {
            "name": "vivac_add",
            "arguments": {
                "title": "Never store a secret",
                "why": "guard",
                "type": "rule",
                "arm": ["cargo test"],
                "arm_dir": ".",
                "said": "Never store a secret, said the person"
            }
        }
    })
    .to_string();
    let r = s.ask(&call);
    assert_eq!(r["result"]["isError"], false, "{r}");
    let rules = s.ask(
        r#"{"jsonrpc":"2.0","id":32,"method":"tools/call","params":{"name":"vivac_rules","arguments":{}}}"#,
    );
    let data: Value = serde_json::from_str(&text_of(&rules)).unwrap();
    assert_eq!(data["rules"][0]["arms"][0]["dir"], ".", "{data}");
    assert_eq!(
        data["rules"][0]["arms"][0]["command"], "cargo test",
        "{data}"
    );
}

/// The redaction guard lives in the ops, not in either caller, so a write
/// through the MCP door refuses a home path exactly the way `vivac push`
/// already does (`tests/brief.rs`'s `the_guard_covers_the_new_operations`).
/// This is here to prove the door does not skip it.
#[test]
fn a_write_by_mcp_with_a_home_path_is_rejected_like_the_cli() {
    let c = seeded("guard");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":19,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Rotate","why":"see /home/someone/.config"}}}"#,
    );
    assert!(
        r["error"].is_null(),
        "it answered at the protocol level: {r}"
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("personal data"),
        "the guard did not name itself: {}",
        text_of(&r)
    );
}

/// A second sandbox with the same `.vivac/` a first one already has: same
/// actor (`init` draws one at random, so a second `init` would not agree),
/// and -- when the caller seeds a node into `c` before calling this -- the
/// same id for it, because `id::ulid()` is not reproducible either. Without
/// this, comparing what the CLI wrote against what MCP wrote would only ever
/// prove that two separate trees are two separate trees.
fn twin_of(c: &Sandbox, name: &str) -> Sandbox {
    let twin = Sandbox::new_empty(name);
    let vivac_dir = twin.0.join(".vivac");
    std::fs::create_dir_all(&vivac_dir).unwrap();
    for entry in std::fs::read_dir(c.0.join(".vivac")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), vivac_dir.join(entry.file_name())).unwrap();
    }
    twin
}

/// Every value a `node.created` or `vivac.created` event in this stream
/// introduced, with the placeholder each one collapses to -- `<node:0>` for
/// the first node this stream ever created, `<node:1>` for the second, and
/// the same scheme for `<vivac:_>`. `id::ulid()` draws on the machine's own
/// randomness, so the node or vivac an operation creates never gets the same
/// id twice, and something has to stand in for it. A single flat `<node>`
/// for every node would make two *different* nodes indistinguishable once
/// collapsed, so a `parent` naming the wrong one would compare equal to a
/// `parent` naming the right one -- numbering by order of first appearance
/// is what keeps them apart. A node copied in from a shared setup step does
/// show up, in the same position in both logs, so it takes the same number on
/// both sides and still compares equal -- while staying distinguishable from
/// every other node, which is the whole point.
fn fresh_ids(events: &[Value]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut nodes = 0u32;
    let mut vivacs = 0u32;
    for e in events {
        let payload = &e["payload"];
        match payload["type"].as_str() {
            Some("node.created") => {
                if let Some(node) = payload["node"].as_str() {
                    out.push((node.to_string(), format!("<node:{nodes}>")));
                    nodes += 1;
                }
            }
            Some("vivac.created") => {
                if let Some(vivac) = payload["vivac"].as_str() {
                    out.push((vivac.to_string(), format!("<vivac:{vivacs}>")));
                    vivacs += 1;
                }
            }
            _ => {}
        }
    }
    out
}

/// Walks a `Value` end to end, replacing every string equal to `from` with
/// `to`.
fn replace_value(v: &mut Value, from: &str, to: &str) {
    match v {
        Value::String(s) if s == from => *s = to.to_string(),
        Value::Array(items) => items.iter_mut().for_each(|e| replace_value(e, from, to)),
        Value::Object(fields) => fields.values_mut().for_each(|e| replace_value(e, from, to)),
        _ => {}
    }
}

/// A sandbox's events, ready to compare across the CLI path and the MCP
/// path: `id` and `ts` dropped, and every id `fresh_ids` found collapsed to
/// its placeholder.
fn tree_events(c: &Sandbox) -> Vec<Value> {
    let mut events: Vec<Value> = c
        .log()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for e in events.iter_mut() {
        let fields = e.as_object_mut().unwrap();
        fields.remove("id");
        fields.remove("ts");
    }
    for (from, to) in fresh_ids(&events) {
        for e in events.iter_mut() {
            replace_value(e, &from, &to);
        }
    }
    events
}

/// What makes the eight parity tests above worth trusting: `tree_events`
/// has to be able to tell two trees apart when they differ only in which
/// node a `parent` points at, or a `push` (or `add`, or `decide`) that
/// latched onto the wrong node would compare equal to one that latched onto
/// the right one, and none of the eight would ever notice. This is the one
/// test in the file that proves nothing about the product on its own; it
/// proves that the other eight are not proving nothing.
#[test]
fn a_wrong_parent_is_not_the_same_event_as_the_right_one() {
    // `twin_of` first, so the only thing left free to differ between the
    // two is the one field this test is about: same actor, same First and
    // Second branch. An actor drawn twice, independently, would make every
    // event differ for a reason that has nothing to do with `parent`.
    let right = Sandbox::new_seeded("parent-right");
    right.ok(&["push", "First branch", "--why", "first"]);
    right.ok(&["pop", "done"]);
    right.ok(&["push", "Second branch", "--why", "second"]);
    let wrong = twin_of(&right, "parent-wrong");

    right.ok(&["add", "A child", "--why", "hangs off the second branch"]);
    wrong.ok(&[
        "add",
        "A child",
        "--why",
        "hangs off the second branch",
        "--parent",
        "1",
    ]);

    assert_ne!(
        tree_events(&right),
        tree_events(&wrong),
        "tree_events cannot tell two different parents apart"
    );
}

/// The criterion `t118` is built to: the same operation, done by MCP and
/// done by the CLI on two identical trees, writes exactly the same events.
/// Eight tests, one per tool, attack the real risk -- that a second write
/// path quietly diverges from the first one.
#[test]
fn push_by_mcp_writes_the_same_events_as_push_by_the_cli() {
    let cli = Sandbox::new_seeded("push-cli");
    let via_mcp = twin_of(&cli, "push-mcp");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
        "--type",
        "task",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":20,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Ship the release apparatus","why":"the version was a hand edit","type":"task","ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

#[test]
fn pop_by_mcp_writes_the_same_events_as_pop_by_the_cli() {
    let cli = Sandbox::new_seeded("pop-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "pop-mcp");

    cli.ok(&["pop", "the release went out", "--next", "watch the metrics"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"vivac_pop","arguments":{"outcome":"the release went out","next":"watch the metrics"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

/// `f884`/`d885`: `vivac_pop`'s JSON tells a reader this apart from an
/// ordinary close -- `closed.still_standing` names it, the same shape
/// `closed.already` already uses for a focus that was not open.
#[test]
fn pop_by_mcp_on_an_active_decision_shows_it_did_not_close() {
    let c = Sandbox::new_seeded("pop-mcp-active-decision");
    c.ok(&[
        "push",
        "Use short-lived tokens",
        "--why",
        "the leak surface is smaller",
        "--type",
        "decision",
    ]);

    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":52,"method":"tools/call","params":{"name":"vivac_pop","arguments":{"outcome":"rolled out to every service"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let body: Value = serde_json::from_str(&text_of(&r)).unwrap();
    assert_eq!(body["closed"]["still_standing"], true, "{body}");
    assert_eq!(body["closed"]["already"], Value::Null, "{body}");
    assert!(
        body["text"]
            .as_str()
            .unwrap()
            .contains("off the stack, still standing; the outcome is kept as a note"),
        "{body}"
    );
}

/// `d776`: `done` closes a node that is not the focus, and without
/// `force`, the same way the CLI does.
#[test]
fn done_by_mcp_writes_the_same_events_as_done_by_the_cli() {
    let cli = Sandbox::new_seeded("done-cli");
    cli.ok(&["add", "A finding", "--why", "noticed in passing"]);
    let via_mcp = twin_of(&cli, "done-mcp");

    cli.ok(&["done", "1", "Record: it holds"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"vivac_done","arguments":{"id":"1","outcome":"Record: it holds"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

/// `d937`: the block a close adds when 25 changes have gone by with nobody
/// saying what comes next reaches an agent through `vivac_done` as well.
#[test]
fn done_by_mcp_carries_the_ask_for_the_next_step() {
    let c = Sandbox::new_seeded("done-mcp-asks");
    c.ok(&["save", "--next", "carry on"]);
    c.ok(&["add", "Keeper", "--why", "it holds the notes"]);
    c.ok(&["add", "Job", "--why", "it is needed"]);
    for n in 0..21 {
        c.ok(&["note", "1", &format!("note {n}")]);
    }
    c.ok(&["add", "Other job", "--why", "it is needed"]);

    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":60,"method":"tools/call","params":{"name":"vivac_done","arguments":{"id":"2","outcome":"finished"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let body: Value = serde_json::from_str(&text_of(&r)).unwrap();
    let text = body["text"].as_str().unwrap();
    assert!(
        text.contains(
            "  25 changes since v1, the last stop that said what came next.\n  \
             To leave the next step:  vivac_save  next"
        ),
        "{body}"
    );
    assert_eq!(body["asks_for_next"]["changes"], 25, "{body}");
}

/// `f177`/`d879`: `vivac_done` refuses a decision still in force the same
/// way the CLI does, with the same text, and writes nothing.
#[test]
fn done_by_mcp_refuses_an_active_decision() {
    let c = Sandbox::new_seeded("done-mcp-active-decision");
    c.ok(&[
        "decide",
        "Keys never live in the tree",
        "--reason",
        "a leaked log must not leak a secret",
        "--root",
    ]);
    let log_before = c.log();

    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"vivac_done","arguments":{"id":"1","outcome":"carried out"}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("d1 is a decision, and a decision stays in force once it is carried"),
        "{r}"
    );
    assert_eq!(c.log(), log_before, "the refusal wrote to the log");
}

#[test]
fn add_by_mcp_writes_the_same_events_as_add_by_the_cli() {
    let cli = Sandbox::new_seeded("add-cli");
    let via_mcp = twin_of(&cli, "add-mcp");
    cli.ok(&[
        "add",
        "Guard the commit messages",
        "--why",
        "a malformed one does not count",
        "--type",
        "finding",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Guard the commit messages","why":"a malformed one does not count","type":"finding","ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

#[test]
fn decide_by_mcp_writes_the_same_events_as_decide_by_the_cli() {
    let cli = Sandbox::new_seeded("decide-cli");
    let via_mcp = twin_of(&cli, "decide-mcp");
    cli.ok(&[
        "decide",
        "Rotate release keys",
        "--reason",
        "the old one is in three places",
        "--alternative",
        "keep the old one",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Rotate release keys","reason":"the old one is in three places","alternative":["keep the old one"],"ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

#[test]
fn note_by_mcp_writes_the_same_events_as_note_by_the_cli() {
    let cli = Sandbox::new_seeded("note-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "note-mcp");

    cli.ok(&["note", "the rollback plan is untested"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"vivac_note","arguments":{"note":"the rollback plan is untested"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

#[test]
fn park_by_mcp_writes_the_same_events_as_park_by_the_cli() {
    let cli = Sandbox::new_seeded("park-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "park-mcp");

    cli.ok(&["park", "waiting on the security review"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"vivac_park","arguments":{"reason":"waiting on the security review"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

/// `d899`: `until` is optional on `vivac_park`, and when given it lands in
/// the log the same way `park --until` does over the CLI.
#[test]
fn park_with_until_by_mcp_writes_the_same_events_as_the_cli() {
    let cli = Sandbox::new_seeded("park-until-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "park-until-mcp");

    cli.ok(&[
        "park",
        "waiting on the security review",
        "--until",
        "9999-12-31",
    ]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"vivac_park","arguments":{"reason":"waiting on the security review","until":"9999-12-31"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
    assert!(
        via_mcp.log().contains(r#""until":"9999-12-31""#),
        "{}",
        via_mcp.log()
    );
}

/// The same refusal `park --until` gives the CLI for a date already past,
/// surfaced as an MCP tool error rather than a crash.
#[test]
fn park_with_a_past_until_by_mcp_is_an_error_the_model_can_read() {
    let c = seeded("park-until-past-mcp");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"vivac_park","arguments":{"reason":"waiting","until":"2000-01-01"}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("has already passed"),
        "{}",
        text_of(&r)
    );
}

/// `until` is declared but never required: a park with no return date is
/// still the ordinary call.
#[test]
fn vivac_park_lists_until_as_an_optional_argument() {
    let c = seeded("park-until-schema");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let park_tool = tools
        .iter()
        .find(|t| t["name"] == "vivac_park")
        .expect("vivac_park is in the tool list");
    assert!(
        park_tool["inputSchema"]["properties"]["until"].is_object(),
        "{park_tool}"
    );
    let required: Vec<&str> = park_tool["inputSchema"]["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(!required.contains(&"until"), "{park_tool}");
}

#[test]
fn save_by_mcp_writes_the_same_events_as_save_by_the_cli() {
    let cli = Sandbox::new_seeded("save-cli");
    let via_mcp = twin_of(&cli, "save-mcp");
    cli.ok(&[
        "save",
        "before the migration",
        "--next",
        "run the reconcile",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"vivac_save","arguments":{"label":"before the migration","next":"run the reconcile"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

/// `t426`: the same criterion as the seven tests above, for `--against` on
/// `decide` and for the new `declare` tool.
#[test]
fn decide_against_by_mcp_writes_the_same_events_as_by_the_cli() {
    let cli = Sandbox::new_seeded("decide-against-cli");
    cli.norm_ok(&[
        "add",
        "Security",
        "--type",
        "pillar",
        "--why",
        "vetoes on the spot",
    ]);
    cli.norm_ok(&[
        "add",
        "Keep the write path local",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "guard",
    ]);
    let via_mcp = twin_of(&cli, "decide-against-mcp");

    cli.ok(&[
        "decide",
        "Keep it local",
        "--reason",
        "the pillar settles it",
        "--against",
        "r2: nothing on the write path calls the network",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Keep it local","reason":"the pillar settles it","against":["r2: nothing on the write path calls the network"]}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

#[test]
fn declare_by_mcp_writes_the_same_events_as_declare_by_the_cli() {
    let cli = Sandbox::new_seeded("declare-cli");
    cli.norm_ok(&[
        "add",
        "Security",
        "--type",
        "pillar",
        "--why",
        "vetoes on the spot",
    ]);
    cli.norm_ok(&[
        "add",
        "Keep the write path local",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "guard",
    ]);
    cli.ok(&["decide", "Keep it local", "--reason", "because"]);
    let via_mcp = twin_of(&cli, "declare-mcp");

    cli.ok(&[
        "declare",
        "3",
        "--against",
        "r2: nothing on the write path calls the network",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":28,"method":"tools/call","params":{"name":"vivac_declare","arguments":{"id":"d3","against":["r2: nothing on the write path calls the network"]}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

// ---------------------------------------------------------------------------
// `d550`: every write tool's reply carries `text`, byte for byte what the
// CLI prints for the same write, warnings and all.
// ---------------------------------------------------------------------------

/// The `text` field of a write tool's reply: `text_of` already unwraps the
/// JSON-RPC envelope down to the pretty-printed `Outcome`, so this only has
/// to parse that and read the one field this section is about.
fn mcp_write_text(reply: &Value) -> String {
    let payload: Value = serde_json::from_str(&text_of(reply))
        .unwrap_or_else(|e| panic!("mcp reply is not JSON: {e}\n{reply}"));
    payload["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text field in {payload}"))
        .to_string()
}

/// The whole payload a write tool's reply carries, `text` included: what
/// `--root` needs, since `left_stack` and `back_to` (`t533` §1.4) never reach
/// the CLI's own output -- `push` takes no `--json` -- and this door is the
/// only one they are ever seen through.
fn mcp_write_payload(reply: &Value) -> Value {
    serde_json::from_str(&text_of(reply))
        .unwrap_or_else(|e| panic!("mcp reply is not JSON: {e}\n{reply}"))
}

#[test]
fn push_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("push-text-cli");
    let via_mcp = twin_of(&cli, "push-text-mcp");
    let expected = cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
        "--type",
        "task",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":30,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Ship the release apparatus","why":"the version was a hand edit","type":"task","ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn pop_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("pop-text-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "pop-text-mcp");

    let expected = cli.ok(&["pop", "the release went out", "--next", "watch the metrics"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":31,"method":"tools/call","params":{"name":"vivac_pop","arguments":{"outcome":"the release went out","next":"watch the metrics"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn add_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("add-text-cli");
    let via_mcp = twin_of(&cli, "add-text-mcp");
    let expected = cli.ok(&[
        "add",
        "Guard the commit messages",
        "--why",
        "a malformed one does not count",
        "--type",
        "finding",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":32,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Guard the commit messages","why":"a malformed one does not count","type":"finding","ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn decide_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("decide-text-cli");
    let via_mcp = twin_of(&cli, "decide-text-mcp");
    let expected = cli.ok(&[
        "decide",
        "Rotate release keys",
        "--reason",
        "the old one is in three places",
        "--alternative",
        "keep the old one",
        "--ref",
        "R1",
        "--governs",
        "G1",
        "--blocks",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":33,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Rotate release keys","reason":"the old one is in three places","alternative":["keep the old one"],"ref":["R1"],"governs":["G1"],"blocks":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

// ---------------------------------------------------------------------------
// `t533` §1.6: `root` on `vivac_push`, `vivac_add` and `vivac_decide`.
// ---------------------------------------------------------------------------

/// `vivac_push` with `root: true` writes the same events the CLI's
/// `--root` does, and its payload carries `left_stack`/`back_to` -- the two
/// keys never reach `push`'s own output, since it takes no `--json`.
#[test]
fn push_root_by_mcp_writes_the_same_events_as_the_cli_and_carries_the_new_keys() {
    let cli = Sandbox::new_seeded("push-root-cli");
    cli.ok(&["push", "First goal", "--why", "it came first"]);
    let via_mcp = twin_of(&cli, "push-root-mcp");

    cli.ok(&["push", "The successor", "--why", "moving on", "--root"]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"The successor","why":"moving on","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));

    let payload = mcp_write_payload(&r);
    assert_eq!(payload["left_stack"], serde_json::json!(["g1"]));
    assert_eq!(payload["back_to"], "g1");
}

/// `vivac_add` and `vivac_decide` with `root: true` write the same events as
/// `--root` on the CLI.
#[test]
fn add_root_and_decide_root_by_mcp_write_the_same_events_as_the_cli() {
    let cli = Sandbox::new_seeded("add-decide-root-cli");
    cli.ok(&["push", "First goal", "--why", "it came first"]);
    let via_mcp = twin_of(&cli, "add-decide-root-mcp");

    cli.ok(&[
        "add",
        "A stray finding",
        "--why",
        "noticed in passing",
        "--root",
    ]);
    cli.ok(&[
        "decide",
        "Adopt the new approach",
        "--reason",
        "it settles the question",
        "--root",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"A stray finding","why":"noticed in passing","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Adopt the new approach","reason":"it settles the question","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));
}

/// `root` and `parent` together are refused over MCP with the same text as
/// on the CLI, on all three tools that take both (`d757` adds `vivac_push`
/// to the two `t533` already covered).
#[test]
fn root_with_parent_is_refused_by_mcp() {
    let c = seeded("root-parent-conflict-mcp");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":43,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"A stray finding","parent":"1","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("--root and --parent both say where it is born"),
        "{r}"
    );
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":44,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Adopt it","reason":"because","parent":"1","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("--root and --parent both say where it is born"),
        "{r}"
    );
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":45,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"A follow-up","why":"next","parent":"1","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r).contains("--root and --parent both say where it is born"),
        "{r}"
    );
}

/// `vivac_push` with `parent` set writes the same events as the CLI's
/// `--parent`, on a stack that shares nothing with the node named (`d757`).
#[test]
fn push_parent_by_mcp_writes_the_same_events_as_the_cli() {
    let cli = Sandbox::new_seeded("push-parent-cli");
    cli.ok(&["push", "Goal A", "--why", "first branch"]);
    cli.ok(&["push", "Task under A", "--why", "detail on A"]);
    cli.ok(&["push", "Goal B", "--why", "second branch", "--root"]);
    let via_mcp = twin_of(&cli, "push-parent-mcp");

    cli.ok(&[
        "push",
        "Continue A's task",
        "--why",
        "it continues t2",
        "--parent",
        "2",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":46,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Continue A's task","why":"it continues t2","parent":"2"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(tree_events(&cli), tree_events(&via_mcp));

    let payload = mcp_write_payload(&r);
    assert_eq!(payload["left_stack"], serde_json::json!(["g3"]));
    assert_eq!(payload["back_to"], "g3");
}

/// `vivac_push` with `parent` on a parked node: refused, and the node is
/// left parked (`d757`).
#[test]
fn push_parent_on_a_parked_node_is_refused_by_mcp() {
    let c = seeded("push-parent-parked-mcp");
    let mut s = hello(&c);
    s.ask(
        r#"{"jsonrpc":"2.0","id":47,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Goal A","why":"root of the branch"}}}"#,
    );
    s.ask(
        r#"{"jsonrpc":"2.0","id":48,"method":"tools/call","params":{"name":"vivac_park","arguments":{"id":"1","reason":"waiting on the review"}}}"#,
    );
    let before = c.log();

    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":49,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"A follow-up","why":"next","parent":"1"}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        text_of(&r)
            .contains("is parked. New work does not open under it until someone takes it back."),
        "{r}"
    );
    assert_eq!(before, c.log(), "a refused push wrote to the log");
}

#[test]
fn note_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("note-text-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "note-text-mcp");

    let expected = cli.ok(&["note", "the rollback plan is untested"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":34,"method":"tools/call","params":{"name":"vivac_note","arguments":{"note":"the rollback plan is untested"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn park_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("park-text-cli");
    cli.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    let via_mcp = twin_of(&cli, "park-text-mcp");

    let expected = cli.ok(&["park", "waiting on the security review"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":35,"method":"tools/call","params":{"name":"vivac_park","arguments":{"reason":"waiting on the security review"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn arm_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("arm-text-cli");
    cli.norm_ok(&[
        "add",
        "Keep the write path local",
        "--type",
        "rule",
        "--why",
        "guard",
    ]);
    let via_mcp = twin_of(&cli, "arm-text-mcp");

    let expected = cli.ok(&["arm", "1", "cargo test", "--dir", "."]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":36,"method":"tools/call","params":{"name":"vivac_arm","arguments":{"id":"r1","command":"cargo test","dir":"."}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn declare_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("declare-text-cli");
    cli.norm_ok(&[
        "add",
        "Security",
        "--type",
        "pillar",
        "--why",
        "vetoes on the spot",
    ]);
    cli.norm_ok(&[
        "add",
        "Keep the write path local",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "guard",
    ]);
    cli.ok(&["decide", "Keep it local", "--reason", "because"]);
    let via_mcp = twin_of(&cli, "declare-text-mcp");

    let expected = cli.ok(&[
        "declare",
        "3",
        "--against",
        "r2: nothing on the write path calls the network",
    ]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":37,"method":"tools/call","params":{"name":"vivac_declare","arguments":{"id":"d3","against":["r2: nothing on the write path calls the network"]}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

#[test]
fn save_text_is_byte_for_byte_the_cli_output() {
    let cli = Sandbox::new_seeded("save-text-cli");
    let via_mcp = twin_of(&cli, "save-text-mcp");
    let expected = cli.ok(&[
        "save",
        "before the migration",
        "--next",
        "run the reconcile",
    ]);

    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":38,"method":"tools/call","params":{"name":"vivac_save","arguments":{"label":"before the migration","next":"run the reconcile"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert_eq!(mcp_write_text(&r), expected);
}

// ---------------------------------------------------------------------------
// `f457`: three warnings an agent writing over MCP never saw, since only a
// terminal printed them.
// ---------------------------------------------------------------------------

/// `vivac_decide` with no `against`, on a tree where a rule already governs:
/// `text` carries both lines of the `d445` warning, with the alias of the
/// decision it just wrote.
#[test]
fn decide_with_no_against_on_a_governed_tree_warns_in_its_text() {
    let c = Sandbox::new_seeded("decide-no-against-text");
    c.norm_ok(&[
        "add",
        "Security",
        "--type",
        "pillar",
        "--why",
        "vetoes on the spot",
    ]);
    c.norm_ok(&[
        "add",
        "Keep the write path local",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "guard",
    ]);

    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":39,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Keep it local","reason":"because"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(
        text.contains("no --against: a pillar judged in silence reads the same as one skipped"),
        "{text}"
    );
    assert!(text.contains("vivac_declare on d3 adds one"), "{text}");
    assert!(!text.contains("vivac declare"), "{text}");
}

/// `d964`: what comes back over MCP names tools. The same write through the
/// CLI keeps naming the command.
#[test]
fn the_declare_hint_over_mcp_names_the_tool_and_the_cli_keeps_the_command() {
    let build = |name: &str| {
        let c = Sandbox::new_seeded(name);
        c.norm_ok(&[
            "add",
            "Security",
            "--type",
            "pillar",
            "--why",
            "vetoes on the spot",
        ]);
        c.norm_ok(&[
            "add",
            "Keep the write path local",
            "--parent",
            "1",
            "--type",
            "rule",
            "--why",
            "guard",
        ]);
        c
    };
    let via_mcp = build("declare-hint-tools");
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":39,"method":"tools/call","params":{"name":"vivac_decide","arguments":{"title":"Keep it local","reason":"because"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(text.contains("vivac_declare on d3 adds one"), "{text}");
    assert!(!text.contains("vivac declare"), "{text}");

    let via_cli = build("declare-hint-cli");
    let out = via_cli.ok(&["decide", "Keep it local", "--reason", "because"]);
    assert!(out.contains("vivac declare d3 adds one"), "{out}");
}

/// `d964`: the reminder after eight notes on a node with nothing under it
/// names tools over MCP, with no flag in it.
#[test]
fn eight_notes_over_mcp_say_it_in_tool_form() {
    let c = Sandbox::new_seeded("eight-notes-tools");
    c.ok(&["push", "A goal", "--why", "it is needed"]);
    let mut s = hello(&c);
    let mut text = String::new();
    for n in 0..8 {
        let r = s.ask(&format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"tools/call","params":{{"name":"vivac_note","arguments":{{"id":"g1","note":"note {n}"}}}}}}"#,
            100 + n
        ));
        assert_eq!(r["result"]["isError"], false, "{r}");
        text = mcp_write_text(&r);
    }
    assert!(
        text.contains("vivac_add  title, type: finding or task, parent:"),
        "{text}"
    );
    assert!(!text.contains("--parent"), "{text}");
}

/// `vivac_push` past four levels deep: `text` carries the depth advice, the
/// same one the CLI prints for a stack at the same depth.
#[test]
fn push_past_four_levels_carries_the_depth_advice_in_its_text() {
    let c = Sandbox::new_seeded("push-depth-text");
    c.ok(&["push", "Level 1", "--why", "root"]);
    c.ok(&["push", "Level 2", "--why", "deeper"]);
    c.ok(&["push", "Level 3", "--why", "deeper still"]);
    let via_mcp = twin_of(&c, "push-depth-text-cli-side");

    let expected = c.ok(&["push", "Level 4", "--why", "deeper yet"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Level 4","why":"deeper yet"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(text.contains("levels away from"), "{text}");
    assert_eq!(text, expected);
}

/// `vivac_push` with `parent` set, landing four levels deep by the stack it
/// rebuilds to: `text` carries no depth advice, since `--parent` (`d757`)
/// picked that depth on purpose (`d796`, `f758`), the same as the CLI's
/// `--parent`.
#[test]
fn push_parent_reaching_four_levels_carries_no_depth_advice_in_its_text() {
    let c = Sandbox::new_seeded("push-parent-depth-text");
    c.ok(&["push", "Goal A", "--why", "first branch"]);
    c.ok(&["push", "Task under A", "--why", "detail on A"]);
    c.ok(&["push", "Deep step", "--why", "third step"]);
    c.ok(&["push", "Goal B", "--why", "second branch", "--root"]);
    let via_mcp = twin_of(&c, "push-parent-depth-text-mcp");

    let expected = c.ok(&[
        "push",
        "Continue the deep step",
        "--why",
        "it continues t3",
        "--parent",
        "3",
    ]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Continue the deep step","why":"it continues t3","parent":"3"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(!text.contains("levels away from"), "{text}");
    assert_eq!(text, expected);
}

/// `vivac_save` with no `next`: `text` carries the `no --next` line the CLI
/// prints for the same call.
#[test]
fn save_with_no_next_carries_the_warning_in_its_text() {
    let c = Sandbox::new_seeded("save-no-next-text");
    let via_mcp = twin_of(&c, "save-no-next-text-mcp");

    let expected = c.ok(&["save", "before the migration"]);
    let mut s = hello(&via_mcp);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":41,"method":"tools/call","params":{"name":"vivac_save","arguments":{"label":"before the migration"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(text.contains("no --next"), "{text}");
    assert_eq!(text, expected);
}

/// `d598` over MCP: a server and a CLI writing at the same time never
/// share a number, and the server's tree still agrees with a fresh fold.
#[test]
fn a_cli_writer_and_the_server_writing_at_once_never_share_a_number() {
    let c = seeded("both-at-once");
    let mut s = hello(&c);
    let dir = c.0.clone();
    let home = c.global_home().to_path_buf();
    let cli = std::thread::spawn(move || {
        for i in 0..30 {
            let o = Command::new(BIN)
                .current_dir(&dir)
                .envs(common::isolation_at(&home))
                .env("TZ", "UTC")
                .args([
                    "add",
                    &format!("From the CLI {i}"),
                    "--root",
                    "--why",
                    "concurrent",
                ])
                .output()
                .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        }
    });
    // The server keeps writing for as long as the CLI does: thirty quick
    // writes finish before the second CLI process has even started, and a
    // race that never overlaps proves nothing.
    let mut i = 0;
    while i < 30 || (!cli.is_finished() && i < 5_000) {
        let r = s.ask(&format!(
            r#"{{"jsonrpc":"2.0","id":{},"method":"tools/call","params":{{"name":"vivac_add","arguments":{{"title":"From MCP {i}","why":"concurrent","root":true}}}}}}"#,
            100 + i
        ));
        assert_eq!(r["result"]["isError"], false, "{r}");
        i += 1;
    }
    cli.join().unwrap();

    let (out, code) = c.run(&["check"]);
    assert_eq!(code, 0, "{out}");
    let mcp_open: Value = serde_json::from_str(&text_of(&s.ask(
        r#"{"jsonrpc":"2.0","id":1000000,"method":"tools/call","params":{"name":"vivac_open","arguments":{}}}"#,
    )))
    .unwrap();
    let cli_open: Value = serde_json::from_str(&c.ok(&["open", "--json"])).unwrap();
    assert_eq!(
        mcp_open, cli_open,
        "the server's tree disagrees with a fresh fold"
    );
}

/// `d598` over MCP, without leaving it to a race: while another process
/// holds the tree's lock the server waits, gives up after five seconds,
/// and writes nothing.
#[test]
fn the_server_waits_for_a_held_lock_and_writes_nothing() {
    let c = seeded("server-held-lock");
    let mut s = hello(&c);
    let before = c.log();
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(c.0.join(".vivac").join("lock"))
        .unwrap();
    lock.lock().unwrap();
    let started = std::time::Instant::now();
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":300,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Blocked","why":"the lock is held","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(text_of(&r).contains("held this tree for 5 seconds"), "{r}");
    assert!(started.elapsed() >= std::time::Duration::from_secs(5));
    assert_eq!(
        c.log(),
        before,
        "the server wrote while another process held the lock"
    );
    lock.unlock().unwrap();
}

/// `f602`: `Project::write` releases the tree's lock once its own write is
/// done. A resident server that never let go would leave every writer after
/// it waiting five seconds and giving up, forever, for a lock nobody still
/// needed.
#[test]
fn the_server_releases_the_lock_once_its_write_is_done() {
    let c = seeded("server-releases-lock");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":301,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"Written over MCP","why":"the lock must be free after","root":true}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");

    // Exit code 5 is `Busy`: if the server still held the lock, this would
    // wait five seconds and fail with it. Success says it did not, without
    // timing a process spawn and a fold against a clock a loaded machine
    // cannot promise.
    let (out, code) = c.run(&[
        "add",
        "From outside",
        "--why",
        "the lock should be free",
        "--root",
    ]);
    assert_eq!(code, 0, "{out}");
}

/// `d738`, test (c): the MCP `vivac_brief` tool stays out, the same as a
/// person running `vivac brief` (`tests/brief.rs`'s own
/// `the_capture_seams_block_is_hook_only`) -- the block is for the hook
/// alone.
#[test]
fn vivac_brief_over_mcp_carries_no_capture_seams_block() {
    let c = seeded("mcp-brief-no-seams");
    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":40,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
    );
    let t = text_of(&r);
    assert!(
        !t.contains("WRITE AT THESE SEAMS"),
        "the MCP brief tool was told when to write:\n{t}"
    );
}

/// `d738`, `d757`, test (e): every MCP tool name the hook's capture-seams
/// block names is a real one, still reachable through `tools/list` --
/// `vivac_find`, named by the block's own look-first line, included.
#[test]
fn every_capture_seam_mcp_tool_is_in_the_tool_list() {
    let c = seeded("capture-seams-mcp-tools");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":41,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for named in [
        "vivac_find",
        "vivac_push",
        "vivac_decide",
        "vivac_add",
        "vivac_done",
        "vivac_park",
        "vivac_pop",
    ] {
        assert!(
            names.contains(&named),
            "{named} is named in the capture-seams block but not in tools/list: {names:?}"
        );
    }
}

/// `d916`: a project that keeps what it knows to itself is skipped by
/// `vivac_find` with `everywhere` and refused by `vivac_why` with `project`,
/// the same two doors the CLI closes -- and `share` itself is no tool, so an
/// agent cannot reopen what a person closed.
#[test]
fn a_closed_project_is_neither_searched_nor_opened_from_another_over_mcp() {
    let a = seeded("mcp-share-a");
    let b = Sandbox::new_seeded_in("mcp-share-b", a.global_home());
    b.ok(&[
        "push",
        "Guard the quokka habitat",
        "--why",
        "nobody else looks after it",
    ]);
    b.ok(&["stack"]);
    a.ok(&["stack"]);
    let name_b = b.0.file_name().unwrap().to_string_lossy().into_owned();

    let mut open = hello(&a);
    let r = open.ask(
        r#"{"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"quokka","everywhere":true}}}"#,
    );
    assert!(text_of(&r).contains("quokka"), "setup: {r}");

    b.ok(&["share", "off"]);

    let mut s = hello(&a);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"vivac_find","arguments":{"query":"quokka","everywhere":true}}}"#,
    );
    let t = text_of(&r);
    assert!(!t.contains("quokka"), "{t}");
    let v: Value = serde_json::from_str(&t).expect("the payload is not JSON");
    assert_eq!(v, json!([]), "{t}");

    let r = s.ask(&format!(
        r#"{{"jsonrpc":"2.0","id":52,"method":"tools/call","params":{{"name":"vivac_why","arguments":{{"id":"1","project":"{name_b}"}}}}}}"#
    ));
    assert_eq!(r["result"]["isError"], true, "{r}");
    let t = text_of(&r);
    assert!(
        t.contains(&format!(
            "{name_b} keeps what it knows to itself: other projects cannot read it."
        )),
        "{t}"
    );
    assert!(!t.contains("quokka"), "{t}");

    let r = s.ask(r#"{"jsonrpc":"2.0","id":53,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    assert!(
        tools
            .iter()
            .all(|t| !t["name"].as_str().unwrap().contains("share")),
        "{tools:?}"
    );
}

/// `d916`: the description of `everywhere` says the search leaves out what
/// a project keeps to itself, and asks the agent to say where anything it
/// uses came from.
#[test]
fn the_everywhere_description_names_the_projects_that_keep_to_themselves() {
    let c = seeded("mcp-share-desc");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":54,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let find = tools.iter().find(|t| t["name"] == "vivac_find").unwrap();
    assert_eq!(
        find["inputSchema"]["properties"]["everywhere"]["description"],
        "Search other projects except private ones; name/show the source before applying its information."
    );
}

/// `d936`: a bare `vivac_save` writes its own label, and its answer carries
/// what the stop found unfinished, the same lines the CLI prints.
#[test]
fn save_writes_its_label_and_reports_what_is_left() {
    let c = Sandbox::new_empty("save-unfinished");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&c.0)
            .args(args)
            .output()
            .expect("git is not on PATH");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "t@example.invalid"]);
    git(&["config", "user.name", "t"]);
    std::fs::write(c.0.join("f.txt"), "start\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "init"]);
    c.ok(&["init", "--yes"]);
    c.ok(&["push", "Ship it", "--why", "it is needed"]);
    std::fs::write(c.0.join("loose.txt"), "x\n").unwrap();

    let mut s = hello(&c);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":60,"method":"tools/call","params":{"name":"vivac_save","arguments":{}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    let text = mcp_write_text(&r);
    assert!(text.contains("1 new (g1)"), "{text}");
    assert!(
        text.lines().any(|l| l == "        1 file not committed"),
        "{text}"
    );
    // The lock is not left behind: the CLI can write right after.
    c.ok(&["note", "1", "after the stop"]);
}

/// `d936`: the tool says what the label does when left out and what the
/// answer adds.
#[test]
fn the_save_tool_says_what_its_label_and_answer_hold() {
    let c = seeded("mcp-save-desc");
    let mut s = hello(&c);
    let r = s.ask(r#"{"jsonrpc":"2.0","id":61,"method":"tools/list"}"#);
    let tools = r["result"]["tools"].as_array().unwrap().clone();
    let save = tools.iter().find(|t| t["name"] == "vivac_save").unwrap();
    assert_eq!(
        save["inputSchema"]["properties"]["label"]["description"],
        "Optional label; generated from work opened/closed since the last manual stop."
    );
    assert!(
        save["description"]
            .as_str()
            .unwrap()
            .contains("Reports uncommitted, unpushed and unclaimed changes."),
        "{save}"
    );
}

fn custody(s: &mut Server, arguments: Value) -> Value {
    let reply = s.ask(&json!({"jsonrpc":"2.0","id":91,"method":"tools/call","params":{"name":"vivac_agents","arguments":arguments}}).to_string());
    assert_ne!(reply["result"]["isError"], true, "{reply}");
    serde_json::from_str(&text_of(&reply)).unwrap()
}

fn custody_definition() -> Value {
    json!({"schema_version":1,"name":"scout","contract":{"purpose":"Inspect the scoped change.","duties":["Return evidence."],"limits":["Do not publish."],"acceptance":["Cite source lines."]},"assignments":[{"harness":"claude-code","name":"scout","model":"sonnet","effort":"high"},{"harness":"codex","name":"scout","model":"inherit","effort":"high"}]})
}

#[test]
fn agent_custody_runs_without_definition_files_or_shell_calls() {
    let c = seeded("custody-wire");
    let path = ".claude/agents/scout.md";
    std::fs::create_dir_all(c.0.join(".claude/agents")).unwrap();
    std::fs::write(c.0.join(path), "---\nname: scout\ndescription: Inspect changes\nmodel: sonnet\neffort: high\n---\nPrivate native prompt.\n").unwrap();
    let mut s = hello(&c);
    let scan = custody(&mut s, json!({"operation":"scan"}));
    let digest = scan["result"]["unmanaged"][0]["digest"].clone();
    let added = custody(
        &mut s,
        json!({"operation":"add","definition":custody_definition(),"why":"Preserve the reviewed contract","against":[]}),
    );
    assert_eq!(added["exit_code"], 0, "{added}");
    let agent = added["result"]["agent"].clone();
    let adopted = custody(
        &mut s,
        json!({"operation":"adopt","agent":agent,"harness":"claude-code","path":path,"digest":digest,"why":"Adopt the inspected destination"}),
    );
    assert_eq!(adopted["exit_code"], 0);
    assert_eq!(
        custody(
            &mut s,
            json!({"operation":"bind","agent":agent,"harness":"codex","path":".codex/agents/scout.toml"})
        )["exit_code"],
        0
    );
    let before = c.log();
    assert_eq!(
        custody(&mut s, json!({"operation":"sync","agent":agent}))["exit_code"],
        1
    );
    assert_eq!(before, c.log());
    assert_eq!(
        custody(&mut s, json!({"operation":"sync","agent":agent,"yes":true}))["exit_code"],
        0
    );
    let native = std::fs::read(c.0.join(path)).unwrap();
    let mut definition = custody_definition();
    definition["assignments"][1]["model"] = json!("chosen-model");
    assert_eq!(
        custody(
            &mut s,
            json!({"operation":"set","agent":agent,"definition":definition,"why":"Change only the Codex assignment"})
        )["exit_code"],
        0
    );
    assert_eq!(
        custody(&mut s, json!({"operation":"sync","agent":agent,"yes":true}))["exit_code"],
        0
    );
    assert_eq!(native, std::fs::read(c.0.join(path)).unwrap());
    std::fs::write(
        c.0.join(path),
        String::from_utf8(native).unwrap() + "\nManual change.\n",
    )
    .unwrap();
    let manual = std::fs::read(c.0.join(path)).unwrap();
    assert_ne!(
        custody(&mut s, json!({"operation":"sync","agent":agent,"yes":true}))["exit_code"],
        0
    );
    assert_eq!(manual, std::fs::read(c.0.join(path)).unwrap());

    let shown = custody(&mut s, json!({"operation":"show","agent":agent}));
    assert_eq!(
        custody(
            &mut s,
            json!({"operation":"observe","agent":agent,"harness":"codex","path":".codex/agents/scout.toml","revision":shown["result"]["revision"],"model":"chosen-model","effort":"high","evidence":"The harness reported this assignment."})
        )["exit_code"],
        0
    );
    let scan = custody(&mut s, json!({"operation":"scan"}));
    assert!(scan["result"]["unmanaged"].as_array().unwrap().is_empty());
    assert!(!c.log().contains("Private native prompt"));
    let cli: Value =
        serde_json::from_str(&c.run(&["agents", "status", agent.as_str().unwrap()]).0).unwrap();
    assert_eq!(
        custody(&mut s, json!({"operation":"status","agent":agent}))["result"],
        cli
    );
    assert_eq!(
        custody(
            &mut s,
            json!({"operation":"retire","agent":agent,"why":"Retire the pilot contract"})
        )["exit_code"],
        0
    );
    assert_eq!(
        custody(
            &mut s,
            json!({"operation":"detach","agent":agent,"harness":"claude-code","path":path})
        )["exit_code"],
        0
    );
    assert_eq!(manual, std::fs::read(c.0.join(path)).unwrap());
}

#[test]
fn agent_custody_schema_and_rejections_are_strict() {
    let c = seeded("custody-schema");
    let mut s = hello(&c);
    let list = s.ask(r#"{"jsonrpc":"2.0","id":92,"method":"tools/list"}"#);
    let tool = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "vivac_agents")
        .unwrap();
    assert_eq!(
        tool["annotations"],
        json!({"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":false})
    );
    assert_eq!(
        tool["inputSchema"]["properties"]["definition"]["additionalProperties"],
        false
    );
    let before = c.log();
    let mut invalid = custody_definition();
    invalid["contract"]["prompt"] = json!("forbidden");
    for arguments in [
        json!({"operation":"add","definition":invalid,"why":"Review"}),
        json!({"operation":"add","definition":"file.json","why":"Review"}),
        json!({"operation":"scan","yes":true}),
        json!({"operation":"scan","harness":3}),
        json!({"operation":"scan","harness":null}),
        json!({"operation":"scan","yes":false}),
        json!({"operation":"scan","against":[]}),
        json!({"operation":"unknown"}),
    ] {
        let reply=s.ask(&json!({"jsonrpc":"2.0","id":93,"method":"tools/call","params":{"name":"vivac_agents","arguments":arguments}}).to_string());
        let text = text_of(&reply);
        let refusal = serde_json::from_str::<Value>(&text).ok();
        assert!(
            reply["result"]["isError"] == true
                || refusal.is_some_and(|v| v["exit_code"].as_i64().unwrap() > 1),
            "{reply}"
        );
    }
    assert_eq!(before, c.log());
}

#[test]
fn agent_custody_withholds_secrets_and_newer_config_values() {
    let c = seeded("custody-withheld");
    let mut s = hello(&c);
    let secret = format!("ghp_{}", "a".repeat(30));
    let mut definition = custody_definition();
    definition["contract"]["purpose"] = json!(secret);
    let before = c.log();
    let refused = custody(
        &mut s,
        json!({"operation":"add","definition":definition,"why":"Reviewed contract"}),
    );
    assert_ne!(refused["exit_code"], 0);
    assert!(!refused.to_string().contains(&secret));
    assert_eq!(before, c.log());
    let path = c.0.join(".vivac/config");
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    config["version"] = json!(secret);
    std::fs::write(&path, config.to_string()).unwrap();
    let refused = custody(&mut s, json!({"operation":"scan"}));
    assert_ne!(refused["exit_code"], 0);
    assert!(!refused.to_string().contains(&secret));
    assert!(refused.to_string().contains("withheld"));
    assert_eq!(before, c.log());
}

#[test]
fn reconcile_and_native_import_share_the_cli_coordinator_over_mcp() {
    let c = seeded("custody-reconcile-wire");
    let path = ".claude/agents/native.md";
    std::fs::create_dir_all(c.0.join(".claude/agents")).unwrap();
    std::fs::write(c.0.join(path), "---\nname: native\ndescription: Return scoped evidence.\nmodel: sonnet\n---\nKeep every instruction intact.\n").unwrap();
    let mut s = hello(&c);
    let before = c.log();
    let preview = custody(&mut s, json!({"operation":"reconcile"}));
    assert_eq!(preview["exit_code"], 1);
    assert_eq!(before, c.log());
    let enabled = custody(
        &mut s,
        json!({"operation":"reconcile","mode":"automatic","yes":true,"why":"Authorize continuous native custody"}),
    );
    assert_eq!(enabled["exit_code"], 0, "{enabled}");
    assert_eq!(enabled["result"]["policy"]["mode"], "automatic");
    assert_eq!(enabled["result"]["imported"].as_array().unwrap().len(), 1);
    assert!(!c.log().contains("Keep every instruction intact."));
    let cli: Value = serde_json::from_str(&c.run(&["agents", "reconcile"]).0).unwrap();
    assert_eq!(
        custody(&mut s, json!({"operation":"reconcile"}))["result"],
        cli
    );
    let agent = enabled["result"]["imported"][0]["agent"].clone();
    let imported = custody(
        &mut s,
        json!({"operation":"import","agent":agent,"harness":"claude-code","path":path,"why":"Confirm the pinned source","yes":true}),
    );
    assert_eq!(imported["exit_code"], 0, "{imported}");
    assert_eq!(imported["result"]["unchanged"], true);
    let log = c.log();
    for invalid in [
        json!({"operation":"reconcile","mode":"automatic","yes":true,"harness":"codex","why":"Scope"}),
        json!({"operation":"reconcile","mode":"automatic","why":"Scope"}),
        json!({"operation":"reconcile","yes":true,"dry_run":true}),
        json!({"operation":"import","harness":"claude-code","path":path,"yes":true,"dry_run":false,"why":"Scope"}),
    ] {
        assert_eq!(custody(&mut s, invalid)["exit_code"], 2);
    }
    assert_eq!(log, c.log());
}

#[test]
fn agent_review_schema_exposes_shared_plans_without_more_tools() {
    let c = seeded("custody-review-schema");
    let mut s = hello(&c);
    let list = s.ask(r#"{"jsonrpc":"2.0","id":94,"method":"tools/list"}"#);
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 18);
    assert!(tools.iter().any(|tool| tool["name"] == "vivac_artifacts"));
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "vivac_agents")
        .unwrap();
    let schema = &tool["inputSchema"];
    for operation in ["inventory", "plan", "apply", "compare", "assist"] {
        assert!(schema["properties"]["operation"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!(operation)));
    }
    let choices = schema["properties"]["selection"]["oneOf"]
        .as_array()
        .unwrap();
    assert_eq!(choices.len(), 3);
    for choice in choices {
        assert_eq!(choice["additionalProperties"], false);
    }
    assert_eq!(schema["properties"]["plan_digest"]["type"], "string");
    let before = c.log();
    let inventory = custody(&mut s, json!({"operation":"inventory"}));
    assert_eq!(inventory["exit_code"], 0, "{inventory}");
    let cli: Value = serde_json::from_str(&c.run(&["agents", "inventory", "--json"]).0).unwrap();
    assert_eq!(inventory["result"], cli);
    for arguments in [
        json!({"operation":"plan","selection":"file.json"}),
        json!({"operation":"plan","selection":{"why":"Review","items":[],"unknown":true}}),
        json!({"operation":"apply","selection":{"why":"Review","items":[]},"plan_digest":"stale"}),
        json!({"operation":"compare","selection":{"references":[],"unknown":true}}),
        json!({"operation":"inventory","selection":{"references":[]}}),
        json!({"operation":"assist","selection":{"references":[],"harnesses":["codex"]},"yes":true}),
    ] {
        let refusal = custody(&mut s, arguments);
        assert!(refusal["exit_code"].as_i64().unwrap() > 1, "{refusal}");
    }
    assert_eq!(before, c.log());
}

#[test]
fn agent_inventory_uses_the_sandbox_model_catalog_for_mcp_and_cli() {
    let c = seeded("custody-isolated-catalog");
    let mut server = hello(&c);
    for cached in [false, true] {
        if cached {
            std::fs::create_dir_all(c.0.join(".codex")).unwrap();
            std::fs::write(
                c.0.join(".codex/models_cache.json"),
                json!({"models":[{"slug":"isolated-test-model","visibility":"list","supported_reasoning_levels":[{"effort":"high"}]}]}).to_string(),
            )
            .unwrap();
        }
        let (text, code) = c.run(&["agents", "inventory", "--json"]);
        assert_eq!(code, 0, "{text}");
        let cli: Value = serde_json::from_str(&text).unwrap();
        let inventory = custody(&mut server, json!({"operation":"inventory"}));
        assert_eq!(inventory["exit_code"], 0, "{inventory}");
        assert_eq!(inventory["result"], cli);
        for result in [&cli, &inventory["result"]] {
            let codex = result["harnesses"]
                .as_array()
                .unwrap()
                .iter()
                .find(|harness| harness["harness"] == "codex")
                .unwrap();
            let catalog = &codex["model_catalog"];
            if cached {
                let models = catalog["models"].as_array().unwrap();
                assert_eq!(models.len(), 1, "{catalog}");
                assert_eq!(models[0]["id"], "isolated-test-model");
                assert_eq!(models[0]["efforts"], json!(["high"]));
                assert!(codex["models"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("isolated-test-model")));
            } else {
                assert_eq!(catalog["status"], "unavailable", "{catalog}");
                assert_eq!(catalog["models"], json!([]), "{catalog}");
            }
        }
    }
}

fn custody_selection(c: &Sandbox, server: &mut Server) -> Value {
    let source = ".claude/agents/reviewer.md";
    std::fs::create_dir_all(c.0.join(".claude/agents")).unwrap();
    std::fs::write(c.0.join(source), "---\nname: reviewer\ndescription: Review scoped changes.\nmodel: sonnet\neffort: high\n---\nInspect the complete requested scope.\n```text\nPreserve literal examples.\n```\n").unwrap();
    assert_eq!(c.run(&["setup", "codex", "--yes"]).1, 0);
    let inventory = custody(server, json!({"operation":"inventory"}));
    assert_eq!(inventory["exit_code"], 0, "{inventory}");
    let source = &inventory["result"]["unmanaged"][0];
    json!({"why":"Transfer the reviewed native contract", "items":[{
        "agent":null,
        "source":{"harness":source["harness"],"path":source["path"],"digest":source["digest"]},
        "destinations":[{"assignment":{"harness":"codex","name":"reviewer","model":"inherit","effort":"high","settings":{"sandbox_mode":"read-only"}},"path":".codex/agents/reviewer.toml","digest":null}]
    }]})
}

#[test]
fn agent_review_mcp_and_cli_share_comparison_plan_and_safe_application() {
    let c = seeded("custody-review-transfer");
    let mut server = hello(&c);
    let selection = custody_selection(&c, &mut server);
    let before = c.log();
    let references = json!({"references":[selection["items"][0]["source"]]});
    let comparison = custody(
        &mut server,
        json!({"operation":"compare","selection":references}),
    );
    assert_eq!(comparison["exit_code"], 0, "{comparison}");
    let cli: Value = serde_json::from_str(
        &c.run(&["agents", "compare", "--selection", &references.to_string()])
            .0,
    )
    .unwrap();
    assert_eq!(comparison["result"], cli);
    let plan = custody(
        &mut server,
        json!({"operation":"plan","selection":selection}),
    );
    assert_eq!(plan["exit_code"], 0, "{plan}");
    let cli: Value = serde_json::from_str(
        &c.run(&["agents", "plan", "--selection", &selection.to_string()])
            .0,
    )
    .unwrap();
    assert_eq!(plan["result"], cli);
    assert_eq!(before, c.log());
    let applied = custody(
        &mut server,
        json!({"operation":"apply","selection":selection,"plan_digest":plan["result"]["plan_digest"],"yes":true}),
    );
    assert_eq!(applied["exit_code"], 0, "{applied}");
    let native = std::fs::read_to_string(c.0.join(".codex/agents/reviewer.toml")).unwrap();
    let document: toml::Table = toml::from_str(&native).unwrap();
    assert_eq!(
        document["developer_instructions"].as_str(),
        Some("Inspect the complete requested scope.\n```text\nPreserve literal examples.\n```\n")
    );
    assert!(!c.log().contains("Inspect the complete requested scope."));
    assert!(!c.log().contains("Preserve literal examples."));
}

#[test]
fn agent_assistance_reads_context_then_applies_the_sessions_explicit_proposal() {
    let c = seeded("custody-assistance");
    let mut server = hello(&c);
    let mut selection = custody_selection(&c, &mut server);
    let request = json!({"references":[selection["items"][0]["source"]],"harnesses":["codex"]});
    let before = c.log();
    let context = custody(
        &mut server,
        json!({"operation":"assist","selection":request}),
    );
    assert_eq!(context["exit_code"], 0, "{context}");
    assert_eq!(context["result"]["applied"], false);
    assert_eq!(context["result"]["proposer"], "session-model");
    assert_eq!(context["result"]["runtime_verified"], false);
    assert_eq!(
        context["result"]["sources"][0]["metadata"]["model"],
        "sonnet"
    );
    assert!(context["result"]["sources"][0]["body"]
        .as_str()
        .unwrap()
        .contains("Preserve literal examples."));
    let (output, code) = c.run(&["agents", "assist", "--selection", &request.to_string()]);
    assert_eq!(code, 0, "{output}");
    let cli: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(cli["sources"], context["result"]["sources"]);
    assert_eq!(cli["harnesses"][0]["harness"], "codex");
    assert_eq!(before, c.log());
    assert!(!c.0.join(".codex/agents/reviewer.toml").exists());

    // The session authors the proposal; the binary never chooses a model.
    selection["why"] = json!(
        "Use the explicitly chosen model with high effort and read-only access for scoped review."
    );
    selection["items"][0]["destinations"][0]["assignment"]["model"] = json!("review-model");
    let plan = custody(
        &mut server,
        json!({"operation":"plan","selection":selection}),
    );
    assert_eq!(plan["exit_code"], 0, "{plan}");
    assert_eq!(before, c.log());
    let applied = custody(
        &mut server,
        json!({"operation":"apply","selection":selection,
        "plan_digest":plan["result"]["plan_digest"],"yes":true}),
    );
    assert_eq!(applied["exit_code"], 0, "{applied}");
    let native = std::fs::read_to_string(c.0.join(".codex/agents/reviewer.toml")).unwrap();
    let document: toml::Table = toml::from_str(&native).unwrap();
    assert_eq!(document["model"].as_str(), Some("review-model"));
    assert_eq!(document["model_reasoning_effort"].as_str(), Some("high"));
    assert_eq!(document["sandbox_mode"].as_str(), Some("read-only"));
    assert!(c.log().contains("Use the explicitly chosen model"));
    assert!(!c.log().contains("Preserve literal examples."));
}

#[test]
fn agent_review_mcp_refuses_stale_targets_without_any_event_or_overwrite() {
    let c = seeded("custody-review-stale");
    let mut server = hello(&c);
    let selection = custody_selection(&c, &mut server);
    let plan = custody(
        &mut server,
        json!({"operation":"plan","selection":selection}),
    );
    assert_eq!(plan["exit_code"], 0, "{plan}");
    let target = c.0.join(".codex/agents/reviewer.toml");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "Changed after the reviewed plan.\n").unwrap();
    let before = c.log();
    let refused = custody(
        &mut server,
        json!({"operation":"apply","selection":selection,"plan_digest":plan["result"]["plan_digest"],"yes":true}),
    );
    assert_eq!(refused["exit_code"], 1, "{refused}");
    assert_eq!(before, c.log());
    assert_eq!(
        std::fs::read_to_string(target).unwrap(),
        "Changed after the reviewed plan.\n"
    );
}

#[test]
fn outside_a_tree_the_server_starts_and_offers_no_tools() {
    let c = Sandbox::new_empty("mcp-no-tree");
    let mut child = Command::new(BIN)
        .current_dir(&c.0)
        .envs(c.isolation())
        .env("TZ", "UTC")
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    fn ask(input: &mut ChildStdin, output: &mut BufReader<ChildStdout>, line: &str) -> Value {
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
        let mut buf = String::new();
        output.read_line(&mut buf).unwrap();
        serde_json::from_str(&buf).unwrap_or_else(|e| {
            panic!(
                "not JSON-RPC: {e}
{buf}"
            )
        })
    }
    let init = ask(&mut input, &mut output, HELLO);
    assert_eq!(init["result"]["serverInfo"]["name"], "vivac");
    assert_eq!(
        init["result"]["instructions"],
        "There is no vivac tree in this folder or above it, so this server has no tools here."
    );
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    let list = ask(
        &mut input,
        &mut output,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    );
    assert_eq!(list["result"]["tools"], json!([]));
    let call = ask(
        &mut input,
        &mut output,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"vivac_brief","arguments":{}}}"#,
    );
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(
        text_of(&call),
        "No vivac tree here or further up: this folder has no vivac tools."
    );
    drop(input);
    let status = child.wait().unwrap();
    assert!(status.success());
}

/// `push` hands over the norms of the branch it moves into, and the JSON
/// carries them as `norms`, which is left out when there are none.
#[test]
fn vivac_push_returns_norms_in_json() {
    let c = Sandbox::new_seeded("push-norms-json");
    c.ok(&["push", "Root goal", "--why", "seed"]);
    c.ok(&["push", "Branch A", "--why", "first"]);
    c.ok(&["focus", "g1"]);
    c.ok(&["push", "Branch B", "--why", "second"]);
    c.ok(&["focus", "t2"]);
    c.norm_ok(&[
        "add",
        "Norm of branch B",
        "--parent",
        "t3",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    let mut s = hello(&c);
    let plain = s.ask(
        r#"{"jsonrpc":"2.0","id":50,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Same branch","why":"nothing new"}}}"#,
    );
    assert!(mcp_write_payload(&plain).get("norms").is_none(), "{plain}");
    let into_b = s.ask(
        r#"{"jsonrpc":"2.0","id":51,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"Into B","why":"the other branch","parent":"t3"}}}"#,
    );
    assert_eq!(into_b["result"]["isError"], false, "{into_b}");
    let payload = mcp_write_payload(&into_b);
    assert_eq!(
        payload["norms"],
        serde_json::json!([{"alias": "c4", "title": "«Norm of branch B»"}]),
        "{payload}"
    );
    assert!(
        payload["text"]
            .as_str()
            .unwrap()
            .contains("norms of this work:"),
        "{payload}"
    );
}
