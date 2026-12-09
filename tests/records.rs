//! A finding that asks nothing is a record: `add --type finding` writes it
//! closed, in the same write that creates it, unless it is kept open with
//! `--pending` or blocks its parent.

mod common;
use common::Sandbox;
use serde_json::Value;

fn why_json(c: &Sandbox, id: &str) -> Value {
    let s = c.ok(&["why", id, "--json"]);
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("not JSON: {e}\n{s}"))
}

fn state_of(c: &Sandbox, id: &str) -> String {
    why_json(c, id)["node"]["state"]
        .as_str()
        .unwrap()
        .to_string()
}

fn event_types(c: &Sandbox) -> Vec<String> {
    c.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["payload"]["type"].as_str().map(str::to_string))
        .collect()
}

fn seeded(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&["push", "the work", "--why", "w", "--root"]);
    c
}

#[test]
fn a_finding_is_born_closed_as_a_record() {
    let c = seeded("record-closed");
    let out = c.ok(&["add", "a leak", "--type", "finding", "--why", "seen"]);
    assert!(out.contains("f2  a leak"), "{out}");
    assert!(out.contains("-> recorded"), "{out}");
    assert!(
        out.contains("it asks nothing; to keep one open:  --pending"),
        "{out}"
    );
    assert_eq!(state_of(&c, "f2"), "done");
    let why = c.ok(&["why", "f2"]);
    assert!(
        why.contains("Record: nothing was pending when it was written."),
        "{why}"
    );
    let types = event_types(&c);
    let at = types.iter().rposition(|t| t == "node.created").unwrap();
    assert_eq!(types[at + 1], "state.changed", "{types:?}");
    assert_eq!(at + 2, types.len(), "{types:?}");
}

#[test]
fn a_pending_finding_stays_open() {
    let c = seeded("record-pending");
    let out = c.ok(&[
        "add",
        "a leak",
        "--type",
        "finding",
        "--why",
        "seen",
        "--pending",
    ]);
    assert!(!out.contains("recorded"), "{out}");
    assert_eq!(state_of(&c, "f2"), "active");
}

#[test]
fn a_blocking_finding_stays_open() {
    let c = seeded("record-blocking");
    c.ok(&[
        "add", "a leak", "--type", "finding", "--why", "seen", "--blocks",
    ]);
    assert_eq!(state_of(&c, "f2"), "active");
}

#[test]
fn a_pushed_finding_stays_open_and_focused() {
    let c = seeded("record-pushed");
    c.ok(&["push", "a leak", "--type", "finding", "--why", "seen"]);
    assert_eq!(state_of(&c, "f2"), "active");
    let stack = c.ok(&["stack"]);
    assert!(stack.contains("a leak"), "{stack}");
}

#[test]
fn tasks_and_questions_are_unchanged() {
    let c = seeded("record-others");
    c.ok(&["add", "do it", "--type", "task", "--why", "w"]);
    c.ok(&["add", "which one", "--type", "question", "--why", "w"]);
    assert_eq!(state_of(&c, "t2"), "active");
    assert_eq!(state_of(&c, "q3"), "active");
}

#[test]
fn pending_on_another_kind_is_refused() {
    let c = seeded("record-pending-kind");
    let (out, code) = c.run(&["add", "do it", "--type", "task", "--why", "w", "--pending"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("--pending"), "{out}");
    assert!(out.contains("finding"), "{out}");
}
