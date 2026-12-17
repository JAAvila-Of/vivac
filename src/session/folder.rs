//! The folder a session runs in, fixed the first time vivac receives a hook
//! from it (`d4146`).
//!
//! A harness runs a session's hooks from wherever the agent's shell is
//! standing. Claude Code keeps the shell's directory across tool calls, so
//! an agent that `cd`s into a linked worktree halfway through has its
//! compact `SessionStart`, its `UserPromptSubmit` and its `Stop` run from
//! that worktree. Resolving each of them from there moved the session to
//! another lane, or joined the worktree as a new one, and the brief that
//! came back after a compact had no focus (`f4143`). The session is the
//! lane's, and the lane is the folder it opened in (`docs/LANES.md`), so
//! every hook of one session answers for that folder.
//!
//! The folder is kept under the store directory, the one the registry
//! lives in, and never under the temporary directory: on Linux that one is
//! shared between accounts, and a file there could be read or replaced by
//! another of them. The file's name is a digest, so the session identifier
//! never reaches a filename.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

const DIR: &str = "sessions";

/// How long a kept folder outlives its last hook. A session picked up again
/// after this is a fresh start and fixes its folder again.
const KEEP_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What a hook says about itself, read off its payload.
pub(super) struct Hook<'a> {
    pub event: Option<&'a str>,
    pub source: Option<&'a str>,
    pub session: Option<&'a str>,
    /// Where the payload says the conversation's record is: only Antigravity
    /// names one that is used, and only to compare it with where it keeps it.
    pub transcript: Option<&'a str>,
}

impl Hook<'_> {
    /// Whether this hook runs from the folder the session started in, so
    /// that folder can be kept. Claude Code starts, picks up again and clears a
    /// session from its own folder; a compact runs from wherever the shell
    /// is, and so does every other hook.
    fn is_fresh_start(&self) -> bool {
        self.event == Some("SessionStart")
            && matches!(self.source, Some("startup" | "resume" | "clear"))
    }
}

/// The folder `hook` answers for: the one kept for its session; otherwise
/// `project_dir`, the folder Claude Code says the session started in; and
/// only then `cwd`. Keeps the answer for the rest of the session when it
/// can be trusted to be the session's own: `project_dir` was given, or this
/// is a fresh start -- and `holds_a_tree` says there is a tree to answer
/// for, so a session outside every tree leaves nothing behind. Best effort:
/// a store that cannot be read or written only costs the session its kept
/// folder, never the hook.
pub(super) fn resolve(
    cwd: PathBuf,
    hook: &Hook<'_>,
    project_dir: Option<&std::ffi::OsStr>,
    store: Option<&Path>,
    holds_a_tree: impl Fn(&Path) -> bool,
) -> PathBuf {
    let project_dir = project_dir
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir());
    let (Some(session), Some(store)) = (hook.session, store) else {
        return project_dir.unwrap_or(cwd);
    };
    let path = kept_path(store, session);
    if let Some(kept) = read_kept(&path) {
        refresh(&path);
        note_alive(&path, session, hook.transcript);
        return kept;
    }
    let trusted = project_dir.is_some() || hook.is_fresh_start();
    let folder = project_dir.unwrap_or(cwd);
    if trusted && holds_a_tree(&folder) {
        keep(store, &path, &folder);
        note_alive(&path, session, hook.transcript);
    }
    folder
}

/// The folders under `~/.gemini` that each hold Antigravity sessions:
/// the app, the editor and the command line.
const ANTIGRAVITY_PRODUCTS: [&str; 3] = ["antigravity", "antigravity-ide", "antigravity-cli"];

/// Where Antigravity keeps the record of conversation `id` in `product`,
/// worked out from the harness home and nothing else. `None` for an id that
/// is not a plain identifier, so it can never name another place.
fn antigravity_record(product: &str, id: &str) -> Option<PathBuf> {
    let plain = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plain || !ANTIGRAVITY_PRODUCTS.contains(&product) {
        return None;
    }
    Some(
        crate::store::harness_home_dir()?
            .join(".gemini")
            .join(product)
            .join("brain")
            .join(id)
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl"),
    )
}

/// What a hook of the session kept at `path` says about it being open: it
/// has not ended, so a mark of its end is dropped (a conversation picked up
/// again counts again). For an Antigravity conversation, whose payload names
/// its record, and only when that is the file Antigravity keeps for this
/// very conversation and it exists now, the product and the identifier are
/// kept beside the file: enough to work the record's place out again, and
/// never the path (`d4203`). Anything else is not kept, and a record that is
/// not there yet is never kept: only one seen and then gone says the
/// conversation was deleted. Best effort, like [`keep`].
fn note_alive(path: &Path, session: &str, transcript: Option<&str>) {
    std::fs::remove_file(path.with_extension("ended")).ok();
    let Some(named) = transcript.map(Path::new) else {
        return;
    };
    let Some(product) = ANTIGRAVITY_PRODUCTS.into_iter().find(|product| {
        antigravity_record(product, session)
            .is_some_and(|record| record.is_file() && crate::anchor::same_folder(named, &record))
    }) else {
        return;
    };
    let mark = path.with_extension("alive");
    let text = format!("{product}\n{session}\n");
    if std::fs::read_to_string(&mark).is_ok_and(|kept| kept == text) {
        return;
    }
    let Some(dir) = path.parent() else {
        return;
    };
    let tmp = dir.join(format!(".tmp-{}", crate::lane::new_id()));
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &mark).is_err() {
        std::fs::remove_file(&tmp).ok();
    }
}

/// Marks that the harness said `session` is over: it stops counting as
/// working in its lane until one of its hooks runs again. Only a session
/// with a kept folder is marked, so a session vivac never saw leaves nothing
/// behind. Best effort and silent.
pub(super) fn end(store: &Path, session: &str) {
    let kept = kept_path(store, session);
    if kept.is_file() {
        std::fs::write(kept.with_extension("ended"), "").ok();
    }
}

/// The variables a harness exports to the commands its agent runs, each
/// holding the id of the session it belongs to.
const HARNESS_VARIABLES: [&str; 4] = [
    "CLAUDE_CODE_SESSION_ID",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
    "OPENCODE_SESSION_ID",
];

/// The ids the harness variables carry, one for each variable that says
/// something. A variable that is empty or not text says nothing.
pub(super) fn harness_ids() -> Vec<String> {
    HARNESS_VARIABLES
        .iter()
        .filter_map(|name| std::env::var(name).ok().filter(|id| !id.is_empty()))
        .collect()
}

/// The folder kept for the session a manual command runs in (`d4165`): only
/// when `ids` holds exactly one id, since two harnesses at once cannot
/// say which one the command belongs to (`f4163`). Reads and nothing else:
/// creating and refreshing the file is the hooks' job, because only their
/// payload says reliably where a session started.
pub(super) fn kept_for_manual(store: &Path, ids: &[&str]) -> Option<PathBuf> {
    let [session] = ids else {
        return None;
    };
    read_kept(&kept_path(store, session))
}

fn kept_path(store: &Path, session: &str) -> PathBuf {
    store.join(DIR).join(digest_of(session))
}

/// Marks that `session` has had a turn: a person or an agent wrote to it,
/// so it can start moving the lane's stack and focus. Only a session with a
/// kept folder is marked. A harness starts sessions of its own that nobody
/// writes to -- one checks its sign-in that way (`f4250`) -- and
/// until a turn they are not counted as working in the lane.
pub(super) fn had_turn(store: &Path, session: &str) {
    let kept = kept_path(store, session);
    let mark = kept.with_extension("turn");
    if kept.is_file() && !mark.exists() {
        std::fs::write(mark, "").ok();
    }
}

fn digest_of(session: &str) -> String {
    let digest = Sha256::digest(format!("vivac.session-folder.v1:{session}").as_bytes());
    format!("{digest:x}")
}

/// How recently another session must have run a hook to count as working in
/// the lane (`d4167`). A terminal left open for hours has not touched its file.
const ACTIVE_WITHIN: Duration = Duration::from_secs(30 * 60);

/// The other sessions working in the same lane as `folder`, and how long ago
/// the most recent of them ran a hook, in whole minutes.
struct Others {
    digests: Vec<String>,
    minutes: u64,
}

/// A name a kept folder can have: the 64 hexadecimal characters of a digest,
/// which leaves out temporary files and the files of seen others.
fn is_digest(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The sessions other than `session` whose kept folder is in the same lane
/// as `folder`, resolved the way `LANES.md` reads it: the same tree and the
/// same lane folder, so a session that started in a subfolder counts. Only
/// files refreshed within [`ACTIVE_WITHIN`] are read, which keeps the cost
/// with the sessions running and not with the files kept. `None` when there
/// are none, or when the store cannot be read: no notice, never a failure.
fn others(store: &Path, session: &str, folder: &Path, now: SystemTime) -> Option<Others> {
    let working = working(store, Some(session), folder, now)?;
    let newest = working.iter().map(|(_, age)| *age).min()?;
    Some(Others {
        digests: working.into_iter().map(|(digest, _)| digest).collect(),
        minutes: newest.as_secs() / 60,
    })
}

/// How many whole minutes ago each session working in `folder`'s lane ran a
/// hook, newest first, leaving out `own` when it is given. For
/// `session others` (`d4222`): reads the same files [`others`] reads, and
/// writes nothing, so the next hook's notice is still there to give.
pub(super) fn working_minutes(
    store: &Path,
    own: Option<&str>,
    folder: &Path,
    now: SystemTime,
) -> Vec<u64> {
    let mut minutes: Vec<u64> = working(store, own, folder, now)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, age)| age.as_secs() / 60)
        .collect();
    minutes.sort_unstable();
    minutes
}

/// Whether the harness has said the session kept at `path` is over: it
/// marked the end, or the record Antigravity kept for the conversation was
/// seen and is gone now. A session with neither is not known to be over.
fn is_over(path: &Path) -> bool {
    if path.with_extension("ended").is_file() {
        return true;
    }
    let Ok(kept) = std::fs::read_to_string(path.with_extension("alive")) else {
        return false;
    };
    let mut lines = kept.lines();
    let (Some(product), Some(id)) = (lines.next(), lines.next()) else {
        return false;
    };
    antigravity_record(product, id).is_some_and(|record| matches!(record.try_exists(), Ok(false)))
}

/// Every session but `own` whose kept folder is in `folder`'s lane, that
/// has had a turn, was refreshed within [`ACTIVE_WITHIN`] and is not over,
/// with how long ago. `None` when the store or the lane cannot be read.
fn working(
    store: &Path,
    own: Option<&str>,
    folder: &Path,
    now: SystemTime,
) -> Option<Vec<(String, Duration)>> {
    let own = own.map(digest_of);
    let here = crate::store::locate(folder).ok()??;
    let mut found = Vec::new();
    for entry in std::fs::read_dir(store.join(DIR)).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_digest(&name)
            || own.as_ref() == Some(&name)
            || !entry.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        let Ok(at) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        let age = now.duration_since(at).unwrap_or(Duration::ZERO);
        if age >= ACTIVE_WITHIN || !entry.path().with_extension("turn").is_file() {
            continue;
        }
        if is_over(&entry.path()) {
            continue;
        }
        let Some(kept) = read_kept(&entry.path()) else {
            continue;
        };
        let Ok(Some(there)) = crate::store::locate(&kept) else {
            continue;
        };
        if crate::anchor::same_folder(&here.root, &there.root)
            && crate::anchor::same_folder(&here.lane_dir, &there.lane_dir)
        {
            found.push((name, age));
        }
    }
    Some(found)
}

/// Who a collision notice is for. Each keeps its own record of the sessions
/// it has been told about, because the model reading a notice in the
/// opening does not mean the person saw it (`d4243`).
#[derive(Clone, Copy)]
pub(super) enum Reader {
    Model,
    Person,
}

fn seen_path(store: &Path, session: &str, reader: Reader) -> PathBuf {
    let extension = match reader {
        Reader::Model => "seen",
        Reader::Person => "shown",
    };
    store
        .join(DIR)
        .join(format!("{}.{extension}", digest_of(session)))
}

fn read_seen(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Writes `seen` to `path` whole, through a sibling temporary file and a
/// rename, like [`keep`]. Best effort.
fn write_seen(path: &Path, seen: &[String]) {
    let (Some(dir), true) = (path.parent(), !seen.is_empty()) else {
        return;
    };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(format!(".tmp-{}", crate::lane::new_id()));
    let text: String = seen.iter().map(|d| format!("{d}\n")).collect();
    if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, path).is_err() {
        std::fs::remove_file(&tmp).ok();
    }
}

/// How many minutes ago the newest other session of `folder`'s lane ran a
/// hook (`d4167`), or `None` when none did. With `only_new`, `None` too
/// unless one of them has not been told to `reader` yet; either way every
/// one of them is remembered as told to it. The caller words the notice,
/// which carries this number and nothing that names a session or a folder.
pub(super) fn collision_minutes(
    store: &Path,
    session: &str,
    folder: &Path,
    now: SystemTime,
    only_new: bool,
    reader: Reader,
) -> Option<u64> {
    let found = others(store, session, folder, now)?;
    let path = seen_path(store, session, reader);
    let mut seen = read_seen(&path);
    let new: Vec<String> = found
        .digests
        .iter()
        .filter(|d| !seen.contains(d))
        .cloned()
        .collect();
    let fresh = !new.is_empty();
    if fresh {
        seen.extend(new);
        write_seen(&path, &seen);
    }
    (fresh || !only_new).then_some(found.minutes)
}

/// The kept folder, if there is one and it is still a folder.
fn read_kept(path: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(path).ok()?;
    let folder = PathBuf::from(text.strip_suffix('\n')?);
    (folder.is_absolute() && folder.is_dir()).then_some(folder)
}

fn refresh(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        file.set_modified(SystemTime::now()).ok();
    }
}

/// Writes `folder` to `path` whole, through a sibling temporary file and a
/// rename, and drops folders nobody has used for [`KEEP_FOR`]. A folder
/// whose name is not UTF-8 is not kept: the hook still answers for it.
fn keep(store: &Path, path: &Path, folder: &Path) {
    let Some(text) = folder.to_str() else {
        return;
    };
    let dir = store.join(DIR);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    prune(&dir, path);
    let tmp = dir.join(format!(".tmp-{}", crate::lane::new_id()));
    if std::fs::write(&tmp, format!("{text}\n")).is_ok() && std::fs::rename(&tmp, path).is_err() {
        std::fs::remove_file(&tmp).ok();
    }
}

fn prune(dir: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if path == keep {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > KEEP_FOR);
        if stale && entry.file_type().is_ok_and(|t| t.is_file()) {
            std::fs::remove_file(&path).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "vivac-session-folder-{name}-{}",
            crate::lane::new_id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn hook<'a>(event: &'a str, source: Option<&'a str>, session: &'a str) -> Hook<'a> {
        Hook {
            event: Some(event),
            source,
            session: Some(session),
            transcript: None,
        }
    }

    #[test]
    fn a_fresh_start_keeps_its_folder_for_the_sessions_later_hooks() {
        let (store, start, moved) = (temp("store"), temp("start"), temp("moved"));
        let opened = resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(opened, start);
        let compact = resolve(
            moved.clone(),
            &hook("SessionStart", Some("compact"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(compact, start);
        let stop = resolve(
            moved.clone(),
            &hook("Stop", None, "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(stop, start);
        let other = resolve(
            moved.clone(),
            &hook("SessionStart", Some("compact"), "t"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(other, moved, "another session borrowed this one's folder");
        for d in [store, start, moved] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn the_kept_file_is_named_by_a_digest_and_holds_only_the_folder() {
        let (store, start) = (temp("store"), temp("start"));
        resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "secret-session-id"),
            None,
            Some(&store),
            |_| true,
        );
        let names: Vec<String> = std::fs::read_dir(store.join(DIR))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(!names[0].contains("secret"), "{names:?}");
        assert_eq!(names[0].len(), 64, "{names:?}");
        let text = std::fs::read_to_string(store.join(DIR).join(&names[0])).unwrap();
        assert_eq!(text, format!("{}\n", start.to_str().unwrap()));
        for d in [store, start] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn a_kept_folder_that_is_gone_gives_way_to_the_project_folder() {
        let (store, start, project, moved) =
            (temp("store"), temp("start"), temp("project"), temp("moved"));
        resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        std::fs::remove_dir_all(&start).unwrap();
        let answer = resolve(
            moved.clone(),
            &hook("Stop", None, "s"),
            Some(project.as_os_str()),
            Some(&store),
            |_| true,
        );
        assert_eq!(answer, project);
        let again = resolve(
            moved.clone(),
            &hook("Stop", None, "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(
            again, project,
            "the project folder was not kept in its place"
        );
        for d in [store, project, moved] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn without_a_session_or_a_store_nothing_is_kept() {
        let (store, cwd, project) = (temp("store"), temp("cwd"), temp("project"));
        let anonymous = Hook {
            event: Some("SessionStart"),
            source: Some("startup"),
            session: None,
            transcript: None,
        };
        assert_eq!(
            resolve(cwd.clone(), &anonymous, None, Some(&store), |_| true),
            cwd
        );
        assert!(!store.join(DIR).exists());
        let h = hook("SessionStart", Some("compact"), "s");
        assert_eq!(
            resolve(cwd.clone(), &h, Some(project.as_os_str()), None, |_| true),
            project
        );
        assert_eq!(resolve(cwd.clone(), &h, None, None, |_| true), cwd);
        for d in [store, cwd, project] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn a_project_folder_that_is_not_one_is_ignored() {
        let (store, cwd) = (temp("store"), temp("cwd"));
        let h = hook("Stop", None, "s");
        let relative = std::ffi::OsStr::new("relative/dir");
        assert_eq!(
            resolve(cwd.clone(), &h, Some(relative), Some(&store), |_| true),
            cwd
        );
        let missing = cwd.join("missing");
        assert_eq!(
            resolve(
                cwd.clone(),
                &h,
                Some(missing.as_os_str()),
                Some(&store),
                |_| true
            ),
            cwd
        );
        assert!(
            !store.join(DIR).exists(),
            "a hook that is not a fresh start kept the folder it was run from"
        );
        for d in [store, cwd] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn a_session_outside_every_tree_keeps_nothing() {
        let (store, start) = (temp("store"), temp("start"));
        let answer = resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| false,
        );
        assert_eq!(answer, start);
        assert!(!store.join(DIR).exists(), "a folder with no tree was kept");
        for d in [store, start] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn folders_unused_for_a_month_are_dropped_when_another_is_kept() {
        let (store, start) = (temp("store"), temp("start"));
        let dir = store.join(DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old");
        std::fs::write(&old, "x\n").unwrap();
        let month_ago = SystemTime::now() - KEEP_FOR - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(month_ago)
            .unwrap();
        let fresh = dir.join("fresh");
        std::fs::write(&fresh, "x\n").unwrap();
        resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert!(!old.exists(), "a month-old folder was kept");
        assert!(fresh.exists(), "a fresh folder was dropped");
        for d in [store, start] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn a_manual_command_reads_the_folder_kept_for_exactly_one_harness_id() {
        let (store, start) = (temp("store"), temp("start"));
        resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        assert_eq!(kept_for_manual(&store, &["s"]), Some(start.clone()));
        assert_eq!(kept_for_manual(&store, &["s", "s"]), None);
        assert_eq!(kept_for_manual(&store, &["s", "other"]), None);
        assert_eq!(kept_for_manual(&store, &[]), None);
        assert_eq!(kept_for_manual(&store, &["other"]), None);
        for d in [store, start] {
            std::fs::remove_dir_all(d).ok();
        }
    }

    #[test]
    fn a_manual_command_never_writes_to_the_store() {
        let (store, start) = (temp("store"), temp("start"));
        assert_eq!(kept_for_manual(&store, &["s"]), None);
        assert!(!store.join(DIR).exists(), "a lookup created the directory");
        resolve(
            start.clone(),
            &hook("SessionStart", Some("startup"), "s"),
            None,
            Some(&store),
            |_| true,
        );
        let path = kept_path(&store, "s");
        let long_ago = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(kept_for_manual(&store, &["s"]).is_some());
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before
        );
        for d in [store, start] {
            std::fs::remove_dir_all(d).ok();
        }
    }
}
