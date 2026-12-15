//! Quiet lanes: the brief's one line, read from the tree alone, and
//! `vivac lane review`, which asks git about each quiet lane.

mod common;
use common::Sandbox;
use std::path::Path;

/// Far enough ahead that every lane written today is quiet.
const LATER: &str = "2099-01-01T00:00:00Z";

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

/// A tree planted in a folder of its own.
fn tree(name: &str) -> Sandbox {
    let s = Sandbox::new_empty(name);
    s.ok(&["init", "--yes"]);
    s
}

/// A folder outside `tree`, joined to it as a lane called `lane_name` once
/// `fill` has put whatever it holds in place, with one task pushed.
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
    lane.ok(&["push", "Write the guide", "--why", "the work"]);
    lane
}

/// The code on the list's `To finish it:` line.
fn code_in(out: &str) -> String {
    let line = out
        .lines()
        .find(|l| l.contains("To finish it:"))
        .unwrap_or_else(|| panic!("no `To finish it:` line:\n{out}"));
    line.split_whitespace().last().unwrap().to_string()
}

#[test]
fn the_brief_counts_quiet_lanes() {
    let t = tree("lr-brief");
    let _b = lane(&t, "lr-brief-lane", "docs", |_| {});

    let later = t.ok(&["brief", "--now", LATER]);
    let today = t.ok(&["brief"]);

    assert!(
        later.contains("1 lane quiet for 30 days or more:  vivac lane review"),
        "{later}"
    );
    assert!(!today.contains("quiet for"), "{today}");
}

#[test]
fn the_brief_never_names_what_git_would_say() {
    let t = tree("lr-nogit");
    let _b = lane(&t, "lr-nogit-lane", "docs", |dir| {
        repo(&dir.join("Web"));
        std::fs::write(dir.join("Web").join("draft.txt"), "draft").unwrap();
    });

    let later = t.ok(&["brief", "--now", LATER]);

    assert!(later.contains("1 lane quiet for"), "{later}");
    assert!(!later.contains("uncommitted"), "{later}");
    assert!(!later.contains("no remote"), "{later}");
}

#[test]
fn a_finished_lane_leaves_the_count() {
    let t = tree("lr-finished");
    let b = lane(&t, "lr-finished-lane", "docs", |_| {});
    let list = b.ok(&["lane", "finish"]);
    b.ok(&["lane", "finish", "--yes", code_in(&list).as_str()]);

    let later = t.ok(&["brief", "--now", LATER]);

    assert!(!later.contains("quiet for"), "{later}");
}

#[test]
fn a_tree_with_no_other_lane_says_nothing() {
    let t = tree("lr-alone");

    let later = t.ok(&["brief", "--now", LATER]);

    assert!(!later.contains("quiet for"), "{later}");
}
