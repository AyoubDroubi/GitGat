//! Deleted branches and commits that were taken back, so that they can return.
//!
//! Each is a ref of its own, named after the time. That holds its commits
//! whatever git cleans up; no history shows it, and no push sends it.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, discarded::KEPT_FOR};

const ROOT: &str = "refs/barrage/kept/";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptCommit {
    /// For [`GitCli::get_commit_back`].
    pub id: String,
    /// When it went, in milliseconds since 1970.
    pub time: u64,
    /// The deleted branch; `None` for a commit that was taken back.
    pub branch: Option<String>,
    pub commit: String,
    pub summary: String,
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// `<time>/branch/<name>` or `<time>/commit`.
fn parse(id: &str) -> Option<(u64, Option<&str>)> {
    let (time, what) = id.split_once('/')?;
    let digits = !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit());
    let time = time.parse().ok().filter(|_| digits)?;
    match what {
        "commit" => Some((time, None)),
        _ => Some((time, Some(what.strip_prefix("branch/")?))),
    }
}

impl GitCli {
    /// Notes `commit` before a branch or a commit goes. Returns the ref, for
    /// [`Self::forget_ref`] when it did not go after all.
    pub(crate) async fn remember(
        &self,
        branch: Option<&str>,
        commit: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let now = since_epoch();
        for old in self.kept_commits(cancel).await.unwrap_or_default() {
            if now.saturating_sub(Duration::from_millis(old.time)) > KEPT_FOR {
                self.forget_ref(&format!("{ROOT}{}", old.id), cancel).await;
            }
        }
        let what = branch.map_or("commit".to_owned(), |name| format!("branch/{name}"));
        let name = format!("{ROOT}{}/{what}", now.as_millis());
        let spec = self.writing_command().args(["update-ref", &name, commit]);
        self.run_ok(spec, "git update-ref", cancel).await?;
        Ok(name)
    }

    pub(crate) async fn forget_ref(&self, name: &str, cancel: &CancellationToken) {
        let spec = self.writing_command().args(["update-ref", "-d", name]);
        let _ = self.run_ok(spec, "git update-ref", cancel).await;
    }

    /// Deleted branches and commits that were taken back, the latest first.
    pub async fn kept_commits(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<KeptCommit>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["for-each-ref"])
                    .arg("--format=%(refname)%00%(objectname)%00%(contents:subject)")
                    .arg(ROOT.trim_end_matches('/')),
                "git for-each-ref",
                cancel,
            )
            .await?;
        let mut kept: Vec<KeptCommit> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\0');
                let id = parts.next()?.strip_prefix(ROOT)?;
                let (time, branch) = parse(id)?;
                Some(KeptCommit {
                    id: id.to_owned(),
                    time,
                    branch: branch.map(str::to_owned),
                    commit: parts.next()?.to_owned(),
                    summary: parts.next()?.to_owned(),
                })
            })
            .collect();
        kept.sort_unstable_by_key(|k| std::cmp::Reverse(k.time));
        Ok(kept)
    }

    /// Makes the deleted branch again, or a branch at the commit that was taken
    /// back. No other branch and no file changes. Returns its name.
    pub async fn get_commit_back(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let kept = self.kept_commits(cancel).await?;
        let Some(kept) = kept.into_iter().find(|k| k.id == id) else {
            return Err(GitError::InvalidInput(format!("`{id}` is not kept")));
        };
        let short = kept.commit.get(..7).unwrap_or(&kept.commit);
        let name = kept.branch.unwrap_or_else(|| format!("back/{short}"));
        self.create_branch(&name, &kept.commit, cancel).await?;
        self.forget_ref(&format!("{ROOT}{id}"), cancel).await;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_names_are_read() {
        assert_eq!(parse("17/commit"), Some((17, None)));
        assert_eq!(parse("17/branch/a/b"), Some((17, Some("a/b"))));
        for bad in ["", "x/commit", "+1/commit", "17", "17/other", "/commit"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
