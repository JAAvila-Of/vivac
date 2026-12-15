//! Lanes nobody has worked in for a while (`d4503`): which ones, read from
//! the tree alone so the brief can count them without starting `git`.

use crate::model::Tree;

/// A lane that has gone quiet: no session started and nothing captured in
/// it for [`crate::model::DORMANT_DAYS`] days, or one whose folder is gone.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct QuietLane {
    pub id: String,
    /// Days since its last session start or capture; `None` when it has
    /// recorded neither.
    pub days: Option<i64>,
    /// The registry no longer finds its folder.
    pub gone: bool,
}

/// The quiet lanes of `tree`, the longest quiet first, and before all of
/// them those that never started a session or captured anything. `own` is the lane of the folder that holds the
/// tree, which cannot be finished and so is never listed; a finished lane
/// is never listed either. `gone` names the lanes whose folder is missing,
/// listed whatever their days.
pub(crate) fn quiet_lanes(tree: &Tree, own: &str, now: &str, gone: &[String]) -> Vec<QuietLane> {
    let mut quiet: Vec<QuietLane> = tree
        .lanes
        .iter()
        .filter(|(id, state)| id.as_str() != own && state.finished.is_none())
        .filter_map(|(id, state)| {
            // The later of the two instants is what counts, so the smaller count.
            let days = [&state.last_session_start, &state.last_capture]
                .into_iter()
                .flatten()
                .filter_map(|at| crate::clock::days_between(at, now))
                .min();
            let gone = gone.iter().any(|g| g == id);
            let quiet = days.is_none_or(|d| d >= crate::model::DORMANT_DAYS as i64);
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
        crate::model::DORMANT_DAYS
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::LaneState;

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
