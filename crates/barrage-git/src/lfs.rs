//! Whether git hands large files to Git LFS. Without the filter in its config
//! git stores the files themselves, and says nothing.

use barrage_core::{ChangeKind, FileChange};
use barrage_process::{CommandSpec, run};
use tokio_util::sync::CancellationToken;

use crate::{AffectedFile, GitCli, GitError, GitErrorKind, update::name_files};

/// Whether git, started as `git` says, has a filter for LFS in any config.
pub async fn lfs_is_set_up(git: CommandSpec, cancel: &CancellationToken) -> Result<bool, GitError> {
    // git uses `process` when there is one, else `clean`.
    let names = r"^filter\.lfs\.(clean|process)$";
    let out = run(git.args(["config", "-z", "--get-regexp", names]), cancel).await?;
    // `<name>\n<value>\0` for each.
    Ok(out.stdout.split(|b| *b == 0).any(|entry| {
        let mut parts = entry.splitn(2, |b| *b == b'\n');
        parts.next();
        parts.next().is_some_and(|v| !v.trim_ascii().is_empty())
    }))
}

impl GitCli {
    pub async fn lfs_ready(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        lfs_is_set_up(self.command(), cancel).await
    }

    /// `true` if a `.gitattributes` sends files to LFS and git can't do that.
    pub async fn lfs_missing(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        if self.lfs_ready(cancel).await? {
            return Ok(false);
        }
        const RULE: &str = r"^[^#].*[[:space:]]filter=lfs([[:space:]]|$)";
        // The file at the root may be new; those in folders count once tracked.
        let root = std::fs::read_to_string(self.root().join(".gitattributes")).unwrap_or_default();
        if root.lines().any(|line| {
            !line.starts_with('#') && line.split_whitespace().skip(1).any(|a| a == "filter=lfs")
        }) {
            return Ok(true);
        }
        let out = run(
            self.command()
                .args(["grep", "-q", "-E", "-e", RULE, "--"])
                .arg(":(top,glob)**/.gitattributes")
                .timeout(self.read_limit),
            cancel,
        )
        .await?;
        Ok(out.code == 0)
    }

    /// `git lfs install --local`: the filter and the hooks, here only.
    pub async fn set_up_lfs(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let spec = self.command().args(["lfs", "install", "--local"]);
        self.run_ok(spec, "git lfs install", cancel).await?;
        Ok(())
    }

    /// Refuses files that belong in LFS while git would store them itself.
    pub(crate) async fn refuse_without_lfs<'a>(
        &self,
        changes: impl Iterator<Item = &'a FileChange>,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let mut stdin = Vec::new();
        for change in changes.filter(|c| c.unstaged != Some(ChangeKind::Deleted)) {
            stdin.extend_from_slice(change.path.as_str().as_bytes());
            stdin.push(0);
        }
        if stdin.is_empty() || self.lfs_ready(cancel).await? {
            return Ok(());
        }
        let spec = self
            .command()
            .args(["check-attr", "-z", "--stdin", "filter"])
            .stdin(stdin)
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git check-attr", cancel).await?;
        let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
        let files: Vec<String> = fields
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|f| f[2] == b"lfs")
            .map(|f| String::from_utf8_lossy(f[0]).into_owned())
            .collect();
        if files.is_empty() && !out.truncated {
            return Ok(());
        }
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        Err(GitError::about(
            GitErrorKind::LfsNotSetUp,
            format!(
                "Git LFS is not set up. Large files would go into git itself, for good. Not staged: {}",
                name_files(&names)
            ),
            names.into_iter().map(AffectedFile::named).collect(),
        ))
    }
}
