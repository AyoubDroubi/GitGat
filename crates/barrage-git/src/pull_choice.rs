//! A pull past files with open changes, once somebody said which version stays.

use barrage_core::{ChangeKind, RepoPath};
use tokio_util::sync::CancellationToken;

use crate::{Discarded, GitCli, GitError, Side, update::name_files};

impl GitCli {
    /// Pulls although `paths` hold open changes. With [`Side::Theirs`] the
    /// version of the server replaces them, and they are kept like a discard.
    /// With [`Side::Mine`] they lie on top of it, as open changes. When the
    /// pull fails, they are back as they were, but not staged.
    pub async fn pull_choosing(
        &self,
        paths: &[RepoPath],
        side: Side,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let before = self.status(cancel).await?;
        let mine = || before.iter().filter(|c| paths.contains(&c.path));
        // The staged version would have no place to stay.
        let double: Vec<&str> = mine()
            .filter(|c| c.staged.is_some() && c.unstaged.is_some())
            .map(|c| c.path.as_str())
            .collect();
        if !double.is_empty() {
            return Err(GitError::InvalidInput(format!(
                "a part of {} is staged and another part is not: stage all of it or nothing first",
                name_files(&double)
            )));
        }
        let staged: Vec<RepoPath> = mine()
            .filter(|c| c.staged.is_some())
            .map(|c| c.path.clone())
            .collect();
        if !staged.is_empty() {
            self.unstage(&staged, cancel).await?;
        }
        let now = self.status(cancel).await?;
        let (new, changed): (Vec<_>, Vec<_>) = now
            .iter()
            .filter(|c| paths.contains(&c.path))
            .partition(|c| c.unstaged == Some(ChangeKind::Untracked));
        let paths_of = |of: Vec<&barrage_core::FileChange>| -> Vec<RepoPath> {
            of.into_iter().map(|c| c.path.clone()).collect()
        };
        let (new, changed) = (paths_of(new), paths_of(changed));

        let mut kept: Vec<Discarded> = Vec::new();
        let (mut result, away) = self.discard_kept(&changed, cancel).await;
        kept.extend(away);
        if result.is_ok() {
            let (done, away) = self.put_away(&new, cancel).await;
            result = done;
            kept.extend(away);
        }
        if result.is_ok() {
            result = self.pull(cancel).await;
        }
        if result.is_err() {
            // The reason of the pull is worth more than one of this.
            for discard in &kept {
                let _ = self.undo_discard(&discard.id).await;
            }
            return result;
        }
        if side == Side::Mine {
            for discard in &kept {
                self.bring_back(&discard.id, true).await?;
            }
        }
        Ok(())
    }
}
