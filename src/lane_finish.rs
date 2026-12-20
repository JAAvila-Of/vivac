//! Finishing a lane: choosing the work it closes and closing it.
//!
//! `vivac lane finish [<lane>]` lists what would close and writes nothing;
//! `--yes <code>` closes exactly that list, and only if the code the list
//! printed still matches it (`d4462`). It stays out of MCP (`d4463`).

mod select;
mod unsaved;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::args::Args;
use crate::event::Body;
use crate::failure::Failure;
use crate::model::Tree;
use crate::output::outln;
use crate::store::{Located, Store};
use select::Selection;
pub(crate) use unsaved::{Ignored, Unsaved};

const USAGE: &str = "usage: vivac lane finish [<lane>] [--keep <id>]... [--yes <code>]";
const REOPEN_USAGE: &str = "usage: vivac lane reopen [<lane>]";

/// What `resolve` says about the command it is resolving a lane for.
struct Verb {
    /// The `vivac lane <word>` that takes the lane.
    word: &'static str,
    /// What was not done when the lane is not found or not named.
    nothing: &'static str,
}

const FINISH: Verb = Verb {
    word: "finish",
    nothing: "closed",
};
const REOPEN: Verb = Verb {
    word: "reopen",
    nothing: "reopened",
};

/// `vivac lane finish [<lane>] [--keep <id>]... [--yes <code>]`.
pub fn finish(root: &Path, located: &Located, a: &Args) -> Result<i32, Failure> {
    let code_at = a.positional_after("yes").filter(|&at| at > 0);
    if a.has("yes") && code_at.is_none() {
        return Err(Failure::usage(
            "--yes takes the code the list printed.\n  \
             To see the list and its code:  vivac lane finish [<lane>]",
        ));
    }
    let words: Vec<&str> = a
        .positionals
        .iter()
        .enumerate()
        .skip(1)
        .filter(|&(at, _)| Some(at) != code_at)
        .map(|(_, word)| word.as_str())
        .collect();
    if words.len() > 1 {
        return Err(Failure::usage(USAGE));
    }
    let given = code_at.and_then(|at| a.positional(at));

    let ctx = crate::ops::Ctx::load(
        Store::open(root.to_path_buf())?,
        crate::ops::Whose::Resolved(located),
    )?;
    refuse_unjoined(&ctx)?;
    let lane = resolve(&ctx.tree, located, words.first().copied(), &FINISH)?;
    refuse(&ctx.tree, root, &lane)?;
    let word = lane_word(&ctx.tree, &lane);
    let keep = kept_by_hand(&ctx.tree, &lane, &a.list("keep"))?;
    let again = again_with(&ctx.tree, &word, &keep);
    let folder = folder_of(root, located, &lane);
    let losses = folder
        .as_deref()
        .map(|dir| losses_in(&ctx.tree, &lane, dir))
        .unwrap_or_default();

    let Some(given) = given else {
        let selection = choose(&ctx, &lane, &keep)?;
        let code = select::code(&lane, &ctx.tree, &selection);
        crate::output::data(|| print_list(&ctx.tree, &word, &selection, &losses, false));
        if !selection.close.is_empty() {
            outln!("  To keep one open:  vivac lane finish {word} --keep <id>");
        }
        outln!("  To finish it:  {again} --yes {code}");
        return Ok(0);
    };
    drop(ctx);

    let mut ctx = crate::ops::Ctx::load_for_write(
        Store::open(root.to_path_buf())?,
        crate::ops::Whose::Resolved(located),
    )?;
    refuse_unjoined(&ctx)?;
    ctx.lock_for_write()?;
    refuse(&ctx.tree, root, &lane)?;
    let keep = kept_by_hand(&ctx.tree, &lane, &a.list("keep"))?;
    let selection = choose(&ctx, &lane, &keep)?;
    let code = select::code(&lane, &ctx.tree, &selection);
    if code != given {
        outln!("  That is not the code of what lane {word} would close now. The list now:");
        crate::output::data(|| print_list(&ctx.tree, &word, &selection, &losses, false));
        outln!("  To finish it:  {again} --yes {code}");
        outln!("  Nothing was closed.");
        return Ok(1);
    }
    crate::ops::finish_lane(&mut ctx, &lane, &selection.close)?;
    // The lane is finished from here on, whatever happens to the two marks
    // below: say so first, and then say which mark is missing.
    print_list(&ctx.tree, &word, &selection, &losses, true);
    outln!("  To undo it:  vivac lane reopen {word}");
    let date = ctx.tree.lanes.get(&lane).and_then(|s| s.finished.clone());
    let mut exit = 0;
    if let Some(dir) = &folder {
        if let Err(why) = mark_folder(dir, &lane, date) {
            outln!(
                "  Lane {word} is finished in the tree, but its folder's .vivac/lane could not\n  \
                 be marked ({why}). To mark it, repair that file, then:\n    \
                 vivac lane reopen {word}  and finish it again"
            );
            exit = 5;
        }
    }
    // Best-effort, the same as every other registry write.
    if let (Some(store_dir), Some(project)) = (
        crate::store::store_dir(),
        crate::store::first_event_id(root),
    ) {
        if crate::registry::mark_lane_finished(&store_dir, &project, &lane, folder.as_deref())
            .is_err()
        {
            outln!(
                "  Lane {word} is finished in the tree, but this machine's registry still lists\n  \
                 it as a working lane. To mark it there:  vivac lane reopen {word}  and finish\n  \
                 it again"
            );
        }
    }
    Ok(exit)
}

/// `vivac lane reopen [<lane>]`: undoes exactly the last finish of a lane.
/// Each node it closed that still stands closed with the lane goes back to the
/// state it had; one that someone moved since stays where it is.
pub fn reopen(root: &Path, located: &Located, a: &Args) -> Result<i32, Failure> {
    if a.has("keep") {
        return Err(Failure::usage(REOPEN_USAGE));
    }
    let words: Vec<&str> = a.positionals.iter().skip(1).map(String::as_str).collect();
    if words.len() > 1 {
        return Err(Failure::usage(REOPEN_USAGE));
    }
    let mut ctx = crate::ops::Ctx::load_for_write(
        Store::open(root.to_path_buf())?,
        crate::ops::Whose::Resolved(located),
    )?;
    // Reopening is the write a finished lane's own folder has to be able to
    // make; nothing else passes (`Ctx::refuse_finished`).
    ctx.reopening();
    refuse_unjoined(&ctx)?;
    let lane = resolve(&ctx.tree, located, words.first().copied(), &REOPEN)?;
    ctx.lock_for_write()?;
    // A finished folder reopens its own lane and writes nothing else.
    if lane != here(located) {
        ctx.refuse_finished()?;
    }
    let word = lane_word(&ctx.tree, &lane);
    // The folder's own mark can outlive the tree's: a backup restored over a
    // reopened lane. Reopening is the way out of that too.
    let marked = here(located) == lane && located.finished().is_some();
    let state = ctx.tree.lanes.get(&lane);
    if !marked && state.is_none_or(|s| s.finished.is_none()) {
        return Err(Failure::Model(format!(
            "  Lane {word} is not finished. Nothing was reopened."
        )));
    }
    let closed: Vec<String> = state.map(|s| s.finished_nodes.clone()).unwrap_or_default();
    let back = crate::ops::restores(&ctx, &lane)?;
    let folder = folder_of(root, located, &lane);
    crate::ops::reopen_lane(&mut ctx, &lane)?;

    outln!("  Lane {word} reopened.");
    if !back.is_empty() {
        outln!("  Back as they were:");
        for r in &back {
            if let Some(n) = ctx.tree.node(&r.node) {
                let state = match &r.until {
                    Some(day) => format!("{} until {day}", n.state.word(n.kind)),
                    None => n.state.word(n.kind).to_string(),
                };
                outln!("      {:<6} {}   ({state})", n.alias(), n.title(&ctx.tree));
            }
        }
    }
    let left: Vec<_> = closed
        .iter()
        .filter(|id| !back.iter().any(|r| &r.node == *id))
        .filter_map(|id| ctx.tree.node(id))
        .collect();
    if !left.is_empty() {
        outln!("  Left as they are, someone changed them since:");
        for n in left {
            outln!("      {:<6} {}", n.alias(), n.title(&ctx.tree));
        }
    }
    let mut exit = 0;
    if let Some(dir) = &folder {
        if let Err(why) = mark_folder(dir, &lane, None) {
            outln!(
                "  Lane {word} is open in the tree, but its folder's .vivac/lane could not be\n  \
                 unmarked ({why}). Repair that file and the folder writes again."
            );
            exit = 5;
        }
    }
    // Best-effort, the same as every other registry write.
    if let (Some(store_dir), Some(project)) = (
        crate::store::store_dir(),
        crate::store::first_event_id(root),
    ) {
        if crate::registry::mark_lane_reopened(&store_dir, &project, &lane).is_err() {
            outln!(
                "  Lane {word} is open in the tree, but this machine's registry still lists it\n  \
                 as finished."
            );
        }
    }
    Ok(exit)
}

/// Refuses a linked worktree that is not a lane yet: anything written from
/// it would first make it one, which nobody listed or asked for.
fn refuse_unjoined(ctx: &crate::ops::Ctx) -> Result<(), Failure> {
    if ctx.lane.is_some() {
        return Ok(());
    }
    Err(Failure::Model(
        "  This folder is a worktree that is not a lane of the tree yet, and finishing\n  \
         from here would make it one first. Nothing was closed.\n  \
         Run it from a lane's own folder, naming the lane:  vivac lane finish <lane>"
            .to_string(),
    ))
}

/// The lane `spec` names: its id, or the name a `lane.declared` gave it.
/// With no `spec`, the lane of the folder the command ran in.
fn resolve(
    tree: &Tree,
    located: &Located,
    spec: Option<&str>,
    verb: &Verb,
) -> Result<String, Failure> {
    let here = here(located);
    let Some(spec) = spec else {
        return Ok(here);
    };
    if spec == here || tree.lanes.contains_key(spec) {
        return Ok(spec.to_string());
    }
    let named: Vec<&String> = tree
        .lanes
        .iter()
        .filter(|(_, state)| state.name == spec)
        .map(|(id, _)| id)
        .collect();
    match named.as_slice() {
        [] => Err(Failure::Model(format!(
            "  No lane of this tree is called {spec}. Nothing was {}.\n  \
             Every lane and its name:  vivac stack --lanes",
            verb.nothing
        ))),
        [id] => Ok(id.to_string()),
        ids => {
            let mut m = format!(
                "  More than one lane is called {spec}, so it names none of them. Nothing was {}.\n  \
                 Name the one to {} by its id:",
                verb.nothing, verb.word
            );
            for id in ids {
                m.push_str(&format!("\n    vivac lane {} {id}", verb.word));
            }
            Err(Failure::Model(m))
        }
    }
}

/// What finishing `lane` closes. The folder a `relocate` left behind holds
/// `main` from the move on: what `main` wrote before the move was written
/// from the tree's own folder and belongs to the product, so it stays open
/// (`d4464`).
pub(crate) fn choose(
    ctx: &crate::ops::Ctx,
    lane: &str,
    keep: &[u64],
) -> Result<Selection, Failure> {
    let mut selection = select::select(&ctx.tree, lane, keep);
    if lane == crate::lane::MAIN && ctx.tree.main_claimed {
        let before = born_before_the_claim(ctx)?;
        selection.close.retain(|num| !before.contains(num));
        selection.kept.retain(|(num, _)| !before.contains(num));
        selection.asked.retain(|num| !before.contains(num));
    }
    Ok(selection)
}

/// The nodes `--keep` names, ascending and once each. One that finishing the
/// lane would not close anyway is refused, saying why: keeping it would do
/// nothing, and a person who typed it expected it to (`d4499`).
fn kept_by_hand(tree: &Tree, lane: &str, typed: &[String]) -> Result<Vec<u64>, Failure> {
    let mut keep = Vec::new();
    for id in typed {
        let node = tree
            .resolve(id)
            .ok_or_else(|| Failure::usage(format!("No such node: {id}.")))?;
        if !select::closes_with(tree, node, lane) {
            let alias = node.alias();
            let born = node.born_lane(tree);
            let why = if born != lane {
                format!(
                    "it was born in lane {}, and only the lane's own work closes with it",
                    select::lane_label(tree, born)
                )
            } else if !select::KINDS.contains(&node.kind) {
                format!("a {} is never closed by finishing a lane", node.kind.word())
            } else {
                "it is not open".to_string()
            };
            return Err(Failure::usage(format!("--keep {alias}: {why}.")));
        }
        keep.push(node.num);
    }
    keep.sort_unstable();
    keep.dedup();
    Ok(keep)
}

/// The command that lists or finishes the lane again with the same `--keep`s,
/// which the code covers: without them it names another list.
fn again_with(tree: &Tree, word: &str, keep: &[u64]) -> String {
    let mut line = format!("vivac lane finish {word}");
    for alias in keep
        .iter()
        .filter_map(|&num| tree.node_by_num(num))
        .map(|n| n.alias())
    {
        line.push_str(" --keep ");
        line.push_str(&alias);
    }
    line
}

/// The nodes created before the first `lane.claimed`.
fn born_before_the_claim(ctx: &crate::ops::Ctx) -> Result<HashSet<u64>, Failure> {
    let (events, _) = ctx.store.read_all()?;
    let mut born = HashSet::new();
    for event in &events {
        match &event.payload {
            Body::LaneClaimed { .. } => break,
            Body::NodeCreated { node, .. } => {
                born.extend(ctx.tree.node(node).map(|n| n.num));
            }
            _ => {}
        }
    }
    Ok(born)
}

/// The lane of the folder the command ran in.
fn here(located: &Located) -> String {
    located
        .lane
        .as_ref()
        .map_or_else(|| crate::lane::MAIN.to_string(), |l| l.id.clone())
}

/// Refuses the lane of the folder that holds the tree, and a lane already
/// finished. Checked again under the write lock.
fn refuse(tree: &Tree, root: &Path, lane: &str) -> Result<(), Failure> {
    let word = lane_word(tree, lane);
    let own = crate::lane::read(&root.join(crate::store::DIR))?
        .map_or_else(|| crate::lane::MAIN.to_string(), |l| l.id);
    if lane == own {
        return Err(Failure::Model(format!(
            "  Lane {word} is the folder that holds the tree: its config and events live\n  \
             there, and deleting it would delete the tree. Nothing was closed.\n  \
             Only a lane that is another folder can be finished."
        )));
    }
    if let Some(date) = tree.lanes.get(lane).and_then(|s| s.finished.as_deref()) {
        return Err(Failure::Model(format!(
            "  Lane {word} was finished on {date}. Nothing was closed.\n  \
             To work in it again:  vivac lane reopen {word}"
        )));
    }
    Ok(())
}

/// How a command line names `lane`: its declared name when that name is
/// its alone, else its id. Quoted when a shell would split it.
pub(crate) fn lane_word(tree: &Tree, lane: &str) -> String {
    let name = tree
        .lanes
        .get(lane)
        .map(|s| s.name.as_str())
        .unwrap_or_default();
    let alone = !name.is_empty() && tree.lanes.values().filter(|s| s.name == name).count() == 1;
    crate::registry::quote_if_needed(if alone { name } else { lane })
}

/// The lane's folder when it still exists: the one the command ran in, or
/// the one the registry last saw for it.
pub(crate) fn folder_of(root: &Path, located: &Located, lane: &str) -> Option<PathBuf> {
    let folder = if here(located) == lane {
        Some(located.lane_dir.clone())
    } else {
        let store_dir = crate::store::store_dir()?;
        let project = crate::store::first_event_id(root)?;
        crate::registry::lane_folder(&store_dir, &project, lane)
            .or_else(|| crate::registry::finished_lane_folder(&store_dir, &project, lane))
    };
    folder.filter(|dir| dir.is_dir())
}

/// Writes the date the lane finished into the folder's own `.vivac/lane`,
/// when that file names this lane. The error says why, in a few words.
fn mark_folder(dir: &Path, lane: &str, date: Option<String>) -> Result<(), String> {
    let vivac_dir = dir.join(crate::store::DIR);
    let file = crate::lane::read(&vivac_dir).map_err(|_| "it cannot be read".to_string())?;
    let Some(mut file) = file else {
        return Ok(());
    };
    if file.id != lane {
        return Ok(());
    }
    file.finished = date;
    // The error's own text can name the folder's absolute path.
    crate::lane::write(&vivac_dir, &file).map_err(|e| format!("it cannot be written: {}", e.kind()))
}

/// One line of what deleting the lane's folder would lose.
pub(crate) struct Loss {
    /// The repository's path relative to the lane's folder, or a site's
    /// folder name.
    pub(crate) name: String,
    /// The repository a site is a worktree of.
    pub(crate) site_of: Option<String>,
    pub(crate) unsaved: Unsaved,
    pub(crate) ignored: Ignored,
}

/// What deleting the lane's folder would lose: each repository and
/// worktree, and what the folder holds outside all of them.
#[derive(Default)]
pub(crate) struct Losses {
    pub(crate) repos: Vec<Loss>,
    /// Relative to the lane's folder, a folder ending in `/`.
    pub(crate) outside: Vec<String>,
}

impl Losses {
    fn is_empty(&self) -> bool {
        self.repos.is_empty() && self.outside.is_empty()
    }
}

/// What each repository the lane declared, and each worktree of those
/// repositories, holds that no other copy has, and what the folder holds
/// outside them. Asks git.
pub(crate) fn losses_in(tree: &Tree, lane: &str, dir: &Path) -> Losses {
    let Some(state) = tree.lanes.get(lane) else {
        return Losses::default();
    };
    // Each place to ask git about: its name, the repository a site is a
    // worktree of, and its folder.
    let mut folders: Vec<(String, Option<String>, PathBuf)> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for repo in &state.repos {
        let path = dir.join(&repo.path);
        if !path.is_dir() {
            continue;
        }
        seen.push(path.clone());
        // Deleting the folder takes a main copy's worktrees with it wherever
        // they are; a worktree held here only shares its repository with the
        // others, which stay where they are.
        let holds_main = crate::anchor::commondir_of(&path).is_some_and(|c| inside(&c, dir));
        folders.push((repo.path.clone(), None, path.clone()));
        for site in unsaved::sites_of(&path) {
            if seen
                .iter()
                .any(|known| crate::anchor::same_folder(known, &site))
                || !(holds_main || inside(&site, dir))
            {
                continue;
            }
            seen.push(site.clone());
            folders.push((site_name(&site), Some(repo.path.clone()), site));
        }
    }
    let (outside, undeclared) = unsaved::outside(dir, &seen);
    for repo in undeclared {
        folders.push((site_name(&repo), None, repo));
    }
    let asked = ask_each(&folders, dir);
    Losses {
        repos: folders
            .into_iter()
            .zip(asked)
            .map(|((name, site_of, _), (unsaved, ignored))| Loss {
                name,
                site_of,
                unsaved,
                ignored,
            })
            .collect(),
        outside: outside.iter().map(|n| shown_name(n)).collect(),
    }
}

/// How many repositories git is asked about at once.
const ASKED_AT_ONCE: usize = 8;

/// What git says of each folder, in the same order. The folders are
/// independent, so a folder with fifty worktrees waits for the slowest few
/// and not for all fifty in a row.
fn ask_each(folders: &[(String, Option<String>, PathBuf)], dir: &Path) -> Vec<(Unsaved, Ignored)> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let answers = std::sync::Mutex::new(Vec::with_capacity(folders.len()));
    std::thread::scope(|scope| {
        for _ in 0..ASKED_AT_ONCE.min(folders.len()) {
            scope.spawn(|| loop {
                let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, _, path)) = folders.get(at) else {
                    break;
                };
                let answer = (unsaved::unsaved(path), ignored_in(path, dir));
                if let Ok(mut answers) = answers.lock() {
                    answers.push((at, answer));
                }
            });
        }
    });
    let mut answers = answers.into_inner().unwrap_or_default();
    answers.sort_by_key(|(at, _)| *at);
    answers.into_iter().map(|(_, answer)| answer).collect()
}

/// What git ignores in `repo`, leaving out the lane's own `.vivac/` when the
/// repository is the lane's folder.
fn ignored_in(repo: &Path, dir: &Path) -> Ignored {
    let skip = crate::anchor::same_folder(repo, dir).then_some(".vivac/");
    match unsaved::ignored(repo, skip) {
        Ignored::Listed { named, build } => Ignored::Listed {
            named: named.iter().map(|n| shown_name(n)).collect(),
            build,
        },
        unknown => unknown,
    }
}

/// A path inside the lane's folder, or a placeholder when the redaction
/// guard rejects it.
fn shown_name(name: &str) -> String {
    match crate::redact::check_field("file name", name) {
        None => name.to_string(),
        Some(_) => "a name the redaction guard holds back".to_string(),
    }
}

/// Whether `path` is `dir` or lies under it.
fn inside(path: &Path, dir: &Path) -> bool {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    path.starts_with(dir)
}

/// A worktree's folder name, or a placeholder when the redaction guard
/// rejects it.
fn site_name(site: &Path) -> String {
    let name = site
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match crate::redact::check_field("worktree name", &name) {
        None if !name.is_empty() => name,
        _ => "a worktree".to_string(),
    }
}

fn loss_text(unsaved: &Unsaved) -> String {
    match unsaved {
        Unsaved::Clean => "nothing a remote does not have".to_string(),
        Unsaved::Unknown => "git could not say".to_string(),
        Unsaved::Work {
            uncommitted,
            unpushed,
            stashed,
        } => {
            let mut parts = Vec::new();
            if *uncommitted {
                parts.push("uncommitted changes".to_string());
            }
            if *stashed {
                parts.push("stashed changes".to_string());
            }
            match unpushed {
                None => parts.push("no remote to compare its commits with".to_string()),
                Some(0) => {}
                Some(1) => parts.push("1 commit on no remote".to_string()),
                Some(n) => parts.push(format!("{n} commits on no remote")),
            }
            parts.join(", ")
        }
    }
}

/// What closes, what stays open and why, and what the folder holds. `past`
/// once it has closed.
fn print_list(tree: &Tree, word: &str, selection: &Selection, losses: &Losses, past: bool) {
    if selection.close.is_empty() {
        if past {
            outln!("  Lane {word} finished, with nothing open to close.");
        } else {
            outln!("  Lane {word} has nothing open to close.");
        }
    } else {
        if past {
            outln!("  Lane {word} finished. Closed with it:");
        } else {
            outln!("  Finishing lane {word} closes, as closed with its lane:");
        }
        for kind in select::KINDS {
            let nodes: Vec<_> = selection
                .close
                .iter()
                .filter_map(|&num| tree.node_by_num(num))
                .filter(|n| n.kind == kind)
                .collect();
            if nodes.is_empty() {
                continue;
            }
            outln!("    {}s", kind.word());
            for n in nodes {
                outln!("      {:<6} {}", n.alias(), n.title(tree));
            }
        }
        let norms = crate::ops::norms_closing_with(tree, &selection.close);
        for line in crate::outcome::expiring_norms_text(&norms, past) {
            outln!("{line}");
        }
    }
    if !selection.asked.is_empty() {
        if past {
            outln!("  Left open, as you asked:");
        } else {
            outln!("  Stays open, as you asked:");
        }
        for n in selection
            .asked
            .iter()
            .filter_map(|&num| tree.node_by_num(num))
        {
            outln!("      {:<6} {}", n.alias(), n.title(tree));
        }
    }
    if !selection.kept.is_empty() {
        if past {
            outln!("  Left open, its work goes on in another lane:");
        } else {
            outln!("  Stays open, its work goes on in another lane:");
        }
        for (num, label) in &selection.kept {
            if let Some(n) = tree.node_by_num(*num) {
                outln!("      {:<6} {}   (in {label})", n.alias(), n.title(tree));
            }
        }
    }
    if !losses.is_empty() {
        outln!("  Deleting its folder would lose:");
        for loss in &losses.repos {
            let text = loss_text(&loss.unsaved);
            match &loss.site_of {
                None => outln!("    {}: {text}", loss.name),
                Some(repo) => outln!("    {}, a worktree of {repo}: {text}", loss.name),
            }
            if let Some(text) = ignored_text(&loss.ignored) {
                outln!("      ignored by git: {text}");
            }
        }
        if !losses.outside.is_empty() {
            outln!(
                "    outside its repositories: {}",
                some_names(&losses.outside)
            );
        }
    }
}

/// How many names a line shows before it counts the rest.
const NAMES_SHOWN: usize = 6;

/// The first few `names`, and how many more there are.
pub(crate) fn some_names(names: &[String]) -> String {
    let mut text = names
        .iter()
        .take(NAMES_SHOWN)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > NAMES_SHOWN {
        text.push_str(&format!(" and {} more", names.len() - NAMES_SHOWN));
    }
    text
}

/// What git ignores, in words, or `None` when it ignores nothing.
fn ignored_text(ignored: &Ignored) -> Option<String> {
    match ignored {
        Ignored::Unknown => Some("git could not say".to_string()),
        Ignored::Listed { named, build } => {
            let build = match build {
                0 => None,
                1 => Some("1 build folder".to_string()),
                n => Some(format!("{n} build folders")),
            };
            match (named.is_empty(), build) {
                (true, None) => None,
                (true, Some(build)) => Some(format!("only {build}, which a build makes again")),
                (false, None) => Some(some_names(named)),
                (false, Some(build)) => Some(format!(
                    "{}; and {build}, which a build makes again",
                    some_names(named)
                )),
            }
        }
    }
}
