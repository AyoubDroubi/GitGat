//! Working-tree status models, built by the git crate from `git status`.

use crate::path::RepoPath;

/// How a file differs in the index or the working tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed { from: RepoPath },
    Copied { from: RepoPath },
    TypeChanged,
    Untracked,
}

/// One entry of the status list: staged and unstaged sides are independent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: RepoPath,
    pub staged: Option<ChangeKind>,
    pub unstaged: Option<ChangeKind>,
    pub conflicted: bool,
    /// Blob id in HEAD (porcelain v2 `hH`); `None` for untracked, unmerged
    /// and index-new entries. Changes when HEAD moves to another version.
    pub head_oid: Option<String>,
    /// Blob id of the index entry (porcelain v2 `hI`); `None` for untracked
    /// and unmerged entries. Changes when the staged content changes.
    pub index_oid: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_change_holds_both_sides() {
        let path = RepoPath::parse("Content/Hero.uasset").unwrap();
        let change = FileChange {
            path: path.clone(),
            staged: Some(ChangeKind::Renamed {
                from: RepoPath::parse("Content/Old.uasset").unwrap(),
            }),
            unstaged: Some(ChangeKind::Modified),
            conflicted: false,
            head_oid: None,
            index_oid: None,
        };
        assert_eq!(change.clone(), change);
        assert_eq!(change.path, path);
    }
}
