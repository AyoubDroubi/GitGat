//! A merge that stopped at conflicts: which one it is, the two versions of a
//! file, taking one of them, and giving the merge up. A commit finishes it.
//!
//! "Mine" is the branch that is checked out, "theirs" the one that comes in.
//! In a rebase the two change places, so there is no choice of a side then.

use barrage_core::RepoPath;
use barrage_process::run;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{
    Discarded, GitCli, GitError, GitErrorKind,
    cli::{refuse_conflicts, size_in_pointer},
    tree::names_in,
    update::name_files,
};

/// The message that somebody typed for the merge: which one it is, then the
/// text. It counts for that merge only.
const TYPED: &str = "barrage-merge-message";

/// No LFS pointer is larger.
const POINTER: u64 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Running {
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

/// What stands open in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Merging {
    pub what: Running,
    /// The branch or commit that comes in; empty except in a merge.
    pub theirs: String,
    /// The message git prepared, without its comments.
    pub message: String,
    /// What the person made of it so far; `None` when it was not changed.
    pub typed: Option<String>,
    /// Conflicts that somebody has already solved: another choice is possible.
    pub solved: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Mine,
    Theirs,
}

impl Side {
    fn revision(self) -> &'static str {
        match self {
            Side::Mine => "HEAD",
            Side::Theirs => "MERGE_HEAD",
        }
    }
}

/// A file as one side has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    /// Of the whole asset, also when git holds only a pointer to it. `None`:
    /// this side deleted the file.
    pub size: Option<u64>,
    /// Who changed it last on this side; empty when that is not known.
    pub author_name: String,
    /// Unix seconds; 0 when that is not known.
    pub time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Versions {
    pub mine: Version,
    pub theirs: Version,
}

/// The paths of `ls-files --unmerged -z` or `--resolve-undo -z`, each once.
/// A list that breaks off is an error: it would hide a conflict.
fn paths_of(stdout: &[u8], truncated: bool) -> Result<Vec<String>, GitError> {
    let mut paths: Vec<String> = crate::tree::records(stdout, truncated, "ls-files")?
        .filter_map(|line| {
            let line = String::from_utf8_lossy(line);
            Some(line.split_once('\t')?.1.to_owned())
        })
        .collect();
    paths.dedup();
    Ok(paths)
}

fn without_comments(message: &str) -> String {
    let lines: Vec<&str> = message.lines().filter(|l| !l.starts_with('#')).collect();
    lines.join("\n").trim().to_owned()
}

impl GitCli {
    pub(crate) fn running(&self) -> Option<Running> {
        let is_there = |name: &str| self.git_dir().join(name).exists();
        // A rebase uses the marks of the others for its steps.
        if is_there("rebase-merge") || is_there("rebase-apply") {
            Some(Running::Rebase)
        } else if is_there("MERGE_HEAD") {
            Some(Running::Merge)
        } else if is_there("CHERRY_PICK_HEAD") {
            Some(Running::CherryPick)
        } else if is_there("REVERT_HEAD") {
            Some(Running::Revert)
        } else {
            None
        }
    }

    /// The merge that is not finished, or what another program began.
    pub async fn merging(&self, cancel: &CancellationToken) -> Result<Option<Merging>, GitError> {
        let Some(what) = self.running() else {
            return Ok(None);
        };
        let (mut theirs, mut message, mut solved) = (String::new(), String::new(), Vec::new());
        let mut typed = None;
        if what == Running::Merge {
            theirs = self.name_of_theirs(cancel).await?;
            let text = std::fs::read(self.git_dir().join("MERGE_MSG")).unwrap_or_default();
            typed = self.typed_message(cancel).await?;
            message = without_comments(&String::from_utf8_lossy(&text));
            let open = self.index_paths("--unmerged", cancel).await?;
            solved = self.index_paths("--resolve-undo", cancel).await?;
            solved.retain(|path| !open.contains(path));
        }
        Ok(Some(Merging {
            what,
            theirs,
            message,
            typed,
            solved,
        }))
    }

    /// Which merge is open: where it began and what comes in. The same branch can
    /// be merged into two others, one after the other.
    async fn this_merge(&self, cancel: &CancellationToken) -> Result<Option<String>, GitError> {
        let Ok(theirs) = std::fs::read_to_string(self.git_dir().join("MERGE_HEAD")) else {
            return Ok(None);
        };
        let theirs: Vec<&str> = theirs.split_whitespace().collect();
        let head = self.commit_of("HEAD", cancel).await?;
        Ok(head.map(|head| format!("{head} {}", theirs.join(" "))))
    }

    async fn typed_message(&self, cancel: &CancellationToken) -> Result<Option<String>, GitError> {
        let Ok(text) = std::fs::read_to_string(self.git_dir().join(TYPED)) else {
            return Ok(None);
        };
        let Some((of, message)) = text.split_once('\n') else {
            return Ok(None);
        };
        let is_this = self.this_merge(cancel).await?.as_deref() == Some(of);
        Ok(is_this.then(|| message.to_owned()))
    }

    /// Keeps the message that is being written for the open merge; an empty one
    /// is forgotten. Without a merge nothing is kept.
    pub async fn keep_merge_message(
        &self,
        message: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let failed = |e: std::io::Error| {
            GitError::InvalidInput(format!("the message could not be kept: {e}"))
        };
        let file = self.git_dir().join(TYPED);
        let of = match message.trim() {
            "" => None,
            _ => self.this_merge(cancel).await?,
        };
        let Some(of) = of else {
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(failed(e)),
                _ => Ok(()),
            };
        };
        // Whole or not at all, also when the program ends in the middle.
        let new = file.with_extension("new");
        std::fs::write(&new, format!("{of}\n{message}"))
            .and_then(|()| std::fs::rename(&new, file))
            .map_err(failed)
    }

    async fn index_paths(
        &self,
        which: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "ls-files", which, "-z"]),
                "git ls-files",
                cancel,
            )
            .await?;
        paths_of(&out.stdout, out.truncated)
    }

    /// `origin/main`, or the short id of a commit that no branch is at.
    async fn name_of_theirs(&self, cancel: &CancellationToken) -> Result<String, GitError> {
        let named = run(
            self.command()
                .args(["for-each-ref", "--points-at=MERGE_HEAD", "--count=1"])
                .args(["--format=%(refname:short)", "refs/heads", "refs/remotes"]),
            cancel,
        )
        .await?;
        let name = String::from_utf8_lossy(&named.stdout).trim().to_owned();
        if named.code == 0 && !name.is_empty() {
            return Ok(name);
        }
        let id = self
            .run_ok(
                self.command().args(["rev-parse", "--short", "MERGE_HEAD"]),
                "git rev-parse",
                cancel,
            )
            .await?;
        Ok(String::from_utf8_lossy(&id.stdout).trim().to_owned())
    }

    /// Fails unless a merge is open and `path` is, or was, one of its conflicts.
    async fn needs_conflict(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if self.running() != Some(Running::Merge) {
            return Err(GitError::InvalidInput("no merge is open here".to_owned()));
        }
        for which in ["--unmerged", "--resolve-undo"] {
            let paths = self.index_paths(which, cancel).await?;
            if paths.iter().any(|p| p == path.as_str()) {
                return Ok(());
            }
        }
        Err(GitError::InvalidInput(format!(
            "`{path}` has no conflict in this merge"
        )))
    }

    /// The two versions of a file that is in conflict.
    pub async fn versions(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Versions, GitError> {
        self.needs_conflict(path, cancel).await?;
        Ok(Versions {
            mine: self.version("HEAD", "MERGE_HEAD", path, cancel).await?,
            theirs: self.version("MERGE_HEAD", "HEAD", path, cancel).await?,
        })
    }

    /// The versions of a file in two commits, before they are joined.
    pub async fn versions_in(
        &self,
        ours: &str,
        theirs: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Versions, GitError> {
        let is_id = |id: &str| id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if let Some(other) = [ours, theirs].into_iter().find(|id| !is_id(id)) {
            return Err(GitError::InvalidInput(format!(
                "`{other}` is not a commit id"
            )));
        }
        Ok(Versions {
            mine: self.version(ours, theirs, path, cancel).await?,
            theirs: self.version(theirs, ours, path, cancel).await?,
        })
    }

    /// The version in `commit`, and who made it, as seen from `other`.
    async fn version(
        &self,
        commit: &str,
        other: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Version, GitError> {
        let object = format!("{commit}:{}", path.as_str());
        let mut size = self.object_size(&object, cancel).await?;
        if size.is_some_and(|size| size <= POINTER) {
            let text = self
                .run_ok(
                    self.command().args(["cat-file", "blob"]).arg(&object),
                    "git cat-file",
                    cancel,
                )
                .await?;
            size = size_in_pointer(&text.stdout).or(size);
        }
        let range = format!("{other}..{commit}");
        let (author_name, time) = self.last_change(&range, path.as_str(), cancel).await?;
        Ok(Version {
            size,
            author_name,
            time,
        })
    }

    /// Solves a conflict with one of the two versions, whole. Can be called
    /// again with the other one until the merge is finished. What the file held
    /// is kept: somebody may have worked on it by hand.
    pub async fn take_version(
        &self,
        path: &RepoPath,
        side: Side,
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        if let Err(e) = self.needs_conflict(path, cancel).await {
            return (Err(e), None);
        }
        let object = format!("{}:{}", side.revision(), path.as_str());
        let there = match self.object_size(&object, cancel).await {
            Ok(size) => size.is_some(),
            Err(e) => return (Err(e), None),
        };
        let paths = std::slice::from_ref(path);
        let work = async {
            if there {
                self.run_with_paths(&["checkout", side.revision()], paths, cancel)
                    .await
            } else {
                self.run_with_paths(&["rm", "-q", "-f", "--ignore-unmatch"], paths, cancel)
                    .await
            }
        };
        self.keeping(paths, self.interruptible("merge", work)).await
    }

    /// Opens the conflict of `path` again after it was marked as resolved. The
    /// file in the folder is left alone.
    pub async fn unresolve(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.needs_conflict(path, cancel).await?;
        let spec =
            self.writing_command()
                .args(["update-index", "--unresolve", "--", path.as_str()]);
        self.interruptible("merge", self.run_ok(spec, "git update-index", cancel))
            .await?;
        Ok(())
    }

    /// Gives the merge up: every file goes back to how it was before it.
    /// `git merge --abort` deletes a new file that somebody staged meanwhile,
    /// and takes back what else was staged, so that is refused. What somebody
    /// wrote into the files of the merge is kept like the content of a discard.
    pub async fn abort_merge(
        &self,
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        let worked_on = match self.check_abort(cancel).await {
            Ok(paths) => paths,
            Err(e) => return (Err(e), None),
        };
        let work = async {
            let spec = self
                .writing_command()
                .args(["merge", "--abort"])
                .timeout(self.work_limit);
            self.run_ok(spec, "git merge", cancel).await.map(|_| ())
        };
        let work = self.interruptible("merge", work);
        if worked_on.is_empty() {
            return (work.await, None);
        }
        self.keeping(&worked_on, work).await
    }

    /// Refuses when an abort would take more than the merge. Returns the files
    /// of the merge that do not hold what git put there.
    async fn check_abort(&self, cancel: &CancellationToken) -> Result<Vec<RepoPath>, GitError> {
        if self.running() != Some(Running::Merge) {
            return Err(GitError::InvalidInput("no merge is open here".to_owned()));
        }
        // git notes here what the merge itself made of every file.
        let made = run(
            self.command()
                .args(["rev-parse", "-q", "--verify", "AUTO_MERGE^{tree}"]),
            cancel,
        )
        .await?;
        let made = String::from_utf8_lossy(&made.stdout).trim().to_owned();
        let (of_the_merge, edited) = if made.is_empty() {
            let files = self.changed_between("HEAD", "MERGE_HEAD", cancel).await?;
            (files.clone(), files)
        } else {
            let index = self
                .command()
                .args(["--no-optional-locks", "diff-index", "--cached", "-z"])
                .args(["--name-only", "--no-renames", &made]);
            let index = self.run_ok(index, "git diff-index", cancel).await?;
            let edited = names_in(&index, "diff-index")?;
            let files = self.changed_between("HEAD", &made, cancel).await?;
            (files, edited)
        };
        let changes = self.status(cancel).await?;
        let own: Vec<&str> = changes
            .iter()
            .filter(|c| c.staged.is_some() && !c.conflicted)
            .map(|c| c.path.as_str())
            .filter(|path| !of_the_merge.contains(*path))
            .collect();
        if !own.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::WouldOverwrite,
                format!(
                    "{} is staged and not part of the merge: aborting would throw it away. Unstage it first",
                    name_files(&own)
                ),
            ));
        }
        self.start_file_watcher(cancel).await?;
        Ok(changes
            .into_iter()
            .filter(|c| c.conflicted || (c.staged.is_some() && edited.contains(c.path.as_str())))
            .map(|c| c.path)
            .collect())
    }

    /// Fails while a conflict is left; then a commit finishes the merge.
    pub async fn merge_is_solved(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let changes = self.status(cancel).await?;
        refuse_conflicts(changes.iter(), "the merge still has conflicts")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_three_stages_is_named_once() {
        let out = b"100644 a 1\ta b\x00100644 b 2\ta b\x00100644 c 3\ta b\x00100644 d 2\tc\0";
        assert_eq!(paths_of(out, false).unwrap(), ["a b", "c"]);
        assert!(paths_of(b"", false).unwrap().is_empty());
        assert!(paths_of(out, true).is_err());
        assert!(paths_of(&out[..out.len() - 1], false).is_err());
    }

    #[test]
    fn the_comments_of_git_are_no_message() {
        let text = "Merge branch 'side'\n\n# Conflicts:\n#\ta\n";
        assert_eq!(without_comments(text), "Merge branch 'side'");
    }
}
