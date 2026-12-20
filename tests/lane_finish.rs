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
    b.norm_ok(&[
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

    let list = b.ok(&["lane", "finish"]);
    let code = code_in(&list);
    let out = b.ok(&["lane", "finish", "--yes", &code]);

    for title in ["Pages stay short", "Use plain words"] {
        let num = num_of(&t, title);
        assert!(states_of(&t, &num).is_empty(), "{title} changed state");
    }
    // The norm does not close, but it stops reaching sessions once its work
    // has closed (`d4464`), and both lists say so after what closes.
    for (text, heading) in [
        (
            &list,
            "norms of this work, which would stop reaching sessions:",
        ),
        (
            &out,
            "norms of this work, which stop reaching sessions now:",
        ),
    ] {
        let (closing, expiring) = text
            .split_once(heading)
            .unwrap_or_else(|| panic!("no expiring norms:\n{text}"));
        assert!(!closing.contains("Pages stay short"), "{text}");
        assert!(expiring.contains("Pages stay short"), "{text}");
        assert!(!text.contains("Use plain words"), "{text}");
    }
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
        .envs(common::isolation_at(home))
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
    t.ok(&["push", "Old folder work", "--why", "after the move"]);

    let out = finish(&t, None);

    // What `main` wrote before the move belongs to the product, not to the
    // old folder: only what was born there after the move closes.
    assert!(out.contains("Old folder work"), "{out}");
    assert!(!out.contains("Main work"), "{out}");
    let log = std::fs::read_to_string(dest.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains(r#""type":"lane.finished","lane":"main""#),
        "{log}"
    );
    let with_lane: Vec<serde_json::Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["payload"]["state"] == "with_lane")
        .collect();
    assert_eq!(with_lane.len(), 1, "{log}");
    let title_of = |id: &serde_json::Value| {
        log.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .find(|e| e["payload"]["type"] == "node.created" && &e["payload"]["node"] == id)
            .map(|e| e["payload"]["title"].clone())
            .unwrap()
    };
    assert_eq!(
        title_of(&with_lane[0]["payload"]["node"]),
        "Old folder work"
    );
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
fn an_empty_folder_is_not_listed_as_lost() {
    let t = tree("lf-empty-folder");
    let b = lane(&t, "lf-empty-folder-lane", "docs", |dir| {
        std::fs::create_dir_all(dir.join(".claude").join("skills")).unwrap();
        std::fs::create_dir_all(dir.join("outputs")).unwrap();
        std::fs::write(dir.join("outputs").join("r.txt"), "r").unwrap();
    });

    let list = b.ok(&["lane", "finish"]);

    assert!(says(&list, "outputs/"), "{list}");
    assert!(!list.contains(".claude"), "{list}");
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

/// A tree planted in a folder of its own that holds a repository `Web`.
fn tree_with_web(name: &str) -> Sandbox {
    let t = Sandbox::new_empty(name);
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    t
}

/// The three folders a lane can be, each joined to a tree of its own: a
/// clone of the tree's `Web` elsewhere, a folder under the tree, and a
/// linked worktree of `Web` that joins on its first write.
fn three_lanes(prefix: &str) -> Vec<(&'static str, Sandbox, Sandbox)> {
    let mut lanes = Vec::new();

    let t = tree_with_web(&format!("{prefix}-clone"));
    let c = Sandbox::new_empty_in(&format!("{prefix}-clone-lane"), t.global_home());
    std::fs::remove_dir_all(&c.0).unwrap();
    git(
        t.0.parent().unwrap(),
        &[
            "clone",
            "-q",
            t.0.join("Web").to_str().unwrap(),
            c.0.to_str().unwrap(),
        ],
    );
    c.ok(&["init", "--yes", "--join", t.0.to_str().unwrap()]);
    lanes.push(("a clone elsewhere", t, c));

    let t = tree_with_web(&format!("{prefix}-under"));
    let u = t.in_folder("docs");
    u.ok(&["init", "--yes"]);
    assert!(u.0.join(".vivac").join("lane").is_file());
    lanes.push(("a folder under the tree", t, u));

    let t = tree_with_web(&format!("{prefix}-worktree"));
    git(
        &t.0.join("Web"),
        &[
            "worktree",
            "add",
            "-q",
            t.0.join("feature").to_str().unwrap(),
        ],
    );
    let w = t.in_folder("feature");
    lanes.push(("a linked worktree", t, w));

    lanes
}

/// The one line a finished lane answers with, dated as its folder says.
fn reopen_line(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join(".vivac").join("lane")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let date = v["finished"].as_str().unwrap_or_else(|| panic!("{text}"));
    format!("This lane was finished on {date}. To work in it again:  vivac lane reopen")
}

fn lane_file(dir: &Path) -> Vec<u8> {
    std::fs::read(dir.join(".vivac").join("lane")).unwrap()
}

fn declared_count(tree: &Sandbox) -> usize {
    tree.log().matches(r#""type":"lane.declared""#).count()
}

#[test]
fn the_turn_that_finished_the_lane_writes_no_stop() {
    for (kind, t, f) in three_lanes("lf-turn") {
        let start = serde_json::json!({
            "hook_event_name": "SessionStart",
            "source": "startup",
            "session_id": "s-turn",
        });
        let (out, code) = f.run_stdin(&["session", "start", "--hook"], &start.to_string());
        assert_eq!(code, 0, "{kind}: {out}");
        f.ok(&["push", "Write the guide", "--why", "the work"]);
        finish(&f, None);
        let log = t.log();
        let file = lane_file(&f.0);
        let declared = declared_count(&t);

        let stop = serde_json::json!({"hook_event_name": "Stop", "session_id": "s-turn"});
        let (out, code) = f.run_stdin(&["session", "end", "--hook"], &stop.to_string());

        assert_eq!(code, 0, "{kind}: {out}");
        assert_eq!(
            t.log(),
            log,
            "{kind}: the turn wrote after the lane finished"
        );
        assert_eq!(lane_file(&f.0), file, "{kind}: the lane file changed");
        assert_eq!(declared_count(&t), declared, "{kind}: a new lane appeared");
    }
}

#[test]
fn a_push_from_a_finished_lane_is_refused_with_the_reopen_line() {
    for (kind, t, f) in three_lanes("lf-refused") {
        f.ok(&["push", "Write the guide", "--why", "the work"]);
        finish(&f, None);
        let line = reopen_line(&f.0);
        let log = t.log();
        let file = lane_file(&f.0);

        let (out, code) = f.run(&["push", "More work", "--why", "after"]);

        assert_eq!(code, 1, "{kind}: {out}");
        assert!(out.contains(&line), "{kind}: {out}");
        assert_eq!(t.log(), log, "{kind}: the push wrote");
        assert_eq!(lane_file(&f.0), file, "{kind}: the lane file changed");

        // The folder's mark put back without `finished`, the way a backup
        // restore leaves it: the tree still says the lane is finished.
        let mut v: serde_json::Value = serde_json::from_slice(&file).unwrap();
        v.as_object_mut().unwrap().remove("finished");
        v["version"] = serde_json::json!(1);
        std::fs::write(
            f.0.join(".vivac").join("lane"),
            serde_json::to_string_pretty(&v).unwrap(),
        )
        .unwrap();
        let (out, code) = f.run(&["add", "A note to self", "--why", "after"]);
        assert_eq!(code, 1, "{kind}, unmarked folder: {out}");
        assert!(out.contains(&line), "{kind}, unmarked folder: {out}");
        assert_eq!(t.log(), log, "{kind}: the unmarked folder wrote");
    }
}

#[test]
fn a_folder_marked_finished_does_not_write_even_if_the_tree_does_not_say_so() {
    let t = tree("lf-marked");
    let b = lane(&t, "lf-marked-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let mut v: serde_json::Value = serde_json::from_slice(&lane_file(&b.0)).unwrap();
    v["version"] = serde_json::json!(2);
    v["finished"] = serde_json::json!("2026-12-01");
    std::fs::write(
        b.0.join(".vivac").join("lane"),
        serde_json::to_string_pretty(&v).unwrap(),
    )
    .unwrap();
    let log = t.log();

    let (out, code) = b.run(&["push", "More work", "--why", "after"]);

    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains(
            "This lane was finished on 2026-12-01. To work in it again:  vivac lane reopen"
        ),
        "{out}"
    );
    assert_eq!(t.log(), log);
}

#[test]
fn a_session_opened_in_a_finished_lane_hears_one_line() {
    let t = tree("lf-hears");
    let b = lane(&t, "lf-hears-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    let line = reopen_line(&b.0);
    let log = t.log();
    let start = serde_json::json!({
        "hook_event_name": "SessionStart",
        "source": "startup",
        "session_id": "s-hears",
    })
    .to_string();

    let (out, code) = b.run_stdin(&["session", "start", "--hook"], &start);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out.trim(), line);

    let (out, code) = b.run_stdin(
        &["session", "start", "--hook", "--context", "claude-module"],
        &start,
    );
    assert_eq!(code, 0, "{out}");
    let answer: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(answer["status"], "ready", "{out}");
    assert_eq!(answer["context"].as_str().unwrap().trim(), line);

    assert_eq!(t.log(), log, "opening a session wrote");
}

#[test]
fn a_finished_worktree_does_not_join_again_on_its_first_write() {
    // A worktree that joined as a lane of its own, then finished.
    let t = tree_with_web("lf-rejoin");
    git(
        &t.0.join("Web"),
        &[
            "worktree",
            "add",
            "-q",
            t.0.join("feature").to_str().unwrap(),
        ],
    );
    let w = t.in_folder("feature");
    w.ok(&["push", "Feature work", "--why", "the work"]);
    finish(&w, None);
    let log = t.log();
    let file = lane_file(&w.0);

    let (out, code) = w.run(&["push", "Feature again", "--why", "after"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&reopen_line(&w.0)), "{out}");
    assert_eq!(t.log(), log, "the finished worktree wrote");
    assert_eq!(lane_file(&w.0), file, "the worktree got a new lane");

    // A worktree inside a finished lane's folder, which was never a lane
    // of its own: the folder's mark says finished, so it does not join.
    let t = Sandbox::new_empty("lf-nested");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = lane(&t, "lf-nested-lane", "docs", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    let nested = b.0.join("feature");
    git(
        &b.0.join("Web"),
        &["worktree", "add", "-q", nested.to_str().unwrap()],
    );
    let n = b.in_folder("feature");
    let log = t.log();

    let (out, code) = n.run(&["push", "Nested work", "--why", "after"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&reopen_line(&b.0)), "{out}");
    assert_eq!(t.log(), log, "the nested worktree wrote");
    assert!(
        !nested.join(".vivac").exists(),
        "the nested worktree joined as a new lane"
    );
}

#[test]
fn a_finished_folder_under_the_tree_still_reads() {
    let t = tree_with_web("lf-reads");
    let u = t.in_folder("docs");
    u.ok(&["init", "--yes"]);
    u.ok(&["push", "Write the guide", "--why", "the work"]);
    let num = num_of(&t, "Write the guide");
    finish(&u, None);
    let log = t.log();

    let why = u.ok(&["why", &num]);
    assert!(why.contains("Write the guide"), "{why}");
    let brief = u.ok(&["brief"]);
    assert!(!brief.trim().is_empty(), "{brief}");
    for read in [
        vec!["tree"],
        vec!["open"],
        vec!["stack"],
        vec!["rules"],
        vec!["find", "guide"],
    ] {
        u.ok(&read);
    }
    assert!(u.0.join(".vivac").join("lane").is_file());
    assert_eq!(t.log(), log, "a read wrote");
}

#[test]
fn the_file_hook_brings_no_norms_in_a_finished_lane() {
    let t = tree_with_web("lf-file-norms");
    t.ok(&["push", "Root goal", "--why", "seed"]);
    t.ok(&[
        "push",
        "Build the screens",
        "--why",
        "the work",
        "--governs",
        "Web/src/**",
    ]);
    let parent = num_of(&t, "Build the screens");
    t.norm_ok(&[
        "add",
        "Screens keep their own styles",
        "--parent",
        &parent,
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    t.ok(&["push", "Elsewhere", "--why", "other", "--root"]);
    let b = lane(&t, "lf-file-norms-lane", "docs", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    let read = |session: &str| {
        let payload = serde_json::json!({
            "session_id": session,
            "cwd": b.0.display().to_string(),
            "hook_event_name": "PreToolUse",
            "tool_name": "Read",
            "tool_input": {
                "file_path": b.0.join("Web").join("src").join("a.ts").display().to_string()
            },
            "tool_use_id": "toolu_1",
        });
        let (out, code) = b.run_stdin(&["session", "tool", "--hook"], &payload.to_string());
        assert_eq!(code, 0, "{out}");
        out
    };
    let before = read("s-before");
    assert!(before.contains("Screens keep their own styles"), "{before}");
    finish(&b, None);
    let log = t.log();

    let after = read("s-after");

    assert!(after.trim().is_empty(), "{after}");
    assert_eq!(t.log(), log);
}

/// A lane elsewhere, with its own goal, finished: the folder every command
/// below is run from.
fn finished_lane(name: &str) -> (Sandbox, Sandbox, String) {
    let t = tree(name);
    let b = lane(&t, &format!("{name}-lane"), "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    let line = reopen_line(&b.0);
    (t, b, line)
}

/// Every file under `dir`, with its bytes, `.vivac/` and git aside.
fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn capturing_an_artifact_in_a_finished_lane_keeps_nothing() {
    let (t, b, line) = finished_lane("lf-capture");
    std::fs::write(b.0.join("design.html"), b"<html>fixture</html>").unwrap();
    let goal = format!("g{}", num_of(&t, "Write the guide"));
    let log = t.log();

    let (out, code) = b.run(&[
        "artifacts",
        "capture",
        "design.html",
        "--from",
        &goal,
        "--description",
        "Selected fixture layout",
        "--json",
    ]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&line), "{out}");
    assert!(!b.0.join(".vivac-artifacts").exists(), "bytes were kept");
    assert_eq!(t.log(), log);
}

#[test]
fn init_in_a_finished_folder_refuses_before_any_plan() {
    let (t, b, line) = finished_lane("lf-init");
    let log = t.log();
    let before = files_under(&b.0);

    for args in [vec!["init"], vec!["init", "--yes"]] {
        let (out, code) = b.run(&args);
        assert_eq!(code, 1, "{args:?}: {out}");
        assert_eq!(out.trim(), line, "{args:?}");
        assert_eq!(t.log(), log, "{args:?}");
        assert_eq!(files_under(&b.0), before, "{args:?}");
    }
}

#[test]
fn setup_in_a_finished_folder_refuses_and_its_undo_still_works() {
    let t = tree("lf-setup");
    let b = lane(&t, "lf-setup-lane", "docs", |_| {});
    b.ok(&["setup", "claude-code", "--yes"]);
    assert!(b.0.join(".mcp.json").exists());
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    let line = reopen_line(&b.0);
    let log = t.log();
    let before = files_under(&b.0);

    let (out, code) = b.run(&["setup", "claude-code", "--yes"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&line), "{out}");
    assert_eq!(files_under(&b.0), before, "setup wrote in a finished lane");
    assert_eq!(t.log(), log);

    let (out, code) = b.run(&["setup", "claude-code", "--undo", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!b.0.join(".mcp.json").exists(), "{out}");
    assert_eq!(t.log(), log);
}

#[test]
fn share_and_the_artifact_policy_refuse_in_a_finished_folder() {
    let (t, b, line) = finished_lane("lf-config");
    let config = std::fs::read(t.0.join(".vivac").join("config")).unwrap();

    for args in [
        vec!["share", "off"],
        vec![
            "artifacts",
            "policy",
            "--allow-insecure-artifacts=true",
            "--json",
        ],
    ] {
        let (out, code) = b.run(&args);
        assert_eq!(code, 1, "{args:?}: {out}");
        assert!(out.contains(&line), "{args:?}: {out}");
        assert_eq!(
            std::fs::read(t.0.join(".vivac").join("config")).unwrap(),
            config,
            "{args:?} changed the config"
        );
    }
    // Reading them still answers.
    b.ok(&["share"]);
    b.ok(&["artifacts", "policy", "--json"]);
}

#[test]
fn the_prompt_hook_brings_no_norms_in_a_finished_lane() {
    let t = tree("lf-prompt");
    t.ok(&["push", "Main work", "--why", "the tree's own"]);
    let main_work = format!("g{}", num_of(&t, "Main work"));
    t.norm_ok(&[
        "add",
        "Pages stay short",
        "--type",
        "constraint",
        "--parent",
        &main_work,
        "--why",
        "the owner said so",
    ]);
    let b = lane(&t, "lf-prompt-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let say = |session: &str| {
        let payload = serde_json::json!({
            "hook_event_name": "UserPromptSubmit",
            "session_id": session,
            "prompt": format!("please look at {main_work} again"),
        })
        .to_string();
        let (out, code) = b.run_stdin(&["session", "prompt", "--hook"], &payload);
        assert_eq!(code, 0, "{out}");
        out
    };
    let before = say("s-before");
    assert!(before.contains("Pages stay short"), "{before}");
    finish(&b, None);
    let log = t.log();

    let after = say("s-after");

    assert!(after.trim().is_empty(), "{after}");
    assert_eq!(t.log(), log);
}

/// The state the log last gave the node numbered `num`.
fn last_state(tree: &Sandbox, num: &str) -> String {
    states_of(tree, num).pop().unwrap()
}

/// The registry's entry for the tree, folders of finished lanes and all.
fn lane_registered(t: &Sandbox, lane: &str) -> (bool, bool) {
    let entry = registry_entry(t);
    (
        entry["lanes"].get(lane).is_some(),
        entry["finished_lanes"].get(lane).is_some(),
    )
}

#[test]
fn reopen_undoes_exactly_that_finish() {
    let t = tree("lf-reopen");
    let b = lane(&t, "lf-reopen-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    b.ok(&["push", "Draft the first page", "--why", "a step"]);
    finish(&b, None);
    let id = lane_id(&b.0);
    assert_eq!(lane_registered(&t, &id), (false, true));
    let first = num_of(&t, "Write the guide");
    let draft = num_of(&t, "Draft the first page");

    let out = t.ok(&["lane", "reopen", "docs"]);

    assert!(says(&out, "Lane docs reopened."), "{out}");
    assert!(out.contains("Write the guide"), "{out}");
    assert!(out.contains("Draft the first page"), "{out}");
    for num in [&first, &draft] {
        assert_eq!(last_state(&t, num), "active");
    }
    let reopened: Vec<_> = events(&t)
        .into_iter()
        .filter(|e| e["payload"]["type"] == "lane.reopened")
        .collect();
    assert_eq!(reopened.len(), 1);
    assert_eq!(reopened[0]["payload"]["lane"], id.as_str());
    let file: serde_json::Value = serde_json::from_slice(&lane_file(&b.0)).unwrap();
    assert_eq!(file["version"], 1, "{file}");
    assert!(file.get("finished").is_none(), "{file}");
    assert_eq!(lane_registered(&t, &id), (true, false));
    let (out, code) = b.run(&["lane", "reopen"]);
    assert_eq!(code, 1, "a second reopen is refused: {out}");
}

#[test]
fn reopen_leaves_alone_a_node_someone_changed_since() {
    let (t, _b, _) = finished_lane("lf-reopen-since");
    let first = num_of(&t, "Write the guide");
    // Someone else, from the tree's own folder, took it up again.
    t.ok(&["focus", &first, "--reopen"]);
    let before = states_of(&t, &first);
    assert_eq!(before.last().map(String::as_str), Some("active"));

    let out = t.ok(&["lane", "reopen", "docs"]);

    assert_eq!(states_of(&t, &first), before, "{out}");
    assert!(says(&out, "Lane docs reopened."), "{out}");
    let left = out
        .split("Left as they are")
        .nth(1)
        .unwrap_or_else(|| panic!("no `Left as they are` listing:\n{out}"));
    assert!(left.contains("Write the guide"), "{out}");
}

#[test]
fn reopen_brings_a_parked_node_back_parked_with_its_date() {
    let t = tree("lf-reopen-parked");
    let b = lane(&t, "lf-reopen-parked-lane", "docs", |_| {});
    b.ok(&["add", "Which tone", "--type", "question", "--why", "open"]);
    let question = num_of(&t, "Which tone");
    b.ok(&[
        "park",
        &question,
        "waiting for the editor",
        "--until",
        "2027-03-01",
    ]);
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    finish(&b, None);
    assert_eq!(last_state(&t, &question), "with_lane");

    t.ok(&["lane", "reopen", "docs"]);

    let parked = events(&t)
        .into_iter()
        .rfind(|e| e["payload"]["type"] == "state.changed" && e["payload"]["state"] == "suspended")
        .unwrap();
    assert_eq!(parked["payload"]["outcome"], "waiting for the editor");
    assert_eq!(parked["payload"]["until"], "2027-03-01");
    assert_eq!(last_state(&t, &num_of(&t, "Write the guide")), "active");
}

#[test]
fn reopen_from_the_finished_folder_needs_no_name() {
    for (kind, t, f) in three_lanes("lf-reopen-here") {
        f.ok(&["push", "Write the guide", "--why", "the work"]);
        finish(&f, None);
        let first = num_of(&t, "Write the guide");

        let (out, code) = f.run(&["lane", "reopen"]);

        assert_eq!(code, 0, "{kind}: {out}");
        assert_eq!(last_state(&t, &first), "active", "{kind}");
        assert!(
            !String::from_utf8_lossy(&lane_file(&f.0)).contains("finished"),
            "{kind}"
        );
    }
}

#[test]
fn a_reopened_lane_writes_again() {
    for (kind, t, f) in three_lanes("lf-reopen-writes") {
        f.ok(&["push", "Write the guide", "--why", "the work"]);
        finish(&f, None);
        let (out, code) = f.run(&["push", "More work", "--why", "after"]);
        assert_eq!(code, 1, "{kind}: {out}");

        f.ok(&["lane", "reopen"]);
        let (out, code) = f.run(&["push", "More work", "--why", "after"]);

        assert_eq!(code, 0, "{kind}: {out}");
        let _ = num_of(&t, "More work");
        // And it can be finished again.
        finish(&f, None);
    }
}

#[test]
fn reopen_of_a_lane_that_is_not_finished_says_so() {
    let t = tree("lf-reopen-not");
    let b = lane(&t, "lf-reopen-not-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let log = t.log();

    let (out, code) = b.run(&["lane", "reopen"]);

    assert_eq!(code, 1, "{out}");
    assert!(
        says(&out, "Lane docs is not finished. Nothing was reopened."),
        "{out}"
    );
    assert_eq!(t.log(), log);
}

/// The last `state.changed` of the node numbered `num`, as its payload.
fn last_state_event(tree: &Sandbox, num: &str) -> serde_json::Value {
    let id = events(tree)
        .into_iter()
        .find(|e| {
            e["payload"]["type"] == "node.created"
                && e["payload"]["num"].as_u64().unwrap().to_string() == num
        })
        .map(|e| e["payload"]["node"].clone())
        .unwrap();
    events(tree)
        .into_iter()
        .rfind(|e| e["payload"]["type"] == "state.changed" && e["payload"]["node"] == id)
        .map(|e| e["payload"].clone())
        .unwrap()
}

#[test]
fn reopen_restores_the_park_the_node_had_last() {
    let t = tree("lf-reopen-repark");
    let b = lane(&t, "lf-reopen-repark-lane", "docs", |_| {});
    b.ok(&["add", "Which tone", "--type", "question", "--why", "open"]);
    let question = num_of(&t, "Which tone");
    b.ok(&["park", &question, "first reason", "--until", "2027-03-01"]);
    b.ok(&["focus", &question, "--reopen"]);
    b.ok(&["park", &question, "second reason", "--until", "2027-06-15"]);
    finish(&b, None);

    t.ok(&["lane", "reopen", "docs"]);

    let back = last_state_event(&t, &question);
    assert_eq!(back["state"], "suspended", "{back}");
    assert_eq!(back["outcome"], "second reason", "{back}");
    assert_eq!(back["until"], "2027-06-15", "{back}");
}

#[test]
fn the_second_reopen_restores_what_the_second_finish_closed() {
    let t = tree("lf-reopen-cycle");
    let b = lane(&t, "lf-reopen-cycle-lane", "docs", |_| {});
    b.ok(&["add", "Which tone", "--type", "question", "--why", "open"]);
    let question = num_of(&t, "Which tone");
    finish(&b, None);
    t.ok(&["lane", "reopen", "docs"]);
    assert_eq!(last_state_event(&t, &question)["state"], "active");
    // Parked between the two finishes: the second reopen has to bring back
    // this park, not the first finish's batch and not the node's birth.
    b.ok(&["park", &question, "between", "--until", "2027-09-09"]);
    finish(&b, None);
    assert_eq!(last_state_event(&t, &question)["state"], "with_lane");

    t.ok(&["lane", "reopen", "docs"]);

    let back = last_state_event(&t, &question);
    assert_eq!(back["state"], "suspended", "{back}");
    assert_eq!(back["outcome"], "between", "{back}");
    assert_eq!(back["until"], "2027-09-09", "{back}");
}

#[test]
fn a_folder_marked_finished_while_the_tree_is_not_reopens_cleanly() {
    let t = tree("lf-reopen-marked");
    let b = lane(&t, "lf-reopen-marked-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let mut v: serde_json::Value = serde_json::from_slice(&lane_file(&b.0)).unwrap();
    v["version"] = serde_json::json!(2);
    v["finished"] = serde_json::json!("2026-12-01");
    std::fs::write(
        b.0.join(".vivac").join("lane"),
        serde_json::to_string_pretty(&v).unwrap(),
    )
    .unwrap();
    let before = t.log().matches(r#""type":"lane.reopened""#).count();

    let (out, code) = b.run(&["lane", "reopen"]);

    assert_eq!(code, 0, "{out}");
    let after = t.log().matches(r#""type":"lane.reopened""#).count();
    assert_eq!(after, before + 1, "{out}");
    assert!(
        !String::from_utf8_lossy(&lane_file(&b.0)).contains("finished"),
        "{out}"
    );
    let (out, code) = b.run(&["push", "More work", "--why", "after"]);
    assert_eq!(code, 0, "{out}");
}

/// The line of `stack --lanes` that names `lane_name`.
fn stack_lanes_row(out: &str, lane_name: &str) -> String {
    out.lines()
        .find(|l| l.trim_start().starts_with(lane_name))
        .unwrap_or_else(|| panic!("no row for {lane_name}: {out}"))
        .to_string()
}

#[test]
fn stack_lanes_shows_a_finished_lane_as_finished() {
    let t = tree("lf-stack");
    let kept = lane(&t, "lf-stack-kept", "kept", |_| {});
    kept.ok(&["push", "Keep going", "--why", "the work"]);
    let b = lane(&t, "lf-stack-done", "alpha", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let c = lane(&t, "lf-stack-gone", "beta", |_| {});
    c.ok(&["push", "Write the notes", "--why", "the work"]);
    finish(&b, None);
    finish(&c, None);
    let (id_b, id_c) = (lane_id(&b.0), lane_id(&c.0));
    std::fs::remove_dir_all(&c.0).unwrap();

    let out = t.ok(&["stack", "--lanes"]);

    let day_of = |id: &str| -> String {
        let event = events(&t)
            .into_iter()
            .find(|e| e["payload"]["type"] == "lane.finished" && e["payload"]["lane"] == id)
            .unwrap();
        event["ts"].as_str().unwrap()[..10].to_string()
    };
    for (name, day) in [("alpha", day_of(&id_b)), ("beta", day_of(&id_c))] {
        let row = stack_lanes_row(&out, name);
        assert!(
            row.trim_end().ends_with(&format!("finished {day}")),
            "{row}"
        );
        assert!(!row.contains("folder gone"), "{row}");
    }
    let json: serde_json::Value =
        serde_json::from_str(&t.ok(&["stack", "--lanes", "--json"])).unwrap();
    let finished_of = |name: &str| {
        json["lanes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["name"] == name)
            .unwrap_or_else(|| panic!("no lane {name}: {json}"))["finished"]
            .clone()
    };
    assert_eq!(finished_of("alpha"), day_of(&id_b).as_str(), "{json}");
    assert_eq!(finished_of("beta"), day_of(&id_c).as_str(), "{json}");
    assert!(finished_of("kept").is_null(), "{json}");
    let at = |name: &str| out.find(&stack_lanes_row(&out, name)).unwrap();
    assert!(at("kept") < at("alpha"), "{out}");
    assert!(at("kept") < at("beta"), "{out}");
}

#[test]
fn other_lanes_leaves_out_a_finished_lane() {
    let t = tree("lf-other");
    let b = lane(&t, "lf-other-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    assert!(
        t.ok(&["brief"]).contains("OTHER LANES"),
        "the lane is not listed before it finishes"
    );

    finish(&b, None);

    let out = t.ok(&["brief"]);
    assert!(!out.contains("OTHER LANES"), "{out}");
}

/// A lane `docs` with a goal and a norm under it, in `scope` when given.
fn lane_with_a_norm(name: &str, scope: Option<&str>) -> (Sandbox, Sandbox) {
    let t = tree(name);
    if let Some(scope) = scope {
        t.ok(&["scope", scope]);
    }
    let b = lane(&t, &format!("{name}-lane"), "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let goal = format!("g{}", num_of(&t, "Write the guide"));
    b.norm_ok(&[
        "add",
        "Cite every source",
        "--type",
        "constraint",
        "--parent",
        &goal,
        "--why",
        "the owner said so",
    ]);
    (t, b)
}

#[test]
fn the_norms_of_the_closing_work_are_listed_before_and_after() {
    let (t, b) = lane_with_a_norm("lf-norms-expire", None);
    let norm = format!("c{}", num_of(&t, "Cite every source"));
    // Laid out like the rest of the list: a heading and a command where its
    // other headings and commands start, the norm where its nodes do.
    let row = format!("      {norm:<6} «Cite every source»");
    let replace = format!(
        "  one that holds for the whole project:  vivac add \"<title>\" --type constraint --root --supersedes {norm}"
    );
    let has = |out: &str, line: &str| out.lines().any(|l| l == line);

    let list = b.ok(&["lane", "finish"]);
    assert!(
        has(
            &list,
            "  norms of this work, which would stop reaching sessions:"
        ),
        "{list}"
    );
    assert!(!list.contains("stop reaching sessions now"), "{list}");
    assert!(has(&list, &row), "{list}");
    assert!(has(&list, &replace), "{list}");

    let code = code_in(&list);
    let done = b.ok(&["lane", "finish", "--yes", &code]);
    assert!(
        has(
            &done,
            "  norms of this work, which stop reaching sessions now:"
        ),
        "{done}"
    );
    assert!(has(&done, &row), "{done}");
    assert!(has(&done, &replace), "{done}");
    assert!(states_of(&t, &num_of(&t, "Cite every source")).is_empty());
}

#[test]
fn a_legacy_tree_lists_no_norm_as_stopping() {
    let (_t, b) = lane_with_a_norm("lf-norms-legacy", Some("legacy"));

    let list = b.ok(&["lane", "finish"]);
    assert!(!list.contains("stop reaching sessions"), "{list}");
    assert!(!list.contains("Cite every source"), "{list}");

    let code = code_in(&list);
    let done = b.ok(&["lane", "finish", "--yes", &code]);
    assert!(!done.contains("stop reaching sessions"), "{done}");
    assert!(!done.contains("Cite every source"), "{done}");
}

/// Takes away the right to create files in `dir`, and says whether that
/// held: root, or a user with every right, writes there anyway.
fn deny_new_files(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }
    #[cfg(windows)]
    {
        let status = std::process::Command::new("icacls")
            .arg(dir)
            .args(["/deny", "*S-1-1-0:(WD)"])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }
    let probe = dir.join("probe");
    let held = std::fs::write(&probe, "x").is_err();
    std::fs::remove_file(&probe).ok();
    held
}

fn allow_new_files(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(windows)]
    {
        std::process::Command::new("icacls")
            .arg(dir)
            .args(["/remove:d", "*S-1-1-0"])
            .output()
            .unwrap();
    }
}

#[test]
fn a_folder_mark_that_cannot_be_written_names_no_path() {
    let t = tree("lf-unwritable");
    let b = lane(&t, "lf-unwritable-lane", "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    let code = code_in(&t.ok(&["lane", "finish", "docs"]));
    let marks = b.0.join(".vivac");
    if !deny_new_files(&marks) {
        allow_new_files(&marks);
        return;
    }

    let (out, exit) = t.run(&["lane", "finish", "docs", "--yes", &code]);
    allow_new_files(&marks);

    assert_eq!(exit, 5, "{out}");
    assert!(says(&out, "could not be marked"), "{out}");
    let folder = b.0.file_name().unwrap().to_string_lossy().into_owned();
    assert!(!out.contains(&folder), "{out}");
    assert_eq!(finished_events(&t).len(), 1);
}

#[test]
fn a_finished_folder_reopens_its_own_lane_and_no_other() {
    let (t, b, line) = finished_lane("lf-reopen-other");
    let c = lane(&t, "lf-reopen-other-notes", "notes", |_| {});
    c.ok(&["push", "Take notes", "--why", "the work"]);
    finish(&c, None);
    let log = t.log();

    let (out, code) = b.run(&["lane", "reopen", "notes"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&line), "{out}");
    assert_eq!(t.log(), log);
    let out = b.ok(&["lane", "reopen", "docs"]);
    assert!(says(&out, "Lane docs reopened."), "{out}");
}

#[test]
fn scope_work_in_a_finished_folder_refuses_before_asking() {
    let (t, b, line) = finished_lane("lf-scope");
    t.ok(&["scope", "legacy"]);
    let log = t.log();

    let (out, code) = b.run(&["scope", "work"]);

    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&line), "{out}");
    assert!(!says(&out, "no terminal"), "{out}");
    assert_eq!(t.log(), log);
}

/// A lane holding a clone of the tree's `Web` in which git ignores
/// `evidence/` and two build folders, beside a file and a folder of the
/// lane's own that no repository holds.
fn lane_with_files_git_does_not_keep(t: &Sandbox, folder: &str) -> Sandbox {
    let b = lane(t, folder, "docs", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
        let web = dir.join("Web");
        std::fs::write(
            web.join(".git").join("info").join("exclude"),
            "evidence/\nbin/\nobj/\n",
        )
        .unwrap();
        for (sub, file) in [
            ("evidence", "run.txt"),
            ("bin", "app.dll"),
            ("src/obj", "x.o"),
        ] {
            std::fs::create_dir_all(web.join(sub)).unwrap();
            std::fs::write(web.join(sub).join(file), "x").unwrap();
        }
        std::fs::write(dir.join("guide.pdf"), "pdf").unwrap();
        std::fs::create_dir_all(dir.join("outputs")).unwrap();
        std::fs::write(dir.join("outputs").join("data.csv"), "1").unwrap();
    });
    b
}

#[test]
fn what_git_does_not_keep_is_named_and_build_output_is_counted() {
    let t = tree_with_web("lf-outside-git");
    let b = lane_with_files_git_does_not_keep(&t, "lf-outside-git-lane");

    let list = b.ok(&["lane", "finish"]);

    assert!(says(&list, "Web: nothing a remote does not have"), "{list}");
    assert!(says(&list, "ignored by git: evidence/"), "{list}");
    assert!(says(&list, "2 build folders"), "{list}");
    assert!(!list.contains("bin/"), "{list}");
    assert!(!list.contains("obj/"), "{list}");
    assert!(says(&list, "outside its repositories:"), "{list}");
    assert!(says(&list, "guide.pdf"), "{list}");
    assert!(says(&list, "outputs/"), "{list}");
    assert!(!list.contains(".vivac"), "{list}");
    let out = finish(&b, None);
    assert!(says(&out, "guide.pdf"), "{out}");
}

#[test]
fn a_lane_without_repositories_still_names_its_files() {
    let t = tree("lf-no-repos");
    let b = lane(&t, "lf-no-repos-lane", "docs", |dir| {
        std::fs::write(dir.join("notes.md"), "notes").unwrap();
    });

    let list = b.ok(&["lane", "finish"]);

    assert!(says(&list, "Deleting its folder would lose:"), "{list}");
    assert!(says(&list, "outside its repositories: notes.md"), "{list}");
}

#[test]
fn an_empty_lane_folder_says_nothing_about_losing() {
    let t = tree("lf-bare");
    let b = lane(&t, "lf-bare-lane", "docs", |_| {});

    let list = b.ok(&["lane", "finish"]);

    assert!(!says(&list, "Deleting its folder would lose"), "{list}");
}

/// A lane holding one finding about the product, one about the lane itself
/// and a task, each at the root.
fn lane_with_findings(prefix: &str) -> (Sandbox, Sandbox) {
    let t = tree(prefix);
    let b = lane(&t, &format!("{prefix}-lane"), "docs", |_| {});
    b.ok(&["push", "Write the guide", "--why", "the work"]);
    for title in ["Keys are versioned", "Font licence unread"] {
        b.ok(&[
            "add",
            title,
            "--type",
            "finding",
            "--pending",
            "--root",
            "--why",
            "seen",
        ]);
    }
    (t, b)
}

#[test]
fn kept_work_stays_open_and_the_rest_closes_with_its_lane() {
    let (t, b) = lane_with_findings("lf-keep");
    let keys = format!("f{}", num_of(&t, "Keys are versioned"));

    let list = b.ok(&["lane", "finish", "--keep", &keys]);
    assert!(says(&list, "Stays open, as you asked:"), "{list}");
    let line = format!("To finish it:  vivac lane finish docs --keep {keys} --yes ");
    assert!(list.contains(&line), "{list}");
    let code = code_in(&list);
    let out = b.ok(&["lane", "finish", "docs", "--keep", &keys, "--yes", &code]);

    assert!(says(&out, "Left open, as you asked:"), "{out}");
    assert!(states_of(&t, &num_of(&t, "Keys are versioned")).is_empty());
    for title in ["Font licence unread", "Write the guide"] {
        assert_eq!(
            states_of(&t, &num_of(&t, title)),
            vec!["with_lane".to_string()],
            "{title}"
        );
    }
}

#[test]
fn a_kept_node_keeps_the_lanes_own_ancestors_open() {
    let t = tree("lf-keep-up");
    let b = lane(&t, "lf-keep-up-lane", "docs", |_| {});
    b.ok(&["push", "Move to Linux", "--why", "the work"]);
    b.ok(&[
        "add",
        "Keys are versioned",
        "--type",
        "finding",
        "--pending",
        "--why",
        "seen",
    ]);
    let keys = format!("f{}", num_of(&t, "Keys are versioned"));

    let list = b.ok(&["lane", "finish", "--keep", &keys]);
    let code = code_in(&list);
    b.ok(&["lane", "finish", "--keep", &keys, "--yes", &code]);

    assert!(states_of(&t, &num_of(&t, "Keys are versioned")).is_empty());
    assert!(
        states_of(&t, &num_of(&t, "Move to Linux")).is_empty(),
        "the parent of a kept node closed"
    );
}

#[test]
fn yes_without_the_same_keep_closes_nothing() {
    let (t, b) = lane_with_findings("lf-keep-drop");
    let keys = format!("f{}", num_of(&t, "Keys are versioned"));
    let code = code_in(&b.ok(&["lane", "finish", "--keep", &keys]));
    let before = t.log();

    let (out, exit) = b.run(&["lane", "finish", "--yes", &code]);

    assert_eq!(exit, 1, "{out}");
    assert!(out.contains("Nothing was closed."), "{out}");
    assert_eq!(t.log(), before);
}

#[test]
fn keep_refuses_what_would_not_close_with_the_lane() {
    let (t, b) = lane_with_findings("lf-keep-refuse");
    let c = lane(&t, "lf-keep-refuse-other", "api", |_| {});
    c.ok(&["add", "Born elsewhere", "--root", "--why", "seed"]);
    b.ok(&["decide", "Use one font", "--root", "--reason", "simpler"]);
    let elsewhere = num_of(&t, "Born elsewhere");
    let decision = num_of(&t, "Use one font");
    let before = t.log();

    for (id, why) in [
        (elsewhere.as_str(), "born in lane api"),
        (decision.as_str(), "a decision"),
        ("t999999", "No such node: t999999."),
    ] {
        let (out, exit) = b.run(&["lane", "finish", "--keep", id]);
        assert_eq!(exit, 2, "{id}: {out}");
        assert!(says(&out, why), "{id}: {out}");
    }
    assert_eq!(t.log(), before);
}

#[test]
fn the_list_says_how_to_keep_one_open() {
    let (_t, b) = lane_with_findings("lf-keep-hint");
    let list = b.ok(&["lane", "finish"]);
    assert!(
        list.contains("To keep one open:  vivac lane finish docs --keep <id>"),
        "{list}"
    );
}

#[test]
fn reopen_takes_no_keep() {
    let (t, b) = lane_with_findings("lf-keep-reopen");
    let keys = format!("f{}", num_of(&t, "Keys are versioned"));
    let (out, exit) = b.run(&["lane", "reopen", "--keep", &keys]);
    assert_eq!(exit, 2, "{out}");
}
