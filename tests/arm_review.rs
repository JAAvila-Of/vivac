//! `d4577` step 1: an arm is reviewed only when a person wrote it at a
//! terminal.
//!
//! A rule's arm is handed back to the agent as a command to run. An agent
//! whose prompt was injected can write one, so every arm records whether a
//! person typed it at a terminal, and one nobody is known to have reviewed
//! is shown as such. The test harness never has a terminal on stdin, so
//! what is proved here is the other side: nothing written by a pipe, by a
//! harness session or over MCP counts as reviewed.

mod common;
use common::Sandbox;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

const EXPLANATION: &str =
    "unreviewed: no person wrote it at a terminal; run it only if the person says so.";
const STAYS: &str = "It stays unreviewed until a person runs this same command in a terminal.";

fn rule_sandbox(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    std::fs::create_dir(c.0.join("vivac")).unwrap();
    c
}

fn add_armed_rule(c: &Sandbox) {
    c.norm_ok(&[
        "add",
        "Never store a secret",
        "--type",
        "rule",
        "--arm",
        "check A",
        "--arm-dir",
        ".",
        "--why",
        "guard",
    ]);
}

/// The ULID of the first node in the log.
fn first_node(c: &Sandbox) -> String {
    c.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["payload"]["type"] == "node.created")
        .and_then(|v| v["payload"]["node"].as_str().map(str::to_string))
        .unwrap()
}

fn append_arm_added(c: &Sandbox, node: &str, command: &str, person: bool) {
    let person = if person { r#","person":true"# } else { "" };
    c.append_raw_line(&format!(
        r#"{{"seq":999,"id":"01ARMREVIEW{command}AAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{{"type":"arm.added","node":"{node}","dir":".","command":"{command}"{person}}}}}"#
    ));
}

fn arms_json(c: &Sandbox) -> Vec<Value> {
    let out = c.ok(&["rules", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    v["rules"][0]["arms"].as_array().unwrap().clone()
}

#[test]
fn an_arm_written_without_a_terminal_is_unreviewed() {
    let c = rule_sandbox("review-pipe");
    add_armed_rule(&c);
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    let out = c.ok(&["rules"]);
    assert!(out.contains("armed in ./: check A [unreviewed]"), "{out}");
    assert!(out.contains(EXPLANATION), "{out}");
    let arms = arms_json(&c);
    assert_eq!(
        arms,
        vec![json!({"dir": ".", "command": "check A", "reviewed": false})]
    );
}

#[test]
fn a_harness_session_variable_does_not_make_an_arm_reviewed() {
    let c = rule_sandbox("review-harness");
    c.say("Never store a secret, said the person");
    let o = Command::new(BIN)
        .current_dir(&c.0)
        .envs(c.isolation())
        .env("TZ", "UTC")
        .env("CLAUDE_CODE_SESSION_ID", "abc")
        .args([
            "add",
            "Never store a secret",
            "--type",
            "rule",
            "--arm",
            "check A",
            "--arm-dir",
            ".",
            "--why",
            "guard",
            "--said",
            "Never store a secret, said the person",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    assert_eq!(arms_json(&c)[0]["reviewed"], false);
}

#[test]
fn an_arm_added_later_without_a_terminal_is_unreviewed() {
    let c = rule_sandbox("review-arm-later");
    c.norm_ok(&["add", "A rule", "--type", "rule", "--why", "guard"]);
    c.ok(&["arm", "1", "check B", "--dir", "."]);
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    assert_eq!(arms_json(&c)[0]["reviewed"], false);
}

#[test]
fn an_arm_in_the_log_with_person_true_is_reviewed_and_a_mixed_rule_marks_only_the_other() {
    let c = rule_sandbox("review-fixture");
    add_armed_rule(&c);
    let node = first_node(&c);
    append_arm_added(&c, &node, "checkB", true);
    let out = c.ok(&["rules"]);
    assert!(out.contains("armed in ./: check A [unreviewed]"), "{out}");
    assert!(out.contains("armed in ./: checkB\n"), "{out}");
    assert_eq!(out.matches("[unreviewed]").count(), 1, "{out}");
    assert_eq!(out.matches(EXPLANATION).count(), 1, "{out}");
    let arms = arms_json(&c);
    assert_eq!(arms[0]["reviewed"], false, "{arms:?}");
    assert_eq!(arms[1]["reviewed"], true, "{arms:?}");
    assert_eq!(arms[1]["command"], "checkB", "{arms:?}");
}

#[test]
fn a_rule_with_all_arms_reviewed_shows_no_marker_and_no_explanation() {
    let c = rule_sandbox("review-all");
    c.norm_ok(&["add", "A rule", "--type", "rule", "--why", "guard"]);
    let node = first_node(&c);
    append_arm_added(&c, &node, "checkB", true);
    let out = c.ok(&["rules"]);
    assert!(out.contains("armed in ./: checkB"), "{out}");
    assert!(!out.contains("unreviewed"), "{out}");
}

#[test]
fn repeating_an_unreviewed_arm_without_a_terminal_says_it_stays_unreviewed() {
    let c = rule_sandbox("review-repeat");
    add_armed_rule(&c);
    let before = c.log();
    let (out, code) = c.run(&["arm", "1", "check A", "--dir", "."]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("r1 already has that arm."), "{out}");
    assert!(out.contains(STAYS), "{out}");
    assert_eq!(before, c.log(), "{out}");
}

#[test]
fn repeating_a_reviewed_arm_gets_no_second_line() {
    let c = rule_sandbox("review-repeat-reviewed");
    c.norm_ok(&["add", "A rule", "--type", "rule", "--why", "guard"]);
    let node = first_node(&c);
    append_arm_added(&c, &node, "checkB", true);
    let (out, code) = c.run(&["arm", "1", "checkB", "--dir", "."]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("r1 already has that arm."), "{out}");
    assert!(!out.contains(STAYS), "{out}");
}

#[test]
fn an_old_arm_line_with_no_person_key_reads_as_unreviewed() {
    let c = rule_sandbox("review-old-line");
    c.norm_ok(&["add", "A rule", "--type", "rule", "--why", "guard"]);
    let node = first_node(&c);
    append_arm_added(&c, &node, "checkB", false);
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    let arms = arms_json(&c);
    assert_eq!(arms[0]["reviewed"], false, "{arms:?}");
}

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

    fn ask(&mut self, line: &str) -> Value {
        writeln!(self.input, "{line}").unwrap();
        self.input.flush().unwrap();
        let mut buf = String::new();
        self.output.read_line(&mut buf).unwrap();
        serde_json::from_str(&buf).unwrap_or_else(|e| panic!("not JSON-RPC: {e}\n{buf}"))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn an_arm_written_over_mcp_is_unreviewed() {
    let c = rule_sandbox("review-mcp");
    c.say("Never store a secret, said the person");
    let mut s = Server::start(&c);
    s.ask(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}"#);
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"vivac_add","arguments":{"title":"A rule","type":"rule","why":"guard","arm":["X"],"arm_dir":".","said":"Never store a secret, said the person"}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    let r = s.ask(
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vivac_arm","arguments":{"id":"r1","command":"Y","dir":"."}}}"#,
    );
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert!(!c.log().contains(r#""person""#), "{}", c.log());
    let arms = arms_json(&c);
    assert_eq!(arms.len(), 2, "{arms:?}");
    assert!(arms.iter().all(|a| a["reviewed"] == false), "{arms:?}");
}
