//! A pull past files with open changes, once somebody said which version stays.

use barrage_core::{ChangeKind, RepoPath};
use tokio_util::sync::CancellationToken;

use crate::{Discarded, GitCli, GitError, Kept, Side, update::name_files};

/// The files of `mine` that are still kept, so not in the folder. When that
/// could not be read, all of `paths`: better one name too many than a file that
/// nobody looks for.
fn still_kept(
    all: Result<Vec<Kept>, GitError>,
    mine: &[Discarded],
    paths: &[RepoPath],
) -> Vec<String> {
    if mine.is_empty() {
        return Vec::new();
    }
    match all {
        Ok(all) => all
            .into_iter()
            .filter(|k| mine.iter().any(|d| d.id == k.id))
            .flat_map(|k| k.files)
            .collect(),
        Err(_) => paths.iter().map(|p| p.as_str().to_owned()).collect(),
    }
}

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
        let not_back = still_kept(self.kept().await, &kept, paths);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_when_nobody_knows_whether_they_are_back() {
        let paths = [RepoPath::parse("a.uasset").unwrap()];
        let mine = [Discarded {
            id: "1".into(),
            files: 1,
        }];
        let kept = |id: &str, file: &str| Kept {
            id: id.into(),
            time: 0,
            files: vec![file.into()],
        };
        let unread = || Err(GitError::Parse("unreadable".into()));
        assert_eq!(still_kept(unread(), &mine, &paths), ["a.uasset"]);
        // Nothing was put away, so nothing can be missing.
        assert!(still_kept(unread(), &[], &paths).is_empty());
        let all = vec![kept("1", "a.uasset"), kept("2", "older.uasset")];
        assert_eq!(still_kept(Ok(all), &mine, &paths), ["a.uasset"]);
        assert!(still_kept(Ok(Vec::new()), &mine, &paths).is_empty());
    }
}
