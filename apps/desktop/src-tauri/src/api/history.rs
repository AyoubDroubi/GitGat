//! The History view: pages of commits with a continuous commit graph.
//!
//! Graph lanes depend on every commit above a row, so a page cannot be laid
//! out on its own. The state therefore caches, per open repository and HEAD
//! tip, the topological commit list walked so far and the layout over all of
//! it. A page request extends the walk (from the tip, once) only when it
//! reaches past what is cached, then slices `[skip, skip + limit)`.

use std::{collections::HashMap, path::Path};

use barrage_core::graph::{CommitNode, GraphRow, layout};
use barrage_git::CommitSummary;
use serde::Serialize;

use crate::{api::repo::join_error, error::ApiError, state::AppState};

/// Most rows one request returns.
pub const MAX_PAGE: usize = 1000;
/// The walk is extended to a multiple of this, so scrolling does not re-walk
/// for every page.
const WALK_CHUNK: usize = 500;
/// Characters of the abbreviated commit id.
const SHORT_ID: usize = 7;

/// Lane assignment of one row (see `barrage_core::graph`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphView {
    pub column: usize,
    /// Lane of each parent after this row, in parent order.
    pub parent_columns: Vec<usize>,
    /// Number of lanes drawn on this row.
    pub width: usize,
}

impl From<&GraphRow> for GraphView {
    fn from(g: &GraphRow) -> Self {
        Self {
            column: g.column,
            parent_columns: g.parent_columns.clone(),
            width: g.width,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    /// The checked-out local branch.
    Head,
    Local,
    Remote,
    Tag,
}

impl RefKind {
    fn order(self) -> u8 {
        match self {
            Self::Head => 0,
            Self::Local => 1,
            Self::Remote => 2,
            Self::Tag => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RefLabel {
    /// `main`, `origin/main`, `v1.2`.
    pub name: String,
    pub kind: RefKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRow {
    /// Full 40-character commit id.
    pub id: String,
    pub short_id: String,
    pub parents: Vec<String>,
    /// First line of the message.
    pub summary: String,
    pub author_name: String,
    /// Committer time, unix seconds.
    pub time: i64,
    /// Branches and tags pointing at this commit: head first, then local,
    /// remote, tag.
    pub refs: Vec<RefLabel>,
    pub graph: GraphView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub rows: Vec<HistoryRow>,
    /// More commits exist after this page.
    pub has_more: bool,
}

/// The walk from one HEAD tip and its layout; dropped when HEAD moves or
/// another repository opens.
pub(crate) struct HistoryCache {
    generation: u64,
    tip: String,
    commits: Vec<CommitSummary>,
    /// `layout` over all of `commits`, so row `i` matches commit `i`.
    rows: Vec<GraphRow>,
    /// The walk reached the root: nothing lies beyond `commits`.
    exhausted: bool,
}

impl HistoryCache {
    fn covers(&self, wanted: usize) -> bool {
        self.exhausted || self.commits.len() >= wanted
    }
}

struct Window {
    commits: Vec<CommitSummary>,
    rows: Vec<GraphRow>,
    has_more: bool,
}

fn window_of(commits: &[CommitSummary], rows: &[GraphRow], skip: usize, limit: usize) -> Window {
    let end = commits.len().min(skip.saturating_add(limit));
    let start = skip.min(end);
    Window {
        commits: commits[start..end].to_vec(),
        rows: rows[start..end].to_vec(),
        has_more: commits.len() > end,
    }
}

/// Serves `[skip, skip + limit)` from the cache, walking further first when
/// the page reaches past it. Blocking: call from `spawn_blocking`. The cache
/// lock is never held during the walk, so opening another repository (which
/// clears the cache) never waits for it.
fn window(
    state: &AppState,
    root: &Path,
    generation: u64,
    skip: usize,
    limit: usize,
) -> Result<Window, ApiError> {
    let newest = barrage_git::history(root, "HEAD", 0, 1)?;
    let Some(tip) = newest.first().map(|c| c.id.clone()) else {
        return Ok(Window {
            commits: Vec::new(),
            rows: Vec::new(),
            has_more: false,
        });
    };
    // One more than the page, to know whether anything follows it.
    let wanted = skip.saturating_add(limit).saturating_add(1);

    let cached = state.with_history(|slot| match slot {
        Some(c) if c.generation == generation && c.tip == tip && c.covers(wanted) => {
            Some(window_of(&c.commits, &c.rows, skip, limit))
        }
        _ => None,
    });
    if let Some(hit) = cached {
        return Ok(hit);
    }

    let target = wanted.div_ceil(WALK_CHUNK).saturating_mul(WALK_CHUNK);
    state.count_history_walk();
    let commits = barrage_git::history(root, &tip, 0, target)?;
    let nodes: Vec<CommitNode> = commits
        .iter()
        .map(|c| CommitNode {
            id: c.id.clone(),
            parents: c.parents.clone(),
        })
        .collect();
    let rows = layout(&nodes);
    let result = window_of(&commits, &rows, skip, limit);
    let exhausted = commits.len() < target;
    state.with_history(|slot| {
        *slot = Some(HistoryCache {
            generation,
            tip,
            commits,
            rows,
            exhausted,
        });
    });
    Ok(result)
}

/// Branch and tag labels by the commit they point at.
fn labels_by_commit(refs: Vec<barrage_git::RefEntry>) -> HashMap<String, Vec<RefLabel>> {
    let mut map: HashMap<String, Vec<RefLabel>> = HashMap::new();
    for r in refs {
        let label = if let Some(name) = r.name.strip_prefix("refs/heads/") {
            RefLabel {
                name: name.to_owned(),
                kind: if r.is_head {
                    RefKind::Head
                } else {
                    RefKind::Local
                },
            }
        } else if let Some(name) = r.name.strip_prefix("refs/remotes/") {
            RefLabel {
                name: name.to_owned(),
                kind: RefKind::Remote,
            }
        } else if let Some(name) = r.name.strip_prefix("refs/tags/") {
            RefLabel {
                name: name.to_owned(),
                kind: RefKind::Tag,
            }
        } else {
            continue;
        };
        map.entry(r.target).or_default().push(label);
    }
    for labels in map.values_mut() {
        labels.sort_by(|a, b| (a.kind.order(), &a.name).cmp(&(b.kind.order(), &b.name)));
    }
    map
}

/// Rows `[skip, skip + limit)` of the current branch's history, newest first
/// (topological order), each with its graph lanes and ref labels. `limit` is
/// capped at [`MAX_PAGE`].
pub async fn page(state: &AppState, skip: usize, limit: usize) -> Result<HistoryPage, ApiError> {
    let repo = state.current().await?;
    let limit = limit.min(MAX_PAGE);
    // Labels are read per page, not cached with the tip: a branch or tag can
    // appear without HEAD moving.
    let refs = repo.git.refs(&repo.cancel).await?;
    let (root, generation, shared) = (repo.root.clone(), repo.generation, state.clone());
    let win = tokio::task::spawn_blocking(move || window(&shared, &root, generation, skip, limit))
        .await
        .map_err(join_error)??;

    let mut labels = labels_by_commit(refs);
    let rows = win
        .commits
        .into_iter()
        .zip(win.rows.iter())
        .map(|(c, g)| HistoryRow {
            short_id: c.id.chars().take(SHORT_ID).collect(),
            refs: labels.remove(&c.id).unwrap_or_default(),
            graph: GraphView::from(g),
            id: c.id,
            parents: c.parents,
            summary: c.summary,
            author_name: c.author_name,
            time: c.time,
        })
        .collect();
    Ok(HistoryPage {
        rows,
        has_more: win.has_more,
    })
}
