//! Which changes a list of named files and folders means.

use std::collections::HashMap;

use barrage_core::{ChangeKind, FileChange, RepoPath};

/// Named paths, compared without case like every path in Barrage.
pub(crate) struct Selection<'a> {
    named: &'a [RepoPath],
    by_key: HashMap<&'a str, usize>,
}

impl<'a> Selection<'a> {
    pub(crate) fn new(named: &'a [RepoPath]) -> Self {
        let by_key = named.iter().enumerate().map(|(i, p)| (p.key(), i));
        Self {
            named,
            by_key: by_key.collect(),
        }
    }

    pub(crate) fn names(&self, path: &RepoPath) -> bool {
        self.by_key.contains_key(path.key())
    }

    /// Position of the named path that is `path` or a folder above it.
    fn position(&self, path: &RepoPath) -> Option<usize> {
        let mut key = path.key();
        loop {
            if let Some(at) = self.by_key.get(key) {
                return Some(*at);
            }
            key = key.rsplit_once('/')?.0;
        }
    }

    pub(crate) fn covers(&self, path: &RepoPath) -> bool {
        self.position(path).is_some()
    }

    /// The selected changes that `wanted` accepts, in the order of the names.
    pub(crate) fn pick<'c>(
        &self,
        changes: &'c [FileChange],
        wanted: impl Fn(&FileChange) -> bool,
    ) -> Vec<&'c FileChange> {
        let mut picked: Vec<_> = changes
            .iter()
            .filter(|c| wanted(c))
            .filter_map(|c| Some((self.position(&c.path)?, c)))
            .collect();
        picked.sort_by_key(|(at, _)| *at);
        picked.into_iter().map(|(_, c)| c).collect()
    }

    /// The named paths, each in git's spelling if it is itself a changed file.
    pub(crate) fn spelled_like(&self, changes: &[FileChange]) -> Vec<RepoPath> {
        let mut paths = self.named.to_vec();
        for change in changes {
            if let Some(at) = self.by_key.get(change.path.key()) {
                paths[*at] = change.path.clone();
            }
        }
        paths
    }
}

/// The old path of a staged rename.
pub(crate) fn renamed_from(change: &FileChange) -> Option<&RepoPath> {
    match &change.staged {
        Some(ChangeKind::Renamed { from }) => Some(from),
        _ => None,
    }
}
