//! Renaming a branch, and cleaning up those whose work is in the default branch.

use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, get_back::Gone};

/// A local branch whose commits are all in the default branch of the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedBranch {
    pub name: String,
    /// Its last commit.
    pub commit: String,
    /// When that was committed, in seconds since 1970.
    pub time: i64,
}

/// Entries of the reflog that are read to find them.
const LOOK_BACK: &str = "300";

impl GitCli {
    /// The branches that were checked out last, the latest first, by whatever
    /// program. Some may not exist any more.
    pub async fn recent_branches(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        if self.commit_of("HEAD", cancel).await?.is_none() {
            return Ok(Vec::new());
        }
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "log", "-g", "--format=%gs", "-n"])
                    .args([LOOK_BACK, "HEAD", "--"]),
                "git log",
                cancel,
            )
            .await?;
        let mut names: Vec<String> = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let moved = line
                .strip_prefix("checkout: moving from ")
                .and_then(|moved| moved.split_once(" to "));
            let Some((from, to)) = moved else { continue };
            for name in [to, from] {
                if !names.iter().any(|n| n == name) {
                    names.push(name.to_owned());
                }
            }
        }
        Ok(names)
    }
    /// Gives a local branch another name. The branch on the server keeps the old
    /// one, so the renamed branch counts as not published.
    pub async fn rename_branch(
        &self,
        old: &str,
        new: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(old, cancel).await?;
        self.validate_branch_name(new, cancel).await?;
        let names = self.ref_names(cancel).await?;
        if !names.local(old)? {
            return Err(GitError::InvalidInput(format!(
                "there is no branch `{old}`"
            )));
        }
        self.require_own_file(&names, old, cancel).await?;
        // An exact match is left to git, which says that the branch exists.
        if !names.local(new)? {
            self.require_own_folder(&names, new, cancel).await?;
            names.on_origin(new)?;
        }
        let was_published = self.tracks_its_own_name(old, cancel).await?;
        let rename = self.writing_command().args(["branch", "-m", old, new]);
        self.interruptible("rename", async {
            self.run_ok(rename, "git branch -m", cancel).await?;
            if was_published {
                let forget = self
                    .writing_command()
                    .args(["branch", "--unset-upstream", new]);
                self.run_ok(forget, "git branch", cancel).await?;
            }
            Ok(())
        })
        .await
    }

    /// Local branches that lose nothing when they go: the default branch of the
    /// server holds all their commits. Without itself, and without branches that
    /// a working tree has open. Read-only.
    pub async fn merged_branches(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<MergedBranch>, GitError> {
        let default = self.default_branch(cancel).await?;
        let own_name = default.split_once('/').map_or("", |(_, name)| name);
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "for-each-ref"])
                    .arg(format!("--merged=refs/remotes/{default}"))
                    .arg("--format=%(refname:lstrip=2)%00%(objectname)%00%(committerdate:unix)%00%(worktreepath)")
                    .arg("refs/heads")
                    .timeout(self.read_limit),
                "git for-each-ref",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated for-each-ref output".to_owned()));
        }
        let mut merged = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let fields: Vec<&str> = line.split('\0').collect();
            let [name, commit, time, open_in] = fields[..] else {
                return Err(GitError::Parse(format!(
                    "incomplete for-each-ref record `{line}`"
                )));
            };
            if name != own_name && open_in.is_empty() {
                merged.push(MergedBranch {
                    name: name.to_owned(),
                    commit: commit.to_owned(),
                    time: time.parse().unwrap_or_default(),
                });
            }
        }
        Ok(merged)
    }

    /// Deletes merged branches; none when one of `names` is not merged by now.
    /// Each can be brought back with [`Self::get_commit_back`].
    pub async fn delete_merged(
        &self,
        names: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let merged = self.merged_branches(cancel).await?;
        let known = self.ref_names(cancel).await?;
        let mut going = Vec::new();
        for name in names {
            let Some(branch) = merged.iter().find(|b| b.name == *name) else {
                return Err(GitError::InvalidInput(format!(
                    "`{name}` is in use, or has commits that the default branch does not have"
                )));
            };
            self.require_own_file(&known, name, cancel).await?;
            self.require_not_checked_out(name, false, cancel).await?;
            going.push(branch);
        }
        for branch in going {
            let kept = self
                .remember(Gone::Branch(&branch.name), &branch.commit, cancel)
                .await?;
            // `git branch -d` asks about HEAD, not about the default branch. This
            // one fails when the branch has moved since.
            let full = format!("refs/heads/{}", branch.name);
            let delete = self
                .writing_command()
                .args(["update-ref", "-d", &full, &branch.commit]);
            if let Err(e) = self.run_ok(delete, "git update-ref", cancel).await {
                self.forget_if_still_there(&kept, &full, &branch.commit)
                    .await;
                return Err(e);
            }
            let settings = self
                .writing_command()
                .args(["config", "--local", "--remove-section"])
                .arg(format!("branch.{}", branch.name));
            // Most have none.
            let _ = self.run_ok(settings, "git config", cancel).await;
        }
        Ok(())
    }
}
