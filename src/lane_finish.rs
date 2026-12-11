//! Finishing a lane: choosing the work it closes and closing it.
//!
//! `vivac lane finish [<lane>]` lists what would close and writes nothing;
//! `--yes <code>` closes exactly that list, and only if the code the list
//! printed still matches it (`d4462`). It stays out of MCP (`d4463`).

mod select;
mod unsaved;

use std::path::{Path, PathBuf};

use crate::args::Args;
use crate::event::Kind;
use crate::failure::Failure;
use crate::model::Tree;
use crate::output::outln;
use crate::store::{Located, Store};
use select::Selection;
use unsaved::Unsaved;

const USAGE: &str = "usage: vivac lane finish [<lane>] [--yes <code>]";

/// The kinds of work a finished lane closes, in the order the list shows them.
const KINDS: [Kind; 5] = [
    Kind::Goal,
    Kind::Task,
    Kind::Question,
    Kind::Finding,
    Kind::Assumption,
];

/// `vivac lane finish [<lane>] [--yes <code>]`.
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
    let lane = resolve(&ctx.tree, located, words.first().copied())?;
    refuse(&ctx.tree, root, &lane)?;
    let word = lane_word(&ctx.tree, &lane);
    let folder = folder_of(root, located, &lane);
    let losses = folder
        .as_deref()
        .map(|dir| losses_in(&ctx.tree, &lane, dir))
        .unwrap_or_default();

    let Some(given) = given else {
        let selection = select::select(&ctx.tree, &lane);
        let code = select::code(&lane, &ctx.tree, &selection);
        print_list(&ctx.tree, &word, &selection, &losses, false);
        outln!("  To finish it:  vivac lane finish {word} --yes {code}");
        return Ok(0);
    };
    drop(ctx);

    let mut ctx = crate::ops::Ctx::load_for_write(
        Store::open(root.to_path_buf())?,
        crate::ops::Whose::Resolved(located),
    )?;
    ctx.lock_for_write()?;
    refuse(&ctx.tree, root, &lane)?;
    let selection = select::select(&ctx.tree, &lane);
    let code = select::code(&lane, &ctx.tree, &selection);
    if code != given {
        outln!("  {given} is not the code of what lane {word} would close now. The list now:");
        print_list(&ctx.tree, &word, &selection, &losses, false);
        outln!("  To finish it:  vivac lane finish {word} --yes {code}");
        outln!("  Nothing was closed.");
        return Ok(1);
    }
    crate::ops::finish_lane(&mut ctx, &lane, &selection.close)?;
    let date = ctx.tree.lanes.get(&lane).and_then(|s| s.finished.clone());
    if let Some(dir) = &folder {
        mark_folder(dir, &lane, date)?;
    }
    if let (Some(store_dir), Some(project)) = (
        crate::store::store_dir(),
        crate::store::first_event_id(root),
    ) {
        crate::registry::mark_lane_finished(&store_dir, &project, &lane)?;
    }
    print_list(&ctx.tree, &word, &selection, &losses, true);
    outln!("  To undo it:  vivac lane reopen {word}");
    Ok(0)
}

/// The lane `spec` names: its id, or the name a `lane.declared` gave it.
/// With no `spec`, the lane of the folder the command ran in.
fn resolve(tree: &Tree, located: &Located, spec: Option<&str>) -> Result<String, Failure> {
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
            "  No lane of this tree is called {spec}. Nothing was closed.\n  \
             Every lane and its name:  vivac stack --lanes"
        ))),
        [id] => Ok(id.to_string()),
        ids => {
            let mut m = format!(
                "  More than one lane is called {spec}, so it names none of them. Nothing was closed.\n  \
                 Name the one to finish by its id:"
            );
            for id in ids {
                m.push_str(&format!("\n    vivac lane finish {id}"));
            }
            Err(Failure::Model(m))
        }
    }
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
fn lane_word(tree: &Tree, lane: &str) -> String {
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
fn folder_of(root: &Path, located: &Located, lane: &str) -> Option<PathBuf> {
    let folder = if here(located) == lane {
        Some(located.lane_dir.clone())
    } else {
        let store_dir = crate::store::store_dir()?;
        let project = crate::store::first_event_id(root)?;
        crate::registry::lane_folder(&store_dir, &project, lane)
    };
    folder.filter(|dir| dir.is_dir())
}

/// Writes the date the lane finished into the folder's own `.vivac/lane`,
/// when that file names this lane.
fn mark_folder(dir: &Path, lane: &str, date: Option<String>) -> Result<(), Failure> {
    let vivac_dir = dir.join(crate::store::DIR);
    let Some(mut file) = crate::lane::read(&vivac_dir)? else {
        return Ok(());
    };
    if file.id != lane {
        return Ok(());
    }
    file.finished = date;
    crate::lane::write(&vivac_dir, &file).map_err(Failure::Io)
}

/// One line of what deleting the lane's folder would lose.
struct Loss {
    /// The repository's path relative to the lane's folder, or a site's
    /// folder name.
    name: String,
    /// The repository a site is a worktree of.
    site_of: Option<String>,
    unsaved: Unsaved,
}

/// What each repository the lane declared, and each worktree of those
/// repositories, holds that no other copy has. Asks git.
fn losses_in(tree: &Tree, lane: &str, dir: &Path) -> Vec<Loss> {
    let Some(state) = tree.lanes.get(lane) else {
        return Vec::new();
    };
    let mut losses = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for repo in &state.repos {
        let path = dir.join(&repo.path);
        if !path.is_dir() {
            continue;
        }
        seen.push(path.clone());
        losses.push(Loss {
            name: repo.path.clone(),
            site_of: None,
            unsaved: unsaved::unsaved(&path),
        });
        for site in unsaved::sites_of(&path) {
            if seen
                .iter()
                .any(|known| crate::anchor::same_folder(known, &site))
            {
                continue;
            }
            seen.push(site.clone());
            losses.push(Loss {
                name: site_name(&site),
                site_of: Some(repo.path.clone()),
                unsaved: unsaved::unsaved(&site),
            });
        }
    }
    losses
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
        } => {
            let mut parts = Vec::new();
            if *uncommitted {
                parts.push("uncommitted changes".to_string());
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
fn print_list(tree: &Tree, word: &str, selection: &Selection, losses: &[Loss], past: bool) {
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
        for kind in KINDS {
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
        for loss in losses {
            let text = loss_text(&loss.unsaved);
            match &loss.site_of {
                None => outln!("    {}: {text}", loss.name),
                Some(repo) => outln!("    {}, a worktree of {repo}: {text}", loss.name),
            }
        }
    }
}
