//! The tree's own scope (`scope.changed`): whether a norm reaches a session
//! by the work it hangs from or by the old, wider rule.

mod common;
use common::Sandbox;

/// The `scope` of every `scope.changed` line in the log, in order.
fn scope_events(s: &Sandbox) -> Vec<String> {
    s.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["payload"]["type"] == "scope.changed")
        .map(|v| v["payload"]["scope"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn init_writes_work_scope_on_a_new_log() {
    let s = Sandbox::new_seeded("scope-init-new");
    assert_eq!(scope_events(&s), vec!["work"]);
    assert!(s.ok(&["scope"]).contains("scope: work"));
}

#[test]
fn init_as_a_lane_writes_no_scope() {
    let s = Sandbox::new_seeded("scope-init-lane");
    s.ok(&["scope", "legacy"]);
    let before = scope_events(&s);
    s.ok(&["init", "--yes", "--lane-name", "renamed"]);
    assert!(
        s.log().matches("\"lane.declared\"").count() >= 2,
        "the second init declared nothing, so it proves nothing"
    );
    assert_eq!(scope_events(&s), before);
}

#[test]
fn scope_event_is_written_as_scope_changed() {
    let s = Sandbox::new_seeded("scope-event-shape");
    let line = s
        .log()
        .lines()
        .find(|l| l.contains("scope.changed"))
        .unwrap()
        .to_string();
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["payload"]["type"], "scope.changed");
    assert_eq!(v["payload"]["scope"], "work");
}

#[test]
fn scope_work_needs_a_terminal() {
    let s = Sandbox::new_seeded("scope-work-terminal");
    s.ok(&["scope", "legacy"]);
    let before = s.log();
    let (out, code) = s.run(&["scope", "work"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("which norms reach a session"), "{out}");
    assert!(out.contains("terminal"), "{out}");
    assert_eq!(s.log(), before, "a refused change must write nothing");
}

#[test]
fn scope_work_when_already_work_says_so_and_writes_nothing() {
    let s = Sandbox::new_seeded("scope-work-already");
    let before = s.log();
    let out = s.ok(&["scope", "work"]);
    assert!(out.contains("already in work scope"), "{out}");
    assert_eq!(s.log(), before);
}

#[test]
fn scope_legacy_needs_none() {
    let s = Sandbox::new_seeded("scope-legacy-free");
    let out = s.ok(&["scope", "legacy"]);
    assert!(out.contains("now in legacy scope"), "{out}");
    assert_eq!(scope_events(&s), vec!["work", "legacy"]);
    let again = s.ok(&["scope", "legacy"]);
    assert!(again.contains("already in legacy scope"), "{again}");
    assert_eq!(scope_events(&s), vec!["work", "legacy"]);
}

#[test]
fn scope_prints_the_current_one() {
    let s = Sandbox::new_seeded("scope-prints");
    let work = s.ok(&["scope"]);
    assert!(work.contains("scope: work."), "{work}");
    assert!(work.contains("vivac scope legacy"), "{work}");
    s.ok(&["scope", "legacy"]);
    let legacy = s.ok(&["scope"]);
    assert!(legacy.contains("scope: legacy."), "{legacy}");
    assert!(legacy.contains("vivac scope work"), "{legacy}");
}

#[test]
fn scope_refuses_a_word_it_does_not_know() {
    let s = Sandbox::new_seeded("scope-bad-word");
    let (out, code) = s.run(&["scope", "everything"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("usage: vivac scope [legacy|work]"), "{out}");
}
