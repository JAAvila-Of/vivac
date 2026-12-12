//! The project registry: `<store_dir>/projects`.
//!
//! One file, one job: remember which projects exist on this machine and
//! where, so a later fan-out (`d232`) does not have to be told by hand. It
//! is not verified data and not a disposable projection either -- `f267` --
//! and past `path` it also holds what using a project has turned up since:
//! the root commit of every repository its lanes declare (`repos`), the
//! folder each lane is (`lanes`), and any other folder seen holding a tree
//! that starts with the same first event (`copies`). What is unique to this
//! file is not what those four say -- a repository's root commit is also in
//! the log, in `event::Repo::root` -- it is *where* each one is: `path`,
//! every lane's folder, and every copy's folder are written down nowhere
//! else.
//!
//! Keyed by the id of each project's first event (`d201`), not by
//! `Config::project_id`: `Store::open` regenerates a missing `config`,
//! which would mint a fresh id for a project that already has one.
//!
//! Ordinary sightings never fail their caller: see `note`. Explicit moves,
//! backup creation and recovery require a durable registry update instead.

use crate::failure::Failure;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const FILE: &str = "projects";

/// Whether this `.vivac/` is the global store rather than a project's.
/// The registry is the mark: nothing else writes that file, and asking
/// what a directory holds keeps working after `VIVAC_HOME` moves it,
/// which comparing paths would not.
pub fn marks_global_store(dir: &Path) -> bool {
    dir.join(FILE).is_file()
}

const VERSION: u32 = 2;

/// What the registry knows about one project.
///
/// `path` is where it lives. `repos` holds the root commit of every
/// repository the tree's lanes declare, so `setup` can tell that a folder
/// it has never seen holds a product that is already mapped. `lanes` maps
/// each lane id to the folder it is -- the only place a lane's path is
/// ever written down, since `.vivac/lane` deliberately holds none. `copies`
/// holds every other folder seen holding a tree that starts with this same
/// first event (`d201`): `path` never moves off whichever folder used a
/// `vivac` command first while the registry already knew this project, and
/// every other one is recorded here instead, so it can be told about too.
/// `name` is the product's own name, chosen on purpose with `--name`
/// (`t640`) rather than derived from whichever folder `path` happens to
/// name today -- `None` is exactly today's shape, and stays the shape of
/// every entry nobody ever named on purpose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Project {
    path: String,
    #[serde(default)]
    repos: Vec<String>,
    #[serde(default)]
    lanes: BTreeMap<String, String>,
    #[serde(default)]
    copies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The lanes that were finished, each with the folder it was: moved out
    /// of `lanes` so nothing reads them as working lanes, and kept because
    /// this is the only place their folder is written down.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    finished_lanes: BTreeMap<String, String>,
}

/// Version 1 wrote a project as a bare path string. It is read and never
/// written: the next write that has something to say replaces the whole
/// file with version 2, so there is no migration step anywhere.
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    V1(String),
    V2(Project),
}

#[derive(Deserialize)]
struct OnDisk {
    version: u32,
    projects: BTreeMap<String, Entry>,
}

#[derive(Serialize)]
struct ToDisk<'a> {
    version: u32,
    projects: &'a BTreeMap<String, Project>,
}

/// What the caller knows about the project it just used.
pub struct Sighting<'a> {
    /// The folder the tree lives in.
    pub root: &'a Path,
    /// The lane the command ran in, and its folder. `None` for a folder
    /// that has not joined yet: the next command in it will say so.
    pub lane: Option<(&'a str, &'a Path)>,
    /// The root commits of every repository this tree's lanes declare.
    /// `None` means "leave what is on file": only the commands that fold
    /// the tree before noting it -- `setup` and `relocate` -- know this.
    pub repos: Option<&'a [String]>,
}

/// What using a project turned out to say about it.
pub enum Noted {
    /// Nothing worth telling anybody.
    Fine,
    /// One or more other folders hold a tree that starts with the same
    /// event, so each of them -- together with this one and whichever
    /// folder is asking -- is a copy of the rest (`d201`). Which folder is
    /// "the" original is **not** what this answers. The registry has room
    /// for one `path` per project, so whichever folder used a `vivac`
    /// command first while the registry already knew this project keeps
    /// that slot, and `path` never moves off it; every other folder
    /// sighted since is recorded in `copies` instead. That first folder
    /// can be the original or a copy in reality -- nothing here knows
    /// which one came first, only which one reached the registry first --
    /// so every folder eventually learns the same membership, itself
    /// excluded: `live_others` is the one function both `note` and
    /// `copy_of` build this from, so a folder never learns a different
    /// set of siblings depending on which of them is asking.
    ///
    /// `first` and `rest` rather than one list: a copy with nobody to name
    /// is not representable, so `copy_notice` never has to guard against
    /// an empty one that only a comment promised could not happen.
    ///
    /// Each folder is named, never its path, and a name is withheld when
    /// the redaction guard rejects it (`d600`) -- this text reaches the
    /// agent's context. Order matches `copies`: insertion order, never
    /// reshuffled.
    Copy {
        first: Option<String>,
        rest: Vec<Option<String>>,
    },
}

/// Records what `s` says about the project keyed by `project_id`.
///
/// Steady state is two small reads and no write: an absent key is inserted,
/// a key that already says exactly this writes nothing, and a key that
/// says something else -- a different path, a new lane, an addition to
/// `repos` -- is updated in place. A copy (`Noted::Copy`) is the one case
/// that never moves `path`: the registry already points elsewhere, and
/// that elsewhere still holds a tree with `project_id`'s own first event,
/// so `s.root` is recorded into `copies` instead, the first time it is
/// seen -- steady state for a copy already known is a no-write read too.
///
/// Never fails. The registry serves `vivac web` and `find --everywhere`,
/// and it is re-noted on every write, so a note that could not be taken
/// heals on the next one: a missing or unwritable `store_dir`, a `projects`
/// file that will not parse, or one written by a newer vivac than this, all
/// leave the caller's own result untouched -- and answer `Noted::Fine`, the
/// same as nothing worth telling. A file that will not parse is replaced
/// wholesale on the next successful write, not repaired.
pub fn note(store_dir: &Path, project_id: &str, s: Sighting<'_>) -> Noted {
    try_note(store_dir, project_id, &s).unwrap_or(Noted::Fine)
}

/// Points the registry at `s.root` outright, for a caller that already
/// knows this is a move and has nothing to infer.
///
/// `note`'s own `decide` asks whether `path` still shows a live tree to
/// tell a move from a copy, because an ordinary command never knows which
/// one it is looking at -- it only has a folder and a sighting. `relocate`
/// is not that caller: it just renamed the origin's own `events` out of
/// the way itself, so calling `note` and hoping `path_disagrees` reads the
/// silence correctly is asking one function to re-derive a fact its
/// caller already holds. This skips the guess and writes `s.root` in
/// directly, the way `apply_sighting` always has for an ordinary sighting.
///
/// **Fails the caller.** `note` never does, because for an ordinary write
/// the registry is a comfort a command can do without. `relocate` cannot
/// afford that: once the origin's own log is gone, the registry is the
/// only durable record of where the tree went, and a caller that cannot
/// tell this failed has no way to roll back and warn instead of leaving a
/// tree nothing durable points at.
pub fn record_move(store_dir: &Path, project_id: &str, s: Sighting<'_>) -> std::io::Result<()> {
    std::fs::create_dir_all(store_dir)?;
    let path = store_dir.join(FILE);
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)
        .map_err(|e| std::io::Error::other(e.message()))?;
    let Some(mut projects) = read(&path) else {
        return Err(std::io::Error::other(
            "the registry was written by a newer vivac and cannot be updated",
        ));
    };
    apply_sighting(&mut projects, project_id, &s);
    write(store_dir, &path, &projects)
}

/// Records the authoritative source durably before publishing a backup.
pub(crate) fn backup_origin(project_id: &str, root: &Path) -> Result<(), Failure> {
    let registry = recovery_registry_dir()?;
    backup_origin_in(&registry, project_id, root)
}

fn recovery_registry_dir() -> Result<PathBuf, Failure> {
    crate::store::store_dir().ok_or_else(|| {
        Failure::Io(std::io::Error::other(
            "The local project registry is unavailable",
        ))
    })
}

fn backup_origin_in(store_dir: &Path, project_id: &str, root: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(store_dir)?;
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)?;
    let path = store_dir.join(FILE);
    let mut projects = read_strict(&path)?;
    if first_event_id_strict(root)?.as_deref() != Some(project_id) {
        return Err(Failure::Model(
            "The backup source no longer holds the expected tree".into(),
        ));
    }
    if let Some(entry) = projects.get(project_id) {
        for other in
            std::iter::once(entry.path.as_str()).chain(entry.copies.iter().map(String::as_str))
        {
            let other = Path::new(other);
            if !crate::anchor::same_folder(other, root)
                && first_event_id_strict(other)?.as_deref() == Some(project_id)
            {
                return Err(Failure::Model(
                    "Another known live copy of this tree must be retired before backup".into(),
                ));
            }
        }
    }
    let root = std::fs::canonicalize(root)?;
    let root = registry_path(&root)?;
    let entry = projects.entry(project_id.to_owned()).or_default();
    entry.path = root;
    write(store_dir, &path, &projects)?;
    Ok(())
}

/// Reserves the new authority under the registry lock before publication.
pub(crate) fn publish_recovery<F>(
    project_id: &str,
    destination: &Path,
    lane_roots: &BTreeMap<String, PathBuf>,
    publish: F,
) -> Result<(), Failure>
where
    F: FnOnce() -> Result<(), Failure>,
{
    let registry = recovery_registry_dir()?;
    publish_recovery_in(&registry, project_id, destination, lane_roots, publish)
}

fn publish_recovery_in<F>(
    store_dir: &Path,
    project_id: &str,
    destination: &Path,
    lane_roots: &BTreeMap<String, PathBuf>,
    publish: F,
) -> Result<(), Failure>
where
    F: FnOnce() -> Result<(), Failure>,
{
    let destination = absolute(destination);
    let lane_paths = recovery_lane_paths(&destination, lane_roots)?;
    std::fs::create_dir_all(store_dir)?;
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)?;
    let path = store_dir.join(FILE);
    let mut projects = read_strict(&path)?;
    match std::fs::symlink_metadata(&destination) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => {
            return Err(Failure::Model(
                "The recovery destination already exists".into(),
            ))
        }
    }
    if let Some(entry) = projects.get(project_id) {
        for root in
            std::iter::once(entry.path.as_str()).chain(entry.copies.iter().map(String::as_str))
        {
            if first_event_id_strict(Path::new(root))?.as_deref() == Some(project_id) {
                return Err(Failure::Model(
                    "A known live tree with this identity must be retired before recovery".into(),
                ));
            }
        }
    }
    let previous = projects.remove(project_id);
    let mut reservation = previous.clone().unwrap_or_else(|| {
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(project_id.as_bytes()));
        Project {
            name: Some(format!("recovered-{}", &digest[..12])),
            ..Project::default()
        }
    });
    reservation.path = registry_path(&destination)?;
    reservation.lanes = lane_paths;
    projects.insert(project_id.to_owned(), reservation.clone());
    write(store_dir, &path, &projects)?;
    let result = publish().and_then(|()| {
        if first_event_id_strict(&destination)?.as_deref() == Some(project_id) {
            Ok(())
        } else {
            Err(Failure::Model(
                "The published recovery does not hold the expected tree".into(),
            ))
        }
    });
    if let Err(error) = result {
        let authority = first_event_id_strict(&destination).map_err(|check| {
            Failure::Io(std::io::Error::other(format!(
                "{}; could not determine the published recovery authority: {}",
                error.message(),
                check.message()
            )))
        })?;
        if authority.as_deref() != Some(project_id) {
            let rollback = (|| -> Result<(), Failure> {
                let mut projects = read_strict(&path)?;
                if projects.get(project_id) != Some(&reservation) {
                    return Ok(());
                }
                match previous {
                    Some(entry) => {
                        projects.insert(project_id.to_owned(), entry);
                    }
                    None => {
                        projects.remove(project_id);
                    }
                }
                write(store_dir, &path, &projects)?;
                Ok(())
            })();
            if let Err(rollback) = rollback {
                return Err(Failure::Io(std::io::Error::other(format!(
                    "{}; could not undo the recovery reservation: {}",
                    error.message(),
                    rollback.message()
                ))));
            }
        }
        return Err(error);
    }
    Ok(())
}

fn recovery_lane_paths(
    destination: &Path,
    lane_roots: &BTreeMap<String, PathBuf>,
) -> Result<BTreeMap<String, String>, Failure> {
    let mut aliases = std::collections::BTreeSet::new();
    let mut owners = 0;
    let mut paths = BTreeMap::new();
    for (lane, root) in lane_roots {
        crate::backup::lane_id(lane)?;
        if !aliases.insert(lane.to_ascii_lowercase()) {
            return Err(Failure::Model(
                "Recovery lane identities must not have case aliases".into(),
            ));
        }
        if root == destination {
            owners += 1;
        } else if root != &destination.join("lanes").join(lane) {
            return Err(Failure::Model(
                "Recovery lane roots must use their declared destination layout".into(),
            ));
        }
        paths.insert(lane.clone(), registry_path(root)?);
    }
    if owners != 1 {
        return Err(Failure::Model(
            "Recovery requires exactly one lane at the destination root".into(),
        ));
    }
    Ok(paths)
}

fn registry_path(path: &Path) -> Result<String, Failure> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        Failure::Model("The project path cannot be represented in the local registry".into())
    })
}

fn first_event_id_strict(root: &Path) -> Result<Option<String>, Failure> {
    use crate::artifacts::files;
    use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
    use std::io::{BufRead, Read};

    let store = root.join(crate::store::DIR);
    let path = store.join(crate::store::LOG);
    for directory in [root, store.as_path()] {
        let metadata = match std::fs::symlink_metadata(directory) {
            Ok(metadata) => cap_std::fs::Metadata::from_just_metadata(metadata),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        files::reject_link(&metadata)?;
        if !metadata.is_dir() {
            return Err(Failure::usage("A known tree requires regular directories."));
        }
    }
    let before = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => cap_std::fs::Metadata::from_just_metadata(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    files::reject_link(&before)?;
    if !before.is_file() {
        return Err(Failure::usage("A known tree requires a regular event log."));
    }
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    // Open the leaf directly: reopening the workspace directory would conflict
    // with a recovered preparation's retained Windows DELETE pin.
    let file =
        match cap_std::fs::File::open_ambient_with(&path, &options, cap_std::ambient_authority()) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
    let metadata = file.metadata()?;
    files::reject_link(&metadata)?;
    files::require_single_link(&file)?;
    if !metadata.is_file() || metadata.len() > crate::backup::MAX_FILE {
        return Err(Failure::usage(
            "A known tree event log exceeds its supported profile.",
        ));
    }
    let mut line = String::new();
    std::io::BufReader::new(file.take(metadata.len())).read_line(&mut line)?;
    let event: crate::event::Event = serde_json::from_str(line.trim_end()).map_err(|_| {
        Failure::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "A known tree has an unreadable first event",
        ))
    })?;
    Ok(Some(event.id))
}

/// Maintenance must preserve a registry it cannot understand.
fn read_strict(path: &Path) -> Result<BTreeMap<String, Project>, Failure> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StrictProject {
        path: String,
        #[serde(default)]
        repos: Vec<String>,
        #[serde(default)]
        lanes: BTreeMap<String, String>,
        #[serde(default)]
        copies: Vec<String>,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        finished_lanes: BTreeMap<String, String>,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StrictEntry {
        V1(String),
        V2(StrictProject),
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StrictRegistry {
        version: u32,
        projects: BTreeMap<String, StrictEntry>,
    }

    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error.into()),
    };
    let on_disk: StrictRegistry = serde_json::from_str(&text).map_err(|_| {
        Failure::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "The local project registry is corrupt",
        ))
    })?;
    if !(1..=VERSION).contains(&on_disk.version) {
        return Err(Failure::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "The local project registry version is unsupported",
        )));
    }
    Ok(on_disk
        .projects
        .into_iter()
        .map(|(id, entry)| {
            let project = match entry {
                StrictEntry::V1(path) => Project {
                    path,
                    ..Project::default()
                },
                StrictEntry::V2(project) => Project {
                    path: project.path,
                    repos: project.repos,
                    lanes: project.lanes,
                    copies: project.copies,
                    name: project.name,
                    finished_lanes: project.finished_lanes,
                },
            };
            (id, project)
        })
        .collect())
}

/// Whether another folder on this machine still holds a tree that starts
/// with this same event. Read-only: unlike `note`, it never writes, so a
/// reading command can ask without the registry moving under it -- and,
/// because it never writes, it can never lean on a write to have already
/// cleaned anything up: `live_others` does its own filtering, every time,
/// including filtering `root` itself out.
///
/// No folder is favored: `path` and every entry in `copies` are all
/// candidates alike, so whichever folder is asking sees every other live
/// one, itself excluded -- the folder on `path` and the folder not on it
/// go through the very same call.
pub fn copy_of(store_dir: &Path, project_id: &str, root: &Path) -> Noted {
    let Some(projects) = read(&store_dir.join(FILE)) else {
        return Noted::Fine;
    };
    let Some(existing) = projects.get(project_id) else {
        return Noted::Fine;
    };
    copy_or_fine(live_others(existing, project_id, root))
}

/// What every surface that reports one or more copies prints: the heading
/// and the body, chosen together in the very same call so the two can
/// never disagree about how many folders there are. `check` used to read
/// a standalone `COPY_HEADING` and this function's body separately --
/// harmless while there was only ever one shape, and exactly the kind of
/// split that a second shape (this one; `t594` §4.7, fix round 2) would
/// desync the moment only one of the two remembered to change.
///
/// Kept in the one module that already owns what a copy is (`Noted::Copy`,
/// `live_others`) rather than in whichever surface prints it first:
/// `check`, the brief and the per-write stderr notice (`warn_if_wrote`)
/// all read it from here. A security-relevant sentence copied into more
/// than one call site only agrees with itself until somebody edits one of
/// them, which is exactly what happened elsewhere in this work two days
/// before it was written the first time.
///
/// Each surface lays the result out to its own shape -- `check` indents its
/// blocks differently from the brief -- so only the heading and the words
/// are shared; indentation is the caller's.
pub struct CopyNotice {
    pub heading: &'static str,
    pub body: String,
}

/// The width every paragraph below wraps to, before the command line that
/// follows it. A name list has as many names as there are copies, which
/// is not bounded, so splitting it into lines by hand is wrong by
/// construction and not by oversight; `render::wrap` is the same
/// word-wrap `why` and `changes` already read through.
const NOTICE_WIDTH: usize = 76;

/// Wraps `prose`, then puts `command` on a line of its own after it, one
/// indent deeper -- whole, never wrapped, since a command line broken
/// across two lines is not one anybody can paste.
fn wrapped_with_command(prose: &str, command: &str) -> String {
    let mut lines = crate::render::wrap(prose, NOTICE_WIDTH, "");
    lines.push(format!("  {command}"));
    lines.join("\n")
}

/// `first` is the one other folder `Noted::Copy` is guaranteed to carry;
/// `rest` is every one after it, empty for the ordinary case of exactly
/// one copy.
pub fn copy_notice(first: Option<&str>, rest: &[Option<String>]) -> CopyNotice {
    if rest.is_empty() {
        return match first {
            Some(name) => CopyNotice {
                heading: "COPY OF ANOTHER TREE",
                body: wrapped_with_command(
                    &format!(
                        "This tree starts with the same event as the one in folder \"{name}\", \
                         so one of them is a copy, and copies diverge in silence. Keep one: \
                         delete the other, or delete this one and join this folder to it with"
                    ),
                    &format!("vivac init --join {}", quote_if_needed(name)),
                ),
            },
            // The command used to sit inline at the end of this
            // paragraph rather than on its own line like its siblings --
            // a mistake in the original prose, not a deliberate
            // difference: form 1 is the same sentence with the name
            // filled in, and its own command already stood on its own
            // line. Fixed here so all five forms wrap the same way.
            None => CopyNotice {
                heading: "COPY OF ANOTHER TREE",
                body: wrapped_with_command(
                    "This tree starts with the same event as one in another folder on this \
                     machine, so one of them is a copy, and copies diverge in silence. Keep \
                     one: delete the other, or delete this one and join this folder to it \
                     with",
                    "vivac init --join <path to that folder>",
                ),
            },
        };
    }
    let total = 1 + rest.len();
    let named: Vec<&str> = first
        .into_iter()
        .chain(rest.iter().filter_map(|o| o.as_deref()))
        .collect();
    let names = named
        .iter()
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let command = "vivac init --join <the folder you kept>";
    let body = if named.len() == total {
        wrapped_with_command(
            &format!(
                "These folders on this machine start with the same event as this one: \
                 {names}. They are copies of each other, and copies diverge in silence. \
                 Keep one, delete the rest, and join the folders you still work in to the \
                 one you kept:"
            ),
            command,
        )
    } else if named.is_empty() {
        wrapped_with_command(
            "Other folders on this machine hold a tree that starts with the same event as \
             this one, under names this tool will not write down. They are copies of each \
             other, and copies diverge in silence. Keep one, delete the rest, and join the \
             folders you still work in to the one you kept:",
            command,
        )
    } else {
        wrapped_with_command(
            &format!(
                "These folders on this machine start with the same event as this one: \
                 {names}. More hold it too, under names this tool will not write down. \
                 They are copies of each other, and copies diverge in silence. Keep one, \
                 delete the rest, and join the folders you still work in to the one you \
                 kept:"
            ),
            command,
        )
    };
    CopyNotice {
        heading: "COPIES OF THIS TREE",
        body,
    }
}

/// Where every caller that works out a `Noted` leaves it for `warn_if_wrote`
/// to decide about, once whichever command produced it is done running.
/// Never printed from here, and never printed from any of those callers
/// either (`t594`): at every one of those call sites the
/// write the warning would be reporting on has not necessarily happened
/// yet, so deciding there -- by which verb is running, `may_append`'s old
/// mistake -- got the order backwards. Exactly one of `main.rs`'s two call
/// sites, `setup::claude_code`'s `note_registry` and `--join`, ever sets
/// this in a given process: a fresh project has no first event to be a
/// copy of yet, and an existing one is read by exactly one of them, so
/// nothing here is ever asked to arbitrate between two real answers.
static PENDING_NOTICE: std::sync::OnceLock<Noted> = std::sync::OnceLock::new();

/// Leaves `noted` for `warn_if_wrote` to read once this process is done
/// running. Ignores a second call in the same process rather than
/// panicking: harmless, since the doc above already says it should not
/// happen, and a copy warning is not worth a crash if it somehow does.
pub fn set_pending(noted: Noted) {
    let _ = PENDING_NOTICE.set(noted);
}

/// Prints the copy warning on `stderr`. Private: `warn_if_wrote`, below, is
/// the only caller, which is what makes "once" true here -- not a runtime
/// guard racing every call site to be first, the mistake a `std::sync::Once`
/// used to paper over (`t594`): no real path ever called
/// this function more than once in a process, guard or no guard, because
/// nothing outside this module ever called it directly at all.
///
/// `stderr`, never `stdout`: the DX pillar says the agent's own output gets
/// parsed, so this can never land inside a JSON payload or in the middle of
/// a verb's own rendering.
///
/// Flushes `stdout` first, the same discipline every other stderr write in
/// this crate follows: a terminal that merges the two streams shows them out
/// of order otherwise.
fn warn_once_if_copy(noted: &Noted) {
    let Noted::Copy { first, rest } = noted else {
        return;
    };
    crate::output::flush();
    let notice = copy_notice(first.as_deref(), rest);
    eprintln!();
    eprintln!("{}", notice.heading);
    eprintln!();
    for line in notice.body.lines() {
        eprintln!("  {line}");
    }
    eprintln!();
}

/// The single seat (`t594`): called once, from `main`,
/// after the command that might have written has already finished running
/// -- never before, and never keyed by which verb ran. Warns only when
/// this process actually wrote to a tree (`store::wrote`): a usage failure
/// that never reaches a real write leaves that `false`, and stays silent
/// here too, no matter which verb refused.
///
/// Two exceptions, both read off a fact rather than off a verb's name:
/// `store::shown` is true once the brief has already put the very same
/// words in front of whoever is reading, earlier in this same process
/// (`session start` does this before it ever writes a byte), so saying
/// them again here would be the block twice for the one reason it exists
/// once; and `store::is_resident` is true for a server that outlives every
/// one of its own calls (`vivac mcp`) -- its `stderr` reaches nobody once
/// it is running headless, so this is not that process's warning to print
/// on that stream at all. Its own seat is the brief instead, recomputed
/// fresh on every `vivac_brief` call for as long as it lives, which is
/// exactly what `store::shown` being unable to silence a *later* call
/// leaves in place: nothing here ever turns that recomputation off.
pub fn warn_if_wrote() {
    if crate::store::is_resident() || crate::store::shown() || !crate::store::wrote() {
        return;
    }
    if let Some(noted) = PENDING_NOTICE.get() {
        warn_once_if_copy(noted);
    }
}

/// Whether `name` is safe to paste into a shell unquoted: only letters,
/// digits, `-`, `_` and `.`. The short list is the safe one and the long
/// list is the dangerous one, so this names what is allowed rather than
/// what is not -- a folder can be called almost anything, and guessing
/// which of the rest a given shell treats specially is how `A&B` used to
/// get through unquoted and split in two.
fn shell_safe(name: &str) -> bool {
    name.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `pub(crate)`, not private: `setup` (`t594` §4.5) quotes a project name
/// the same way when it prints `--join <name>`, the same command this
/// file's own `copy_notice` already prints -- one rule for what a shell
/// needs quoted, not two that could drift.
pub(crate) fn quote_if_needed(name: &str) -> String {
    if shell_safe(name) {
        name.to_string()
    } else {
        format!("\"{name}\"")
    }
}

/// The registry's own lock, in the global store. It is **not** any tree's
/// lock: two different projects can be planted at the same time, and the
/// file they both write is this one. Taken only when there is something to
/// write -- the steady state is two small reads and no write, and that is
/// what keeps `note` off the write budget (`f603`).
const LOCK: &str = "registry.lock";

/// Nobody holds this lock longer than a rename takes, so a second is
/// already generous for either of this file's two writers, not just the
/// one that can afford to give up quietly. `note` can never fail its
/// caller, so for it this is about not hanging a command that already has
/// its own answer. `record_move` is the other one, and it cannot make
/// that same trade: giving up here aborts a move already under way, out
/// loud rather than in silence, which is the right failure for a lock
/// that should only ever be held for a handoff measured in microseconds
/// -- a full second stuck on it already means something else is wrong,
/// not merely running.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// What a read of the registry says to do next.
enum Decision {
    /// Nothing to write; this is the whole answer.
    Done(Noted),
    /// A copy not recorded yet: add `s.root` to the entry's `copies`,
    /// `path` untouched. Carries the `Noted::Copy` already worked out
    /// from `live_others`, so the write side never has to recompute it.
    RecordCopy(Noted),
    /// An ordinary sighting with something new to say: fold `s` into the
    /// entry the way `apply_sighting` always has.
    RecordSighting,
}

/// One read, decided: whether there is nothing to do, a copy to add to
/// `copies`, or an ordinary field to fold in. Called once outside the
/// lock, to decide whether there is anything worth taking it for, and
/// once again under it, on a fresh read, since another writer may have
/// landed between the two.
fn decide(projects: &BTreeMap<String, Project>, project_id: &str, s: &Sighting<'_>) -> Decision {
    if let Some(existing) = projects.get(project_id) {
        if path_disagrees(existing, project_id, s.root) {
            let copy = copy_or_fine(live_others(existing, project_id, s.root));
            let known = existing
                .copies
                .iter()
                .any(|c| crate::anchor::same_folder(Path::new(c), s.root));
            return if known {
                Decision::Done(copy)
            } else {
                Decision::RecordCopy(copy)
            };
        }
    }
    if unchanged(projects, project_id, s) {
        return Decision::Done(Noted::Fine);
    }
    Decision::RecordSighting
}

fn try_note(store_dir: &Path, project_id: &str, s: &Sighting<'_>) -> std::io::Result<Noted> {
    let path = store_dir.join(FILE);
    let Some(projects) = read(&path) else {
        return Ok(Noted::Fine);
    };
    if let Decision::Done(outcome) = decide(&projects, project_id, s) {
        return Ok(outcome);
    }
    std::fs::create_dir_all(store_dir)?;
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)
        .map_err(|e| std::io::Error::other(e.message()))?;
    // Read again under the lock: the value that decided there was work to
    // do was read outside it, and another writer may have landed since.
    let Some(mut projects) = read(&path) else {
        return Ok(Noted::Fine);
    };
    match decide(&projects, project_id, s) {
        Decision::Done(outcome) => Ok(outcome),
        Decision::RecordCopy(outcome) => {
            let entry = projects.entry(project_id.to_string()).or_default();
            entry.copies.push(s.root.to_string_lossy().into_owned());
            prune_dead_copies(entry, project_id);
            write(store_dir, &path, &projects)?;
            Ok(outcome)
        }
        Decision::RecordSighting => {
            apply_sighting(&mut projects, project_id, s);
            write(store_dir, &path, &projects)?;
            Ok(Noted::Fine)
        }
    }
}

/// Whether `root` disagrees with what is on `path`, and `path`'s own tree
/// is still there to prove it: the boolean `decide` needs to tell a copy
/// sighting from an ordinary one. That is not a move: both exist, so one
/// is a copy of the other. Short-circuits before ever reading `path`'s own
/// log when `root` already agrees with it -- the ordinary case, on every
/// command -- so the common path costs nothing extra here.
///
/// `same_folder`, not a raw comparison: `path` and `root` are two
/// spellings of a folder built by genuinely independent means -- one read
/// back from a previous sighting, the other from the `cd` in force right
/// now -- and a case difference or an alias between them is `f612`, the
/// same class `ops::repo_at` already had to answer for once.
fn path_disagrees(existing: &Project, project_id: &str, root: &Path) -> bool {
    let other = Path::new(&existing.path);
    !crate::anchor::same_folder(other, root)
        && crate::store::first_event_id(other).as_deref() == Some(project_id)
}

/// The folder the registry still points `project_id` at, when that is not
/// the folder asking.
#[derive(Debug)]
pub struct Elsewhere {
    /// Its own name, or `None` once the redaction guard has withheld it
    /// (`d600`). The path itself never crosses this boundary: where the
    /// other folder sits is this machine's business, the same rule
    /// `folder_name` already applies to a copy's folder.
    pub name: Option<String>,
}

/// The folder on `path` for `project_id`, when `root` is not that folder
/// and `path`'s own folder is still there holding a tree that starts with
/// this same first event. `None` for every other shape: no entry for this
/// project at all, `path` already naming this very folder, or a `path`
/// whose folder is gone, holds no tree, or holds a different one.
///
/// `path_disagrees` -- `decide`'s own question on the write path -- asked
/// by a caller outside this module. `relocate` needs exactly that answer
/// before it moves anything: a move made from a folder the registry does
/// not point at is a move made from a copy, and pointing `path` at its
/// destination would leave the folder that still holds the tree out of the
/// entry entirely, with every lane that resolves through the registry
/// following the copy (`t594` §4.7). A second notion of "still there"
/// would be one more place for the two to drift apart.
///
/// Read-only, like `copy_of` and for the same reason: nothing here may
/// move the registry under whoever else is reading it, and the caller is
/// still deciding whether to go ahead at all.
///
/// A registry written by a newer vivac reads as `None` rather than as a
/// refusal: this cannot tell what it says, and the caller has a better
/// answer waiting anyway -- `record_move` refuses that same file outright,
/// before the origin has lost anything.
pub fn path_elsewhere(store_dir: &Path, project_id: &str, root: &Path) -> Option<Elsewhere> {
    let projects = read(&store_dir.join(FILE))?;
    let existing = projects.get(project_id)?;
    if !path_disagrees(existing, project_id, root) {
        return None;
    }
    Some(Elsewhere {
        name: folder_name(Path::new(&existing.path)),
    })
}

/// Every folder this registry knows might hold `project_id`'s tree, other
/// than `root` itself, verified alive right now: `path` is one candidate
/// and every entry in `copies` is another, on equal footing. A dead one --
/// a folder that no longer has a tree to show for this event, `root`
/// itself included when a write that would have said so never landed --
/// is silently dropped rather than reported. `note` (a fresh copy, or one
/// already known) and `copy_of` (`path` itself, or any other folder,
/// asked either way) both build `Noted::Copy` from this one list, so no
/// folder ever learns a different set of siblings than any other.
fn live_others(existing: &Project, project_id: &str, root: &Path) -> Vec<Option<String>> {
    std::iter::once(existing.path.as_str())
        .chain(existing.copies.iter().map(String::as_str))
        .map(Path::new)
        .filter(|p| !crate::anchor::same_folder(p, root))
        .filter(|p| crate::store::first_event_id(p).as_deref() == Some(project_id))
        .map(folder_name)
        .collect()
}

/// `Noted::Fine` for an empty list, `Noted::Copy` for anything else --
/// the one place that split happens, so `Noted::Copy` itself never has to
/// represent "a copy with nobody in it".
fn copy_or_fine(mut others: Vec<Option<String>>) -> Noted {
    if others.is_empty() {
        Noted::Fine
    } else {
        let first = others.remove(0);
        Noted::Copy {
            first,
            rest: others,
        }
    }
}

/// The folder's own name, or nothing when the redaction guard rejects it.
/// Never the path: where a copy sits is this machine's business, and this
/// name travels into an agent's context.
pub fn folder_name(p: &Path) -> Option<String> {
    let name = p.file_name()?.to_string_lossy().into_owned();
    match crate::redact::check_field("project name", &name) {
        Some(_) => None,
        None => Some(name),
    }
}

/// This project's own name, as every reader that used to derive one from
/// `root`'s folder shows it now (`t640`, points 7 and 10): the name saved
/// on purpose with `--name`, when there is one and the redaction guard
/// still accepts it on the way back out (point 8), or `folder_name`
/// otherwise -- exactly what every one of those readers already fell back
/// to before this field existed. Renaming `root`'s folder by hand never
/// changes a name that was fixed on purpose: the saved name wins whenever
/// both are on hand.
///
/// `store_dir` is taken as an argument rather than read from `VIVAC_HOME`
/// here, the same reason `sharing_repos` already does: a caller that
/// already resolved it -- `sharing_repos` itself, below -- never pays for
/// a second resolution, and a test that folds a registry by hand never
/// has to set `VIVAC_HOME` just to reach this.
///
/// `None` for a tree with no events yet (nothing to key the registry by),
/// the same as `folder_name` withholding a name the guard rejects.
pub fn effective_name(store_dir: &Path, root: &Path) -> Option<String> {
    let saved = crate::store::first_event_id(root)
        .and_then(|project_id| saved_name(store_dir, &project_id));
    saved.or_else(|| folder_name(root))
}

/// The name on file for `project_id`, or `None` when there is none, the
/// registry cannot be read, or the redaction guard would refuse it today
/// (`t640`, point 8) -- read the same way it was written, in case an older
/// vivac, a newer one, or a hand edit ever left something the guard would
/// not have let in.
fn saved_name(store_dir: &Path, project_id: &str) -> Option<String> {
    let name = read(&store_dir.join(FILE))?.get(project_id)?.name.clone()?;
    match crate::redact::check_field("project name", &name) {
        Some(_) => None,
        None => Some(name),
    }
}

/// Whether some project this registry already knows answers to `name`
/// too (`t640`, point 10 bis): `--name` lets someone fix a name on
/// purpose, and nothing stops that name from being one another project
/// already has. Two projects sharing a name break nothing -- a project's
/// identity is its first event's id, never its name -- except the
/// convenience `registry::resolve` gives a bare name: with two answering
/// to it, `--join <name>` refuses for the same reason `resolve` already
/// does, and this asks that exact question ahead of time, against every
/// effective name the registry already carries and nothing else --
/// never a bare folder name, and never a project this registry has not
/// heard of.
pub fn another_project_answers_to(store_dir: &Path, name: &str) -> bool {
    roots(store_dir)
        .iter()
        .any(|root| effective_name(store_dir, root).as_deref() == Some(name))
}

/// Saves `name` as `project_id`'s own, on purpose (`t640`, point 6):
/// called once, after `note`, only when `--name` gave `setup` a value to
/// save. Quiet on every failure the same way `note` already is -- the
/// registry is a comfort a command can do without, and a name is no
/// different.
pub fn set_name(store_dir: &Path, project_id: &str, name: &str) {
    let _ = try_set_name(store_dir, project_id, name);
}

fn try_set_name(store_dir: &Path, project_id: &str, name: &str) -> std::io::Result<()> {
    let path = store_dir.join(FILE);
    std::fs::create_dir_all(store_dir)?;
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)
        .map_err(|e| std::io::Error::other(e.message()))?;
    let Some(mut projects) = read(&path) else {
        return Ok(());
    };
    let entry = projects.entry(project_id.to_string()).or_default();
    entry.name = Some(name.to_string());
    write(store_dir, &path, &projects)
}

/// Drops `project_id`'s own entry outright: `init --undo` (`d784`) is the
/// one caller, forgetting a tree it is about to delete so the registry
/// does not keep pointing a later `--join` or `find --everywhere` at a
/// folder that no longer holds one. Quiet on every failure, the same as
/// `note` and `set_name`: a registry entry left stale behind a tree that
/// is already gone is a comfort a command can do without, not a reason to
/// fail one.
pub fn forget(store_dir: &Path, project_id: &str) {
    let _ = try_forget(store_dir, project_id);
}

fn try_forget(store_dir: &Path, project_id: &str) -> std::io::Result<()> {
    let path = store_dir.join(FILE);
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)
        .map_err(|e| std::io::Error::other(e.message()))?;
    let Some(mut projects) = read(&path) else {
        return Ok(());
    };
    if projects.remove(project_id).is_none() {
        return Ok(());
    }
    write(store_dir, &path, &projects)
}

/// A folder's name, quoted, or `"another folder"` once the guard has
/// withheld it: the one placeholder every refusal that names a folder
/// falls back to, rather than a copy of the same fallback prose per
/// surface. It lived in `setup::claude_code` while that was the only
/// module that named a folder it could not always name; `relocate`'s own
/// refusal for a move made from a copy is the second, so it moved here,
/// beside the guard it always reads through.
pub(crate) fn label_for(name: Option<&str>) -> String {
    match name {
        Some(n) => format!("\"{n}\""),
        None => "another folder".to_string(),
    }
}

/// Whether `s` says nothing that is not already on file for `project_id`:
/// the no-write path that keeps `note` off the write budget (`f603`).
/// `s.repos` and `s.lane` read as "leave what is on file" when absent, so
/// neither counts against an entry that has nothing to compare them to.
///
/// `path` and a lane's folder are both compared with `same_folder`, never
/// as raw strings: entering the very folder this project's own entry
/// already names, under a second spelling, must read as unchanged, not as
/// a new value to write -- `f612` a third time is exactly the mistake this
/// function existed to avoid catching.
fn unchanged(projects: &BTreeMap<String, Project>, project_id: &str, s: &Sighting<'_>) -> bool {
    let Some(p) = projects.get(project_id) else {
        return false;
    };
    if !crate::anchor::same_folder(Path::new(&p.path), s.root) {
        return false;
    }
    if let Some(repos) = s.repos {
        if p.repos.as_slice() != repos {
            return false;
        }
    }
    if let Some((id, dir)) = s.lane {
        let same = p
            .lanes
            .get(id)
            .or_else(|| p.finished_lanes.get(id))
            .is_some_and(|existing| crate::anchor::same_folder(Path::new(existing), dir));
        if !same {
            return false;
        }
    }
    true
}

/// Drops every `copies` entry whose folder no longer holds a tree with
/// `project_id`'s own first event, the moment this project has anything
/// else to write anyway. Only ever called from a write already in
/// progress: `copy_of` never prunes, since a read must never move the
/// registry out from under whoever else might be reading it at the same
/// time -- a dead entry still answers correctly there (`first_event_id`
/// is re-checked on every read), it just waits for a real reason to leave
/// the file.
fn prune_dead_copies(entry: &mut Project, project_id: &str) {
    entry
        .copies
        .retain(|c| crate::store::first_event_id(Path::new(c)).as_deref() == Some(project_id));
}

/// Which of `project_id`'s lanes have a folder that is no longer there,
/// checked with `exists()` right now and never written down: a disk that
/// disconnects and comes back changes the answer both ways, and the
/// registry has no second state to keep in sync with the filesystem's own
/// (`d33`, decision 2 of this task). Unlike `prune_dead_copies`, which
/// drops a dead `copies` entry the moment there is a write to fold it
/// into, this never removes anything from `lanes`: a lane's history stays
/// whether its folder answers or not.
///
/// `t594` tramo 5's OTHER LANES is the first reader; `stack --lanes` and
/// the web are next.
pub fn lanes_with_missing_folder(store_dir: &Path, project_id: &str) -> Vec<String> {
    let Some(projects) = read(&store_dir.join(FILE)) else {
        return Vec::new();
    };
    let Some(entry) = projects.get(project_id) else {
        return Vec::new();
    };
    let mut missing = Vec::new();
    for (id, dir) in &entry.lanes {
        if !Path::new(dir).exists() {
            missing.push(id.clone());
        }
    }
    missing
}

/// The folder the registry last recorded for `lane_id` of `project_id`,
/// whatever `exists()` says about it right now -- that question is
/// `lanes_with_missing_folder`'s, kept apart the same reason `root_of`
/// stays apart from `roots`: a caller that already knows a folder is there
/// asks this directly, and one that has to check first calls both rather
/// than this one guessing.
///
/// `reconcile` (`f699`, `d701`) is the first reader: comparing another
/// lane's own history needs that lane's own checkout, not this one's, and
/// `entry.lanes` is the only place that folder is written down (`path`
/// itself never moves off the founding lane, `f612`'s own doc comment
/// above).
pub fn lane_folder(store_dir: &Path, project_id: &str, lane_id: &str) -> Option<PathBuf> {
    let projects = read(&store_dir.join(FILE))?;
    let entry = projects.get(project_id)?;
    entry.lanes.get(lane_id).map(PathBuf::from)
}

/// The folder the registry last recorded for a lane of `project_id` that
/// finished, the way `lane_folder` answers for one that did not.
pub fn finished_lane_folder(store_dir: &Path, project_id: &str, lane_id: &str) -> Option<PathBuf> {
    let projects = read(&store_dir.join(FILE))?;
    let entry = projects.get(project_id)?;
    entry.finished_lanes.get(lane_id).map(PathBuf::from)
}

/// Folds `s` into `projects`, minting the entry when `project_id` is new.
/// `s.repos` and `s.lane` only ever add: `None` leaves what is already
/// there.
///
/// `copies` is pruned twice here, for two different reasons: dead entries
/// go first (`prune_dead_copies` -- a copy that gets deleted stops being
/// listed the next time there is anything to write, not only the next
/// time somebody reads), and only then does an entry that now names
/// `path` itself get dropped, with `same_folder` rather than a raw
/// comparison -- the folder `copies` recorded a sighting of can later
/// become `path` in its own right (its old owner's tree gone, `s.root`
/// unchanged from what that entry already said), and a copy of yourself
/// is not a copy of anything.
fn apply_sighting(projects: &mut BTreeMap<String, Project>, project_id: &str, s: &Sighting<'_>) {
    let entry = projects.entry(project_id.to_string()).or_default();
    entry.path = s.root.to_string_lossy().into_owned();
    prune_dead_copies(entry, project_id);
    entry
        .copies
        .retain(|c| !crate::anchor::same_folder(Path::new(c), s.root));
    if let Some(repos) = s.repos {
        entry.repos = repos.to_vec();
    }
    if let Some((id, dir)) = s.lane {
        // A finished lane keeps its mark: seeing its folder again only
        // updates where it is.
        let lanes = if entry.finished_lanes.contains_key(id) {
            &mut entry.finished_lanes
        } else {
            &mut entry.lanes
        };
        lanes.insert(id.to_string(), dir.to_string_lossy().into_owned());
    }
}

/// Moves `lane_id` of `project_id` from its lanes to its finished lanes,
/// keeping its folder. A lane the registry never saw is recorded there with
/// `folder`, when the caller knows it.
pub fn mark_lane_finished(
    store_dir: &Path,
    project_id: &str,
    lane_id: &str,
    folder: Option<&Path>,
) -> std::io::Result<()> {
    move_lane(store_dir, project_id, lane_id, true, folder)
}

/// Undoes `mark_lane_finished`: the lane is a working lane again.
pub fn mark_lane_reopened(
    store_dir: &Path,
    project_id: &str,
    lane_id: &str,
) -> std::io::Result<()> {
    move_lane(store_dir, project_id, lane_id, false, None)
}

fn move_lane(
    store_dir: &Path,
    project_id: &str,
    lane_id: &str,
    finishing: bool,
    folder: Option<&Path>,
) -> std::io::Result<()> {
    if !store_dir.is_dir() {
        return Ok(());
    }
    let path = store_dir.join(FILE);
    let _lock = crate::store::lock_with_deadline(&store_dir.join(LOCK), LOCK_WAIT)
        .map_err(|e| std::io::Error::other(e.message()))?;
    let Some(mut projects) = read(&path) else {
        return Err(std::io::Error::other(
            "the registry was written by a newer vivac and cannot be updated",
        ));
    };
    let Some(entry) = projects.get_mut(project_id) else {
        return Ok(());
    };
    let (from, to) = if finishing {
        (&mut entry.lanes, &mut entry.finished_lanes)
    } else {
        (&mut entry.finished_lanes, &mut entry.lanes)
    };
    let Some(dir) = from
        .remove(lane_id)
        .or_else(|| folder.map(|f| f.to_string_lossy().into_owned()))
    else {
        return Ok(());
    };
    to.insert(lane_id.to_string(), dir);
    write(store_dir, &path, &projects)
}

/// Where the tree keyed by `project_id` lives, as the registry last heard.
/// A lane names its tree by that key and by nothing else, so this is the
/// lookup a working folder that does not hold the tree depends on.
pub fn root_of(store_dir: &Path, project_id: &str) -> Option<PathBuf> {
    read(&store_dir.join(FILE))
        .unwrap_or_default()
        .get(project_id)
        .map(|p| PathBuf::from(&p.path))
}

/// Every root the registry currently points at, in no particular order.
/// `find --everywhere` (`d273`) is the first reader that wants the roots
/// themselves rather than the id each one is keyed by, so the map's keys
/// stay inside this module the way `note`'s already do.
pub fn roots(store_dir: &Path) -> Vec<PathBuf> {
    read(&store_dir.join(FILE))
        .unwrap_or_default()
        .into_values()
        .map(|p| PathBuf::from(p.path))
        .filter(|r| !marks_global_store(&r.join(crate::store::DIR)))
        .collect()
}

/// Every folder the registry names for a project -- its root and each lane's
/// folder -- or an error when the registry cannot be read as it stands.
/// Read-only: unlike [`roots`], an unreadable file is not an empty one here,
/// because the caller wants to tell "none" from "could not look".
pub fn known_folders(store_dir: &Path) -> Result<Vec<PathBuf>, Failure> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for project in read_strict(&store_dir.join(FILE))?.into_values() {
        for folder in std::iter::once(project.path).chain(project.lanes.into_values()) {
            let folder = PathBuf::from(folder);
            if !folders.contains(&folder) && !marks_global_store(&folder.join(crate::store::DIR)) {
                folders.push(folder);
            }
        }
    }
    Ok(folders)
}

/// A project on this machine that shares at least one repository with the
/// folder being set up. Named by its effective name (`t640`: the one
/// saved on purpose, or its folder's own otherwise), never by its path:
/// this text reaches an agent's context, and `d600` withholds a name the
/// redaction guard rejects.
#[derive(Debug)]
pub struct Sharing {
    pub name: Option<String>,
    pub root: PathBuf,
    /// The root commits both hold, so the caller can name its own copies
    /// of them by the folder names it already has.
    pub shared: Vec<String>,
}

/// Every project the registry knows that shares at least one of `repos` --
/// root commits -- with the folder being set up: `t594` §4.5, the check
/// that tells a folder `setup` has never seen apart from one that still
/// holds a product already mapped. A single shared repository is enough,
/// the same reason a fresh root that adds one more repository to a product
/// is still that product.
///
/// A project whose `path` no longer holds a tree with its own first event
/// is dropped rather than named: the same aliveness check `live_others`
/// already does for a copy, applied here because `refuse_second_map`'s own
/// remedy names a project by walking this list and offering `--join` on
/// whichever one it finds first -- pointing that remedy at a folder that
/// no longer has a tree to join is worse than saying nothing (`t594`).
///
/// Most shared repositories first, ties broken by name -- a withheld name
/// sorts after every real one, since there is nothing to compare it
/// against.
pub fn sharing_repos(store_dir: &Path, repos: &[String]) -> Vec<Sharing> {
    let Some(projects) = read(&store_dir.join(FILE)) else {
        return Vec::new();
    };
    let mut found: Vec<Sharing> = projects
        .iter()
        .filter_map(|(id, p)| {
            let root = PathBuf::from(&p.path);
            let shared: Vec<String> = p
                .repos
                .iter()
                .filter(|r| repos.contains(r))
                .cloned()
                .collect();
            if shared.is_empty() {
                return None;
            }
            use cap_fs_ext::DirExt;
            let directory = crate::artifacts::files::open_root(&root).ok()?;
            let store = directory.open_dir_nofollow(crate::store::DIR).ok()?;
            let config = crate::store::discovery_config_in(&store).ok().flatten()?;
            if !config.shares() || discovery_first_event_id(&store).as_deref() != Some(id.as_str())
            {
                return None;
            }
            Some(Sharing {
                name: saved_name(store_dir, id).or_else(|| folder_name(&root)),
                root,
                shared,
            })
        })
        .collect();
    found.sort_by(|a, b| {
        b.shared.len().cmp(&a.shared.len()).then_with(|| {
            a.name
                .as_deref()
                .unwrap_or("\u{10FFFF}")
                .cmp(b.name.as_deref().unwrap_or("\u{10FFFF}"))
        })
    });
    found
}

fn discovery_first_event_id(store: &cap_std::fs::Dir) -> Option<String> {
    use std::io::{BufRead, Read};
    const LIMIT: u64 = 512 * 1024;
    let file = crate::artifacts::files::regular(store, crate::store::LOG).ok()?;
    crate::artifacts::files::require_single_link(&file).ok()?;
    let mut line = Vec::new();
    std::io::BufReader::new(file.take(LIMIT + 1))
        .read_until(b'\n', &mut line)
        .ok()?;
    if line.len() as u64 > LIMIT || line.last() != Some(&b'\n') {
        return None;
    }
    let event: crate::event::Event = serde_json::from_slice(&line).ok()?;
    Some(event.id)
}

/// Resolves `--project`'s value against the registry: a bare name -- the
/// directory's own base name, exactly what `find --everywhere` prints --
/// tried first, and a path otherwise. `d273`'s second half: a hit
/// `find --everywhere` returns names its project this way, and this is what
/// lets `why` open it.
///
/// Two roots can carry the same base name, and choosing between them would
/// answer a question about the wrong tree while looking right, so a name
/// that matches more than one root refuses instead of guessing. The message
/// never names the candidates by path -- the security pillar allows nothing
/// but a project's name across this boundary, and two candidates sharing a
/// name have no path-free way to tell apart, so the count is what it names.
/// A name that matches no root is read as a path only when it looks like
/// one, or when it is really a folder sitting there (`resolve_no_match`,
/// `f616`); `Store::open` is what answers whether that path holds a
/// project at all. Anything else is an unknown name, said as one.
///
/// That path is absolutized and normalized lexically first (`absolute`,
/// below), never left relative to whichever folder this process happened
/// to be started in: `--join ../T` used to write that literal string into
/// `entry.path` (`apply_sighting`), and every other reader of `path` -- a
/// lane, `--project`, `root_of`, `find --everywhere` -- resolves it from a
/// folder of its own, not from the one that typed it (`t594`).
pub fn resolve(spec: &str) -> Result<PathBuf, Failure> {
    let known = crate::store::store_dir()
        .map(|d| roots(&d))
        .unwrap_or_default();
    let mut matches: Vec<PathBuf> = known
        .into_iter()
        .filter(|root| crate::render::project_name(root) == spec)
        .collect();
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => resolve_no_match(spec),
        n => Err(Failure::usage(format!(
            "\"{spec}\" names {n} projects on this machine. Pass a path instead."
        ))),
    }
}

/// `f616`: no known root's name matches `spec`, and this used to fall
/// straight through to being read as a path -- so a typo in a project's
/// name answered as "that folder has no tree yet", pointing the fix at a
/// folder nobody typed. A folder that is really there, at this spelling,
/// right now, is evidence a path was meant; nothing else is, so anything
/// else reads as a name the registry does not know.
///
/// The ambiguous case is a name that also happens to be a folder here:
/// `resolve` has no way to tell that apart from a path on the evidence it
/// has, and a folder that is actually on disk outweighs a spelling that
/// might be a typo, so it is read as the folder -- `join`'s own "has no
/// tree yet" then names the fix that is really in front of whoever typed
/// it.
fn resolve_no_match(spec: &str) -> Result<PathBuf, Failure> {
    let candidate = absolute(Path::new(spec));
    if looks_like_a_path(spec) || candidate.is_dir() {
        return Ok(candidate);
    }
    Err(Failure::Model(format!(
        "  No project named {spec} in the registry.\n\n  \
         These do:  vivac vivacs\n  \
         If {spec} was meant as a folder, it has no tree: vivac init"
    )))
}

/// Whether `spec` was written as a path rather than a bare name: it
/// carries a separator, or is `.` or `..`, or is already absolute. A
/// project's own name is a folder's base name (`render::project_name`)
/// and never contains any of those, so this only ever misreads a name
/// nobody would have typed as one.
fn looks_like_a_path(spec: &str) -> bool {
    spec == "."
        || spec == ".."
        || spec.contains('/')
        || spec.contains('\\')
        || Path::new(spec).is_absolute()
}

/// `p`, made absolute against the current directory when it is not
/// already, then resolved lexically the same way `anchor::normalize`
/// resolves `.` and `..` -- component by component, never touching disk
/// and never `canonicalize`, which a relative `spec` this loose has no
/// business asking of the filesystem before this call even knows the path
/// exists.
fn absolute(p: &Path) -> PathBuf {
    let based = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    crate::anchor::normalize(&based)
}

/// Reads the registry. `None` when the file names a version newer than
/// `VERSION`: a registry written by a newer vivac is not understood, and
/// -- the same silence `note` already answers a missed lock with -- is
/// never overwritten. Anything else that will not parse, version 1's own
/// bare strings included, reads as the projects it can make out; garbage
/// reads as no projects at all rather than `None`, and gets replaced whole
/// on the next write that has something to say, same as it always has.
fn read(path: &Path) -> Option<BTreeMap<String, Project>> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Some(BTreeMap::new());
    };
    let on_disk: OnDisk = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return Some(BTreeMap::new()),
    };
    if on_disk.version > VERSION {
        return None;
    }
    Some(
        on_disk
            .projects
            .into_iter()
            .map(|(id, entry)| {
                let project = match entry {
                    Entry::V1(path) => Project {
                        path,
                        ..Project::default()
                    },
                    Entry::V2(p) => p,
                };
                (id, project)
            })
            .collect(),
    )
}

fn write(
    store_dir: &Path,
    path: &Path,
    projects: &BTreeMap<String, Project>,
) -> std::io::Result<()> {
    std::fs::create_dir_all(store_dir)?;
    let payload = ToDisk {
        version: VERSION,
        projects,
    };
    let mut bytes = serde_json::to_string_pretty(&payload)?.into_bytes();
    bytes.push(b'\n');
    let tmp = store_dir.join(format!("{FILE}.{}.tmp", crate::id::ulid()));
    crate::store::replace_whole(path, &tmp, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{id, store};

    fn temp_dir(prefix: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("vivac-{prefix}-{}", id::ulid()))
    }

    /// A `Sighting` with nothing but a root, the shape every test that does
    /// not care about lanes or repos wants.
    fn sighting(root: &Path) -> Sighting<'_> {
        Sighting {
            root,
            lane: None,
            repos: None,
        }
    }

    /// Plants a fresh tree at `root` and gives it one event, so it has a
    /// first event id to be keyed by.
    fn seed_at(root: &Path) -> String {
        let mut s = store::Store::create(root).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::NodeNoted {
                node: "t1".into(),
                note: "seed".into(),
            }],
            0,
            false,
        )
        .unwrap();
        store::first_event_id(root).unwrap()
    }

    /// A seeded project under a fresh temp folder.
    fn seeded_project(prefix: &str) -> (std::path::PathBuf, String) {
        let root = temp_dir(prefix);
        let id = seed_at(&root);
        (root, id)
    }

    fn recovery_lane_roots(destination: &Path) -> BTreeMap<String, PathBuf> {
        BTreeMap::from([(crate::lane::MAIN.to_owned(), destination.to_path_buf())])
    }

    #[test]
    fn backup_origin_is_idempotent_and_preserves_other_projects() {
        let registry = Owned(temp_dir("backup-origin-registry"));
        let (root, id) = seeded_project("backup-origin");
        let root = Owned(root);
        let (other, other_id) = seeded_project("backup-other");
        let other = Owned(other);
        note(&registry.0, &other_id, sighting(&other.0));
        let before = read(&registry.0.join(FILE)).unwrap();
        backup_origin_in(&registry.0, &id, &root.0).unwrap();
        backup_origin_in(&registry.0, &id, &root.0).unwrap();
        let after = read(&registry.0.join(FILE)).unwrap();
        assert_eq!(after.get(&other_id), before.get(&other_id));
        assert!(crate::anchor::same_folder(
            Path::new(&after.get(&id).unwrap().path),
            &root.0
        ));
    }

    #[test]
    fn backup_origin_refuses_a_known_live_copy_or_wrong_identity() {
        let registry = Owned(temp_dir("backup-copy-registry"));
        let (root, id) = seeded_project("backup-copy-origin");
        let root = Owned(root);
        let copy = Owned(temp_dir("backup-copy"));
        std::fs::create_dir_all(copy.0.join(store::DIR)).unwrap();
        std::fs::copy(
            root.0.join(store::DIR).join(store::LOG),
            copy.0.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        note(&registry.0, &id, sighting(&root.0));
        note(&registry.0, &id, sighting(&copy.0));
        let before = std::fs::read(registry.0.join(FILE)).unwrap();
        assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
        assert!(backup_origin_in(&registry.0, "wrong", &root.0).is_err());
        assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), before);
    }

    #[test]
    fn recovery_refuses_live_authority_without_calling_publish() {
        let registry = Owned(temp_dir("recovery-live-registry"));
        let (root, id) = seeded_project("recovery-live-origin");
        let root = Owned(root);
        let destination = Owned(temp_dir("recovery-live-destination"));
        note(&registry.0, &id, sighting(&root.0));
        let called = std::cell::Cell::new(false);
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                called.set(true);
                Ok(())
            }
        )
        .is_err());
        assert!(!called.get());
        assert!(!destination.0.exists());
    }

    #[test]
    fn recovery_reserves_before_publication_after_original_disappears() {
        let registry = Owned(temp_dir("recovery-reserve-registry"));
        let (root, id) = seeded_project("recovery-reserve-origin");
        let root = Owned(root);
        let destination = Owned(temp_dir("recovery-reserve-destination"));
        note(&registry.0, &id, sighting(&root.0));
        let staging = Owned(temp_dir("recovery-reserve-staging"));
        std::fs::rename(&root.0, &staging.0).unwrap();
        publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                let projects = read(&registry.0.join(FILE)).unwrap();
                assert_eq!(Path::new(&projects.get(&id).unwrap().path), destination.0);
                assert!(!destination.0.exists());
                std::fs::rename(&staging.0, &destination.0)?;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            store::first_event_id(&destination.0).as_deref(),
            Some(id.as_str())
        );
    }

    #[test]
    fn recovery_failed_publication_restores_only_its_reservation() {
        let registry = Owned(temp_dir("recovery-failed-registry"));
        let (other, other_id) = seeded_project("recovery-failed-other");
        let other = Owned(other);
        note(&registry.0, &other_id, sighting(&other.0));
        let before = read(&registry.0.join(FILE)).unwrap();
        let destination = Owned(temp_dir("recovery-failed-destination"));
        let result = publish_recovery_in(
            &registry.0,
            "unknown-id",
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                assert!(read(&registry.0.join(FILE))
                    .unwrap()
                    .contains_key("unknown-id"));
                Err(Failure::Model("publication failed".into()))
            },
        );
        assert!(matches!(result, Err(Failure::Model(message)) if message == "publication failed"));
        assert_eq!(read(&registry.0.join(FILE)).unwrap(), before);
    }

    #[test]
    fn recovery_refuses_a_live_copy_after_original_disappears() {
        let registry = Owned(temp_dir("recovery-copy-registry"));
        let (root, id) = seeded_project("recovery-copy-origin");
        let root = Owned(root);
        let copy = Owned(temp_dir("recovery-copy"));
        std::fs::create_dir_all(copy.0.join(store::DIR)).unwrap();
        std::fs::copy(
            root.0.join(store::DIR).join(store::LOG),
            copy.0.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        note(&registry.0, &id, sighting(&root.0));
        note(&registry.0, &id, sighting(&copy.0));
        std::fs::remove_dir_all(&root.0).unwrap();
        let destination = Owned(temp_dir("recovery-copy-destination"));
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || { panic!("a live copy must refuse before publication") }
        )
        .is_err());
    }

    #[test]
    fn recovery_keeps_reservation_if_failed_publication_left_a_live_tree() {
        let registry = Owned(temp_dir("recovery-partial-registry"));
        let (staging, id) = seeded_project("recovery-partial-staging");
        let staging = Owned(staging);
        let destination = Owned(temp_dir("recovery-partial-destination"));
        let result = publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                std::fs::rename(&staging.0, &destination.0)?;
                Err(Failure::Model("publication sync failed".into()))
            },
        );
        assert!(
            matches!(result, Err(Failure::Model(message)) if message == "publication sync failed")
        );
        let projects = read(&registry.0.join(FILE)).unwrap();
        assert_eq!(Path::new(&projects.get(&id).unwrap().path), destination.0);
    }

    #[test]
    fn recovery_failed_publication_restores_previous_project_metadata() {
        let registry = Owned(temp_dir("recovery-restore-registry"));
        let (root, id) = seeded_project("recovery-restore-origin");
        let root = Owned(root);
        note(
            &registry.0,
            &id,
            Sighting {
                root: &root.0,
                lane: Some((crate::lane::MAIN, &root.0)),
                repos: Some(&["repository-root".into()]),
            },
        );
        note(
            &registry.0,
            &id,
            Sighting {
                root: &root.0,
                lane: Some(("01j00000000000000000000000", &root.0.join("old-lane"))),
                repos: None,
            },
        );
        set_name(&registry.0, &id, "Named project");
        std::fs::remove_dir_all(&root.0).unwrap();
        let before = read(&registry.0.join(FILE)).unwrap();
        let destination = Owned(temp_dir("recovery-restore-destination"));
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                let projects = read(&registry.0.join(FILE)).unwrap();
                let reserved = projects.get(&id).unwrap();
                assert_eq!(reserved.lanes.len(), 1);
                assert_eq!(
                    Path::new(reserved.lanes.get(crate::lane::MAIN).unwrap()),
                    destination.0
                );
                Err(Failure::Model("publication failed".into()))
            }
        )
        .is_err());
        assert_eq!(read(&registry.0.join(FILE)).unwrap(), before);
    }

    #[test]
    fn backup_recovery_reservation_replaces_previous_lane_paths() {
        let registry = Owned(temp_dir("recovery-lanes-registry"));
        let (root, id) = seeded_project("recovery-lanes-origin");
        let root = Owned(root);
        let old_lane = Owned(temp_dir("recovery-lanes-old"));
        let other_lane = "01j00000000000000000000000";
        note(
            &registry.0,
            &id,
            Sighting {
                root: &root.0,
                lane: Some((crate::lane::MAIN, &root.0)),
                repos: Some(&["repository-root".into()]),
            },
        );
        note(
            &registry.0,
            &id,
            Sighting {
                root: &root.0,
                lane: Some((other_lane, &old_lane.0)),
                repos: None,
            },
        );
        set_name(&registry.0, &id, "Named project");
        let staging = Owned(temp_dir("recovery-lanes-staging"));
        std::fs::rename(&root.0, &staging.0).unwrap();
        let destination = Owned(temp_dir("recovery-lanes-destination"));
        let expected = BTreeMap::from([
            (
                crate::lane::MAIN.into(),
                destination.0.to_string_lossy().into_owned(),
            ),
            (
                other_lane.into(),
                destination
                    .0
                    .join("lanes")
                    .join(other_lane)
                    .to_string_lossy()
                    .into_owned(),
            ),
        ]);
        let lane_roots = BTreeMap::from([
            (crate::lane::MAIN.into(), destination.0.clone()),
            (
                other_lane.into(),
                destination.0.join("lanes").join(other_lane),
            ),
        ]);
        publish_recovery_in(&registry.0, &id, &destination.0, &lane_roots, || {
            let projects = read(&registry.0.join(FILE)).unwrap();
            let project = projects.get(&id).unwrap();
            assert_eq!(project.lanes, expected);
            assert_eq!(project.name.as_deref(), Some("Named project"));
            assert_eq!(project.repos, ["repository-root"]);
            std::fs::rename(&staging.0, &destination.0)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(
            read(&registry.0.join(FILE))
                .unwrap()
                .get(&id)
                .unwrap()
                .lanes,
            expected
        );
    }

    #[test]
    fn backup_recovery_refuses_invalid_lane_layout_without_publishing() {
        let registry = Owned(temp_dir("recovery-layout-registry"));
        let destination = Owned(temp_dir("recovery-layout-destination"));
        let other = Owned(temp_dir("recovery-layout-outside"));
        let lane = "01j00000000000000000000000";
        let cases = [
            BTreeMap::new(),
            BTreeMap::from([(crate::lane::MAIN.into(), other.0.clone())]),
            BTreeMap::from([(crate::lane::MAIN.into(), destination.0.join("lanes/main"))]),
            BTreeMap::from([
                (crate::lane::MAIN.into(), destination.0.clone()),
                (lane.into(), destination.0.clone()),
            ]),
            BTreeMap::from([("../outside".into(), destination.0.clone())]),
            BTreeMap::from([("nul".into(), destination.0.clone())]),
            BTreeMap::from([
                (crate::lane::MAIN.into(), destination.0.clone()),
                (lane.into(), other.0.clone()),
            ]),
            BTreeMap::from([
                (crate::lane::MAIN.into(), destination.0.clone()),
                (lane.into(), destination.0.join("lanes/wrong")),
            ]),
            BTreeMap::from([
                (crate::lane::MAIN.into(), destination.0.clone()),
                (lane.into(), destination.0.join("lanes").join(lane)),
                (
                    lane.to_ascii_uppercase(),
                    destination.0.join("lanes").join(lane.to_ascii_uppercase()),
                ),
            ]),
        ];
        for lane_roots in cases {
            assert!(
                publish_recovery_in(
                    &registry.0,
                    "unknown-id",
                    &destination.0,
                    &lane_roots,
                    || { panic!("an invalid lane layout must refuse before publication") }
                )
                .is_err(),
                "accepted invalid layout {lane_roots:?}"
            );
        }
        assert!(!destination.0.exists());
        assert!(!registry.0.join(FILE).exists());
    }

    #[test]
    fn backup_recovery_layout_allows_an_owning_lane_other_than_main() {
        let destination = temp_dir("recovery-other-owner");
        let owner = "01j00000000000000000000000";
        let lane_roots = BTreeMap::from([
            (owner.into(), destination.clone()),
            (crate::lane::MAIN.into(), destination.join("lanes/main")),
        ]);
        let paths = recovery_lane_paths(&destination, &lane_roots).unwrap();
        assert_eq!(Path::new(paths.get(owner).unwrap()), destination);
        assert_eq!(
            Path::new(paths.get(crate::lane::MAIN).unwrap()),
            destination.join("lanes/main")
        );
    }

    #[test]
    fn recovery_refuses_an_existing_destination_without_publishing() {
        let registry = Owned(temp_dir("recovery-existing-registry"));
        let destination = Owned(temp_dir("recovery-existing-destination"));
        std::fs::create_dir_all(&destination.0).unwrap();
        assert!(publish_recovery_in(
            &registry.0,
            "unknown-id",
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || { panic!("an existing destination must refuse before publication") }
        )
        .is_err());
        assert!(!registry.0.join(FILE).exists());
    }

    #[test]
    fn recovery_unknown_identity_is_registered_without_losing_other_projects() {
        let registry = Owned(temp_dir("recovery-unknown-registry"));
        let (other, other_id) = seeded_project("recovery-unknown-other");
        let other = Owned(other);
        note(&registry.0, &other_id, sighting(&other.0));
        let before = read(&registry.0.join(FILE)).unwrap();
        let (staging, id) = seeded_project("recovery-unknown-staging");
        let staging = Owned(staging);
        let destination = Owned(temp_dir("recovery-unknown-destination"));
        publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || {
                std::fs::rename(&staging.0, &destination.0)?;
                Ok(())
            },
        )
        .unwrap();
        let after = read(&registry.0.join(FILE)).unwrap();
        assert_eq!(after.get(&other_id), before.get(&other_id));
        use sha2::{Digest, Sha256};
        let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
        let expected = format!("recovered-{}", &digest[..12]);
        assert_eq!(
            after.get(&id).unwrap().name.as_deref(),
            Some(expected.as_str())
        );
        assert_eq!(
            store::first_event_id(&destination.0).as_deref(),
            Some(id.as_str())
        );
    }

    #[test]
    fn recovery_publication_must_actually_produce_the_expected_tree() {
        let registry = Owned(temp_dir("recovery-empty-registry"));
        let destination = Owned(temp_dir("recovery-empty-destination"));
        assert!(publish_recovery_in(
            &registry.0,
            "unknown-id",
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || Ok(())
        )
        .is_err());
        assert!(!read(&registry.0.join(FILE))
            .unwrap()
            .contains_key("unknown-id"));
    }

    #[test]
    fn backup_and_recovery_refuse_an_unreadable_known_tree() {
        let registry = Owned(temp_dir("backup-unreadable-registry"));
        let (root, id) = seeded_project("backup-unreadable-origin");
        let root = Owned(root);
        let copy = Owned(temp_dir("backup-unreadable-copy"));
        std::fs::create_dir_all(copy.0.join(store::DIR)).unwrap();
        std::fs::copy(
            root.0.join(store::DIR).join(store::LOG),
            copy.0.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        note(&registry.0, &id, sighting(&root.0));
        note(&registry.0, &id, sighting(&copy.0));
        std::fs::write(copy.0.join(store::DIR).join(store::LOG), b"invalid event\n").unwrap();
        let before = std::fs::read(registry.0.join(FILE)).unwrap();
        assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
        std::fs::remove_dir_all(&root.0).unwrap();
        let destination = Owned(temp_dir("backup-unreadable-destination"));
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || { panic!("an unreadable known tree must refuse before publication") }
        )
        .is_err());
        assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), before);
    }

    #[test]
    fn backup_and_recovery_refuse_an_unsupported_registry_version() {
        let registry = Owned(temp_dir("backup-newer-registry"));
        std::fs::create_dir_all(&registry.0).unwrap();
        let bytes = br#"{"version":99,"projects":{}}"#;
        std::fs::write(registry.0.join(FILE), bytes).unwrap();
        let (root, id) = seeded_project("backup-newer-origin");
        let root = Owned(root);
        let destination = Owned(temp_dir("backup-newer-destination"));
        assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || { panic!("an unsupported registry must refuse before publication") }
        )
        .is_err());
        assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), bytes);
    }

    #[test]
    fn backup_registry_refuses_unknown_fields_without_overwriting() {
        let registry = Owned(temp_dir("backup-unknown-fields-registry"));
        std::fs::create_dir_all(&registry.0).unwrap();
        let (root, id) = seeded_project("backup-unknown-fields-origin");
        let root = Owned(root);
        let destination = Owned(temp_dir("backup-unknown-fields-destination"));
        let cases = [
            serde_json::json!({
                "version": VERSION,
                "projects": {},
                "extension": true,
            }),
            serde_json::json!({
                "version": VERSION,
                "projects": {
                    "another-project": {
                        "path": "unavailable-project",
                        "extension": true,
                    },
                },
            }),
        ];
        for registry_data in cases {
            let bytes = serde_json::to_vec(&registry_data).unwrap();
            std::fs::write(registry.0.join(FILE), &bytes).unwrap();
            assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
            assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), bytes);
            assert!(publish_recovery_in(
                &registry.0,
                &id,
                &destination.0,
                &recovery_lane_roots(&destination.0),
                || panic!("unknown registry fields must refuse before publication"),
            )
            .is_err());
            assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), bytes);
        }
    }

    #[test]
    fn backup_registry_preserves_legacy_string_entries() {
        let registry = Owned(temp_dir("backup-legacy-registry"));
        std::fs::create_dir_all(&registry.0).unwrap();
        let (root, id) = seeded_project("backup-legacy-origin");
        let root = Owned(root);
        for version in [1, VERSION] {
            let projects = BTreeMap::from([
                (id.clone(), root.0.to_string_lossy().into_owned()),
                ("other-project".into(), "legacy-other-project".into()),
            ]);
            let bytes = serde_json::to_vec(&serde_json::json!({
                "version": version,
                "projects": projects,
            }))
            .unwrap();
            std::fs::write(registry.0.join(FILE), bytes).unwrap();
            backup_origin_in(&registry.0, &id, &root.0).unwrap();
            let restored = read_strict(&registry.0.join(FILE)).unwrap();
            assert_eq!(
                restored.get("other-project").unwrap().path,
                "legacy-other-project"
            );
            assert!(crate::anchor::same_folder(
                Path::new(&restored.get(&id).unwrap().path),
                &root.0
            ));
        }
    }

    #[test]
    fn backup_registry_refuses_an_event_log_larger_than_the_file_limit() {
        let registry = Owned(temp_dir("backup-large-log-registry"));
        let (root, id) = seeded_project("backup-large-log-origin");
        let root = Owned(root);
        note(&registry.0, &id, sighting(&root.0));
        let before = std::fs::read(registry.0.join(FILE)).unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(root.0.join(store::DIR).join(store::LOG))
            .unwrap();
        file.set_len(256 * 1024 * 1024 + 1).unwrap();
        drop(file);
        assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
        let destination = Owned(temp_dir("backup-large-log-destination"));
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || panic!("an oversized known event log must refuse before publication"),
        )
        .is_err());
        assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn backup_registry_refuses_nonregular_event_logs_without_blocking() {
        use std::process::{Command, Stdio};
        const CHILD_ROOT: &str = "VIVAC_BACKUP_REGISTRY_FIFO_ROOT";
        const CHILD_REGISTRY: &str = "VIVAC_BACKUP_REGISTRY_FIFO_STORE";
        const CHILD_ID: &str = "VIVAC_BACKUP_REGISTRY_FIFO_ID";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            let root = PathBuf::from(root);
            let registry = PathBuf::from(std::env::var_os(CHILD_REGISTRY).unwrap());
            let id = std::env::var(CHILD_ID).unwrap();
            let before = std::fs::read(registry.join(FILE)).unwrap();
            assert!(backup_origin_in(&registry, &id, &root).is_err());
            let destination = root.join("new-destination");
            assert!(publish_recovery_in(
                &registry,
                &id,
                &destination,
                &recovery_lane_roots(&destination),
                || panic!("a nonregular known event log must refuse before publication"),
            )
            .is_err());
            assert_eq!(std::fs::read(registry.join(FILE)).unwrap(), before);
            return;
        }
        let registry = Owned(temp_dir("backup-fifo-registry"));
        let (root, id) = seeded_project("backup-fifo-origin");
        let root = Owned(root);
        note(&registry.0, &id, sighting(&root.0));
        let log = root.0.join(store::DIR).join(store::LOG);
        std::fs::remove_file(&log).unwrap();
        assert!(Command::new("mkfifo").arg(log).status().unwrap().success());
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "registry::tests::backup_registry_refuses_nonregular_event_logs_without_blocking",
            ])
            .env(CHILD_ROOT, &root.0)
            .env(CHILD_REGISTRY, &registry.0)
            .env(CHILD_ID, &id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "Nonregular event logs must be refused");
                break;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("The registry reader blocked on a nonregular event log");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn backup_and_recovery_refuse_corrupt_registry_without_overwriting_it() {
        let registry = Owned(temp_dir("backup-corrupt-registry"));
        std::fs::create_dir_all(&registry.0).unwrap();
        let bytes = b"not a registry";
        std::fs::write(registry.0.join(FILE), bytes).unwrap();
        let (root, id) = seeded_project("backup-corrupt-origin");
        let root = Owned(root);
        let destination = Owned(temp_dir("backup-corrupt-destination"));
        assert!(backup_origin_in(&registry.0, &id, &root.0).is_err());
        assert!(publish_recovery_in(
            &registry.0,
            &id,
            &destination.0,
            &recovery_lane_roots(&destination.0),
            || { panic!("a corrupt registry must refuse before publication") }
        )
        .is_err());
        assert_eq!(std::fs::read(registry.0.join(FILE)).unwrap(), bytes);
    }

    /// One more write to an already-seeded tree, the same kind of append a
    /// real command makes (`ops.rs`'s own call, `self.tree.seq` in place of
    /// the fixed `from_seq` here). Takes this tree's own lock, never the
    /// registry's, so it stands in for "the writer's own write" in
    /// `each_writer_lands_its_own_write_and_the_registry_heals_after_contention`.
    fn append_one(root: &Path, from_seq: u64) {
        let mut s = store::Store::open(root.to_path_buf()).unwrap();
        let lock = s.lock_for_write().unwrap();
        s.append(
            &lock,
            crate::lane::MAIN,
            vec![crate::event::Body::NodeNoted {
                node: "t1".into(),
                note: "another write".into(),
            }],
            from_seq,
            false,
        )
        .unwrap();
    }

    /// How many event lines `root`'s own log holds.
    fn event_count(root: &Path) -> usize {
        std::fs::read_to_string(root.join(store::DIR).join(store::LOG))
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
    }

    /// A directory removed when this value is dropped, whether the test
    /// passed or panicked: a trailing `remove_dir_all(...).ok()` only runs
    /// on the way past an assertion that held, so a failing test used to
    /// leave its folders in the system's temporary directory for good.
    struct Owned(std::path::PathBuf);

    impl Drop for Owned {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    /// `relocate`'s own guard for a move made from a copy: the folder the
    /// registry still points at is named, so the refusal can say where the
    /// project does live.
    #[test]
    fn path_elsewhere_names_the_folder_that_still_holds_the_tree() {
        let store_dir = Owned(temp_dir("reg-elsewhere-live-store"));
        let (root, id) = seeded_project("elsewhere-live");
        let root = Owned(root);
        let copy = Owned(temp_dir("reg-elsewhere-live-copy"));
        std::fs::create_dir_all(copy.0.join(store::DIR)).unwrap();
        std::fs::copy(
            root.0.join(store::DIR).join(store::LOG),
            copy.0.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        note(&store_dir.0, &id, sighting(&root.0));

        let elsewhere =
            path_elsewhere(&store_dir.0, &id, &copy.0).expect("the folder on path is still there");

        assert_eq!(
            elsewhere.name.as_deref(),
            root.0.file_name().and_then(|n| n.to_str()),
            "the folder still holding the tree was not named"
        );
    }

    /// Nothing to disagree with: a project this registry has never heard
    /// of cannot say some other folder owns it.
    #[test]
    fn path_elsewhere_answers_nothing_for_a_project_the_registry_never_heard_of() {
        let store_dir = Owned(temp_dir("reg-elsewhere-unknown-store"));
        let (root, id) = seeded_project("elsewhere-unknown");
        let root = Owned(root);

        assert!(
            path_elsewhere(&store_dir.0, &id, &root.0).is_none(),
            "a registry with no entry for this project must not claim one"
        );
    }

    /// The legitimate move: the folder on `path` is gone, so the folder
    /// asking is the only tree left and nothing is left behind by moving
    /// it. The same aliveness question `live_others` already asks of a
    /// copy, which is why both go through `first_event_id` rather than
    /// through whether a path is still spelled the same way.
    #[test]
    fn path_elsewhere_answers_nothing_once_the_folder_on_path_holds_no_tree() {
        let store_dir = Owned(temp_dir("reg-elsewhere-dead-store"));
        let (root, id) = seeded_project("elsewhere-dead");
        let survivor = Owned(temp_dir("reg-elsewhere-survivor"));
        note(&store_dir.0, &id, sighting(&root));

        std::fs::remove_dir_all(&root).unwrap();

        assert!(
            path_elsewhere(&store_dir.0, &id, &survivor.0).is_none(),
            "a folder that no longer holds this tree must not block the one that does"
        );
    }

    /// `f612` once more, at the door `relocate` now reads through: the
    /// folder already on `path`, entered under a second spelling of its
    /// own name, is not another folder.
    #[test]
    fn path_elsewhere_answers_nothing_for_the_folder_on_path_by_another_spelling() {
        let store_dir = Owned(temp_dir("reg-elsewhere-spelling-store"));
        let (root, id) = seeded_project("Elsewhere-Spelling");
        let root = Owned(root);
        note(&store_dir.0, &id, sighting(&root.0));

        let Some(second) = second_spelling(&root.0) else {
            eprintln!(
                "skipped: this platform offers no second spelling of the same folder to test with"
            );
            return;
        };

        assert!(
            path_elsewhere(&store_dir.0, &id, &second).is_none(),
            "a second spelling of the folder already on path read as another folder"
        );
    }

    /// `d600`: the name travels into an agent's context through
    /// `relocate`'s own refusal, so a folder name the guard rejects is
    /// withheld there exactly as it is for a copy.
    #[test]
    fn path_elsewhere_withholds_a_folder_name_the_guard_rejects() {
        let rejected_name = "someone@example.com";
        assert!(
            crate::redact::check_field("project name", rejected_name).is_some(),
            "the guard must actually reject this name, or the test proves nothing"
        );
        let parent = Owned(temp_dir("reg-elsewhere-redacted-parent"));
        std::fs::create_dir_all(&parent.0).unwrap();
        let named = parent.0.join(rejected_name);
        let id = seed_at(&named);
        let store_dir = Owned(temp_dir("reg-elsewhere-redacted-store"));
        let asking = Owned(temp_dir("reg-elsewhere-redacted-asking"));
        note(&store_dir.0, &id, sighting(&named));

        let elsewhere = path_elsewhere(&store_dir.0, &id, &asking.0)
            .expect("the folder on path is still there");

        assert_eq!(
            elsewhere.name, None,
            "a folder name the guard rejects must not reach the caller"
        );
    }

    #[test]
    fn a_fresh_registry_gets_the_project_inserted() {
        let store_dir = temp_dir("reg");
        let (root, id) = seeded_project("proj");

        note(&store_dir, &id, sighting(&root));

        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(
            projects.get(&id).map(|p| p.path.as_str()),
            Some(root.to_string_lossy().as_ref())
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn two_different_projects_both_appear() {
        let store_dir = temp_dir("reg");
        let (root_a, id_a) = seeded_project("proj-a");
        let (root_b, id_b) = seeded_project("proj-b");

        note(&store_dir, &id_a, sighting(&root_a));
        note(&store_dir, &id_b, sighting(&root_b));

        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(projects.len(), 2);
        assert_eq!(projects.get(&id_a).unwrap().path, root_a.to_string_lossy());
        assert_eq!(projects.get(&id_b).unwrap().path, root_b.to_string_lossy());

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root_a).ok();
        std::fs::remove_dir_all(&root_b).ok();
    }

    #[test]
    fn an_unwritable_store_directory_never_fails_the_caller() {
        // A file where a directory is expected: `create_dir_all` cannot make
        // a directory out of it, and `note` still has to return nothing to
        // panic on.
        let blocked = temp_dir("blocked");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let (root, id) = seeded_project("proj");

        note(&blocked, &id, sighting(&root));

        std::fs::remove_file(&blocked).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// The one thing `note` cannot do and `record_move` exists for: `path`
    /// moves even while the folder already on file still shows a live
    /// tree. `note`'s own `decide` would read that as a copy and leave
    /// `path` exactly where it was -- `a_second_folder_with_the_same_first_event_is_a_copy`,
    /// above, is that behaviour, pinned on purpose. `record_move` never
    /// asks the question.
    #[test]
    fn record_move_points_path_at_the_destination_even_though_the_origin_still_shows_a_tree() {
        let store_dir = temp_dir("reg-move");
        let (origin, id) = seeded_project("move-origin");
        let destination = temp_dir("move-destination");
        note(&store_dir, &id, sighting(&origin));

        record_move(&store_dir, &id, sighting(&destination)).unwrap();

        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(
            projects.get(&id).unwrap().path,
            destination.to_string_lossy(),
            "record_move must not read a live origin as reason to call this a copy"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&origin).ok();
    }

    /// `note`'s whole contract is that it never fails its caller. This is
    /// the opposite contract, on purpose: `relocate` has nothing durable
    /// left to point at the tree once its own log is gone, so a caller
    /// that cannot tell this write failed has no way to roll back.
    #[test]
    fn record_move_fails_the_caller_when_the_store_directory_cannot_be_written() {
        let blocked = temp_dir("move-blocked");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let (root, id) = seeded_project("move-blocked-proj");

        let result = record_move(&blocked, &id, sighting(&root));

        assert!(
            result.is_err(),
            "a blocked store directory must fail record_move"
        );

        std::fs::remove_file(&blocked).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_nonexistent_store_directory_never_fails_the_caller() {
        let store_dir = temp_dir("does-not-exist-yet");
        let (root, id) = seeded_project("proj");

        note(&store_dir, &id, sighting(&root));
        assert!(store_dir.join(FILE).exists());

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn garbage_in_projects_never_fails_the_caller_and_gets_replaced() {
        let store_dir = temp_dir("reg");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::write(store_dir.join(FILE), b"not json at all").unwrap();
        let (root, id) = seeded_project("proj");

        note(&store_dir, &id, sighting(&root));

        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(projects.get(&id).unwrap().path, root.to_string_lossy());

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn root_of_answers_a_noted_project_and_none_for_an_unknown_key() {
        let store_dir = temp_dir("reg");
        let (root, id) = seeded_project("proj");

        note(&store_dir, &id, sighting(&root));

        assert_eq!(root_of(&store_dir, &id), Some(root.clone()));
        assert_eq!(root_of(&store_dir, "01nosuchprojectaaaaaaaaaaa"), None);

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// `f722`/`d881`: this was `two_writers_do_not_lose_a_project`, and it
    /// demanded that all eight threads land in the registry while still
    /// racing for its lock -- a guarantee `note` never gave. `note` gives up
    /// on `LOCK_WAIT` (one second) on purpose, because the registry is a
    /// comfort re-noted on every command (`main.rs` calls it once at the
    /// start of nearly every one), so a note missed under contention heals
    /// on that project's own next write. Eight threads fighting over one
    /// lock file can pass a second on a loaded machine, and the old test
    /// failed there occasionally, pointing at a loss that was never real.
    /// What this checks instead is the guarantee the design does make: a
    /// writer's own write to its own tree never waits on the registry's
    /// lock and always lands, and once the contention is over, one more
    /// write per project -- run here sequentially, the way a following
    /// command would run it for real -- always leaves it noted.
    #[test]
    fn each_writer_lands_its_own_write_and_the_registry_heals_after_contention() {
        let store_dir = temp_dir("reg-race");
        std::fs::create_dir_all(&store_dir).unwrap();
        let projects: Vec<(std::path::PathBuf, String)> = (0..8)
            .map(|i| seeded_project(&format!("race-{i}")))
            .collect();
        std::thread::scope(|s| {
            for (root, id) in &projects {
                let dir = store_dir.clone();
                s.spawn(move || {
                    // The write itself: contended only on its own tree's
                    // lock, never on the registry's.
                    append_one(root, 1);
                    // The registry note a real command makes right after,
                    // which is what is allowed to be lost under load.
                    note(&dir, id, sighting(root));
                });
            }
        });
        for (root, id) in &projects {
            assert_eq!(
                event_count(root),
                2,
                "writer for {id} lost its own write under registry contention"
            );
        }
        for (root, id) in &projects {
            note(&store_dir, id, sighting(root));
        }
        let noted = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(
            noted.len(),
            8,
            "a project never healed into the registry once the contention was over"
        );
        std::fs::remove_dir_all(&store_dir).ok();
        for (root, _) in &projects {
            std::fs::remove_dir_all(root).ok();
        }
    }

    #[test]
    fn the_registry_is_never_left_half_written() {
        // The torn read `f603` names: a reader that opens the file between
        // truncate and write parses an empty registry and answers that the
        // machine knows no projects at all. With a rename there is no such
        // window: the file is either the old one or the new one.
        let store_dir = temp_dir("reg-torn");
        let (root, id) = seeded_project("torn");
        note(&store_dir, &id, sighting(&root));
        let before = std::fs::read(store_dir.join(FILE)).unwrap();
        let (root2, id2) = seeded_project("torn2");
        let reader = {
            let dir = store_dir.clone();
            std::thread::spawn(move || {
                let mut empty = 0;
                for _ in 0..2_000 {
                    if let Ok(t) = std::fs::read_to_string(dir.join(FILE)) {
                        if serde_json::from_str::<OnDisk>(&t)
                            .map(|c| c.projects.is_empty())
                            .unwrap_or(true)
                        {
                            empty += 1;
                        }
                    }
                }
                empty
            })
        };
        // Alternating the lane keeps every one of these 200 rounds a real
        // write -- copy detection (`t594` §4.7) would otherwise turn a
        // second root noted for the same project into a no-op, and the
        // reader above would never see a rename at all. The lane, not
        // `repos`: every command `main.rs` runs passes one, and `repos`
        // has no production caller yet, so alternating that would stress
        // a write nothing real makes.
        let lane_a_dir = temp_dir("torn-lane-a");
        let lane_b_dir = temp_dir("torn-lane-b");
        for i in 0..200 {
            // Same lane id every round, its folder flipped back and forth:
            // `lanes` only ever grows, so alternating the id instead would
            // stop writing the moment both ids had been seen once each.
            let dir = if i % 2 == 0 { &lane_a_dir } else { &lane_b_dir };
            note(
                &store_dir,
                &id2,
                Sighting {
                    root: &root2,
                    lane: Some(("lane-torn", dir)),
                    repos: None,
                },
            );
        }
        assert_eq!(reader.join().unwrap(), 0, "a reader saw an empty registry");
        assert!(!before.is_empty());
        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&root2).ok();
    }

    #[test]
    fn a_version_1_file_is_read_and_rewritten_as_version_2() {
        let store_dir = temp_dir("reg-v1");
        std::fs::create_dir_all(&store_dir).unwrap();
        let id_a = "01aaaaaaaaaaaaaaaaaaaaaaaa";
        let id_b = "01bbbbbbbbbbbbbbbbbbbbbbbb";
        std::fs::write(
            store_dir.join(FILE),
            format!(r#"{{"version":1,"projects":{{"{id_a}":"/old/a","{id_b}":"/old/b"}}}}"#),
        )
        .unwrap();
        let new_root = std::path::PathBuf::from("/new/a");

        note(&store_dir, id_a, sighting(&new_root));

        let text = std::fs::read_to_string(store_dir.join(FILE)).unwrap();
        let on_disk: OnDisk = serde_json::from_str(&text).unwrap();
        assert_eq!(on_disk.version, VERSION);
        assert_eq!(on_disk.projects.len(), 2);
        match &on_disk.projects[id_a] {
            Entry::V2(p) => assert_eq!(p.path, new_root.to_string_lossy()),
            Entry::V1(_) => panic!("id_a is still a bare string after the rewrite"),
        }
        match &on_disk.projects[id_b] {
            Entry::V2(p) => assert_eq!(p.path, "/old/b"),
            Entry::V1(_) => panic!("id_b is still a bare string after the rewrite"),
        }

        std::fs::remove_dir_all(&store_dir).ok();
    }

    #[test]
    fn nothing_changed_writes_nothing() {
        let store_dir = temp_dir("reg-nothing");
        let (root, id) = seeded_project("nothing");

        note(&store_dir, &id, sighting(&root));
        let before = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();
        note(&store_dir, &id, sighting(&root));
        let after = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();

        assert_eq!(
            before, after,
            "the no-write case is the one that protects the budget"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn copy_of_never_writes() {
        let store_dir = temp_dir("reg-copy-of");
        let (root, id) = seeded_project("copy-of");
        note(&store_dir, &id, sighting(&root));
        let before = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();

        let outcome = copy_of(&store_dir, &id, &root);

        let after = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();
        assert!(matches!(outcome, Noted::Fine));
        assert_eq!(before, after, "copy_of must never write to the registry");

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// The write that would ordinarily clear a stale self-reference --
    /// `apply_sighting` moving `path` onto this very folder, dropping it
    /// from `copies` -- never has to happen for `copy_of` to answer
    /// correctly: it promises to keep working when the registry cannot be
    /// written at all, and a read must never lean on a write it cannot
    /// see has happened.
    #[test]
    fn copy_of_never_names_the_folder_asking_about_itself() {
        let store_dir = temp_dir("reg-self-copy");
        let (original, id) = seeded_project("self-copy-original");
        let copy_root = temp_dir("self-copy-copy");
        std::fs::create_dir_all(copy_root.join(store::DIR)).unwrap();
        std::fs::copy(
            original.join(store::DIR).join(store::LOG),
            copy_root.join(store::DIR).join(store::LOG),
        )
        .unwrap();

        note(&store_dir, &id, sighting(&original));
        // A genuine copy, sighted once: this is what writes `copy_root`
        // into `copies` in the first place.
        note(&store_dir, &id, sighting(&copy_root));

        // The original's own tree is gone, so the write that would move
        // `path` onto `copy_root` and drop it from `copies` never
        // happens -- `copy_of` never writes, whether or not the registry
        // even could.
        std::fs::remove_dir_all(&original).unwrap();

        let outcome = copy_of(&store_dir, &id, &copy_root);
        assert!(
            matches!(outcome, Noted::Fine),
            "a stale self-reference in copies must never name the folder asking about itself"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&copy_root).ok();
    }

    #[test]
    fn a_newer_registry_is_left_alone() {
        let store_dir = temp_dir("reg-newer");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::write(store_dir.join(FILE), br#"{"version":99,"projects":{}}"#).unwrap();
        let before = std::fs::read(store_dir.join(FILE)).unwrap();
        let (root, id) = seeded_project("too-new");

        let outcome = note(&store_dir, &id, sighting(&root));

        let after = std::fs::read(store_dir.join(FILE)).unwrap();
        assert!(matches!(outcome, Noted::Fine));
        assert_eq!(
            before, after,
            "a registry from a newer vivac must not be overwritten"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_second_folder_with_the_same_first_event_is_a_copy() {
        let store_dir = temp_dir("reg-copy");
        let (first, id) = seeded_project("copy-first");
        let second = temp_dir("copy-second");
        // A second, real tree with the very same first event: not a
        // fixture, an actual copy of the first (`d201`).
        std::fs::create_dir_all(second.join(store::DIR)).unwrap();
        std::fs::copy(
            first.join(store::DIR).join(store::LOG),
            second.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        let expected_name = first.file_name().unwrap().to_string_lossy().into_owned();

        note(&store_dir, &id, sighting(&first));
        let outcome = note(&store_dir, &id, sighting(&second));

        match outcome {
            Noted::Copy { first, rest } => {
                assert_eq!(first, Some(expected_name));
                assert!(rest.is_empty());
            }
            Noted::Fine => panic!("a second tree with the same first event is a copy, not a move"),
        }
        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(
            projects.get(&id).unwrap().path,
            first.to_string_lossy(),
            "the registry must keep pointing at the folder already on file"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&first).ok();
        std::fs::remove_dir_all(&second).ok();
    }

    #[test]
    fn a_folder_that_moved_is_not_a_copy() {
        let store_dir = temp_dir("reg-moved");
        let (old_root, id) = seeded_project("moved-from");
        let new_root = temp_dir("moved-to");

        note(&store_dir, &id, sighting(&old_root));
        // The folder moved: nothing is left where it used to be.
        std::fs::remove_dir_all(&old_root).unwrap();
        let outcome = note(&store_dir, &id, sighting(&new_root));

        assert!(matches!(outcome, Noted::Fine));
        let projects = read(&store_dir.join(FILE)).unwrap();
        assert_eq!(projects.get(&id).unwrap().path, new_root.to_string_lossy());

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&new_root).ok();
    }

    #[test]
    fn a_copy_whose_folder_name_the_guard_rejects_is_not_named() {
        let rejected_name = "someone@example.com";
        assert!(
            crate::redact::check_field("project name", rejected_name).is_some(),
            "the guard must actually reject this name, or the test proves nothing"
        );

        let parent = temp_dir("reg-copy-redacted-parent");
        std::fs::create_dir_all(&parent).unwrap();
        let first = parent.join(rejected_name);
        let id = seed_at(&first);
        let second = temp_dir("reg-copy-redacted-second");
        std::fs::create_dir_all(second.join(store::DIR)).unwrap();
        std::fs::copy(
            first.join(store::DIR).join(store::LOG),
            second.join(store::DIR).join(store::LOG),
        )
        .unwrap();
        let store_dir = temp_dir("reg-copy-redacted-store");

        note(&store_dir, &id, sighting(&first));
        let outcome = note(&store_dir, &id, sighting(&second));

        assert!(
            matches!(outcome, Noted::Copy { first: None, rest } if rest.is_empty()),
            "a folder name the guard rejects must not reach the caller"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&parent).ok();
        std::fs::remove_dir_all(&second).ok();
    }

    #[test]
    fn lanes_learn_from_whoever_runs_a_command() {
        let store_dir = temp_dir("reg-lanes");
        let (root, id) = seeded_project("lanes");
        let lane_a_dir = temp_dir("lane-a");
        let lane_b_dir = temp_dir("lane-b");

        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: Some(("lane-a", &lane_a_dir)),
                repos: None,
            },
        );
        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: Some(("lane-b", &lane_b_dir)),
                repos: None,
            },
        );

        let projects = read(&store_dir.join(FILE)).unwrap();
        let project = projects.get(&id).unwrap();
        assert_eq!(
            project.lanes.get("lane-a").map(String::as_str),
            Some(lane_a_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            project.lanes.get("lane-b").map(String::as_str),
            Some(lane_b_dir.to_string_lossy().as_ref())
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// It is checked when read, never stored, and the lane is never
    /// removed: its history stays (`d33`).
    #[test]
    fn a_lane_whose_folder_is_gone_is_known_to_be_gone_and_is_not_removed() {
        let store_dir = temp_dir("reg-missing-folder");
        let (root, id) = seeded_project("missing-folder");
        let live_dir = temp_dir("lane-live");
        std::fs::create_dir_all(&live_dir).unwrap();
        let gone_dir = temp_dir("lane-gone");

        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: Some(("live", &live_dir)),
                repos: None,
            },
        );
        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: Some(("gone", &gone_dir)),
                repos: None,
            },
        );

        assert_eq!(
            lanes_with_missing_folder(&store_dir, &id),
            vec!["gone".to_string()],
            "only the lane whose folder does not exist should come back"
        );

        let projects = read(&store_dir.join(FILE)).unwrap();
        let project = projects.get(&id).unwrap();
        assert!(
            project.lanes.contains_key("gone"),
            "a folder that is gone must not erase the lane's own history"
        );
        assert!(
            project.lanes.contains_key("live"),
            "a live lane is unaffected by another one's missing folder"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&live_dir).ok();
    }

    /// A second, independent spelling of `p`'s own folder name -- every
    /// ASCII letter's case swapped -- answered rather than assumed, so a
    /// caller with nothing to swap (a name with no letters at all) skips
    /// its own test with a reason instead of silently comparing a path
    /// against itself. Windows only: case is what `f612` was actually
    /// caught by, and this crate makes no claim about case on a
    /// filesystem where it is significant.
    #[cfg(windows)]
    fn second_spelling(p: &Path) -> Option<PathBuf> {
        let name = p.file_name()?.to_str()?;
        let other: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_uppercase() {
                    c.to_ascii_lowercase()
                } else if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect();
        (other != name).then(|| p.with_file_name(other))
    }

    #[cfg(not(windows))]
    fn second_spelling(_p: &Path) -> Option<PathBuf> {
        None
    }

    /// The second harm `f612` did here and not in `ops::repo_at`: a false
    /// `Noted::Copy` returns before `try_note` ever reaches
    /// `apply_sighting`, so a sighting from the second spelling taught the
    /// registry nothing at all -- not just "no copy", the lane it carried
    /// went with it, in silence.
    #[test]
    fn a_folder_reached_by_two_spellings_still_gets_its_lane_recorded() {
        let store_dir = temp_dir("reg-spelling-lane");
        let (root, id) = seeded_project("Spelling");
        let lane_dir = temp_dir("spelling-lane-dir");

        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: Some(("lane-a", &lane_dir)),
                repos: None,
            },
        );

        let Some(second) = second_spelling(&root) else {
            eprintln!(
                "skipped: this platform offers no second spelling of the same folder to test with"
            );
            std::fs::remove_dir_all(&store_dir).ok();
            std::fs::remove_dir_all(&root).ok();
            return;
        };

        note(
            &store_dir,
            &id,
            Sighting {
                root: &second,
                lane: Some(("lane-b", &lane_dir)),
                repos: None,
            },
        );

        let projects = read(&store_dir.join(FILE)).unwrap();
        let project = projects.get(&id).unwrap();
        assert!(
            project.lanes.contains_key("lane-b"),
            "the second spelling's own sighting never reached the registry: {:?}",
            project.lanes
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// `unchanged`'s own comparison, not `decide`'s: the folder already on
    /// `path` re-entered under a second spelling must read as unchanged,
    /// or every differently-cased command run in it would rewrite the
    /// registry for nothing -- exactly the write budget
    /// `nothing_changed_writes_nothing` already guards, a second spelling
    /// standing in for a second, identical call.
    #[test]
    fn same_folder_by_two_spellings_writes_nothing_the_second_time() {
        let store_dir = temp_dir("reg-spelling-unchanged");
        let (root, id) = seeded_project("Spelling-Unchanged");

        note(&store_dir, &id, sighting(&root));
        let before = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();

        let Some(second) = second_spelling(&root) else {
            eprintln!(
                "skipped: this platform offers no second spelling of the same folder to test with"
            );
            std::fs::remove_dir_all(&store_dir).ok();
            std::fs::remove_dir_all(&root).ok();
            return;
        };
        note(&store_dir, &id, sighting(&second));
        let after = std::fs::metadata(store_dir.join(FILE))
            .unwrap()
            .modified()
            .unwrap();

        assert_eq!(
            before, after,
            "a second spelling of the folder already on file must not write the registry again"
        );

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// `resolve`'s own no-match branch, isolated from `store_dir()`: a unit
    /// test cannot set `VIVAC_HOME` without racing every other test in this
    /// process, so this pins the pure half directly (`t594`).
    #[test]
    fn absolute_resolves_dot_dot_lexically_against_the_current_directory() {
        let cwd = std::env::current_dir().unwrap();
        let resolved = absolute(Path::new("../elsewhere"));
        assert!(resolved.is_absolute(), "{resolved:?} is still relative");
        assert_eq!(resolved, cwd.parent().unwrap().join("elsewhere"));
    }

    #[test]
    fn absolute_normalizes_a_path_already_absolute() {
        let messy = std::env::current_dir()
            .unwrap()
            .join("a")
            .join("..")
            .join("b");
        assert_eq!(absolute(&messy), std::env::current_dir().unwrap().join("b"));
    }

    fn sharing_discovery_fixture() -> (Owned, Owned) {
        let registry = Owned(temp_dir("sharing-discovery-registry"));
        let (root, id) = seeded_project("sharing-discovery-tree");
        let root = Owned(root);
        note(
            &registry.0,
            &id,
            Sighting {
                root: &root.0,
                lane: None,
                repos: Some(&["r1".to_owned()]),
            },
        );
        set_name(&registry.0, &id, "Private discovery sentinel");
        (registry, root)
    }

    fn assert_sharing_discovery_is_closed(registry: &Path, root: &Path) {
        let config = root.join(store::DIR).join("config");
        let log = root.join(store::DIR).join(store::LOG);
        let registry_before = std::fs::read(registry.join(FILE)).unwrap();
        let config_before = std::fs::read(&config).ok();
        let log_before = std::fs::read(&log).unwrap();
        let found = sharing_repos(registry, &["r1".to_owned()]);
        assert!(found.is_empty(), "A closed tree was exposed by discovery");
        assert_eq!(std::fs::read(registry.join(FILE)).unwrap(), registry_before);
        assert_eq!(std::fs::read(&config).ok(), config_before);
        assert_eq!(std::fs::read(&log).unwrap(), log_before);
    }

    #[test]
    fn sharing_repos_discovery_omits_closed_trees_without_writes() {
        let (registry, root) = sharing_discovery_fixture();
        let config = root.0.join(store::DIR).join("config");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
        value["share"] = false.into();
        std::fs::write(&config, serde_json::to_vec(&value).unwrap()).unwrap();
        assert_sharing_discovery_is_closed(&registry.0, &root.0);
    }

    #[test]
    fn sharing_repos_discovery_omits_missing_config_without_regenerating_it() {
        let (registry, root) = sharing_discovery_fixture();
        std::fs::remove_file(root.0.join(store::DIR).join("config")).unwrap();
        assert_sharing_discovery_is_closed(&registry.0, &root.0);
    }

    #[test]
    fn sharing_repos_discovery_keeps_public_trees() {
        let (registry, root) = sharing_discovery_fixture();
        let found = sharing_repos(&registry.0, &["r1".to_owned()]);
        assert_eq!(found.len(), 1);
        assert!(crate::anchor::same_folder(&found[0].root, &root.0));
        assert_eq!(found[0].name.as_deref(), Some("Private discovery sentinel"));
    }

    #[test]
    fn sharing_repos_discovery_omits_invalid_future_and_oversized_config() {
        let (registry, root) = sharing_discovery_fixture();
        let config = root.0.join(store::DIR).join("config");
        let valid = std::fs::read(&config).unwrap();
        let mut future: serde_json::Value = serde_json::from_slice(&valid).unwrap();
        future["version"] = 999.into();
        let mut oversized = valid;
        oversized.resize(64 * 1024 + 1, b' ');
        for bytes in [
            b"{malformed private sentinel".to_vec(),
            serde_json::to_vec(&future).unwrap(),
            oversized,
        ] {
            std::fs::write(&config, bytes).unwrap();
            assert_sharing_discovery_is_closed(&registry.0, &root.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn sharing_repos_discovery_does_not_open_closed_or_missing_config_logs() {
        use std::process::{Command, Stdio};
        const CHILD_REGISTRY: &str = "VIVAC_SHARING_DISCOVERY_FIFO_REGISTRY";
        if let Some(registry) = std::env::var_os(CHILD_REGISTRY) {
            assert!(sharing_repos(Path::new(&registry), &["r1".to_owned()]).is_empty());
            return;
        }
        for closed in [true, false] {
            let (registry, root) = sharing_discovery_fixture();
            let config = root.0.join(store::DIR).join("config");
            if closed {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
                value["share"] = false.into();
                std::fs::write(&config, serde_json::to_vec(&value).unwrap()).unwrap();
            } else {
                std::fs::remove_file(&config).unwrap();
            }
            let log = root.0.join(store::DIR).join(store::LOG);
            std::fs::remove_file(&log).unwrap();
            assert!(Command::new("mkfifo").arg(log).status().unwrap().success());
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "registry::tests::sharing_repos_discovery_does_not_open_closed_or_missing_config_logs",
                ])
                .env(CHILD_REGISTRY, &registry.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(
                        status.success(),
                        "Discovery must not open a closed tree log"
                    );
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("Discovery opened a log before checking sharing permission");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    #[test]
    fn sharing_repos_discovery_config_reader_is_bounded_and_hides_details() {
        use cap_fs_ext::DirExt;
        let (_registry, root) = sharing_discovery_fixture();
        let directory = crate::artifacts::files::open_root(&root.0).unwrap();
        let store = directory.open_dir_nofollow(store::DIR).unwrap();
        let config = root.0.join(store::DIR).join("config");
        let mut valid = std::fs::read(&config).unwrap();
        valid.resize(64 * 1024, b' ');
        std::fs::write(&config, &valid).unwrap();
        assert!(store::discovery_config_in(&store)
            .unwrap()
            .unwrap()
            .shares());
        valid.push(b' ');
        for bytes in [valid, b"private config sentinel".to_vec()] {
            std::fs::write(&config, bytes).unwrap();
            let error = store::discovery_config_in(&store).unwrap_err();
            assert_eq!(
                error.message(),
                "A local repository source could not be checked."
            );
        }
        std::fs::remove_file(&config).unwrap();
        assert!(store::discovery_config_in(&store).unwrap().is_none());
    }

    #[test]
    fn sharing_repos_discovery_first_event_reader_bounds_only_the_first_line() {
        use cap_fs_ext::DirExt;
        let (_registry, root) = sharing_discovery_fixture();
        let directory = crate::artifacts::files::open_root(&root.0).unwrap();
        let store = directory.open_dir_nofollow(store::DIR).unwrap();
        let log = root.0.join(store::DIR).join(store::LOG);
        let first = std::fs::read(&log).unwrap();
        let identity = discovery_first_event_id(&store).unwrap();
        let mut long_log = first.clone();
        long_log.resize(1024 * 1024, b'x');
        std::fs::write(&log, long_log).unwrap();
        assert_eq!(discovery_first_event_id(&store), Some(identity));
        std::fs::write(&log, &first[..first.len() - 1]).unwrap();
        assert!(discovery_first_event_id(&store).is_none());
        std::fs::write(&log, vec![b' '; 512 * 1024 + 1]).unwrap();
        assert!(discovery_first_event_id(&store).is_none());
    }

    #[test]
    fn sharing_repos_discovery_readers_refuse_hard_linked_files() {
        use cap_fs_ext::DirExt;
        let (_registry, root) = sharing_discovery_fixture();
        let directory = crate::artifacts::files::open_root(&root.0).unwrap();
        let store = directory.open_dir_nofollow(store::DIR).unwrap();
        let config = root.0.join(store::DIR).join("config");
        std::fs::hard_link(&config, root.0.join("config-alias")).unwrap();
        assert_eq!(
            store::discovery_config_in(&store).unwrap_err().message(),
            "A local repository source could not be checked."
        );
        let log = root.0.join(store::DIR).join(store::LOG);
        std::fs::hard_link(&log, root.0.join("events-alias")).unwrap();
        assert!(discovery_first_event_id(&store).is_none());
    }

    /// `sharing_repos`'s own order, pinned directly: `refuse_second_map`
    /// takes the first entry this returns to build its remedy, so which
    /// project comes first decides which name a person is told to
    /// `--join` (`t594`).
    #[test]
    fn sharing_repos_orders_most_shared_first_then_by_name() {
        let store_dir = temp_dir("reg-sharing-order");
        let parent = temp_dir("reg-sharing-order-parent");
        std::fs::create_dir_all(&parent).unwrap();
        let root_beta = parent.join("Beta");
        let root_alpha = parent.join("Alpha");
        let root_two = parent.join("TwoRepos");
        let id_beta = seed_at(&root_beta);
        let id_alpha = seed_at(&root_alpha);
        let id_two = seed_at(&root_two);

        note(
            &store_dir,
            &id_beta,
            Sighting {
                root: &root_beta,
                lane: None,
                repos: Some(&["r1".to_string()]),
            },
        );
        note(
            &store_dir,
            &id_alpha,
            Sighting {
                root: &root_alpha,
                lane: None,
                repos: Some(&["r1".to_string()]),
            },
        );
        note(
            &store_dir,
            &id_two,
            Sighting {
                root: &root_two,
                lane: None,
                repos: Some(&["r1".to_string(), "r2".to_string()]),
            },
        );

        let found = sharing_repos(&store_dir, &["r1".to_string(), "r2".to_string()]);
        let names: Vec<String> = found.into_iter().map(|s| s.name.unwrap()).collect();
        assert_eq!(names, vec!["TwoRepos", "Alpha", "Beta"]);

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&parent).ok();
    }

    /// `init --undo` (`d784`) is `forget`'s one caller: an entry `note`
    /// wrote is gone from the registry once `forget` runs, and asking
    /// again for a project it never heard of is a quiet no-op.
    #[test]
    fn forget_drops_the_entry_note_wrote() {
        let store_dir = temp_dir("reg-forget");
        let (root, id) = seeded_project("forget");
        note(&store_dir, &id, sighting(&root));
        assert!(read(&store_dir.join(FILE)).unwrap().contains_key(&id));

        forget(&store_dir, &id);

        assert!(!read(&store_dir.join(FILE)).unwrap().contains_key(&id));

        std::fs::remove_dir_all(&store_dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn forgetting_an_unknown_project_never_fails_the_caller() {
        let store_dir = temp_dir("reg-forget-unknown");
        forget(&store_dir, "not-a-real-id");
        std::fs::remove_dir_all(&store_dir).ok();
    }

    /// A project whose folder no longer holds a tree with that project's own
    /// first event must not be offered as a `--join` remedy: the folder is
    /// gone, or holds something else now (`t594`).
    #[test]
    fn sharing_repos_drops_a_project_whose_folder_no_longer_holds_that_tree() {
        let store_dir = temp_dir("reg-sharing-dead");
        let (root, id) = seeded_project("sharing-dead");
        note(
            &store_dir,
            &id,
            Sighting {
                root: &root,
                lane: None,
                repos: Some(&["r1".to_string()]),
            },
        );

        std::fs::remove_dir_all(&root).unwrap();

        let found = sharing_repos(&store_dir, &["r1".to_string()]);
        assert!(
            found.is_empty(),
            "a dead folder was still offered as a --join remedy: {found:?}"
        );

        std::fs::remove_dir_all(&store_dir).ok();
    }

    #[test]
    fn a_finished_lane_moves_aside_keeps_its_folder_and_stays_there_when_seen_again() {
        let registry = Owned(temp_dir("finished-lane-registry"));
        let (root, id) = seeded_project("finished-lane-origin");
        let root = Owned(root);
        let lane_dir = Owned(temp_dir("finished-lane-folder"));
        std::fs::create_dir_all(&lane_dir.0).unwrap();
        let lane = "01j00000000000000000000000";
        let seen = || {
            note(
                &registry.0,
                &id,
                Sighting {
                    root: &root.0,
                    lane: Some((lane, &lane_dir.0)),
                    repos: None,
                },
            );
        };
        seen();

        mark_lane_finished(&registry.0, &id, lane, None).unwrap();
        let entry = read(&registry.0.join(FILE)).unwrap().remove(&id).unwrap();
        assert!(!entry.lanes.contains_key(lane));
        assert_eq!(Path::new(&entry.finished_lanes[lane]), lane_dir.0);

        seen();
        let entry = read(&registry.0.join(FILE)).unwrap().remove(&id).unwrap();
        assert!(
            !entry.lanes.contains_key(lane),
            "a sighting made it a lane again"
        );
        assert!(entry.finished_lanes.contains_key(lane));

        mark_lane_reopened(&registry.0, &id, lane).unwrap();
        let entry = read(&registry.0.join(FILE)).unwrap().remove(&id).unwrap();
        assert_eq!(Path::new(&entry.lanes[lane]), lane_dir.0);
        assert!(entry.finished_lanes.is_empty());
    }

    #[test]
    fn a_lane_the_registry_never_saw_is_marked_finished_with_its_folder() {
        let registry = Owned(temp_dir("finished-unseen-registry"));
        let (root, id) = seeded_project("finished-unseen-origin");
        let root = Owned(root);
        note(&registry.0, &id, sighting(&root.0));
        let lane_dir = Owned(temp_dir("finished-unseen-folder"));
        let lane = "01j00000000000000000000001";

        mark_lane_finished(&registry.0, &id, lane, Some(&lane_dir.0)).unwrap();

        let entry = read(&registry.0.join(FILE)).unwrap().remove(&id).unwrap();
        assert!(!entry.lanes.contains_key(lane));
        assert_eq!(Path::new(&entry.finished_lanes[lane]), lane_dir.0);
    }
}
