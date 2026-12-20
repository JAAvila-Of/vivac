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

// What a brief carries in work scope. Each tree here is a root goal `g1`
// with two task branches under it, `t2` and `t3`, and the scope is the
// default one a new tree gets.

/// The rows under `title`, up to the next blank line.
fn under<'a>(brief: &'a str, title: &str) -> Vec<&'a str> {
    match brief.lines().position(|l| l.trim() == title) {
        None => vec![],
        Some(at) => brief
            .lines()
            .skip(at + 1)
            .take_while(|l| !l.is_empty() && !common::is_frame_line(l))
            .collect(),
    }
}

/// `g1` with two branches, focus left on `t2`. Norms are added by the tests.
fn two_branches(name: &str) -> Sandbox {
    let s = Sandbox::new_seeded(name);
    s.ok(&["push", "Root goal", "--why", "seed"]);
    s.ok(&["push", "Branch A", "--why", "first branch"]);
    s.ok(&["focus", "g1"]);
    s.ok(&["push", "Branch B", "--why", "second branch"]);
    s.ok(&["focus", "t2"]);
    s
}

fn norm(s: &Sandbox, title: &str, parent: &str) {
    s.norm_ok(&[
        "add",
        title,
        "--parent",
        parent,
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
}

fn root_norm(s: &Sandbox, title: &str) {
    s.norm_ok(&[
        "add",
        title,
        "--root",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
}

#[test]
fn work_scope_project_norms_are_only_parentless() {
    let s = two_branches("scope-project-only");
    root_norm(&s, "Holds for the whole project");
    // Under a root task: project-wide in legacy, work-level here.
    norm(&s, "Hangs from the root goal", "g1");
    let b = s.ok(&["brief"]);
    let project = under(&b, "INVARIANTS");
    assert!(
        project
            .iter()
            .any(|l| l.contains("Holds for the whole project")),
        "{b}"
    );
    assert!(
        !project
            .iter()
            .any(|l| l.contains("Hangs from the root goal")),
        "{b}"
    );
    let work = under(&b, "INVARIANTS OF THIS WORK");
    assert!(
        work.iter().any(|l| l.contains("Hangs from the root goal")),
        "{b}"
    );
}

#[test]
fn work_scope_brings_norms_whose_parent_is_on_the_spine() {
    let s = two_branches("scope-spine");
    norm(&s, "Norm of branch A", "t2");
    let b = s.ok(&["brief"]);
    assert!(
        under(&b, "INVARIANTS OF THIS WORK")
            .iter()
            .any(|l| l.contains("Norm of branch A")),
        "{b}"
    );
}

#[test]
fn work_scope_leaves_out_a_sibling_branch_norm() {
    let s = two_branches("scope-sibling");
    norm(&s, "Norm of branch B", "t3");
    let b = s.ok(&["brief"]);
    for title in ["INVARIANTS", "INVARIANTS OF THIS WORK"] {
        assert!(
            !under(&b, title)
                .iter()
                .any(|l| l.contains("Norm of branch B")),
            "{b}"
        );
    }
}

#[test]
fn work_scope_leaves_out_norms_of_closed_work() {
    let s = two_branches("scope-closed");
    norm(&s, "Norm of branch A", "t2");
    s.ok(&["done", "t2", "finished"]);
    s.ok(&["focus", "g1"]);
    s.ok(&["focus", "t2", "--reopen"]);
    // Reopened work brings its norms back.
    assert!(s.ok(&["brief"]).contains("Norm of branch A"));
    s.ok(&["done", "t2", "finished again"]);
    let b = s.ok(&["brief"]);
    assert!(!b.contains("Norm of branch A"), "{b}");
}

#[test]
fn work_scope_keeps_norms_of_parked_work_on_the_spine() {
    let s = two_branches("scope-parked");
    norm(&s, "Norm of branch A", "t2");
    // Parked while a child above it keeps it on the focus line.
    s.ok(&["push", "Child of A", "--why", "still in A"]);
    s.ok(&["park", "t2", "not now"]);
    let b = s.ok(&["brief"]);
    assert!(
        under(&b, "INVARIANTS OF THIS WORK")
            .iter()
            .any(|l| l.contains("Norm of branch A")),
        "{b}"
    );
}

#[test]
fn work_scope_counts_the_norms_left_out() {
    let s = two_branches("scope-count");
    root_norm(&s, "Holds for the whole project");
    norm(&s, "First of branch B", "t3");
    norm(&s, "Second of branch B", "t3");
    let b = s.ok(&["brief"]);
    let project = under(&b, "INVARIANTS");
    assert_eq!(
        project.last().map(|l| l.trim_end()),
        Some("    + 2 norms of other work   vivac rules"),
        "{b}"
    );
    // Closed work is not counted: it is not left out, it expired.
    s.ok(&["done", "t3", "finished"]);
    let after = s.ok(&["brief"]);
    assert!(!after.contains("norms of other work"), "{after}");
    assert!(!after.contains("norm of other work"), "{after}");
}

#[test]
fn legacy_scope_brief_is_unchanged() {
    let s = two_branches("scope-legacy-brief");
    s.ok(&["scope", "legacy"]);
    norm(&s, "Hangs from the root goal", "g1");
    norm(&s, "Norm of branch B", "t3");
    let b = s.ok(&["brief"]);
    // Under a root task: project-wide, as before.
    assert!(
        under(&b, "INVARIANTS")
            .iter()
            .any(|l| l.contains("Hangs from the root goal")),
        "{b}"
    );
    // A sibling branch shares the root goal, which the focus line always
    // holds, so it still reaches the brief.
    assert!(
        under(&b, "INVARIANTS OF THIS WORK")
            .iter()
            .any(|l| l.contains("Norm of branch B")),
        "{b}"
    );
    assert!(!b.contains("norms of other work"), "{b}");
}

// M3: the norms of the branch the work moves into.

#[test]
fn push_brings_the_norms_of_its_new_branch() {
    let s = two_branches("scope-push-brings");
    norm(&s, "Norm of branch B", "t3");
    let out = s.ok(&["push", "Detour", "--why", "inside B", "--parent", "t3"]);
    assert!(out.contains("norms of this work:"), "{out}");
    assert!(out.contains("Norm of branch B"), "{out}");
}

#[test]
fn push_brings_norms_in_legacy_scope_too() {
    let s = two_branches("scope-push-legacy");
    s.ok(&["scope", "legacy"]);
    norm(&s, "Norm of branch B", "t3");
    let out = s.ok(&["push", "Detour", "--why", "inside B", "--parent", "t3"]);
    assert!(out.contains("Norm of branch B"), "{out}");
}

#[test]
fn push_within_the_same_branch_brings_nothing_new() {
    let s = two_branches("scope-push-same");
    norm(&s, "Norm of branch A", "t2");
    let out = s.ok(&["push", "Child of A", "--why", "still in A"]);
    assert!(!out.contains("norms of this work"), "{out}");
    assert!(!out.contains("Norm of branch A"), "{out}");
}

#[test]
fn focus_on_a_sibling_brings_its_norms() {
    let s = two_branches("scope-focus-sibling");
    norm(&s, "Norm of branch B", "t3");
    let out = s.ok(&["focus", "t3"]);
    assert!(out.contains("norms of this work:"), "{out}");
    assert!(out.contains("Norm of branch B"), "{out}");
}

#[test]
fn closed_work_norms_are_not_brought() {
    let s = two_branches("scope-closed-not-brought");
    s.ok(&[
        "add", "Sub of B", "--parent", "t3", "--type", "task", "--why", "inside B",
    ]);
    norm(&s, "Norm of branch B", "t3");
    s.ok(&["done", "t3", "finished", "--force"]);
    let out = s.ok(&["focus", "t4"]);
    assert!(!out.contains("Norm of branch B"), "{out}");
    assert!(!out.contains("norms of this work"), "{out}");
}

// Closing work, and `rules`.

/// `two_branches` plus a norm under each branch and one with no parent.
fn norms_everywhere(name: &str) -> Sandbox {
    let s = two_branches(name);
    root_norm(&s, "Holds for the whole project");
    norm(&s, "Norm of branch A", "t2");
    norm(&s, "Norm of branch B", "t3");
    s
}

#[test]
fn closing_work_lists_its_norms_in_work_scope() {
    let s = norms_everywhere("scope-closing-lists");
    let out = s.ok(&["done", "t2", "finished"]);
    assert!(
        out.contains("norms of this work, which stop reaching sessions now:"),
        "{out}"
    );
    assert!(out.contains("Norm of branch A"), "{out}");
    assert!(!out.contains("Norm of branch B"), "{out}");
    assert!(
        out.contains(
            "one that holds for the whole project:  vivac add \"<title>\" --type constraint --root --supersedes c"
        ),
        "{out}"
    );
    // Closing it again says nothing new: it was already closed.
    let again = s.ok(&["done", "t2", "again"]);
    assert!(!again.contains("stop reaching sessions"), "{again}");
}

#[test]
fn pop_lists_the_norms_of_the_work_it_closes() {
    let s = norms_everywhere("scope-pop-lists");
    let out = s.ok(&["pop", "finished"]);
    assert!(out.contains("Norm of branch A"), "{out}");
}

#[test]
fn closing_work_lists_nothing_in_legacy_scope() {
    let s = norms_everywhere("scope-closing-legacy");
    s.ok(&["scope", "legacy"]);
    let out = s.ok(&["done", "t2", "finished"]);
    assert!(!out.contains("stop reaching sessions"), "{out}");
    assert!(!out.contains("Norm of branch A"), "{out}");
}

#[test]
fn rules_groups_norms_by_scope() {
    let s = norms_everywhere("scope-rules-groups");
    s.ok(&["done", "t3", "finished"]);
    let out = s.ok(&["rules"]);
    let at = |needle: &str| {
        out.find(needle)
            .unwrap_or_else(|| panic!("{needle}:\n{out}"))
    };
    assert!(at("PROJECT NORMS") < at("Holds for the whole project"));
    assert!(at("Holds for the whole project") < at("NORMS OF OPEN WORK"));
    assert!(at("NORMS OF OPEN WORK") < at("Norm of branch A"));
    assert!(at("Norm of branch A") < at("NORMS OF CLOSED WORK"));
    assert!(at("NORMS OF CLOSED WORK") < at("Norm of branch B"));
    assert!(!out.contains("INVARIANTS"), "{out}");
}

#[test]
fn rules_in_legacy_scope_keeps_one_invariants_group() {
    let s = norms_everywhere("scope-rules-legacy");
    s.ok(&["scope", "legacy"]);
    let out = s.ok(&["rules"]);
    assert!(out.contains("INVARIANTS"), "{out}");
    assert!(!out.contains("PROJECT NORMS"), "{out}");
    let json: serde_json::Value = serde_json::from_str(&s.ok(&["rules", "--json"])).unwrap();
    assert!(json["invariants"][0].get("scope").is_none(), "{json}");
}

#[test]
fn rules_json_marks_each_scope() {
    let s = norms_everywhere("scope-rules-json");
    s.ok(&["done", "t3", "finished"]);
    let json: serde_json::Value = serde_json::from_str(&s.ok(&["rules", "--json"])).unwrap();
    let scope_of = |title: &str| {
        json["invariants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["title"] == title)
            .unwrap_or_else(|| panic!("{title} is not in {json}"))["scope"]
            .clone()
    };
    assert_eq!(scope_of("Holds for the whole project"), "project");
    assert_eq!(scope_of("Norm of branch A"), "work");
    assert_eq!(scope_of("Norm of branch B"), "closed_work");
}
