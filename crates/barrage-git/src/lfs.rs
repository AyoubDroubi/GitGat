//! Whether git hands large files to Git LFS. Without the filter in its config
//! git stores the files themselves, and says nothing.

use std::path::PathBuf;

use barrage_core::{ChangeKind, FileChange};
use barrage_process::{CommandSpec, run};
use tokio_util::sync::CancellationToken;

use crate::{
    AffectedFile, GitCli, GitError, GitErrorKind,
    cli::{QUIET_FETCH, QUIET_PUSH, size_in_pointer},
    update::name_files,
};

/// A pointer is smaller than this; git-lfs itself reads no larger one.
const LARGEST_POINTER: u64 = 1024;

/// Whether git-lfs says that the server lacks a file. The others arrive then.
pub(crate) fn is_not_on_the_server(stderr: &str) -> bool {
    let has_text = ["does not exist on the server", "remote missing object"]
        .iter()
        .any(|text| stderr.contains(text));
    // Every server has words of its own: `[<id>] <words>: [404] <words>`.
    has_text
        || stderr.lines().any(|line| {
            let id = line
                .trim_start()
                .strip_prefix('[')
                .and_then(|l| l.split_once(']'));
            id.is_some_and(|(id, words)| {
                id.len() == 64
                    && id.bytes().all(|b| b.is_ascii_hexdigit())
                    && [": [404]", ": [410]"]
                        .iter()
                        .any(|code| words.contains(code))
            })
        })
}

/// Whether git, started as `git` says, has a filter for LFS in any config.
pub async fn lfs_is_set_up(git: CommandSpec, cancel: &CancellationToken) -> Result<bool, GitError> {
    // git uses `process` when there is one, else `clean`.
    let names = r"^filter\.lfs\.(clean|process)$";
    let out = run(git.args(["config", "-z", "--get-regexp", names]), cancel).await?;
    // `<name>\n<value>\0` for each.
    Ok(out.stdout.split(|b| *b == 0).any(|entry| {
        let mut parts = entry.splitn(2, |b| *b == b'\n');
        parts.next();
        parts.next().is_some_and(|v| !v.trim_ascii().is_empty())
    }))
}

/// A line of .gitattributes that sends files to LFS.
const RULE: &str = r"^[^#].*[[:space:]]filter=lfs([[:space:]]|$)";

const RULES: &str = ":(top,glob)**/.gitattributes";

/// Whether a `pre-push` hook sends the large files. One that starts another
/// script may do it too, but that can't be seen here.
fn calls_lfs(hook: &str) -> bool {
    hook.lines().map(str::trim_start).any(|line| {
        !line.starts_with('#')
            && (line.contains("git lfs pre-push") || line.contains("git-lfs pre-push"))
    })
}

/// So many paths fit into one command line, whatever their length.
const AT_ONCE: usize = 100;

/// The pattern of LFS for this one file. LFS knows no literal paths: without
/// the slash, `a.uasset` would also be the one in every folder. Elsewhere than
/// on Windows it would take the slash for the root of the disk.
fn only(path: &str) -> String {
    let path = path.replace(['[', ']'], "?");
    if cfg!(windows) {
        format!("/{path}")
    } else {
        path
    }
}

impl GitCli {
    pub async fn lfs_ready(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        lfs_is_set_up(self.command(), cancel).await
    }

    /// `true` if a `.gitattributes` sends files to LFS and git can't do that.
    pub async fn lfs_missing(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        if self.lfs_ready(cancel).await? {
            return Ok(false);
        }
        // The file at the root may be new; those in folders count once tracked.
        let root = std::fs::read_to_string(self.root().join(".gitattributes")).unwrap_or_default();
        if root.lines().any(|line| {
            !line.starts_with('#') && line.split_whitespace().skip(1).any(|a| a == "filter=lfs")
        }) {
            return Ok(true);
        }
        let out = run(
            self.command()
                .args(["grep", "-q", "-E", "-e", RULE, "--"])
                .arg(":(top,glob)**/.gitattributes")
                .timeout(self.read_limit),
            cancel,
        )
        .await?;
        Ok(out.code == 0)
    }

    /// `git lfs install --local`: the filter and the hooks, here only.
    pub async fn set_up_lfs(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let spec = self.command().args(["lfs", "install", "--local"]);
        let Err(e) = self.run_ok(spec, "git lfs install", cancel).await else {
            return Ok(());
        };
        // LFS leaves a hook of somebody else alone, but its filter is set by then.
        let (path, hook) = self.pre_push_hook(cancel).await?;
        if hook.is_none_or(|h| calls_lfs(&h)) || !self.lfs_ready(cancel).await? {
            return Err(e);
        }
        Err(GitError::about(
            GitErrorKind::Process,
            format!(
                "Git LFS is set up, but this repository has a pre-push hook of its own, and LFS did not change it. Barrage Gate sends the large files itself. A push with another program leaves them out until this line is in {}: git lfs pre-push \"$@\"",
                path.display()
            ),
            Vec::new(),
        ))
    }

    /// Where git looks for the `pre-push` hook, and what is in it.
    async fn pre_push_hook(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(PathBuf, Option<String>), GitError> {
        let spec = self.command().args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "hooks/pre-push",
        ]);
        let out = self.run_ok(spec, "git rev-parse", cancel).await?;
        let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim_end());
        let hook = std::fs::read(&path).ok();
        Ok((path, hook.map(|h| String::from_utf8_lossy(&h).into_owned())))
    }

    /// Sends the large files of `branch`. The hook of LFS does that too, but a
    /// hook of somebody else may stand in its place, and git would push the
    /// commits without the files and report success. It has to come first: LFS
    /// leaves out what the server has commits for.
    pub(crate) async fn send_large_files(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if !self.may_hold_large_files(branch, cancel).await? {
            return Ok(());
        }
        // `git lfs push` needs no filter. Without one, only pointers that are
        // really there are a reason to ask for LFS.
        if !self.lfs_ready(cancel).await? && !self.has_new_pointers(branch, cancel).await? {
            return Ok(());
        }
        let spec = self
            .network_command(QUIET_PUSH, cancel)
            .await?
            .args(["lfs", "push", "origin"])
            .arg(format!("refs/heads/{branch}"))
            .timeout(self.work_limit);
        match self.run_ok(spec, "git lfs push", cancel).await {
            Err(e) if e.kind() == GitErrorKind::LfsNotSetUp => Err(GitError::specific(
                GitErrorKind::LfsNotSetUp,
                "This push has large files, and Git LFS, which sends them, is not installed. Nothing was pushed.",
            )),
            other => other.map(drop),
        }
    }

    /// Downloads the files of LFS that commit `to` needs and this computer
    /// lacks, before anything in the folder is replaced: git would delete the old files
    /// first, and then stop at the first one that does not arrive. `true` if the
    /// server lacks some as well.
    pub(crate) async fn fetch_large_files(
        &self,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        if !self.has_large_files(to, cancel).await?
            || !self.lfs_ready(cancel).await?
            || self.origin_url(cancel).await?.is_none()
        {
            return Ok(false);
        }
        let spec = self
            .network_command(QUIET_FETCH, cancel)
            .await?
            .args(["lfs", "fetch", "origin", to])
            .timeout(self.work_limit);
        let out = run(spec, cancel).await?;
        if is_not_on_the_server(&out.stderr) {
            return Ok(true);
        }
        out.ensure_success("git lfs fetch")?;
        Ok(false)
    }

    /// Whether a `.gitattributes` of `commit` sends files to LFS.
    async fn has_large_files(
        &self,
        commit: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let spec = self
            .command()
            .args(["grep", "-q", "-E", "-e", RULE, commit, "--", RULES])
            .timeout(self.read_limit);
        let found = run(spec, cancel).await?;
        // Anything but this is a failure, and says nothing about the rules.
        if found.code == 1 {
            return Ok(false);
        }
        found.ensure_success("git grep")?;
        Ok(true)
    }

    /// Whether a commit of `branch` that the server lacks may hold a file of
    /// LFS. Yes when in doubt: then LFS looks for itself, which only takes time.
    async fn may_hold_large_files(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let tip = format!("refs/heads/{branch}");
        if self.has_large_files(&tip, cancel).await? {
            return Ok(true);
        }
        // Rules of this computer only: of the repository, the person, everybody.
        let mut own = vec![self.common_dir().join("info/attributes")];
        for name in ["GIT_ATTR_GLOBAL", "GIT_ATTR_SYSTEM"] {
            // It ends with 1 when there is no such file.
            let out = run(self.command().args(["var", name]), cancel).await?;
            own.extend(
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(PathBuf::from),
            );
        }
        let has_rule = |file: &PathBuf| {
            std::fs::read(file).is_ok_and(|t| String::from_utf8_lossy(&t).contains("filter=lfs"))
        };
        if own.iter().any(has_rule) {
            return Ok(true);
        }
        // The branch may have had rules before.
        let before = self
            .command()
            .args(["rev-list", "-1", "--full-history"])
            .arg(&tip)
            .args(["--not", "--remotes=origin", "--", RULES])
            .timeout(self.read_limit);
        let changed = self.run_ok(before, "git rev-list", cancel).await?;
        Ok(!changed.stdout.is_empty())
    }

    /// Those of `paths` that a rule sends to LFS, and whether that is all.
    async fn with_lfs_rule(
        &self,
        paths: &[&str],
        cancel: &CancellationToken,
    ) -> Result<(Vec<String>, bool), GitError> {
        let spec = self
            .command()
            .args(["check-attr", "-z", "--stdin", "filter"])
            .stdin(paths.join("\0").into_bytes())
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git check-attr", cancel).await?;
        let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
        let files = fields
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|f| f[2] == b"lfs")
            .map(|f| String::from_utf8_lossy(f[0]).into_owned())
            .collect();
        Ok((files, !out.truncated))
    }

    /// Files of LFS that never arrived: the small text that stands for the file
    /// lies in its place, and Unreal cannot open that. Read-only.
    pub async fn missing_assets(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "ls-files", "-z"])
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git ls-files", cancel).await?;
        let root = self.root().to_owned();
        let stop = cancel.clone();
        let small = tokio::task::spawn_blocking(move || {
            out.stdout
                .split(|b| *b == 0)
                .take_while(|_| !stop.is_cancelled())
                .filter_map(|path| std::str::from_utf8(path).ok())
                .filter(|path| {
                    let path = root.join(path);
                    std::fs::symlink_metadata(&path)
                        .is_ok_and(|m| m.is_file() && m.len() < LARGEST_POINTER)
                        && std::fs::read(&path).is_ok_and(|t| size_in_pointer(&t).is_some())
                })
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| GitError::Parse(format!("reading the files failed: {e}")))?;
        if small.is_empty() {
            return Ok(small);
        }
        let paths: Vec<&str> = small.iter().map(String::as_str).collect();
        Ok(self.with_lfs_rule(&paths, cancel).await?.0)
    }

    /// Downloads what [`Self::missing_assets`] names. Returns the files that the
    /// server does not have either.
    pub async fn download_missing(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        self.interruptible("download", self.download_missing_impl(cancel))
            .await
    }

    async fn download_missing_impl(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let missing = self.missing_assets(cancel).await?;
        if missing.is_empty() {
            return Ok(missing);
        }
        let spec = self
            .network_command(QUIET_FETCH, cancel)
            .await?
            .args(["lfs", "fetch", "origin"])
            .timeout(self.work_limit);
        let out = run(spec, cancel).await?;
        let is_lacking = is_not_on_the_server(&out.stderr);
        if !is_lacking {
            out.ensure_success("git lfs fetch")?;
        }
        // `git lfs pull`, and a checkout of everything, would also bring back
        // the files that the person deleted.
        let deleted = self
            .command()
            .args(["--no-optional-locks", "ls-files", "--deleted", "-z"])
            .timeout(self.read_limit);
        let deleted = self.run_ok(deleted, "git ls-files", cancel).await?;
        let all_at_once = deleted.stdout.is_empty() && !deleted.truncated;
        let at_once = if all_at_once { missing.len() } else { AT_ONCE };
        for some in missing.chunks(at_once) {
            let mut spec = self.writing_command().args(["lfs", "checkout"]);
            if !all_at_once {
                spec = spec.arg("--").args(some.iter().map(|path| only(path)));
            }
            let out = run(spec.timeout(self.work_limit), cancel).await?;
            if !is_lacking {
                out.ensure_success("git lfs checkout")?;
            }
        }
        self.missing_assets(cancel).await
    }

    /// Refuses files that belong in LFS while git would store them itself.
    pub(crate) async fn refuse_without_lfs<'a>(
        &self,
        changes: impl Iterator<Item = &'a FileChange>,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let paths: Vec<&str> = changes
            .filter(|c| c.unstaged != Some(ChangeKind::Deleted))
            .map(|c| c.path.as_str())
            .collect();
        if paths.is_empty() || self.lfs_ready(cancel).await? {
            return Ok(());
        }
        let (files, is_all) = self.with_lfs_rule(&paths, cancel).await?;
        if files.is_empty() && is_all {
            return Ok(());
        }
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        Err(GitError::about(
            GitErrorKind::LfsNotSetUp,
            format!(
                "Git LFS is not set up. Large files would go into git itself, for good. Not staged: {}",
                name_files(&names)
            ),
            names.into_iter().map(AffectedFile::named).collect(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_file_is_known_whatever_words_the_server_has_for_it() {
        let id = "cd0ee12d0209c9a6c8eb3bac076848b57a5ea95d502664745f8ef583b498a757";
        assert!(is_not_on_the_server(&format!(
            "[{id}] not here: [404] not here"
        )));
        assert!(!is_not_on_the_server(&format!("[{id}] later: [503] later")));
        assert!(!is_not_on_the_server(
            "batch response: [404] no such project"
        ));
    }
}
