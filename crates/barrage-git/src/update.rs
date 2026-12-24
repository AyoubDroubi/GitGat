//! What a switch or a pull really did to the checked-out files.
//!
//! git cannot replace a file that another program holds open (an editor, on
//! Windows). `switch` then still succeeds, with the old content in place, and
//! a fast-forward stops half way. Only stderr tells.

use std::collections::{HashMap, HashSet};

use barrage_core::{FileChange, RepoPath};
use barrage_process::{Output, run};
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError, GitErrorKind,
    cli::{LONG_OPERATION_TIMEOUT, QUIET_FETCH},
};

/// Most file names a message lists.
const NAMED_FILES: usize = 10;

/// `` `a`, `b` and 3 more ``.
pub(crate) fn name_files<S: AsRef<str>>(files: &[S]) -> String {
    let shown: Vec<String> = files
        .iter()
        .take(NAMED_FILES)
        .map(|f| format!("`{}`", f.as_ref()))
        .collect();
    let mut text = shown.join(", ");
    if files.len() > NAMED_FILES {
        text.push_str(&format!(" and {} more", files.len() - NAMED_FILES));
    }
    text
}

/// The files git says it could not write or remove, in order.
fn blocked_files(stderr: &str) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for line in stderr.lines() {
        let Some(text) = ["error: ", "warning: ", "fatal: "]
            .iter()
            .find_map(|level| line.trim_end().strip_prefix(level))
        else {
            continue;
        };
        let file = ["unable to unlink old '", "unable to unlink '"]
            .iter()
            .find_map(|start| text.strip_prefix(start))
            .and_then(|rest| rest.rsplit_once("': "))
            .or_else(|| {
                ["unable to create file ", "unable to write file "]
                    .iter()
                    .find_map(|start| text.strip_prefix(start))
                    .map(|rest| rest.rsplit_once(": ").unwrap_or((rest, "")))
            });
        if let Some((file, _)) = file
            && !files.iter().any(|f| f == file)
        {
            files.push(file.to_owned());
        }
    }
    files
}

fn files_in_use(message: String) -> GitError {
    GitError::Specific {
        kind: GitErrorKind::FilesInUse,
        message,
    }
}

impl GitCli {
    /// Fails if `git switch` to `branch` ended well but left files behind.
    pub(crate) fn check_switched(&self, branch: &str, out: &Output) -> Result<(), GitError> {
        let blocked = blocked_files(&out.stderr);
        if blocked.is_empty() {
            return Ok(());
        }
        Err(files_in_use(format!(
            "`{branch}` is checked out now, but git could not replace or remove {}: probably open in another program. They still hold the content of the branch before, so committing them would undo work on `{branch}`",
            name_files(&blocked)
        )))
    }

    /// Fetches from the current branch's remote and fast-forwards to what it
    /// marked for this branch, as `git pull --ff-only` does, but never over an
    /// ignored file and never with an automatic stash.
    pub(crate) async fn pull_impl(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let head = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let Some(branch) = head.strip_prefix("refs/heads/") else {
            return Err(GitError::Specific {
                kind: GitErrorKind::DetachedHead,
                message: "HEAD is detached: no branch is checked out".to_owned(),
            });
        };
        let merge = run(
            self.command()
                .args(["config", "--get-all"])
                .arg(format!("branch.{branch}.merge")),
            cancel,
        )
        .await?;
        if merge.stdout.is_empty() {
            return Err(GitError::Specific {
                kind: GitErrorKind::NoUpstream,
                message: format!("`{branch}` has no upstream to pull from"),
            });
        }
        // Also the merge below is reported as "git pull": what fails in it
        // fails for the same reasons.
        self.run_ok(
            self.network_command(QUIET_FETCH, cancel)
                .await?
                .args(["-c", "fetch.all=false", "fetch"])
                .timeout(LONG_OPERATION_TIMEOUT),
            "git pull",
            cancel,
        )
        .await?;
        let fetched = std::fs::read(self.git_dir().join("FETCH_HEAD"))
            .map_err(|e| GitError::Parse(format!("cannot read FETCH_HEAD: {e}")))?;
        let targets = marked_for_merge(&fetched);
        let target = match targets.as_slice() {
            [one] => one,
            [] => {
                return Err(GitError::Specific {
                    kind: GitErrorKind::NoUpstream,
                    message: format!(
                        "the upstream of `{branch}` ({}) is not on the remote",
                        String::from_utf8_lossy(&merge.stdout).trim()
                    ),
                });
            }
            _ => {
                return Err(GitError::InvalidInput(format!(
                    "`{branch}` has several upstreams, which cannot be fast-forwarded to"
                )));
            }
        };
        self.start_file_watcher(cancel).await?;
        let out = run(
            self.writing_command()
                .args([
                    "merge",
                    "--ff-only",
                    "--no-overwrite-ignore",
                    "--no-autostash",
                ])
                .arg(target)
                // Hooks and the reflog see what a `git pull` shows them.
                .env("GIT_REFLOG_ACTION", "pull --ff-only")
                .timeout(LONG_OPERATION_TIMEOUT),
            cancel,
        )
        .await?;
        let blocked = blocked_files(&out.stderr);
        let error = match out.ensure_success("git pull") {
            Ok(_) if blocked.is_empty() => return Ok(()),
            Ok(_) => {
                return Err(files_in_use(format!(
                    "`{branch}` is up to date now, but git could not replace or remove {}: probably open in another program. Committing them would undo the work that was just pulled",
                    name_files(&blocked)
                )));
            }
            Err(e) => GitError::from(e),
        };
        if !blocked.is_empty() {
            // The error matters more than the list it is explained with.
            let done = self.touched_by(target, cancel).await.unwrap_or_default();
            let done: Vec<&str> = done.iter().map(|c| c.path.as_str()).collect();
            return Err(files_in_use(format!(
                "the pull stopped half way: git could not replace {}, probably open in another program. `{branch}` did not move, but the folder is partly updated.{}",
                name_files(&blocked),
                if done.is_empty() {
                    String::new()
                } else {
                    format!(
                        " Not your changes, but left by the pull: {}",
                        name_files(&done)
                    )
                }
            )));
        }
        if error.kind() == GitErrorKind::WouldOverwrite
            && let Ok(files) = self.touched_by(target, cancel).await
            && !files.is_empty()
            && self
                .all_as_in(target, &files, cancel)
                .await
                .unwrap_or(false)
        {
            let files: Vec<&str> = files.iter().map(|c| c.path.as_str()).collect();
            return Err(GitError::Specific {
                kind: GitErrorKind::PartlyUpdated,
                message: format!(
                    "a pull was stopped half way before: {} already hold the new version, which `{branch}` does not have yet",
                    name_files(&files)
                ),
            });
        }
        Err(error)
    }

    /// The changed files here that `target` changes as well. git refuses to
    /// fast-forward over a person's own change, so after a stopped attempt
    /// these are its own.
    async fn touched_by(
        &self,
        target: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<FileChange>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "diff", "--name-only", "-z"])
                    .args(["--no-renames", "HEAD", target, "--"]),
                "git diff",
                cancel,
            )
            .await?;
        let incoming: HashSet<String> = out
            .stdout
            .split(|b| *b == 0)
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        let mut changes = self.status(cancel).await?;
        changes.retain(|c| incoming.contains(c.path.as_str()));
        Ok(changes)
    }

    /// `true` if every one of `files` is on disk what `target` holds.
    async fn all_as_in(
        &self,
        target: &str,
        files: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let on_disk: Vec<&RepoPath> = files
            .iter()
            .map(|c| &c.path)
            .filter(|p| self.root().join(p.as_str()).symlink_metadata().is_ok())
            .collect();
        // Both lists are one line per path.
        if on_disk.iter().any(|p| p.as_str().contains('\n')) {
            return Ok(false);
        }
        let lines: String = on_disk.iter().map(|p| format!("{p}\n")).collect();
        let hashed = self
            .run_ok(
                self.command()
                    .args(["hash-object", "--stdin-paths"])
                    .stdin(lines.into_bytes())
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git hash-object",
                cancel,
            )
            .await?;
        let tree = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-z", target])
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git ls-tree",
                cancel,
            )
            .await?;
        if hashed.truncated || tree.truncated {
            return Err(GitError::Parse("truncated git output".to_owned()));
        }
        let hashed = String::from_utf8_lossy(&hashed.stdout);
        let on_disk: HashMap<&str, &str> = on_disk
            .iter()
            .map(|p| p.as_str())
            .zip(hashed.lines())
            .collect();
        // `<mode> <type> <oid>\t<path>`
        let tree = String::from_utf8_lossy(&tree.stdout);
        let tree: HashMap<&str, &str> = tree
            .split('\0')
            .filter_map(|r| r.split_once('\t'))
            .filter_map(|(meta, path)| Some((path, meta.rsplit(' ').next()?)))
            .collect();
        Ok(files
            .iter()
            .map(|c| c.path.as_str())
            .all(|p| on_disk.get(p) == tree.get(p)))
    }
}

/// The commits `git fetch` marked for the current branch: `<oid>\t\t<text>`;
/// the others say `not-for-merge` between the tabs.
fn marked_for_merge(fetch_head: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(fetch_head)
        .lines()
        .filter_map(|line| line.split_once("\t\t"))
        .map(|(oid, _)| oid.to_owned())
        .filter(|oid| !oid.is_empty() && oid.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_files_come_from_gits_own_messages() {
        let stderr = "Updating 1..2\n\
            error: unable to unlink old 'a b.txt': Invalid argument\r\n\
            warning: unable to unlink 'd/it's.txt': Permission denied\n\
            error: unable to create file مستوى/x: y.txt: Permission denied\n\
            error: unable to unlink old 'a b.txt': Invalid argument\n\
            warning: unable to access 'x': Permission denied\n\
            unable to unlink 'said by a hook': no";
        assert_eq!(
            blocked_files(stderr),
            ["a b.txt", "d/it's.txt", "مستوى/x: y.txt"]
        );
    }

    #[test]
    fn long_lists_are_cut_and_say_so() {
        let files: Vec<String> = (0..12).map(|n| n.to_string()).collect();
        assert!(name_files(&files).ends_with("`9` and 2 more"));
        assert_eq!(name_files(&files[..2]), "`0`, `1`");
    }

    #[test]
    fn only_marked_commits_are_merged() {
        let text = b"aa11\t\tbranch 'main' of x\nbb22\tnot-for-merge\tbranch 'y' of x\n";
        assert_eq!(marked_for_merge(text), ["aa11"]);
    }
}
