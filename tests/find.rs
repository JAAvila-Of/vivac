//! `find` — text search over the tree.
//!
//! `PILLARS.md` budgets text search at under 100 ms, and nothing implemented
//! it: a ceiling with no floor under it, the same class of unchecked claim as
//! the test count that lied and the minimum toolchain nobody verified.
//!
//! What made it urgent is that searching is the main read of a memory, and a
//! memory you cannot search is a folder. So the search has to reach the
//! fields that carry the meaning -- `why`, the note, the outcome -- and not
//! just the titles, and it has to reach closed nodes, because what you look
//! for months later is usually finished.

mod common;
use common::Sandbox;

/// A tree with the same words spread across different fields, so a test can
/// tell which field a hit came from.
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
        "a malformed one does not fail loudly, it silently does not count",
        "--type",
        "task",
    ]);
    c.ok(&[
        "add",
        "The sandbox named its directory from the clock",
        "--why",
        "unique by luck rather than by construction",
        "--type",
        "finding",
    ]);
    c
}

#[test]
fn a_word_in_the_title_is_found() {
    let c = seeded("title");
    let s = c.ok(&["find", "sandbox"]);
    assert!(s.contains("The sandbox named its directory"), "{s}");
}

/// The reason is where the content lives. A search that only reads titles
/// finds the label and misses the thinking.
#[test]
fn a_word_only_in_the_why_is_found() {
    let c = seeded("why");
    let s = c.ok(&["find", "malformed"]);
    assert!(s.contains("Guard the commit messages"), "{s}");
}

#[test]
fn a_word_only_in_a_note_is_found() {
    let c = seeded("note");
    c.ok(&["note", "t2", "the fixtures live under tests/data"]);
    let s = c.ok(&["find", "fixtures"]);
    assert!(s.contains("Guard the commit messages"), "{s}");
}

/// `f389`: a second note used to overwrite the first everywhere, taking 84
/// notes out of reach of `find` on the real tree. The old note has to stay
/// searchable once a newer one arrives (`d390`).
#[test]
fn a_word_only_in_an_old_note_is_still_found() {
    let c = seeded("old-note");
    c.ok(&["note", "t2", "the fixtures live under tests/data"]);
    c.ok(&["note", "t2", "a correction that names none of that"]);
    let s = c.ok(&["find", "fixtures"]);
    assert!(s.contains("Guard the commit messages"), "{s}");
}

/// A term that lives in two different notes on the same node is still one
/// hit on one field: `find` names `note` once per hit, never once per note
/// that happened to contain it.
#[test]
fn a_term_in_two_notes_prints_the_note_field_once() {
    let c = seeded("dup-note");
    c.ok(&["note", "t2", "the fixtures live under tests/data"]);
    c.ok(&["note", "t2", "a reminder that fixtures still live there"]);
    let s = c.ok(&["find", "fixtures"]);
    assert_eq!(
        s.matches("note:").count(),
        1,
        "the note field printed once per note instead of once per hit:\n{s}"
    );
}

/// What you look for months later is usually finished. A search that stopped
/// at the open fronts would be a to-do list, not a memory.
#[test]
fn a_closed_node_is_still_found() {
    let c = seeded("closed");
    c.ok(&["done", "t2", "the guard runs on every pull request"]);
    let s = c.ok(&["find", "malformed"]);
    assert!(s.contains("Guard the commit messages"), "{s}");
}

#[test]
fn the_outcome_is_searched_too() {
    let c = seeded("outcome");
    c.ok(&["done", "t2", "it runs on every pull request now"]);
    let s = c.ok(&["find", "pull"]);
    assert!(s.contains("Guard the commit messages"), "{s}");
}

/// Every term has to appear. Otherwise a second word widens the search
/// instead of narrowing it, which is the opposite of what typing more means.
#[test]
fn every_term_has_to_appear() {
    let c = seeded("terms");
    let both = c.ok(&["find", "guard messages"]);
    assert!(both.contains("Guard the commit messages"), "{both}");
    let one_missing = c.ok(&["find", "guard bicycle"]);
    assert!(
        !one_missing.contains("Guard the commit messages"),
        "a term that appears nowhere still matched:\n{one_missing}"
    );
}

#[test]
fn case_does_not_matter() {
    let c = seeded("case");
    let s = c.ok(&["find", "SANDBOX"]);
    assert!(s.contains("The sandbox named its directory"), "{s}");
}

// `f577`/`f442`/`f543` — the same defect, found three times: search folded
// case but not diacritics, so `dueno` and `dueño` searched near-disjoint
// halves of a real tree. `fold` (`src/render.rs`) is the single recipe all
// three call sites share; these prove it end to end, through the CLI.

/// A word typed without its accent finds text written with one. Real trees
/// mix both spellings of the same word depending on the keyboard that typed
/// it, and neither can leave the other unreachable.
#[test]
fn a_query_without_the_accent_finds_text_written_with_one() {
    let c = seeded("fold-no-accent");
    c.ok(&[
        "add",
        "Contact the repository dueño",
        "--why",
        "an unrelated reason",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "dueno"]);
    assert!(s.contains("Contact the repository dueño"), "{s}");
}

/// The other direction: a query typed with the accent finds text written
/// without one.
#[test]
fn a_query_with_the_accent_finds_text_written_without_one() {
    let c = seeded("fold-with-accent");
    c.ok(&[
        "add",
        "The process with no dueno assigned",
        "--why",
        "an unrelated reason",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "due\u{00f1}o"]); // `dueño`
    assert!(s.contains("The process with no dueno assigned"), "{s}");
}

/// Case and accent fold together: an upper-cased, accented query still finds
/// lower-cased, unaccented text.
#[test]
fn an_upper_cased_accented_query_still_folds() {
    let c = seeded("fold-case-and-accent");
    c.ok(&[
        "add",
        "El \u{e1}rbol del proyecto", // `árbol`
        "--why",
        "an unrelated reason",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "arbol"]);
    assert!(s.contains("rbol del proyecto"), "{s}");
    let s = c.ok(&["find", "\u{c1}RBOL"]); // `ÁRBOL`
    assert!(s.contains("rbol del proyecto"), "{s}");
}

/// A precomposed `é` (U+00E9) and a decomposed `e` followed by a combining
/// acute accent (U+0301) look identical and are not: a search that told them
/// apart would silently split a tree between two keyboards. Both directions
/// hold.
#[test]
fn decomposed_and_precomposed_accents_find_each_other() {
    let c = seeded("fold-nfd");
    c.ok(&[
        "add",
        "Buy caf\u{e9} beans", // precomposed `é`
        "--why",
        "an unrelated reason",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "cafe\u{301}"]); // decomposed e + acute
    assert!(s.contains("Buy caf\u{e9} beans"), "{s}");

    c.ok(&[
        "add",
        "Buy cafe\u{301} beans", // decomposed e + acute
        "--why",
        "another unrelated reason",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "caf\u{e9}"]); // precomposed query
    assert!(s.contains("Buy cafe\u{301} beans"), "{s}");
}

/// `snippet` centres the window on the hit, not on the start of the field --
/// this held before folding and still has to hold with multibyte accented
/// characters ahead of the hit, where a byte offset and a char offset first
/// start to disagree. A landmark word at each end, far outside the window,
/// proves the snippet reaches neither: it found the hit in the middle.
#[test]
fn the_snippet_centres_on_the_hit_past_multibyte_accents() {
    let c = seeded("fold-snippet");
    let lead = "\u{f1}\u{e9}\u{e1}\u{fc}\u{e7} filler word ".repeat(10); // `ñéáüç`...
    let trail = " filler word".repeat(10);
    let long_why = format!("zzzfrontword {lead}zzzneedle{trail} zzzendword");
    c.ok(&[
        "add",
        "Something with a long accented reason",
        "--why",
        &long_why,
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "zzzneedle", "--json"]);
    assert!(s.contains("zzzneedle"), "{s}");
    assert!(
        !s.contains("zzzfrontword"),
        "the snippet reached back to the start of the field:\n{s}"
    );
    assert!(
        !s.contains("zzzendword"),
        "the snippet reached the end of the field:\n{s}"
    );
}

/// A hit with no lineage is a line of text. The whole product is the edge.
#[test]
fn the_lineage_travels_with_the_hit() {
    let c = seeded("lineage");
    let s = c.ok(&["find", "malformed"]);
    assert!(s.contains("via"), "no lineage:\n{s}");
    assert!(s.contains("g1"), "the lineage does not name the goal:\n{s}");
}

/// A result you cannot judge is noise: the hit says where it matched.
#[test]
fn it_says_where_the_hit_came_from() {
    let c = seeded("field");
    let s = c.ok(&["find", "malformed"]);
    assert!(s.contains("why:"), "it did not name the field:\n{s}");
    assert!(s.contains("malformed"), "it did not show the text:\n{s}");
}

#[test]
fn nothing_matching_says_so_and_is_not_an_error() {
    let c = seeded("empty");
    let (s, code) = c.run(&["find", "bicycle"]);
    assert_eq!(code, 0, "{s}");
    assert!(s.to_lowercase().contains("nothing"), "{s}");
}

#[test]
fn find_without_a_query_is_a_usage_error() {
    let c = seeded("usage");
    let (s, code) = c.run(&["find"]);
    assert_eq!(code, 2, "{s}");
    assert!(s.contains("usage"), "{s}");
}

#[test]
fn the_json_twin_carries_the_hits_and_says_where_they_matched() {
    let c = seeded("json");
    let s = c.ok(&["find", "malformed", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&s).expect("the payload is not JSON");
    let hit = &v[0];
    assert!(hit["lineage"].is_array(), "{s}");
    let matched = hit["matched"]
        .as_object()
        .unwrap_or_else(|| panic!("matched is not an object, it is a list of field names: {s}"));
    let why = matched["why"]
        .as_str()
        .unwrap_or_else(|| panic!("matched has no why fragment: {s}"));
    assert!(why.contains("malformed"), "{s}");
}

/// A hit carries only the six fields a handle needs: `alias`, `kind`,
/// `state`, `title`, `lineage`, `matched`. Everything else -- `why`, `note`,
/// `outcome`, the twelve bookkeeping fields `json_node` also carries -- comes
/// from `why` on the alias, not from the hit itself.
#[test]
fn a_hit_has_exactly_the_six_handle_fields() {
    let c = seeded("keys");
    let s = c.ok(&["find", "malformed", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&s).expect("the payload is not JSON");
    let hit = v[0].as_object().expect("a hit is not an object");
    let mut keys: Vec<&str> = hit.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["alias", "kind", "lineage", "matched", "norms", "state", "title"],
        "{s}"
    );
}

/// The JSON carries the fragment `snippet` produces, not the whole field. A
/// `why` far wider than `snippet`'s window, with a rare word at each end,
/// proves it: the word at the front is what the query hit, and the word at
/// the far end should never reach the payload.
#[test]
fn the_json_snippet_does_not_carry_the_whole_field() {
    let c = seeded("snippet");
    let padding = "filler word ".repeat(12);
    let long_why = format!("zzzfrontword {padding}zzzendword");
    c.ok(&[
        "add",
        "Something with a long reason",
        "--why",
        &long_why,
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "zzzfrontword", "--json"]);
    assert!(s.contains("zzzfrontword"), "{s}");
    assert!(!s.contains("zzzendword"), "{s}");
}

/// The title is not repeated as a reason line in the prose, but the JSON is
/// data, not rendering: a title hit has to name `title` inside `matched` or
/// an agent cannot tell a title hit from a `why` hit.
#[test]
fn a_title_hit_names_the_title_in_matched() {
    let c = seeded("title-match");
    let s = c.ok(&["find", "sandbox", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&s).expect("the payload is not JSON");
    let hit = &v[0];
    assert_eq!(
        hit["title"],
        "The sandbox named its directory from the clock"
    );
    assert!(hit["matched"]["title"].is_string(), "{s}");
}

/// `find --everywhere` — the registry-wide fan-out (`d273`). `--everywhere`
/// reads the registry instead of the tree underfoot, so proving it needs
/// two or more projects sharing one `VIVAC_HOME`, which is what
/// `Sandbox::new_seeded_in` is for.
fn project_name(c: &Sandbox) -> String {
    c.0.file_name().unwrap().to_string_lossy().into_owned()
}

/// Pushes one node and registers the project.
///
/// Registration is a side effect of *using* a project (`t265`), and the
/// push that seeds a fresh store cannot trigger its own: at the moment it
/// runs, the event it is about to write is not on disk yet, so there is no
/// first event id to key the registry by. The `stack` after it is the
/// first command that finds one.
fn seed(c: &Sandbox, title: &str, why: &str) {
    c.ok(&["push", title, "--why", why]);
    c.ok(&["stack"]);
}

#[test]
fn a_query_matching_in_two_projects_shows_both_with_their_own_names() {
    let a = Sandbox::new_seeded("ew-both-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );
    let b = Sandbox::new_seeded_in("ew-both-b", a.global_home());
    seed(&b, "Guard the release notes", "the version was a hand edit");
    let (name_a, name_b) = (project_name(&a), project_name(&b));

    let s = b.ok(&["find", "hand edit", "--everywhere"]);

    assert!(s.contains(&name_a), "{s}");
    assert!(s.contains(&name_b), "{s}");
    assert!(s.contains("Ship the release apparatus"), "{s}");
    assert!(s.contains("Guard the release notes"), "{s}");
}

#[test]
fn a_query_matching_in_one_project_only_prints_that_project() {
    let a = Sandbox::new_seeded("ew-one-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );
    let b = Sandbox::new_seeded_in("ew-one-b", a.global_home());
    seed(
        &b,
        "Guard the commit messages",
        "a malformed one does not fail loudly",
    );
    let (name_a, name_b) = (project_name(&a), project_name(&b));

    let s = b.ok(&["find", "apparatus", "--everywhere"]);

    assert!(s.contains(&name_a), "{s}");
    assert!(
        !s.contains(&name_b),
        "the project with no hit was printed anyway:\n{s}"
    );
}

#[test]
fn everywhere_hits_carry_the_six_keys_plus_project() {
    let a = Sandbox::new_seeded("ew-keys-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );

    let s = a.ok(&["find", "apparatus", "--everywhere", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&s).expect("the payload is not JSON");
    let hit = v[0].as_object().expect("a hit is not an object");
    let mut keys: Vec<&str> = hit.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        ["alias", "kind", "lineage", "matched", "project", "state", "title"],
        "{s}"
    );
}

#[test]
fn everywhere_project_is_the_bare_directory_name_with_no_separator() {
    let a = Sandbox::new_seeded("ew-name-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );
    let name_a = project_name(&a);

    let s = a.ok(&["find", "apparatus", "--everywhere", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&s).expect("the payload is not JSON");
    let project = v[0]["project"].as_str().expect("project is not a string");

    assert_eq!(project, name_a, "{s}");
    assert!(!project.contains('/'), "{s}");
    assert!(!project.contains('\\'), "{s}");
}

#[test]
fn a_vanished_root_is_reported_and_the_others_still_answer() {
    let a = Sandbox::new_seeded("ew-gone-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );
    let b = Sandbox::new_seeded_in("ew-gone-b", a.global_home());
    seed(
        &b,
        "Guard the commit messages",
        "a malformed one does not fail loudly",
    );
    let name_a = project_name(&a);
    std::fs::remove_dir_all(&a.0).unwrap();

    let (s, code) = b.run(&["find", "commit", "--everywhere"]);

    assert_eq!(code, 0, "{s}");
    assert!(s.contains("Guard the commit messages"), "{s}");
    assert!(s.contains(&name_a), "the vanished root was not named:\n{s}");

    // `a`'s directory is already gone; `Sandbox::drop` swallows a second
    // attempt at removing it.
}

#[test]
fn an_empty_registry_says_nothing_matched() {
    let c = Sandbox::new_empty("ew-empty");

    let (s, code) = c.run(&["find", "anything", "--everywhere"]);

    assert_eq!(code, 0, "{s}");
    assert!(s.to_lowercase().contains("nothing"), "{s}");
}

#[test]
fn everywhere_works_from_a_directory_with_no_project_above_it() {
    let a = Sandbox::new_seeded("ew-nowhere-a");
    seed(
        &a,
        "Ship the release apparatus",
        "the version was a hand edit",
    );
    let outside = Sandbox::new_empty_in("ew-nowhere-outside", a.global_home());
    assert!(!outside.0.join(".vivac").exists());

    let (s, code) = outside.run(&["find", "apparatus", "--everywhere"]);

    assert_eq!(code, 0, "{s}");
    assert!(s.contains("Ship the release apparatus"), "{s}");
}

/// The constraint `d273` exists to guard: searching from one project must
/// never write inside another project's `.vivac/`. `allow_persist: false`
/// is the mechanism; this is what would catch it slipping.
#[test]
fn the_foreign_index_is_never_written() {
    let a = Sandbox::new_seeded("ew-guard-a");
    a.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "the version was a hand edit",
    ]);
    // Forces `a`'s derived index to exist: a plain read persists it on the
    // first load, and `push` above only ever loaded for a write.
    a.ok(&["stack"]);
    let index_path = a.0.join(".vivac").join("index");
    let before = std::fs::metadata(&index_path).expect("no index to guard");

    let outside = Sandbox::new_empty_in("ew-guard-outside", a.global_home());
    let s = outside.ok(&["find", "apparatus", "--everywhere"]);
    assert!(s.contains("Ship the release apparatus"), "{s}");

    let after = std::fs::metadata(&index_path).expect("the index disappeared");
    assert_eq!(before.len(), after.len(), "the foreign index changed size");
    assert_eq!(
        before.modified().unwrap(),
        after.modified().unwrap(),
        "the foreign index was rewritten"
    );
}

// `d362` — hits sort by field first, subtree size second, and recency only
// as the last tiebreak. The five tests below defend the three positions of
// that tuple and the two places the order has to hold: the JSON payload and
// the `--everywhere` fan-out.

/// The field a hit lands in outranks *both* how much tree it holds up and
/// how recent it is -- not recency alone. The why-hit node is the one with
/// two children hung off it, so it also has the larger subtree, and it is
/// the older of the two; the title-hit node is a newer, childless sibling.
/// If the field did not dominate, the second key -- subtree size -- would
/// put the why-hit node first on its own, and this would not catch it.
#[test]
fn a_title_hit_wins_over_a_why_hit() {
    let c = Sandbox::new_seeded("rank-field");
    c.ok(&[
        "push",
        "Foundational topic",
        "--why",
        "the widget carries the whole argument here",
    ]);
    c.ok(&[
        "add",
        "Support child one",
        "--parent",
        "1",
        "--why",
        "just support",
    ]);
    c.ok(&[
        "add",
        "Support child two",
        "--parent",
        "1",
        "--why",
        "just support",
    ]);
    c.ok(&[
        "add",
        "Widget in the headline",
        "--parent",
        "1",
        "--why",
        "no relation at all",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "widget"]);
    let title_hit = s
        .find("Widget in the headline")
        .expect("the title hit is missing");
    let why_hit = s
        .find("Foundational topic")
        .expect("the why hit is missing");
    assert!(
        title_hit < why_hit,
        "the title hit did not lead despite holding up less subtree and being newer:\n{s}"
    );
}

/// Within the same field, the node that holds up more tree wins over the
/// one that is merely newer. Two children are hung off the older node so
/// its subtree total is the larger of the two, and the newer, childless
/// node still has to come second.
#[test]
fn the_older_node_wins_with_more_subtree() {
    let c = Sandbox::new_seeded("rank-subtree");
    c.ok(&[
        "push",
        "Foundational item",
        "--why",
        "the gadget carries real weight",
    ]);
    c.ok(&[
        "add",
        "Support child one",
        "--parent",
        "1",
        "--why",
        "supporting detail",
    ]);
    c.ok(&[
        "add",
        "Support child two",
        "--parent",
        "1",
        "--why",
        "supporting detail",
    ]);
    c.ok(&[
        "add",
        "Fresh item",
        "--parent",
        "1",
        "--why",
        "a gadget appears here too",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "gadget"]);
    let more_subtree = s
        .find("Foundational item")
        .expect("the more-subtree hit is missing");
    let leaf_hit = s.find("Fresh item").expect("the leaf hit is missing");
    assert!(
        more_subtree < leaf_hit,
        "the node with more subtree did not lead:\n{s}"
    );
}

/// With the field and the subtree total tied, the later node wins: today's
/// behaviour, degraded to the last tiebreak. The two matching nodes are
/// siblings, both leaves, so a subtree total of zero ties them and only
/// recency can tell them apart -- a parent and its own child never tie,
/// since a parent's subtree always holds more than the child's.
#[test]
fn the_later_node_wins_when_field_and_subtree_are_equal() {
    let c = Sandbox::new_seeded("rank-recency");
    c.ok(&["push", "Root node", "--why", "an unrelated reason"]);
    c.ok(&[
        "add",
        "Alpha node",
        "--parent",
        "1",
        "--why",
        "the gizmo is mentioned here",
        "--type",
        "task",
    ]);
    c.ok(&[
        "add",
        "Beta node",
        "--parent",
        "1",
        "--why",
        "the gizmo is mentioned again",
        "--type",
        "task",
    ]);
    let s = c.ok(&["find", "gizmo"]);
    let later = s.find("Beta node").expect("the later hit is missing");
    let older = s.find("Alpha node").expect("the older hit is missing");
    assert!(later < older, "the later node did not lead:\n{s}");
}

/// `find --json` is a second reader of the same order `hits_for` builds, not
/// a second implementation of it. A search that spreads across two fields
/// and two subtree sizes proves the two never drift apart.
#[test]
fn json_hits_are_in_the_same_order_as_the_text_hits() {
    let c = Sandbox::new_seeded("rank-json-order");
    c.ok(&["push", "Alpha owl mention", "--why", "an unrelated reason"]);
    c.ok(&[
        "add",
        "Beta node",
        "--why",
        "an owl shows up only here",
        "--type",
        "task",
    ]);
    c.ok(&[
        "add",
        "Owl in the title here",
        "--why",
        "another unrelated reason",
        "--type",
        "task",
    ]);
    let text = c.ok(&["find", "owl"]);
    let json_text = c.ok(&["find", "owl", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json_text).expect("the payload is not JSON");
    // Compared by title, not by alias: a hit's alias also shows up inside
    // the "via <alias>" lineage line of any other hit under the same
    // parent, so searching the text for a bare alias can land on someone
    // else's line. A title never does.
    let titles: Vec<String> = v
        .as_array()
        .expect("the payload is not a list")
        .iter()
        .map(|h| h["title"].as_str().expect("a hit has no title").to_string())
        .collect();
    assert!(
        titles.len() >= 3,
        "need at least three hits to prove an order:\n{text}"
    );
    let mut by_position: Vec<(usize, &String)> = titles
        .iter()
        .map(|title| {
            (
                text.find(title.as_str())
                    .unwrap_or_else(|| panic!("{title} is missing from the text output:\n{text}")),
                title,
            )
        })
        .collect();
    by_position.sort_by_key(|(pos, _)| *pos);
    let text_order: Vec<&String> = by_position.into_iter().map(|(_, title)| title).collect();
    let json_order: Vec<&String> = titles.iter().collect();
    assert_eq!(
        json_order, text_order,
        "json and text disagree on order:\ntext:\n{text}\njson:\n{json_text}"
    );
}

/// `find --everywhere` (`d273`) fans the same search out over the registry;
/// the ordering rule has to travel with it inside each project's own
/// section, not just on the single-project path. Same inversion as
/// [`a_title_hit_wins_over_a_why_hit`]: the why-hit node carries the larger
/// subtree and is the older of the two, and the title-hit node still has to
/// lead.
#[test]
fn find_everywhere_has_the_same_order_inside_each_project() {
    let a = Sandbox::new_seeded("rank-everywhere");
    a.ok(&[
        "push",
        "Foundational topic",
        "--why",
        "the crocodile carries the whole argument here",
    ]);
    a.ok(&[
        "add",
        "Support child one",
        "--parent",
        "1",
        "--why",
        "just support",
    ]);
    a.ok(&[
        "add",
        "Support child two",
        "--parent",
        "1",
        "--why",
        "just support",
    ]);
    a.ok(&[
        "add",
        "Crocodile in the headline",
        "--parent",
        "1",
        "--why",
        "no relation at all",
        "--type",
        "task",
    ]);
    a.ok(&["stack"]);
    let s = a.ok(&["find", "crocodile", "--everywhere"]);
    let title_hit = s
        .find("Crocodile in the headline")
        .expect("the title hit is missing");
    let why_hit = s
        .find("Foundational topic")
        .expect("the why hit is missing");
    assert!(
        title_hit < why_hit,
        "the title hit did not lead inside the project despite holding up less subtree and being newer:\n{s}"
    );
}

// The norms of the branches a search lands on (`d4415`).

/// `g1` > `t2` > `t4`, with `c3` under
/// `t2` and `c5` under `g1`, and the focus on another root so the brief
/// carries none of them.
fn with_norms(name: &str) -> Sandbox {
    let c = Sandbox::new_seeded(name);
    c.ok(&["push", "Root goal", "--why", "seed"]);
    c.ok(&["push", "Release apparatus", "--why", "the work"]);
    c.norm_ok(&[
        "add",
        "Never ship by hand",
        "--parent",
        "t2",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    c.ok(&["push", "Apparatus tests", "--why", "below"]);
    c.norm_ok(&[
        "add",
        "Keep the root clean",
        "--parent",
        "g1",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    c.ok(&["push", "Elsewhere", "--why", "other", "--root"]);
    c
}

fn norms_of(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .flat_map(|hit| hit["norms"].as_array().unwrap().iter())
        .map(|n| n["alias"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn find_lists_the_norms_of_the_branches_it_found() {
    let c = with_norms("fn-lists");
    let out = c.ok(&["find", "apparatus"]);
    assert!(out.contains("NORMS ON THESE BRANCHES"), "{out}");
    assert!(
        out.contains("  c3     «Never ship by hand»   (under t2)"),
        "{out}"
    );
    assert!(
        out.contains("  c5     «Keep the root clean»   (under g1)"),
        "{out}"
    );
    // The block closes the answer, inside the frame.
    assert!(
        common::strip_frame(&out).trim_end().ends_with("(under g1)"),
        "{out}"
    );
}

#[test]
fn find_leaves_out_what_the_brief_brings() {
    let c = with_norms("fn-brief");
    c.ok(&["focus", "t2"]);
    let out = c.ok(&["find", "apparatus"]);
    assert!(!out.contains("NORMS ON THESE BRANCHES"), "{out}");
    let json: serde_json::Value =
        serde_json::from_str(&c.ok(&["find", "apparatus", "--json"])).unwrap();
    assert!(norms_of(&json).is_empty(), "{json}");
}

#[test]
fn find_never_brings_norms_of_closed_work() {
    let c = with_norms("fn-closed");
    c.ok(&["done", "t4", "finished"]);
    c.ok(&["done", "t2", "finished"]);
    let out = c.ok(&["find", "apparatus"]);
    assert!(!out.contains("Never ship by hand"), "{out}");
    assert!(out.contains("Keep the root clean"), "{out}");
}

#[test]
fn find_everywhere_brings_no_norms() {
    let c = with_norms("fn-everywhere");
    let out = c.ok(&["find", "apparatus", "--everywhere"]);
    assert!(!out.contains("NORMS ON THESE BRANCHES"), "{out}");
    assert!(!out.contains("Never ship by hand"), "{out}");
    let json = c.ok(&["find", "apparatus", "--everywhere", "--json"]);
    assert!(!json.contains("norms"), "{json}");
}

#[test]
fn find_without_norms_prints_as_today() {
    let c = seeded("fn-plain");
    let out = c.ok(&["find", "apparatus"]);
    assert!(!out.contains("NORMS"), "{out}");
    let json: serde_json::Value =
        serde_json::from_str(&c.ok(&["find", "apparatus", "--json"])).unwrap();
    for hit in json.as_array().unwrap() {
        assert_eq!(hit["norms"], serde_json::json!([]), "{json}");
    }
}

#[test]
fn find_json_names_each_norm_once_on_the_first_hit_that_reaches_it() {
    let c = with_norms("fn-json");
    let json: serde_json::Value =
        serde_json::from_str(&c.ok(&["find", "apparatus", "--json"])).unwrap();
    assert!(json.is_array(), "{json}");
    assert!(json.as_array().unwrap().len() >= 2, "{json}");
    let mut seen = norms_of(&json);
    seen.sort();
    assert_eq!(seen, ["c3", "c5"], "{json}");
    let first = json
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|hit| hit["norms"].as_array().unwrap().iter())
        .find(|n| n["alias"] == "c3")
        .unwrap();
    assert_eq!(
        first,
        &serde_json::json!({
            "alias": "c3",
            "title": "Never ship by hand",
            "under": {"alias": "t2", "title": "Release apparatus"},
        })
    );
}

#[test]
fn find_text_caps_the_norms_and_counts_the_rest() {
    let c = with_norms("fn-cap");
    for n in 0..5 {
        c.norm_ok(&[
            "add",
            &format!("Extra rule {n}"),
            "--parent",
            "t2",
            "--type",
            "constraint",
            "--why",
            "test",
        ]);
    }
    let out = c.ok(&["find", "apparatus"]);
    assert!(out.contains("  + 2 more   vivac rules"), "{out}");
    let json: serde_json::Value =
        serde_json::from_str(&c.ok(&["find", "apparatus", "--json"])).unwrap();
    assert_eq!(norms_of(&json).len(), 7, "{json}");
}
