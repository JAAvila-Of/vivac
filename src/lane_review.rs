//! Lanes nobody has worked in for a while (`d4503`): which ones, read from
//! the tree alone so the brief can count them without starting `git`.

use std::path::{Path, PathBuf};

use crate::args::Args;
use crate::failure::Failure;
use crate::lane_finish::{Ignored, Losses, Unsaved};
use crate::model::{Tree, DORMANT_DAYS};
use crate::output::outln;
use crate::store::{Located, Store};

const USAGE: &str = "usage: vivac lane review";

/// The lane of the folder that holds the tree: never quiet, since it
/// cannot be finished.
pub(crate) fn own_lane(root: &Path) -> String {
    crate::lane::read(&root.join(crate::store::DIR))
        .ok()
        .flatten()
        .map_or_else(|| crate::lane::MAIN.to_string(), |l| l.id)
}

/// A lane that has gone quiet: no session started, nothing captured and no
/// declaration or reopening in it for [`DORMANT_DAYS`] days, or one whose
/// folder is gone.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct QuietLane {
    pub id: String,
    /// Days since its last session start, capture, declaration or reopening;
    /// `None` when it has recorded none of them.
    pub days: Option<i64>,
    /// The registry no longer finds its folder.
    pub gone: bool,
}

/// The quiet lanes of `tree`, the longest quiet first, and before all of
/// them those that recorded none of those instants. `own` is the lane of
/// the folder that holds the tree, which cannot be finished and so is never
/// listed; a finished lane is never listed either. `gone` names the lanes
/// whose folder is missing, listed whatever their days.
pub(crate) fn quiet_lanes(tree: &Tree, own: &str, now: &str, gone: &[String]) -> Vec<QuietLane> {
    let mut quiet: Vec<QuietLane> = tree
        .lanes
        .iter()
        .filter(|(id, state)| id.as_str() != own && state.finished.is_none())
        .filter_map(|(id, state)| {
            // The latest instant is what counts, so the smallest count.
            let days = [
                &state.last_session_start,
                &state.last_capture,
                &state.last_opened,
            ]
            .into_iter()
            .flatten()
            .filter_map(|at| crate::clock::days_between(at, now))
            .min();
            let gone = gone.iter().any(|g| g == id);
            let quiet = days.is_none_or(|d| d >= DORMANT_DAYS as i64);
            (gone || quiet).then(|| QuietLane {
                id: id.clone(),
                days,
                gone,
            })
        })
        .collect();
    // `None` first, then the most days; the id breaks a tie.
    quiet.sort_by(|a, b| {
        let key = |q: &QuietLane| q.days.map_or(i64::MIN, |d| -d);
        key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id))
    });
    quiet
}

/// The brief's one line for `count` quiet lanes.
pub(crate) fn brief_line(count: usize) -> String {
    let lanes = if count == 1 { "lane" } else { "lanes" };
    format!(
        "  {count} {lanes} quiet for {} days or more:  vivac lane review",
        DORMANT_DAYS
    )
}

/// What `lane review` says of one quiet lane.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Deleting its folder loses nothing.
    Ready,
    /// What deleting its folder would lose, each part a phrase of its own.
    Holding(Vec<String>),
    /// Its folder is gone, so there is nothing left to lose.
    Gone,
}

/// Whether `losses` hold the lane, and with what. Repositories and their
/// worktrees are counted, never commits: worktrees of one repository share
/// the same commits, and adding them up would count one commit many times.
/// What git could not say holds the lane, the same as what it did say.
pub(crate) fn verdict(losses: &Losses) -> Verdict {
    let count = |holds: &dyn Fn(&crate::lane_finish::Loss) -> bool| {
        losses.repos.iter().filter(|l| holds(l)).count()
    };
    let uncommitted = count(&|l| {
        matches!(
            l.unsaved,
            Unsaved::Work {
                uncommitted: true,
                ..
            }
        )
    });
    let stashed = count(&|l| matches!(l.unsaved, Unsaved::Work { stashed: true, .. }));
    let unpushed =
        count(&|l| matches!(l.unsaved, Unsaved::Work { unpushed: Some(n), .. } if n > 0));
    let no_remote = count(&|l| matches!(l.unsaved, Unsaved::Work { unpushed: None, .. }));
    let unknown =
        count(&|l| matches!(l.unsaved, Unsaved::Unknown) || matches!(l.ignored, Ignored::Unknown));
    let ignored: usize = losses
        .repos
        .iter()
        .map(|l| match &l.ignored {
            Ignored::Listed { named, .. } => named.len(),
            Ignored::Unknown => 0,
        })
        .sum();
    let repos = |k: usize| {
        if k == 1 {
            "1 repo".to_string()
        } else {
            format!("{k} repos")
        }
    };
    let mut parts = Vec::new();
    for (k, words) in [
        (uncommitted, "uncommitted changes in"),
        (stashed, "stashed changes in"),
        (unpushed, "commits on no remote in"),
        (no_remote, "no remote in"),
        (unknown, "git did not answer in"),
    ] {
        if k > 0 {
            parts.push(format!("{words} {}", repos(k)));
        }
    }
    match ignored {
        0 => {}
        1 => parts.push("1 path git ignores and does not keep".to_string()),
        k => parts.push(format!("{k} paths git ignores and does not keep")),
    }
    if !losses.outside.is_empty() {
        parts.push(format!(
            "outside git: {}",
            crate::lane_finish::some_names(&losses.outside)
        ));
    }
    if parts.is_empty() {
        Verdict::Ready
    } else {
        Verdict::Holding(parts)
    }
}

/// `vivac lane review`: asks git about each quiet lane and says which can
/// be finished without losing anything and what holds the rest. Writes
/// nothing; the code for `--yes` only ever comes from `lane finish`'s own
/// list, so what closes is what the person saw there.
pub fn review(root: &Path, located: &Located, a: &Args) -> Result<i32, Failure> {
    if a.has("yes") || a.has("keep") || a.positionals.len() > 1 {
        return Err(Failure::usage(USAGE));
    }
    let now = a
        .opt("now")
        .filter(|s| !s.is_empty())
        .map_or_else(crate::clock::now_rfc3339, str::to_string);
    let ctx = crate::ops::Ctx::load(
        Store::open(root.to_path_buf())?,
        crate::ops::Whose::Resolved(located),
    )?;
    let tree = &ctx.tree;
    let gone = crate::brief::gone_lane_ids(root).unwrap_or_default();
    let quiet = quiet_lanes(tree, &own_lane(root), &now, &gone);
    if quiet.is_empty() {
        outln!("  No lane has been quiet for {DORMANT_DAYS} days or more.");
        return Ok(0);
    }
    // A lane with no folder to look in needs no git, so it comes first.
    let mut rows: Vec<(QuietLane, String, Option<PathBuf>)> = quiet
        .into_iter()
        .map(|q| {
            let word = crate::lane_finish::lane_word(tree, &q.id);
            let folder = (!q.gone)
                .then(|| crate::lane_finish::folder_of(root, located, &q.id))
                .flatten();
            (q, word, folder)
        })
        .collect();
    rows.sort_by_key(|(_, _, folder)| folder.is_some());
    let width = rows
        .iter()
        .map(|(_, w, _)| w.chars().count())
        .max()
        .unwrap_or(0);
    let asking = rows.iter().filter(|(_, _, f)| f.is_some()).count();
    if asking > 0 {
        let lanes = if asking == 1 { "lane" } else { "lanes" };
        outln!("  Asking git about {asking} quiet {lanes}, one line each as it answers.");
        outln!();
    }
    let (mut ready, mut holding, mut away) = (0, 0, 0);
    for (q, word, folder) in &rows {
        let open = crate::lane_finish::choose(&ctx, &q.id, &[])?.close.len();
        let verdict = match folder {
            Some(dir) => verdict(&crate::lane_finish::losses_in(tree, &q.id, dir)),
            None if q.gone => Verdict::Gone,
            // The registry never recorded a folder for it on this machine:
            // nothing says it is gone, so nothing says it is safe either.
            None => Verdict::Holding(vec!["its folder is not known here".to_string()]),
        };
        let quiet = match q.days {
            None => "no recorded activity".to_string(),
            Some(1) => "quiet 1 day".to_string(),
            Some(d) => format!("quiet {d} days"),
        };
        let mut facts = format!("{quiet} · {open} open");
        let (label, command) = match &verdict {
            Verdict::Ready => {
                ready += 1;
                ("ready", true)
            }
            Verdict::Gone => {
                away += 1;
                ("gone", true)
            }
            Verdict::Holding(parts) => {
                holding += 1;
                for part in parts {
                    facts.push_str(" · ");
                    facts.push_str(part);
                }
                ("holding", false)
            }
        };
        if command {
            facts.push_str(&format!("      vivac lane finish {word}"));
        }
        outln!("  {label:<9} {word:<width$}   {facts}");
    }
    let mut sums = Vec::new();
    for (n, words) in [
        (ready, "ready to finish"),
        (holding, "holding something"),
        (away, "with its folder gone"),
    ] {
        if n > 0 {
            sums.push(format!("{n} {words}"));
        }
    }
    outln!();
    outln!("  {}.", sums.join(", "));
    outln!("  Each finish shows its list first:  vivac lane finish <lane>");
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane_finish::Loss;
    use crate::model::LaneState;

    fn loss(unsaved: Unsaved, ignored: Ignored) -> Loss {
        Loss {
            name: "Web".to_string(),
            site_of: None,
            unsaved,
            ignored,
        }
    }

    fn built(build: usize) -> Ignored {
        Ignored::Listed {
            named: Vec::new(),
            build,
        }
    }

    fn work(uncommitted: bool, unpushed: Option<usize>) -> Unsaved {
        Unsaved::Work {
            uncommitted,
            unpushed,
            stashed: false,
        }
    }

    #[test]
    fn clean_repos_and_build_folders_only_are_ready() {
        let losses = Losses {
            repos: vec![
                loss(Unsaved::Clean, built(46)),
                loss(Unsaved::Clean, built(0)),
            ],
            outside: Vec::new(),
        };

        assert_eq!(verdict(&losses), Verdict::Ready);
    }

    #[test]
    fn uncommitted_and_unpushed_count_repos_not_commits() {
        let losses = Losses {
            repos: vec![
                loss(work(true, Some(1)), built(0)),
                loss(work(false, Some(1)), built(0)),
                loss(work(false, Some(1)), built(0)),
            ],
            outside: Vec::new(),
        };

        assert_eq!(
            verdict(&losses),
            Verdict::Holding(vec![
                "uncommitted changes in 1 repo".to_string(),
                "commits on no remote in 3 repos".to_string(),
            ])
        );
    }

    #[test]
    fn a_stash_holds_the_lane() {
        let losses = Losses {
            repos: vec![loss(
                Unsaved::Work {
                    uncommitted: false,
                    unpushed: Some(0),
                    stashed: true,
                },
                built(0),
            )],
            outside: Vec::new(),
        };

        assert_eq!(
            verdict(&losses),
            Verdict::Holding(vec!["stashed changes in 1 repo".to_string()])
        );
    }

    #[test]
    fn no_remote_and_unknown_git_hold_with_their_own_words() {
        let losses = Losses {
            repos: vec![
                loss(work(false, None), built(0)),
                loss(Unsaved::Unknown, built(0)),
                loss(Unsaved::Clean, Ignored::Unknown),
            ],
            outside: Vec::new(),
        };

        assert_eq!(
            verdict(&losses),
            Verdict::Holding(vec![
                "no remote in 1 repo".to_string(),
                "git did not answer in 2 repos".to_string(),
            ])
        );
    }

    #[test]
    fn ignored_names_and_outside_paths_hold() {
        let losses = Losses {
            repos: vec![loss(
                Unsaved::Clean,
                Ignored::Listed {
                    named: vec![".env".to_string(), "notes/".to_string()],
                    build: 3,
                },
            )],
            outside: vec!["outputs/".to_string(), "plan.pdf".to_string()],
        };

        assert_eq!(
            verdict(&losses),
            Verdict::Holding(vec![
                "2 paths git ignores and does not keep".to_string(),
                "outside git: outputs/, plan.pdf".to_string(),
            ])
        );
    }

    const NOW: &str = "2027-03-31T12:00:00Z";

    fn with(lanes: &[(&str, LaneState)]) -> Tree {
        let mut tree = Tree::default();
        for (id, state) in lanes {
            tree.lanes.insert((*id).to_string(), state.clone());
        }
        tree
    }

    fn started(at: &str) -> LaneState {
        LaneState {
            last_session_start: Some(at.to_string()),
            ..LaneState::default()
        }
    }

    fn ids(quiet: &[QuietLane]) -> Vec<&str> {
        quiet.iter().map(|q| q.id.as_str()).collect()
    }

    #[test]
    fn a_lane_quiet_for_thirty_days_is_listed_and_one_day_short_is_not() {
        let tree = with(&[
            ("thirty", started("2027-03-01T12:00:00Z")),
            ("one-short", started("2027-03-02T12:00:00Z")),
        ]);

        let quiet = quiet_lanes(&tree, "main", NOW, &[]);

        assert_eq!(
            quiet,
            vec![QuietLane {
                id: "thirty".to_string(),
                days: Some(30),
                gone: false
            }]
        );
    }

    #[test]
    fn the_later_of_session_start_and_capture_counts() {
        let captured_since = LaneState {
            last_capture: Some("2027-03-30T12:00:00Z".to_string()),
            ..started("2026-01-01T12:00:00Z")
        };
        let started_since = LaneState {
            last_capture: Some("2026-01-01T12:00:00Z".to_string()),
            ..started("2027-03-30T12:00:00Z")
        };
        let tree = with(&[("a", captured_since), ("b", started_since)]);

        assert!(quiet_lanes(&tree, "main", NOW, &[]).is_empty());
    }

    #[test]
    fn a_lane_that_never_started_or_captured_is_quiet_and_listed_first() {
        let tree = with(&[
            ("old", started("2026-01-01T12:00:00Z")),
            ("never", LaneState::default()),
            ("older", started("2025-01-01T12:00:00Z")),
        ]);

        let quiet = quiet_lanes(&tree, "main", NOW, &[]);

        assert_eq!(ids(&quiet), vec!["never", "older", "old"]);
        assert_eq!(quiet[0].days, None);
    }

    #[test]
    fn a_lane_joined_or_reopened_a_day_ago_is_not_quiet() {
        let joined = LaneState {
            last_opened: Some("2027-03-30T12:00:00Z".to_string()),
            ..LaneState::default()
        };
        let reopened = LaneState {
            last_opened: Some("2027-03-30T12:00:00Z".to_string()),
            ..started("2026-01-01T12:00:00Z")
        };
        let tree = with(&[("joined", joined), ("reopened", reopened)]);

        assert!(quiet_lanes(&tree, "main", NOW, &[]).is_empty());
    }

    #[test]
    fn a_finished_lane_and_the_trees_own_lane_are_never_listed() {
        let finished = LaneState {
            finished: Some("2027-01-01".to_string()),
            ..started("2026-01-01T12:00:00Z")
        };
        let tree = with(&[
            ("main", started("2026-01-01T12:00:00Z")),
            ("done", finished),
            ("quiet", started("2026-01-01T12:00:00Z")),
        ]);

        let gone = vec!["done".to_string()];
        assert_eq!(ids(&quiet_lanes(&tree, "main", NOW, &gone)), vec!["quiet"]);
    }

    #[test]
    fn a_gone_lane_is_listed_even_when_it_wrote_a_day_ago() {
        let tree = with(&[("away", started("2027-03-30T12:00:00Z"))]);

        let quiet = quiet_lanes(&tree, "main", NOW, &["away".to_string()]);

        assert_eq!(
            quiet,
            vec![QuietLane {
                id: "away".to_string(),
                days: Some(1),
                gone: true
            }]
        );
    }

    #[test]
    fn brief_line_counts_one_lane_and_many() {
        assert_eq!(
            brief_line(1),
            "  1 lane quiet for 30 days or more:  vivac lane review"
        );
        assert_eq!(
            brief_line(4),
            "  4 lanes quiet for 30 days or more:  vivac lane review"
        );
    }
}
