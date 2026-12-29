//! What a switch or a pull really did to the checked-out files.
//!
//! git cannot replace a file that another program holds open (an editor, on
//! Windows). `switch` then still succeeds, with the old content in place, and
//! a fast-forward stops half way. Only stderr tells.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

use barrage_core::{ChangeKind, FileChange};
use barrage_process::{CommandSpec, run};
use tokio_util::sync::CancellationToken;

use crate::{
    AffectedFile, FileState, GitCli, GitError, GitErrorKind,
    cli::QUIET_FETCH,
    kind::{ALLOW_LONG_PATHS, is_too_long},
    unfinished::{ABSENT, Record, Versions},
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
pub(crate) fn blocked_files(stderr: &str) -> Vec<String> {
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

/// Whether another program has the file open in a way that keeps git from
/// replacing it.
#[cfg(windows)]
fn is_held(file: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt as _;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 7;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SHARING_VIOLATION: i32 = 32;
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(file)
        .is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
}

#[cfg(not(windows))]
fn is_held(_: &Path) -> bool {
    false
}

/// What a message says about the files an operation left, by what is certain.
pub(crate) fn name_left_over(files: &[AffectedFile]) -> String {
    let named = |wanted: &dyn Fn(&AffectedFile) -> bool| -> Vec<&str> {
        let files = files.iter().filter(|f| wanted(f));
        files.map(|f| f.path.as_str()).collect()
    };
    let left = named(&AffectedFile::is_left_over);
    let unknown = named(&|f| f.state == FileState::Unknown);
    let mut text = String::new();
    if !left.is_empty() {
        text.push_str(&format!(
            " Not your changes, but left by it: {}.",
            name_files(&left)
        ));
    }
    if !unknown.is_empty() {
        text.push_str(&format!(
            " Changed too, with content of neither version, so look before you give it up: {}.",
            name_files(&unknown)
        ));
    }
    text
}

/// What an earlier switch or pull left has to be put in order first.
pub(crate) fn left_by_earlier(operation: &str, files: Vec<AffectedFile>) -> GitError {
    GitError::about(
        GitErrorKind::PartlyUpdated,
        format!(
            "an earlier {operation} did not put every file in place.{}",
            name_left_over(&files)
        ),
        files,
    )
}

/// A command that replaces checked-out files by those of another commit.
pub(crate) struct Update<'a> {
    /// `switch`, `pull` or `combine`; git's own name for it is `git <operation>`.
    pub(crate) operation: &'static str,
    /// The branch that is checked out when it is done.
    pub(crate) branch: &'a str,
    /// The commit it brings; `None` if git has to find or refuse it.
    pub(crate) to: Option<&'a str>,
    /// The status before.
    pub(crate) before: &'a [FileChange],
}

impl GitCli {
    /// Runs `spec`, and accounts for every file it left behind when it did not
    /// get through. A record of it is kept until the files are in order.
    pub(crate) async fn update_files(
        &self,
        update: &Update<'_>,
        mut spec: CommandSpec,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let what = format!("git {}", update.operation);
        let from = self.head_or_empty(cancel).await?;
        let mut record = self.load_record();
        // git would refuse as well, but the record has to stay.
        self.refuse_lock_left(&record)?;
        if let Some(to) = update.to {
            if self.fetch_large_files(to, cancel).await? {
                // The rest arrives. `missing_assets` names those.
                spec = spec.env("GIT_LFS_SKIP_DOWNLOAD_ERRORS", "1");
            }
            self.refuse_open_files(&from, to, update.before, cancel)
                .await?;
        }
        let earlier = record.files.clone();
        update.operation.clone_into(&mut record.operation);
        record.running = update.to.map(|to| (from.clone(), to.to_owned()));
        // First, in case this process is killed in the middle.
        self.save_record(&record);

        let out = run(spec, cancel).await?;
        let blocked = blocked_files(&out.stderr);
        let too_long = is_too_long(&out.stderr);
        let result = out.ensure_success(&what);
        if result.is_ok() && blocked.is_empty() {
            record.running = None;
            self.save_record(&record);
            return Ok(());
        }
        let between = match update.to {
            Some(to) => self.versions_between(&from, to, cancel).await?,
            None => HashMap::new(),
        };
        let left = self.newly_left(update.before, &between, cancel).await?;
        let mut files: Vec<AffectedFile> = Vec::new();
        for (file, versions) in left {
            record.files.insert(file.path.clone(), versions);
            files.push(file);
        }
        record.running = None;
        self.save_record(&record);

        if files.is_empty() && blocked.is_empty() {
            // git changed nothing. Leftovers of an earlier attempt may be why.
            let Err(error) = result else { return Ok(()) };
            let error = GitError::from(error);
            let mut old = self
                .still_there(update.before, &between, &earlier, cancel)
                .await?;
            // Without a record a file could be a person's deletion or half of
            // their work, so then everything has to be the incoming version.
            // What the record holds was compared with it just before.
            let is_ours = if earlier.is_empty() {
                !old.is_empty() && old.iter().all(|f| f.state == FileState::Incoming)
            } else {
                old.iter().any(|f| earlier.contains_key(&f.path))
            };
            if error.kind() != GitErrorKind::WouldOverwrite || !is_ours {
                return Err(error);
            }
            old.sort_by(|a, b| a.path.cmp(&b.path));
            return Err(GitError::about(
                GitErrorKind::PartlyUpdated,
                format!(
                    "files left by an earlier attempt are in the way of the {}.{}",
                    update.operation,
                    name_left_over(&old)
                ),
                old,
            ));
        }

        let arrived = self.has_arrived(update, cancel).await?;
        let branch = update.branch;
        let state = match (arrived, update.operation) {
            (true, "pull" | "combine" | "revert") => {
                format!("`{branch}` is up to date now, but not every file here is.")
            }
            (true, _) => format!("`{branch}` is checked out now, but not every file is in place."),
            (false, operation @ ("pull" | "combine" | "revert")) => format!(
                "the {operation} stopped half way: `{branch}` did not move, but the folder is partly updated."
            ),
            (false, operation) => format!(
                "the {operation} to `{branch}` stopped half way: the branch before is still checked out, but the folder is partly updated."
            ),
        };
        let reason = if too_long {
            format!(" {ALLOW_LONG_PATHS}")
        } else if blocked.is_empty() {
            result
                .err()
                .map(GitError::from)
                // There git advises to commit or stash, the opposite of this.
                .filter(|e| e.kind() != GitErrorKind::WouldOverwrite)
                .map(|e| format!(" git said: {e}"))
                .unwrap_or_default()
        } else {
            format!(
                " git could not replace or remove {}, probably open in another program.",
                name_files(&blocked)
            )
        };
        let message = format!(
            "{state}{reason}{} Committing them would undo or repeat somebody's work.",
            name_left_over(&files)
        );
        // Nobody has a file open whose path is too long.
        let in_use = if too_long { Vec::new() } else { blocked };
        let kind = if in_use.is_empty() {
            GitErrorKind::PartlyUpdated
        } else {
            GitErrorKind::FilesInUse
        };
        for path in in_use {
            if !files.iter().any(|f| f.path == path) {
                files.push(AffectedFile {
                    path,
                    state: FileState::InUse,
                    is_new: false,
                    staged: false,
                });
            }
        }
        Err(GitError::about(kind, message, files))
    }

    /// Fails while another program holds a file that differs between `from` and
    /// `to`: found by git itself, it stops half way. What is changed here
    /// already, `before`, git refuses by itself, with a better reason.
    pub(crate) async fn refuse_open_files(
        &self,
        from: &str,
        to: &str,
        before: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if !self.finds_open_files {
            return Ok(());
        }
        // Only a help: without the list, git says it later.
        let Ok(between) = self.versions_between(from, to, cancel).await else {
            return Ok(());
        };
        let changed: HashSet<&str> = before.iter().map(|c| c.path.as_str()).collect();
        let mut paths: Vec<String> = between
            .into_iter()
            .filter(|(path, v)| v.previous != ABSENT && !changed.contains(path.as_str()))
            .map(|(path, _)| path)
            .collect();
        paths.sort_unstable();
        let (root, stop) = (self.root().to_owned(), cancel.clone());
        let held = tokio::task::spawn_blocking(move || {
            paths.retain(|path| !stop.is_cancelled() && is_held(&root.join(path)));
            paths
        })
        .await
        .unwrap_or_default();
        if held.is_empty() {
            return Ok(());
        }
        let message = format!(
            "nothing was changed. git could not replace or remove {}, probably open in another program.",
            name_files(&held)
        );
        let files = held
            .into_iter()
            .map(|path| AffectedFile {
                path,
                state: FileState::InUse,
                is_new: false,
                staged: false,
            })
            .collect();
        Err(GitError::about(GitErrorKind::FilesInUse, message, files))
    }

    /// The changes that are here now and were not `before`, as far as they
    /// concern files the operation works on. The others are somebody's work,
    /// saved in the meantime.
    async fn newly_left(
        &self,
        before: &[FileChange],
        between: &HashMap<String, Versions>,
        cancel: &CancellationToken,
    ) -> Result<Vec<(AffectedFile, Versions)>, GitError> {
        let before: HashMap<&str, &FileChange> =
            before.iter().map(|c| (c.path.as_str(), c)).collect();
        let after = self.status(cancel).await?;
        let new: Vec<&FileChange> = after
            .iter()
            .filter(|c| !c.conflicted && before.get(c.path.as_str()) != Some(c))
            .filter(|c| between.contains_key(c.path.as_str()))
            .collect();
        self.classify(&new, between, true, cancel).await
    }

    /// The files that were changed before already, in the way of the operation,
    /// each compared with what the record of an `earlier` attempt says, or else
    /// with the versions the operation goes between.
    async fn still_there(
        &self,
        before: &[FileChange],
        between: &HashMap<String, Versions>,
        earlier: &std::collections::BTreeMap<String, Versions>,
        cancel: &CancellationToken,
    ) -> Result<Vec<AffectedFile>, GitError> {
        let in_the_way: Vec<&FileChange> = before
            .iter()
            .filter(|c| !c.conflicted && between.contains_key(c.path.as_str()))
            .collect();
        let versions: HashMap<String, Versions> = in_the_way
            .iter()
            .filter_map(|c| {
                let path = c.path.as_str();
                let versions = earlier.get(path).or_else(|| between.get(path))?;
                Some((path.to_owned(), versions.clone()))
            })
            .collect();
        let found = self.classify(&in_the_way, &versions, false, cancel).await?;
        Ok(found.into_iter().map(|(file, _)| file).collect())
    }

    /// `just_now`: the operation has only just stopped, so whatever is there is
    /// noted as its result, also a content of neither version.
    async fn classify(
        &self,
        changes: &[&FileChange],
        versions: &HashMap<String, Versions>,
        just_now: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<(AffectedFile, Versions)>, GitError> {
        let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();
        let contents = self.contents(&paths, cancel).await?;
        Ok(changes
            .iter()
            .zip(contents)
            .filter_map(|(change, content)| {
                let path = change.path.as_str().to_owned();
                let mut versions = versions.get(&path)?.clone();
                if just_now {
                    versions.seen.clone_from(&content);
                }
                let state = content
                    .as_deref()
                    // Not just now, a deletion may be the person's.
                    .filter(|c| just_now || *c != ABSENT || versions.seen.is_some())
                    .and_then(|c| versions.state_of(c));
                let state = state.unwrap_or(FileState::Unknown);
                let is_new = change.head_oid.is_none();
                let file = AffectedFile {
                    path,
                    state,
                    is_new,
                    staged: change.staged.is_some(),
                };
                Some((file, versions))
            })
            .collect())
    }

    /// Whether the branch is checked out at the commit the operation brings.
    async fn has_arrived(
        &self,
        update: &Update<'_>,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let head = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        Ok(head == format!("refs/heads/{}", update.branch)
            && self.commit_of("HEAD", cancel).await?.as_deref() == update.to)
    }

    /// Fetches from the current branch's remote and fast-forwards to what it
    /// marked for this branch, as `git pull --ff-only` does, but never over an
    /// ignored file and never with an automatic stash.
    pub(crate) async fn pull_impl(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let head = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let Some(branch) = head.strip_prefix("refs/heads/") else {
            return Err(GitError::specific(
                GitErrorKind::DetachedHead,
                "HEAD is detached: no branch is checked out",
            ));
        };
        let merge = run(
            self.command()
                .args(["config", "--get-all"])
                .arg(format!("branch.{branch}.merge")),
            cancel,
        )
        .await?;
        if merge.stdout.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::NoUpstream,
                format!("`{branch}` has no upstream to pull from"),
            ));
        }
        // Also the merge below is reported as "git pull": what fails in it
        // fails for the same reasons.
        self.run_ok(
            self.network_command(QUIET_FETCH, cancel)
                .await?
                .args(["-c", "fetch.all=false", "fetch"])
                .args(self.progress_flag())
                .timeout(self.work_limit),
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
                return Err(GitError::specific(
                    GitErrorKind::NoUpstream,
                    format!(
                        "the upstream of `{branch}` ({}) is not on the remote",
                        String::from_utf8_lossy(&merge.stdout).trim()
                    ),
                ));
            }
            _ => {
                return Err(GitError::InvalidInput(format!(
                    "`{branch}` has several upstreams, which cannot be fast-forwarded to"
                )));
            }
        };
        self.start_file_watcher(cancel).await?;
        let before = self.ready_for_update(cancel).await?;
        if self.commit_of("HEAD", cancel).await?.is_none() {
            self.refuse_ignored_in_the_way(target, &before, cancel)
                .await?;
        }
        self.fast_forward("pull", branch, target, &before, cancel)
            .await
    }

    /// Fails while the `index.lock` of an operation in `record` that was killed
    /// is there. Until that is gone, no file can be put in order either.
    fn refuse_lock_left(&self, record: &Record) -> Result<(), GitError> {
        if !self.is_lock_left(record) {
            return Ok(());
        }
        Err(GitError::specific(
            GitErrorKind::IndexLocked,
            format!(
                "an earlier {} was killed and left `index.lock` in the git directory",
                record.operation
            ),
        ))
    }

    /// The status before files are replaced. Fails while the rest of an earlier
    /// operation is there that git would take for its own result.
    pub(crate) async fn ready_for_update(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<FileChange>, GitError> {
        // Before the files: the steps for them fail while the lock is there.
        self.refuse_lock_left(&self.load_record())?;
        let before = self.status(cancel).await?;
        let (record, left) = self.settle(&before, cancel).await?;
        // git takes a staged leftover for its own result, whatever the disk
        // holds: the pull would succeed, and a file that is missing or old
        // look like a person's change. Untracked ones it refuses by itself, if
        // they are in the way.
        let is_untracked = |file: &AffectedFile| {
            before
                .iter()
                .any(|c| c.path.as_str() == file.path && c.unstaged == Some(ChangeKind::Untracked))
        };
        match left {
            Some(left) if left.iter().all(is_untracked) => {}
            Some(left) => return Err(left_by_earlier(&record.operation, left)),
            // Any changed file may be a leftover then.
            None if before
                .iter()
                .any(|c| c.unstaged != Some(ChangeKind::Untracked)) =>
            {
                return Err(GitError::specific(
                    GitErrorKind::PartlyUpdated,
                    format!(
                        "an earlier {} did not finish, and it cannot be told which of the changed files it left",
                        record.operation
                    ),
                ));
            }
            None => {}
        }
        Ok(before)
    }

    /// Moves `branch`, which is checked out, on to `target`.
    pub(crate) async fn fast_forward(
        &self,
        operation: &'static str,
        branch: &str,
        target: &str,
        before: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let update = Update {
            operation,
            branch,
            to: Some(target),
            before,
        };
        let merge = self
            .writing_command()
            .args([
                "merge",
                "--ff-only",
                "--no-overwrite-ignore",
                "--no-autostash",
            ])
            .args(self.progress_flag())
            .arg(target)
            // Hooks and the reflog see what a `git pull` shows them.
            .env("GIT_REFLOG_ACTION", format!("{operation} --ff-only"))
            .timeout(self.work_limit);
        self.update_files(&update, merge, cancel).await
    }

    /// For the first commit of a branch git replaces ignored files without a
    /// word, whatever `--no-overwrite-ignore` says. It refuses by itself for
    /// all that `before` lists.
    async fn refuse_ignored_in_the_way(
        &self,
        target: &str,
        before: &[FileChange],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let listed = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-z", "--name-only", "--full-tree"])
                    .arg(target),
                "git ls-tree",
                cancel,
            )
            .await?;
        let incoming = String::from_utf8_lossy(&listed.stdout).into_owned();
        let known: HashSet<String> = before.iter().map(|c| c.path.as_str().to_owned()).collect();
        let root = self.root().to_path_buf();
        let in_the_way = tokio::task::spawn_blocking(move || {
            let mut found = BTreeSet::new();
            for path in incoming.split_terminator('\0') {
                // A file where a folder has to be is in the way, too.
                let folders = path.match_indices('/').map(|(end, _)| &path[..end]);
                let taken = folders
                    .map(|folder| (folder, true))
                    .chain([(path, false)])
                    .find(|(name, is_folder)| {
                        std::fs::symlink_metadata(root.join(name))
                            .is_ok_and(|meta| !(*is_folder && meta.is_dir()))
                    });
                if let Some((name, _)) = taken
                    && !known.contains(name)
                {
                    found.insert(name.to_owned());
                }
            }
            found.into_iter().collect::<Vec<_>>()
        })
        .await
        .map_err(|e| GitError::Parse(format!("looking for files in the way failed: {e}")))?;
        if in_the_way.is_empty() {
            return Ok(());
        }
        Err(GitError::specific(
            GitErrorKind::WouldOverwrite,
            format!(
                "the pull would overwrite files that git ignores here: {}",
                name_files(&in_the_way)
            ),
        ))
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
