//! Which content a file has on the branches that matter for a lock.

use std::collections::HashMap;

use barrage_core::RepoPath;
use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, GitErrorKind, unfinished::ABSENT};

/// Blob ids of one file; `None` where it does not exist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BranchVersions {
    /// On the remote's default branch, as last fetched.
    pub at_default: Option<String>,
    /// Where the current branch left the default branch.
    pub at_merge_base: Option<String>,
    pub at_head: Option<String>,
}

impl GitCli {
    /// The blob id of every file of a tree or commit. Names that differ only in
    /// case are one file here; if their contents differ, the id is that of none.
    pub async fn tree_blobs(
        &self,
        tree_oid: &str,
        cancel: &CancellationToken,
    ) -> Result<HashMap<RepoPath, String>, GitError> {
        let mut blobs: HashMap<RepoPath, String> = HashMap::new();
        for file in self.tree_files(tree_oid, cancel).await?.files {
            blobs
                .entry(file.path)
                .and_modify(|oid| {
                    if *oid != file.oid {
                        "ambiguous".clone_into(oid);
                    }
                })
                .or_insert(file.oid);
        }
        Ok(blobs)
    }

    /// The versions of `paths`, in their order. Does not fetch.
    pub async fn branch_versions(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<Vec<BranchVersions>, GitError> {
        let branch = self.default_branch(cancel).await?;
        let default = self
            .commit_of(&format!("refs/remotes/{branch}"), cancel)
            .await?
            .ok_or_else(|| {
                GitError::specific(
                    GitErrorKind::NoDefaultBranch,
                    format!("`{branch}` is not there"),
                )
            })?;
        let head = self.commit_of("HEAD", cancel).await?;
        let base = match &head {
            Some(head) => self.merge_base(&default, head, cancel).await?,
            None => None,
        };
        let at_default = self.tree_blobs(&default, cancel).await?;
        let mut at = Vec::new();
        for commit in [&base, &head] {
            at.push(match commit {
                Some(commit) if *commit == default => at_default.clone(),
                Some(commit) => self.tree_blobs(commit, cancel).await?,
                None => HashMap::new(),
            });
        }
        Ok(paths
            .iter()
            .map(|path| BranchVersions {
                at_default: at_default.get(path).cloned(),
                at_merge_base: at[0].get(path).cloned(),
                at_head: at[1].get(path).cloned(),
            })
            .collect())
    }

    /// `None` when the two have nothing in common.
    async fn merge_base(
        &self,
        a: &str,
        b: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let out = run(self.command().args(["merge-base", a, b]), cancel).await?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        // It says no with a 1 and without a word.
        if out.code == 1 {
            return Ok(None);
        }
        out.ensure_success("git merge-base")?;
        Ok(Some(id))
    }

    /// The blob ids `paths` would get if they were staged now; `None` for a
    /// file that is not there. One that cannot be read is an error.
    pub async fn disk_blobs(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<Vec<Option<String>>, GitError> {
        let names: Vec<&str> = paths.iter().map(RepoPath::as_str).collect();
        let contents = self.contents(&names, cancel).await?;
        contents
            .into_iter()
            .zip(&names)
            .map(|(content, name)| match content.as_deref() {
                Some(ABSENT) => Ok(None),
                Some(_) => Ok(content),
                None => Err(GitError::Parse(format!("`{name}` cannot be read"))),
            })
            .collect()
    }
}
