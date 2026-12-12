//! `vivac setup` — writes what a harness needs, after showing it.
//!
//! `t565` §7, amended by `t579` §4. This module holds what every harness
//! shares: the two roots a harness is set up against, the all-or-nothing
//! commit with its verification and rollback, the confirmation prompt, and
//! the fingerprint that tells an untouched generated file apart from an
//! edited one. `claude_code` is the one harness that exists today, with its
//! own files, its own hook shape and its own rules for "already there"
//! versus "conflict" (`t565` §9 on `INTEGRATION.md`).
//!
//! Not exposed over MCP: setup reforms the environment rather than
//! recording work, which is for whoever has a terminal, the same reason
//! `abandon` and `restore` stay off that server.

mod agents_notice;
mod agents_skill;
mod antigravity;
mod antigravity_user;
mod artifacts_skill;
mod claude_code;
mod claude_user;
mod codex;
mod codex_user;
pub(crate) mod doctor;
mod init;
pub mod json;
mod local_sources;
mod opencode;
mod refresh;
// Setup activation is withheld until native opening safety is verified.
#[allow(dead_code)]
mod opening_bundle;
mod tree;

pub(crate) use claude_code::join_with_and;
pub(crate) use tree::{known_product, shared_repo_names, KnownProduct};

use crate::args::Args;
use crate::failure::Failure;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

/// Every harness `vivac setup` writes for, in the order the advice names them.
pub(crate) const HARNESSES: &[&str] = &["claude-code", "codex", "antigravity", "opencode"];

/// Which harness this run was invoked as, so a command this run proposes
/// is one the person can actually run from where they are (`f714`): the
/// second-map refusal used to name `claude-code` to a person who had
/// typed `codex`, and the flag it proposed that person was refused by
/// name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Harness {
    ClaudeCode,
    Codex,
    Antigravity,
    Opencode,
}

impl Harness {
    /// The word `vivac setup` itself takes.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Opencode => "opencode",
        }
    }

    /// The harness a word of [`HARNESSES`] names.
    pub(super) fn from_word(word: &str) -> Option<Harness> {
        match word {
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "antigravity" => Some(Self::Antigravity),
            "opencode" => Some(Self::Opencode),
            _ => None,
        }
    }
}

/// What a setup run would do in one place, read without writing anything:
/// the answer of the same read each `apply` makes before it decides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pending {
    /// Everything setup writes is there as this version writes it.
    Current,
    /// Setup would add or replace something.
    Writes,
    /// Something is there that setup did not write, and it refuses.
    Conflict,
}

/// Turns what an `apply` reads into a [`Pending`]: a refusal that names a
/// conflict is `Conflict`, any other failure is still a failure.
pub(super) fn pending_of<T>(
    read: Result<T, Failure>,
    nothing_to_write: impl FnOnce(&T) -> bool,
) -> Result<Pending, Failure> {
    match read {
        Ok(found) if nothing_to_write(&found) => Ok(Pending::Current),
        Ok(_) => Ok(Pending::Writes),
        Err(Failure::Model(_)) => Ok(Pending::Conflict),
        Err(other) => Err(other),
    }
}

/// Why the skills in `.agents/skills` stay when `except` is taken off: the
/// other harnesses that read them and are still set up, named. `None` when
/// none is, and the skills go with this one.
pub(super) fn skills_shared_with(here: &Path, except: Harness) -> Option<String> {
    let installed = |harness: Harness| match harness {
        Harness::ClaudeCode => false,
        Harness::Codex => codex::installed(here),
        Harness::Antigravity => antigravity::installed(here),
        Harness::Opencode => opencode::installed(here),
    };
    let still: Vec<&str> = [
        (Harness::Codex, "Codex"),
        (Harness::Antigravity, "Antigravity"),
        (Harness::Opencode, "OpenCode"),
    ]
    .into_iter()
    .filter(|(harness, _)| *harness != except && installed(*harness))
    .map(|(_, name)| name)
    .collect();
    match still.len() {
        0 => None,
        1 => Some(format!("shared with {}, which is still set up", still[0])),
        _ => Some(format!(
            "shared with {}, which are still set up",
            still.join(" and ")
        )),
    }
}

/// The four flags that used to be `setup`'s own, before `d723` piece B gave
/// them to `init`: which tree a folder belongs to reads the same wherever
/// an agent is opened, so it is `init`'s question to answer and not a
/// harness's. Still recognised rather than unknown, in this order, so a
/// script that still passes one is sent to the command that reads it now.
const MOVED_TO_INIT: &[&str] = &["join", "new-tree", "lane-name", "name"];

/// A tombstone for whichever of [`MOVED_TO_INIT`] this run still carries,
/// naming that flag and the harness this run was invoked as (`f714`'s own
/// reason): `None` once none of the four are present, which is every
/// ordinary run.
///
/// Never hand-wrapped (`d792`): `--lane-name` is longer than the other
/// three, and a break placed by hand for the shortest of them ran past 76
/// columns once the flag itself grew (`f724`'s own lesson, measured a
/// second time here). The command line stays whole either way -- it is
/// two commands to paste, not prose.
fn moved_to_init_tombstone(a: &Args, h: Harness) -> Option<Failure> {
    let flag = MOVED_TO_INIT.iter().find(|f| a.has(f))?;
    // `f4259`: three of the four take a value, and `init` refuses them
    // without one, so the command to run shows where it goes.
    let value = match *flag {
        "join" => " <name|path>",
        "lane-name" | "name" => " <name>",
        _ => "",
    };
    let message = format!(
        "  --{flag} is vivac init's, not setup's: which tree this folder belongs to \
         reads the same wherever an agent is opened, so it is not a harness's question \
         to answer.\n\n  Run vivac init --{flag}{value} first, then vivac setup {} here.",
        h.word()
    );
    Some(Failure::Usage(message))
}

thread_local! {
    static IN_REFRESH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the setup now running is one `--refresh` applies. Only
/// [`during_refresh`] sets it, so no flag on the command line can.
fn in_refresh() -> bool {
    IN_REFRESH.with(std::cell::Cell::get)
}

/// Runs `run` with every setup in it knowing `--refresh` called it: each
/// then says what it did and leaves out the text meant for a first run.
fn during_refresh<T>(run: impl FnOnce() -> T) -> T {
    let before = IN_REFRESH.with(|state| state.replace(true));
    let result = run();
    IN_REFRESH.with(|state| state.set(before));
    result
}

/// `text`, unless `--refresh` is applying this setup: what follows a first
/// setup, such as advice and notices, is not repeated for a place that
/// already had one.
pub(super) fn first_run_text(text: impl FnOnce() -> String) -> String {
    if in_refresh() {
        String::new()
    } else {
        text()
    }
}

/// The closing of a setup that wrote: its own `first` line always, and the
/// `rest` paragraphs only on a first run, joined by one blank line.
pub(super) fn written_paragraphs(first: String, rest: impl FnOnce() -> Vec<String>) -> String {
    let mut paragraphs = vec![first];
    if !in_refresh() {
        paragraphs.extend(rest());
    }
    paragraphs.join("\n\n")
}

pub fn dispatch(cwd: &Path, a: &Args) -> Result<i32, Failure> {
    if a.has("refresh") {
        return refresh::run(cwd, a);
    }
    if a.has("dry-run") && a.has("yes") {
        return Err(Failure::usage(
            "--dry-run writes nothing, so there is nothing for --yes to confirm.\n\n  \
             Give one or the other.",
        ));
    }
    if let [first, ..] = a.extra(1) {
        return Err(Failure::usage(format!(
            "setup does not take \"{first}\".\n\n  It takes one word of its own: the harness to set up."
        )));
    }
    let Some(harness) = a.positional(0) else {
        return Err(Failure::usage(
            "vivac setup needs the harness to set up:  vivac setup claude-code\n  \
             It knows claude-code, codex, antigravity and opencode today.",
        ));
    };
    let h = match harness {
        "claude-code" => Harness::ClaudeCode,
        "codex" => Harness::Codex,
        "antigravity" => Harness::Antigravity,
        "opencode" => Harness::Opencode,
        other => {
            return Err(Failure::usage(format!(
                "vivac setup does not know \"{other}\" yet. It knows: {}",
                HARNESSES.join(", ")
            )))
        }
    };
    if let Some(tombstone) = moved_to_init_tombstone(a, h) {
        return Err(tombstone);
    }
    if a.has("user") {
        return match h {
            Harness::ClaudeCode => claude_user::run(a),
            Harness::Codex => codex_user::run(a),
            Harness::Antigravity => antigravity_user::run(a),
            Harness::Opencode => Err(Failure::usage(
                "vivac setup opencode has no --user mode: OpenCode already reads the project \
                 configuration of the parent folder, so run vivac setup opencode in the folder \
                 that holds the tree.",
            )),
        };
    }
    let code = match h {
        Harness::ClaudeCode => claude_code::run(cwd, a),
        Harness::Codex => codex::run(cwd, a),
        Harness::Antigravity => antigravity::run(cwd, a),
        Harness::Opencode => opencode::run(cwd, a),
    }?;
    // Custom agents are the ones a harness keeps in its own files.
    if code == 0
        && !in_refresh()
        && !a.has("undo")
        && !a.has("dry-run")
        && doctor::configured(cwd, h.word())
        && agents_skill::installed(
            cwd,
            match h {
                Harness::ClaudeCode => agents_skill::CLAUDE_LABEL,
                Harness::Codex | Harness::Antigravity | Harness::Opencode => {
                    agents_skill::CODEX_LABEL
                }
            },
        )
    {
        agents_notice::print(cwd);
    }
    Ok(code)
}

/// `vivac init`'s own entry point (`d723` piece A), reached once this run
/// carries at least one of the flags this piece gave `init` -- a bare
/// `vivac init` never reaches here at all (`main.rs`'s own guard). The four
/// checks below are `dispatch`'s own, repeated rather than shared: they
/// name the command that is actually stuck, `vivac init` rather than
/// `vivac setup <harness>`, and `dispatch`'s own copies are already tied to
/// `harness_word`, which `init` has none of to give them.
pub fn init(cwd: &Path, a: &Args) -> Result<i32, Failure> {
    if a.has("dry-run") && a.has("yes") {
        return Err(Failure::usage(
            "--dry-run writes nothing, so there is nothing for --yes to confirm.\n\n  \
             Give one or the other.",
        ));
    }
    if a.has("join") && a.has("new-tree") {
        return Err(Failure::usage(
            "--join joins a tree that already exists, and --new-tree plants a \
             separate one, so they contradict each other.\n\n  Give one or the other.",
        ));
    }
    // `t640`, point 2: `--name` fixes a product's name while planting it for
    // the first time, and both `--join` and `--undo` leave planting out of
    // the run entirely -- one joins a product that already has whatever
    // name it has, the other only takes earlier writes back. Left
    // unchecked, `apply`'s own join branch never reads `--name` at all,
    // which would accept the flag and quietly do nothing with it.
    if a.has("name") && a.has("join") {
        return Err(Failure::usage(
            "--name names a product for the first time, and --join always joins \
             one that already has a name, so they contradict each other.\n\n  \
             Give one or the other.",
        ));
    }
    if a.has("name") && a.has("undo") {
        return Err(Failure::usage(
            "--name names a product while planting it, and --undo only takes \
             earlier writes back, so they contradict each other.\n\n  \
             Give one or the other.",
        ));
    }
    // `f632`: `--join` takes a value, so with nothing after it the parser
    // records the flag as present and its value as absent, and every
    // reader downstream only ever asks for the value -- `opt("join")`,
    // never `has("join")`. Left unchecked, that falls straight through to
    // the plant branch and gives a second tree to someone who asked to
    // join one.
    if a.has("join") && a.opt("join").is_none() {
        return Err(Failure::usage(
            "--join needs the project to join, and nothing followed it. Without \
             that word init plants instead of joining, which is a second tree \
             for a product that already has one.\n\n  \
             vivac init --join <project>",
        ));
    }
    // `t640`, point 3: the same gap `f632` already closed for `--join`.
    if a.has("name") && a.opt("name").is_none() {
        return Err(Failure::usage(
            "--name needs the product's own name, and nothing followed it. \
             Without that word init has nothing to save.\n\n  \
             vivac init --name <name>",
        ));
    }
    init::run(cwd, a)
}

/// The two roots setup writes into (`t579` §4). Claude Code never reads
/// `.claude/settings.json` or `.mcp.json` from a folder above the one it was
/// opened in, so its own files always go in `here`. The tree is shared
/// instead, the same one every other command finds: `tree` is the `.vivac/`
/// found walking up from `here`, or `here` itself when none exists yet, so a
/// fresh project gets one planted right where it is opened.
pub struct Roots {
    pub here: PathBuf,
    pub tree: PathBuf,
    /// `None` when there is no tree yet and `setup` is about to plant one.
    pub located: Option<crate::store::Located>,
}

/// Whether `tree` is the very folder that holds the registry of every tree
/// on the machine (`t565` §7.2): a project's tree living inside that one
/// would mix a project with the registry that lists every project. Shared
/// by [`resolve_roots`] (`init`'s own root, planted or not) and
/// [`resolve_for_setup`] (`setup`'s, which only ever reads one that already
/// exists).
fn refuse_registry_as_tree(tree: &Path) -> Option<Failure> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let is_registry = crate::store::store_dir().is_some_and(|d| canon(&d) == canon(tree));
    is_registry.then(|| registry_refusal(tree))
}

/// Resolves both roots, and refuses if the tree root turns out to be the
/// registry's own folder (`refuse_registry_as_tree`). `init`'s own: a tree
/// this run may be about to plant has nothing at `cwd` yet, so `tree` falls
/// back to `cwd` itself rather than failing the way `store::locate` alone
/// would.
///
/// `store::locate_for_planting`, not `store::locate` (`d734`): a hollow
/// `.vivac/` -- neither a tree nor a lane -- answers "plant here" for
/// `init` specifically, rather than the refusal `store::locate` still
/// raises for every other command (`f719`, unchanged). `init`'s own plan
/// shows the tree above (`above_warning`) and asks before writing, which
/// is what makes this a choice rather than a guess.
pub fn resolve_roots(cwd: &Path) -> Result<Roots, Failure> {
    let located = crate::store::locate_for_planting(cwd)?;
    let tree = located
        .as_ref()
        .map(|l| l.root.clone())
        .unwrap_or_else(|| cwd.to_path_buf());
    if let Some(refusal) = refuse_registry_as_tree(&tree) {
        return Err(refusal);
    }
    Ok(Roots {
        here: cwd.to_path_buf(),
        tree,
        located,
    })
}

/// `setup`'s own roots (`d723` piece B): `setup` never plants, so there is
/// no folder to fall back to the way `resolve_roots` falls back to `cwd`
/// for `init` -- no tree resolvable from here at all is `setup`'s first
/// refusal (`Failure::SetupNoTree`), and a tree that resolves from here
/// without this exact folder being either its own or one of its declared
/// lanes yet is its second (`Failure::not_a_lane_yet`): writing the three
/// pieces there would record them under a lane this folder is not.
///
/// `Located::lane_dir` already answers which folder a lane's own files
/// belong to -- the same folder `find_root` stops the upward walk at, once
/// it carries a `.vivac/` of its own -- so comparing it to `cwd` is the
/// whole check; nothing here reads a repository or a lane's own name.
pub(super) fn resolve_for_setup(cwd: &Path) -> Result<Roots, Failure> {
    let Some(located) = crate::store::locate(cwd)? else {
        return Err(Failure::SetupNoTree);
    };
    if !crate::anchor::same_folder(&located.lane_dir, cwd) {
        return Err(Failure::not_a_lane_yet());
    }
    // `d4462`: installing writes from a finished lane's folder. `--undo`
    // never resolves through here, and still takes it all back.
    crate::ops::refuse_finished_folder(&located)?;
    let tree = located.root.clone();
    if let Some(refusal) = refuse_registry_as_tree(&tree) {
        return Err(refusal);
    }
    Ok(Roots {
        here: cwd.to_path_buf(),
        tree,
        located: Some(located),
    })
}

/// The text `t565` §7.2 refuses with, naming `path`: shared between
/// `resolve_roots`, where `path` is the tree root itself, and
/// [`refuse_home_or_global_store`], where `path` is a `.vivac/` found
/// underneath it (`t579` §4.1).
fn registry_refusal(path: &Path) -> Failure {
    Failure::Model(format!(
        "  {} holds the registry of the trees on this machine, so it cannot\n  \
         hold a tree too. Run setup inside a project.",
        path.display()
    ))
}

/// Two more ways for the roots `resolve_roots` already accepted to still be
/// dangerous to write into, caught by `claude_code::run` before it decides
/// between planting and joining (`t579` §4.1, `f583`, `d584`). It used to be
/// caught by `apply` alone, which is exactly what let `--join` bypass it
/// (`t594`): a guard checked inside one branch is a guard
/// the next branch does not have. Both were reachable under 0.10.0, and
/// `--undo` never calls this: undoing whatever an earlier setup wrote there
/// is always safe, and is the only way out for whoever already fell into
/// either shape.
///
/// - `here` itself is the user's home folder: Claude Code's settings and
///   skills there belong to every project that opens in it, not to this
///   one, and the security pillar forbids setup from writing them there.
/// - `tree`'s own `.vivac/` is the global store: `resolve_roots` only
///   catches the tree root equalling `store_dir()` directly, but `find_root`
///   skips a global store it finds walking up and falls back to `here`, so
///   a global store can also turn up as the `.vivac/` `apply` would plant or
///   reuse right under the current directory.
pub fn refuse_home_or_global_store(roots: &Roots) -> Option<Failure> {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if crate::store::home_dir().is_some_and(|h| canon(&h) == canon(&roots.here)) {
        return Some(Failure::Model(format!(
            "  {} is your home folder. Claude Code's settings and skills here are\n  \
             yours for every project, not this one's, and setup never writes there.\n  \
             Run setup in the folder you open Claude Code in, inside a project.",
            roots.here.display()
        )));
    }
    let vivac_dir = roots.tree.join(crate::store::DIR);
    let is_global_store = crate::registry::marks_global_store(&vivac_dir)
        || crate::store::store_dir().is_some_and(|d| canon(&d) == canon(&vivac_dir));
    if is_global_store {
        return Some(registry_refusal(&vivac_dir));
    }
    None
}

/// The closest strict ancestor of `dir` holding a `.git` entry, folder or
/// worktree file alike -- `dir` itself never counts. Filesystem only: `t579`
/// §4 forbids running git or any other program to answer this.
pub fn git_root_above(dir: &Path) -> Option<PathBuf> {
    let mut d = dir.to_path_buf();
    while d.pop() {
        if d.join(".git").exists() {
            return Some(d);
        }
    }
    None
}

/// What a `PlannedWrite` does to its file.
pub enum Action {
    Write(String),
    /// Removing the file entirely -- an `--undo` that empties a JSON file
    /// out, or a skill no longer wanted. Goes through the same commit as a
    /// write, so it shares its rollback.
    Delete,
}

/// A structural check on a JSON write, run against the file re-read and
/// re-parsed after writing: see [`PlannedWrite::preserved`].
type PreservedCheck = Box<dyn Fn(&json::Value) -> bool>;

/// One file `setup` is about to change, with what was there before so a
/// failed commit can put it back exactly.
pub struct PlannedWrite {
    pub path: PathBuf,
    pub action: Action,
    /// `None` for a file that does not exist yet: rollback removes it
    /// instead of restoring bytes that never existed.
    pub original: Option<Vec<u8>>,
    /// For a JSON write: checked against the file re-read and re-parsed
    /// after writing, in whichever direction this call goes -- a superset
    /// of the original for `apply`, a subsequence of it for `--undo`.
    /// `t565` §7.6's second check, on top of the byte-for-byte one every
    /// write already gets. `None` for the skill file and for every
    /// `Delete`, neither of which this applies to.
    pub preserved: Option<PreservedCheck>,
}

impl PlannedWrite {
    pub fn write(path: PathBuf, content: String, original: Option<Vec<u8>>) -> PlannedWrite {
        PlannedWrite {
            path,
            action: Action::Write(content),
            original,
            preserved: None,
        }
    }

    pub fn delete(path: PathBuf, original: Vec<u8>) -> PlannedWrite {
        PlannedWrite {
            path,
            action: Action::Delete,
            original: Some(original),
            preserved: None,
        }
    }
}

#[cfg(test)]
fn sibling_temp(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

#[derive(Debug)]
struct AtomicWriteError {
    error: std::io::Error,
    published: bool,
    unremoved_temporary: Option<PathBuf>,
}

impl AtomicWriteError {
    fn before_publication(error: std::io::Error) -> Self {
        Self {
            error,
            published: false,
            unremoved_temporary: None,
        }
    }
}

fn unique_temporary(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", crate::id::ulid()));
    path.with_file_name(name)
}

/// Reserves a sibling exclusively. A name already present belongs to someone
/// else, so a failed reservation never removes or opens it for writing.
fn reserve_temporary(
    path: &Path,
    mut candidate: impl FnMut(&Path) -> PathBuf,
) -> std::io::Result<(PathBuf, std::fs::File)> {
    for attempt in 0..8 {
        let temporary = candidate(path);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && attempt < 7 => {}
            Err(error) => return Err(error),
        }
    }
    unreachable!("the last reservation attempt returns its result")
}

/// Writes and syncs an exclusively reserved sibling, closes it, then renames
/// and syncs the parent directory. Failures before rename leave the target
/// untouched; failures after rename report publication so commit restores it.
/// Cleanup removes only the temporary this write successfully reserved.
fn write_atomic(path: &Path, content: &[u8]) -> Result<(), AtomicWriteError> {
    write_atomic_with(path, content, unique_temporary)
}

fn write_atomic_with(
    path: &Path,
    content: &[u8],
    candidate: impl FnMut(&Path) -> PathBuf,
) -> Result<(), AtomicWriteError> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(AtomicWriteError::before_publication)?;
    let (temporary, mut file) =
        reserve_temporary(path, candidate).map_err(AtomicWriteError::before_publication)?;
    let written = file.write_all(content).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| std::fs::rename(&temporary, path)) {
        if let Err(cleanup) = remove_temporary(&temporary) {
            if cleanup.kind() != std::io::ErrorKind::NotFound {
                let reported = std::io::Error::new(
                    error.kind(),
                    format!(
                        "{error}; setup could not remove its owned temporary {} ({cleanup})",
                        temporary.display()
                    ),
                );
                return Err(AtomicWriteError {
                    error: reported,
                    published: false,
                    unremoved_temporary: Some(temporary),
                });
            }
        }
        return Err(AtomicWriteError::before_publication(error));
    }
    #[cfg(test)]
    fail_after_publication(path).map_err(|error| AtomicWriteError {
        error,
        published: true,
        unremoved_temporary: None,
    })?;
    crate::store::sync_dir(parent).map_err(|error| AtomicWriteError {
        error,
        published: true,
        unremoved_temporary: None,
    })
}

fn remove_temporary(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if FAILURE_TEMPORARY_CLEANUP.with(|failure| failure.replace(false)) {
        return Err(std::io::Error::other("injected temporary cleanup failure"));
    }
    std::fs::remove_file(path)
}

#[cfg(test)]
thread_local! {
    static FAILURE_AFTER_PUBLICATION: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    static FAILURE_TEMPORARY_CLEANUP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn fail_after_publication(path: &Path) -> std::io::Result<()> {
    FAILURE_AFTER_PUBLICATION.with(|failure| {
        if failure.borrow().as_deref() == Some(path) {
            failure.replace(None);
            Err(std::io::Error::other("injected directory sync failure"))
        } else {
            Ok(())
        }
    })
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn apply_action(w: &PlannedWrite) -> Result<(), AtomicWriteError> {
    match &w.action {
        Action::Write(content) => write_atomic(&w.path, content.as_bytes()),
        Action::Delete => remove_if_present(&w.path).map_err(AtomicWriteError::before_publication),
    }
}

/// Puts `w` back exactly as it was: whether it was written or deleted makes
/// no difference to undoing it, only what `original` says was there.
fn restore_one(w: &PlannedWrite) -> Result<(), AtomicWriteError> {
    match &w.original {
        Some(bytes) => write_atomic(&w.path, bytes),
        None => remove_if_present(&w.path).map_err(AtomicWriteError::before_publication),
    }
}

fn verify_one(w: &PlannedWrite) -> bool {
    match &w.action {
        Action::Write(content) => {
            let Ok(actual) = std::fs::read(&w.path) else {
                return false;
            };
            if actual != content.as_bytes() {
                return false;
            }
            match &w.preserved {
                Some(check) => std::str::from_utf8(&actual)
                    .ok()
                    .and_then(|s| json::parse(s).ok())
                    .is_some_and(|v| check(&v)),
                None => true,
            }
        }
        Action::Delete => !w.path.exists(),
    }
}

/// Rolls every one of `writes` back, in reverse, and returns failed
/// destinations and any owned temporaries it could not remove. `t565` §7.6:
/// the order matters because a later write can depend on an earlier one
/// existing (a directory it lives in).
///
/// Public so a caller whose own next step fails *after* a successful commit
/// -- planting `.vivac/`, say -- can undo the commit by hand and report it
/// with [`failure_with_rollback`], the same way a failure inside the commit
/// itself does.
pub fn rollback(writes: &[PlannedWrite]) -> Vec<PathBuf> {
    let mut failed = Vec::new();
    for w in writes.iter().rev() {
        if let Err(failure) = restore_one(w) {
            failed.push(w.path.clone());
            if let Some(temporary) = failure.unremoved_temporary {
                failed.push(temporary);
            }
        }
    }
    failed
}

enum Cause {
    Write(std::io::Error),
    Verify,
}

/// The exit-5 text for a rollback that just ran: `clause` names what went
/// wrong, and `unrestored` lists destinations it could not restore and owned
/// temporaries it could not remove -- empty when rollback completed.
pub fn failure_with_rollback(clause: String, unrestored: &[PathBuf]) -> Failure {
    let message = if unrestored.is_empty() {
        format!("{clause}, so setup restored every planned destination\n  it changed.")
    } else {
        let mut m = format!("{clause}, and setup could not restore or remove these files:\n");
        for p in unrestored {
            m.push_str(&format!("      {}\n", p.display()));
        }
        m.push_str("  Check version control for the original contents.");
        m
    };
    Failure::Io(std::io::Error::other(message))
}

fn rollback_failure(path: &Path, cause: Cause, writes: &[PlannedWrite]) -> Failure {
    let unrestored = rollback(writes);
    let clause = match cause {
        Cause::Write(e) => format!("{} could not be written ({e})", path.display()),
        Cause::Verify => format!("{} did not read back as written", path.display()),
    };
    failure_with_rollback(clause, &unrestored)
}

/// Applies every one of `writes`, in order; on any failure to write or to
/// verify, rolls every one of them back and fails instead of leaving a
/// partial result. `t565` §7.6: this is what makes the four pieces all or
/// nothing, the same promise the security pillar was given.
pub fn commit(writes: &[PlannedWrite]) -> Result<(), Failure> {
    for (i, w) in writes.iter().enumerate() {
        if let Err(failure) = apply_action(w) {
            // A failed parent sync follows publication, so this file must be
            // restored too. A failure before rename never changed its target.
            let touched = if failure.published { i + 1 } else { i };
            return Err(rollback_failure(
                &w.path,
                Cause::Write(failure.error),
                &writes[..touched],
            ));
        }
    }
    for w in writes {
        if !verify_one(w) {
            return Err(rollback_failure(&w.path, Cause::Verify, writes));
        }
    }
    Ok(())
}

/// Whether typing `y` or `yes`, in any mix of case, answered a question.
/// Split out so the interpretation has a test that never has to fake a
/// terminal.
pub fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// Prints `prompt`, flushes it out with no line of its own, and reads one
/// line of the answer. Only ever called once a terminal is known to be
/// there -- `--yes` and the no-terminal refusal both skip this entirely.
pub fn ask(prompt: &str) -> bool {
    use std::io::Write;
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    is_yes(&line)
}

pub fn stdin_is_terminal() -> bool {
    std::io::stdin().is_terminal()
}

/// A value repeated into `no_terminal_text`, quoted only when it has a
/// space in it: the same rule the copied command line needs to survive a
/// shell, and no more than that -- an unquoted path or name with none
/// reads back exactly as it was typed.
fn quoted_if_it_has_a_space(value: &str) -> String {
    if value.contains(' ') {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// The flags this run was given, in the fixed order the two commands
/// `no_terminal_text` suggests repeat them in, and only the ones present.
/// `f675`: dropping them used to hand back two bare commands, and running
/// the first one literally -- `vivac setup claude-code --dry-run` -- plans
/// a plant even on a run that asked to `--join` a tree elsewhere. That is
/// not a shorter version of the advice, it is different advice.
fn no_terminal_flags(a: &Args) -> String {
    let mut s = String::new();
    // First, because it is the one flag that decides which of the two
    // sentences below gets built at all (`f718`): dropped, the command
    // this hands back takes the run's own files off nothing and writes
    // them instead, which is the opposite of what was asked.
    if a.has("undo") {
        s.push_str(" --undo");
    }
    if a.has("user") {
        s.push_str(" --user");
    }
    if let Some(v) = a.opt("join") {
        s.push_str(" --join ");
        s.push_str(&quoted_if_it_has_a_space(v));
    }
    if a.has("new-tree") {
        s.push_str(" --new-tree");
    }
    if let Some(v) = a.opt("name") {
        s.push_str(" --name ");
        s.push_str(&quoted_if_it_has_a_space(v));
    }
    if let Some(v) = a.opt("lane-name") {
        s.push_str(" --lane-name ");
        s.push_str(&quoted_if_it_has_a_space(v));
    }
    s
}

/// `f675`: built rather than constant, so the two commands it suggests
/// name the run that is actually stuck rather than a bare plant. The two
/// columns keep the alignment a fixed label already fixes; only what
/// comes after the harness word grows. Moved here from `claude_code.rs`
/// alongside [`Harness`] (`f714`), which is what `codex.rs`'s own copy of
/// this text was missing: the same flags, but for a harness that was
/// never spelled out.
pub(super) fn no_terminal_text(h: Harness, a: &Args) -> String {
    let flags = no_terminal_flags(a);
    let word = h.word();
    // `f718`: `--undo` reached its own question without ever passing here,
    // so a run with nobody to answer printed the question anyway, did
    // nothing and exited 0 -- which a script reads as done. It says
    // "remove" rather than "write" because that is what the run asked for,
    // and a sentence about writing would send the reader to the other door.
    if a.has("undo") {
        return format!(
            "  setup asks before removing anything, and there is no terminal to ask.\n  See what it would remove:  vivac setup {word}{flags} --dry-run\n  Then remove it:            vivac setup {word}{flags} --yes"
        );
    }
    format!(
        "  setup asks before writing, and there is no terminal here to ask.\n  See what it would write:  vivac setup {word}{flags} --dry-run\n  Then write it:            vivac setup {word}{flags} --yes"
    )
}

/// [`no_terminal_text`]'s own mirror for `init` (`d723` piece A): the same
/// two commands, naming `vivac init` rather than a harness word `init` has
/// none of to give.
pub(super) fn init_no_terminal_text(a: &Args) -> String {
    let flags = no_terminal_flags(a);
    if a.has("undo") {
        return format!(
            "  init asks before removing anything, and there is no terminal to ask.\n  See what it would remove:  vivac init{flags} --dry-run\n  Then remove it:            vivac init{flags} --yes"
        );
    }
    format!(
        "  init asks before writing, and there is no terminal here to ask.\n  See what it would write:  vivac init{flags} --dry-run\n  Then write it:            vivac init{flags} --yes"
    )
}

/// 64-bit FNV-1a over `data`. Not a cryptographic hash and not meant to be
/// one: it only has to tell an untouched generated file apart from an
/// edited one, and that is what keeps this from pulling in a dependency
/// (`t565` §7.4).
pub fn fnv1a64(data: &[u8]) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;
    let mut hash = OFFSET_BASIS;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a64_matches_the_reference_vectors() {
        // The two vectors fnvhash.info publishes for FNV-1a/64.
        assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
        assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn is_yes_takes_any_case_of_y_or_yes() {
        for s in ["y", "Y", "yes", "YES", "Yes", "  y  ", "y\n"] {
            assert!(is_yes(s), "{s:?} should count as yes");
        }
        for s in ["n", "no", "", "yep", "sure"] {
            assert!(!is_yes(s), "{s:?} should not count as yes");
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vivac-setup-{name}-{}", crate::id::ulid()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A rename that fails must not leave the temporary behind: it holds the
    /// whole new file, credentials in `env` included, under another name.
    /// A directory where the file should go makes the rename fail on every
    /// platform.
    #[test]
    fn a_failed_rename_leaves_no_temporary_behind() {
        let dir = temp_dir("rename-fails");
        let target = dir.join("settings.json");
        std::fs::create_dir_all(target.join("occupied")).unwrap();
        assert!(write_atomic(&target, b"{\"env\":{}}").is_err());
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![target.file_name().unwrap()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn failed_reservations_preserve_the_original_and_foreign_file_after_eight_attempts() {
        let dir = temp_dir("temporary-collision");
        let target = dir.join("target.txt");
        let occupied = sibling_temp(&target);
        std::fs::write(&target, b"old target").unwrap();
        std::fs::write(&occupied, b"foreign temporary").unwrap();
        let calls = std::cell::Cell::new(0);
        let error = write_atomic_with(&target, b"new target", |_| {
            calls.set(calls.get() + 1);
            occupied.clone()
        })
        .unwrap_err();
        assert_eq!(calls.get(), 8);
        assert_eq!(error.error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(!error.published);
        assert_eq!(std::fs::read(&target).unwrap(), b"old target");
        assert_eq!(std::fs::read(&occupied).unwrap(), b"foreign temporary");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_occupied_temporary_is_skipped_without_touching_it() {
        let dir = temp_dir("temporary-retry");
        let target = dir.join("target.txt");
        let occupied = sibling_temp(&target);
        let reserved = dir.join("reserved.tmp");
        std::fs::write(&target, b"old target").unwrap();
        std::fs::write(&occupied, b"foreign temporary").unwrap();
        let calls = std::cell::Cell::new(0);
        write_atomic_with(&target, b"new target", |_| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                occupied.clone()
            } else {
                reserved.clone()
            }
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(std::fs::read(&occupied).unwrap(), b"foreign temporary");
        assert_eq!(std::fs::read(&target).unwrap(), b"new target");
        assert!(!reserved.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_reservation_preserves_a_foreign_symlink_and_its_target() {
        let dir = temp_dir("temporary-link-collision");
        let target = dir.join("target.txt");
        let occupied = sibling_temp(&target);
        let outside = dir.join("outside.txt");
        std::fs::write(&target, b"old target").unwrap();
        std::fs::write(&outside, b"outside sentinel").unwrap();
        #[cfg(unix)]
        let link = std::os::unix::fs::symlink(&outside, &occupied);
        #[cfg(windows)]
        let link = std::os::windows::fs::symlink_file(&outside, &occupied);
        if let Err(error) = link {
            #[cfg(windows)]
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                eprintln!("File symlink creation unavailable: {error}");
                std::fs::remove_dir_all(dir).unwrap();
                return;
            }
            panic!("symlink creation failed: {error}");
        }
        let error = write_atomic_with(&target, b"new target", |_| occupied.clone()).unwrap_err();
        assert!(!error.published);
        assert_eq!(error.error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"old target");
        assert_eq!(std::fs::read(&outside).unwrap(), b"outside sentinel");
        assert_eq!(std::fs::read_link(&occupied).unwrap(), outside);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unremoved_owned_temporary_is_reported_alongside_rollback() {
        let dir = temp_dir("temporary-cleanup-fails");
        let first = dir.join("first.txt");
        let blocked = dir.join("blocked");
        std::fs::write(&first, b"original first").unwrap();
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("occupied"), b"foreign sentinel").unwrap();
        let writes = vec![
            PlannedWrite::write(
                first.clone(),
                "new first".into(),
                Some(b"original first".to_vec()),
            ),
            PlannedWrite::write(blocked.clone(), "new second".into(), None),
        ];
        FAILURE_TEMPORARY_CLEANUP.with(|failure| failure.set(true));
        let error = commit(&writes).unwrap_err();
        assert_eq!(std::fs::read(&first).unwrap(), b"original first");
        assert_eq!(
            std::fs::read(blocked.join("occupied")).unwrap(),
            b"foreign sentinel"
        );
        let temporary = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("blocked.")
            })
            .unwrap();
        assert_eq!(std::fs::read(&temporary).unwrap(), b"new second");
        let message = error.message();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            message.contains(&temporary.display().to_string()),
            "{message}"
        );
        assert!(
            message.contains("injected temporary cleanup failure"),
            "{message}"
        );
        assert!(
            message.contains("setup restored every planned destination\n  it changed."),
            "{message}"
        );
    }

    #[test]
    fn a_committed_write_leaves_every_file_as_written() {
        let dir = temp_dir("commit-ok");
        let writes = vec![
            PlannedWrite::write(dir.join("a.txt"), "A".to_string(), None),
            PlannedWrite::write(dir.join("b.txt"), "B".to_string(), None),
        ];
        commit(&writes).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "B");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `t565` §11 test 15, and the coordinator's point A: a write that fails
    /// on the second file rolls the first one back too, exactly like a
    /// verification failure would. A directory sitting where the second
    /// file needs to be a file is the fault: `write_atomic`'s rename onto it
    /// fails on every platform this runs on, unlike a permission bit.
    #[test]
    fn a_write_failure_rolls_the_earlier_files_back() {
        let dir = temp_dir("commit-write-fails");
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&first, "original first").unwrap();
        std::fs::create_dir(&second).unwrap(); // the fault

        let writes = vec![
            PlannedWrite::write(
                first.clone(),
                "new first".into(),
                Some(b"original first".to_vec()),
            ),
            PlannedWrite::write(second.clone(), "new second".into(), None),
        ];
        let err = commit(&writes).unwrap_err();
        let msg = err.message();
        assert!(msg.contains("could not be written"), "{msg}");
        assert!(
            msg.contains("setup restored every planned destination\n  it changed."),
            "{msg}"
        );
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "original first");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failure_after_publication_restores_the_published_file_too() {
        let dir = temp_dir("publication-fails");
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&first, b"original first\r\n").unwrap();
        std::fs::write(&second, b"original second\r\n").unwrap();
        let writes = vec![
            PlannedWrite::write(
                first.clone(),
                "new first".into(),
                Some(b"original first\r\n".to_vec()),
            ),
            PlannedWrite::write(
                second.clone(),
                "new second".into(),
                Some(b"original second\r\n".to_vec()),
            ),
        ];
        FAILURE_AFTER_PUBLICATION.with(|failure| failure.replace(Some(second.clone())));
        let error = commit(&writes).unwrap_err();
        assert!(error.message().contains("directory sync failure"));
        assert_eq!(std::fs::read(&first).unwrap(), b"original first\r\n");
        assert_eq!(std::fs::read(&second).unwrap(), b"original second\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_verification_failure_rolls_every_file_back() {
        let dir = temp_dir("commit-verify-fails");
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&first, "original first").unwrap();

        // `commit` only ever writes `content` itself, so the only way to
        // reach the verification path is a write whose declared content
        // does not match what actually lands on disk -- the shape of a
        // `preserved` check failing.
        let writes = vec![
            PlannedWrite::write(
                first.clone(),
                "new first".into(),
                Some(b"original first".to_vec()),
            ),
            PlannedWrite {
                path: second.clone(),
                action: Action::Write("new second".into()),
                original: None,
                preserved: Some(Box::new(|_| false)),
            },
        ];
        let err = commit(&writes).unwrap_err();
        assert!(err.message().contains("did not read back as written"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "original first");
        assert!(
            !second.exists(),
            "a file with no original should be removed"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Point A's other half: `--undo` deleting a file is part of the same
    /// transaction, and a delete that cannot complete rolls a write next to
    /// it back too.
    #[test]
    fn a_failed_delete_rolls_a_sibling_write_back() {
        let dir = temp_dir("commit-delete-fails");
        let written = dir.join("written.txt");
        let undone = dir.join("undone.txt");
        std::fs::write(&written, "original written").unwrap();
        std::fs::create_dir(&undone).unwrap(); // remove_file fails on a directory

        let writes = vec![
            PlannedWrite::write(
                written.clone(),
                "new written".into(),
                Some(b"original written".to_vec()),
            ),
            PlannedWrite::delete(undone.clone(), b"{}".to_vec()),
        ];
        let err = commit(&writes).unwrap_err();
        assert!(
            err.message().contains("could not be written")
                || err.message().contains("Input/output")
        );
        assert_eq!(
            std::fs::read_to_string(&written).unwrap(),
            "original written"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// When rollback itself cannot put a file back, the failure says so and
    /// names it, instead of a false "put back as it was".
    #[test]
    fn an_unrestorable_file_is_named_rather_than_claimed_fixed() {
        let dir = temp_dir("commit-unrestorable");
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        std::fs::write(&second, "second").unwrap();
        // `first`'s rollback target cannot be written to at all: a
        // directory sits where the restored file would need to be.
        std::fs::create_dir(&first).unwrap();

        let writes = vec![
            PlannedWrite::write(
                first.clone(),
                "new first".into(),
                Some(b"original first".to_vec()),
            ),
            PlannedWrite::write(
                second.clone(),
                "new second".into(),
                Some(b"second".to_vec()),
            ),
        ];
        let unrestored = rollback(&writes);
        assert_eq!(unrestored, vec![first.clone()]);

        let msg = failure_with_rollback("something failed".to_string(), &unrestored).message();
        assert!(
            msg.contains("could not restore or remove these files"),
            "{msg}"
        );
        assert!(msg.contains(&first.display().to_string()), "{msg}");
        assert!(msg.contains("version control"), "{msg}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rollback_reports_an_owned_temporary_it_could_not_remove() {
        let dir = temp_dir("rollback-temporary-cleanup-fails");
        let blocked = dir.join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("occupied"), b"foreign sentinel").unwrap();
        let writes = vec![PlannedWrite::write(
            blocked.clone(),
            "new content".into(),
            Some(b"original contents\r\n".to_vec()),
        )];
        FAILURE_TEMPORARY_CLEANUP.with(|failure| failure.set(true));
        let failed = rollback(&writes);
        let temporary = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("blocked.")
            })
            .unwrap();
        assert_eq!(std::fs::read(&temporary).unwrap(), b"original contents\r\n");
        assert_eq!(
            std::fs::read(blocked.join("occupied")).unwrap(),
            b"foreign sentinel"
        );
        let message = failure_with_rollback("rollback failed".into(), &failed).message();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(failed, vec![blocked, temporary.clone()]);
        assert!(
            message.contains(&temporary.display().to_string()),
            "{message}"
        );
        assert!(
            message.contains("could not restore or remove these files"),
            "{message}"
        );
        assert!(
            message.contains("Check version control for the original contents."),
            "{message}"
        );
        assert!(!message.contains("only other copy"), "{message}");
        assert!(!message.contains("keeps no copy"), "{message}");
    }

    #[test]
    fn a_refresh_keeps_the_closing_line_and_drops_the_paragraphs_after_it() {
        let paragraphs = || vec!["one".to_string(), "two".to_string()];
        assert_eq!(
            written_paragraphs("Written.".to_string(), paragraphs),
            "Written.\n\none\n\ntwo"
        );
        let during = during_refresh(|| {
            (
                in_refresh(),
                written_paragraphs("Written.".to_string(), paragraphs),
                first_run_text(|| "advice".to_string()),
            )
        });
        assert_eq!(during, (true, "Written.".to_string(), String::new()));
        assert!(!in_refresh());
        assert_eq!(first_run_text(|| "advice".to_string()), "advice");
    }
}
