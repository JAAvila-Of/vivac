//! The sandbox the integration tests share.
//!
//! No dependencies: `CARGO_BIN_EXE_vivac` comes from cargo and the store is a
//! temporary directory. Every test seeds its own tree, because a shared one
//! would make execution order matter.

use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_vivac");

/// A directory name nothing else can take.
///
/// It used to be the clock alone, and the clock is not a source of
/// uniqueness: on the machine this was written on, six consecutive reads of
/// the system time come back identical, and every test in a file passes the
/// same `name`. Two of them then seeded the same store, and `vivac check`
/// reported every number twice. It had been true on all three platforms all
/// along; macOS is just where the threads stopped saving it, on the first run
/// the suite ever had outside one developer's machine.
///
/// The pid separates test binaries, the counter separates calls inside one,
/// and the clock separates runs whose pid the system reused. Unique by
/// construction rather than by luck.
fn unique(prefix: &str, name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "vivac-{prefix}-{name}-{}-{n}-{ts}",
        std::process::id()
    ))
}

/// `d444`'s own sentence, and `store::LANE_SENTENCE`: the two ways a
/// config's `version` leaves `1`. Kept private here, for
/// [`Sandbox::is_locked_any`] alone -- files with their own `is_locked`
/// keyed on `d444`'s sentence specifically keep their own copy of it,
/// the same pre-existing duplication `f724` did not ask to close.
const LOCK_SENTENCE: &str =
    "this tree holds pillars and rules, and this vivac is too old to read them: update vivac";
const LANE_SENTENCE: &str =
    "this tree holds lanes, and this vivac is too old to read them: update vivac";

/// A tree the way a bare `init` used to leave one before `f721`: a
/// `.vivac/` with a config at `version: 1` and an empty log, its founding
/// lane not yet declared. Planting through the CLI cannot produce this
/// shape any more -- `d723` folded declaring the founding lane into every
/// plant, bare or not -- and several tests need exactly this undeclared
/// start, at a folder that is not always a `Sandbox`'s own (`lanes.rs`'s
/// nested fixtures, `init.rs`'s copy source), so this takes a bare path
/// rather than returning a `Sandbox`. `d734`: moved here once the same
/// function existed, word for word, in more than one test file -- `f724`'s
/// own lesson about two hand copies drifting apart.
#[allow(dead_code)]
pub fn plant_undeclared(root: &Path, seed: &str) {
    let dir = root.join(".vivac");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("config"),
        format!(
            "{{\n  \"version\": 1,\n  \"project_id\": \"01PLANT{seed}PROJECT\",\n  \"actor\": \"a_{seed}\"\n}}\n"
        ),
    )
    .unwrap();
    std::fs::File::create(dir.join("events")).unwrap();
    std::fs::write(dir.join(".gitignore"), "*\n").unwrap();
}

/// The user's home folder for a machine whose `VIVAC_HOME` is `vivac_home`:
/// a sibling of it, never created up front.
fn user_home_beside(vivac_home: &Path) -> PathBuf {
    let mut name = vivac_home.file_name().unwrap_or_default().to_os_string();
    name.push("-user");
    vivac_home.with_file_name(name)
}

/// [`Sandbox::isolation`] for a test that holds only a `VIVAC_HOME` path:
/// the same six variables, with `CODEX_HOME` inside the user's home.
#[allow(dead_code)]
pub fn isolation_at(vivac_home: &Path) -> Vec<(&'static str, PathBuf)> {
    let user = user_home_beside(vivac_home);
    vec![
        ("VIVAC_HOME", vivac_home.to_path_buf()),
        ("CODEX_HOME", user.join(".codex")),
        ("CLAUDE_CONFIG_DIR", user.join(".claude")),
        ("XDG_CONFIG_HOME", user.join(".config")),
        ("HOME", user.clone()),
        ("USERPROFILE", user),
    ]
}

pub struct Sandbox(pub PathBuf, PathBuf);

impl Sandbox {
    /// A directory with no `.vivac/`. For proving the tool stays quiet where
    /// nobody planted it.
    ///
    /// `mod common` is compiled once per test binary, so the ones that do not
    /// use this see it as dead. It is not.
    #[allow(dead_code)]
    pub fn new_empty(name: &str) -> Sandbox {
        let d = unique("v", name);
        std::fs::create_dir_all(&d).unwrap();
        Sandbox(d, unique("v-home", name))
    }

    /// Like [`Self::new_empty`], but pointed at a `VIVAC_HOME` a caller
    /// already holds instead of a fresh one of its own. `find --everywhere`
    /// has to work from here: it reads the registry, not the tree
    /// underfoot, and this is the directory with no tree underfoot at all.
    #[allow(dead_code)]
    pub fn new_empty_in(name: &str, home: &Path) -> Sandbox {
        let d = unique("v", name);
        std::fs::create_dir_all(&d).unwrap();
        Sandbox(d, home.to_path_buf())
    }

    // `mod common` is compiled once per test binary; `setup.rs` no longer
    // seeds through `setup` itself, since planting moved to `init`
    // (`d723` piece B). `--yes` is required now, not just a convenience:
    // `f721` closed the door a bare `init` used to slip through without a
    // terminal, so a suite run with none needs it to seed anything at all
    // (`tests/init.rs`'s own `bare_init_with_no_terminal_and_no_yes_refuses_and_writes_nothing`).
    #[allow(dead_code)]
    pub fn new_seeded(name: &str) -> Sandbox {
        let d = unique("t", name);
        std::fs::create_dir_all(&d).unwrap();
        let c = Sandbox(d, unique("t-home", name));
        c.ok(&["init", "--yes"]);
        c
    }

    /// A seeded project registered into a `VIVAC_HOME` a caller already
    /// holds, rather than one of its own. `find --everywhere` (`d273`)
    /// answers from the registry, so proving it needs two or more projects
    /// sharing one -- everything else in this file keeps each sandbox's
    /// home to itself, which is exactly wrong for that question.
    #[allow(dead_code)]
    pub fn new_seeded_in(name: &str, home: &Path) -> Sandbox {
        let d = unique("t", name);
        std::fs::create_dir_all(&d).unwrap();
        let c = Sandbox(d, home.to_path_buf());
        c.ok(&["init", "--yes"]);
        c
    }

    /// `new_seeded`, hand-mounted back to an unlocked config (`version:
    /// 1`): `f721` made every seeded tree declare a founding lane at
    /// plant time, which locks the config to `LANE_SENTENCE` before a
    /// test about `d444`'s own pillar/rule lock -- a different mechanism
    /// entirely -- ever gets a turn. `lock_if_needed` (`store.rs`) only
    /// ever reads the config's own `version`, never the log, so putting
    /// it back to `1` by hand reconstructs exactly the precondition those
    /// tests need. `d734`: moved here once the same function existed,
    /// word for word bar the JSON read, in three test files.
    #[allow(dead_code)]
    pub fn unlocked(name: &str) -> Sandbox {
        let c = Sandbox::new_seeded(name);
        let cfg = c.0.join(".vivac").join("config");
        let raw = std::fs::read_to_string(&cfg).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        v["version"] = serde_json::Value::from(1);
        std::fs::write(&cfg, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        c
    }

    /// [`Self::unlocked`], with the founding lane taken out of the log
    /// too: `regenerated_version` (`store.rs`) reads the log rather than
    /// the config, and stops at the first `lane.declared` it finds -- the
    /// very event `new_seeded` now always writes first. Needed by tests
    /// about a log that holds a pillar (or nothing) and no lane at all,
    /// the shape every tree had before `d723` folded lane declaration
    /// into planting, and there is no CLI path left that produces it
    /// fresh.
    #[allow(dead_code)]
    pub fn seeded_with_no_lane(name: &str) -> Sandbox {
        let c = Sandbox::unlocked(name);
        std::fs::write(c.0.join(".vivac").join("events"), "").unwrap();
        c
    }

    /// Either of the two sentences a lock can leave, for the tests that
    /// only care that *something* already moved this tree's config off
    /// `1` -- a file's own `is_locked` keeps meaning `d444`'s sentence
    /// specifically.
    #[allow(dead_code)]
    pub fn is_locked_any(&self) -> bool {
        let t = std::fs::read_to_string(self.0.join(".vivac").join("config")).unwrap_or_default();
        t.contains(LOCK_SENTENCE) || t.contains(LANE_SENTENCE)
    }

    /// Where `VIVAC_HOME` points for every subprocess this sandbox spawns.
    ///
    /// A sibling temporary directory, unique to this sandbox and never
    /// created up front: `t265`'s registry only writes here on its own, and
    /// this is what keeps that write off the machine running the suite.
    #[allow(dead_code)]
    pub fn global_home(&self) -> &Path {
        &self.1
    }

    /// The home folder every subprocess of this sandbox sees as the user's:
    /// `HOME`, `USERPROFILE` and Claude Code's configuration folder live
    /// here, so no test reads or writes the real ones. A sibling of
    /// `global_home`, never created up front.
    fn user_home(&self) -> PathBuf {
        user_home_beside(&self.1)
    }

    /// Every variable that points a spawned binary at this sandbox instead
    /// of at the machine running the suite: `VIVAC_HOME`, `CODEX_HOME`,
    /// `CLAUDE_CONFIG_DIR`, `XDG_CONFIG_HOME`, `HOME` and `USERPROFILE`. Apply it with
    /// `Command::envs` at every place a test spawns the binary; a variable
    /// a test needs differently is set after it.
    #[allow(dead_code)]
    pub fn isolation(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("VIVAC_HOME", self.1.clone()),
            ("CODEX_HOME", self.0.join(".codex")),
            ("CLAUDE_CONFIG_DIR", self.user_home().join(".claude")),
            ("XDG_CONFIG_HOME", self.user_home().join(".config")),
            ("HOME", self.user_home()),
            ("USERPROFILE", self.user_home()),
        ]
    }

    /// The same machine, run from `rel` inside this sandbox: a folder
    /// below a repository root, which is where setup looks upwards from.
    #[allow(dead_code)]
    pub fn in_folder(&self, rel: &str) -> Sandbox {
        let d = self.0.join(rel);
        std::fs::create_dir_all(&d).unwrap();
        Sandbox(d, self.1.clone())
    }

    pub fn run(&self, args: &[&str]) -> (String, i32) {
        let o = Command::new(BIN)
            .current_dir(&self.0)
            .envs(self.isolation())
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

    pub fn ok(&self, args: &[&str]) -> String {
        let (s, c) = self.run(args);
        assert_eq!(c, 0, "`vivac {}` failed with {c}:\n{s}", args.join(" "));
        s
    }

    /// Runs the binary with a payload on stdin, the way a hook is called.
    #[allow(dead_code)]
    pub fn run_stdin(&self, args: &[&str], stdin: &str) -> (String, i32) {
        use std::io::Write;
        let mut child = Command::new(BIN)
            .current_dir(&self.0)
            .envs(self.isolation())
            .env("TZ", "UTC")
            .env_remove("CLAUDE_PROJECT_DIR")
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // A child is free to exit before reading all of it; a broken pipe
        // here is that race, not a failure, and what it printed and how it
        // exited are still checked below.
        match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(e) => panic!("writing the payload to the child: {e}"),
        }
        let o = child.wait_with_output().unwrap();
        (
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr),
            o.status.code().unwrap_or(-1),
        )
    }

    /// A message the person typed, as the prompt hook receives it: what a
    /// norm may quote through `said` (`d4595`). No session id, so it touches
    /// no session's state.
    #[allow(dead_code)]
    pub fn say(&self, message: &str) {
        let payload = serde_json::json!({
            "hook_event_name": "UserPromptSubmit",
            "prompt": message,
        })
        .to_string();
        let (out, code) = self.run_stdin(&["session", "prompt", "--hook"], &payload);
        assert_eq!(code, 0, "the prompt hook failed:\n{out}");
    }

    /// `add` for a norm, through the real path: the person says the norm's
    /// words first, then the norm is written quoting them with `--said`. No
    /// terminal exists in a test, and nothing but this path may stand in for
    /// one. The words are the title, and a short title gets a few more words
    /// so that it is long enough to quote.
    #[allow(dead_code)]
    pub fn norm_run(&self, args: &[&str]) -> (String, i32) {
        let title = args[1];
        let said = if title.chars().count() >= 12 {
            title.to_string()
        } else {
            format!("{title}, a norm of this work")
        };
        self.say(&said);
        let mut full: Vec<&str> = args.to_vec();
        if !full.contains(&"--said") {
            full.extend(["--said", &said]);
        }
        self.run(&full)
    }

    /// [`Self::norm_run`], which has to succeed.
    #[allow(dead_code)]
    pub fn norm_ok(&self, args: &[&str]) -> String {
        let (out, code) = self.norm_run(args);
        assert_eq!(
            code,
            0,
            "`vivac {}` failed with {code}:\n{out}",
            args.join(" ")
        );
        out
    }

    /// The raw log. Some things are only provable against what was written,
    /// not against what a command chose to print.
    #[allow(dead_code)]
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.0.join(".vivac").join("events")).unwrap_or_default()
    }

    /// Rewrites the `ts` of the events on the given lines of `events`
    /// (1-based), or of every line when `lines` is `None`, so a node can look
    /// untouched for weeks without waiting for them. The log is one JSON
    /// object per line, and `ts` is the only key that starts with that name.
    #[allow(dead_code)]
    pub fn stamp_events(&self, lines: Option<&[usize]>, ts: &str) {
        let path = self.0.join(".vivac").join("events");
        let raw = std::fs::read_to_string(&path).unwrap();
        let out: Vec<String> = raw
            .lines()
            .enumerate()
            .map(|(i, l)| {
                if lines.is_some_and(|only| !only.contains(&(i + 1))) {
                    return l.to_string();
                }
                let at = l.find("\"ts\":\"").unwrap() + 6;
                let end = at + l[at..].find('"').unwrap();
                format!("{}{ts}{}", &l[..at], &l[end..])
            })
            .collect();
        std::fs::write(
            &path,
            out.join(
                "
",
            ) + "
",
        )
        .unwrap();
    }

    /// `stamp_events` for the event the last command appended.
    #[allow(dead_code)]
    pub fn stamp_last(&self, ts: &str) {
        let last = self.log().lines().count();
        self.stamp_events(Some(&[last]), ts);
    }

    /// Appends a line straight to `events`, bypassing every command. `t411`
    /// §13's own tests need lines no CLI path would ever write: a line
    /// well-formed enough to name an event type or a node kind this version
    /// does not know, or one broken in ways a real crash leaves behind.
    #[allow(dead_code)]
    pub fn append_raw_line(&self, line: &str) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.0.join(".vivac").join("events"))
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// A line only a newer vivac could have written: well-formed JSON with a
    /// numeric `seq` and a `payload.type` this version's `Body` does not
    /// carry. `t411` §13. The exact `seq` given does not matter -- the line
    /// never folds, since deserialising it as an `Event` fails before `seq`
    /// is read for anything but a shape check.
    #[allow(dead_code)]
    pub fn append_unknown_event_type(&self) {
        self.append_raw_line(
            r#"{"seq":999,"id":"01UNKNOWNTYPEAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"node.evolved","node":"01UNKNOWNTYPEBBBBBBBBBBBBB"}}"#,
        );
    }

    /// The same, with a well-formed `node.created` whose `kind` this version
    /// cannot parse.
    #[allow(dead_code)]
    pub fn append_unknown_node_kind(&self) {
        self.append_raw_line(
            r#"{"seq":999,"id":"01UNKNOWNKINDAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"node.created","node":"01UNKNOWNKINDBBBBBBBBBBBBB","num":999,"kind":"epic","title":"From a newer vivac"}}"#,
        );
    }

    /// A type this version knows, carrying a value it does not: a flag that
    /// is not `suspect`, `review` or `stale`. The shape a newer vivac writes
    /// the day it adds a value to a field that already exists.
    #[allow(dead_code)]
    pub fn append_unreadable_known_event(&self) {
        self.append_raw_line(
            r#"{"seq":999,"id":"01UNKNOWNVALUEAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"flag.raised","node":"01UNKNOWNVALUEBBBBBBBBBBBB","flag":"advise","reason":"from a newer vivac"}}"#,
        );
    }

    /// `d441` on top of `t411` §13 bis: an `arm.added` missing `dir`, the
    /// shape a format before the folder existed would have written.
    #[allow(dead_code)]
    pub fn append_arm_added_without_dir(&self) {
        self.append_raw_line(
            r#"{"seq":999,"id":"01ARMNODIRAAAAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"arm.added","node":"01ARMNODIRBBBBBBBBBBBBBBBB","command":"cargo test"}}"#,
        );
    }

    /// The same, with a `node.created` whose `arms` are bare strings -- the
    /// shape `t411`'s first round wrote, before `d441` made the folder part
    /// of the pair.
    #[allow(dead_code)]
    pub fn append_node_created_with_string_arms(&self) {
        self.append_raw_line(
            r#"{"seq":999,"id":"01OLDARMSHAPEAAAAAAAAAAAAA","ts":"2026-01-01T00:00:00Z","actor":"a_test0000000","lane":"main","payload":{"type":"node.created","node":"01OLDARMSHAPEBBBBBBBBBBBBB","num":999,"kind":"rule","title":"From before d441","arms":["cargo test"]}}"#,
        );
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
        std::fs::remove_dir_all(&self.1).ok();
    }
}

const FRAME_NOTICE: &str = "Text between <vivac-data id=";

/// Whether `line` is one of the three lines the data frame adds around the
/// tree's text (`d4610`): the notice, the opening tag and the closing tag.
/// For a test that reads a section up to where it ends, and a tag now ends it
/// as a blank line did.
#[allow(dead_code)]
pub fn is_frame_line(line: &str) -> bool {
    let line = line.trim_end();
    line.starts_with(FRAME_NOTICE)
        || (line.starts_with("<vivac-data id=") && line.ends_with('>'))
        || (line.starts_with("</vivac-data id=") && line.ends_with('>'))
}

/// `text` without the lines the data frame adds, for a test whose subject is
/// what is between them. The text itself is untouched.
#[allow(dead_code)]
pub fn strip_frame(text: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| !is_frame_line(line))
        .collect()
}

/// `text` with the random id of the data frame replaced by `XXXXXXXX`
/// wherever it appears, escaped inside a JSON string or not, for a test that
/// compares two renders of the same tree: they differ in that id and in
/// nothing else.
#[allow(dead_code)]
pub fn mask_frame_id(text: &str) -> String {
    const NAME: &str = "vivac-data id=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(NAME) {
        let end = at + NAME.len();
        out.push_str(&rest[..end]);
        let id = rest.get(end..end + 8).unwrap_or("");
        let is_id = id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if is_id {
            out.push_str("XXXXXXXX");
            rest = &rest[end + 8..];
        } else {
            rest = &rest[end..];
        }
    }
    out.push_str(rest);
    out
}
