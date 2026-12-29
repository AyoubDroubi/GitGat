//! Tags: names that stay at one commit.

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError,
    cli::{QUIET_FETCH, QUIET_PUSH},
    get_back::Gone,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// The commit it stands at.
    pub commit: String,
    /// When it was made; without a message of its own, when the commit was. Unix seconds.
    pub time: i64,
    /// First line of its message, or of the commit's.
    pub summary: String,
}

impl GitCli {
    /// The tags that stand at a commit, the newest first.
    pub async fn tags(&self, cancel: &CancellationToken) -> Result<Vec<Tag>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "for-each-ref", "--sort=-creatordate"])
                    .arg("--format=%(refname:lstrip=2)%00%(objecttype)%00%(objectname)%00%(*objecttype)%00%(*objectname)%00%(creatordate:unix)%00%(contents:subject)")
                    .arg("refs/tags")
                    .timeout(self.read_limit),
                "git for-each-ref",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated for-each-ref output".to_owned()));
        }
        let mut tags = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let fields: Vec<&str> = line.splitn(7, '\0').collect();
            let [name, kind, id, inner_kind, inner_id, time, summary] = fields[..] else {
                return Err(GitError::Parse(format!(
                    "incomplete for-each-ref record `{line}`"
                )));
            };
            let commit = match (kind, inner_kind) {
                ("commit", _) => id,
                (_, "commit") => inner_id,
                // Of a file or a folder: nothing that History could show.
                _ => continue,
            };
            tags.push(Tag {
                name: name.to_owned(),
                commit: commit.to_owned(),
                time: time.parse().unwrap_or_default(),
                summary: summary.to_owned(),
            });
        }
        Ok(tags)
    }

    async fn validate_tag_name(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let out = run(
            self.command()
                .arg("check-ref-format")
                .arg(format!("refs/tags/{name}")),
            cancel,
        )
        .await?;
        if name.is_empty() || name.starts_with('-') || out.code != 0 {
            return Err(GitError::InvalidRefName(name.to_owned()));
        }
        Ok(())
    }

    /// Refuses a bad name, and one that a tag has already.
    pub(crate) async fn require_free_tag(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_tag_name(name, cancel).await?;
        let lower = name.to_lowercase();
        let same = |tag: &&Tag| tag.name.to_lowercase() == lower;
        if let Some(other) = self.tags(cancel).await?.iter().find(same) {
            return Err(GitError::InvalidInput(if other.name == name {
                format!("there is a tag `{name}` already")
            } else {
                format!(
                    "`{name}` differs from the tag `{}` only in upper and lower case. On Windows both would be one file",
                    other.name
                )
            }));
        }
        Ok(())
    }

    /// Makes a tag at `commit`, a whole id. With a message git keeps who made it and when.
    pub async fn create_tag(
        &self,
        name: &str,
        commit: &str,
        message: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.require_free_tag(name, cancel).await?;
        let Some(commit) = self.commit_of(commit, cancel).await? else {
            return Err(GitError::InvalidInput(format!(
                "there is no commit `{commit}`"
            )));
        };
        let spec = self.writing_command().arg("tag");
        let spec = match message.map(str::trim).filter(|m| !m.is_empty()) {
            Some(text) => spec
                .args(["-a", "--cleanup=whitespace", "-F", "-"])
                .stdin(text.as_bytes().to_vec()),
            // With tag.gpgSign on, git would open an editor for a message.
            None => spec.arg("--no-sign"),
        };
        let spec = spec.args([name, commit.as_str()]).timeout(self.read_limit);
        self.run_ok(spec, "git tag", cancel).await?;
        Ok(())
    }

    /// The commit or the tag object that `name` stands for.
    async fn tag_object(&self, name: &str, cancel: &CancellationToken) -> Result<String, GitError> {
        self.validate_tag_name(name, cancel).await?;
        let spec = self
            .command()
            .args(["rev-parse", "--verify", "-q"])
            .arg(format!("refs/tags/{name}"));
        let out = run(spec, cancel).await?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if out.code != 0 || id.is_empty() {
            return Err(GitError::InvalidInput(format!("there is no tag `{name}`")));
        }
        Ok(id)
    }

    /// Whether origin has a tag of this name, asked over the network. Without
    /// an origin there is none.
    async fn tag_on_origin(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let origin = run(self.command().args(["remote", "get-url", "origin"]), cancel).await?;
        if origin.code != 0 {
            return Ok(false);
        }
        let full = format!("refs/tags/{name}");
        let quiet = self.clone().without_ssh_prompts(cancel).await?;
        let spec = quiet
            .network_command(QUIET_FETCH, cancel)
            .await?
            .args(["ls-remote", "origin", &full])
            .timeout(self.read_limit);
        let out = quiet.run_ok(spec, "git ls-remote", cancel).await?;
        // The pattern also finds `refs/tags/x/refs/tags/<name>`.
        Ok(String::from_utf8_lossy(&out.stdout).lines().any(|line| {
            line.split_once('\t')
                .is_some_and(|(_, found)| found == full)
        }))
    }

    /// Sends one tag to origin. Its commit has to be there already: the large
    /// files of a commit go with its branch.
    pub async fn push_tag(&self, name: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        self.tag_object(name, cancel).await?;
        let full = format!("refs/tags/{name}");
        let spec = self
            .command()
            .args(["for-each-ref", "--count=1", "--format=%(refname)"])
            .arg(format!("--contains={full}^{{commit}}"))
            .arg("refs/remotes/origin")
            .timeout(self.read_limit);
        let found = self.run_ok(spec, "git for-each-ref", cancel).await?;
        if found.stdout.is_empty() {
            return Err(GitError::InvalidInput(format!(
                "the commit of `{name}` is not on the server yet: push its branch first"
            )));
        }
        let spec = self
            .network_command(QUIET_PUSH, cancel)
            .await?
            .args(["push", "origin"])
            .arg(format!("{full}:{full}"))
            .timeout(self.work_limit);
        self.run_ok(spec, "git push", cancel).await?;
        Ok(())
    }

    /// Deletes a tag that only this computer has. One that origin has would come
    /// back with the next fetch. It may be all that holds its commit, so it is
    /// kept for a while.
    pub async fn delete_tag(&self, name: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        let id = self.tag_object(name, cancel).await?;
        if self.tag_on_origin(name, cancel).await? {
            return Err(GitError::InvalidInput(format!(
                "`{name}` is on the server too, so the next fetch would bring it back"
            )));
        }
        let kept = self.remember(Gone::Tag(name), &id, cancel).await?;
        let full = format!("refs/tags/{name}");
        let spec = self
            .writing_command()
            .args(["update-ref", "-d", &full, &id]);
        let deleted = self.run_ok(spec, "git update-ref", cancel).await;
        if deleted.is_err() {
            self.forget_if_still_there(&kept, &full, &id).await;
        }
        deleted.map(|_| ())
    }
}
