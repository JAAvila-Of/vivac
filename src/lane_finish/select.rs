//! Which nodes a finished lane closes with it, and the short code that the
//! confirming step must repeat so it closes exactly what was listed.

use std::collections::HashMap;

use crate::event::{Kind, State};
use crate::model::Tree;

/// The outcome of choosing: what closes, and what stays open elsewhere.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    /// Node numbers, ascending.
    pub close: Vec<u64>,
    /// A node that would have closed but cannot, with the lane (its declared
    /// name, or the first six characters of its id) where its work goes on.
    pub kept: Vec<(u64, String)>,
    /// A node that would have closed and stays open because the person kept
    /// it with `--keep`, or holds one they kept below it (`d4499`).
    pub asked: Vec<u64>,
}

fn is_live(state: State) -> bool {
    matches!(state, State::Active | State::Suspended)
}

/// Whether finishing `lane` would close `node` were nothing holding it open.
pub(crate) fn closes_with(tree: &Tree, node: &crate::model::Node, lane: &str) -> bool {
    node.born_lane(tree) == lane && is_closable_kind(node.kind) && is_live(node.state)
}

/// The kinds of work a finished lane closes, in the order its list shows
/// them.
pub(crate) const KINDS: [Kind; 5] = [
    Kind::Goal,
    Kind::Task,
    Kind::Question,
    Kind::Finding,
    Kind::Assumption,
];

fn is_closable_kind(kind: Kind) -> bool {
    KINDS.contains(&kind)
}

/// What a person reads for a lane: its declared name, else the head of its id.
pub(crate) fn lane_label(tree: &Tree, lane: &str) -> String {
    match tree.lanes.get(lane) {
        Some(state) if !state.name.is_empty() => state.name.clone(),
        _ => lane.chars().take(6).collect(),
    }
}

/// Marks `num` and every ancestor above it with `label`, stopping at the
/// first one already marked: everything above that one is marked too, so each
/// node is visited once however many sources climb through it.
fn mark_upwards(tree: &Tree, from: Option<u64>, label: &str, marked: &mut HashMap<u64, String>) {
    let mut cur = from;
    while let Some(num) = cur {
        if marked.contains_key(&num) {
            break;
        }
        let Some(node) = tree.node_by_num(num) else {
            break;
        };
        marked.insert(num, label.to_string());
        cur = node.parent;
    }
}

/// What closes with `lane`, leaving open what another lane goes on with and
/// what the person `keep`s, each with the lane's own nodes above it.
pub(crate) fn select(tree: &Tree, lane: &str, keep: &[u64]) -> Selection {
    let mut nodes: Vec<_> = tree.nodes_iter().collect();
    nodes.sort_by_key(|n| n.num);

    let mut marked: HashMap<u64, String> = HashMap::new();

    // Live work born in another lane holds up every ancestor it hangs from.
    // A decision or a norm is not work: it stands, and holds nothing open.
    for node in &nodes {
        let born = node.born_lane(tree);
        if born != lane && is_closable_kind(node.kind) && is_live(node.state) {
            let label = lane_label(tree, born);
            mark_upwards(tree, node.parent, &label, &mut marked);
        }
    }
    // A node another lane has on its stack is still that lane's focus,
    // unless that lane is finished too.
    for (other, state) in &tree.lanes {
        if other == lane || state.finished.is_some() {
            continue;
        }
        let label = lane_label(tree, other);
        for &num in &state.stack {
            mark_upwards(tree, Some(num), &label, &mut marked);
        }
    }

    // A kept node holds up what it hangs from, the same as live work born in
    // another lane: an open node under a closed one would read as orphaned.
    let mut held = std::collections::HashSet::new();
    for &num in keep {
        let mut cur = Some(num);
        while let Some(at) = cur {
            if !held.insert(at) {
                break;
            }
            cur = tree.node_by_num(at).and_then(|n| n.parent);
        }
    }

    let mut selection = Selection::default();
    for node in &nodes {
        if !closes_with(tree, node, lane) {
            continue;
        }
        match marked.get(&node.num) {
            Some(label) => selection.kept.push((node.num, label.clone())),
            None if held.contains(&node.num) => selection.asked.push(node.num),
            None => selection.close.push(node.num),
        }
    }
    selection
}

/// Eight hexadecimal digits that change whenever the lane or the list of
/// nodes to close does.
pub(crate) fn code(lane: &str, tree: &Tree, s: &Selection) -> String {
    let mut ids: Vec<&str> = s
        .close
        .iter()
        .filter_map(|&num| tree.node_by_num(num))
        .map(|n| n.id.as_str())
        .collect();
    ids.sort_unstable();
    let mut parts = vec![lane];
    parts.extend(ids);
    let hash = crate::setup::fnv1a64(parts.join("\n").as_bytes());
    format!("{:08x}", hash as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Body, Event};
    use crate::model::fold;

    const LANE: &str = "lane-a-0000000000";
    const OTHER: &str = "lane-b-0000000000";

    struct Log(Vec<Event>);

    impl Log {
        fn push(&mut self, lane: &str, payload: Body) {
            let seq = self.0.len() as u64 + 1;
            self.0.push(Event {
                seq,
                id: format!("e{seq}"),
                ts: "2026-12-11T10:00:00Z".to_string(),
                actor: "a".to_string(),
                lane: lane.to_string(),
                payload,
            });
        }

        fn born(&mut self, lane: &str, num: u64, kind: Kind, parent: Option<u64>) {
            self.push(
                lane,
                Body::NodeCreated {
                    node: format!("n{num}"),
                    num,
                    kind,
                    title: format!("node {num}"),
                    why: "needed".to_string(),
                    parent: parent.map(|p| format!("n{p}")),
                    blocks: false,
                    refs: vec![],
                    governs: vec![],
                    arms: vec![],
                    against: None,
                    said: None,
                    origin: None,
                },
            );
        }

        fn state(&mut self, num: u64, state: State) {
            self.push(
                LANE,
                Body::StateChanged {
                    node: format!("n{num}"),
                    state,
                    outcome: String::new(),
                    forced: false,
                    until: None,
                },
            );
        }

        fn stack(&mut self, lane: &str, num: u64) {
            self.push(
                lane,
                Body::Pushed {
                    node: format!("n{num}"),
                },
            );
        }

        fn tree(&self) -> Tree {
            fold(&self.0, 0)
        }
    }

    #[test]
    fn open_and_parked_work_of_the_lane_is_selected() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(LANE, 2, Kind::Task, Some(1));
        log.born(LANE, 3, Kind::Question, Some(1));
        log.born(LANE, 4, Kind::Finding, Some(1));
        log.born(LANE, 5, Kind::Assumption, Some(1));
        log.state(3, State::Suspended);
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![1, 2, 3, 4, 5]);
        assert!(s.kept.is_empty());
    }

    #[test]
    fn norms_and_decisions_born_in_the_lane_are_never_selected() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(LANE, 2, Kind::Decision, Some(1));
        log.born(LANE, 3, Kind::Constraint, Some(1));
        log.born(LANE, 4, Kind::Pillar, Some(1));
        log.born(LANE, 5, Kind::Rule, Some(1));
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![1]);
        assert!(s.kept.is_empty());
    }

    #[test]
    fn a_node_with_open_work_from_another_lane_below_is_kept_with_its_ancestors() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(LANE, 2, Kind::Task, Some(1));
        log.born(LANE, 3, Kind::Task, Some(2));
        log.born(LANE, 4, Kind::Task, Some(1));
        log.born(OTHER, 5, Kind::Task, Some(3));
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![4]);
        let label = "lane-b".to_string();
        assert_eq!(
            s.kept,
            vec![(1, label.clone()), (2, label.clone()), (3, label)]
        );
    }

    #[test]
    fn a_node_on_another_lanes_stack_is_kept() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(LANE, 2, Kind::Task, Some(1));
        log.born(LANE, 3, Kind::Task, None);
        log.stack(OTHER, 2);
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![3]);
        let label = "lane-b".to_string();
        assert_eq!(s.kept, vec![(1, label.clone()), (2, label)]);
    }

    #[test]
    fn a_standing_node_born_in_another_lane_holds_nothing_open() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Task, None);
        log.born(OTHER, 2, Kind::Decision, Some(1));
        log.born(OTHER, 3, Kind::Constraint, Some(1));
        log.born(OTHER, 4, Kind::Rule, Some(1));
        log.born(OTHER, 5, Kind::Pillar, Some(1));
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![1]);
        assert!(s.kept.is_empty());
    }

    #[test]
    fn a_node_a_finished_lane_once_focused_holds_nothing_open() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Task, None);
        log.stack(OTHER, 1);
        log.push(
            OTHER,
            Body::LaneFinished {
                lane: OTHER.to_string(),
                closed: vec![],
            },
        );
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![1]);
        assert!(s.kept.is_empty());
    }

    #[test]
    fn work_born_elsewhere_under_this_lanes_node_is_never_selected() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(OTHER, 2, Kind::Task, Some(1));
        log.born(OTHER, 3, Kind::Goal, None);
        let s = select(&log.tree(), LANE, &[]);
        assert!(s.close.is_empty());
        assert_eq!(s.kept, vec![(1, "lane-b".to_string())]);
    }

    #[test]
    fn a_declared_lane_name_is_what_kept_carries() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(OTHER, 2, Kind::Task, Some(1));
        log.push(
            OTHER,
            Body::LaneDeclared {
                lane: OTHER.to_string(),
                name: "docs".to_string(),
                repos: vec![],
            },
        );
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.kept, vec![(1, "docs".to_string())]);
    }

    #[test]
    fn closed_work_is_not_selected() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Task, None);
        log.born(LANE, 2, Kind::Task, None);
        log.born(LANE, 3, Kind::Task, None);
        log.born(LANE, 4, Kind::Task, None);
        log.state(1, State::Done);
        log.state(2, State::Abandoned);
        log.state(3, State::WithLane);
        let s = select(&log.tree(), LANE, &[]);
        assert_eq!(s.close, vec![4]);
    }

    #[test]
    fn a_kept_node_and_the_lanes_nodes_above_it_stay_open() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Goal, None);
        log.born(LANE, 2, Kind::Finding, Some(1));
        log.born(LANE, 3, Kind::Task, Some(1));
        log.born(LANE, 4, Kind::Task, Some(2));
        let s = select(&log.tree(), LANE, &[2]);
        assert_eq!(s.asked, vec![1, 2]);
        assert_eq!(s.close, vec![3, 4]);
        assert!(s.kept.is_empty());
    }

    #[test]
    fn the_code_changes_when_the_selection_does_and_not_otherwise() {
        let mut log = Log(vec![]);
        log.born(LANE, 1, Kind::Task, None);
        log.born(LANE, 2, Kind::Task, None);
        let tree = log.tree();
        let both = select(&tree, LANE, &[]);
        let one = Selection {
            close: vec![1],
            ..Selection::default()
        };
        let first = code(LANE, &tree, &both);
        assert_eq!(first.len(), 8);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(first, code(LANE, &tree, &select(&tree, LANE, &[])));
        assert_ne!(first, code(LANE, &tree, &one));
        assert_ne!(first, code(OTHER, &tree, &both));
        let with_kept = Selection {
            close: both.close.clone(),
            kept: vec![(9, "elsewhere".to_string())],
            ..Selection::default()
        };
        assert_eq!(first, code(LANE, &tree, &with_kept));
    }
}
