//! `stats` counts the fronts that have gone quiet apart from the open
//! nodes, and the count is a subset of `open`, which keeps its meaning.

mod common;
use common::Sandbox;

/// A goal with an old task and a fresh one: the task untouched since
/// January is dormant, today's is not, and the goal never is.
fn one_dormant_front(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&["push", "Root", "--why", "it is needed"]);
    c.ok(&["add", "Old work", "--parent", "1", "--why", "w"]);
    c.stamp_events(None, "2026-01-01T12:00:00Z");
    c.ok(&["add", "Fresh work", "--parent", "1", "--why", "w"]);
    c
}

#[test]
fn stats_prints_dormant_right_after_open() {
    let c = one_dormant_front("stats-dormant-text");
    let out = c.ok(&["stats"]);
    let lines: Vec<Vec<&str>> = out
        .lines()
        .map(|l| l.split_whitespace().collect())
        .collect();
    let open = lines
        .iter()
        .position(|l| l.first() == Some(&"open"))
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(lines[open], vec!["open", "3"], "{out}");
    assert_eq!(lines[open + 1], vec!["dormant", "1"], "{out}");
}

#[test]
fn stats_json_carries_dormant_inside_open() {
    let c = one_dormant_front("stats-dormant-json");
    let v: serde_json::Value = serde_json::from_str(&c.ok(&["stats", "--json"])).unwrap();
    assert_eq!(v["dormant"], 1, "{v}");
    assert_eq!(v["by_state"]["open"], 3, "{v}");
}

#[test]
fn stats_counts_no_dormant_fronts_in_a_fresh_tree() {
    let c = Sandbox::new_seeded("stats-dormant-none");
    c.ok(&["push", "Root", "--why", "it is needed"]);
    let v: serde_json::Value = serde_json::from_str(&c.ok(&["stats", "--json"])).unwrap();
    assert_eq!(v["dormant"], 0, "{v}");
    let out = c.ok(&["stats"]);
    assert!(
        out.lines()
            .any(|l| l.split_whitespace().eq(["dormant", "0"])),
        "{out}"
    );
}
