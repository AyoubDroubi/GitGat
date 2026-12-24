//! Which changes a list of named files and folders means.

use std::collections::{HashMap, HashSet};

use barrage_core::{ChangeKind, FileChange, PathError, RepoPath};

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

    /// The named files and folders as `known` paths spell them, for git, which
    /// tells upper and lower case apart. One name can stand for two spellings
    /// (a folder renamed only in case), and then both are given. A name that
    /// nothing in `known` lies under stays as it is.
    pub(crate) fn spelled_as<'c>(
        &self,
        known: impl IntoIterator<Item = &'c RepoPath>,
    ) -> Result<Vec<RepoPath>, PathError> {
        let mut found: Vec<Vec<&str>> = vec![Vec::new(); self.named.len()];
        let mut seen = HashSet::new();
        for path in known {
            let (mut key, mut exact) = (path.key(), path.as_str());
            loop {
                if let Some(at) = self.by_key.get(key)
                    && seen.insert(exact)
                {
                    found[*at].push(exact);
                }
                let (Some((k, _)), Some((e, _))) = (key.rsplit_once('/'), exact.rsplit_once('/'))
                else {
                    break;
                };
                (key, exact) = (k, e);
            }
        }
        let mut paths = Vec::new();
        for (name, spellings) in self.named.iter().zip(found) {
            if spellings.is_empty() {
                paths.push(name.clone());
            }
            for spelling in spellings {
                paths.push(RepoPath::parse(spelling)?);
            }
        }
        Ok(paths)
    }
}

/// The old path of a staged rename.
pub(crate) fn renamed_from(change: &FileChange) -> Option<&RepoPath> {
    match &change.staged {
        Some(ChangeKind::Renamed { from }) => Some(from),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rp(path: &str) -> RepoPath {
        RepoPath::parse(path).unwrap()
    }

    #[test]
    fn names_become_every_spelling_git_knows() {
        let known = ["maps/a", "Maps/a", "Maps/sub/b", "c.txt"].map(rp);
        let named = ["MAPS", "C.txt", "maps/SUB", "other"].map(rp);
        let spelled = Selection::new(&named).spelled_as(&known).unwrap();
        let spelled: Vec<&str> = spelled.iter().map(RepoPath::as_str).collect();
        assert_eq!(spelled, ["maps", "Maps", "c.txt", "Maps/sub", "other"]);
    }
}
