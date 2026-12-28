//! Open changes at a switch: they come along, or wait on their branch.
//!
//! They wait in git's own stash, so that every other Git program shows them
//! too, and `git lfs prune` leaves their large files alone.

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{Discarded, GitCli, GitError, GitErrorKind, cli::refuse_conflicts, update::name_files};

/// What a switch does with changes to files that Git holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenWork {
    Refuse,
    /// They stay in the folder. Refused when the other branch has another
    /// version of one of the files.
    Bring,
    /// They wait until [`GitCli::bring_aside`].
    Aside,
}

/// Work that waits in the stash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aside {
    pub id: String,
    /// Where it was put aside, as far as the stash says.
    pub branch: Option<String>,
    pub message: String,
    /// In seconds since 1970.
    pub time: i64,
    pub files: Vec<String>,
}

const OURS: &str = "Put aside on ";

/// The branch and the words of a stash entry: ours, `On main: words` or
/// `WIP on main: 1234567 subject`.
fn parse_entry(text: &str) -> (Option<String>, String) {
    if let Some(branch) = text.strip_prefix(OURS) {
        return (Some(branch.to_owned()), String::new());
    }
    let rest = text
        .strip_prefix("On ")
        .or_else(|| text.strip_prefix("WIP on "));
    match rest.and_then(|rest| rest.split_once(": ")) {
        Some(("(no branch)", words)) => (None, words.to_owned()),
        Some((branch, words)) => (Some(branch.to_owned()), words.to_owned()),
        None => (None, text.to_owned()),
    }
}

/// What a switch took out of the folder, to put it back when it fails.
pub(crate) struct SetAside {
    id: String,
    kept: Vec<Discarded>,
}

impl GitCli {
    /// Takes the changes of all files that Git holds out of the folder and into
    /// the stash. `None` when there are none.
    pub(crate) async fn set_aside(
        &self,
        before: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<Option<SetAside>, GitError> {
        let is_open = |c: &&FileChange| c.unstaged != Some(ChangeKind::Untracked);
        let open: Vec<RepoPath> = before
            .iter()
            .filter(is_open)
            .map(|c| c.path.clone())
            .collect();
        if open.is_empty() {
            return Ok(None);
        }
        refuse_conflicts(before.iter(), "choose a version of these files first")?;
        let head = run(
            self.command()
                .args(["symbolic-ref", "-q", "--short", "HEAD"]),
            cancel,
        )
        .await?;
        let branch = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let message = if branch.is_empty() {
            "On (no branch): put aside by Barrage Gate".to_owned()
        } else {
            format!("{OURS}{branch}")
        };
        // Writes only objects: nothing in the folder changes yet.
        let made = self
            .run_ok(
                self.writing_command()
                    .args(["stash", "create", &message])
                    .timeout(self.work_limit),
                "git stash create",
                cancel,
            )
            .await?;
        let id = String::from_utf8_lossy(&made.stdout).trim().to_owned();
        if id.is_empty() {
            return Ok(None);
        }
        let store = self
            .writing_command()
            .args(["stash", "store", "-m", &message, &id]);
        self.run_ok(store, "git stash store", cancel).await?;

        // Not `git reset --hard`: that also deletes what is in the way.
        let mut aside = SetAside {
            id,
            kept: Vec::new(),
        };
        if let Err(e) = self
            .empty_folder(&open, before, &mut aside.kept, cancel)
            .await
        {
            self.put_back(&aside).await;
            return Err(e);
        }
        Ok(Some(aside))
    }

    async fn empty_folder(
        &self,
        open: &[RepoPath],
        before: &[FileChange],
        kept: &mut Vec<Discarded>,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let staged: Vec<RepoPath> = before
            .iter()
            .filter(|c| c.staged.is_some())
            .map(|c| c.path.clone())
            .collect();
        if !staged.is_empty() {
            self.unstage(&staged, cancel).await?;
        }
        let now = self.status(cancel).await?;
        let (new, changed): (Vec<_>, Vec<_>) = now
            .iter()
            .filter(|c| open.contains(&c.path))
            .partition(|c| c.unstaged == Some(ChangeKind::Untracked));
        let paths = |of: Vec<&FileChange>| -> Vec<RepoPath> {
            of.into_iter().map(|c| c.path.clone()).collect()
        };
        let (done, away) = self.discard_kept(&paths(changed), cancel).await;
        kept.extend(away);
        done?;
        let (done, away) = self.put_away(&paths(new), cancel).await;
        kept.extend(away);
        done
    }

    /// Everything as before [`Self::set_aside`]. Also after a cancel, so with a
    /// token of its own. What does not come back is still in the stash.
    pub(crate) async fn put_back(&self, aside: &SetAside) {
        let cancel = CancellationToken::new();
        let mut is_back = true;
        for discard in &aside.kept {
            is_back &= matches!(self.undo_discard(&discard.id).await, Ok(left) if left.is_empty());
        }
        let index = self
            .writing_command()
            .args(["read-tree", &format!("{}^2", aside.id)]);
        is_back &= self.run_ok(index, "git read-tree", &cancel).await.is_ok();
        if is_back {
            let _ = self.drop_aside(&aside.id, &cancel).await;
        }
    }

    /// Takes `id` out of the stash. Its position changes with every new entry.
    async fn drop_aside(&self, id: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        let list = self
            .run_ok(
                self.command().args(["stash", "list", "--format=%H"]),
                "git stash list",
                cancel,
            )
            .await?;
        let list = String::from_utf8_lossy(&list.stdout);
        if let Some(at) = list.lines().position(|line| line == id) {
            let entry = format!("stash@{{{at}}}");
            let drop = self.writing_command().args(["stash", "drop", "-q", &entry]);
            self.run_ok(drop, "git stash drop", cancel).await?;
        }
        Ok(())
    }

    /// Everything in the stash, the latest first. Read-only.
    pub async fn asides(&self, cancel: &CancellationToken) -> Result<Vec<Aside>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "stash", "list"])
                    .arg("--format=%H%x00%ct%x00%gs"),
                "git stash list",
                cancel,
            )
            .await?;
        let mut asides = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut parts = line.splitn(3, '\0');
            let (Some(id), Some(time), Some(text)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(GitError::Parse(format!("incomplete stash entry `{line}`")));
            };
            let changed = self
                .run_ok(
                    self.command()
                        .args(["--no-optional-locks", "diff-tree", "-r", "-z"])
                        .args(["--name-only", "--no-renames"])
                        .args([format!("{id}^1"), id.to_owned()]),
                    "git diff-tree",
                    cancel,
                )
                .await?;
            let (branch, message) = parse_entry(text);
            asides.push(Aside {
                id: id.to_owned(),
                branch,
                message,
                time: time.parse().unwrap_or_default(),
                files: String::from_utf8_lossy(&changed.stdout)
                    .split('\0')
                    .filter(|path| !path.is_empty())
                    .map(str::to_owned)
                    .collect(),
            });
        }
        Ok(asides)
    }

    /// Puts work that waits back into the folder, staged as it was, and takes it
    /// out of the stash. Changes nothing when a file would get a conflict or has
    /// other changes by now.
    pub async fn bring_aside(&self, id: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        let asides = self.asides(cancel).await?;
        let Some(aside) = asides.iter().find(|a| a.id == id) else {
            return Err(GitError::InvalidInput(format!("`{id}` is not put aside")));
        };
        let before = self.ready_for_update(cancel).await?;
        let taken: Vec<&str> = before
            .iter()
            .map(|c| c.path.as_str())
            .filter(|path| aside.files.iter().any(|f| f.eq_ignore_ascii_case(path)))
            .collect();
        if !taken.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::WouldOverwrite,
                format!("{} changed here in the meantime", name_files(&taken)),
            ));
        }
        let trial = run(
            self.command()
                .args([
                    "merge-tree",
                    "--write-tree",
                    "-z",
                    "--name-only",
                    "--no-messages",
                ])
                .arg(format!("--merge-base={id}^1"))
                .args(["HEAD", id])
                .timeout(self.read_limit),
            cancel,
        )
        .await?;
        if trial.code == 1 {
            let text = String::from_utf8_lossy(&trial.stdout).into_owned();
            let files: Vec<&str> = text.split('\0').skip(1).filter(|p| !p.is_empty()).collect();
            return Err(GitError::specific(
                GitErrorKind::Conflicts,
                format!("this branch has another version of {}", name_files(&files)),
            ));
        }
        trial.ensure_success("git merge-tree")?;
        self.interruptible("bring back", async {
            let apply = |with_index: bool| {
                let spec = self.writing_command().args(["stash", "apply", "-q"]);
                let spec = if with_index {
                    spec.arg("--index")
                } else {
                    spec
                };
                spec.arg(id).timeout(self.work_limit)
            };
            // What was staged may not fit any more, although the files do.
            // git says so before it changes anything.
            if self
                .run_ok(apply(true), "git stash apply", cancel)
                .await
                .is_err()
            {
                self.run_ok(apply(false), "git stash apply", cancel).await?;
            }
            self.drop_aside(id, cancel).await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_branch_of_an_entry_is_found() {
        for (text, branch, words) in [
            ("Put aside on fix/a", Some("fix/a"), ""),
            ("On main: before lunch", Some("main"), "before lunch"),
            ("WIP on main: 1234567 door", Some("main"), "1234567 door"),
            ("On (no branch): x", None, "x"),
            ("something", None, "something"),
        ] {
            assert_eq!(
                parse_entry(text),
                (branch.map(str::to_owned), words.to_owned()),
                "{text}"
            );
        }
    }
}
