//! Commit-graph lane layout.

/// A commit with its parents. Slices of nodes passed to [`layout`] must be
/// topologically ordered: newest first, every child before its parents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitNode {
    pub id: String,
    pub parents: Vec<String>,
}

/// Lane assignment for one commit row.
///
/// `parent_columns` lists, for each parent in order, the lane it occupies
/// after this row's assignment (empty for a root commit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    pub column: usize,
    pub parent_columns: Vec<usize>,
    pub width: usize,
}

/// Lay out `commits` into lanes.
///
/// The input must be topologically ordered, newest first (every child before
/// any of its parents). Date-ordered input can place a parent before its
/// child, which leaves that parent's lane open until the end of the slice.
/// Parents that are not in the slice (history cut off) also keep their lane
/// open to the last row.
pub fn layout(commits: &[CommitNode]) -> Vec<GraphRow> {
    let mut lanes: Vec<Option<&str>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    for commit in commits {
        let id = commit.id.as_str();
        let column = match lanes.iter().position(|l| *l == Some(id)) {
            Some(i) => i,
            None => free_slot(&mut lanes, None),
        };
        // Other lanes waiting for this commit converge here.
        for (i, lane) in lanes.iter_mut().enumerate() {
            if i != column && *lane == Some(id) {
                *lane = None;
            }
        }
        lanes[column] = commit.parents.first().map(String::as_str);
        for parent in commit.parents.iter().skip(1) {
            let parent = parent.as_str();
            let col = match lanes.iter().position(|l| *l == Some(parent)) {
                Some(i) => i,
                None => free_slot(&mut lanes, Some(column)),
            };
            lanes[col] = Some(parent);
        }
        let parent_columns = commit
            .parents
            .iter()
            .filter_map(|p| lanes.iter().position(|l| *l == Some(p.as_str())))
            .collect();
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        rows.push(GraphRow {
            column,
            parent_columns,
            width: lanes.len().max(column + 1),
        });
    }
    rows
}

/// First empty lane other than `skip`, or a newly pushed one.
fn free_slot(lanes: &mut Vec<Option<&str>>, skip: Option<usize>) -> usize {
    match lanes
        .iter()
        .enumerate()
        .position(|(i, l)| l.is_none() && Some(i) != skip)
    {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, parents: &[&str]) -> CommitNode {
        CommitNode {
            id: id.to_string(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn empty_input_gives_empty_layout() {
        assert!(layout(&[]).is_empty());
    }

    #[test]
    fn linear_history_stays_in_column_zero() {
        let rows = layout(&[node("c3", &["c2"]), node("c2", &["c1"]), node("c1", &[])]);
        assert_eq!(rows.iter().map(|r| r.column).collect::<Vec<_>>(), [0, 0, 0]);
        assert_eq!(rows.iter().map(|r| r.width).collect::<Vec<_>>(), [1, 1, 1]);
        assert_eq!(rows[0].parent_columns, [0]);
        assert!(rows[2].parent_columns.is_empty());
    }

    #[test]
    fn branch_and_merge() {
        let rows = layout(&[
            node("m", &["a", "b"]),
            node("a", &["base"]),
            node("b", &["base"]),
            node("base", &[]),
        ]);
        assert_eq!(rows[0].column, 0);
        assert_eq!(rows[0].parent_columns, [0, 1]);
        assert_eq!(rows[0].width, 2);
        assert_eq!(rows[1].column, 0);
        assert_eq!(rows[2].column, 1);
        assert_eq!(rows[2].parent_columns, [0]);
        assert_eq!(rows[3].column, 0);
        assert_eq!(rows[3].width, 1);
    }

    #[test]
    fn two_tips_without_merge() {
        let rows = layout(&[
            node("x", &["base"]),
            node("y", &["base"]),
            node("base", &[]),
        ]);
        assert_eq!(rows[0].column, 0);
        assert_eq!(rows[1].column, 1);
        assert_eq!(rows[2].column, 0);
    }

    #[test]
    fn merge_reuses_lane_of_already_tracked_parent() {
        // x leaves `b` tracked in lane 0; merge m (new lane 1) has parents
        // a (new) and b (already in lane 0): b must reuse lane 0.
        let rows = layout(&[
            node("x", &["b"]),
            node("m", &["a", "b"]),
            node("a", &[]),
            node("b", &[]),
        ]);
        assert_eq!(rows[1].column, 1);
        assert_eq!(rows[1].parent_columns, [1, 0]);
        assert_eq!(rows[1].width, 2);
    }

    #[test]
    fn octopus_merge_opens_a_lane_per_parent() {
        let rows = layout(&[
            node("m", &["a", "b", "c"]),
            node("a", &[]),
            node("b", &[]),
            node("c", &[]),
        ]);
        assert_eq!(rows[0].parent_columns, [0, 1, 2]);
        assert_eq!(rows[0].width, 3);
    }

    #[test]
    fn parent_outside_slice_keeps_its_lane() {
        let rows = layout(&[node("x", &["missing"]), node("y", &[])]);
        assert_eq!(rows[0].parent_columns, [0]);
        assert_eq!(rows[0].width, 1);
        // The lane stays open, so the unrelated root lands next to it.
        assert_eq!(rows[1].column, 1);
    }

    #[test]
    fn freed_lane_is_reused_by_a_later_branch() {
        let rows = layout(&[
            node("m", &["a", "b", "d"]),
            node("b", &[]),
            node("c", &[]),
            node("a", &[]),
            node("d", &[]),
        ]);
        assert_eq!(rows[1].column, 1);
        assert_eq!(rows[2].column, 1);
    }
}
