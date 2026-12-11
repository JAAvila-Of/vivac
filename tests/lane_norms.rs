//! File norms in a lane that is not the tree's own folder (`d4452`): a
//! clone, a worktree, a lane that is the repository itself and a lane with
//! no repository at all, each matched against `governs` written the way the
//! owner writes them, against the tree's own folder.

mod common;
use common::Sandbox;
use std::path::Path;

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

/// A repository at `at` with one commit of its own, so its root commit is
/// its own and no other repository's.
fn repo(at: &Path) {
    std::fs::create_dir_all(at).unwrap();
    git(at, &["init", "-q"]);
    git(at, &["config", "user.email", "t@example.com"]);
    git(at, &["config", "user.name", "t"]);
    let name = at.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::write(at.join("README"), name).unwrap();
    git(at, &["add", "."]);
    git(at, &["commit", "-q", "-m", "first"]);
}

fn root_commit(at: &Path) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(at)
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A tree whose own folder holds `Web` and `Api`, both declared by `init`,
/// with `t2` governing `Web/src/**` and `c3` under it. The focus is on
/// another root, so no brief carries `c3`.
fn tree(name: &str) -> Sandbox {
    let s = Sandbox::new_empty(name);
    repo(&s.0.join("Web"));
    repo(&s.0.join("Api"));
    s.ok(&["init", "--yes"]);
    s.ok(&["push", "Root goal", "--why", "seed"]);
    s.ok(&[
        "push",
        "Build the screens",
        "--why",
        "the work",
        "--governs",
        "Web/src/**",
    ]);
    s.ok(&[
        "add",
        "Screens keep their own styles",
        "--parent",
        "t2",
        "--type",
        "constraint",
        "--why",
        "test",
    ]);
    s.ok(&["push", "Elsewhere", "--why", "other", "--root"]);
    s
}

/// A folder outside `tree`, joined to it as a lane once `fill` has put
/// whatever it holds in place.
fn lane(tree: &Sandbox, name: &str, fill: impl FnOnce(&Path)) -> Sandbox {
    let lane = Sandbox::new_empty_in(name, tree.global_home());
    fill(&lane.0);
    lane.ok(&["init", "--yes", "--join", tree.0.to_str().unwrap()]);
    lane
}

/// What the tool hook says, run from `from`, when Claude Code is about to
/// read `file`.
fn read_note(from: &Sandbox, session: &str, file: &Path) -> String {
    let payload = serde_json::json!({
        "session_id": session,
        "cwd": from.0.display().to_string(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Read",
        "tool_input": {"file_path": file.display().to_string()},
        "tool_use_id": "toolu_1",
    });
    let (out, code) = from.run_stdin(&["session", "tool", "--hook"], &payload.to_string());
    assert_eq!(code, 0, "{out}");
    out
}

fn brings_the_norm(out: &str) -> bool {
    out.contains("Screens keep their own styles")
}

#[test]
fn a_lane_elsewhere_holding_a_clone_gets_the_norm() {
    let t = tree("ln-clone");
    let b = lane(&t, "ln-clone-lane", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    let out = read_note(&b, "s1", &b.0.join("Web").join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
    assert!(out.contains("governs Web/src/a.ts"), "{out}");
}

#[test]
fn a_lane_elsewhere_holding_a_worktree_gets_the_norm() {
    let t = tree("ln-worktree");
    let b = lane(&t, "ln-worktree-lane", |dir| {
        let target = dir.join("Front");
        git(
            &t.0.join("Web"),
            &["worktree", "add", "-q", target.to_str().unwrap()],
        );
    });
    // Another folder name than `main`'s: the root commit is what matches.
    let out = read_note(&b, "s1", &b.0.join("Front").join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
    assert!(out.contains("governs Web/src/a.ts"), "{out}");
}

#[test]
fn a_lane_that_is_the_repo_gets_the_norm() {
    let t = tree("ln-dot");
    let c = Sandbox::new_empty_in("ln-dot-lane", t.global_home());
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
    let out = read_note(&c, "s1", &c.0.join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
}

#[test]
fn a_lane_with_no_repos_gets_the_norm_by_its_own_path() {
    let t = tree("ln-none");
    let d = lane(&t, "ln-none-lane", |dir| {
        std::fs::create_dir_all(dir.join("Web").join("src")).unwrap();
    });
    let out = read_note(&d, "s1", &d.0.join("Web").join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
}

#[test]
fn a_file_nobody_governs_in_a_lane_prints_nothing() {
    let t = tree("ln-quiet");
    let b = lane(&t, "ln-quiet-lane", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Api").to_str().unwrap(), "Api"],
        );
    });
    let out = read_note(&b, "s1", &b.0.join("Api").join("src").join("a.ts"));
    assert!(out.trim().is_empty(), "{out}");
}

#[test]
fn the_clone_and_main_share_a_root_commit() {
    // The premise every test above stands on, checked once on its own.
    let t = tree("ln-premise");
    let b = lane(&t, "ln-premise-lane", |dir| {
        git(
            dir,
            &["clone", "-q", t.0.join("Web").to_str().unwrap(), "Web"],
        );
    });
    assert_eq!(root_commit(&t.0.join("Web")), root_commit(&b.0.join("Web")));
    assert_ne!(root_commit(&t.0.join("Web")), root_commit(&t.0.join("Api")));
}
