//! How much a push would send.

use std::collections::HashSet;

use barrage_process::Output;
use tokio_util::sync::CancellationToken;

use crate::{
    GitError,
    blobs::{BlobRead, read_blobs},
    cli::{GitCli, size_in_pointer},
};

/// What a push would send at most. The server can have some of it already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outgoing {
    pub commits: usize,
    /// Different paths, however many versions of each are new.
    pub files: usize,
    /// Every new version, LFS files with their real size. Not compressed.
    pub bytes: u64,
    /// New versions that are not on this computer: `bytes` lacks them.
    pub unmeasured: usize,
}

/// An LFS pointer is smaller than this.
const LARGEST_POINTER: u64 = 1024;

impl GitCli {
    /// How many commits the checked-out one has behind it, itself included;
    /// 0 before the first.
    pub async fn count_commits(&self, cancel: &CancellationToken) -> Result<usize, GitError> {
        if crate::head_oid(self.root())?.is_none() {
            return Ok(0);
        }
        let spec = self.command().args(["rev-list", "--count", "HEAD", "--"]);
        let out = self.run_ok(spec, "git rev-list", cancel).await?;
        let count = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        count
            .parse()
            .map_err(|_| GitError::Parse(format!("unexpected count `{count}`")))
    }

    /// Counts what `branch` has and no branch of `origin` had at the last
    /// fetch. Reads only this computer, never the server.
    pub async fn outgoing(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Outgoing, GitError> {
        self.validate_branch_name(branch, cancel).await?;
        let new = [
            format!("refs/heads/{branch}"),
            "--not".to_owned(),
            "--remotes=origin".to_owned(),
        ];
        let count = self
            .run_ok(
                self.command().args(["rev-list", "--count"]).args(&new),
                "git rev-list",
                cancel,
            )
            .await?;
        let count = String::from_utf8_lossy(&count.stdout).trim().to_owned();
        let commits = count
            .parse()
            .map_err(|_| GitError::Parse(format!("unexpected count `{count}`")))?;
        let listed = self.new_files(branch, cancel).await?;
        if listed.truncated {
            return Err(GitError::Parse("too many new files to count".to_owned()));
        }
        let (root, cancel) = (self.root().to_path_buf(), cancel.clone());
        let (files, bytes, unmeasured) =
            tokio::task::spawn_blocking(move || measure(&root, &listed.stdout, &cancel))
                .await
                .map_err(|e| GitError::Gix(format!("the new files could not be read: {e}")))??;
        Ok(Outgoing {
            commits,
            files,
            bytes,
            unmeasured,
        })
    }

    /// `id path` of each version of a file that only `branch` has, one in each line.
    async fn new_files(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<Output, GitError> {
        let spec = self
            .command()
            .args(["rev-list", "--objects", "--filter=object:type=blob"])
            .arg("--filter-provided-objects")
            .arg(format!("refs/heads/{branch}"))
            .args(["--not", "--remotes=origin"]);
        self.run_ok(spec, "git rev-list", cancel).await
    }

    /// Whether `branch` has a pointer of LFS that no branch of `origin` had at
    /// the last fetch. Yes when there are too many files to tell.
    pub(crate) async fn has_new_pointers(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let listed = self.new_files(branch, cancel).await?;
        if listed.truncated {
            return Ok(true);
        }
        let (root, cancel) = (self.root().to_path_buf(), cancel.clone());
        tokio::task::spawn_blocking(move || {
            let ids: Vec<String> = String::from_utf8_lossy(&listed.stdout)
                .lines()
                .map(|line| line.split(' ').next().unwrap_or(line).to_owned())
                .collect();
            let blobs = read_blobs(&root, &ids, LARGEST_POINTER, &cancel)?;
            Ok(blobs.iter().any(
                |blob| matches!(blob, BlobRead::Small(text) if size_in_pointer(text).is_some()),
            ))
        })
        .await
        .map_err(|e| GitError::Gix(format!("the new files could not be read: {e}")))?
    }
}

/// `id path`, one in each line.
fn measure(
    root: &std::path::Path,
    listed: &[u8],
    cancel: &CancellationToken,
) -> Result<(usize, u64, usize), GitError> {
    let mut ids = Vec::new();
    let mut paths = HashSet::new();
    for line in String::from_utf8_lossy(listed).lines() {
        let (id, path) = line.split_once(' ').unwrap_or((line, ""));
        ids.push(id.to_owned());
        paths.insert(path.to_owned());
    }
    let (mut bytes, mut unmeasured) = (0, 0);
    for blob in read_blobs(root, &ids, LARGEST_POINTER, cancel)? {
        bytes += match blob {
            BlobRead::Missing => {
                unmeasured += 1;
                0
            }
            BlobRead::Large(size) => size,
            BlobRead::Small(text) => size_in_pointer(&text).unwrap_or(text.len() as u64),
        };
    }
    Ok((paths.len(), bytes, unmeasured))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_that_is_not_here_is_counted_apart() {
        let dir = tempfile::tempdir().unwrap();
        gix::init(dir.path()).unwrap();
        let listed = format!("{} Content/A b.uasset\n", "1".repeat(40));
        let measured = measure(dir.path(), listed.as_bytes(), &CancellationToken::new());
        assert_eq!(measured.unwrap(), (1, 0, 1));
    }
}
