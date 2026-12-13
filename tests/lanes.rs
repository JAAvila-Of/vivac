//! Resolving a working folder to the tree it belongs to and the lane it is
//! (`t594` §2.3), from outside the process: a lane folder is not something
//! any command writes yet, so these fabricate `.vivac/lane` by hand, the
//! same way `common::Sandbox::append_raw_line` fabricates log shapes no CLI
//! path writes yet either.

mod common;
use common::Sandbox;
use std::path::{Path, PathBuf};

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

/// Whether the output says `sentence`, ignoring where the lines break.
/// Paragraphs are wrapped to a fixed width, so a sentence lands across two
/// lines as often as not, and a test that compares the raw text fails on a
/// rewrap while claiming the wording changed.
fn says(out: &str, sentence: &str) -> bool {
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .contains(sentence)
}

fn run(dir: &Path, home: &Path, args: &[&str]) -> (String, i32) {
    let o = std::process::Command::new(BIN)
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

/// Same as `run`, with a payload on stdin -- the way a hook is called.
/// `common::Sandbox::run_stdin` does the same over a `Sandbox`; this file
/// builds its worktree roots by hand instead.
fn run_stdin(dir: &Path, home: &Path, args: &[&str], stdin: &str) -> (String, i32) {
    run_stdin_env(dir, home, args, stdin, &[])
}

/// [`run_stdin`] with extra variables in the hook's environment, the way
/// Claude Code hands its command hooks `CLAUDE_PROJECT_DIR`.
fn run_stdin_env(
    dir: &Path,
    home: &Path,
    args: &[&str],
    stdin: &str,
    vars: &[(&str, &Path)],
) -> (String, i32) {
    use std::io::Write;
    let mut command = std::process::Command::new(BIN);
    command
        .current_dir(dir)
        .envs(common::isolation_at(home))
        .env("TZ", "UTC")
        .env_remove("CLAUDE_PROJECT_DIR");
    for (key, value) in vars {
        command.env(key, value);
    }
    let mut child = command
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
        o.status.code().unwrap_or(-1),
    )
}

/// The `id` of line 1 of the log, which `d201` keys the registry by, read
/// the same way `tests/registry.rs` does.
fn first_event_id(c: &Sandbox) -> String {
    let log = c.0.join(".vivac").join("events");
    let text = std::fs::read_to_string(&log).expect("the log is there");
    let line = text.lines().next().expect("the log has a first line");
    let v: serde_json::Value = serde_json::from_str(line).expect("the first line parses");
    v["id"].as_str().expect("an event has an id").to_string()
}

/// A directory name nothing else in this file takes.
fn unique(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "vivac-lanes-{name}-{}-{n}-{ts}",
        std::process::id()
    ))
}

/// Writes `lane_dir/.vivac/lane` naming `project`, the shape `lane.rs`
/// writes -- fabricated rather than joined, since joining is a later task.
fn write_lane(lane_dir: &Path, project: &str) {
    let vivac_dir = lane_dir.join(".vivac");
    std::fs::create_dir_all(&vivac_dir).unwrap();
    std::fs::write(
        vivac_dir.join("lane"),
        format!(r#"{{"version":1,"id":"01LANEIDAAAAAAAAAAAAAAAAAAA","project":"{project}"}}"#),
    )
    .unwrap();
}

/// Seeds a project and hands back its id, so a lane elsewhere can name it.
/// The `push` and the `stack` after it are what enters it into the registry
/// in the first place (`f277`).
fn seed_project(name: &str) -> (Sandbox, String) {
    let c = Sandbox::new_seeded(name);
    c.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "seed the tree",
    ]);
    c.ok(&["stack"]);
    let project = first_event_id(&c);
    (c, project)
}

#[test]
fn a_lane_outside_the_tree_reads_it_through_the_registry() {
    let (tree, project) = seed_project("lanes-open");

    let lane_dir = unique("outside");
    std::fs::create_dir_all(&lane_dir).unwrap();
    write_lane(&lane_dir, &project);
    let deep = lane_dir.join("deep").join("er");
    std::fs::create_dir_all(&deep).unwrap();

    let (s, code) = run(&deep, tree.global_home(), &["open"]);

    assert_eq!(code, 0, "{s}");
    assert!(s.contains("Ship the release apparatus"), "{s}");

    std::fs::remove_dir_all(&lane_dir).ok();
}

#[test]
fn a_lane_whose_registry_entry_is_removed_refuses_with_exit_4() {
    let (tree, project) = seed_project("lanes-removed");

    let lane_dir = unique("removed");
    std::fs::create_dir_all(&lane_dir).unwrap();
    write_lane(&lane_dir, &project);
    let deep = lane_dir.join("deep");
    std::fs::create_dir_all(&deep).unwrap();

    // The tree itself is untouched; only the machine's memory of where it
    // lives is erased, by hand, the way a moved or reimaged registry would
    // leave it.
    std::fs::remove_file(tree.global_home().join("projects")).unwrap();

    let (s, code) = run(&deep, tree.global_home(), &["open"]);

    assert_eq!(code, 4, "{s}");
    assert!(s.contains("registry does not know"), "{s}");
    assert!(
        s.contains("Join it again") && s.contains("--join"),
        "the old advice sent a lost lane in circles, telling it to run \
         something in the tree's own folder while already standing in it: {s}"
    );

    std::fs::remove_dir_all(&lane_dir).ok();
}

/// `t594`: `init` inside a folder that already carries
/// somebody else's `.vivac/lane` -- exactly what `relocate` leaves the
/// origin holding -- must refuse rather than plant a second, empty tree
/// there and let `stack`/`push` go on writing to the one the lane names.
#[test]
fn init_refuses_a_folder_that_is_already_a_lane_of_another_tree() {
    let (_tree, project) = seed_project("lanes-init-refuses");

    let lane_dir = unique("init-foreign-lane");
    std::fs::create_dir_all(&lane_dir).unwrap();
    write_lane(&lane_dir, &project);

    let (s, code) = run(&lane_dir, &unique("init-foreign-lane-home"), &["init"]);

    assert_eq!(code, 1, "{s}");
    assert!(says(&s, "already a lane of another tree"), "{s}");
    assert!(
        !lane_dir.join(".vivac").join("events").exists(),
        "init must not have planted a second tree over the foreign lane"
    );

    std::fs::remove_dir_all(&lane_dir).ok();
}

/// `f719`'s third case, decided by the coordinator rather than guessed at:
/// a `.vivac/` that holds neither a tree of its own (no `config`, no
/// `events`) nor a lane file, sitting under a real tree, is not resolved
/// either way. Not to itself -- that is `f566`'s own fear, a half-deleted
/// tree silently treated as whole. Not to the tree above either -- that
/// is `f719`'s own measurement, a folder an undone join left behind
/// silently folded into someone else's product. The bytes on disk cannot
/// tell the two apart, so it refuses instead of picking one, naming both
/// ways out, the same family as `already_a_lane` (exit 1).
///
/// Fabricated by hand rather than reproduced through `--undo`, since the
/// fix `tests/setup_scenarios.rs::undoing_a_join_leaves_no_hollow_vivac_behind`
/// guards is precisely what stops `--undo` from producing this shape any
/// more.
#[test]
fn a_vivac_that_holds_neither_a_tree_nor_a_lane_under_a_real_one_refuses() {
    let c = Sandbox::new_seeded("hollow-under-real-tree");
    c.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "seed the tree",
    ]);

    let hollow = c.0.join("hollow");
    std::fs::create_dir_all(hollow.join(".vivac")).unwrap();
    std::fs::write(hollow.join(".vivac").join(".gitignore"), "*\n").unwrap();

    let (s, code) = run(&hollow, c.global_home(), &["open"]);

    assert_eq!(code, 1, "{s}");
    // `says` folds line breaks away: the folder name is a `Sandbox`'s own,
    // and `wrap` may land a line break anywhere in the prose around it
    // (`f720`, measured a second time in `hollow_vivac_refusal`).
    assert!(
        says(
            &s,
            "This folder has a .vivac/ that is neither a tree nor a lane"
        ),
        "{s}"
    );
    assert!(says(&s, "A tree sits above it, in "), "{s}");
    assert!(s.contains("Make it a tree of its own:  vivac init"), "{s}");
    assert!(
        s.contains("Or hand it back to the tree above by deleting the empty .vivac/ here."),
        "{s}"
    );
}

/// The refusal's own first remedy, followed literally (`d734`): `init` is
/// scoped out of `f719`'s refusal on purpose, since it is the one command
/// whose job is exactly "plant here" -- with a plan that shows the tree
/// above (`above_warning`) and asks before writing, so the choice is the
/// person's, not a guess. `--dry-run` carries that warning beside the
/// plan; `--yes` plants a tree of its own, not a lane of the one above;
/// and afterwards `open` here answers for the new tree, not the outer
/// one's focus.
#[test]
fn init_plants_its_own_tree_over_a_hollow_vivac_under_a_real_one() {
    let c = Sandbox::new_seeded("hollow-init-plants");
    c.ok(&[
        "push",
        "Ship the release apparatus",
        "--why",
        "seed the tree",
    ]);

    let hollow = c.0.join("hollow");
    std::fs::create_dir_all(hollow.join(".vivac")).unwrap();
    std::fs::write(hollow.join(".vivac").join(".gitignore"), "*\n").unwrap();

    let (dry, dry_code) = run(&hollow, c.global_home(), &["init", "--dry-run"]);
    assert_eq!(dry_code, 0, "{dry}");
    assert!(
        says(&dry, "This tree sits inside another one, in folder"),
        "{dry}"
    );
    assert!(says(&dry, "plant") && says(&dry, "the tree"), "{dry}");
    assert!(dry.contains("Nothing written: --dry-run."), "{dry}");
    assert!(
        !hollow.join(".vivac").join("events").is_file(),
        "a dry run must not plant"
    );

    let (out, code) = run(&hollow, c.global_home(), &["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        hollow.join(".vivac").join("events").is_file(),
        "init did not plant a tree of its own here:\n{out}"
    );
    assert!(
        !hollow.join(".vivac").join("lane").exists(),
        "the remedy is a tree of its own, not a lane of the one above"
    );

    let (open_out, open_code) = run(&hollow, c.global_home(), &["open"]);
    assert_eq!(open_code, 0, "{open_out}");
    assert!(
        !open_out.contains("Ship the release apparatus"),
        "open here still answered for the tree above, not the new one:\n{open_out}"
    );
}

// ---------------------------------------------------------------------------
// `t594` §4.5: a folder actually being declared a lane, rather than the
// resolution above, which only ever reads a `.vivac/lane` some other path
// already wrote. From here on, `init` writes it (`d723` piece B: declaring a
// lane moved from `setup` to `init` with the rest of the tree's own writes).
// ---------------------------------------------------------------------------

fn init_ok(dir: &Path, home: &Path) -> String {
    let (s, code) = run(dir, home, &["init", "--yes"]);
    assert_eq!(code, 0, "{s}");
    s
}

fn log_text(c: &Sandbox) -> String {
    std::fs::read_to_string(c.0.join(".vivac").join("events")).expect("the log is there")
}

/// Whether `dir` holds a tree of its own: `store::already_planted`'s own
/// definition, `config` **or** `events` (`t594`).
fn already_planted(dir: &Path) -> bool {
    dir.join(".vivac").join("config").is_file() || dir.join(".vivac").join("events").is_file()
}

/// (1): `init` in a second folder of the same product joins the tree
/// above as a new lane instead of planting a second one -- the bug this
/// task fixes: `.vivac/lane` appears with a fresh id, `lane.declared`
/// lands in the tree's own log, and no `config` or `events` appears
/// under the second folder.
#[test]
fn init_in_a_second_folder_joins_the_tree_above_as_a_new_lane() {
    let c = Sandbox::new_seeded("declare-second-folder");
    let second = c.0.join("v2");
    std::fs::create_dir_all(&second).unwrap();

    init_ok(&second, c.global_home());

    assert!(
        second.join(".vivac").join("lane").exists(),
        "the second folder never became a lane"
    );
    assert!(!already_planted(&second), "a second tree was planted");
    assert!(
        log_text(&c).contains("\"type\":\"lane.declared\""),
        "no lane.declared reached the tree's own log"
    );
}

/// (2): each folder keeps its own stack and its own focus -- pushing in
/// one never moves the other's.
#[test]
fn each_folder_keeps_its_own_stack_and_focus() {
    let c = Sandbox::new_seeded("declare-own-stack");
    let second = c.0.join("v2");
    std::fs::create_dir_all(&second).unwrap();
    init_ok(&second, c.global_home());

    c.ok(&["push", "Main lane work", "--why", "seed main"]);
    let (out, code) = run(
        &second,
        c.global_home(),
        &["push", "Second lane work", "--why", "seed second"],
    );
    assert_eq!(code, 0, "{out}");

    let (main_stack, code) = run(&c.0, c.global_home(), &["stack"]);
    assert_eq!(code, 0, "{main_stack}");
    assert!(main_stack.contains("Main lane work"), "{main_stack}");
    assert!(!main_stack.contains("Second lane work"), "{main_stack}");

    let (second_stack, code2) = run(&second, c.global_home(), &["stack"]);
    assert_eq!(code2, 0, "{second_stack}");
    assert!(second_stack.contains("Second lane work"), "{second_stack}");
    assert!(!second_stack.contains("Main lane work"), "{second_stack}");
}

/// (3): each folder's brief carries its own name in the header (`t594`
/// §5.1's `lane_name`), not the other's and not the bare id.
#[test]
fn each_folders_brief_names_its_own_lane_in_the_header() {
    let c = Sandbox::new_seeded("declare-brief-header");
    let second = c.0.join("v2");
    std::fs::create_dir_all(&second).unwrap();
    init_ok(&second, c.global_home());

    // `f721`: `new_seeded` already declares the founding lane at plant
    // time, after its own folder rather than the fallback `main` --
    // `setup_names_the_founding_lane_after_its_own_folder`
    // (`tests/init.rs`) covers that naming rule on its own; this test's
    // own point is that it is *this* folder's name, not the other one's.
    let folder_name = c.0.file_name().unwrap().to_string_lossy().into_owned();
    let (main_brief, code) = run(&c.0, c.global_home(), &["brief"]);
    assert_eq!(code, 0, "{main_brief}");
    assert!(
        main_brief.contains(&format!("lane: {folder_name}")),
        "{main_brief}"
    );

    let (second_brief, code2) = run(&second, c.global_home(), &["brief"]);
    assert_eq!(code2, 0, "{second_brief}");
    assert!(second_brief.contains("lane: v2"), "{second_brief}");
}

/// (4): running `init` again in the same folder, with nothing changed,
/// does not leave a second `lane.declared` behind (`t594` §4.5.2, case
/// (e)).
#[test]
fn running_init_again_unchanged_does_not_write_a_second_event() {
    let c = Sandbox::new_seeded("declare-no-repeat");
    let second = c.0.join("v2");
    std::fs::create_dir_all(&second).unwrap();
    init_ok(&second, c.global_home());

    let before = log_text(&c);
    let out = init_ok(&second, c.global_home());
    assert!(
        out.contains("Nothing to write: this project is already set up."),
        "{out}"
    );
    assert_eq!(before, log_text(&c), "a second run wrote to the log");
}

// (5) used to live here: `init_on_an_existing_trees_own_folder_declares_main_and_changes_nothing_else`
// proved that running `init` in a tree of today -- one that had never run
// with a flag that declares a lane -- declares `main` and changes nothing
// else, the header's own lane name moving from the fallback `main` to the
// folder's own name. `f721` removed the state that test's whole point
// depended on: every plant declares its founding lane immediately now,
// bare or not, so a tree whose folder holds one but has not yet declared
// it cannot exist any more, and there is no `init` call left that can be
// the "before" half of that comparison. `each_folders_brief_names_its_own_lane_in_the_header`,
// above, still covers the one part of it that survives: the header
// carries this folder's own name.

// ---------------------------------------------------------------------------
// `t594`.
// ---------------------------------------------------------------------------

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

// `plant_undeclared` used to live here: `d734` moved it to `common`, word
// for word, once the same function existed in this file and
// `tests/init.rs` too (`f724`'s own lesson about two hand copies
// drifting apart). Most of the fixtures and tests below need exactly its
// undeclared start, to lay their own hand-crafted first line on top of
// (`append_raw_line`, this file's own escape hatch for a shape no CLI
// path writes any more, per its own module doc above).

/// A repository with one commit at a fresh `root`, a linked worktree of
/// it at `root`-`feature`, and a fresh `VIVAC_HOME` with the root's tree
/// already `init`ed. Both round 1 and round 2 of the worktree finding
/// need exactly this to reach the point where `setup` runs in `feature`.
fn worktree_fixture(prefix: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = unique(&format!("worktree-{prefix}-root"));
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);

    let home = unique(&format!("worktree-{prefix}-home"));
    common::plant_undeclared(&root, prefix);

    let feature = root.parent().unwrap().join(format!(
        "{}-feature",
        root.file_name().unwrap().to_string_lossy()
    ));
    git(&root, &["worktree", "add", &feature.display().to_string()]);

    (root, feature, home)
}

/// Finding 1 (high): a linked worktree sits *beside* the tree's own
/// folder, not above it, so the upward walk never finds it and the only
/// way back is the registry. `setup` used to be the one command that
/// never noted one, which left the worktree unable to read its own
/// `brief` ever again once it declared a lane there. Joining is `init`'s
/// alone since `d723` piece B, and `init` notes the tree it joins, the
/// same as any other command that writes to it.
#[test]
fn init_in_a_linked_worktree_registers_the_tree_it_joins() {
    let (root, feature, home) = worktree_fixture("registers");

    let (init_out, init_code) = run(&feature, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");

    let (brief_out, brief_code) = run(&feature, &home, &["brief"]);
    assert_eq!(brief_code, 0, "{brief_out}");
    assert!(
        !brief_out.contains("--join"),
        "the worktree came back unusable:\n{brief_out}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&feature).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `t594`: `registry::note` swallows its own errors by
/// design (`f603`), so noting the tree on its own cannot be what keeps a
/// linked worktree usable -- a `VIVAC_HOME` that cannot be written to
/// would leave it in exit 4 just the same, silently. What actually fixes
/// it is `resolve_lane` trying the worktree's main copy on its own, the
/// same retry `locate_from` already does for a folder with no lane file
/// at all. The registry is deleted entirely here, not just left unable
/// to write, to prove that path is not what this depends on any more.
#[test]
fn init_in_a_linked_worktree_still_works_with_the_registry_gone() {
    let (root, feature, home) = worktree_fixture("noreg");
    let _root = RemoveOnDrop(root);
    let _feature = RemoveOnDrop(feature.clone());
    let _home = RemoveOnDrop(home.clone());

    let (init_out, init_code) = run(&feature, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");

    std::fs::remove_dir_all(&home).ok();
    assert!(!home.exists(), "the registry survived its own deletion");

    // `brief` below is free to recreate `home` on its own -- it is the
    // registry's own folder, not a test fixture -- and `_home` above
    // still has to sweep up whatever it leaves behind.
    let (brief_out, brief_code) = run(&feature, &home, &["brief"]);
    assert_eq!(brief_code, 0, "{brief_out}");
    assert!(
        !brief_out.contains("--join"),
        "the worktree came back unusable with the registry gone:\n{brief_out}"
    );
}

/// Finding 5 (media-baja): `unchanged` used to decide `needs_lock` too, so
/// a config whose lanes sentence was removed by hand -- or by an older
/// `Store::open` regenerating one that went missing before it knew a lane
/// event counts -- never got relocked by a later `init` that had nothing
/// new to declare.
#[test]
fn init_relocks_the_config_when_its_lanes_sentence_was_removed_by_hand() {
    let c = Sandbox::new_seeded("declare-relock");
    init_ok(&c.0, c.global_home());

    let config_path = c.0.join(".vivac").join("config");
    let mut cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    cfg["version"] = serde_json::json!(1);
    std::fs::write(
        &config_path,
        format!("{}\n", serde_json::to_string_pretty(&cfg).unwrap()),
    )
    .unwrap();

    let out = init_ok(&c.0, c.global_home());
    let after = std::fs::read_to_string(&config_path).unwrap();
    assert!(
        after.contains("this tree holds lanes"),
        "the sentence did not come back:\n{after}\n\n{out}"
    );
    // `t594`: this run recorded no thread at all, only closed the
    // lock again, and the message has to say that rather than the
    // sentence a real declaration earns.
    assert!(
        says(
            &out,
            "init wrote in it: the sentence that stops an older vivac"
        ),
        "{out}"
    );
    assert!(!says(&out, "this folder's own thread"), "{out}");
}

// ---------------------------------------------------------------------------
// `t594` task 8: a linked worktree that is nobody's lane yet joins the tree
// the first time anything writes from it, and a folder whose `main` was
// claimed elsewhere can read but not write.
// ---------------------------------------------------------------------------

/// A repository with one commit at a fresh `root`, and a linked worktree of
/// it *inside* `root` at `root/feature` -- `git worktree add feature`, run
/// from `root` itself, the shape a harness that keeps its worktrees beside
/// the checkout leaves behind.
fn worktree_inside_fixture(prefix: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = unique(&format!("worktree-in-{prefix}-root"));
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);

    let home = unique(&format!("worktree-in-{prefix}-home"));
    common::plant_undeclared(&root, prefix);

    let feature = root.join("feature");
    git(&root, &["worktree", "add", "feature"]);

    (root, feature, home)
}

/// Appends a line straight to `tree_root/.vivac/events`: the same escape
/// hatch `common::Sandbox::append_raw_line` gives the tests in this crate's
/// other files, for a tree this file builds by hand rather than through a
/// `Sandbox`.
fn append_raw_line(tree_root: &Path, line: &str) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(tree_root.join(".vivac").join("events"))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// Locks `tree_root`'s config to the lanes sentence by hand, the same
/// change `Store::lock_lanes_in_config` makes, so a test that seeds a
/// `lane.declared` with `append_raw_line` -- which never touches the
/// config -- still leaves the tree looking like one where a real `setup`
/// or a real auto-join already ran. `t594` gates joining a
/// worktree on nothing less than this.
fn seed_lanes_config(tree_root: &Path) {
    let path = tree_root.join(".vivac").join("config");
    let mut cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    cfg["version"] = serde_json::json!(
        "this tree holds lanes, and this vivac is too old to read them: update vivac"
    );
    std::fs::write(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&cfg).unwrap()),
    )
    .unwrap();
}

/// The `id` a `.vivac/lane` file names.
fn lane_id_of(lane_dir: &Path) -> String {
    let text =
        std::fs::read_to_string(lane_dir.join(".vivac").join("lane")).expect("the lane file reads");
    let v: serde_json::Value = serde_json::from_str(&text).expect("the lane file parses");
    v["id"]
        .as_str()
        .expect("a lane file names an id")
        .to_string()
}

/// (1): a worktree nested inside the lane's own folder. Before it writes,
/// its brief has no `HERE` -- nothing is on its stack yet, because it reads
/// from a lane nobody has written to. After a `push`, it has its own
/// `.vivac/lane` naming a fresh id, a `lane.declared` in the tree's own
/// log, and its own stack, kept apart from `root`'s.
#[test]
fn a_worktree_inside_the_lanes_folder_joins_on_its_first_write() {
    let (root, feature, home) = worktree_inside_fixture("joins");
    // `t594`: joining on its own requires the tree to
    // already have a lane declared somewhere, so this stands in for a
    // `setup` that ran before `feature` ever existed.
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let (before, code) = run(&feature, &home, &["brief"]);
    assert_eq!(code, 0, "{before}");
    assert!(!before.contains("<== HERE"), "{before}");

    let (out, code) = run(&feature, &home, &["push", "Feature work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").exists(),
        "no lane file appeared in the worktree"
    );
    let lane_id = lane_id_of(&feature);
    assert_ne!(
        lane_id, "main",
        "the worktree joined signing as main itself"
    );

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains("\"type\":\"lane.declared\""),
        "no lane.declared reached the tree's own log:\n{log}"
    );
    assert!(
        log.contains(&lane_id),
        "the log's lane.declared does not name the id the worktree just minted:\n{log}"
    );

    let (root_stack, code) = run(&root, &home, &["stack"]);
    assert_eq!(code, 0, "{root_stack}");
    assert!(!root_stack.contains("Feature work"), "{root_stack}");

    let (feature_stack, code) = run(&feature, &home, &["stack"]);
    assert_eq!(code, 0, "{feature_stack}");
    assert!(feature_stack.contains("Feature work"), "{feature_stack}");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// (2): `git worktree add ../feature`, outside `root`'s own folder. It
/// joins exactly the same way, found through its main copy the same way
/// `setup` already was (`t594`).
#[test]
fn a_worktree_outside_the_folder_joins_through_its_main_copy() {
    let (root, feature, home) = worktree_fixture("outside-joins");
    // `t594`: joining on its own requires the tree to
    // already have a lane declared somewhere. `feature` sits outside
    // `root` entirely, so seeding this after it exists cannot make
    // `repos::scan` find it and change what this test is proving.
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let (out, code) = run(&feature, &home, &["add", "Outside work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").exists(),
        "no lane file appeared in the worktree"
    );
    let lane_id = lane_id_of(&feature);

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains(&lane_id) && log.contains("\"type\":\"lane.declared\""),
        "no lane.declared naming the worktree's id reached the tree's own log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&feature).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// (3): the worktree's own repository inherits the root commit `main`
/// already declared for it, and never asks git for one of its own -- the
/// seeded value is not one `git rev-list` could ever produce, so if
/// anything here called out to git, the value the new lane declares would
/// not match it.
#[test]
fn a_pending_worktree_inherits_the_declared_root_commit_without_git() {
    let (root, feature, home) = worktree_inside_fixture("inherits-root");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":".","root":"01NOTARELCOMMITAAAAAAAAAAA"}]}}"#,
    );
    // `t594`: joining on its own requires the tree to
    // already have a lane declared somewhere.
    seed_lanes_config(&root);

    let (out, code) = run(&feature, &home, &["add", "Inherits root", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    // Line 1 is the seed above, unchanged; line 2 is the worktree's own
    // join, and it is that second line -- not the seed still sitting
    // there -- that has to carry the inherited value.
    let joined = log
        .lines()
        .nth(1)
        .expect("the worktree's own join wrote a second line");
    assert!(
        joined.contains("\"type\":\"lane.declared\""),
        "the second line is not the worktree's own join:\n{log}"
    );
    assert!(
        !joined.contains("\"lane\":\"main\""),
        "the second line still signs as main:\n{log}"
    );
    assert!(
        says(joined, r#""root":"01NOTARELCOMMITAAAAAAAAAAA""#),
        "the worktree's own lane.declared does not carry the root main already declared:\n{joined}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `f609`: a worktree that joins before `main` ever carried a root commit
/// for its own repository copies that absence forward
/// (`ops::resolve_whose`) and keeps it -- nothing revisits the worktree's
/// own declaration once `main` later gains one of its own. `setup` run
/// again in `root`, for real this time, has to notice and redeclare it.
#[test]
fn a_worktrees_own_lane_is_declared_with_the_root_commit_it_shares() {
    let (root, feature, home) = worktree_inside_fixture("gains-root");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let (out, code) = run(&feature, &home, &["push", "Feature work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");
    let lane_id = lane_id_of(&feature);
    let joined = std::fs::read_to_string(root.join(".vivac").join("events"))
        .unwrap()
        .lines()
        .nth(1)
        .expect("the worktree's own join wrote a second line")
        .to_string();
    assert!(
        joined.contains(&lane_id) && !joined.contains("\"root\""),
        "the worktree should have joined with no root to inherit yet:\n{joined}"
    );

    let real_root = real_root_commit(&root);

    init_ok(&root, &home);

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    let declared_again = log
        .lines()
        .rfind(|l| l.contains(&lane_id) && l.contains("\"type\":\"lane.declared\""))
        .expect("the worktree's lane never appears again after main gained a root");
    assert!(
        declared_again.contains(&format!("\"root\":\"{real_root}\"")),
        "the worktree's own lane still names no root commit -- or the wrong \
         one -- after main gained the real one:\n{declared_again}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `git rev-list --max-parents=0 HEAD` in `repo`, the way `repos::scan`
/// itself finds a root commit -- read here so a test can check the log
/// names the very same value setup would have found, rather than merely
/// that it names something.
fn real_root_commit(repo: &Path) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-list", "--max-parents=0", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `--dry-run` has to preview the very write `f609`'s own fix performs:
/// otherwise a run that promises "this is what would happen" stays quiet
/// about a whole class of write, which is worse than not previewing it at
/// all -- whoever reads the plan walks away not knowing this exists.
#[test]
fn init_dry_run_names_a_stale_worktree_it_would_redeclare() {
    let (root, feature, home) = worktree_inside_fixture("dry-run-stale");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let (out, code) = run(&feature, &home, &["push", "Feature work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");
    let before = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();

    let (out, code) = run(&root, &home, &["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        says(&out, "redeclare")
            && says(&out, "1 worktree lane with the repositories this run found"),
        "the dry-run plan never named the stale worktree lane it would fix:\n{out}"
    );

    let after = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert_eq!(before, after, "--dry-run must not have written anything");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The other half of the same promise: a tree with no stale worktree lane
/// to redeclare has to stay silent about it. A worktree that exists but
/// never joined -- `feature` here never wrote anything -- must not be
/// mistaken for one that needs fixing either.
#[test]
fn init_dry_run_says_nothing_about_worktree_lanes_when_none_are_stale() {
    let (root, _feature, home) = worktree_inside_fixture("dry-run-no-stale");

    let (out, code) = run(&root, &home, &["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        !out.contains("worktree lane"),
        "the dry-run plan mentions a worktree lane with none to redeclare:\n{out}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `f609`'s own gate, once fixed, still had a hole: a run whose own lane
/// has nothing new to declare never reached `write_lane` at all, so a
/// worktree stuck with no root commit from before this fix existed would
/// stay stuck on every such run forever, the moment this folder's own
/// declaration had settled -- which, for a tree that already ran a
/// version with root-tracking at least once, is the ordinary case, not
/// the rare one. Seeded by hand to look exactly like that history: `main`
/// already carries the real root commit, and the worktree's own
/// `.vivac/lane` already exists from an earlier join that copied `None`
/// forward and was never revisited.
#[test]
fn init_still_fixes_a_stale_worktree_when_its_own_lane_is_unchanged() {
    let (root, feature, home) = worktree_inside_fixture("gate-unchanged");
    let real_root = real_root_commit(&root);
    let folder_name = root.file_name().unwrap().to_string_lossy().into_owned();

    append_raw_line(
        &root,
        &format!(
            r#"{{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{{"type":"lane.declared","lane":"main","name":"{folder_name}","repos":[{{"path":".","root":"{real_root}"}}]}}}}"#
        ),
    );
    append_raw_line(
        &root,
        r#"{"seq":2,"id":"01SEEDJOINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:01Z","actor":"a_test0000000","lane":"01LANEIDAAAAAAAAAAAAAAAAAAA","payload":{"type":"lane.declared","lane":"01LANEIDAAAAAAAAAAAAAAAAAAA","name":"feature","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);
    write_lane(&feature, "01SEEDMAINAAAAAAAAAAAAAAAA");

    init_ok(&root, &home);

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    let declared_again = log
        .lines()
        .rfind(|l| {
            l.contains("01LANEIDAAAAAAAAAAAAAAAAAAA") && l.contains("\"type\":\"lane.declared\"")
        })
        .expect("the worktree's lane never appears again");
    assert!(
        declared_again.contains(&format!("\"root\":\"{real_root}\"")),
        "the stale worktree lane was never redeclared once main's own \
         declaration had already settled:\n{declared_again}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `t594`: a worktree that has not joined yet reads from
/// `ops::PENDING_VIEW`, an empty lane name, and the header used to print
/// that empty string verbatim -- `lane: ` with nothing after the colon,
/// the one byte of output that changed on a tree nobody had written to
/// from this folder yet.
#[test]
fn a_worktree_that_has_not_joined_yet_says_so_in_its_own_brief() {
    let (root, feature, home) = worktree_inside_fixture("not-joined");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let (before, code) = run(&feature, &home, &["brief"]);
    assert_eq!(code, 0, "{before}");
    let header = before.lines().next().unwrap_or("");
    assert!(
        says(header, "lane: not joined yet"),
        "a pending worktree's header does not say it has not joined yet:\n{header}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `t594`, the panic recipe reproduced whole: `setup`
/// declares `main` for real, then `.vivac/events` is deleted by hand --
/// crash, a bad `rm`, does not matter which -- and a `push` from a
/// worktree that has never joined anything reads the gate. `config`
/// still says this tree holds lanes; the log, which is where the truth
/// actually lives, says nothing was ever declared, because there is
/// nothing left to read. The gate now asks the log, so it answers no,
/// and this write takes the same branch it always took before lanes
/// existed at all -- signs `main`, recreates `events` -- exactly the
/// recovery the tree's own folder already gets for the same missing
/// file. What this proves is the absence of the panic `ops.rs:381` used
/// to raise here, not a refusal: `first_event_id`'s own `Failure` is for
/// a state this recipe can no longer reach (a lane the fold call this
/// with genuinely believes was declared, whose log still has nothing).
#[test]
fn a_worktree_recreates_a_vanished_log_and_signs_main_like_the_tree_does() {
    let root = unique("panic-recipe-root");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    let home = unique("panic-recipe-home");
    let (init_out, init_code) = run(&root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    init_ok(&root, &home);

    let feature = root.join("wt");
    git(&root, &["worktree", "add", "wt"]);
    std::fs::remove_file(root.join(".vivac").join("events")).unwrap();

    let (out, code) = run(&feature, &home, &["push", "Feature work", "--why", "seed"]);
    assert_eq!(
        code, 0,
        "the recipe still fails instead of recovering:\n{out}"
    );
    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "the worktree minted a lane over a tree the log no longer backs up"
    );
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        log.lines().all(|l| l.contains("\"lane\":\"main\"")),
        "something signed as other than main once the log had nothing declared:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The mirror case, from the same finding: `config` is reverted to a
/// version older than lanes by hand -- the same shape
/// `setup_relocks_the_config_when_its_lanes_sentence_was_removed_by_hand`
/// already exercises -- while the log still names two real lanes. The
/// gate has to side with the log here too: a worktree joining for the
/// first time still mints its own lane and signs with it, rather than
/// reading `config`'s stale answer and folding silently into `main`.
#[test]
fn a_worktree_still_joins_when_config_is_stale_but_the_log_has_real_lanes() {
    let (root, feature, home) = worktree_inside_fixture("config-reverted");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    append_raw_line(
        &root,
        r#"{"seq":2,"id":"01SEEDOTHERAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:01Z","actor":"a_test0000000","lane":"01OTHERLANEAAAAAAAAAAAAAAA","payload":{"type":"lane.declared","lane":"01OTHERLANEAAAAAAAAAAAAAAA","name":"other","repos":[{"path":"../other-worktree"}]}}"#,
    );
    let config_path = root.join(".vivac").join("config");
    let mut cfg: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    cfg["version"] = serde_json::json!(1);
    std::fs::write(
        &config_path,
        format!("{}\n", serde_json::to_string_pretty(&cfg).unwrap()),
    )
    .unwrap();

    let (out, code) = run(&feature, &home, &["push", "Feature work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").exists(),
        "the worktree read config's reverted answer and never joined"
    );
    let lane_id = lane_id_of(&feature);
    assert_ne!(
        lane_id, "main",
        "the worktree signed as main despite the log"
    );
    assert_ne!(lane_id, "01OTHERLANEAAAAAAAAAAAAAAA", "{lane_id}");
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains(&lane_id) && log.contains("\"type\":\"lane.declared\""),
        "no lane.declared naming the worktree's own id reached the log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// A second, independent spelling of `target` at `alias`: a junction on
/// Windows (`mklink /J`, which asks for no privilege a normal account
/// lacks) and a symlink on Unix. `false` when the platform refuses --
/// answered rather than asserted, so the one caller of this asserts on
/// it out loud instead of passing in the one shape that was supposed
/// to fail.
#[cfg(windows)]
fn make_second_spelling(alias: &Path, target: &Path) -> bool {
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(alias)
        .arg(target)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[cfg(unix)]
fn make_second_spelling(alias: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, alias).is_ok()
}

/// `t594`, the Windows-CI finding: `ops::repo_at` compares a path this
/// process built by hand against one `anchor::main_copy_of` read out of
/// files git itself wrote, and git always resolves those to one
/// canonical spelling. A folder reached through a second spelling of the
/// same name -- an 8.3 alias in a CI runner's temp folder is what
/// actually triggered this, a junction here because it is reproducible
/// on demand -- textually disagrees with git's own spelling even though
/// both name the same folder, and the worktree used to join with no
/// declared root commit to inherit, in silence.
#[test]
fn a_worktree_found_through_a_second_spelling_still_inherits_the_root_commit() {
    let real_root = unique("second-spelling-root");
    std::fs::create_dir_all(&real_root).unwrap();
    git(&real_root, &["init", "-q"]);
    git(&real_root, &["config", "user.email", "t@example.com"]);
    git(&real_root, &["config", "user.name", "t"]);
    std::fs::write(real_root.join("f.txt"), "x").unwrap();
    git(&real_root, &["add", "."]);
    git(&real_root, &["commit", "-q", "-m", "first"]);
    let home = unique("second-spelling-home");
    let (init_out, init_code) = run(&real_root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    init_ok(&real_root, &home);
    git(&real_root, &["worktree", "add", "wt"]);

    let root_line = std::fs::read_to_string(real_root.join(".vivac").join("events"))
        .unwrap()
        .lines()
        .next()
        .expect("setup wrote a first line")
        .to_string();
    let root_commit = serde_json::from_str::<serde_json::Value>(&root_line).unwrap()["payload"]
        ["repos"][0]["root"]
        .as_str()
        .expect("setup's own lane.declared names a root commit")
        .to_string();

    // A silent early return here used to be indistinguishable from this
    // test never running at all: `cargo test` only shows a passing
    // test's own stdout on request, so a platform that could not make a
    // second spelling left the suite green with nothing to see why. A
    // hard failure is loud on every platform, with no flag needed --
    // and every platform this suite runs on, junctions and symlinks
    // alike, can make one.
    let alias = unique("second-spelling-alias");
    assert!(
        make_second_spelling(&alias, &real_root),
        "this platform would not create a second spelling of the same folder, \
         so the shape this test exists to exercise never got made"
    );

    let (out, code) = run(
        &alias.join("wt"),
        &home,
        &["push", "Feature work", "--why", "seed"],
    );
    assert_eq!(code, 0, "{out}");

    let log = std::fs::read_to_string(real_root.join(".vivac").join("events")).unwrap();
    let joined = log
        .lines()
        .nth(2)
        .expect("the worktree's own join wrote a third line");
    assert!(
        joined.contains("\"type\":\"lane.declared\""),
        "the third line is not the worktree's own join:\n{log}"
    );
    assert!(
        says(joined, &format!(r#""root":"{root_commit}""#)),
        "the worktree reached through a second spelling did not inherit the root \
         commit:\n{joined}"
    );

    std::fs::remove_dir_all(&real_root).ok();
    std::fs::remove_dir_all(&home).ok();
    std::fs::remove_dir_all(&alias).ok();
}

/// Writes the `.git` file a linked worktree and a submodule both carry: a
/// file at `working_dir` naming a `gitdir` elsewhere. Without a `commondir`
/// inside that `gitdir`, this is exactly what a submodule looks like --
/// `anchor::linked_worktree`'s own criterion (`t594` task 4).
fn write_submodule_git_file(working_dir: &Path, gitdir: &Path) {
    std::fs::create_dir_all(working_dir).unwrap();
    std::fs::create_dir_all(gitdir).unwrap();
    std::fs::write(
        working_dir.join(".git"),
        format!("gitdir: {}\n", gitdir.display()),
    )
    .unwrap();
}

/// (4): a submodule inside a linked worktree is not a worktree of its own
/// (`t594` task 4) and does not mint a lane of its own either: it stays
/// part of whatever lane already contains it, here `main`, since the
/// worktree around it never joined.
#[test]
fn a_submodule_inside_a_worktree_does_not_join_a_lane_of_its_own() {
    let (root, feature, home) = worktree_inside_fixture("submodule");
    let sub = feature.join("sub");
    write_submodule_git_file(&sub, &feature.join("sub-gitdir"));

    let (out, code) = run(&sub, &home, &["add", "From the submodule", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    assert!(
        !sub.join(".vivac").join("lane").exists(),
        "the submodule minted a lane of its own"
    );
    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "the worktree around the submodule joined a lane on the submodule's behalf"
    );
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        !log.contains("\"type\":\"lane.declared\""),
        "a lane.declared reached the log for a folder that never asked to join:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// `f606`: a submodule inside a linked worktree comes out as that worktree
/// (`store::Located::worktree`'s own doc) -- `anchor::linked_worktree` has
/// its own walk that keeps looking above the submodule's own `.git` rather
/// than stopping there. Unlike the test above, `main` already has a lane
/// declared here, so the write from inside `sub` actually reaches the step
/// that asks whether it sits inside a worktree of its own (`t594` §2.3): it
/// joins `feature`, the worktree that actually contains it, rather than
/// signing silently as `main`.
#[test]
fn a_submodule_inside_a_linked_worktree_is_seen_as_one() {
    let (root, feature, home) = worktree_inside_fixture("submodule-seen");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let sub = feature.join("sub");
    write_submodule_git_file(&sub, &feature.join("sub-gitdir"));

    let (out, code) = run(
        &sub,
        &home,
        &["push", "From the submodule", "--why", "seed"],
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").exists(),
        "a write from inside the submodule should have joined the worktree \
         that contains it, not signed as main with no lane file at all"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// (5), §6.9: with `lane.claimed` seeded by hand, a folder that holds the
/// tree but is not one of its lanes can still be read, and cannot write.
#[test]
fn a_folder_whose_main_was_claimed_elsewhere_can_read_but_not_write() {
    let c = Sandbox::new_seeded("claimed-main");
    c.append_raw_line(
        r#"{"seq":1,"id":"01SEEDCLAIMAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.claimed","lane":"main"}}"#,
    );

    let (brief, code) = c.run(&["brief"]);
    assert_eq!(code, 0, "{brief}");

    let (out, code) = c.run(&["push", "x", "--why", "y"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        says(
            &out,
            "This folder holds the tree but is not one of its lanes"
        ),
        "{out}"
    );
}

/// (5b), §6.9's own exception: the refusal above is about a folder with
/// **nothing on disk** answering `main` by default -- not about the word
/// `main` itself. A folder whose own `.vivac/lane` file names `main`, which
/// is exactly what `relocate` (`t594` §4.6) leaves at the folder a tree
/// moves out of, is still one of the tree's lanes and keeps writing, even
/// once `main_claimed` is true.
#[test]
fn a_folder_whose_own_lane_file_names_main_keeps_writing() {
    let c = Sandbox::new_seeded("lane-file-names-main");
    // `f721`: `new_seeded` already declares `main` for real as `seq` 1,
    // with a real, random project id -- so the lane file below has to
    // name *that* id, not a fabricated one, for `resolve_lane` to read
    // this folder as its own tree rather than an unresolvable lane of
    // one. This hand-crafted claim follows the real declaration as `seq`
    // 2 rather than colliding with it.
    let real_project = first_event_id(&c);
    c.append_raw_line(
        r#"{"seq":2,"id":"01SEEDCLAIMBAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.claimed","lane":"main"}}"#,
    );
    std::fs::write(
        c.0.join(".vivac").join("lane"),
        format!(r#"{{"version":1,"id":"main","project":"{real_project}"}}"#),
    )
    .unwrap();

    let (out, code) = c.run(&["push", "x", "--why", "y"]);
    assert_eq!(code, 0, "{out}");
    // More than exit 0: the push has to have actually landed on the log
    // and on the stack, not merely returned success over a write that
    // silently did nothing.
    let log = std::fs::read_to_string(c.0.join(".vivac").join("events")).unwrap();
    assert!(
        log.contains(r#""type":"node.created""#) && log.contains(r#""title":"x""#),
        "the push must have written the node it was given: {log}"
    );
    assert!(
        says(&c.ok(&["stack"]), "x"),
        "the pushed node must be on the stack afterwards"
    );
}

/// (6): a worktree `main` already declared as one of its own repositories
/// does not join a lane of its own -- it is that lane's repository at that
/// path, and nothing more (step 1, rule 2).
#[test]
fn a_worktree_already_declared_as_a_repo_does_not_join_a_new_lane() {
    let (root, feature, home) = worktree_inside_fixture("already-declared");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."},{"path":"feature"}]}}"#,
    );

    let (out, code) = run(
        &feature,
        &home,
        &["add", "Should stay main", "--why", "seed"],
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "an already-declared repository still minted a lane of its own"
    );
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert_eq!(
        log.matches("\"type\":\"lane.declared\"").count(),
        1,
        "a second lane.declared reached the log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// (7): looking joins nothing. Opening a brief inside a linked worktree
/// that never wrote leaves no `.vivac/lane` and no event -- a worktree the
/// harness throws away must not leave a lane behind for having been read.
#[test]
fn looking_inside_an_unjoined_worktree_leaves_no_trace() {
    let (root, feature, home) = worktree_inside_fixture("looking");

    let (brief, code) = run(&feature, &home, &["brief"]);
    assert_eq!(code, 0, "{brief}");
    let (why, code) = run(&feature, &home, &["why", "1"]);
    assert_eq!(code, 2, "{why}");

    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "looking left a lane file behind"
    );
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    assert!(
        log.is_empty(),
        "looking wrote to the tree's own log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

// ---------------------------------------------------------------------------
// `t594`: joining moved from `lock_for_write` to `emit`, so a
// command that refuses before it has anything to write never joins either.
// ---------------------------------------------------------------------------

/// Finding B: `pop` on an empty stack, `note` naming an id that does not
/// resolve, and a title the redaction guard refuses -- three ways an
/// operation can fail after `lock_for_write` ran and before it ever calls
/// `emit`. Every one of them used to leave `feature/.vivac/lane`, a
/// `lane.declared` for `main` and a config locked to "this tree holds
/// lanes" behind, on a tree nobody had run `setup` on and a command that
/// changed nothing of its own.
#[test]
fn a_refusal_from_an_unjoined_worktree_leaves_nothing_written() {
    let (root, feature, home) = worktree_inside_fixture("refusal-writes-nothing");
    let config_before = std::fs::read_to_string(root.join(".vivac").join("config")).unwrap();

    let scenarios: [(&[&str], i32); 3] = [
        (&["pop"], 2),
        (&["note", "99", "x"], 2),
        (
            &[
                "add",
                "ghp_16C7e42F292c6912E7710c838347Ae178B4a",
                "--why",
                "seed",
            ],
            3,
        ),
    ];
    for (args, want_code) in scenarios {
        let (out, code) = run(&feature, &home, args);
        assert_eq!(code, want_code, "{args:?}: {out}");
        assert!(
            !feature.join(".vivac").join("lane").exists(),
            "{args:?} left a lane file behind"
        );
    }

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    assert!(
        log.is_empty(),
        "a refusal wrote to the tree's own log:\n{log}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".vivac").join("config")).unwrap(),
        config_before,
        "a refusal locked the config"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// Finding A: the same `push`, from two sibling worktrees, one door each.
/// Before this fix, the CLI door joined and the MCP door signed `main` and
/// put the node on the founding lane's own stack -- the exact "the log
/// says the work happened on a branch it did not happen on" this work
/// opened with, intact behind the door the agent actually writes through.
#[test]
fn mcp_joins_a_worktree_the_same_way_the_cli_does() {
    use std::io::{BufRead, Write};

    let root = unique("mcp-joins-root");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    let home = unique("mcp-joins-home");
    common::plant_undeclared(&root, "mcp-joins");
    // `t594`: joining on its own requires the tree to
    // already have a lane declared somewhere, so this stands in for a
    // `setup` that ran before either worktree existed.
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let cli_feature = root.join("cli-feature");
    let mcp_feature = root.join("mcp-feature");
    git(&root, &["worktree", "add", "cli-feature"]);
    git(&root, &["worktree", "add", "mcp-feature"]);

    let (out, code) = run(&cli_feature, &home, &["push", "CLI work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        cli_feature.join(".vivac").join("lane").exists(),
        "the CLI door never joined"
    );

    let mut child = std::process::Command::new(BIN)
        .current_dir(&mcp_feature)
        .envs(common::isolation_at(&home))
        .env("TZ", "UTC")
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = std::io::BufReader::new(child.stdout.take().unwrap());
    fn ask(input: &mut impl Write, output: &mut impl BufRead, line: &str) -> String {
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
        let mut buf = String::new();
        output.read_line(&mut buf).unwrap();
        buf
    }
    ask(
        &mut input,
        &mut output,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
    );
    writeln!(
        input,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    input.flush().unwrap();
    let reply = ask(
        &mut input,
        &mut output,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"vivac_push","arguments":{"title":"MCP work","why":"seed"}}}"#,
    );
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        !reply.contains("\"isError\":true"),
        "the MCP call itself failed: {reply}"
    );

    assert!(
        mcp_feature.join(".vivac").join("lane").exists(),
        "the MCP door never joined its own worktree:\n{reply}"
    );

    let (root_stack, code) = run(&root, &home, &["stack"]);
    assert_eq!(code, 0, "{root_stack}");
    assert!(
        !root_stack.contains("MCP work"),
        "the MCP write landed on the founding lane's stack:\n{root_stack}"
    );
    assert!(!root_stack.contains("CLI work"), "{root_stack}");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

// `web` reaches `Registry::open` through the very same path `mcp::serve`
// does (`Project::open`, given a `Whose` per root); `mcp_joins_a_worktree_
// the_same_way_the_cli_does` above is what proves that path itself joins,
// and there is no second implementation under `web` left to prove
// separately -- see `src/web/mod.rs::serve`.

/// Closed for real later in `t594`: the §6.9 refusal's own
/// remedy is `vivac init`, and running it in the very folder §6.9 refuses
/// used to refuse too, citing its own message back. `init` now mints this
/// folder a lane of its own instead of declaring `main` again -- `main`
/// genuinely lives elsewhere, and nothing here pretends otherwise -- so an
/// ordinary write from here works afterwards, signed with the lane `init`
/// just minted rather than `main`.
#[test]
fn init_fixes_a_folder_whose_main_was_claimed_instead_of_refusing() {
    let c = Sandbox::new_seeded("claimed-setup-fixes-it");
    c.append_raw_line(
        r#"{"seq":1,"id":"01SEEDCLAIMAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.claimed","lane":"main"}}"#,
    );

    init_ok(&c.0, c.global_home());
    assert!(
        c.0.join(".vivac").join("lane").exists(),
        "init declared main again instead of minting this folder a lane"
    );
    let minted_id = lane_id_of(&c.0);
    assert_ne!(minted_id, "main");

    let (out, code) = c.run(&["push", "After init", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");
    let log = log_text(&c);
    let last = log.lines().last().expect("push wrote a line");
    assert!(
        last.contains(&format!("\"lane\":\"{minted_id}\"")),
        "the write after init did not sign the lane init just minted:\n{last}"
    );
}

/// Finding C: `import` requires an empty tree of *nodes* (`is_empty_tree`),
/// which a log holding only a context event -- `session.started`,
/// `lane.declared` -- already satisfies. Numbering from zero handed the
/// first imported event a `seq` another one already had.
#[test]
fn import_continues_the_logs_seq_rather_than_assuming_it_is_empty() {
    let c = Sandbox::new_seeded("import-continues-seq");
    // `f721`: `new_seeded` already declares the founding lane for real as
    // `seq` 1 and its scope as `seq` 2, so this hand-crafted line follows
    // them as `seq` 3.
    c.append_raw_line(
        r#"{"seq":3,"id":"01SEEDSESSIONAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"session.started","source":"test"}}"#,
    );
    let tree_json = c.0.join("tree.json");
    std::fs::write(
        &tree_json,
        r#"{"nodes":{"1":{"id":1,"title":"Imported","kind":"goal","status":"active","opened":"2026-01-01"}}}"#,
    )
    .unwrap();

    let out = c.ok(&["import", tree_json.to_str().unwrap()]);
    let _ = out;

    let log = log_text(&c);
    let seqs: Vec<u64> = log
        .lines()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            v["seq"].as_u64().expect("every line names a seq")
        })
        .collect();
    let mut sorted = seqs.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        seqs.len(),
        "the log carries a duplicate seq: {seqs:?}"
    );
    assert_eq!(seqs, vec![1, 2, 3, 4], "{log}");

    let (check_out, check_code) = c.run(&["check"]);
    assert_eq!(check_code, 0, "{check_out}");
}

/// The other half of finding C: `import` used to sign every event `main`
/// no matter which lane the context actually was.
#[test]
fn import_signs_the_contexts_own_lane_not_always_main() {
    let c = Sandbox::new_seeded("import-signs-its-own-lane");
    let second = c.0.join("v2");
    std::fs::create_dir_all(&second).unwrap();
    init_ok(&second, c.global_home());

    let tree_json = second.join("tree.json");
    std::fs::write(
        &tree_json,
        r#"{"nodes":{"1":{"id":1,"title":"Imported from v2","kind":"goal","status":"active","opened":"2026-01-01"}}}"#,
    )
    .unwrap();

    let (out, code) = run(
        &second,
        c.global_home(),
        &["import", tree_json.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{out}");

    let log = log_text(&c);
    let last = log.lines().last().expect("import wrote a line");
    assert!(
        !last.contains("\"lane\":\"main\""),
        "the imported node signed main instead of v2's own lane:\n{last}"
    );
}

// ---------------------------------------------------------------------------
// `t594` the final review of the whole branch.
// ---------------------------------------------------------------------------

/// Finding 2, the viga itself: a hook, not a person, writing
/// `session.started` inside a worktree over a tree nobody ran `setup`
/// on. Before this fix it joined anyway -- `.claude/settings.json` is
/// usually versioned, so a worktree the harness throws away in an hour
/// could convert a whole tree with no human asking for it. Now it does
/// not: the log stays at 0 bytes and the config comes back byte for
/// byte, the same as any other read from an unjoined worktree.
#[test]
fn a_hook_inside_a_worktree_does_not_join_a_tree_that_never_had_setup() {
    let (root, feature, home) = worktree_inside_fixture("hook-no-setup");
    let config_before = std::fs::read_to_string(root.join(".vivac").join("config")).unwrap();
    let log_before =
        std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    assert!(
        log_before.is_empty(),
        "a freshly init'd tree already has events:\n{log_before}"
    );

    let (out, code) = run_stdin(
        &feature,
        &home,
        &["session", "start", "--hook"],
        r#"{"session_id":"s1","source":"startup"}"#,
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "the hook joined a tree nobody ran setup on"
    );
    // The viga does not say "writes nothing": `session.started` is
    // recorded on every open, joined or not, the same as it was before
    // this lane ever existed (`t594` task 4's own fallback through the
    // main copy). It says the tree changes by exactly what it always
    // changed by -- one `session.started`, signed `main` -- and not one
    // byte more: no lane file, no `lane.declared`, no config lock.
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "the hook wrote something other than exactly one event:\n{log}"
    );
    let event: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(event["payload"]["type"], "session.started", "{log}");
    assert_eq!(event["lane"], "main", "{log}");
    assert_eq!(
        std::fs::read_to_string(root.join(".vivac").join("config")).unwrap(),
        config_before,
        "the hook locked the config"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The other half of finding 2: once the tree already has a lane
/// declared somewhere -- a real `setup`, here -- the same hook joins the
/// worktree exactly as it always has.
#[test]
fn a_hook_inside_a_worktree_still_joins_once_the_tree_has_lanes() {
    let (root, feature, home) = worktree_inside_fixture("hook-with-setup");
    init_ok(&root, &home);

    let (out, code) = run_stdin(
        &feature,
        &home,
        &["session", "start", "--hook"],
        r#"{"session_id":"s1","source":"startup"}"#,
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").exists(),
        "the hook stopped joining once the tree already had lanes"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The lane a folder's own `.vivac/lane` names, or `main` for the tree's
/// own folder when it carries none.
fn lane_of(dir: &Path) -> String {
    if dir.join(".vivac").join("lane").is_file() {
        lane_id_of(dir)
    } else {
        "main".to_string()
    }
}

/// The lane every `session.started` in `root`'s log was signed with, in
/// order.
fn session_lanes(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join(".vivac").join("events"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|e| e["payload"]["type"] == "session.started")
        .map(|e| e["lane"].as_str().unwrap_or("").to_string())
        .collect()
}

/// How many stops `root`'s log holds.
fn stops(root: &Path) -> usize {
    std::fs::read_to_string(root.join(".vivac").join("events"))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains(r#""type":"vivac.created""#))
        .count()
}

/// A hook payload for session `id`.
fn hook(event: &str, id: &str, source: Option<&str>) -> String {
    match source {
        Some(s) => format!(r#"{{"hook_event_name":"{event}","session_id":"{id}","source":"{s}"}}"#),
        None => format!(r#"{{"hook_event_name":"{event}","session_id":"{id}"}}"#),
    }
}

/// `f4143`: a session opens in the lane's own folder, its shell moves into
/// a linked worktree nested inside it, and the conversation goes through a compact.
/// Claude Code runs the compact `SessionStart` from where the shell is now.
/// The session is still the one that opened in `root`: its brief keeps
/// `root`'s focus and the worktree does not become a lane.
#[test]
fn a_compact_after_the_shell_moved_into_a_worktree_keeps_the_sessions_lane() {
    let (root, feature, home) = worktree_inside_fixture("compact-drift");
    init_ok(&root, &home);
    let (out, code) = run(&root, &home, &["push", "Work in root", "--why", "w"]);
    assert_eq!(code, 0, "{out}");
    let start = ["session", "start", "--hook"];

    let (out, code) = run_stdin(
        &root,
        &home,
        &start,
        &hook("SessionStart", "s1", Some("startup")),
    );
    assert_eq!(code, 0, "{out}");
    let (out, code) = run_stdin(
        &feature,
        &home,
        &start,
        &hook("SessionStart", "s1", Some("compact")),
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        out.contains("Work in root") && out.contains("<== HERE"),
        "the session after the compact lost root's focus:\n{out}"
    );
    assert!(
        !says(&out, "not joined yet"),
        "the session after the compact moved to the worktree:\n{out}"
    );
    assert!(
        !feature.join(".vivac").exists(),
        "the compact hook joined the worktree the shell had moved into"
    );
    let lane = lane_of(&root);
    assert_eq!(session_lanes(&root), vec![lane.clone(), lane]);

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The close hook runs from the shell's folder too, and it writes: it must
/// close the turn in the session's lane, not join the worktree.
#[test]
fn the_close_hook_after_the_shell_moved_into_a_worktree_writes_to_the_sessions_lane() {
    let (root, feature, home) = worktree_inside_fixture("stop-drift");
    init_ok(&root, &home);
    let (out, code) = run(&root, &home, &["push", "Work in root", "--why", "w"]);
    assert_eq!(code, 0, "{out}");
    let (out, code) = run_stdin(
        &root,
        &home,
        &["session", "start", "--hook"],
        &hook("SessionStart", "s1", Some("startup")),
    );
    assert_eq!(code, 0, "{out}");
    let stops_before = stops(&root);

    let (out, code) = run_stdin(
        &feature,
        &home,
        &["session", "end", "--hook"],
        &hook("Stop", "s1", None),
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        !feature.join(".vivac").exists(),
        "the close hook joined the worktree the shell had moved into"
    );
    let lane = lane_of(&root);
    assert_eq!(
        stops(&root),
        stops_before + 1,
        "the close hook did not stop the session's own work:\n{out}"
    );
    assert_eq!(
        last_vivac_created(&root)["lane"],
        lane.as_str(),
        "the close hook stopped another lane"
    );
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        log.lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .all(|e| e["lane"] == lane.as_str()),
        "an event was signed with another lane:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// A session that opens in the worktree is that worktree's, as before: the
/// folder kept for another session does not decide this one.
#[test]
fn a_session_that_opens_in_a_worktree_still_joins_it() {
    let (root, feature, home) = worktree_inside_fixture("open-in-worktree");
    init_ok(&root, &home);
    let start = ["session", "start", "--hook"];
    let (out, code) = run_stdin(
        &root,
        &home,
        &start,
        &hook("SessionStart", "s1", Some("startup")),
    );
    assert_eq!(code, 0, "{out}");

    let (out, code) = run_stdin(
        &feature,
        &home,
        &start,
        &hook("SessionStart", "s2", Some("startup")),
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        feature.join(".vivac").join("lane").is_file(),
        "a session that opened in the worktree did not join it"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// A session vivac has not heard from yet, already in a worktree when its
/// first hook arrives: one opened before this vivac was installed. Claude
/// Code's command hooks name the folder the session started in, and that
/// folder answers.
#[test]
fn a_hook_with_no_kept_folder_answers_for_the_project_folder_claude_names() {
    let (root, feature, home) = worktree_inside_fixture("project-dir");
    init_ok(&root, &home);
    let (out, code) = run(&root, &home, &["push", "Work in root", "--why", "w"]);
    assert_eq!(code, 0, "{out}");

    let (out, code) = run_stdin_env(
        &feature,
        &home,
        &["session", "start", "--hook"],
        &hook("SessionStart", "s1", Some("compact")),
        &[("CLAUDE_PROJECT_DIR", &root)],
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        out.contains("<== HERE"),
        "the hook did not answer for the project folder:\n{out}"
    );
    assert!(
        !feature.join(".vivac").exists(),
        "the hook joined the worktree"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// Without `CLAUDE_PROJECT_DIR`, a hook from a session vivac has not heard
/// from yet does not fix the session's folder unless it is a fresh start:
/// the shell may already have moved, and keeping that folder would pin
/// the rest of the session there. The next fresh start fixes it instead.
#[test]
fn only_a_fresh_start_fixes_the_folder_when_claude_names_none() {
    let (root, feature, home) = worktree_inside_fixture("no-pin-from-compact");
    init_ok(&root, &home);
    let (out, code) = run(&root, &home, &["push", "Work in root", "--why", "w"]);
    assert_eq!(code, 0, "{out}");

    let (out, code) = run_stdin(
        &feature,
        &home,
        &["session", "prompt", "--hook"],
        &hook("UserPromptSubmit", "s1", None),
    );
    assert_eq!(code, 0, "{out}");
    let start = ["session", "start", "--hook"];
    let (out, code) = run_stdin(
        &root,
        &home,
        &start,
        &hook("SessionStart", "s1", Some("resume")),
    );
    assert_eq!(code, 0, "{out}");
    let (out, code) = run_stdin(
        &feature,
        &home,
        &start,
        &hook("SessionStart", "s1", Some("compact")),
    );
    assert_eq!(code, 0, "{out}");

    assert!(
        out.contains("<== HERE"),
        "the compact after a resume in root did not keep root:\n{out}"
    );
    assert!(
        !feature.join(".vivac").exists(),
        "the hook joined the worktree"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// Finding 3: the `SessionStart` hook and the first `push` an MCP client
/// sends both resolve the same worktree as pending before either has
/// written, then both race for the lock. Only one lane may ever exist for
/// this folder: whichever loses the race has to adopt the winner's id
/// under the lock, not mint a second one that leaves the file naming an
/// id nobody's stack, focus or counters actually sit under.
#[test]
fn two_writers_racing_to_join_a_worktree_mint_exactly_one_lane() {
    let (root, feature, home) = worktree_inside_fixture("race-one-lane");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let feature_a = feature.clone();
    let home_a = home.clone();
    let a = std::thread::spawn(move || {
        run_stdin(
            &feature_a,
            &home_a,
            &["session", "start", "--hook"],
            r#"{"session_id":"a","source":"startup"}"#,
        )
    });
    let (out_b, code_b) = run(&feature, &home, &["push", "From B", "--why", "seed"]);
    let (out_a, code_a) = a.join().unwrap();
    assert_eq!(code_a, 0, "{out_a}");
    assert_eq!(code_b, 0, "{out_b}");

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    let declared = log
        .lines()
        .filter(|l| l.contains("\"type\":\"lane.declared\"") && !l.contains("\"lane\":\"main\""))
        .count();
    assert_eq!(
        declared, 1,
        "more than one lane got declared for the same worktree:\n{log}"
    );
    let lane_id = lane_id_of(&feature);
    assert!(
        log.contains(&lane_id),
        "the file's own id never reached the log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// Finding 7: `name_for` ignores the folder name it is handed, so a test
/// that only calls it proves nothing about the redaction guard. This one
/// joins a worktree literally named a credential, through the real
/// auto-join path, and reads the real log: neither the name whole nor any
/// fragment of it may appear anywhere in it.
#[test]
fn a_worktree_named_a_secret_never_writes_it_to_the_log() {
    let secret = "ghp_16C7e42F292c6912E7710c838347Ae178B4a";
    let root = unique("redacted-worktree-root");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);
    let home = unique("redacted-worktree-home");
    common::plant_undeclared(&root, "redacted-worktree");
    append_raw_line(
        &root,
        r#"{"seq":1,"id":"01SEEDMAINAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"lane.declared","lane":"main","name":"main","repos":[{"path":"."}]}}"#,
    );
    seed_lanes_config(&root);

    let feature = root.join(secret);
    git(&root, &["worktree", "add", secret]);

    let (out, code) = run(&feature, &home, &["add", "Feature work", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");

    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap();
    assert!(
        !log.contains(secret),
        "the secret folder name reached the log whole:\n{log}"
    );
    for fragment in [&secret[..12], &secret[12..24], &secret[24..]] {
        assert!(
            !log.contains(fragment),
            "a fragment of the secret name reached the log ({fragment}):\n{log}"
        );
    }
    assert!(
        log.contains("\"name\":\"lane-"),
        "the redacted fallback name never reached the log:\n{log}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

// ---------------------------------------------------------------------------
// `t594` task 6: `f612`, back a sixth time -- reaching the very same folder
// through two different spellings, this time at `relocate`'s and `--join`'s
// own doors rather than a worktree's.
// ---------------------------------------------------------------------------

/// Removes its path when dropped, whether the test that made it passed or
/// panicked. The folders it wraps sit outside every `Sandbox`, so nothing
/// else sweeps them up, and one of them is a junction or a symlink rather
/// than a directory -- a failed assertion must leave neither behind on the
/// machine that ran the suite.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// `f612`, closed once in `anchor::same_folder`'s own canonicalize fallback
/// and reachable from more doors than the worktree one above: a second,
/// genuine spelling of the very same folder -- a junction on Windows, a
/// symlink on Unix -- has to be recognised as the folder itself by
/// `relocate`'s own destination check and by `--join`'s own "is this
/// already the tree I resolve to" check, not read as some other folder
/// that merely happens to sit at a different-looking path.
#[test]
fn relocate_and_join_treat_two_spellings_of_the_same_folder_as_one() {
    let home = unique("f612-home");
    let real = unique("f612-real");
    let _home = RemoveOnDrop(home.clone());
    let _real = RemoveOnDrop(real.clone());
    std::fs::create_dir_all(&real).unwrap();
    let (init_out, init_code) = run(&real, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    let (push_out, push_code) = run(&real, &home, &["push", "seed", "--why", "seed"]);
    assert_eq!(push_code, 0, "{push_out}");

    // A silent early return here left the same hole the other f612 test
    // did: a green suite with nothing to say why this one never ran. A
    // hard failure is loud without a flag, on every platform this suite
    // actually runs on.
    let alias = unique("f612-alias");
    let _alias = RemoveOnDrop(alias.clone());
    assert!(
        make_second_spelling(&alias, &real),
        "this platform offers no second spelling of the same folder here -- no \
         8.3 alias, and this account cannot create a junction or a symlink"
    );

    // Two real joins, the first by the plain spelling and the second
    // through the alias: the lane the first one minted has to be
    // recognised as already pointing at the very tree the alias names,
    // not refused as though the alias named another tree and not
    // re-declared under a fresh id either.
    //
    // This used to fabricate `.vivac/lane` by hand instead, because a
    // real second join minted a new id and left the first one orphaned
    // whichever spelling it came through -- so the fixture could only
    // prove the narrower half, that the alias is not read as a
    // different tree. It proves both now.
    let lane_dir = unique("f612-lane");
    let _lane_dir = RemoveOnDrop(lane_dir.clone());
    std::fs::create_dir_all(&lane_dir).unwrap();
    let (first_out, first_code) = run(
        &lane_dir,
        &home,
        &["init", "--yes", "--join", real.to_str().unwrap()],
    );
    assert_eq!(first_code, 0, "{first_out}");
    let id_before = lane_id_of(&lane_dir);
    let log_before = std::fs::read_to_string(real.join(".vivac").join("events")).unwrap();

    let (join_out, join_code) = run(
        &lane_dir,
        &home,
        &["init", "--yes", "--join", alias.to_str().unwrap()],
    );
    assert_eq!(join_code, 0, "{join_out}");
    assert!(
        !says(&join_out, "This folder is already a lane of another tree"),
        "the alias was read as a different tree from --join:\n{join_out}"
    );
    assert!(
        says(
            &join_out,
            "This folder is already a lane of that tree, and init changed nothing in it."
        ),
        "the alias was not recognised as the tree this folder already joined:\n{join_out}"
    );
    assert_eq!(
        id_before,
        lane_id_of(&lane_dir),
        "joining through the alias minted a second lane id"
    );
    assert_eq!(
        log_before,
        std::fs::read_to_string(real.join(".vivac").join("events")).unwrap(),
        "joining through the alias wrote to the tree's own log"
    );

    // `relocate`, given the alias as its own destination: the same
    // refusal it gives its own folder spelled plainly, since the
    // destination and the folder it would move out of are one and the
    // same.
    let (reloc_out, reloc_code) = run(&real, &home, &["relocate", alias.to_str().unwrap()]);
    assert_eq!(reloc_code, 1, "{reloc_out}");
    assert!(
        says(
            &reloc_out,
            "The destination is this folder, so there is nothing to move."
        ),
        "the alias was read as a different destination from relocate:\n{reloc_out}"
    );
}

// ---------------------------------------------------------------------------
// `t594` task 6: the load-bearing property from `t594`,
// exercised once more with the registry carrying another, unrelated
// project -- the state this task introduces and the existing test above
// never had a chance to try, since every sandbox up to this task minted
// its own private `VIVAC_HOME`.
// ---------------------------------------------------------------------------

/// Everything `a_hook_inside_a_worktree_does_not_join_a_tree_that_never_had_setup`
/// already proves -- reading, a hook, and a write that fails all leave a
/// tree nobody ran `setup` on untouched -- proved again with this
/// `VIVAC_HOME` already carrying a second, unrelated project by the time
/// any of the three ever runs.
#[test]
fn an_unjoined_worktree_still_writes_nothing_with_another_project_in_the_registry() {
    let (root, feature, home) = worktree_inside_fixture("beam-registry-populated");

    let elsewhere = unique("beam-elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (init_out, init_code) = run(&elsewhere, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    let (push_out, push_code) = run(
        &elsewhere,
        &home,
        &["push", "Unrelated work", "--why", "seed"],
    );
    assert_eq!(push_code, 0, "{push_out}");

    // This test's own name promises the registry already holds another
    // project by the time the worktree below ever runs -- checked here,
    // not assumed, since a registry write that silently stopped
    // happening would leave every assertion past this point proving
    // nothing about that case.
    let registry = std::fs::read_to_string(home.join("projects")).unwrap_or_default();
    assert!(
        registry.contains(
            &elsewhere
                .to_string_lossy()
                .replace('\\', "\\\\")
                .to_string()
        ),
        "the registry never gained the unrelated project this test needs:\n{registry}"
    );

    let config_before = std::fs::read_to_string(root.join(".vivac").join("config")).unwrap();
    let log_before =
        std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    assert!(
        log_before.is_empty(),
        "a freshly init'd tree already has events:\n{log_before}"
    );

    // Read.
    let (brief_out, brief_code) = run(&feature, &home, &["brief"]);
    assert_eq!(brief_code, 0, "{brief_out}");
    // A hook.
    let (hook_out, hook_code) = run_stdin(
        &feature,
        &home,
        &["session", "start", "--hook"],
        r#"{"session_id":"s1","source":"startup"}"#,
    );
    assert_eq!(hook_code, 0, "{hook_out}");
    // A write that fails.
    let (pop_out, pop_code) = run(&feature, &home, &["pop"]);
    assert_eq!(pop_code, 2, "{pop_out}");

    assert!(
        !feature.join(".vivac").join("lane").exists(),
        "the worktree joined once the registry already held another project"
    );
    let log_after = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    let lines: Vec<&str> = log_after.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "the hook wrote something other than exactly one event:\n{log_after}"
    );
    let event: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(event["payload"]["type"], "session.started", "{log_after}");
    assert_eq!(event["lane"], "main", "{log_after}");
    assert_eq!(
        std::fs::read_to_string(root.join(".vivac").join("config")).unwrap(),
        config_before,
        "the config changed once the registry already held another project"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
    std::fs::remove_dir_all(&elsewhere).ok();
}

// ---------------------------------------------------------------------------
// `t594` tramo 4, task 3: `where.changed` (§2.5), written inside `emit`.
// ---------------------------------------------------------------------------

fn where_changed_count(root: &Path) -> usize {
    let log = std::fs::read_to_string(root.join(".vivac").join("events")).unwrap_or_default();
    log.lines()
        .filter(|l| l.contains(r#""type":"where.changed""#))
        .count()
}

/// Two writes on the same branch leave one where, not two: the trap of
/// §1 says vivac used to notice nothing at all, and the cure must not
/// be an event per write.
#[test]
fn moving_a_branch_writes_one_where_and_moving_back_writes_another() {
    let root = unique("where-moves-root");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["checkout", "-q", "-b", "start"]);
    git(&root, &["config", "user.email", "t@example.com"]);
    git(&root, &["config", "user.name", "t"]);
    std::fs::write(root.join("f.txt"), "x").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "first"]);

    let home = unique("where-moves-home");
    let (init_out, init_code) = run(&root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    init_ok(&root, &home);
    assert_eq!(
        where_changed_count(&root),
        0,
        "declaring the lane alone does not move any branch"
    );

    git(&root, &["checkout", "-q", "-b", "feature"]);
    let (out, code) = run(&root, &home, &["push", "First", "--why", "seed"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        where_changed_count(&root),
        1,
        "the first write after a branch change carries the lane's where"
    );

    let (out2, code2) = run(&root, &home, &["push", "Second", "--why", "again"]);
    assert_eq!(code2, 0, "{out2}");
    assert_eq!(
        where_changed_count(&root),
        1,
        "a second write on the same branch must not repeat the where"
    );

    git(&root, &["checkout", "-q", "start"]);
    let (out3, code3) = run(&root, &home, &["push", "Third", "--why", "back"]);
    assert_eq!(code3, 0, "{out3}");
    assert_eq!(
        where_changed_count(&root),
        2,
        "moving back to the original branch writes another where"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// A repository with one commit, at `repo_dir`.
fn commit_a_repo(repo_dir: &Path) {
    std::fs::create_dir_all(repo_dir).unwrap();
    git(repo_dir, &["init", "-q"]);
    git(repo_dir, &["config", "user.email", "t@example.com"]);
    git(repo_dir, &["config", "user.name", "t"]);
    std::fs::write(repo_dir.join("f.txt"), "x").unwrap();
    git(repo_dir, &["add", "."]);
    git(repo_dir, &["commit", "-q", "-m", "first"]);
}

/// A lane joined from a folder other than the tree's own root, redeclared
/// once its repositories change, must resolve those repositories against
/// its own folder -- not against the tree root `init` opens the store
/// through (`d723` piece B: declaring and redeclaring a lane are `init`'s
/// alone). Before the fix, `write_lane` handed `resolve_whose` the tree
/// root as the lane's folder, so the redeclare's own `where_to_write`
/// resolved the lane's already-declared repository against the wrong
/// folder, found nothing there, and wrote a `where.changed` claiming it
/// had vanished.
#[test]
fn a_joined_lanes_redeclare_resolves_repositories_from_its_own_folder() {
    let tree_root = unique("redeclare-tree");
    std::fs::create_dir_all(&tree_root).unwrap();
    let home = unique("redeclare-home");
    let (init_out, init_code) = run(&tree_root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");

    let lane_dir = unique("redeclare-lane");
    commit_a_repo(&lane_dir.join("repoA"));

    let tree_root_str = tree_root.to_string_lossy().into_owned();
    let (join_out, join_code) = run(
        &lane_dir,
        &home,
        &["init", "--yes", "--join", &tree_root_str],
    );
    assert_eq!(join_code, 0, "{join_out}");

    // A second repository, so the folder's declared list has actually
    // changed and `init` has something to redeclare.
    commit_a_repo(&lane_dir.join("repoB"));

    let (redeclare_out, redeclare_code) = run(&lane_dir, &home, &["init", "--yes"]);
    assert_eq!(redeclare_code, 0, "{redeclare_out}");

    let log = std::fs::read_to_string(tree_root.join(".vivac").join("events")).unwrap();
    assert!(
        !log.contains(r#""missing":true"#),
        "the redeclared lane's own repositories read as missing:\n{log}"
    );

    std::fs::remove_dir_all(&tree_root).ok();
    std::fs::remove_dir_all(&lane_dir).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The last `vivac.created` line in the log at `root`, parsed.
fn last_vivac_created(root: &Path) -> serde_json::Value {
    let text =
        std::fs::read_to_string(root.join(".vivac").join("events")).expect("the log is there");
    let line = text
        .lines()
        .rev()
        .find(|l| l.contains(r#""type":"vivac.created""#))
        .expect("a stop wrote a vivac.created event");
    serde_json::from_str(line).expect("the vivac.created line parses")
}

/// `t594` task 4, step 1 (`f613`): the shape Emisores and IQuorum both have,
/// where the folder holding the tree is not a repository and the
/// repositories are one level down. `save` used to answer "no anchor: there
/// is no version control here" while the lane had already declared all of
/// them, because `Ctx.anchor` only ever asked "is *this* folder a
/// repository?" instead of reading what the lane declared underneath it.
#[test]
fn a_stop_in_a_root_without_git_anchors_every_repository_below_it() {
    let root = unique("no-git-root");
    std::fs::create_dir_all(&root).unwrap();
    commit_a_repo(&root.join("webapi"));
    commit_a_repo(&root.join("infra"));

    let home = unique("no-git-home");
    let (init_out, init_code) = run(&root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    init_ok(&root, &home);

    let (out, code) = run(&root, &home, &["save", "checkpoint"]);
    assert_eq!(code, 0, "{out}");

    let v = last_vivac_created(&root);
    let anchors = v["payload"]["anchors"]
        .as_array()
        .expect("the stop's anchors is an array");
    let mut paths: Vec<&str> = anchors
        .iter()
        .map(|a| {
            a["path"]
                .as_str()
                .expect("each anchor names its repository")
        })
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        vec!["infra", "webapi"],
        "a root with no git of its own must still anchor every declared repository below it: {v}"
    );
    for a in anchors {
        assert!(
            a["sha"].as_str().is_some_and(|s| !s.is_empty()),
            "every repository anchored a real commit: {v}"
        );
    }
    assert!(
        !out.contains("no anchor"),
        "the stop says what it anchored to, and two repositories collapse \
         to a count rather than one sha standing for both: {out}"
    );
    assert!(out.contains("anchored to 2 repos"), "{out}");

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}

/// The same root with a single repository below it. This is the case a
/// count would read worse than a sha, and the one `anchor` alone used to
/// answer "there is no version control here" (`f613`): the folder holds no
/// git, so the old question found none, while the lane had the repository
/// declared all along.
#[test]
fn a_stop_in_a_root_without_git_shows_the_sha_of_a_lone_repository() {
    let root = unique("one-repo-root");
    std::fs::create_dir_all(&root).unwrap();
    commit_a_repo(&root.join("webapi"));

    let home = unique("one-repo-home");
    let (init_out, init_code) = run(&root, &home, &["init", "--yes"]);
    assert_eq!(init_code, 0, "{init_out}");
    init_ok(&root, &home);

    let (out, code) = run(&root, &home, &["save", "checkpoint"]);
    assert_eq!(code, 0, "{out}");

    let v = last_vivac_created(&root);
    let sha = v["payload"]["anchors"][0]["sha"]
        .as_str()
        .expect("the lone repository anchored a commit")
        .to_string();
    assert!(
        out.contains(&format!("anchored to {}", &sha[..7])),
        "one repository reads exactly as a repository at the root always \
         did, a short sha and nothing else: {out}"
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&home).ok();
}
