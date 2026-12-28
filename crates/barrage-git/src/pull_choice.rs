//! A pull past files with open changes, once somebody said which version stays.

use barrage_core::{ChangeKind, RepoPath};
use tokio_util::sync::CancellationToken;

use crate::{Discarded, GitCli, GitError, Side, update::name_files};

impl GitCli {
    /// Pulls although `paths` hold open changes. With [`Side::Theirs`] the
    /// version of the server replaces them, and they are kept like a discard.
    /// With [`Side::Mine`] they lie on top of it, as open changes. When the
    /// pull fails, they are back as they were, but not staged.
    ///
    /// The second value names files whose version of the person is not in the
    /// folder although it should be: it is still kept, as after a discard. With
    /// `Ok`, the pull itself is done.
    pub async fn pull_choosing(
        &self,
        paths: &[RepoPath],
        side: Side,
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Vec<String>) {
        let mut kept: Vec<Discarded> = Vec::new();
        let result = self.pull_past(paths, &mut kept, cancel).await;
        if result.is_ok() && side == Side::Theirs {
            return (result, Vec::new());
        }
        for discard in &kept {
            // After a pull that failed half way, the version of the server may
            // lie there already: that is left, and named.
            let _ = self.bring_back(&discard.id, result.is_ok()).await;
        }
        let is_mine = |id: &str| kept.iter().any(|d| d.id == id);
        let not_back = match self.kept().await {
            Ok(all) => all
                .into_iter()
                .filter(|k| is_mine(&k.id))
                .flat_map(|k| k.files)
                .collect(),
            Err(_) => Vec::new(),
        };
        (result, not_back)
    }

    /// Puts `paths` away, then pulls. `kept` says where they are.
    async fn pull_past(
        &self,
        paths: &[RepoPath],
        kept: &mut Vec<Discarded>,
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

        let (done, away) = self.discard_kept(&changed, cancel).await;
        kept.extend(away);
        done?;
        let (done, away) = self.put_away(&new, cancel).await;
        kept.extend(away);
        done?;
        self.pull(cancel).await
    }
}
