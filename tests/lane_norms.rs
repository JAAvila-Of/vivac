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
    s.norm_ok(&[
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

/// The `id` `lane`'s own `.vivac/lane` names.
fn lane_id(lane: &Sandbox) -> String {
    let text = std::fs::read_to_string(lane.0.join(".vivac").join("lane")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["id"].as_str().unwrap().to_string()
}

/// Every `lane.declared` in `tree`'s log, in order.
fn declarations(tree: &Sandbox) -> Vec<serde_json::Value> {
    tree.log()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["payload"]["type"] == "lane.declared")
        .map(|e| e["payload"].clone())
        .collect()
}

/// The `Stop` hook, run from `lane`.
fn end_turn(lane: &Sandbox, session: &str) {
    let payload = serde_json::json!({"session_id": session, "hook_event_name": "Stop"});
    let (out, code) = lane.run_stdin(&["session", "end", "--hook"], &payload.to_string());
    assert_eq!(code, 0, "{out}");
}

fn clone_into(tree: &Sandbox, repo: &str, dir: &Path, name: &str) {
    git(
        dir,
        &["clone", "-q", tree.0.join(repo).to_str().unwrap(), name],
    );
}

#[test]
fn a_repo_cloned_into_a_lane_is_declared_at_the_end_of_the_turn() {
    let t = tree("ln-arrives");
    t.norm_ok(&[
        "add",
        "Handlers stay thin",
        "--parent",
        "g1",
        "--type",
        "constraint",
        "--why",
        "test",
        "--governs",
        "Api/src/**",
    ]);
    let b = lane(&t, "ln-arrives-lane", |dir| {
        clone_into(&t, "Web", dir, "Web")
    });
    // Under another folder name, so only its root commit can tell it is
    // `main`'s `Api`.
    clone_into(&t, "Api", &b.0, "Backend");
    let file = b.0.join("Backend").join("src").join("a.rs");
    let before = read_note(&b, "s0", &file);
    assert!(!before.contains("Handlers stay thin"), "{before}");

    end_turn(&b, "s1");

    let id = lane_id(&b);
    let last = declarations(&t)
        .into_iter()
        .rfind(|d| d["lane"] == id.as_str())
        .unwrap();
    let repos = last["repos"].as_array().unwrap();
    let paths: Vec<&str> = repos.iter().map(|r| r["path"].as_str().unwrap()).collect();
    assert_eq!(paths, vec!["Backend", "Web"], "{last}");
    assert_eq!(repos[0]["root"], root_commit(&t.0.join("Api")).as_str());
    let after = read_note(&b, "s2", &file);
    assert!(after.contains("Handlers stay thin"), "{after}");
    assert!(after.contains("governs Api/src/a.rs"), "{after}");
}

/// The paths of the last `lane.declared` for `lane`, an id or `main`.
fn declared_paths(tree: &Sandbox, lane: &str) -> Vec<String> {
    let last = declarations(tree)
        .into_iter()
        .rfind(|d| d["lane"] == lane)
        .unwrap();
    last["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_repo_deleted_from_a_lane_is_taken_out_and_comes_back_with_it() {
    let t = tree("ln-vanish");
    let b = lane(&t, "ln-vanish-lane", |dir| {
        clone_into(&t, "Web", dir, "Web");
        clone_into(&t, "Api", dir, "Api");
    });
    let id = lane_id(&b);
    assert_eq!(declared_paths(&t, &id), vec!["Api", "Web"]);

    std::fs::remove_dir_all(b.0.join("Api")).unwrap();
    end_turn(&b, "s1");
    assert_eq!(declared_paths(&t, &id), vec!["Web"], "{}", t.log());

    clone_into(&t, "Api", &b.0, "Api");
    end_turn(&b, "s2");
    assert_eq!(declared_paths(&t, &id), vec!["Api", "Web"], "{}", t.log());
    assert_eq!(
        declared_root(&t, &b, "Api"),
        Some(root_commit(&t.0.join("Api")))
    );
}

#[test]
fn a_lane_whose_last_repo_is_deleted_declares_none() {
    let t = tree("ln-vanish-all");
    let b = lane(&t, "ln-vanish-all-lane", |dir| {
        clone_into(&t, "Web", dir, "Web")
    });
    std::fs::remove_dir_all(b.0.join("Web")).unwrap();
    end_turn(&b, "s1");
    assert!(declared_paths(&t, &lane_id(&b)).is_empty(), "{}", t.log());
}

#[test]
fn an_unchanged_lane_writes_nothing() {
    let t = tree("ln-same");
    let b = lane(&t, "ln-same-lane", |dir| clone_into(&t, "Web", dir, "Web"));
    let before = declarations(&t).len();
    end_turn(&b, "s1");
    end_turn(&b, "s1");
    end_turn(&t, "s2");
    assert_eq!(declarations(&t).len(), before, "{}", t.log());
}

#[test]
fn the_trees_own_folder_declares_a_repo_it_gained() {
    let t = tree("ln-main");
    repo(&t.0.join("Docs"));
    end_turn(&t, "s1");
    let last = declarations(&t)
        .into_iter()
        .rfind(|d| d["lane"] == "main")
        .unwrap();
    let paths: Vec<&str> = last["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["Api", "Docs", "Web"], "{last}");
}

#[test]
fn an_undeclared_folder_is_never_declared_by_the_hook() {
    let s = Sandbox::new_empty("ln-undeclared");
    common::plant_undeclared(&s.0, "UNDECL");
    repo(&s.0.join("Web"));
    let config = std::fs::read_to_string(s.0.join(".vivac").join("config")).unwrap();
    end_turn(&s, "s1");
    assert!(!s.log().contains("lane.declared"), "{}", s.log());
    assert_eq!(
        std::fs::read_to_string(s.0.join(".vivac").join("config")).unwrap(),
        config
    );
}

#[test]
fn a_rejected_folder_name_never_reaches_the_log() {
    let secret = "ghp_16C7e42F292c6912E7710c838347Ae178B4a";
    let t = tree("ln-secret");
    let b = lane(&t, "ln-secret-lane", |dir| {
        clone_into(&t, "Web", dir, "Web")
    });
    let before = declarations(&t).len();
    repo(&b.0.join(secret));
    end_turn(&b, "s1");
    assert!(!t.log().contains(secret), "{}", t.log());
    assert_eq!(declarations(&t).len(), before);
}

#[test]
fn a_site_inside_the_trees_folder_is_not_declared_and_gets_its_repos_norms() {
    let t = tree("ln-site");
    let site = t.0.join(".worktrees").join("feat");
    git(
        &t.0.join("Web"),
        &["worktree", "add", "-q", site.to_str().unwrap()],
    );
    let before = declarations(&t).len();
    end_turn(&t, "s1");
    assert_eq!(declarations(&t).len(), before, "{}", t.log());
    let out = read_note(&t, "s2", &site.join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
    assert!(out.contains("governs Web/src/a.ts"), "{out}");
}

#[test]
fn a_site_of_a_lanes_repo_made_outside_every_folder_gets_its_norms() {
    let t = tree("ln-site-out");
    let b = lane(&t, "ln-site-out-lane", |dir| {
        clone_into(&t, "Web", dir, "Web")
    });
    let away = Sandbox::new_empty_in("ln-site-out-away", t.global_home());
    std::fs::remove_dir_all(&away.0).unwrap();
    git(
        &b.0.join("Web"),
        &["worktree", "add", "-q", away.0.to_str().unwrap()],
    );
    let out = read_note(&b, "s1", &away.0.join("src").join("a.ts"));
    assert!(brings_the_norm(&out), "{out}");
    assert!(out.contains("governs Web/src/a.ts"), "{out}");
}

#[test]
fn a_folder_that_is_another_lane_is_not_declared() {
    let t = tree("ln-nested-lane");
    let other = t.in_folder("tmp/other");
    git(
        other.0.parent().unwrap(),
        &["clone", "-q", t.0.join("Web").to_str().unwrap(), "other"],
    );
    other.ok(&["init", "--yes"]);
    let before = declarations(&t).len();
    end_turn(&t, "s1");
    assert_eq!(declarations(&t).len(), before, "{}", t.log());
}

/// The `Stop` hook, run from `lane` as if it were `now`.
fn end_turn_at(lane: &Sandbox, session: &str, now: &str) {
    let payload = serde_json::json!({"session_id": session, "hook_event_name": "Stop"});
    let (out, code) = lane.run_stdin(
        &["session", "end", "--hook", "--now", now],
        &payload.to_string(),
    );
    assert_eq!(code, 0, "{out}");
}

/// The root commit `lane`'s last declaration gives the repository at `path`.
fn declared_root(tree: &Sandbox, lane: &Sandbox, path: &str) -> Option<String> {
    let id = lane_id(lane);
    let last = declarations(tree)
        .into_iter()
        .rfind(|d| d["lane"] == id.as_str())?;
    last["repos"]
        .as_array()?
        .iter()
        .find(|r| r["path"] == path)?
        .get("root")
        .and_then(|r| r.as_str())
        .map(str::to_string)
}

#[test]
fn a_repo_with_no_commits_is_asked_again_once_a_day() {
    let t = tree("ln-retry");
    let b = lane(&t, "ln-retry-lane", |dir| clone_into(&t, "Web", dir, "Web"));
    let notes = b.0.join("Notes");
    std::fs::create_dir_all(&notes).unwrap();
    git(&notes, &["init", "-q"]);

    let day = "2026-12-11T12:00:00Z";
    end_turn_at(&b, "s1", day);
    assert!(declarations(&t)
        .last()
        .unwrap()
        .to_string()
        .contains("Notes"));
    // Asked again this day, and git still has nothing to give.
    end_turn_at(&b, "s2", day);
    assert_eq!(declared_root(&t, &b, "Notes"), None);

    // A commit arrives, and no other session asks again the same day.
    git(&notes, &["config", "user.email", "t@example.com"]);
    git(&notes, &["config", "user.name", "t"]);
    std::fs::write(notes.join("a.md"), "x").unwrap();
    git(&notes, &["add", "."]);
    git(&notes, &["commit", "-q", "-m", "first"]);
    end_turn_at(&b, "s3", "2026-12-11T12:30:00Z");
    assert_eq!(declared_root(&t, &b, "Notes"), None);

    end_turn_at(&b, "s4", "2026-12-12T12:00:00Z");
    assert_eq!(declared_root(&t, &b, "Notes"), Some(root_commit(&notes)));
}

/// `f4454`: `init` leaves out what the end of a turn leaves out, so the two
/// never disagree about what a folder holds.
#[test]
fn init_declares_neither_a_site_nor_a_nested_lane() {
    let t = tree("ln-init-filter");
    git(
        &t.0.join("Web"),
        &[
            "worktree",
            "add",
            "-q",
            t.0.join(".worktrees").join("feat").to_str().unwrap(),
        ],
    );
    let other = t.in_folder("tmp/other");
    git(
        other.0.parent().unwrap(),
        &["clone", "-q", t.0.join("Web").to_str().unwrap(), "other"],
    );
    other.ok(&["init", "--yes"]);
    t.ok(&["init", "--yes"]);
    assert_eq!(
        declared_paths(&t, "main"),
        vec!["Api", "Web"],
        "{}",
        t.log()
    );
}

/// A tree an older `init` declared with a site among its repositories, the
/// way it could before `f4454`: the end of a turn takes the site out.
#[test]
fn a_site_an_older_init_declared_is_taken_out_at_the_end_of_the_turn() {
    let t = tree("ln-old-site");
    let site = t.0.join(".worktrees").join("feat");
    git(
        &t.0.join("Web"),
        &["worktree", "add", "-q", site.to_str().unwrap()],
    );
    let log = t.log();
    let seq = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|e| e["seq"].as_u64())
        .max()
        .unwrap();
    let mut old: serde_json::Value = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .rfind(|e| e["payload"]["type"] == "lane.declared" && e["payload"]["lane"] == "main")
        .unwrap();
    old["seq"] = (seq + 1).into();
    old["id"] = "01OLDERDECLARATION00000001".into();
    old["payload"]["repos"].as_array_mut().unwrap().push(
        serde_json::json!({"path": ".worktrees/feat", "root": root_commit(&t.0.join("Web"))}),
    );
    t.append_raw_line(&old.to_string());
    assert_eq!(
        declared_paths(&t, "main"),
        vec!["Api", "Web", ".worktrees/feat"]
    );

    end_turn(&t, "s1");
    assert_eq!(
        declared_paths(&t, "main"),
        vec!["Api", "Web"],
        "{}",
        t.log()
    );
}
