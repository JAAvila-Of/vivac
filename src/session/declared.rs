//! The end of a turn keeps a lane's declared repositories equal to what
//! its folder holds (`d4453`).
//!
//! `init` declares what a folder holds the day it runs, and the folder
//! changes after: a clone made the next day, a second repository the
//! product grew, one deleted because the work in it ended. Until a new one
//! is declared, a file inside it is matched by its path in the lane instead
//! of by its repository; until a gone one is taken out, the lane keeps
//! recording it as missing. So the `Stop` hook walks the lane's folder,
//! which costs a few directory reads, asks git for the root commit of a
//! repository the lane never declared, and declares the lane again when
//! the two differ.
//!
//! A repository is taken out only on a walk that read every folder it had
//! to: one behind a folder that could not be read is not known to be gone.
//! One taken out that comes back is declared again the next turn, at the
//! cost of one `git`.

use crate::event::Repo;
use crate::ops::Ctx;
use crate::store::Located;

/// The repositories to declare, given what the lane `declared` and the
/// paths walking its folder `found`, or `None` when that would change
/// nothing. A declared repository keeps its root commit, a path that is new
/// gets the one `root_of` finds for it, and with `retry_unrooted` a
/// declared repository that is still there and has none is asked again. A
/// declared repository missing from `found` is taken out when the walk was
/// `whole`, and kept when it was not. Sorted by path, the way `repos::scan`
/// sorts.
pub(crate) fn refreshed(
    declared: &[Repo],
    found: &[String],
    whole: bool,
    retry_unrooted: bool,
    root_of: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<Vec<Repo>> {
    let mut changed = false;
    let mut repos: Vec<Repo> = Vec::new();
    for repo in declared {
        if !found.contains(&repo.path) {
            if whole {
                changed = true;
            } else {
                repos.push(repo.clone());
            }
            continue;
        }
        let mut repo = repo.clone();
        if retry_unrooted && repo.root.is_none() {
            repo.root = root_of(&repo.path);
            changed |= repo.root.is_some();
        }
        repos.push(repo);
    }
    for path in found {
        if declared.iter().any(|r| &r.path == path) {
            continue;
        }
        repos.push(Repo {
            path: path.clone(),
            root: root_of(path),
        });
        changed = true;
    }
    if !changed {
        return None;
    }
    repos.sort_by(|a, b| a.path.cmp(&b.path));
    Some(repos)
}

/// Declares the lane again when its folder no longer holds what it
/// declared. Best effort and silent, the way the rest of the `Stop` hook
/// is: a busy lock or a failed write leaves it for the next turn, and the
/// turn itself never learns of it.
///
/// A lane nobody declared is left alone. Declaring it would be `init`'s
/// first act, and it locks the tree's `config` to versions that read
/// lanes, which is not this hook's to decide.
pub(super) fn refresh(ctx: &mut Ctx, located: &Located, today: &str) {
    let lane = ctx
        .lane
        .clone()
        .unwrap_or_else(|| crate::lane::MAIN.to_string());
    let Some(state) = ctx.tree.lanes.get(&lane) else {
        return;
    };
    if state.name.is_empty() {
        return;
    }
    let declared = state.repos.clone();
    let folder = ctx.lane_dir.clone();
    let walked = crate::repos::walk_folder(&folder);
    let found: Vec<String> = walked
        .paths
        .into_iter()
        .filter(|path| crate::redact::check_field("repository path", path).is_none())
        .collect();

    // A repository whose root commit git could not give -- no commits yet,
    // or git missing -- is asked again once a day for the whole lane, not
    // every turn and not every session: one that stays without commits
    // would otherwise cost a `git` per session for as long as it does.
    let mark = retry_mark(&super::state_key(&located.root, &lane, &None));
    let unrooted = declared
        .iter()
        .any(|r| r.root.is_none() && found.contains(&r.path));
    let stamp = format!("v1 {today}");
    let retry = unrooted && std::fs::read_to_string(&mark).ok().as_deref() != Some(stamp.as_str());
    if retry {
        if let Some(dir) = mark.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        std::fs::write(&mark, &stamp).ok();
    }

    // Git runs here, outside the lock: nobody else waits on it.
    let mut root_of = |path: &str| crate::repos::root_commit(&folder.join(path));
    let Some(repos) = refreshed(&declared, &found, walked.whole, retry, &mut root_of) else {
        return;
    };
    let Ok(mine) = ctx.lock_for_write() else {
        return;
    };
    // Taking the lock may have reloaded the tree. If another process
    // declared this lane in the meantime, what was just worked out no longer
    // starts from what is there, and the next turn starts again.
    let current = ctx.tree.lanes.get(&lane);
    if current.map(|s| &s.repos) == Some(&declared) {
        let name = current.map(|s| s.name.clone()).unwrap_or_default();
        crate::ops::declare_lane(ctx, name, repos).ok();
    }
    if mine {
        ctx.unlock();
    }
}

/// The file that holds the day this lane last asked git again for its
/// repositories with no root commit. Beside the turn's own state, under
/// the same hashed key, so the folder never names a file.
fn retry_mark(key: &str) -> std::path::PathBuf {
    let hash = crate::setup::fnv1a64(key.as_bytes());
    std::env::temp_dir()
        .join("vivac")
        .join(format!("roots-{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(path: &str, root: Option<&str>) -> Repo {
        Repo {
            path: path.to_string(),
            root: root.map(str::to_string),
        }
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn nothing_new_declares_nothing() {
        let mut asked = 0;
        let got = refreshed(
            &[repo("Web", Some("R"))],
            &paths(&["Web"]),
            true,
            true,
            &mut |_| {
                asked += 1;
                None
            },
        );
        assert_eq!(got, None);
        assert_eq!(asked, 0);
    }

    #[test]
    fn a_new_path_is_added_with_its_root() {
        let got = refreshed(
            &[repo("Web", Some("R"))],
            &paths(&["Api", "Web"]),
            true,
            false,
            &mut |p| Some(format!("root-of-{p}")),
        );
        assert_eq!(
            got,
            Some(vec![
                repo("Api", Some("root-of-Api")),
                repo("Web", Some("R"))
            ])
        );
    }

    #[test]
    fn a_vanished_path_is_taken_out_after_a_whole_walk() {
        let got = refreshed(
            &[repo("Api", Some("A")), repo("Web", Some("R"))],
            &paths(&["Web"]),
            true,
            false,
            &mut |_| None,
        );
        assert_eq!(got, Some(vec![repo("Web", Some("R"))]));
        assert_eq!(
            refreshed(&[repo("Web", Some("R"))], &[], true, false, &mut |_| None),
            Some(vec![])
        );
    }

    #[test]
    fn a_vanished_path_is_kept_after_a_walk_that_was_not_whole() {
        let got = refreshed(
            &[repo("Web", Some("R"))],
            &paths(&["Api"]),
            false,
            false,
            &mut |_| Some("A".to_string()),
        );
        assert_eq!(
            got,
            Some(vec![repo("Api", Some("A")), repo("Web", Some("R"))])
        );
        assert_eq!(
            refreshed(&[repo("Web", Some("R"))], &[], false, false, &mut |_| None),
            None
        );
    }

    #[test]
    fn an_unrooted_path_is_retried_only_when_asked() {
        let mut asked = 0;
        let declared = [repo("Web", None)];
        let got = refreshed(&declared, &paths(&["Web"]), true, false, &mut |_| {
            asked += 1;
            Some("R".to_string())
        });
        assert_eq!(got, None);
        assert_eq!(asked, 0);
        let got = refreshed(&declared, &paths(&["Web"]), true, true, &mut |_| {
            Some("R".to_string())
        });
        assert_eq!(got, Some(vec![repo("Web", Some("R"))]));
    }

    #[test]
    fn a_retry_git_still_cannot_answer_declares_nothing() {
        let got = refreshed(
            &[repo("Web", None)],
            &paths(&["Web"]),
            true,
            true,
            &mut |_| None,
        );
        assert_eq!(got, None);
    }

    #[test]
    fn the_result_is_sorted_by_path() {
        let got = refreshed(
            &[repo("b", Some("B"))],
            &paths(&["a", "b", "c"]),
            true,
            false,
            &mut |p| Some(p.to_string()),
        )
        .unwrap();
        let order: Vec<&str> = got.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(order, vec!["a", "b", "c"]);
    }
}
