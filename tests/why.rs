//! `why --full` — `t164`: the payload per step of the path that `WEB.md` 3.2
//! needs and the plain `why` never had to carry.
//!
//! The tree the three tests below share means "the ordinary tree" and its
//! shape does not change between them: what changes is only which node they
//! call `why` on.
//!
//! Everything a sandbox does happens inside the same second on the real
//! clock, which is exactly the trap the model warns about: two siblings can
//! open and close on the same calendar day, in an order only the log's `seq`
//! remembers. `siblings_open_and_closed_the_same_day_are_told_apart_by_seq`
//! is the test that would pass for the wrong reason on any implementation
//! that reached for `closed` instead.

mod common;
use common::Sandbox;
use serde_json::Value;
use std::collections::BTreeSet;

#[test]
fn supersedes_follows_direct_replacements_across_kinds_and_path_steps() {
    let c = Sandbox::new_seeded("why-supersedes-path");
    c.ok(&["decide", "Original choice", "--reason", "reason", "--root"]);
    c.ok(&[
        "add",
        "Replacement norm",
        "--type",
        "constraint",
        "--why",
        "reason",
        "--root",
        "--supersedes",
        "d1",
    ]);
    c.ok(&[
        "push",
        "Replacement rule",
        "--type",
        "rule",
        "--why",
        "reason",
        "--root",
        "--supersedes",
        "c2",
    ]);
    c.ok(&[
        "decide",
        "Current choice",
        "--reason",
        "reason",
        "--root",
        "--supersedes",
        "r3",
    ]);
    c.ok(&["add", "Child", "--why", "reason", "--parent", "d4"]);
    for (alias, old, title) in [
        ("c2", "d1", "Original choice"),
        ("r3", "c2", "Replacement norm"),
        ("d4", "r3", "Replacement rule"),
    ] {
        for flags in [
            vec![],
            vec!["--full"],
            vec!["--only"],
            vec!["--only", "--full"],
        ] {
            let mut args = vec!["why", alias];
            args.extend(&flags);
            let prose = c.ok(&args);
            assert!(
                prose.contains(&format!("Supersedes {old}: {title}")),
                "{prose}"
            );
            args.push("--json");
            let v: Value = serde_json::from_str(&c.ok(&args)).unwrap();
            let handles = v["node"]["supersedes"]
                .as_array()
                .expect("replacement handles");
            assert_eq!(handles.len(), 1, "{v}");
            assert_eq!(handles[0]["alias"], old, "{v}");
            assert_eq!(handles[0]["title"], title, "{v}");
            assert_eq!(handles[0].as_object().unwrap().len(), 4, "{v}");
        }
    }
    for flags in [vec![], vec!["--full"]] {
        let mut args = vec!["why", "t5"];
        args.extend(&flags);
        let prose = c.ok(&args);
        assert!(prose.contains("Supersedes r3: Replacement rule"), "{prose}");
        assert!(!prose.contains("Supersedes c2:"), "{prose}");
        args.push("--json");
        let v: Value = serde_json::from_str(&c.ok(&args)).unwrap();
        assert_eq!(v["path"][0]["supersedes"][0]["alias"], "r3", "{v}");
        assert!(v["node"].get("supersedes").is_none(), "{v}");
    }
}

#[test]
fn supersedes_requires_exact_outcome_canonical_alias_and_superseded_state() {
    let c = Sandbox::new_seeded("why-supersedes-evidence");
    c.ok(&["decide", "Old choice", "--reason", "reason", "--root"]);
    c.ok(&[
        "decide",
        "Current choice",
        "--reason",
        "reason",
        "--root",
        "--supersedes",
        "d1",
        "--ref",
        "d1",
    ]);
    let events: Vec<Value> = c
        .log()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let original = events
        .iter()
        .find(|e| e["payload"]["type"] == "state.changed" && e["payload"]["state"] == "superseded")
        .unwrap()
        .clone();
    for (i, outcome) in [
        "superseded by 2",
        "superseded by d2 ",
        "superseded by d2: reason",
        "almost superseded by d2",
        "superseded by d999",
    ]
    .iter()
    .enumerate()
    {
        let mut event = original.clone();
        event["seq"] = serde_json::json!(100 + i);
        event["payload"]["outcome"] = serde_json::json!(outcome);
        c.append_raw_line(&event.to_string());
        let v: Value = serde_json::from_str(&c.ok(&["why", "d2", "--json"])).unwrap();
        assert!(v["node"].get("supersedes").is_none(), "{outcome}: {v}");
        assert!(!c.ok(&["why", "d2"]).contains("Supersedes"));
    }
    let mut event = original;
    event["seq"] = serde_json::json!(200);
    event["payload"]["state"] = serde_json::json!("done");
    c.append_raw_line(&event.to_string());
    let v: Value = serde_json::from_str(&c.ok(&["why", "d2", "--json"])).unwrap();
    assert!(v["node"].get("supersedes").is_none(), "{v}");
    assert_eq!(
        v["node"]["refs"].as_array().unwrap().len(),
        1,
        "the reference alone must not count: {v}"
    );
}

#[test]
fn supersedes_clips_only_ancestor_titles_and_keeps_the_old_alias() {
    let c = Sandbox::new_seeded("why-supersedes-long");
    let title = "Earlier choice ".repeat(12);
    c.ok(&["decide", &title, "--reason", "reason", "--root"]);
    c.ok(&[
        "decide",
        "Current choice",
        "--reason",
        "reason",
        "--root",
        "--supersedes",
        "d1",
    ]);
    c.ok(&["add", "Child", "--why", "reason", "--parent", "d2"]);
    let plain = c.ok(&["why", "t3"]);
    let line = plain
        .lines()
        .find(|line| line.contains("Supersedes d1:"))
        .unwrap();
    assert!(line.contains("..."), "{plain}");
    assert!(line.trim().len() <= 62, "{line}");
    for args in [vec!["why", "d2", "--only"], vec!["why", "t3", "--full"]] {
        let prose = c.ok(&args);
        assert_eq!(prose.matches("Earlier choice").count(), 12, "{prose}");
    }
    let plain: Value = serde_json::from_str(&c.ok(&["why", "t3", "--json"])).unwrap();
    assert!(
        plain["path"][0]["supersedes"][0]["title"]
            .as_str()
            .unwrap()
            .ends_with("..."),
        "{plain}"
    );
    let full = full_json(&c, "t3");
    assert_eq!(full["path"][0]["supersedes"][0]["title"], title, "{full}");
}

/// `g1` (root), two siblings under it -- one closed before `t4` is born, one
/// closed after -- and `t4` itself, the node every test below asks about.
/// Two decisions are added last, one superseding the other, so their order
/// never lands inside `t4`'s own `num < n.num` window.
fn seeded(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&["push", "Root of the siblings", "--why", "it needs one"]);
    c.ok(&["add", "Closed before the target was born", "--why", "a"]);
    c.ok(&["add", "Closed after the target was born", "--why", "b"]);
    c.ok(&["done", "2", "settled early"]);
    c.ok(&["add", "The target node", "--why", "c"]);
    c.ok(&["done", "3", "settled late"]);
    c.ok(&["decide", "First call", "--reason", "chosen for x"]);
    c.ok(&[
        "decide",
        "Second call replaces the first",
        "--reason",
        "chosen for y",
        "--supersedes",
        "5",
    ]);
    c
}

fn full_json(c: &Sandbox, id: &str) -> Value {
    let s = c.ok(&["why", id, "--full", "--json"]);
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("not JSON: {e}\n{s}"))
}

/// The trap the model calls out by name: a date ties two stops on the same
/// day, so "still open when the target was born" has to come from the log's
/// `seq` and not from `closed`. `t2` settled before `t4` existed and must
/// drop out; `t3` settled after and must stay in, even though both `closed`
/// dates read identical to `t4`'s own `opened` date.
#[test]
fn siblings_open_and_closed_the_same_day_are_told_apart_by_seq() {
    let c = seeded("open-then-seq");
    let v = full_json(&c, "4");
    let aliases: Vec<String> = v["node"]["open_then"]
        .as_array()
        .expect("open_then is an array")
        .iter()
        .map(|n| n["alias"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        aliases,
        vec!["t3"],
        "t3 was still open when t4 was born and t2 was not:\n{v}"
    );
}

/// The three fields `--full` adds land on `node` and on every step of
/// `path`, not only on one of the two.
#[test]
fn full_adds_its_three_fields_to_node_and_to_every_step_of_the_path() {
    let c = seeded("full-fields");
    let v = full_json(&c, "4");
    for step in [&v["node"]]
        .into_iter()
        .chain(v["path"].as_array().unwrap())
    {
        for field in ["anchor", "standing", "open_then"] {
            assert!(
                !step[field].is_null(),
                "{field} is missing from a step:\n{step}"
            );
        }
    }
}

/// A superseded decision stops standing; the one that superseded it does.
#[test]
fn a_superseded_decision_drops_out_of_standing_and_its_successor_stands() {
    let c = seeded("standing");
    let v = full_json(&c, "4");
    let root = &v["path"][0];
    assert_eq!(root["alias"], "g1", "the root moved:\n{v}");
    let standing: Vec<String> = root["standing"]
        .as_array()
        .expect("standing is an array")
        .iter()
        .map(|n| n["alias"].as_str().unwrap().to_string())
        .collect();
    assert!(
        !standing.contains(&"d5".to_string()),
        "d5 was superseded and still stands:\n{v}"
    );
    assert!(
        standing.contains(&"d6".to_string()),
        "d6 supersedes d5 and does not stand:\n{v}"
    );
}

/// No git here at all: `anchor` reads empty, and nothing panics on the way.
#[test]
fn anchor_is_empty_and_does_not_panic_with_no_git() {
    let c = seeded("no-git-anchor");
    let (s, code) = c.run(&["why", "4", "--full", "--json"]);
    assert_eq!(code, 0, "it should not have failed:\n{s}");
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(
        v["node"]["anchor"]["id"], "",
        "anchor should read empty:\n{v}"
    );
}

/// The detached-HEAD shape `src/anchor.rs`'s own
/// `head_is_read_without_spawning_git` reads: `.git/HEAD` holding a sha
/// directly, no ref and no `git` process involved.
fn set_head(c: &Sandbox, sha: &str) {
    let git_dir = c.0.join(".git");
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::write(git_dir.join("HEAD"), sha).unwrap();
}

/// `anchor_is_empty_and_does_not_panic_with_no_git` only proves `anchor`
/// does not crash; it would stay green even if `anchor_of` always handed
/// back an empty value. This is the one that looks at the value itself:
/// with a real `.git/HEAD`, the anchor carries that real sha.
#[test]
fn anchor_carries_the_real_sha_from_a_detached_head() {
    let c = Sandbox::new_seeded("anchor-sha");
    let sha = "a".repeat(40);
    set_head(&c, &sha);
    c.ok(&["push", "Node A", "--why", "a"]);
    let v = full_json(&c, "1");
    assert_eq!(
        v["node"]["anchor"]["id"], sha,
        "the anchor did not carry the real sha:\n{v}"
    );
}

/// The spec's own wording: "the anchor in force when that node was born",
/// not the one `HEAD` points to now. `A` is born under one sha and keeps it
/// even after `HEAD` moves on to a second one for `B`.
#[test]
fn anchor_is_the_one_in_force_when_the_node_was_born_not_now() {
    let c = Sandbox::new_seeded("anchor-moment");
    let first = "a".repeat(40);
    let second = "b".repeat(40);
    set_head(&c, &first);
    c.ok(&["push", "Node A", "--why", "a"]);
    set_head(&c, &second);
    c.ok(&["push", "Node B", "--why", "b"]);
    let v = full_json(&c, "2");
    assert_eq!(
        v["path"][0]["anchor"]["id"], first,
        "A should have kept the sha it was born under:\n{v}"
    );
    assert_eq!(
        v["node"]["anchor"]["id"], second,
        "B should carry the sha HEAD moved to:\n{v}"
    );
}

/// `t594` §5.4: the last `where.changed` of a node's own lane, at or before
/// the `seq` it was born at, names the lane and the repository's branch. The
/// tree is built from raw log lines rather than a real git checkout, since
/// `where.changed` only ever exists once a lane has declared repositories
/// (§2.6), and a hand-written log is the direct way to put one in force.
fn seed_where(c: &Sandbox, lane_name: &str, first_branch: &str) {
    c.append_raw_line(&format!(
        r#"{{"seq":1,"id":"01BORNLANEDECLAREDAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{{"type":"lane.declared","lane":"main","name":"{lane_name}","repos":[{{"path":"webapi"}}]}}}}"#
    ));
    c.append_raw_line(&format!(
        r#"{{"seq":2,"id":"01BORNLANEWHEREAAAAAAAAAA","ts":"2026-01-01T00:00:01Z","actor":"a_test0000000","lane":"main","payload":{{"type":"where.changed","repos":[{{"path":"webapi","branch":"{first_branch}"}}]}}}}"#
    ));
    c.append_raw_line(
        r#"{"seq":3,"id":"01BORNLANENODEAAAAAAAAAAA","ts":"2026-01-01T00:00:02Z","actor":"a_test0000000","lane":"main","payload":{"type":"node.created","node":"01BORNLANENODEAAAAAAAAAAA","num":1,"kind":"task","title":"The target node","why":"seed"}}"#,
    );
}

#[test]
fn why_says_which_lane_and_branch_a_node_was_born_in() {
    let c = Sandbox::new_seeded("born-in-lane");
    seed_where(&c, "sonar", "fix/sonar");

    let v = full_json(&c, "1");
    // `lane` is the same opaque id every other JSON field uses (`changes.rs`
    // keeps the same split: raw id in JSON, the declared name in prose).
    assert_eq!(v["node"]["lane"], "main", "{v}");
    assert_eq!(v["node"]["where"][0]["path"], "webapi", "{v}");
    assert_eq!(v["node"]["where"][0]["branch"], "fix/sonar", "{v}");

    let (s, code) = c.run(&["why", "1", "--full"]);
    assert_eq!(code, 0, "{s}");
    assert!(s.contains("born in lane sonar · webapi@fix/sonar"), "{s}");
}

/// `t594` §5.4's first two sentences are about `why` plain, not `--full`:
/// the line answers for the node in view either way, and `--full` only
/// extends the same mechanism to every step of the path.
#[test]
fn why_without_full_still_says_which_lane_and_branch_a_node_was_born_in() {
    let c = Sandbox::new_seeded("born-in-lane-plain");
    seed_where(&c, "sonar", "fix/sonar");

    let (s, code) = c.run(&["why", "1"]);
    assert_eq!(code, 0, "{s}");
    assert!(s.contains("born in lane sonar · webapi@fix/sonar"), "{s}");
}

/// The same split on the `--json` side: `lane` and `where` are not one of
/// `--full`'s three fields, so they show up without it too, and `anchor`
/// -- which is one of the three -- still does not.
#[test]
fn why_json_without_full_still_carries_lane_and_where() {
    let c = Sandbox::new_seeded("born-in-lane-plain-json");
    seed_where(&c, "sonar", "fix/sonar");

    let s = c.ok(&["why", "1", "--json"]);
    let v: Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["node"]["lane"], "main", "{v}");
    assert_eq!(v["node"]["where"][0]["path"], "webapi", "{v}");
    assert_eq!(v["node"]["where"][0]["branch"], "fix/sonar", "{v}");
    assert!(
        v["node"].get("anchor").is_none(),
        "--full's own field leaked without --full:\n{v}"
    );
}

/// The label of `d596`: "(not the branch you are on)". It is a label and
/// not a warning -- what was decided on a branch this same lane has since
/// left behind is not hidden, only marked.
#[test]
fn a_node_born_on_another_branch_of_a_repository_you_share_says_so() {
    let c = Sandbox::new_seeded("born-elsewhere");
    seed_where(&c, "sonar", "fix/sonar");
    c.append_raw_line(
        r#"{"seq":4,"id":"01BORNLANEMOVEDAAAAAAAAAA","ts":"2026-01-01T00:00:03Z","actor":"a_test0000000","lane":"main","payload":{"type":"where.changed","repos":[{"path":"webapi","branch":"main"}]}}"#,
    );

    let (s, code) = c.run(&["why", "1", "--full"]);
    assert_eq!(code, 0, "{s}");
    assert!(
        s.contains("born in lane sonar · webapi@fix/sonar (not the branch you are on)"),
        "{s}"
    );
}

/// Every tree written before this tranche is this case, and it has to read
/// exactly as it did: with no `where.changed` at all, `why --full` falls
/// back to `anchor_of` alone, and gains neither a "born in lane" line nor a
/// `lane`/`where` field in its JSON.
#[test]
fn a_node_with_no_where_falls_back_to_the_anchor_of_the_last_stop() {
    let c = Sandbox::new_seeded("no-where-fallback");
    let sha = "c".repeat(40);
    set_head(&c, &sha);
    c.ok(&["push", "Node A", "--why", "a"]);

    let v = full_json(&c, "1");
    assert_eq!(v["node"]["anchor"]["id"], sha, "{v}");
    assert!(
        v["node"].get("lane").is_none(),
        "a tree with no where gained a lane field:\n{v}"
    );
    assert!(
        v["node"].get("where").is_none(),
        "a tree with no where gained a where field:\n{v}"
    );

    let (s, code) = c.run(&["why", "1", "--full"]);
    assert_eq!(code, 0, "{s}");
    assert!(!s.contains("born in lane"), "{s}");
}

/// `why` without `--full` is untouched: none of the three fields appear,
/// on `node` or anywhere in `path`. This is what keeps the default read from
/// growing heavier for a payload most callers never asked for.
#[test]
fn without_full_the_three_fields_are_absent() {
    let c = seeded("no-full");
    let s = c.ok(&["why", "4", "--json"]);
    let v: Value = serde_json::from_str(&s).unwrap();
    for step in [&v["node"]]
        .into_iter()
        .chain(v["path"].as_array().unwrap())
    {
        for field in ["anchor", "standing", "open_then"] {
            assert!(
                step.get(field).is_none(),
                "{field} leaked into the plain read:\n{v}"
            );
        }
    }
}

/// Strips `--full`'s three own fields from every object in `v`, wherever
/// they sit -- `node`, any step of `path`, and inside the `standing` /
/// `open_then` nodes nested under those.
fn without_full_fields(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "anchor" | "standing" | "open_then"))
                .map(|(k, v)| (k.clone(), without_full_fields(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(without_full_fields).collect()),
        other => other.clone(),
    }
}

/// `main.rs` loads `why` two different ways depending on `--full`, so it
/// can it use the derived index when the log is not needed -- and the two
/// paths have no business disagreeing about anything neither one is
/// responsible for. This checks that directly, rather than by field
/// presence alone: the plain read has to equal `--full`'s own output with
/// exactly the three fields it adds removed, nothing more and nothing less.
///
/// `t465` clips an ancestor step's `why`, `notes` and `outcome` when `--full`
/// is absent, so this equality only holds because `seeded`'s bodies are all
/// shorter than `ANCESTOR_CLIP` -- clipping a string that already fits is a
/// no-op. A fixture with long bodies would make the plain read and `--full`
/// disagree on purpose, and that disagreement is what the next test proves.
#[test]
fn the_plain_read_is_full_with_its_three_fields_removed() {
    let c = seeded("plain-equals-full-stripped");
    let plain: Value = serde_json::from_str(&c.ok(&["why", "4", "--json"])).unwrap();
    let full = full_json(&c, "4");
    assert_eq!(
        plain,
        without_full_fields(&full),
        "why and why --full disagree once --full's own fields are stripped:\n\
         plain={plain}\nfull={full}"
    );
}

/// `d330`: the plain, non-JSON render of `why` clips an ancestor's body so
/// that reading a deep node no longer drags eleven whole ancestor bodies
/// along with it. `--full` keeps giving the body of every step whole, and
/// the node actually asked about is never clipped, in either mode.
///
/// Each field carries its own open/close marker pair around filler long
/// enough to cross the clip length, so a bug that clips the wrong field, or
/// clips a field partway through the open marker, fails for a distinct
/// reason instead of one test standing in for three.
const ANCESTOR_PADDING: &str =
    "filler word after filler word after filler word after filler word after filler word after filler word after filler word after filler word after";
fn long_field(tag: &str) -> String {
    format!("{tag}-open {ANCESTOR_PADDING} {tag}-close")
}

/// The root carries a why, a note and an outcome that all run well past the
/// clip length used for an ancestor's body. The target is a plain child
/// added under the root by id, once the root itself has already closed, so
/// closing the root does not have to fight the stack for focus.
fn seeded_with_long_bodies(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&[
        "push",
        "Root ancestor with a long body",
        "--why",
        &long_field("anc-why"),
    ]);
    c.ok(&["note", "1", &long_field("anc-note")]);
    c.ok(&["done", "1", &long_field("anc-outcome")]);
    c.ok(&[
        "add",
        "The target node",
        "--parent",
        "1",
        "--why",
        &long_field("tgt-why"),
    ]);
    c.ok(&["note", "2", &long_field("tgt-note")]);
    c.ok(&["done", "2", &long_field("tgt-outcome")]);
    c
}

#[test]
fn full_prints_the_ancestor_body_whole() {
    let c = seeded_with_long_bodies("ancestor-full");
    let s = c.ok(&["why", "2", "--full"]);
    assert!(
        s.contains("anc-why-close"),
        "--full dropped the tail of the ancestor's why:\n{s}"
    );
    assert!(
        s.contains("anc-note-close"),
        "--full dropped the tail of the ancestor's note:\n{s}"
    );
    assert!(
        s.contains("anc-outcome-close"),
        "--full dropped the tail of the ancestor's outcome:\n{s}"
    );
}

#[test]
fn without_full_the_ancestor_body_is_truncated() {
    let c = seeded_with_long_bodies("ancestor-clipped");
    let s = c.ok(&["why", "2"]);
    assert!(
        s.contains("anc-why-open"),
        "the start of the ancestor's why should still be there:\n{s}"
    );
    assert!(
        !s.contains("anc-why-close"),
        "the ancestor's why should have been clipped:\n{s}"
    );
    assert!(
        !s.contains("anc-note-close"),
        "the ancestor's note should have been clipped:\n{s}"
    );
    assert!(
        !s.contains("anc-outcome-close"),
        "the ancestor's outcome should have been clipped:\n{s}"
    );
    assert!(
        s.contains("..."),
        "a clipped body needs its own truncation mark visible:\n{s}"
    );
}

#[test]
fn the_requested_node_prints_whole_with_or_without_full() {
    let c = seeded_with_long_bodies("target-whole");
    for args in [&["why", "2"][..], &["why", "2", "--full"][..]] {
        let s = c.ok(args);
        assert!(
            s.contains("tgt-why-close"),
            "{args:?} clipped the requested node's own why:\n{s}"
        );
        assert!(
            s.contains("tgt-note-close"),
            "{args:?} clipped the requested node's own note:\n{s}"
        );
        assert!(
            s.contains("tgt-outcome-close"),
            "{args:?} clipped the requested node's own outcome:\n{s}"
        );
    }
}

/// `f389`: a second note used to overwrite the first everywhere `why` reads
/// from, with no sign anything had been dropped. Once there is more than
/// one, every one of them has to print, each with the date it was written
/// (`d390`).
#[test]
fn why_prints_every_note_with_its_date_once_there_is_more_than_one() {
    let c = Sandbox::new_seeded("two-notes");
    c.ok(&["push", "A goal", "--why", "it is needed"]);
    c.ok(&["note", "1", "first note"]);
    c.ok(&["note", "1", "second note"]);
    let s = c.ok(&["why", "1"]);
    assert!(
        s.contains("] first note"),
        "the first note is missing:\n{s}"
    );
    assert!(
        s.contains("] second note"),
        "the second note is missing:\n{s}"
    );
    assert!(s.contains("! ["), "neither note carries a date:\n{s}");
}

/// The regression the date above can introduce: a node with exactly one
/// note has to keep reading exactly as it did before `d390`, with no date in
/// front of it -- the same argument `f186` made for the lineage's anchor,
/// applied here.
#[test]
fn why_prints_a_single_note_with_no_date() {
    let c = Sandbox::new_seeded("one-note");
    c.ok(&["push", "A goal", "--why", "it is needed"]);
    c.ok(&["note", "1", "the only note"]);
    let s = c.ok(&["why", "1"]);
    assert!(s.contains("! the only note"), "{s}");
    assert!(
        !s.contains("! ["),
        "a single note must not carry a date:\n{s}"
    );
}

/// The JSON twin of the two tests above: `note` keeps naming the latest one,
/// nothing that reads that field breaks, and `notes` carries every one of
/// them in the order they were written (`d390`).
#[test]
fn the_json_carries_every_note_and_note_still_carries_the_last() {
    let c = Sandbox::new_seeded("json-notes");
    c.ok(&["push", "A goal", "--why", "it is needed"]);
    c.ok(&["note", "1", "first note"]);
    c.ok(&["note", "1", "second note"]);
    let s = c.ok(&["why", "1", "--json"]);
    let v: Value = serde_json::from_str(&s).unwrap();
    let notes = v["node"]["notes"].as_array().expect("notes is an array");
    assert_eq!(notes.len(), 2, "{v}");
    assert_eq!(notes[0]["note"], "first note", "{v}");
    assert_eq!(notes[1]["note"], "second note", "{v}");
    assert_eq!(
        v["node"]["note"], "second note",
        "note should still name the latest one:\n{v}"
    );
}

/// The JSON mirror of `without_full_the_ancestor_body_is_truncated` and
/// `full_prints_the_ancestor_body_whole`: `path`'s ancestor clips its `why`,
/// each `notes[].note` and its `outcome` the same way the prose does, under
/// the same `ANCESTOR_CLIP`, and `--full` leaves them whole. `node` never
/// clips, in either mode, because it is the one thing `why` was actually
/// asked about.
#[test]
fn path_clip_matches_the_prose_and_full_leaves_it_whole() {
    let c = seeded_with_long_bodies("json-ancestor-clip");
    let plain: Value = serde_json::from_str(&c.ok(&["why", "2", "--json"])).unwrap();
    let full = full_json(&c, "2");

    let why_plain = plain["path"][0]["why"].as_str().unwrap();
    assert!(
        why_plain.contains("anc-why-open"),
        "the start of the ancestor's why should survive the clip:\n{plain}"
    );
    assert!(
        !why_plain.contains("anc-why-close"),
        "the ancestor's why should have been clipped:\n{plain}"
    );
    assert!(
        why_plain.contains("..."),
        "a clipped why needs its own truncation mark:\n{plain}"
    );
    assert!(
        !plain["path"][0]["notes"][0]["note"]
            .as_str()
            .unwrap()
            .contains("anc-note-close"),
        "the ancestor's note should have been clipped:\n{plain}"
    );
    assert!(
        !plain["path"][0]["outcome"]
            .as_str()
            .unwrap()
            .contains("anc-outcome-close"),
        "the ancestor's outcome should have been clipped:\n{plain}"
    );

    assert!(
        full["path"][0]["why"]
            .as_str()
            .unwrap()
            .contains("anc-why-close"),
        "--full should carry the ancestor's why whole:\n{full}"
    );
    assert!(
        full["path"][0]["notes"][0]["note"]
            .as_str()
            .unwrap()
            .contains("anc-note-close"),
        "--full should carry the ancestor's note whole:\n{full}"
    );
    assert!(
        full["path"][0]["outcome"]
            .as_str()
            .unwrap()
            .contains("anc-outcome-close"),
        "--full should carry the ancestor's outcome whole:\n{full}"
    );

    assert!(
        plain["node"]["why"]
            .as_str()
            .unwrap()
            .contains("tgt-why-close"),
        "the requested node's own why must never clip:\n{plain}"
    );
}

/// Every handle -- `in_parallel`, and `node`'s `standing` and `open_then`
/// under `--full` -- carries exactly `alias`, `kind`, `state` and `title`,
/// nothing more and nothing less; a `born_here` handle carries those four
/// plus `blocks`, because the prose stars the ones that keep their parent
/// from closing.
#[test]
fn every_handle_carries_exactly_its_own_fields() {
    let c = Sandbox::new_seeded("handle-keys");
    c.ok(&["push", "Root", "--why", "root reason"]);
    c.ok(&[
        "add",
        "Sibling of the target, still open",
        "--parent",
        "1",
        "--why",
        "sibling reason",
    ]);
    c.ok(&[
        "add",
        "The target node",
        "--parent",
        "1",
        "--why",
        "target reason",
    ]);
    c.ok(&[
        "add",
        "Child of the target, still open",
        "--parent",
        "3",
        "--why",
        "child reason",
        "--blocks",
    ]);
    c.ok(&[
        "decide",
        "Decision under the target",
        "--parent",
        "3",
        "--reason",
        "decision reason",
    ]);

    let v = full_json(&c, "3");

    let keys_of = |h: &Value| -> BTreeSet<String> {
        h.as_object()
            .unwrap_or_else(|| panic!("not an object: {h}"))
            .keys()
            .cloned()
            .collect()
    };
    let handle_keys: BTreeSet<String> = ["alias", "kind", "state", "title"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let born_here_keys: BTreeSet<String> = ["alias", "kind", "state", "title", "blocks"]
        .into_iter()
        .map(str::to_string)
        .collect();

    let siblings = v["in_parallel"].as_array().unwrap();
    assert!(
        !siblings.is_empty(),
        "the fixture should carry an open sibling:\n{v}"
    );
    for h in siblings {
        assert_eq!(
            keys_of(h),
            handle_keys,
            "in_parallel carries the wrong keys:\n{v}"
        );
    }

    let standing = v["node"]["standing"].as_array().unwrap();
    assert!(
        !standing.is_empty(),
        "the fixture should carry a standing decision:\n{v}"
    );
    for h in standing {
        assert_eq!(
            keys_of(h),
            handle_keys,
            "standing carries the wrong keys:\n{v}"
        );
    }

    let open_then = v["node"]["open_then"].as_array().unwrap();
    assert!(
        !open_then.is_empty(),
        "the fixture should carry an open_then sibling:\n{v}"
    );
    for h in open_then {
        assert_eq!(
            keys_of(h),
            handle_keys,
            "open_then carries the wrong keys:\n{v}"
        );
    }

    let born_here = v["born_here"].as_array().unwrap();
    assert_eq!(
        born_here.len(),
        2,
        "the fixture should carry two open children:\n{v}"
    );
    for h in born_here {
        assert_eq!(
            keys_of(h),
            born_here_keys,
            "born_here carries the wrong keys:\n{v}"
        );
    }
}

/// `t465`: `blockers` walks every step of the path **with the node itself
/// included**, using `blocking_of` rather than a flat `open_blockers` read
/// off the node alone. An ancestor further up that is still open and has its
/// own open blocker shows up here, blocker included; a step that already
/// closed answers empty, even with an open blocker left behind -- that is a
/// false close, not a debt, and `triage` is where that gets reported instead.
#[test]
fn blockers_reaches_an_open_ancestor_and_skips_a_closed_one() {
    let c = Sandbox::new_seeded("ancestor-blockers");
    c.ok(&["push", "Root", "--why", "root reason"]);
    c.ok(&[
        "add",
        "Ancestor still open",
        "--parent",
        "1",
        "--why",
        "ancestor reason",
    ]);
    c.ok(&[
        "add",
        "Blocks the open ancestor",
        "--parent",
        "2",
        "--why",
        "blocker reason",
        "--blocks",
    ]);
    c.ok(&[
        "add",
        "Closed ancestor step",
        "--parent",
        "2",
        "--why",
        "closed reason",
    ]);
    c.ok(&[
        "add",
        "Blocks the closed ancestor",
        "--parent",
        "4",
        "--why",
        "blocker reason",
        "--blocks",
    ]);
    c.ok(&["done", "4", "closed anyway", "--force"]);
    c.ok(&[
        "add",
        "The queried node",
        "--parent",
        "4",
        "--why",
        "target reason",
    ]);

    let v: Value = serde_json::from_str(&c.ok(&["why", "6", "--json"])).unwrap();
    let blockers = v["blockers"].as_array().unwrap();
    assert_eq!(blockers.len(), 1, "{v}");
    assert_eq!(blockers[0]["blocked"], "t2", "{v}");
    let until: Vec<String> = blockers[0]["until"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["alias"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(until, vec!["t3"], "{v}");
    assert!(
        blockers.iter().all(|b| b["blocked"] != "t4"),
        "a closed step must not appear in blockers, even with an open blocker of its own:\n{v}"
    );
}

/// Parses the aliases a prose block lists after its header line, up to the
/// next blank line: one alias per line, the first token once a leading `*`
/// (born here's blocking-marker) is skipped.
fn prose_aliases_after(s: &str, header: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in s.lines() {
        if line.trim_start().starts_with(header) {
            inside = true;
            continue;
        }
        if inside {
            if line.trim().is_empty() {
                break;
            }
            let mut words = line.split_whitespace();
            let mut tok = words.next().expect("a listed line names an alias");
            if tok == "*" {
                tok = words.next().expect("a starred line still names an alias");
            }
            out.push(tok.to_string());
        }
    }
    out
}

/// Parses every "`<alias>` does not close until these close (`n`):" block:
/// the blocked step's own alias, paired with the aliases listed under it.
fn prose_blockers(s: &str) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    let lines: Vec<&str> = s.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if let Some(at) = trimmed.find(" does not close until these close (") {
            let blocked = trimmed[..at].to_string();
            let mut until = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                let alias = lines[i]
                    .split_whitespace()
                    .next()
                    .expect("a listed line names an alias")
                    .to_string();
                until.push(alias);
                i += 1;
            }
            out.push((blocked, until));
        }
        i += 1;
    }
    out
}

/// One tree that carries every corner `prose_and_json_name_exactly_the_same_aliases`
/// checks at once: an open sibling of the target and a closed one, an open
/// child that blocks and one that does not and one that is closed, and a
/// blocker at two different steps of the path -- the ancestor and the target
/// itself.
fn seeded_for_the_prose_and_json_check(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&["push", "Root", "--why", "root reason"]);
    c.ok(&[
        "add",
        "Ancestor",
        "--parent",
        "1",
        "--why",
        "ancestor reason",
    ]);
    c.ok(&[
        "add",
        "Blocks the ancestor",
        "--parent",
        "2",
        "--why",
        "blocker reason",
        "--blocks",
    ]);
    c.ok(&[
        "add",
        "The target node",
        "--parent",
        "2",
        "--why",
        "target reason",
    ]);
    c.ok(&[
        "add",
        "Open sibling of the target",
        "--parent",
        "2",
        "--why",
        "sibling reason",
    ]);
    c.ok(&[
        "add",
        "Closed sibling of the target",
        "--parent",
        "2",
        "--why",
        "sibling reason",
    ]);
    c.ok(&["done", "6", "settled"]);
    c.ok(&[
        "add",
        "Open child of the target, blocks",
        "--parent",
        "4",
        "--why",
        "child reason",
        "--blocks",
    ]);
    c.ok(&[
        "add",
        "Open child of the target, no blocks",
        "--parent",
        "4",
        "--why",
        "child reason",
    ]);
    c.ok(&[
        "add",
        "Closed child of the target",
        "--parent",
        "4",
        "--why",
        "child reason",
    ]);
    c.ok(&["done", "9", "settled"]);
    c
}

/// The test that would have caught `blockers` answering a different question
/// than "does not close until these close" does (`t465`, `f440`): every alias
/// the prose lists under "In parallel", "Born here and still open" and each
/// "does not close until these close" has to be exactly the set of aliases
/// the JSON's `in_parallel`, `born_here` and `blockers[].until` carry.
#[test]
fn prose_and_json_name_exactly_the_same_aliases() {
    let c = seeded_for_the_prose_and_json_check("prose-json-check");
    let prose = c.ok(&["why", "4"]);
    let v: Value = serde_json::from_str(&c.ok(&["why", "4", "--json"])).unwrap();

    let siblings_prose = prose_aliases_after(&prose, "In parallel, still open (");
    let siblings_json: Vec<String> = v["in_parallel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["alias"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(siblings_prose, siblings_json, "{prose}\n{v}");
    assert_eq!(siblings_prose, vec!["t3", "t5"], "{prose}");

    let born_here_prose = prose_aliases_after(&prose, "Born here and still open (");
    let born_here_json: Vec<String> = v["born_here"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["alias"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(born_here_prose, born_here_json, "{prose}\n{v}");
    assert_eq!(born_here_prose, vec!["t7", "t8"], "{prose}");

    let blockers_prose = prose_blockers(&prose);
    let blockers_json: Vec<(String, Vec<String>)> = v["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            (
                b["blocked"].as_str().unwrap().to_string(),
                b["until"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| h["alias"].as_str().unwrap().to_string())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(blockers_prose, blockers_json, "{prose}\n{v}");
    assert_eq!(
        blockers_prose,
        vec![
            ("t2".to_string(), vec!["t3".to_string()]),
            ("t4".to_string(), vec!["t7".to_string()]),
        ],
        "{prose}"
    );
}

// ---------------------------------------------------------------------------
// `f549`: a rule's arms reach the JSON of every step of the path, not only
// the node actually asked about.
// ---------------------------------------------------------------------------

/// `f549`'s own direct case: an armed rule ancestor carries its arm in
/// `why --json`'s path, and a judged one carries `"arms": []` rather than
/// leaving the key out.
#[test]
fn a_rule_ancestors_arms_reach_the_json_path_step() {
    let c = Sandbox::new_seeded("path-step-arms");
    c.ok(&["add", "Armed rule", "--type", "rule", "--why", "reason"]); // r1
    c.ok(&["arm", "1", "cargo test", "--dir", "."]);
    c.ok(&["add", "Judged rule", "--type", "rule", "--why", "reason"]); // r2
    c.ok(&[
        "add",
        "Child of the armed rule",
        "--parent",
        "1",
        "--why",
        "reason",
    ]); // t3
    c.ok(&[
        "add",
        "Child of the judged rule",
        "--parent",
        "2",
        "--why",
        "reason",
    ]); // t4

    let armed: Value = serde_json::from_str(&c.ok(&["why", "3", "--json"])).unwrap();
    let arms = armed["path"][0]["arms"].as_array().expect("arms is a list");
    assert_eq!(arms.len(), 1, "{armed}");
    assert_eq!(arms[0]["dir"], ".", "{armed}");
    assert_eq!(arms[0]["command"], "cargo test", "{armed}");

    let judged: Value = serde_json::from_str(&c.ok(&["why", "4", "--json"])).unwrap();
    assert_eq!(judged["path"][0]["arms"], serde_json::json!([]), "{judged}");
}

/// The blocks of `why`'s prose, keyed by alias: everything from that step's
/// own alias line up to the next step's, or to the end of the output for the
/// last one. `render.rs` prints each alias line as `"  {:<6}{}"`, so the
/// marker is the same padding, and this is what lets the parity checks below
/// read each step's lines without re-parsing the whole render loop.
fn step_blocks<'a>(prose: &'a str, aliases: &[&str]) -> Vec<(String, Vec<&'a str>)> {
    let lines: Vec<&str> = prose.lines().collect();
    let starts: Vec<usize> = aliases
        .iter()
        .map(|alias| {
            let marker = format!("  {alias:<6}");
            lines
                .iter()
                .position(|l| l.starts_with(&marker))
                .unwrap_or_else(|| panic!("missing step for {alias} in:\n{prose}"))
        })
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(i, &begin)| {
            let end = starts.get(i + 1).copied().unwrap_or(lines.len());
            (aliases[i].to_string(), lines[begin..end].to_vec())
        })
        .collect()
}

/// The rule lines of one step's block: `Some(arms)` -- empty for a judged
/// rule -- when the block carries either an `armed in` line or the `judged:`
/// one, `None` for a step that is not a rule at all.
fn parse_arms_lines(block: &[&str]) -> Option<Vec<(String, String)>> {
    let mut arms = Vec::new();
    let mut is_rule = false;
    for l in block {
        let t = l.trim();
        if t == "judged: no command verifies it" {
            is_rule = true;
        }
        if let Some(rest) = t.strip_prefix("armed in ") {
            is_rule = true;
            let cut = rest.find("/: ").expect("armed in <dir>/: <command>");
            let command = rest[cut + 3..].trim_end_matches(" [unreviewed]");
            arms.push((rest[..cut].to_string(), command.to_string()));
        }
    }
    is_rule.then_some(arms)
}

/// The `judged against` lines of one step's block: the alias named right
/// after the prefix, and whether it carries a `[state]` mark. The sentence
/// and its date are not parsed here: what the mark says is the business of
/// `against_marks_a_target_that_closed_or_was_abandoned_and_leaves_an_open_one_bare`
/// in `against.rs`.
fn parse_against_lines(block: &[&str]) -> Vec<(String, bool)> {
    block
        .iter()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("judged against ")?;
            let colon = rest.find(':')?;
            let head = &rest[..colon];
            Some(match head.split_once(' ') {
                Some((alias, _mark)) => (alias.to_string(), true),
                None => (head.to_string(), false),
            })
        })
        .collect()
}

/// The aliases after a `standing (n): ` or `open then (n): ` line in one
/// step's block, `None` when the block carries neither -- which is what an
/// empty list looks like in prose, since `print_full_of` only prints the
/// line at all once it has something to say.
fn parse_full_list(block: &[&str], prefix: &str) -> Option<Vec<String>> {
    block.iter().find_map(|l| {
        let rest = l.trim().strip_prefix(prefix)?;
        let after_count = rest.split_once("): ")?.1;
        Some(after_count.split(", ").map(str::to_string).collect())
    })
}

/// One tree whose path to the node asked about crosses, as ancestors: an
/// armed rule (`r1`), a rule with no arm that also carries a standing
/// decision and a sibling open at its own birth (`r3`), and a decision
/// (`d6`) with a birth declaration against a rule abandoned afterward and a
/// late one against a rule that stays open.
fn seeded_for_arms_and_against_parity(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&[
        "add",
        "Root rule, armed",
        "--type",
        "rule",
        "--why",
        "root reason",
    ]); // r1
    c.ok(&["arm", "1", "cargo test", "--dir", "."]);
    c.ok(&[
        "add",
        "Sibling born before r3, stays open",
        "--parent",
        "1",
        "--why",
        "sibling reason",
    ]); // t2
    c.ok(&[
        "add",
        "Child rule, judged",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "child rule reason",
    ]); // r3
    c.ok(&[
        "add",
        "Rule target, abandoned later",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "rule target reason",
    ]); // r4
    c.ok(&[
        "add",
        "Rule target, stays open",
        "--parent",
        "1",
        "--type",
        "rule",
        "--why",
        "rule target reason 2",
    ]); // r5
    c.ok(&[
        "decide",
        "Decision under r3",
        "--parent",
        "3",
        "--reason",
        "because",
        "--against",
        "r4: the write path stays local",
    ]); // d6
    c.ok(&[
        "declare",
        "6",
        "--against",
        "r5: nothing on the write path calls the network",
    ]);
    c.ok(&["abandon", "4", "no longer applies"]);
    c.ok(&[
        "add",
        "The target node",
        "--parent",
        "6",
        "--why",
        "target reason",
    ]); // t7
    c
}

/// `prose_and_json_name_exactly_the_same_aliases` compares what `why` names
/// after the path. This is the same check over what it prints on each step
/// of the path and on the node itself: a rule's `arms`, a decision's
/// `against`, alias and mark alike, and under `--full` the `standing` and
/// `open_then` of every step. `f549` was a gap exactly here that nothing
/// caught.
#[test]
fn prose_and_json_agree_on_arms_against_standing_and_open_then() {
    let c = seeded_for_arms_and_against_parity("arms-against-parity");
    let aliases = ["r1", "r3", "d6", "t7"];

    let full_prose = c.ok(&["why", "7", "--full"]);
    let full_json: Value = serde_json::from_str(&c.ok(&["why", "7", "--full", "--json"])).unwrap();
    let full_steps: Vec<Value> = full_json["path"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .chain(std::iter::once(full_json["node"].clone()))
        .collect();
    let full_blocks = step_blocks(&full_prose, &aliases);

    for (i, (alias, block)) in full_blocks.iter().enumerate() {
        let step = &full_steps[i];
        assert_eq!(step["alias"], alias.as_str(), "{full_json}");

        match parse_arms_lines(block) {
            Some(prose_arms) => {
                let json_arms: Vec<(String, String)> = step["arms"]
                    .as_array()
                    .unwrap_or_else(|| panic!("{alias} should carry arms in JSON:\n{full_json}"))
                    .iter()
                    .map(|e| {
                        (
                            e["dir"].as_str().unwrap().to_string(),
                            e["command"].as_str().unwrap().to_string(),
                        )
                    })
                    .collect();
                assert_eq!(prose_arms, json_arms, "{alias}:\n{full_prose}\n{full_json}");
            }
            None => assert!(
                step.get("arms").is_none(),
                "{alias} should carry no arms key:\n{full_json}"
            ),
        }

        let prose_against = parse_against_lines(block);
        if prose_against.is_empty() {
            assert!(
                step.get("against").is_none() || step["against"].as_array().unwrap().is_empty(),
                "{alias} should carry no declaration:\n{full_json}"
            );
        } else {
            let json_against: Vec<(String, bool)> = step["against"]
                .as_array()
                .unwrap_or_else(|| panic!("{alias} should carry against in JSON:\n{full_json}"))
                .iter()
                .map(|e| {
                    (
                        e["node"].as_str().unwrap().to_string(),
                        e["state"].as_str() != Some("active"),
                    )
                })
                .collect();
            assert_eq!(
                prose_against, json_against,
                "{alias}:\n{full_prose}\n{full_json}"
            );
        }

        for (prefix, field) in [("standing (", "standing"), ("open then (", "open_then")] {
            let json_list: Vec<String> = step[field]
                .as_array()
                .unwrap_or_else(|| {
                    panic!("{alias} should carry {field} under --full:\n{full_json}")
                })
                .iter()
                .map(|h| h["alias"].as_str().unwrap().to_string())
                .collect();
            let prose_list = parse_full_list(block, prefix).unwrap_or_default();
            assert_eq!(
                prose_list, json_list,
                "{alias} {field}:\n{full_prose}\n{full_json}"
            );
        }
    }

    // Without `--full`: the rule steps still carry `arms` on both sides, and
    // no step -- the decision included -- carries `against` in either one.
    let plain_prose = c.ok(&["why", "7"]);
    let plain_json: Value = serde_json::from_str(&c.ok(&["why", "7", "--json"])).unwrap();
    let plain_steps: Vec<Value> = plain_json["path"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .chain(std::iter::once(plain_json["node"].clone()))
        .collect();
    let plain_blocks = step_blocks(&plain_prose, &aliases);

    for (i, (alias, block)) in plain_blocks.iter().enumerate() {
        let step = &plain_steps[i];
        match parse_arms_lines(block) {
            Some(prose_arms) => {
                let json_arms: Vec<(String, String)> = step["arms"]
                    .as_array()
                    .unwrap_or_else(|| {
                        panic!("{alias} should carry arms without --full too:\n{plain_json}")
                    })
                    .iter()
                    .map(|e| {
                        (
                            e["dir"].as_str().unwrap().to_string(),
                            e["command"].as_str().unwrap().to_string(),
                        )
                    })
                    .collect();
                assert_eq!(
                    prose_arms, json_arms,
                    "{alias}:\n{plain_prose}\n{plain_json}"
                );
            }
            None => assert!(step.get("arms").is_none(), "{alias}:\n{plain_json}"),
        }

        assert!(
            parse_against_lines(block).is_empty(),
            "{alias} leaked a declaration without --full:\n{plain_prose}"
        );
        assert!(
            step.get("against").is_none(),
            "{alias} leaked against without --full:\n{plain_json}"
        );
    }
}
