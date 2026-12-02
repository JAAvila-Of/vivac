//! The sites of a lane (`d4159`): linked worktrees where its stops were
//! written while its session was anchored somewhere else.
//!
//! A site is named by the stops, never by a marker: it is every `site` a
//! stop of the lane anchored, and it is alive while git still has the
//! worktree. Removing the worktree makes it disappear from here by itself.
//! Nothing in this module starts `git` -- the brief reads these on every
//! start, inside its 50 ms.

use crate::anchor;
use crate::event::RepoAnchor;
use crate::model::{Tree, Vivac};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// One alive site of the lane in view.
pub(crate) struct Site<'a> {
    pub name: &'a str,
    /// The declared repository the site is a worktree of.
    pub repo: &'a str,
    /// The worktree, read from and never shown: its path carries the user's
    /// folder (`p483`).
    pub live: anchor::LiveSite,
    pub last_stop: &'a Vivac,
    /// What the last stop anchored there.
    pub anchor: &'a RepoAnchor,
}

/// The alive sites of the lane in view, the one written to most recently
/// first. `lane_dir` is what the lane's declared repositories are relative to.
pub(crate) fn alive<'a>(a: &'a Tree, lane_dir: &Path) -> Vec<Site<'a>> {
    let lane = a.lane();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let mut common_dirs: HashMap<&str, Option<PathBuf>> = HashMap::new();
    let mut sites = Vec::new();
    for stop in a.vivacs.iter().rev().filter(|v| v.lane == lane) {
        for anchored in &stop.anchors {
            let Some(name) = anchored.site.as_deref() else {
                continue;
            };
            if !seen.insert((anchored.path.as_str(), name)) {
                continue;
            }
            let common = common_dirs
                .entry(anchored.path.as_str())
                .or_insert_with(|| anchor::commondir_of(&lane_dir.join(&anchored.path)));
            if let Some(live) = common
                .as_deref()
                .and_then(|common| anchor::live_site(common, name))
            {
                sites.push(Site {
                    name,
                    repo: &anchored.path,
                    live,
                    last_stop: stop,
                    anchor: anchored,
                });
            }
        }
    }
    sites.sort_by(|x, y| {
        y.last_stop
            .num
            .cmp(&x.last_stop.num)
            .then_with(|| x.name.cmp(y.name))
    });
    sites
}
