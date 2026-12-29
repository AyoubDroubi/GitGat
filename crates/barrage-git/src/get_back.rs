//! Deleted branches and tags, and commits that were taken back, so that they can return.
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
    /// The deleted branch.
    pub branch: Option<String>,
    /// The deleted tag. Without a branch and a tag it is a commit that was taken back.
    pub tag: Option<String>,
    pub commit: String,
    pub summary: String,
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// What went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gone<'a> {
    Branch(&'a str),
    Tag(&'a str),
    Commit,
}

/// `<time>/branch/<name>`, `<time>/tag/<name>` or `<time>/commit`.
fn parse(id: &str) -> Option<(u64, Gone<'_>)> {
    let (time, what) = id.split_once('/')?;
    let digits = !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit());
    let time = time.parse().ok().filter(|_| digits)?;
    match what {
        "commit" => Some((time, Gone::Commit)),
        _ => match what.split_once('/')? {
            ("branch", name) => Some((time, Gone::Branch(name))),
            ("tag", name) => Some((time, Gone::Tag(name))),
            _ => None,
        },
    }
}

impl GitCli {
    /// Notes `object`, a commit or a tag with a message, before it goes. Returns the note, for
    /// [`Self::forget_if_still_there`] when the deletion failed.
    pub(crate) async fn remember(
        &self,
        gone: Gone<'_>,
        object: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let now = since_epoch();
        for old in self.kept_commits(cancel).await.unwrap_or_default() {
            if now.saturating_sub(Duration::from_millis(old.time)) > KEPT_FOR {
                self.forget_ref(&format!("{ROOT}{}", old.id)).await;
            }
        }
        let what = match gone {
            Gone::Branch(name) => format!("branch/{name}"),
            Gone::Tag(name) => format!("tag/{name}"),
            Gone::Commit => "commit".to_owned(),
        };
        let name = format!("{ROOT}{}/{what}", now.as_millis());
        let spec = self.writing_command().args(["update-ref", &name, object]);
        self.run_ok(spec, "git update-ref", cancel).await?;
        Ok(name)
    }

    /// After a deletion that failed: takes the note out, but only while `name` is
    /// still at `object`. A git that was stopped may have deleted it before.
    pub(crate) async fn forget_if_still_there(&self, note: &str, name: &str, object: &str) {
        let spec = self
            .command()
            .args(["rev-parse", "--verify", "--quiet", name]);
        let now = self
            .run_ok(spec, "git rev-parse", &CancellationToken::new())
            .await;
        if now.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == object) {
            self.forget_ref(note).await;
        }
    }

    /// Takes a note out, whatever was cancelled.
    async fn forget_ref(&self, name: &str) {
        let spec = self.writing_command().args(["update-ref", "-d", name]);
        let _ = self
            .run_ok(spec, "git update-ref", &CancellationToken::new())
            .await;
    }

    /// Deleted branches and tags, and commits that were taken back, the latest first.
    pub async fn kept_commits(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<KeptCommit>, GitError> {
        // For a tag with a message, the commit that it stands at.
        let format = "--format=%(refname)%00%(if)%(*objectname)%(then)%(*objectname)%00%(*contents:subject)%(else)%(objectname)%00%(contents:subject)%(end)";
        let out = self
            .run_ok(
                self.command()
                    .args(["for-each-ref"])
                    .arg(format)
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
                let (time, gone) = parse(id)?;
                Some(KeptCommit {
                    id: id.to_owned(),
                    time,
                    branch: match gone {
                        Gone::Branch(name) => Some(name.to_owned()),
                        _ => None,
                    },
                    tag: match gone {
                        Gone::Tag(name) => Some(name.to_owned()),
                        _ => None,
                    },
                    commit: parts.next()?.to_owned(),
                    summary: parts.next()?.to_owned(),
                })
            })
            .collect();
        kept.sort_unstable_by_key(|k| std::cmp::Reverse(k.time));
        Ok(kept)
    }

    /// Makes the deleted branch or tag again, or a branch at the commit that was
    /// taken back. No other branch and no file changes. Returns its name.
    pub async fn get_commit_back(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let kept = self.kept_commits(cancel).await?;
        let Some(kept) = kept.into_iter().find(|k| k.id == id) else {
            return Err(GitError::InvalidInput(format!("`{id}` is not kept")));
        };
        if let Some(tag) = kept.tag {
            self.require_free_tag(&tag, cancel).await?;
            // The tag itself, with its message. The last value: only if there is none.
            let (full, from) = (format!("refs/tags/{tag}"), format!("{ROOT}{id}"));
            let spec = self
                .writing_command()
                .args(["update-ref", &full, &from, ""]);
            self.run_ok(spec, "git update-ref", cancel).await?;
            self.forget_ref(&from).await;
            return Ok(tag);
        }
        let short = kept.commit.get(..7).unwrap_or(&kept.commit);
        let name = kept.branch.unwrap_or_else(|| format!("back/{short}"));
        self.create_branch(&name, &kept.commit, cancel).await?;
        self.forget_ref(&format!("{ROOT}{id}")).await;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_own_names_are_read() {
        assert_eq!(parse("17/commit"), Some((17, Gone::Commit)));
        assert_eq!(parse("17/branch/a/b"), Some((17, Gone::Branch("a/b"))));
        assert_eq!(parse("17/tag/v1"), Some((17, Gone::Tag("v1"))));
        for bad in ["", "x/commit", "+1/commit", "17", "17/other", "/commit"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
