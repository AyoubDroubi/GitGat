//! The Assets view: every protected file of the repository, filtered, grouped
//! and cut into pages here, so that the UI never holds the whole list.
//!
//! [`load`] is the slow part (a repository can protect 500,000 files). What it
//! learns from the default branch is kept for as long as that branch's tree
//! and the local `info/attributes` stay the same; a file-system event only
//! moves the new files and the local changes. [`page`] reads memory.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, PoisonError},
};

use barrage_core::{AssetKind, FileChange, RepoPath};
use barrage_lfs::{Asset, list_assets, lockable_paths, new_asset};
use serde::{Deserialize, Serialize};

use crate::{
    api::{changes::letter, repo::join_error},
    error::ApiError,
    state::{AppState, AttributesStamp, LockKey, OpenRepo},
};

/// Rows in one page at most, whatever the caller asks for.
pub const MAX_PAGE: usize = 500;
/// Names of files that cannot be listed, sent to the UI at most.
const UNLISTED_SHOWN: usize = 100;
/// Folders offered as a filter at most; `Facets::folder_total` has them all.
const FOLDERS_SHOWN: usize = 200;

// ---- what is kept ---------------------------------------------------------

struct Entry {
    asset: Asset,
    /// Lower-cased `asset.level`, which level actors are grouped by.
    level_key: Option<Box<str>>,
}

impl From<Asset> for Entry {
    fn from(asset: Asset) -> Self {
        Self {
            level_key: asset.level.as_ref().map(|l| l.to_lowercase().into()),
            asset,
        }
    }
}

impl Entry {
    fn key(&self) -> &str {
        self.asset.path.key()
    }

    fn order(&self) -> (&str, &str) {
        (self.key(), self.asset.path.as_str())
    }

    /// Where a person looks for it: level actors count as being in the folder
    /// of their level, not in Unreal's generated one.
    fn place(&self) -> (&str, &str) {
        match (&self.level_key, &self.asset.level) {
            (Some(key), Some(level)) => (key, level),
            _ => self.order(),
        }
    }
}

/// The protected files of the default branch.
pub(crate) struct Base {
    key: Option<LockKey>,
    source: String,
    tree: String,
    /// Sorted by path, ignoring case.
    files: Vec<Entry>,
    unlisted: Vec<String>,
    /// Working-tree files that are not in `files`, and whether the rules of
    /// this tree protect them.
    checked: Mutex<HashMap<RepoPath, bool>>,
}

impl Base {
    fn contains(&self, path: &RepoPath) -> bool {
        self.files
            .binary_search_by(|e| e.key().cmp(path.key()))
            .is_ok()
    }
}

/// How a file differs from the last commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalChange {
    /// The letter the Changes view shows: `A M D R C T ?`, `U` for a conflict.
    pub status: &'static str,
    pub staged: bool,
    pub unstaged: bool,
}

/// The local changes of one status, by path.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalChanges(HashMap<RepoPath, LocalChange>);

impl LocalChanges {
    pub(crate) fn of(changes: &[FileChange]) -> Self {
        let mut map: HashMap<RepoPath, LocalChange> = changes
            .iter()
            .map(|c| {
                let side = c.unstaged.as_ref().or(c.staged.as_ref());
                let change = LocalChange {
                    status: if c.conflicted {
                        "U"
                    } else {
                        side.map_or("M", letter)
                    },
                    staged: c.staged.is_some(),
                    unstaged: c.unstaged.is_some() || c.conflicted,
                };
                (c.path.clone(), change)
            })
            .collect();
        // Git reports a rename under the new name only; the old file is gone.
        for c in changes {
            for (kind, staged) in [(&c.staged, true), (&c.unstaged, false)] {
                if let Some(barrage_core::ChangeKind::Renamed { from }) = kind {
                    map.entry(from.clone()).or_insert(LocalChange {
                        status: "D",
                        staged,
                        unstaged: !staged,
                    });
                }
            }
        }
        Self(map)
    }
}

/// One consistent state of the whole list.
pub(crate) struct Snapshot {
    revision: u64,
    base: Arc<Base>,
    /// Protected files of the working tree that are not on the default
    /// branch, sorted like `base.files`.
    new: Vec<Entry>,
    new_unlisted: Vec<String>,
    local: Arc<LocalChanges>,
    /// The last filter result: scrolling asks for the same one again.
    view: Mutex<Option<Arc<View>>>,
}

impl Snapshot {
    /// Whether nothing a page shows differs.
    fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.base, &other.base)
            && self.local == other.local
            && self.new_unlisted == other.new_unlisted
            && self.new.len() == other.new.len()
            && self.new.iter().zip(&other.new).all(|(a, b)| {
                // Paths compare without case.
                a.asset == b.asset && a.asset.path.as_str() == b.asset.path.as_str()
            })
    }

    fn len(&self) -> usize {
        self.base.files.len() + self.new.len()
    }

    fn entry(&self, at: At) -> &Entry {
        let base = &self.base.files;
        base.get(at).unwrap_or_else(|| &self.new[at - base.len()])
    }

    /// Every file, sorted by path.
    fn sorted(&self) -> impl Iterator<Item = (At, &Entry)> {
        let base = &self.base.files;
        let (mut i, mut n) = (0, 0);
        std::iter::from_fn(move || {
            let from_base = match (base.get(i), self.new.get(n)) {
                (Some(b), Some(new)) => b.order() <= new.order(),
                (b, _) => b.is_some(),
            };
            let at = if from_base {
                i += 1;
                i - 1
            } else {
                n += 1;
                base.len() + n - 1
            };
            (at < self.len()).then(|| (at, self.entry(at)))
        })
    }

    fn change(&self, entry: &Entry) -> Option<LocalChange> {
        self.local.0.get(&entry.asset.path).copied()
    }

    fn summary(&self, generation: u64) -> AssetsSummary {
        let mut unlisted: Vec<String> = self
            .base
            .unlisted
            .iter()
            .chain(&self.new_unlisted)
            .cloned()
            .collect();
        unlisted.sort();
        unlisted.dedup();
        AssetsSummary {
            generation,
            revision: self.revision,
            source: self.base.source.clone(),
            tree: self.base.tree.clone(),
            total: self.len(),
            unlisted_total: unlisted.len(),
            unlisted: {
                unlisted.truncate(UNLISTED_SHOWN);
                unlisted
            },
        }
    }
}

// ---- loading --------------------------------------------------------------

/// The state of the list after a [`load`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetsSummary {
    /// Open counter, as in the status view.
    pub generation: u64,
    /// Changes whenever a page could look different.
    pub revision: u64,
    /// The remote-tracking branch the rules and files come from.
    pub source: String,
    /// Tree id of that branch.
    pub tree: String,
    /// Protected files, without any filter.
    pub total: usize,
    /// Names Barrage cannot use, so nobody knows whether they are protected
    /// (at most 100).
    pub unlisted: Vec<String>,
    pub unlisted_total: usize,
}

/// Brings the list up to date. Slow the first time for a default-branch tree;
/// after that only new files and local changes are looked at. Ends early when
/// another repository is opened.
///
/// Fails closed: after an error there is no list until a load succeeds.
pub async fn load(state: &AppState, repo: u64) -> Result<AssetsSummary, ApiError> {
    let repo = state.repo(repo).await?;
    let _turn = state.assets_turn().await;
    let result = refresh(state, &repo).await;
    if result.is_err() {
        state.with_assets(repo.generation, |cache| cache.shown = None);
    }
    result
}

async fn refresh(state: &AppState, repo: &OpenRepo) -> Result<AssetsSummary, ApiError> {
    let base = base(state, repo).await?;
    let (new, new_unlisted) = new_files(repo, &base).await?;
    state
        .with_assets(repo.generation, |cache| {
            let mut next = Snapshot {
                revision: 0,
                base,
                new,
                new_unlisted,
                local: Arc::clone(&cache.local),
                view: Mutex::default(),
            };
            if let Some(shown) = &cache.shown
                && shown.same_as(&next)
            {
                return shown.summary(repo.generation);
            }
            next.revision = state.next_asset_revision();
            let summary = next.summary(repo.generation);
            cache.shown = Some(Arc::new(next));
            summary
        })
        .ok_or_else(replaced)
}

/// Another repository was opened meanwhile.
fn replaced() -> ApiError {
    ApiError::new("cancelled", "another repository was opened")
}

/// The protected files of the default branch, from the cache when its tree
/// and the local attributes file are the ones they were read with.
async fn base(state: &AppState, repo: &OpenRepo) -> Result<Arc<Base>, ApiError> {
    // Read before the listing: an edit during it makes the next load repeat it.
    let stamp = AttributesStamp::read(&repo.info_attributes);
    let key = |tree: &str| {
        stamp.clone().map(|attributes| LockKey {
            root: repo.root.clone(),
            tree: tree.to_owned(),
            attributes,
        })
    };
    let source = repo.git.default_branch(&repo.cancel).await?;
    let tree = repo.git.default_branch_tree(&repo.cancel).await?;
    let wanted = key(&tree);
    let cached = state
        .with_assets(repo.generation, |cache| cache.base.clone())
        .ok_or_else(replaced)?;
    if let Some(base) = cached
        && wanted.is_some()
        && base.key == wanted
        && base.source == source
    {
        return Ok(base);
    }

    state.count_asset_listing();
    let list = list_assets(&repo.git, &repo.cancel).await?;
    let base = tokio::task::spawn_blocking({
        let key = key(&list.tree);
        move || Base {
            key,
            source: list.source,
            tree: list.tree,
            files: list
                .assets
                .into_iter()
                .filter(|a| !a.is_new)
                .map(Entry::from)
                .collect(),
            unlisted: list
                .unlisted
                .into_iter()
                .filter(|f| !f.is_new)
                .map(|f| f.name)
                .collect(),
            checked: Mutex::default(),
        }
    })
    .await
    .map_err(join_error)?;
    let base = Arc::new(base);
    state
        .with_assets(repo.generation, |cache| {
            cache.base = Some(Arc::clone(&base));
        })
        .ok_or_else(replaced)?;
    Ok(base)
}

/// Protected files of the working tree that are not on the default branch,
/// and names that cannot be used. The rules are asked only about paths this
/// tree has not answered for yet.
async fn new_files(
    repo: &OpenRepo,
    base: &Arc<Base>,
) -> Result<(Vec<Entry>, Vec<String>), ApiError> {
    let listing = repo.git.worktree_files(&repo.cancel).await?;
    let known = Arc::clone(base);
    let (mut protected, unknown) = tokio::task::spawn_blocking(move || {
        let checked = known.checked.lock().unwrap_or_else(PoisonError::into_inner);
        let mut seen = HashSet::new();
        let (mut protected, mut unknown) = (Vec::new(), Vec::new());
        for path in listing.files {
            if known.contains(&path) {
                continue;
            }
            match checked.get(&path) {
                Some(false) => {}
                // A path in conflict is listed once per side.
                _ if !seen.insert(path.clone()) => {}
                Some(true) => protected.push(path),
                None => unknown.push(path),
            }
        }
        (protected, unknown)
    })
    .await
    .map_err(join_error)?;

    if !unknown.is_empty() {
        let found = lockable_paths(&repo.git, &base.tree, &unknown, &repo.cancel).await?;
        let mut checked = base.checked.lock().unwrap_or_else(PoisonError::into_inner);
        checked.extend(unknown.into_iter().map(|p| (p, false)));
        checked.extend(found.iter().map(|p| (p.clone(), true)));
        protected.extend(found);
    }

    let root = repo.git.root().to_path_buf();
    let new = tokio::task::spawn_blocking(move || {
        let mut new: Vec<Entry> = protected
            .into_iter()
            .filter_map(|path| new_asset(&root, path))
            .map(Entry::from)
            .collect();
        new.sort_by(|a, b| a.order().cmp(&b.order()));
        new
    })
    .await
    .map_err(join_error)?;
    Ok((new, listing.unusable))
}

// ---- filtering, grouping and paging ---------------------------------------

/// Index into the default-branch files, then the new ones.
type At = usize;

/// What the list is sorted by. A level keeps its actors below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    /// Folder by folder.
    #[default]
    Path,
    Name,
    Kind,
    Size,
    Change,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AssetQuery {
    /// Part of the path, in any case.
    pub search: String,
    /// `AssetKind::as_str`; all kinds when missing.
    pub kind: Option<String>,
    /// Only files below this folder; everything when empty.
    pub folder: String,
    /// Only files with a local change.
    pub changed: bool,
    /// Levels whose actors are listed one by one, by path (`""` for actors
    /// whose level is not known).
    pub expanded: Vec<String>,
    pub sort: SortBy,
    pub descending: bool,
}

/// Actors of one level that match the filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Actors {
    pub count: usize,
    /// How many of them have a local change.
    pub changed: usize,
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AssetRow {
    Asset {
        path: String,
        kind: &'static str,
        /// `None` when it cannot be known without a download.
        size: Option<u64>,
        /// Not on the default branch yet.
        is_new: bool,
        change: Option<LocalChange>,
        /// Shown below the level it belongs to.
        nested: bool,
        /// For a level: its actors, when any match.
        actors: Option<Actors>,
    },
    /// Actors of a level that is itself not in the filtered list.
    Group {
        /// `None` when the level is not known.
        level: Option<String>,
        actors: Actors,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderCount {
    pub name: String,
    pub count: usize,
}

/// What each filter would give, every one counted with the others applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Facets {
    pub kinds: BTreeMap<&'static str, usize>,
    pub changed: usize,
    /// Folders directly below the chosen one that hold matching files, by
    /// name (at most 200).
    pub folders: Vec<FolderCount>,
    pub folder_total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetsPage {
    /// The state of the list this was cut from.
    pub revision: u64,
    pub offset: usize,
    /// Rows of the whole filtered list, with groups folded as asked.
    pub total_rows: usize,
    /// Files that match, folded or not.
    pub matches: usize,
    pub rows: Vec<AssetRow>,
    pub facets: Option<Facets>,
}

enum Row {
    File { at: At, group: Option<usize> },
    Group(usize),
    Actor(At),
}

struct Group {
    /// Lower-cased level path, `None` when the level is not known.
    key: Option<Box<str>>,
    level: Option<String>,
    members: Vec<At>,
    changed: usize,
    expanded: bool,
}

/// A filter result.
struct View {
    query: AssetQuery,
    rows: Vec<Row>,
    groups: Vec<Group>,
    matches: usize,
    facets: Facets,
}

/// `search` or `folder` as paths are compared: lower-case, `/`-separated.
fn needle(text: &str) -> String {
    text.trim().replace('\\', "/").to_lowercase()
}

fn parse_kind(name: &str) -> Result<AssetKind, ApiError> {
    AssetKind::ALL
        .into_iter()
        .find(|k| k.as_str() == name)
        .ok_or_else(|| ApiError::invalid_input(format!("unknown asset kind `{name}`")))
}

impl View {
    fn build(list: &Snapshot, query: AssetQuery) -> Result<Self, ApiError> {
        let search = needle(&query.search);
        let kind = query.kind.as_deref().map(parse_kind).transpose()?;
        let folder = needle(&query.folder).trim_matches('/').to_owned();
        let depth = if folder.is_empty() {
            0
        } else {
            folder.split('/').count()
        };
        let in_folder = |key: &str| {
            folder.is_empty()
                || key
                    .strip_prefix(folder.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        let expanded: HashSet<String> = query.expanded.iter().map(|l| l.to_lowercase()).collect();

        let mut kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut folders: HashMap<&str, FolderCount> = HashMap::new();
        let mut changed_total = 0;
        let mut files: Vec<At> = Vec::new();
        let mut groups: Vec<Group> = Vec::new();
        let mut group_of: HashMap<Option<&str>, usize> = HashMap::new();
        let mut matches = 0;

        for (at, entry) in list.sorted() {
            let level_key = entry.level_key.as_deref();
            let found = search.is_empty()
                || entry.key().contains(&search)
                || level_key.is_some_and(|l| l.contains(&search));
            let (place_key, place) = entry.place();
            if !found || !in_folder(place_key) {
                continue;
            }
            let own_kind = entry.asset.kind;
            let of_kind = kind.is_none_or(|k| k == own_kind);
            let changed = !list.local.0.is_empty() && list.change(entry).is_some();
            if of_kind && changed {
                changed_total += 1;
            }
            if query.changed && !changed {
                continue;
            }
            *kinds.entry(own_kind.as_str()).or_default() += 1;
            if !of_kind {
                continue;
            }
            matches += 1;
            // The folder one step further down, unless the file is right here.
            let below = |path: &'_ str| path.split('/').count() > depth + 1;
            if below(place_key)
                && let Some(key) = place_key.split('/').nth(depth)
            {
                folders
                    .entry(key)
                    .or_insert_with(|| FolderCount {
                        name: place.split('/').nth(depth).unwrap_or(key).to_owned(),
                        count: 0,
                    })
                    .count += 1;
            }
            if own_kind != AssetKind::LevelActor {
                files.push(at);
                continue;
            }
            let group = *group_of.entry(level_key).or_insert_with(|| {
                groups.push(Group {
                    key: level_key.map(Into::into),
                    level: entry.asset.level.clone(),
                    members: Vec::new(),
                    changed: 0,
                    expanded: expanded.contains(level_key.unwrap_or_default()),
                });
                groups.len() - 1
            });
            groups[group].members.push(at);
            groups[group].changed += usize::from(changed);
        }

        let mut folders: Vec<FolderCount> = folders.into_values().collect();
        folders.sort_by_cached_key(|f| f.name.to_lowercase());
        let folder_total = folders.len();
        folders.truncate(FOLDERS_SHOWN);
        let mut rows = arrange(list, &files, &groups, group_of);
        if query.sort != SortBy::Path || query.descending {
            rows = sorted(list, rows, &groups, query.sort, query.descending);
        }
        Ok(Self {
            query,
            rows,
            groups,
            matches,
            facets: Facets {
                kinds,
                changed: changed_total,
                folders,
                folder_total,
            },
        })
    }

    fn actors(&self, group: usize) -> Actors {
        let g = &self.groups[group];
        Actors {
            count: g.members.len(),
            changed: g.changed,
            expanded: g.expanded,
        }
    }

    fn row(&self, list: &Snapshot, row: &Row) -> AssetRow {
        let (at, nested, actors) = match *row {
            Row::Group(g) => {
                return AssetRow::Group {
                    level: self.groups[g].level.clone(),
                    actors: self.actors(g),
                };
            }
            Row::File { at, group } => (at, false, group.map(|g| self.actors(g))),
            Row::Actor(at) => (at, true, None),
        };
        let entry = list.entry(at);
        AssetRow::Asset {
            path: entry.asset.path.as_str().to_owned(),
            kind: entry.asset.kind.as_str(),
            size: entry.asset.size,
            is_new: entry.asset.is_new,
            change: list.change(entry),
            nested,
            actors,
        }
    }
}

/// Puts each group under its level, or in the level's place when the level is
/// not among `files`; groups without a level come last.
fn arrange<'a>(
    list: &'a Snapshot,
    files: &[At],
    groups: &[Group],
    mut group_of: HashMap<Option<&'a str>, usize>,
) -> Vec<Row> {
    let mut placed: Vec<(At, Option<usize>)> = Vec::with_capacity(files.len());
    for &at in files {
        // Only a level can own a group: the keys end in `.umap`.
        let group = if group_of.is_empty() {
            None
        } else {
            group_of.remove(&Some(list.entry(at).key()))
        };
        placed.push((at, group));
    }
    let mut orphans: Vec<usize> = group_of.into_values().collect();
    orphans.sort_by(|a, b| match (&groups[*a].key, &groups[*b].key) {
        (Some(a), Some(b)) => a.cmp(b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });

    let mut rows = Vec::with_capacity(placed.len() + orphans.len());
    let open = |rows: &mut Vec<Row>, group: usize| {
        if groups[group].expanded {
            rows.extend(groups[group].members.iter().map(|&at| Row::Actor(at)));
        }
    };
    let mut orphans = orphans.into_iter().peekable();
    for (at, group) in placed {
        let key = list.entry(at).key();
        while let Some(orphan) = orphans.next_if(|&g| {
            groups[g]
                .key
                .as_deref()
                .is_some_and(|k| k.cmp(key) == Ordering::Less)
        }) {
            rows.push(Row::Group(orphan));
            open(&mut rows, orphan);
        }
        rows.push(Row::File { at, group });
        if let Some(group) = group {
            open(&mut rows, group);
        }
    }
    for orphan in orphans {
        rows.push(Row::Group(orphan));
        open(&mut rows, orphan);
    }
    rows
}

/// What a row is compared by. What is not known comes last, also when turned
/// round, and the same values stay in the order of their paths.
struct SortKey {
    unknown: bool,
    number: u64,
    text: String,
}

fn sort_key(list: &Snapshot, row: &Row, groups: &[Group], by: SortBy) -> SortKey {
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let known = |number: u64, text: String| SortKey {
        unknown: false,
        number,
        text,
    };
    let unknown = SortKey {
        unknown: true,
        number: 0,
        text: String::new(),
    };
    let (entry, group) = match *row {
        Row::File { at, group } => (Some(list.entry(at)), group),
        Row::Actor(at) => (Some(list.entry(at)), None),
        Row::Group(group) => (None, Some(group)),
    };
    match by {
        SortBy::Path => known(0, String::new()),
        SortBy::Name => match (entry, group.and_then(|g| groups[g].key.as_deref())) {
            (Some(entry), _) => known(0, name(entry.key())),
            (None, Some(level)) => known(0, name(level)),
            (None, None) => unknown,
        },
        SortBy::Kind => {
            let kind = entry.map_or(AssetKind::LevelActor, |e| e.asset.kind);
            known(0, kind.as_str().to_owned())
        }
        SortBy::Size => match entry.and_then(|e| e.asset.size) {
            Some(size) => known(size, String::new()),
            None => unknown,
        },
        SortBy::Change => match entry.and_then(|e| list.change(e)) {
            Some(change) => known(0, change.status.to_owned()),
            None if group.is_some_and(|g| groups[g].changed > 0) => known(1, String::new()),
            None => unknown,
        },
    }
}

fn sorted(
    list: &Snapshot,
    rows: Vec<Row>,
    groups: &[Group],
    by: SortBy,
    descending: bool,
) -> Vec<Row> {
    let mut blocks: Vec<(SortKey, Vec<Row>)> = Vec::new();
    for row in rows {
        match blocks.last_mut() {
            Some((_, block)) if matches!(row, Row::Actor(_)) => block.push(row),
            _ => blocks.push((sort_key(list, &row, groups, by), vec![row])),
        }
    }
    if by == SortBy::Path {
        blocks.reverse();
    } else {
        blocks.sort_by(|(a, _), (b, _)| {
            let order = (a.number, &a.text).cmp(&(b.number, &b.text));
            let order = if descending { order.reverse() } else { order };
            a.unknown.cmp(&b.unknown).then(order)
        });
    }
    blocks.into_iter().flat_map(|(_, block)| block).collect()
}

/// At most [`MAX_PAGE`] rows of the filtered list from `offset`; `facets` adds
/// the filter counts. `assets_not_loaded` until a [`load`] has succeeded.
pub async fn page(
    state: &AppState,
    repo: u64,
    query: AssetQuery,
    offset: usize,
    limit: usize,
    facets: bool,
) -> Result<AssetsPage, ApiError> {
    let repo = state.repo(repo).await?;
    let list = state
        .with_assets(repo.generation, |cache| cache.shown.clone())
        .flatten()
        .ok_or_else(|| {
            ApiError::new(
                "assets_not_loaded",
                "the protected files are not listed yet",
            )
        })?;
    tokio::task::spawn_blocking(move || cut(&list, query, offset, limit, facets))
        .await
        .map_err(join_error)?
}

fn cut(
    list: &Snapshot,
    query: AssetQuery,
    offset: usize,
    limit: usize,
    facets: bool,
) -> Result<AssetsPage, ApiError> {
    let held = || list.view.lock().unwrap_or_else(PoisonError::into_inner);
    let cached = held().clone().filter(|v| v.query == query);
    let view = match cached {
        Some(view) => view,
        None => {
            let view = Arc::new(View::build(list, query)?);
            *held() = Some(Arc::clone(&view));
            view
        }
    };
    Ok(AssetsPage {
        revision: list.revision,
        offset,
        total_rows: view.rows.len(),
        matches: view.matches,
        rows: view
            .rows
            .iter()
            .skip(offset)
            .take(limit.min(MAX_PAGE))
            .map(|row| view.row(list, row))
            .collect(),
        facets: facets.then(|| view.facets.clone()),
    })
}

#[cfg(test)]
mod tests {
    use barrage_core::{ChangeKind, asset_kind, level_of_actor};

    use super::*;

    fn path(s: &str) -> RepoPath {
        RepoPath::parse(s).unwrap()
    }

    fn entries(paths: &[&str], is_new: bool) -> Vec<Entry> {
        let mut all: Vec<Entry> = paths
            .iter()
            .map(|p| {
                let path = path(p);
                Entry::from(Asset {
                    kind: asset_kind(&path),
                    level: level_of_actor(&path),
                    path,
                    size: Some(1),
                    is_new,
                })
            })
            .collect();
        all.sort_by(|a, b| a.order().cmp(&b.order()));
        all
    }

    fn snapshot(base: Vec<Entry>, new: Vec<Entry>, changed: &[&str]) -> Snapshot {
        let modified = LocalChange {
            status: "M",
            staged: false,
            unstaged: true,
        };
        Snapshot {
            revision: 1,
            base: Arc::new(Base {
                key: None,
                source: "origin/main".into(),
                tree: String::new(),
                files: base,
                unlisted: Vec::new(),
                checked: Mutex::default(),
            }),
            new,
            new_unlisted: Vec::new(),
            local: Arc::new(LocalChanges(
                changed.iter().map(|p| (path(p), modified)).collect(),
            )),
            view: Mutex::default(),
        }
    }

    const TOWN: &str = "Content/Maps/Town.umap";
    const TOWN_ACTORS: [&str; 2] = [
        "Content/__ExternalActors__/Maps/Town/A/BC/One.uasset",
        "Content/__ExternalActors__/Maps/Town/A/BD/Two.uasset",
    ];

    /// Town has its level file, Cave does not, Odd tells no level.
    fn sample() -> Snapshot {
        snapshot(
            entries(
                &[
                    "Content/BP_Hero.uasset",
                    TOWN,
                    TOWN_ACTORS[0],
                    TOWN_ACTORS[1],
                    "Content/__ExternalActors__/Maps/Cave/1/23/Three.uasset",
                    "Content/__ExternalActors__/Odd.uasset",
                    "Content/Maps/T_Sky.uasset",
                    "Art/rock.fbx",
                ],
                false,
            ),
            entries(&["Content/BP_New.uasset"], true),
            &[TOWN_ACTORS[1], "Content/BP_New.uasset"],
        )
    }

    fn ask(list: &Snapshot, query: AssetQuery) -> AssetsPage {
        cut(list, query, 0, 100, true).unwrap()
    }

    /// One short text per row.
    fn shown(page: &AssetsPage) -> Vec<String> {
        page.rows
            .iter()
            .map(|r| match r {
                AssetRow::Asset {
                    path,
                    nested,
                    actors,
                    ..
                } => format!(
                    "{}{path}{}",
                    if *nested { "  " } else { "" },
                    actors
                        .as_ref()
                        .map(|a| format!(" +{}/{}", a.changed, a.count))
                        .unwrap_or_default()
                ),
                AssetRow::Group { level, actors } => {
                    format!("[{level:?}] {}/{}", actors.changed, actors.count)
                }
            })
            .collect()
    }

    #[test]
    fn actors_are_folded_under_their_level_or_in_its_place() {
        let page = ask(&sample(), AssetQuery::default());
        assert_eq!(
            shown(&page),
            [
                "Art/rock.fbx",
                "Content/BP_Hero.uasset",
                "Content/BP_New.uasset",
                "[Some(\"Content/Maps/Cave.umap\")] 0/1",
                "Content/Maps/T_Sky.uasset",
                "Content/Maps/Town.umap +1/2",
                "[None] 0/1",
            ]
        );
        assert_eq!((page.matches, page.total_rows), (9, 7));
        let facets = page.facets.unwrap();
        assert_eq!(facets.kinds["levelActor"], 4);
        assert_eq!(facets.kinds["blueprint"], 2);
        assert_eq!(facets.changed, 2);
    }

    #[test]
    fn expanded_levels_list_their_actors_in_any_case() {
        let page = ask(
            &sample(),
            AssetQuery {
                kind: Some("levelActor".into()),
                expanded: vec![TOWN.to_uppercase(), String::new()],
                ..AssetQuery::default()
            },
        );
        assert_eq!(
            shown(&page),
            [
                "[Some(\"Content/Maps/Cave.umap\")] 0/1".to_owned(),
                "[Some(\"Content/Maps/Town.umap\")] 1/2".to_owned(),
                format!("  {}", TOWN_ACTORS[0]),
                format!("  {}", TOWN_ACTORS[1]),
                "[None] 0/1".to_owned(),
                "  Content/__ExternalActors__/Odd.uasset".to_owned(),
            ]
        );
    }

    #[test]
    fn each_filter_narrows_and_counts_ignore_only_themselves() {
        let list = sample();
        let page = ask(
            &list,
            AssetQuery {
                search: " content\\MAPS\\town ".into(),
                ..AssetQuery::default()
            },
        );
        assert_eq!(shown(&page), ["Content/Maps/Town.umap +1/2"]);

        let page = ask(
            &list,
            AssetQuery {
                kind: Some("blueprint".into()),
                changed: true,
                ..AssetQuery::default()
            },
        );
        assert_eq!(shown(&page), ["Content/BP_New.uasset"]);
        let facets = page.facets.unwrap();
        // Kinds count under "changed", "changed" under the kind.
        assert_eq!(
            facets.kinds,
            BTreeMap::from([("blueprint", 1), ("levelActor", 1)])
        );
        assert_eq!(facets.changed, 1);

        let e = cut(
            &list,
            AssetQuery {
                kind: Some("hero".into()),
                ..AssetQuery::default()
            },
            0,
            1,
            false,
        )
        .unwrap_err();
        assert_eq!(e.kind, "invalid_input");
    }

    #[test]
    fn actors_are_in_the_folder_of_their_level() {
        let list = sample();
        let folders = |folder: &str| {
            let page = ask(
                &list,
                AssetQuery {
                    folder: folder.into(),
                    ..AssetQuery::default()
                },
            );
            let names: Vec<(String, usize)> = page
                .facets
                .unwrap()
                .folders
                .into_iter()
                .map(|f| (f.name, f.count))
                .collect();
            (page.matches, names)
        };
        let named = |l: &[(&str, usize)]| -> Vec<(String, usize)> {
            l.iter().map(|(n, c)| ((*n).to_owned(), *c)).collect()
        };
        assert_eq!(folders(""), (9, named(&[("Art", 1), ("Content", 8)])));
        assert_eq!(
            folders("content"),
            (8, named(&[("__ExternalActors__", 1), ("Maps", 5)]))
        );
        assert_eq!(folders("Content/Maps/"), (5, named(&[])));
        // A folder is not a prefix of a name.
        assert_eq!(folders("Cont").0, 0);
    }

    #[test]
    fn a_flat_repository_does_not_send_every_folder() {
        let names: Vec<String> = (0..300).map(|i| format!("D{i:03}/T_A.uasset")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let list = snapshot(entries(&names, false), Vec::new(), &[]);
        let facets = ask(&list, AssetQuery::default()).facets.unwrap();
        assert_eq!((facets.folders.len(), facets.folder_total), (200, 300));
        assert_eq!(facets.folders[0].name, "D000");
    }

    #[test]
    fn a_click_on_a_header_sorts_and_a_level_keeps_its_actors() {
        let mut list = sample();
        for (path, size) in [("Art/rock.fbx", Some(9)), ("Content/BP_Hero.uasset", None)] {
            let base = Arc::get_mut(&mut list.base).unwrap();
            let entry = base
                .files
                .iter_mut()
                .find(|e| e.asset.path.as_str() == path);
            entry.unwrap().asset.size = size;
        }
        let names = |sort, descending| -> Vec<String> {
            let query = AssetQuery {
                sort,
                descending,
                expanded: vec![TOWN.into()],
                ..AssetQuery::default()
            };
            let last = |p: &str| p.rsplit('/').next().unwrap().to_owned();
            ask(&list, query)
                .rows
                .iter()
                .map(|row| match row {
                    AssetRow::Asset { path, .. } => last(path),
                    AssetRow::Group { level, .. } => level.as_deref().map_or("?".into(), last),
                })
                .collect()
        };
        assert_eq!(
            names(SortBy::Name, false),
            [
                "BP_Hero.uasset",
                "BP_New.uasset",
                "Cave.umap",
                "rock.fbx",
                "T_Sky.uasset",
                "Town.umap",
                "One.uasset",
                "Two.uasset",
                "?"
            ]
        );
        let largest = names(SortBy::Size, true);
        assert_eq!(largest[0], "rock.fbx");
        // Its size is not known, so it is not among the smallest either.
        assert!(!names(SortBy::Size, false)[..4].contains(&"BP_Hero.uasset".to_owned()));
        assert_eq!(names(SortBy::Change, false)[0], "BP_New.uasset");
    }

    #[test]
    fn pages_are_cut_from_one_list_and_have_a_ceiling() {
        let names: Vec<String> = (0..1200).map(|i| format!("A/T_{i:04}.uasset")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let list = snapshot(entries(&names, false), Vec::new(), &[]);
        let page = |offset, limit| cut(&list, AssetQuery::default(), offset, limit, false).unwrap();
        assert_eq!(page(0, usize::MAX).rows.len(), MAX_PAGE);
        let last = page(1190, 100);
        assert_eq!((last.rows.len(), last.total_rows), (10, 1200));
        assert_eq!(shown(&last)[0], "A/T_1190.uasset");
        assert!(last.facets.is_none());
        assert!(page(5000, 10).rows.is_empty());
    }

    #[test]
    fn a_renamed_file_is_gone_under_its_old_name() {
        let change = |p: &str, staged, unstaged, conflicted| FileChange {
            path: path(p),
            staged,
            unstaged,
            conflicted,
            head_oid: None,
            index_oid: None,
        };
        let from = path("a.uasset");
        let local = LocalChanges::of(&[
            change(
                "b.uasset",
                Some(ChangeKind::Renamed { from }),
                Some(ChangeKind::Modified),
                false,
            ),
            change("c.uasset", None, None, true),
        ]);
        let get = |p: &str| {
            let c = local.0[&path(p)];
            (c.status, c.staged, c.unstaged)
        };
        assert_eq!(get("a.uasset"), ("D", true, false));
        assert_eq!(get("b.uasset"), ("M", true, true));
        assert_eq!(get("c.uasset"), ("U", false, true));
    }

    /// `cargo test --release -p barrage-gate --lib -- --ignored --nocapture`
    #[test]
    #[ignore = "measurement, not a check"]
    fn measure_filtering_half_a_million_files() {
        let names: Vec<String> = (0..500_000)
            .map(|i| {
                if i % 2 == 0 {
                    format!(
                        "Content/__ExternalActors__/Maps/L_{}/A/BC/{i:020}.uasset",
                        i % 140
                    )
                } else {
                    format!("Content/Set{}/BP_Asset{i}.uasset", i % 400)
                }
            })
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let list = snapshot(entries(&names, false), Vec::new(), &["Content/x.uasset"]);
        for search in ["", "asset49", "nothing like this"] {
            let started = std::time::Instant::now();
            let page = ask(
                &list,
                AssetQuery {
                    search: search.into(),
                    ..AssetQuery::default()
                },
            );
            println!(
                "`{search}`: {} matches in {:.2?}",
                page.matches,
                started.elapsed()
            );
        }
    }
}
