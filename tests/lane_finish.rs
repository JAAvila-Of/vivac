//! `vivac lane finish`: the list it prints without writing, the code that
//! `--yes` has to repeat, and what finishing a lane closes and leaves alone.

mod common;
use common::Sandbox;
use std::path::{Path, PathBuf};

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository at `at` with one commit of its own.
fn repo(at: &Path) {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q"]);
    git(at, &["config", "user.email", "t@example.com"]);
    git(at, &["config", "user.name", "t"]);
    std::fs::write(at.join("README"), "first").unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-q", "-m", "first"]);
}

/// A commit of one new file in `at`, which has its own author.
fn commit(at: &Path, file: &str) {
    std::fs::write(at.join(file), file).unwrap();
    git(at, &["add", "."]);
    git(
        at,
        &[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            file,
        ],
    );
}

/// A tree planted in a folder of its own.
fn tree(name: &str) -> Sandbox {
    let s = Sandbox::new_empty(name);
    s.ok(&["init", "--yes"]);
    s
}

/// A folder outside `tree`, joined to it as a lane called `lane_name` once
/// `fill` has put whatever it holds in place.
fn lane(tree: &Sandbox, folder: &str, lane_name: &str, fill: impl FnOnce(&Path)) -> Sandbox {
    let lane = Sandbox::new_empty_in(folder, tree.global_home());
    fill(&lane.0);
    lane.ok(&[
        "init",
        "--yes",
        "--join",
        tree.0.to_str().unwrap(),
        "--lane-name",
        lane_name,
    ]);
    lane
}

/// The `id` the folder's own `.vivac/lane` names.
fn lane_id(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join(".vivac").join("lane")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["id"].as_str().unwrap().to_string()
}

fn events(tree: &Sandbox) -> Vec<serde_json::Value> {
    tree.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .collect()
}

/// The number of the node whose title is `title`.
fn num_of(tree: &Sandbox, title: &str) -> String {
    events(tree)
        .into_iter()
        .find(|e| e["payload"]["type"] == "node.created" && e["payload"]["title"] == title)
        .map(|e| e["payload"]["num"].as_u64().unwrap().to_string())
        .unwrap_or_else(|| panic!("no node titled {title}"))
}

/// Every `state.changed` the log holds for the node numbered `num`.
fn states_of(tree: &Sandbox, num: &str) -> Vec<String> {
    let id = events(tree)
        .into_iter()
        .find(|e| {
            e["payload"]["type"] == "node.created"
                && e["payload"]["num"].as_u64().unwrap().to_string() == num
        })
        .map(|e| e["payload"]["node"].as_str().unwrap().to_string())
        .unwrap();
    events(tree)
        .into_iter()
        .filter(|e| e["payload"]["type"] == "state.changed" && e["payload"]["node"] == id.as_str())
        .map(|e| e["payload"]["state"].as_str().unwrap().to_string())
        .collect()
}

fn finished_events(tree: &Sandbox) -> Vec<serde_json::Value> {
    events(tree)
        .into_iter()
        .filter(|e| e["payload"]["type"] == "lane.finished")
        .map(|e| e["payload"].clone())
        .collect()
}

/// The code on the list's `To finish it:` line.
fn code_in(out: &str) -> String {
    let line = out
        .lines()
        .find(|l| l.contains("To finish it:"))
        .unwrap_or_else(|| panic!("no `To finish it:` line:\n{out}"));
    let code = line.split_whitespace().last().unwrap().to_string();
    assert_eq!(code.len(), 8, "{line}");
    assert!(code.chars().all(|c| c.is_ascii_hexdigit()), "{line}");
    code
}

/// Lists, then finishes with the code that list printed.
fn finish(from: &Sandbox, lane: Option<&str>) -> String {
    let mut args = vec!["lane", "finish"];
    args.extend(lane);
    let list = from.ok(&args);
    let code = code_in(&list);
    args.extend(["--yes", code.as_str()]);
    from.ok(&args)
}

fn says(out: &str, sentence: &str) -> bool {
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains(sentence)
}

#[test]
fn the_list_writes_nothing() {
    let t = tree("lf-list");
    let b = lane(&t, "lf-list-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let log = std::fs::read(t.0.join(".vivac").join("events")).unwrap();
    let file = std::fs::read(b.0.join(".vivac").join("lane")).unwrap();

    let out = b.ok(&["lane", "finish"]);

    assert!(out.contains("Write the guide"), "{out}");
    assert!(
        out.contains("To finish it:  vivac lane finish docs --yes "),
        "{out}"
    );
    assert_eq!(
        std::fs::read(t.0.join(".vivac").join("events")).unwrap(),
        log
    );
    assert_eq!(
        std::fs::read(b.0.join(".vivac").join("lane")).unwrap(),
        file
    );
}

#[test]
fn yes_with_the_listed_code_closes_the_work_with_its_lane() {
    let t = tree("lf-yes");
    let b = lane(&t, "lf-yes-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    b.ok(&["push", "Draft the first page", "--why", "a step"]);
    b.ok(&["add", "Which tone", "--type", "question", "--why", "open"]);
    b.ok(&["park", &num_of(&t, "Which tone"), "later"]);

    let out = finish(&b, None);

    assert!(out.contains("To undo it:  vivac lane reopen docs"), "{out}");
    for title in ["Write the guide", "Draft the first page", "Which tone"] {
        let num = num_of(&t, title);
        assert_eq!(
            states_of(&t, &num).last().map(String::as_str),
            Some("with_lane"),
            "{title}"
        );
        assert!(out.contains(title), "{out}");
        let why = t.ok(&["why", &num]);
        assert!(why.contains("closed with its lane"), "{why}");
    }
    let done = finished_events(&t);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["lane"], lane_id(&b.0).as_str());
    assert_eq!(done[0]["closed"].as_array().unwrap().len(), 3);
    let file = std::fs::read_to_string(b.0.join(".vivac").join("lane")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&file).unwrap();
    assert_eq!(v["version"], 2, "{file}");
    assert!(v["finished"].is_string(), "{file}");
    assert_eq!(v["id"], lane_id(&b.0).as_str());
}

#[test]
fn yes_with_a_stale_code_closes_nothing_and_shows_the_new_list() {
    let t = tree("lf-stale");
    let b = lane(&t, "lf-stale-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let old = code_in(&b.ok(&["lane", "finish"]));
    b.ok(&["push", "Something new", "--why", "came up"]);
    let before = t.log();

    let (out, code) = b.run(&["lane", "finish", "--yes", &old]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains("Nothing was closed."), "{out}");
    assert!(out.contains("Something new"), "{out}");
    let new = code_in(&out);
    assert_ne!(new, old);
    assert!(
        !out.contains(&old),
        "the typed code was echoed back:\n{out}"
    );
    assert_eq!(t.log(), before, "a stale code wrote something");
}

#[test]
fn yes_without_a_code_is_a_usage_error_that_names_the_list() {
    let t = tree("lf-bare-yes");
    let b = lane(&t, "lf-bare-yes-lane", "docs", |_| {});
    let before = t.log();
    let (out, code) = b.run(&["lane", "finish", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("vivac lane finish"), "{out}");
    assert_eq!(t.log(), before);
}

#[test]
fn norms_born_in_the_lane_stay_in_force() {
    let t = tree("lf-norms");
    let b = lane(&t, "lf-norms-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let goal = num_of(&t, "Write the guide");
    b.ok(&[
        "add",
        "Pages stay short",
        "--type",
        "constraint",
        "--parent",
        &goal,
        "--why",
        "the owner said so",
    ]);
    b.ok(&[
        "decide",
        "Use plain words",
        "--reason",
        "readers",
        "--parent",
        &goal,
    ]);

    let out = finish(&b, None);

    for title in ["Pages stay short", "Use plain words"] {
        let num = num_of(&t, title);
        assert!(states_of(&t, &num).is_empty(), "{title} changed state");
    }
    assert!(!out.contains("Pages stay short"), "{out}");
    assert!(!out.contains("Use plain words"), "{out}");
}

#[test]
fn work_continuing_in_another_lane_stays_open() {
    let t = tree("lf-continues");
    let b = lane(&t, "lf-continues-lane", "docs", |_| {});
    let c = lane(&t, "lf-continues-other", "api", |_| {});
    b.ok(&["push", "Shared goal", "--why", "both lanes"]);
    b.ok(&["add", "Focused elsewhere", "--root", "--why", "seed"]);
    b.ok(&["add", "Only here", "--root", "--why", "seed"]);
    let shared = num_of(&t, "Shared goal");
    c.ok(&[
        "add",
        "Continues the goal",
        "--parent",
        &shared,
        "--why",
        "seed",
    ]);
    c.ok(&["focus", &num_of(&t, "Focused elsewhere")]);

    let list = b.ok(&["lane", "finish"]);
    assert!(says(&list, "api"), "{list}");
    finish(&b, None);

    assert!(states_of(&t, &shared).is_empty(), "the shared goal closed");
    assert!(
        states_of(&t, &num_of(&t, "Focused elsewhere")).is_empty(),
        "a node on another lane's stack closed"
    );
    assert!(
        states_of(&t, &num_of(&t, "Continues the goal")).is_empty(),
        "work born in another lane closed"
    );
    assert_eq!(
        states_of(&t, &num_of(&t, "Only here")),
        vec!["with_lane".to_string()]
    );
}

/// A sibling of `c`'s own folder, removed by the caller.
fn sibling(c: &Sandbox, name: &str) -> PathBuf {
    c.0.parent().unwrap().join(format!(
        "{name}-{}",
        c.0.file_name().unwrap().to_string_lossy()
    ))
}

fn run_in(dir: &Path, home: &Path, args: &[&str]) -> (String, i32) {
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_vivac"))
        .current_dir(dir)
        .env("VIVAC_HOME", home)
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR")
        .args(args)
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

#[test]
fn the_trees_own_folder_cannot_be_finished_even_after_relocate() {
    let t = tree("lf-own");
    t.ok(&["push", "Main work", "--why", "seed"]);
    let before = t.log();
    let (out, code) = t.run(&["lane", "finish"]);
    assert_eq!(code, 1, "{out}");
    assert!(says(&out, "holds the tree"), "{out}");
    assert_eq!(t.log(), before);

    let dest = sibling(&t, "moved");
    t.ok(&["relocate", dest.to_str().unwrap()]);
    let log = std::fs::read(dest.join(".vivac").join("events")).unwrap();
    let (out, code) = run_in(&dest, t.global_home(), &["lane", "finish"]);
    assert_eq!(code, 1, "{out}");
    assert!(says(&out, "holds the tree"), "{out}");
    let own = lane_id(&dest);
    let (out, code) = run_in(&dest, t.global_home(), &["lane", "finish", &own]);
    assert_eq!(code, 1, "{out}");
    assert!(says(&out, "holds the tree"), "{out}");
    assert_eq!(
        std::fs::read(dest.join(".vivac").join("events")).unwrap(),
        log
    );
    std::fs::remove_dir_all(&dest).ok();
}

#[test]
fn the_old_folder_left_by_relocate_can_be_finished() {
    let t = tree("lf-old");
    t.ok(&["push", "Main work", "--why", "seed"]);
    let dest = sibling(&t, "moved");
    t.ok(&["relocate", dest.to_str().unwrap()]);
    assert_eq!(lane_id(&t.0), "main");

    let out = finish(&t, None);

    assert!(out.contains("Main work"), "{out}");
    let log = std::fs::read_to_string(dest.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains(r#""type":"lane.finished","lane":"main""#),
        "{log}"
    );
    assert!(log.contains(r#""state":"with_lane""#), "{log}");
    let file = std::fs::read_to_string(t.0.join(".vivac").join("lane")).unwrap();
    assert!(file.contains("\"finished\""), "{file}");
    std::fs::remove_dir_all(&dest).ok();
}

#[test]
fn a_finished_lane_cannot_be_finished_again() {
    let t = tree("lf-again");
    let b = lane(&t, "lf-again-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    let before = t.log();

    let (out, code) = t.run(&["lane", "finish", "docs"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains("vivac lane reopen docs"), "{out}");
    assert_eq!(t.log(), before);
}

#[test]
fn a_lane_whose_folder_is_gone_finishes_by_name() {
    let t = tree("lf-gone");
    let b = lane(&t, "lf-gone-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let id = lane_id(&b.0);
    std::fs::remove_dir_all(&b.0).unwrap();

    let out = finish(&t, Some("docs"));

    assert!(out.contains("Write the guide"), "{out}");
    assert_eq!(finished_events(&t)[0]["lane"], id.as_str());
    assert_eq!(
        states_of(&t, &num_of(&t, "Write the guide")),
        vec!["with_lane".to_string()]
    );
    assert!(!b.0.exists(), "finishing recreated the deleted folder");
}

#[test]
fn an_ambiguous_lane_name_is_refused_and_names_the_ids() {
    let t = tree("lf-twins");
    let b = lane(&t, "lf-twins-a", "twin", |_| {});
    let c = lane(&t, "lf-twins-b", "twin", |_| {});
    let before = t.log();

    let (out, code) = t.run(&["lane", "finish", "twin"]);

    assert_ne!(code, 0, "{out}");
    assert!(out.contains(&lane_id(&b.0)), "{out}");
    assert!(out.contains(&lane_id(&c.0)), "{out}");
    assert_eq!(t.log(), before);
    let out = finish(&t, Some(&lane_id(&b.0)));
    assert!(out.contains("To undo it:"), "{out}");
}

#[test]
fn a_lane_with_nothing_open_still_finishes() {
    let t = tree("lf-empty");
    let b = lane(&t, "lf-empty-lane", "docs", |_| {});

    let list = b.ok(&["lane", "finish"]);
    assert!(says(&list, "nothing open to close"), "{list}");
    finish(&b, None);

    let done = finished_events(&t);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0]["closed"], serde_json::json!([]));
    let file = std::fs::read_to_string(b.0.join(".vivac").join("lane")).unwrap();
    assert!(file.contains("\"finished\""), "{file}");
}

#[test]
fn finish_outside_a_tree_writes_nothing() {
    let s = Sandbox::new_empty("lf-outside");
    let (out, code) = s.run(&["lane", "finish"]);
    assert_eq!(code, 4, "{out}");
    let (out, code) = s.run(&["lane", "finish", "docs", "--yes", "0123abcd"]);
    assert_eq!(code, 4, "{out}");
    assert!(!s.0.join(".vivac").exists());
}

/// A lane holding a clone of the tree's `Web`, with an uncommitted file,
/// one commit no remote has, and a worktree of its own with its own change.
fn lane_with_unsaved_work(t: &Sandbox, folder: &str, site: &str) -> Sandbox {
    let b = lane(t, folder, "docs", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    let web = b.0.join("Web");
    commit(&web, "local.txt");
    std::fs::write(web.join("draft.txt"), "draft").unwrap();
    git(
        &web,
        &["worktree", "add", "-q", b.0.join(site).to_str().unwrap()],
    );
    std::fs::write(b.0.join(site).join("scratch.txt"), "scratch").unwrap();
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    b
}

#[test]
fn uncommitted_and_unpushed_work_is_warned_about_and_never_blocks() {
    let t = Sandbox::new_empty("lf-unsaved");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = lane_with_unsaved_work(&t, "lf-unsaved-lane", "Site");

    let list = b.ok(&["lane", "finish"]);

    assert!(says(&list, "Web"), "{list}");
    assert!(says(&list, "uncommitted changes"), "{list}");
    assert!(says(&list, "1 commit on no remote"), "{list}");
    assert!(says(&list, "Site"), "{list}");
    let out = finish(&b, None);
    assert!(out.contains("To undo it:"), "{out}");
    assert_eq!(finished_events(&t).len(), 1);
}

#[test]
fn the_list_names_no_home_path_and_no_rejected_branch() {
    const REJECTED: &str = "AKIAIOSFODNN7EXAMPLE";
    let t = Sandbox::new_empty("lf-private");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = lane_with_unsaved_work(&t, "lf-private-lane", REJECTED);
    git(
        &b.0.join("Web"),
        &["checkout", "-q", "-b", "AKIAIOSFODNN7EXAMPL2"],
    );
    commit(&b.0.join("Web"), "branch.txt");

    let list = b.ok(&["lane", "finish"]);
    let done = finish(&b, None);

    for out in [&list, &done] {
        assert!(!out.contains(REJECTED), "{out}");
        assert!(!out.contains("AKIAIOSFODNN7EXAMPL2"), "{out}");
        for private in [&t.0, &b.0, &std::env::temp_dir()] {
            let shown = private.display().to_string();
            assert!(!out.contains(&shown), "{shown} in:\n{out}");
        }
        for var in ["HOME", "USERPROFILE"] {
            if let Ok(home) = std::env::var(var) {
                if !home.is_empty() {
                    assert!(!out.contains(&home), "{var} in:\n{out}");
                }
            }
        }
    }
}

fn registry_entry(t: &Sandbox) -> serde_json::Value {
    let text = std::fs::read_to_string(t.global_home().join("projects")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let projects = v["projects"].as_object().unwrap();
    assert_eq!(projects.len(), 1, "{text}");
    projects.values().next().unwrap().clone()
}

fn same_folder(a: &str, b: &Path) -> bool {
    std::fs::canonicalize(a).unwrap() == std::fs::canonicalize(b).unwrap()
}

#[test]
fn the_registry_moves_the_lane_to_finished_and_keeps_its_path() {
    let t = tree("lf-registry");
    let b = lane(&t, "lf-registry-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let id = lane_id(&b.0);
    assert!(registry_entry(&t)["lanes"].get(&id).is_some());

    finish(&b, None);

    let entry = registry_entry(&t);
    assert!(entry["lanes"].get(&id).is_none(), "{entry}");
    let path = entry["finished_lanes"][&id].as_str().unwrap();
    assert!(same_folder(path, &b.0), "{entry}");

    // A read from that folder notes the registry again: the mark stays.
    b.ok(&["stack"]);
    let entry = registry_entry(&t);
    assert!(entry["lanes"].get(&id).is_none(), "{entry}");
    assert!(entry["finished_lanes"].get(&id).is_some(), "{entry}");
}

fn registry_bytes(t: &Sandbox) -> Vec<u8> {
    std::fs::read(t.global_home().join("projects")).unwrap_or_default()
}

#[test]
fn a_worktree_that_is_not_a_lane_yet_is_refused_and_writes_nothing() {
    let t = Sandbox::new_empty("lf-pending");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = lane(&t, "lf-pending-lane", "docs", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let feature = b.0.join("feature");
    git(
        &b.0.join("Web"),
        &["worktree", "add", "-q", feature.to_str().unwrap()],
    );
    let w = b.in_folder("feature");
    let code = code_in(&b.ok(&["lane", "finish"]));
    let log = t.log();
    let registry = registry_bytes(&t);

    for args in [
        vec!["lane", "finish"],
        vec!["lane", "finish", "docs"],
        vec!["lane", "finish", "--yes", code.as_str()],
        vec!["lane", "finish", "docs", "--yes", code.as_str()],
    ] {
        let (out, exit) = w.run(&args);
        assert_eq!(exit, 1, "{args:?}: {out}");
        assert!(says(&out, "not a lane of the tree yet"), "{out}");
        assert_eq!(t.log(), log, "{args:?} wrote to the log");
        assert_eq!(registry_bytes(&t), registry, "{args:?} moved the registry");
        assert!(
            !feature.join(".vivac").exists(),
            "{args:?} joined the worktree"
        );
    }
}

#[test]
fn a_folder_that_cannot_be_marked_still_reports_the_finished_lane() {
    let t = tree("lf-unmarked");
    let b = lane(&t, "lf-unmarked-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let code = code_in(&t.ok(&["lane", "finish", "docs"]));
    std::fs::write(b.0.join(".vivac").join("lane"), "not a lane file").unwrap();

    let (out, exit) = t.run(&["lane", "finish", "docs", "--yes", &code]);

    assert_ne!(exit, 0, "{out}");
    assert!(out.contains("Lane docs finished."), "{out}");
    assert!(out.contains("To undo it:  vivac lane reopen docs"), "{out}");
    assert!(says(&out, "is finished in the tree"), "{out}");
    assert!(says(&out, ".vivac/lane"), "{out}");
    assert_eq!(finished_events(&t).len(), 1);
}

#[test]
fn a_lane_holding_a_worktree_lists_no_site_of_another_folder() {
    let t = Sandbox::new_empty("lf-sites");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = lane(&t, "lf-sites-lane", "docs", |dir| {
        git(
            &t.0.join("Web"),
            &["worktree", "add", "-q", dir.join("Front").to_str().unwrap()],
        );
    });
    let elsewhere = t.0.join("ElsewhereSite");
    git(
        &t.0.join("Web"),
        &["worktree", "add", "-q", elsewhere.to_str().unwrap()],
    );
    std::fs::write(elsewhere.join("scratch.txt"), "scratch").unwrap();

    let list = b.ok(&["lane", "finish"]);

    assert!(says(&list, "Front"), "{list}");
    assert!(!list.contains("ElsewhereSite"), "{list}");
}
