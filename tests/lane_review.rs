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

/// The line `lane review` printed for the lane called `name`.
fn line_of<'a>(out: &'a str, name: &str) -> &'a str {
    out.lines()
        .find(|l| l.split_whitespace().nth(1) == Some(name))
        .unwrap_or_else(|| panic!("no line for {name}:\n{out}"))
}

/// A lane whose folder holds a clone of the tree's `Web`, pushed and clean.
fn clean_lane(t: &Sandbox, folder: &str, lane_name: &str) -> Sandbox {
    lane(t, folder, lane_name, |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    })
}

#[test]
fn review_writes_nothing() {
    let t = tree("lr-nowrite");
    let b = lane(&t, "lr-nowrite-lane", "docs", |dir| {
        repo(&dir.join("Web"));
    });
    let log = t.log();
    let registry = std::fs::read(t.global_home().join("projects")).unwrap_or_default();
    let lane_file = std::fs::read(b.0.join(".vivac").join("lane")).unwrap();

    t.ok(&["lane", "review", "--now", LATER]);

    assert_eq!(t.log(), log);
    assert_eq!(
        std::fs::read(t.global_home().join("projects")).unwrap_or_default(),
        registry
    );
    assert_eq!(
        std::fs::read(b.0.join(".vivac").join("lane")).unwrap(),
        lane_file
    );
}

#[test]
fn a_clean_lane_is_ready_with_its_finish_command() {
    let t = Sandbox::new_empty("lr-ready");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let _b = clean_lane(&t, "lr-ready-lane", "docs");

    let out = t.ok(&["lane", "review", "--now", LATER]);
    let line = line_of(&out, "docs");

    assert!(line.trim_start().starts_with("ready"), "{out}");
    assert!(line.ends_with("vivac lane finish docs"), "{out}");
    assert!(line.contains("1 open"), "{out}");
}

#[test]
fn unsaved_work_holds_the_lane() {
    let t = Sandbox::new_empty("lr-unsaved");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let b = clean_lane(&t, "lr-unsaved-lane", "docs");
    let web = b.0.join("Web");
    std::fs::write(web.join("local.txt"), "local").unwrap();
    git(&web, &["add", "."]);
    git(
        &web,
        &[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "local",
        ],
    );
    std::fs::write(web.join("draft.txt"), "draft").unwrap();

    let out = t.ok(&["lane", "review", "--now", LATER]);
    let line = line_of(&out, "docs");

    assert!(line.trim_start().starts_with("holding"), "{out}");
    assert!(line.contains("uncommitted changes in 1 repo"), "{out}");
    assert!(line.contains("commits on no remote in 1 repo"), "{out}");
    assert!(!line.contains("vivac lane finish"), "{out}");
}

#[test]
fn a_repo_with_no_remote_holds_the_lane() {
    let t = tree("lr-noremote");
    let _b = lane(&t, "lr-noremote-lane", "docs", |dir| {
        repo(&dir.join("Web"));
    });

    let out = t.ok(&["lane", "review", "--now", LATER]);

    assert!(
        line_of(&out, "docs").contains("no remote in 1 repo"),
        "{out}"
    );
}

#[test]
fn a_gone_lane_is_listed_first_without_asking_git() {
    let t = Sandbox::new_empty("lr-gone");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let _a = clean_lane(&t, "lr-gone-here", "alpha");
    let b = lane(&t, "lr-gone-away", "zeta", |_| {});
    std::fs::remove_dir_all(&b.0).unwrap();

    let out = t.ok(&["lane", "review", "--now", LATER]);
    let gone = line_of(&out, "zeta");

    assert!(gone.trim_start().starts_with("gone"), "{out}");
    assert!(gone.ends_with("vivac lane finish zeta"), "{out}");
    let at = |name: &str| out.find(line_of(&out, name)).unwrap();
    assert!(at("zeta") < at("alpha"), "{out}");
    assert!(!b.0.exists(), "review recreated the deleted folder");
}

#[test]
fn a_lane_name_with_a_space_is_quoted_in_its_command() {
    let t = Sandbox::new_empty("lr-space");
    repo(&t.0.join("Web"));
    t.ok(&["init", "--yes"]);
    let _b = clean_lane(&t, "lr-space-lane", "my docs");

    let out = t.ok(&["lane", "review", "--now", LATER]);
    let line = out
        .lines()
        .find(|l| l.contains("vivac lane finish"))
        .unwrap_or_else(|| panic!("{out}"));

    assert!(
        line.ends_with("vivac lane finish \"my docs\"")
            || line.ends_with("vivac lane finish 'my docs'"),
        "{out}"
    );
}

#[test]
fn no_quiet_lane_says_so() {
    let t = tree("lr-none");
    let _b = lane(&t, "lr-none-lane", "docs", |_| {});

    let (out, code) = t.run(&["lane", "review"]);

    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("No lane has been quiet for 30 days or more."),
        "{out}"
    );
}

#[test]
fn lane_review_takes_no_yes() {
    let t = tree("lr-yes");

    let (out, code) = t.run(&["lane", "review", "--yes", "x"]);

    assert_eq!(code, 2, "{out}");
}

#[test]
fn now_is_refused_where_nothing_reads_it() {
    let t = tree("lr-now");

    let (out, code) = t.run(&["lane", "finish", "--now", LATER]);

    assert_eq!(code, 2, "{out}");
}

#[test]
fn a_lane_this_machine_has_no_folder_for_holds_and_is_not_gone() {
    let t = tree("lr-unknown");
    let b = lane(&t, "lr-unknown-lane", "docs", |dir| {
        repo(&dir.join("Web"));
    });
    let file = t.global_home().join("projects");
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for entry in v["projects"].as_object_mut().unwrap().values_mut() {
        entry["lanes"].as_object_mut().unwrap().clear();
    }
    std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();

    let out = t.ok(&["lane", "review", "--now", LATER]);
    let line = line_of(&out, "docs");

    assert!(line.trim_start().starts_with("holding"), "{out}");
    assert!(line.contains("its folder is not known here"), "{out}");
    assert!(!line.contains("vivac lane finish"), "{out}");
    assert!(b.0.exists());
}

#[test]
fn a_lane_just_joined_is_not_quiet() {
    let t = tree("lr-joined");
    let b = Sandbox::new_empty_in("lr-joined-lane", t.global_home());
    b.ok(&[
        "init",
        "--yes",
        "--join",
        t.0.to_str().unwrap(),
        "--lane-name",
        "docs",
    ]);

    let out = t.ok(&["lane", "review"]);
    let brief = t.ok(&["brief"]);

    assert!(
        out.contains("No lane has been quiet for 30 days or more."),
        "{out}"
    );
    assert!(!brief.contains("quiet for"), "{brief}");
}
