use std::collections::{HashMap, HashSet};
use std::hash::Hash;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneColor {
    Local,
    Remote,
    Base,
    Palette(usize),
}

pub const PALETTE_LEN: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NodeId<T> {
    Commit(T),
    Incoming,
    Outgoing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swimlane<T> {
    pub id: NodeId<T>,
    pub color: LaneColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Head,
    Node,
    IncomingChanges,
    OutgoingChanges,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow<T> {
    pub id: NodeId<T>,
    pub parents: Vec<NodeId<T>>,
    pub kind: RowKind,
    pub input: Vec<Swimlane<T>>,
    pub output: Vec<Swimlane<T>>,
}

impl<T: Copy + Eq> GraphRow<T> {
    pub fn input_index(&self) -> Option<usize> {
        self.input.iter().position(|lane| lane.id == self.id)
    }

    pub fn circle_index(&self) -> usize {
        self.input_index().unwrap_or(self.input.len())
    }

    pub fn circle_color(&self) -> LaneColor {
        let index = self.circle_index();
        self.output
            .get(index)
            .or_else(|| self.input.get(index))
            .map_or(LaneColor::Local, |lane| lane.color)
    }

    pub fn lane_count(&self) -> usize {
        self.input.len().max(self.output.len()).max(1)
    }
}

#[derive(Clone, Debug)]
pub struct GraphCommit<T> {
    pub sha: T,
    pub parents: Vec<T>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GraphRefs<T> {
    pub head: Option<T>,
    pub remote: Option<T>,
    pub base: Option<T>,
}

impl<T: Copy + Eq> GraphRefs<T> {
    fn color_for(&self, sha: T) -> Option<LaneColor> {
        if self.head == Some(sha) {
            Some(LaneColor::Local)
        } else if self.remote == Some(sha) {
            Some(LaneColor::Remote)
        } else if self.base == Some(sha) {
            Some(LaneColor::Base)
        } else {
            None
        }
    }
}

fn ancestors<T: Copy + Eq + Hash>(
    commits: &[GraphCommit<T>],
    index_by_sha: &HashMap<T, usize>,
    start: T,
) -> HashSet<T> {
    let mut reachable = HashSet::new();
    let mut pending = vec![start];
    while let Some(sha) = pending.pop() {
        if !reachable.insert(sha) {
            continue;
        }
        if let Some(commit) = index_by_sha.get(&sha).and_then(|index| commits.get(*index)) {
            pending.extend(commit.parents.iter().copied());
        }
    }
    reachable
}

fn index_by_sha<T: Copy + Eq + Hash>(commits: &[GraphCommit<T>]) -> HashMap<T, usize> {
    commits
        .iter()
        .enumerate()
        .map(|(index, commit)| (commit.sha, index))
        .collect()
}

pub fn reachable_from_refs<T: Copy + Eq + Hash>(
    commits: &[GraphCommit<T>],
    refs: &GraphRefs<T>,
) -> HashSet<T> {
    let index = index_by_sha(commits);
    [refs.head, refs.remote, refs.base]
        .into_iter()
        .flatten()
        .flat_map(|sha| ancestors(commits, &index, sha))
        .collect()
}

pub fn merge_base<T: Copy + Eq + Hash>(commits: &[GraphCommit<T>], left: T, right: T) -> Option<T> {
    let index = index_by_sha(commits);
    let left_ancestors = ancestors(commits, &index, left);
    let right_ancestors = ancestors(commits, &index, right);
    commits
        .iter()
        .map(|commit| commit.sha)
        .find(|sha| left_ancestors.contains(sha) && right_ancestors.contains(sha))
}

pub fn build_rows<T: Copy + Eq + Hash>(
    commits: &[GraphCommit<T>],
    refs: &GraphRefs<T>,
    merge_base: Option<T>,
) -> Vec<GraphRow<T>> {
    let known = index_by_sha(commits);
    let mut next_palette_index = 0;
    let mut rows: Vec<GraphRow<T>> = Vec::with_capacity(commits.len() + 2);

    for commit in commits {
        let id = NodeId::Commit(commit.sha);
        let input = rows
            .last()
            .map(|row| row.output.clone())
            .unwrap_or_default();
        let mut output = Vec::with_capacity(input.len() + 1);
        let label_color = refs.color_for(commit.sha);
        let mut first_parent_added = false;

        if let Some(first_parent) = commit.parents.first() {
            for lane in &input {
                if lane.id == id {
                    if !first_parent_added {
                        output.push(Swimlane {
                            id: NodeId::Commit(*first_parent),
                            color: label_color.unwrap_or(lane.color),
                        });
                        first_parent_added = true;
                    }
                } else {
                    output.push(*lane);
                }
            }
        }

        let first_unprocessed = usize::from(first_parent_added);
        for (index, parent) in commit.parents.iter().enumerate().skip(first_unprocessed) {
            let color = if index == 0 {
                label_color
            } else if known.contains_key(parent) {
                refs.color_for(*parent)
            } else {
                None
            };
            let color = color.unwrap_or_else(|| {
                let color = LaneColor::Palette(next_palette_index);
                next_palette_index = (next_palette_index + 1) % PALETTE_LEN;
                color
            });
            output.push(Swimlane {
                id: NodeId::Commit(*parent),
                color,
            });
        }

        rows.push(GraphRow {
            id,
            parents: commit.parents.iter().copied().map(NodeId::Commit).collect(),
            kind: if refs.head == Some(commit.sha) {
                RowKind::Head
            } else {
                RowKind::Node
            },
            input,
            output,
        });
    }

    if refs.head != refs.remote
        && let Some(merge_base) = merge_base
    {
        insert_incoming_row(&mut rows, refs, merge_base);
        insert_outgoing_row(&mut rows, refs, merge_base);
    }

    rows
}

fn insert_incoming_row<T: Copy + Eq>(
    rows: &mut Vec<GraphRow<T>>,
    refs: &GraphRefs<T>,
    merge_base: T,
) {
    if refs.remote.is_none_or(|remote| remote == merge_base) {
        return;
    }
    let base_id = NodeId::Commit(merge_base);
    let Some(before) = rows
        .iter()
        .rposition(|row| row.output.iter().any(|lane| lane.id == base_id))
    else {
        return;
    };
    let Some(after) = rows.iter().position(|row| row.id == base_id) else {
        return;
    };
    if rows[before].parents.len() == 2 && rows[before].parents.contains(&base_id) {
        return;
    }

    let row = &mut rows[before];
    for lane in row.input.iter_mut().chain(row.output.iter_mut()) {
        if lane.id == base_id && lane.color == LaneColor::Remote {
            lane.id = NodeId::Incoming;
        }
    }
    let input = rows[before].output.clone();
    let output = rows[after].input.clone();
    rows.insert(
        after,
        GraphRow {
            id: NodeId::Incoming,
            parents: vec![base_id],
            kind: RowKind::IncomingChanges,
            input,
            output,
        },
    );
}

fn insert_outgoing_row<T: Copy + Eq>(
    rows: &mut Vec<GraphRow<T>>,
    refs: &GraphRefs<T>,
    merge_base: T,
) {
    let Some(head) = refs.head.filter(|head| *head != merge_base) else {
        return;
    };
    let Some(head_index) = rows.iter().position(|row| row.kind == RowKind::Head) else {
        return;
    };
    let head_lane = Swimlane {
        id: NodeId::Commit(head),
        color: LaneColor::Local,
    };
    let input = rows[head_index].input.clone();
    let mut output = input.clone();
    output.push(head_lane);
    rows[head_index].input.push(head_lane);
    rows.insert(
        head_index,
        GraphRow {
            id: NodeId::Outgoing,
            parents: vec![NodeId::Commit(head)],
            kind: RowKind::OutgoingChanges,
            input,
            output,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(sha: u32, parents: &[u32]) -> GraphCommit<u32> {
        GraphCommit {
            sha,
            parents: parents.to_vec(),
        }
    }

    fn screenshot_history() -> (Vec<GraphCommit<u32>>, GraphRefs<u32>) {
        (
            vec![
                commit(968, &[967]),
                commit(967, &[966]),
                commit(966, &[964]),
                commit(964, &[965]),
                commit(965, &[963]),
                commit(963, &[962]),
                commit(962, &[]),
            ],
            GraphRefs {
                head: Some(965),
                remote: Some(966),
                base: Some(968),
            },
        )
    }

    #[test]
    fn matches_the_reference_screenshot() {
        let (commits, refs) = screenshot_history();
        let base = merge_base(&commits, 965, 966);
        assert_eq!(base, Some(965));
        let rows = build_rows(&commits, &refs, base);
        let summary: Vec<_> = rows
            .iter()
            .map(|row| (row.id, row.kind, row.circle_color(), row.lane_count()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (NodeId::Commit(968), RowKind::Node, LaneColor::Base, 1),
                (NodeId::Commit(967), RowKind::Node, LaneColor::Base, 1),
                (NodeId::Commit(966), RowKind::Node, LaneColor::Remote, 1),
                (NodeId::Commit(964), RowKind::Node, LaneColor::Remote, 1),
                (
                    NodeId::Incoming,
                    RowKind::IncomingChanges,
                    LaneColor::Remote,
                    1
                ),
                (NodeId::Commit(965), RowKind::Head, LaneColor::Local, 1),
                (NodeId::Commit(963), RowKind::Node, LaneColor::Local, 1),
                (NodeId::Commit(962), RowKind::Node, LaneColor::Local, 1),
            ]
        );
    }

    #[test]
    fn unpushed_commits_add_an_outgoing_row_above_head() {
        let commits = vec![commit(3, &[2]), commit(2, &[1]), commit(1, &[])];
        let refs = GraphRefs {
            head: Some(3),
            remote: Some(2),
            base: None,
        };
        let rows = build_rows(&commits, &refs, merge_base(&commits, 3, 2));
        assert_eq!(rows[0].kind, RowKind::OutgoingChanges);
        assert_eq!(rows[1].kind, RowKind::Head);
        assert_eq!(rows[1].input_index(), Some(0));
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn synced_branch_has_no_synthetic_rows() {
        let commits = vec![commit(2, &[1]), commit(1, &[])];
        let refs = GraphRefs {
            head: Some(2),
            remote: Some(2),
            base: None,
        };
        let rows = build_rows(&commits, &refs, merge_base(&commits, 2, 2));
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn diverged_branches_show_both_synthetic_rows() {
        let commits = vec![commit(5, &[1]), commit(4, &[1]), commit(1, &[])];
        let refs = GraphRefs {
            head: Some(5),
            remote: Some(4),
            base: None,
        };
        let rows = build_rows(&commits, &refs, merge_base(&commits, 5, 4));
        let kinds: Vec<_> = rows.iter().map(|row| row.kind).collect();
        assert_eq!(
            kinds,
            vec![
                RowKind::OutgoingChanges,
                RowKind::Head,
                RowKind::Node,
                RowKind::IncomingChanges,
                RowKind::Node,
            ]
        );
    }

    #[test]
    fn merge_commit_opens_and_closes_a_second_lane() {
        let commits = vec![
            commit(4, &[2, 3]),
            commit(3, &[1]),
            commit(2, &[1]),
            commit(1, &[]),
        ];
        let refs = GraphRefs {
            head: Some(4),
            remote: None,
            base: None,
        };
        let rows = build_rows(&commits, &refs, None);
        assert_eq!(rows[0].output.len(), 2);
        assert_eq!(rows[1].circle_index(), 1);
        assert_eq!(rows[3].input.len(), 2);
        assert_eq!(rows[3].output.len(), 0);
    }

    #[test]
    fn unrelated_branches_are_filtered_out() {
        let commits = vec![commit(9, &[1]), commit(2, &[1]), commit(1, &[])];
        let refs = GraphRefs {
            head: Some(2),
            remote: None,
            base: None,
        };
        let reachable = reachable_from_refs(&commits, &refs);
        assert!(!reachable.contains(&9));
        assert_eq!(reachable.len(), 2);
    }

    #[test]
    fn unrelated_histories_have_no_merge_base() {
        let commits = vec![commit(2, &[]), commit(1, &[])];
        assert_eq!(merge_base(&commits, 2, 1), None);
    }
}
