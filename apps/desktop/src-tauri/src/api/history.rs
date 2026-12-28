//! The History view: pages of commits of all branches with a continuous graph.
//!
//! Graph lanes depend on every commit above a row, so a page cannot be laid
//! out on its own. The state therefore caches, per open repository and set of
//! tips (every local and remote branch plus HEAD), the topological commit list
//! walked so far and the layout over all of it. A page request extends the
//! walk only when it reaches past what is cached (growing it geometrically),
//! then slices `[skip, skip + limit)`.

use std::{collections::HashMap, path::Path};

use barrage_core::RepoPath;
use barrage_core::graph::{CommitNode, GraphRow, layout};
use barrage_git::{CommitFiles, CommitSummary, DEFAULT_MAX_LINES, FileDiff};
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
    /// Fingerprint of the tips the page was cut from (every branch tip plus
    /// HEAD and the checked-out branch). When it differs from the previous
    /// page's, the history moved (a commit, fetch or switch, possibly outside
    /// the app) and the UI reloads from the top instead of appending.
    pub tips_signature: String,
}

/// The walks from one set of tips and their layout; dropped when the tip set
/// changes (a commit, a fetch, a new branch) or another repository opens.
pub(crate) struct HistoryCache {
    generation: u64,
    /// Sorted, de-duplicated commit ids the walk starts from.
    tips: Vec<String>,
    commits: Vec<CommitSummary>,
    /// `layout` over all of `commits`, so row `i` matches commit `i`.
    rows: Vec<GraphRow>,
    /// The walk reached the roots: nothing lies beyond `commits`.
    exhausted: bool,
}

impl HistoryCache {
    fn covers(&self, wanted: usize) -> bool {
        self.exhausted || self.commits.len() >= wanted
    }

    fn is_for(&self, generation: u64, tips: &[String]) -> bool {
        self.generation == generation && self.tips == tips
    }
}

struct Window {
    commits: Vec<CommitSummary>,
    rows: Vec<GraphRow>,
    has_more: bool,
    /// The commit HEAD points at (`None` when unborn).
    head: Option<String>,
}

fn window_of(
    commits: &[CommitSummary],
    rows: &[GraphRow],
    skip: usize,
    limit: usize,
    head: Option<String>,
) -> Window {
    let end = commits.len().min(skip.saturating_add(limit));
    let start = skip.min(end);
    Window {
        commits: commits[start..end].to_vec(),
        rows: rows[start..end].to_vec(),
        has_more: commits.len() > end,
        head,
    }
}

/// Serves `[skip, skip + limit)` of the history reachable from `tips` (plus
/// HEAD), walking further first when the page reaches past the cache.
/// Blocking: call from `spawn_blocking`. Tips come from the caller's `refs()`
/// and HEAD from a cheap gix lookup, so a page served from the cache walks
/// nothing. The cache lock is never held during a walk, so opening another
/// repository (which clears the cache) never waits for it.
fn window(
    state: &AppState,
    root: &Path,
    generation: u64,
    mut tips: Vec<String>,
    skip: usize,
    limit: usize,
) -> Result<Window, ApiError> {
    let head = barrage_git::head_oid(root)?;
    tips.extend(head.clone());
    tips.sort_unstable();
    tips.dedup();
    if tips.is_empty() {
        return Ok(Window {
            commits: Vec::new(),
            rows: Vec::new(),
            has_more: false,
            head,
        });
    }
    // One more than the page, to know whether anything follows it.
    let wanted = skip.saturating_add(limit).saturating_add(1);

    let (hit, cached_len) = state.with_history(|slot| match slot {
        Some(c) if c.is_for(generation, &tips) => (
            c.covers(wanted)
                .then(|| window_of(&c.commits, &c.rows, skip, limit, head.clone())),
            c.commits.len(),
        ),
        _ => (None, 0),
    });
    if let Some(hit) = hit {
        return Ok(hit);
    }

    // Grow geometrically, so scrolling to depth n costs O(n) walked commits
    // in total instead of O(n^2).
    let target = wanted
        .div_ceil(WALK_CHUNK)
        .saturating_mul(WALK_CHUNK)
        .max(cached_len.saturating_mul(2));
    state.count_history_walk();
    let commits = barrage_git::history_from(root, &tips, 0, target)?;
    let nodes: Vec<CommitNode> = commits
        .iter()
        .map(|c| CommitNode {
            id: c.id.clone(),
            parents: c.parents.clone(),
        })
        .collect();
    let rows = layout(&nodes);
    let result = window_of(&commits, &rows, skip, limit, head);
    let exhausted = commits.len() < target;
    // Store only a walk that is still wanted: the repository must still be the
    // current open, and the list must be longer than what is cached for the
    // same tips (a slower concurrent request must not shrink the cache).
    state.with_history(|slot| {
        let better = match slot {
            Some(c) if c.is_for(generation, &tips) => commits.len() > c.commits.len(),
            _ => true,
        };
        if better && state.current_generation() == generation {
            *slot = Some(HistoryCache {
                generation,
                tips,
                commits,
                rows,
                exhausted,
            });
        }
    });
    Ok(result)
}

/// Branch and tag labels by the commit they point at. A detached HEAD gets a
/// synthetic `HEAD` label.
fn labels_by_commit(
    refs: &[barrage_git::RefEntry],
    detached_head: Option<&str>,
) -> HashMap<String, Vec<RefLabel>> {
    let mut map: HashMap<String, Vec<RefLabel>> = HashMap::new();
    if let Some(oid) = detached_head {
        map.entry(oid.to_owned()).or_default().push(RefLabel {
            name: "HEAD".to_owned(),
            kind: RefKind::Head,
        });
    }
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
        map.entry(r.target.clone()).or_default().push(label);
    }
    for labels in map.values_mut() {
        labels.sort_by(|a, b| (a.kind.order(), &a.name).cmp(&(b.kind.order(), &b.name)));
    }
    map
}

/// Commits one search request looks at.
const SEARCH_STEP: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundCommit {
    pub id: String,
    pub short_id: String,
    pub parents: Vec<String>,
    pub summary: String,
    pub author_name: String,
    /// Committer time, unix seconds.
    pub time: i64,
    /// The name of the file in this commit, in the history of one file.
    pub path: Option<String>,
}

impl FoundCommit {
    fn new(commit: CommitSummary, path: Option<String>) -> Self {
        Self {
            short_id: commit.id.chars().take(SHORT_ID).collect(),
            id: commit.id,
            parents: commit.parents,
            summary: commit.summary,
            author_name: commit.author_name,
            time: commit.time,
            path,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub commits: Vec<FoundCommit>,
    /// Commits looked at, those of the parts before included.
    pub looked: usize,
    pub done: bool,
}

/// Commits of all branches with every word of `text` in message or author,
/// among the next [`SEARCH_STEP`] after the first `skip`.
pub async fn search(
    state: &AppState,
    repo: u64,
    text: String,
    skip: usize,
) -> Result<SearchPage, ApiError> {
    let repo = state.repo(repo).await?;
    let refs = repo.git.refs(&repo.cancel).await?;
    let mut tips: Vec<String> = refs
        .into_iter()
        .filter(|r| r.name.starts_with("refs/heads/") || r.name.starts_with("refs/remotes/"))
        .map(|r| r.target)
        .collect();
    let (root, cancel) = (repo.root.clone(), repo.cancel.clone());
    let found = tokio::task::spawn_blocking(move || {
        tips.extend(barrage_git::head_oid(&root)?);
        barrage_git::search_history(&root, &tips, &text, skip, SEARCH_STEP, &cancel)
    })
    .await
    .map_err(join_error)??;
    Ok(SearchPage {
        commits: found
            .commits
            .into_iter()
            .map(|c| FoundCommit::new(c, None))
            .collect(),
        looked: skip.saturating_add(found.looked),
        done: found.done,
    })
}

/// The commits that changed one file, also under its earlier names.
pub async fn of_file(
    state: &AppState,
    repo: u64,
    path: &str,
    skip: usize,
    limit: usize,
) -> Result<Vec<FoundCommit>, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    let commits = repo
        .git
        .file_history(&path, skip, limit.min(MAX_PAGE), &repo.cancel)
        .await?;
    Ok(commits
        .into_iter()
        .map(|f| FoundCommit::new(f.commit, Some(f.path)))
        .collect())
}

/// Rows `[skip, skip + limit)` of the history of all branches (every local and
/// remote branch plus HEAD; tags are labels only), newest first in one
/// topological order, each with its graph lanes and ref labels. `limit` is
/// capped at [`MAX_PAGE`].
pub async fn page(
    state: &AppState,
    repo: u64,
    skip: usize,
    limit: usize,
) -> Result<HistoryPage, ApiError> {
    let repo = state.repo(repo).await?;
    let limit = limit.min(MAX_PAGE);
    // Labels and tips are read per page, not cached: a branch or tag can
    // appear (a fetch) without HEAD moving.
    let refs = repo.git.refs(&repo.cancel).await?;
    let tips: Vec<String> = refs
        .iter()
        .filter(|r| r.name.starts_with("refs/heads/") || r.name.starts_with("refs/remotes/"))
        .map(|r| r.target.clone())
        .collect();
    let signature_tips = tips.clone();
    let (root, generation, shared) = (repo.root.clone(), repo.generation, state.clone());
    let win =
        tokio::task::spawn_blocking(move || window(&shared, &root, generation, tips, skip, limit))
            .await
            .map_err(join_error)??;

    let detached = if refs.iter().any(|r| r.is_head) {
        None
    } else {
        win.head.as_deref()
    };
    let mut labels = labels_by_commit(&refs, detached);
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
    let head_branch = refs.iter().find(|r| r.is_head).map(|r| r.name.as_str());
    Ok(HistoryPage {
        rows,
        has_more: win.has_more,
        tips_signature: tips_signature(signature_tips, win.head.as_deref(), head_branch),
    })
}

/// Files changed by commit `id` (full hex; against its first parent), at most
/// [`barrage_git::MAX_COMMIT_FILES`].
pub async fn files(state: &AppState, repo: u64, id: &str) -> Result<CommitFiles, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.commit_files(id, &repo.cancel).await?)
}

/// The message of commit `id` after its first line; empty when there is none.
pub async fn description(state: &AppState, repo: u64, id: &str) -> Result<String, ApiError> {
    let repo = state.repo(repo).await?;
    let (root, id) = (repo.root.clone(), id.to_owned());
    Ok(
        tokio::task::spawn_blocking(move || barrage_git::commit_body(&root, &id))
            .await
            .map_err(join_error)??,
    )
}

/// Diff of `path` in commit `id`, capped at 5,000 lines unless `full`.
pub async fn file_diff(
    state: &AppState,
    repo: u64,
    id: &str,
    path: &str,
    full: bool,
    ignore_spaces: bool,
) -> Result<FileDiff, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    let limit = if full { None } else { Some(DEFAULT_MAX_LINES) };
    Ok(repo
        .git
        .commit_file_diff_with(id, &path, limit, ignore_spaces, &repo.cancel)
        .await?)
}

/// Order-independent fingerprint of the walk's starting points plus HEAD
/// (commit and checked-out branch), as 16 hex digits. Stable within one run
/// of the application, which is all the UI compares.
fn tips_signature(mut tips: Vec<String>, head: Option<&str>, head_branch: Option<&str>) -> String {
    use std::hash::{Hash, Hasher};
    tips.sort_unstable();
    tips.dedup();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tips.hash(&mut h);
    head.hash(&mut h);
    head_branch.hash(&mut h);
    format!("{:016x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::tips_signature;

    #[test]
    fn the_signature_ignores_tip_order_and_follows_head() {
        let a = tips_signature(
            vec!["b".into(), "a".into()],
            Some("a"),
            Some("refs/heads/main"),
        );
        let b = tips_signature(
            vec!["a".into(), "b".into(), "a".into()],
            Some("a"),
            Some("refs/heads/main"),
        );
        assert_eq!(a, b);
        assert_eq!(a.len(), 16);
        assert_ne!(
            a,
            tips_signature(
                vec!["a".into(), "b".into()],
                Some("a"),
                Some("refs/heads/x")
            )
        );
        assert_ne!(
            a,
            tips_signature(
                vec!["a".into(), "c".into()],
                Some("a"),
                Some("refs/heads/main")
            )
        );
    }
}
