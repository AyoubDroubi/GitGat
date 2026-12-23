//! `GitCli`: a validated handle on one repository's top-level directory.

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::Duration,
};

use barrage_core::{ChangeKind, FileChange, RepoPath};
use barrage_process::{CommandSpec, Output, ProcessError, run};
use tokio_util::sync::CancellationToken;

use crate::{
    GitError,
    diff::{DEFAULT_MAX_LINES, DIFF_CONFIG, DIFF_PREFIXES, DiffKind, FileDiff, parse_unified},
    porcelain::parse_porcelain_v2_z,
};

const REQUIRED_GIT: &str = "2.45";
const MIN_VERSION: (u32, u32) = (2, 45);

/// Timeout for operations that can run for a long time on large LFS repos:
/// network transfers (fetch/push/pull) and every index- or worktree-writing
/// command. `git switch`/`git restore` run the git-lfs smudge filter (which
/// may download gigabytes) and `git add` runs the clean filter (hashing big
/// binaries). User aborts go through the cancellation token instead.
pub(crate) const LONG_OPERATION_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// `true` if `<git_dir>/index.lock` exists (git left it behind after being
/// killed, and will refuse index writes until it is removed).
fn index_lock_exists(git_dir: &Path) -> bool {
    git_dir.join("index.lock").exists()
}

/// A local branch. For a branch whose upstream is gone, `upstream` is
/// `Some(name)`, `gone` is `true` and `ahead`/`behind` are 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub is_head: bool,
    /// The configured upstream no longer exists (deleted on the remote and
    /// pruned by a fetch).
    pub gone: bool,
}

/// One ref from `git for-each-ref`: branches, remote-tracking branches and tags.
/// Annotated tags are peeled, so `target` is always a commit (or whatever the
/// tag points to for a tag of a non-commit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefEntry {
    /// Full name, e.g. `refs/heads/main`, `refs/remotes/origin/main`, `refs/tags/v1`.
    pub name: String,
    /// Object id the ref resolves to after peeling.
    pub target: String,
    /// `true` for the checked-out local branch.
    pub is_head: bool,
}

#[derive(Debug, Clone)]
pub struct GitCli {
    root: PathBuf,
    /// Absolute git directory of this worktree (holds `index.lock`).
    git_dir: PathBuf,
    /// Absolute common directory (shared `refs/`, `packed-refs`); equals
    /// `git_dir` outside linked worktrees.
    common_dir: PathBuf,
    git: PathBuf,
    /// Extra environment applied to every git invocation (see `with_env`).
    env: Vec<(OsString, OsString)>,
}

/// Parses `git version 2.53.0.windows.1` / `git version 2.45.0` into
/// `(major, minor)`.
fn parse_git_version(text: &str) -> Result<(u32, u32), GitError> {
    let bad = || GitError::Parse(format!("unrecognised git version output `{}`", text.trim()));
    let version = text
        .trim()
        .strip_prefix("git version ")
        .ok_or_else(bad)?
        .split_whitespace()
        .next()
        .ok_or_else(bad)?;
    let mut parts = version.split('.');
    let major = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let minor = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    Ok((major, minor))
}

fn check_git_version(text: &str) -> Result<(), GitError> {
    if parse_git_version(text)? >= MIN_VERSION {
        Ok(())
    } else {
        Err(GitError::GitTooOld {
            found: text.trim().trim_start_matches("git version ").to_owned(),
            required: REQUIRED_GIT,
        })
    }
}

/// Parses `upstream:track,nobracket`: `""`, `gone`, `ahead N`, `behind M` or
/// `ahead N, behind M`.
fn parse_track(track: &str) -> Result<(u32, u32), GitError> {
    let bad = || GitError::Parse(format!("unrecognised upstream tracking `{track}`"));
    if track.is_empty() || track == "gone" {
        return Ok((0, 0));
    }
    let (mut ahead, mut behind) = (0, 0);
    for part in track.split(", ") {
        if let Some(n) = part.strip_prefix("ahead ") {
            ahead = n.parse().map_err(|_| bad())?;
        } else if let Some(n) = part.strip_prefix("behind ") {
            behind = n.parse().map_err(|_| bad())?;
        } else {
            return Err(bad());
        }
    }
    Ok((ahead, behind))
}

impl GitCli {
    /// Opens the repository containing `path`. Checks the git version, then
    /// resolves the top-level directory.
    pub async fn open(path: &Path, cancel: &CancellationToken) -> Result<GitCli, GitError> {
        let git = PathBuf::from("git");

        let version = run(CommandSpec::new(&git, path).arg("--version"), cancel)
            .await?
            .ensure_success("git --version")?;
        check_git_version(&String::from_utf8_lossy(&version.stdout))?;

        let top = run(
            CommandSpec::new(&git, path).args([
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--path-format=absolute",
                "--git-common-dir",
            ]),
            cancel,
        )
        .await?;
        if top.code != 0 {
            // stderr is already redacted; surfacing it keeps e.g. "dubious
            // ownership" from being reported as a plain not-a-repository.
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
                detail: top.stderr.trim().to_owned(),
            });
        }
        let text = String::from_utf8_lossy(&top.stdout);
        let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
        let (Some(top_line), Some(dir_line), Some(common_line)) =
            (lines.next(), lines.next(), lines.next())
        else {
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
                detail: "git returned no top-level, git or common directory".to_owned(),
            });
        };
        if top_line.is_empty() || dir_line.is_empty() || common_line.is_empty() {
            return Err(GitError::NotARepository {
                path: path.to_path_buf(),
                detail: "git returned an empty top-level, git or common directory".to_owned(),
            });
        }
        // git prints forward slashes on Windows; rebuild with native separators.
        let root: PathBuf = Path::new(top_line).components().collect();
        let git_dir: PathBuf = Path::new(dir_line).components().collect();
        let common_dir: PathBuf = Path::new(common_line).components().collect();
        Ok(GitCli {
            root,
            git_dir,
            common_dir,
            git,
            env: Vec::new(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Absolute git directory: `<root>/.git`, or a linked worktree's own
    /// gitdir (outside the root).
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// Absolute common directory (`git rev-parse --git-common-dir`): the same
    /// as [`Self::git_dir`] except in a linked worktree, where it is the main
    /// repository's git directory holding the shared `refs/` and `packed-refs`.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// Builds a command that runs in the repository root.
    pub(crate) fn command(&self) -> CommandSpec {
        let mut spec = CommandSpec::new(&self.git, &self.root);
        for (key, value) in &self.env {
            spec = spec.env(key, value);
        }
        spec
    }

    /// Adds an environment variable to every later git invocation of this
    /// handle (e.g. hermetic `GIT_CONFIG_GLOBAL`/`HOME` in tests). The
    /// prompt-free variables forced by `barrage-process` still win.
    #[must_use]
    pub fn with_env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    pub(crate) async fn run_ok(
        &self,
        spec: CommandSpec,
        what: &str,
        cancel: &CancellationToken,
    ) -> Result<Output, GitError> {
        Ok(run(spec, cancel).await?.ensure_success(what)?)
    }

    /// Runs an index- or worktree-writing operation. A timeout or a
    /// cancellation anywhere inside it becomes [`GitError::Interrupted`],
    /// reporting whether git left `index.lock` behind (killed git never
    /// removes it, and every later index write then fails).
    async fn interruptible<T>(
        &self,
        operation: &'static str,
        work: impl Future<Output = Result<T, GitError>>,
    ) -> Result<T, GitError> {
        match work.await {
            Err(GitError::Process(
                source @ (ProcessError::Timeout { .. } | ProcessError::Cancelled),
            )) => Err(GitError::Interrupted {
                operation,
                index_lock_left: index_lock_exists(&self.git_dir),
                source,
            }),
            other => other,
        }
    }

    /// Runs a path-taking git subcommand with the paths passed NUL-separated
    /// on stdin (avoids the ~32k Windows command-line limit). Paths are
    /// matched literally, never as globs or pathspec magic.
    async fn run_with_paths(
        &self,
        subcommand: &[&str],
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut stdin = Vec::new();
        for path in paths {
            stdin.extend_from_slice(path.as_str().as_bytes());
            stdin.push(0);
        }
        // No `--` on argv: the paths are not on argv at all. They arrive on
        // stdin, where a leading dash cannot be mistaken for an option.
        // `--literal-pathspecs` stops names like `[a].txt` from acting as globs.
        let spec = self
            .command()
            .arg("--literal-pathspecs")
            .args(subcommand)
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
            .stdin(stdin)
            // Every caller writes the index or worktree and may run LFS filters.
            .timeout(LONG_OPERATION_TIMEOUT);
        let what = format!("git {}", subcommand[0]);
        self.run_ok(spec, &what, cancel).await?;
        Ok(())
    }

    /// Stages the given paths (including deletions).
    pub async fn stage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible("stage", self.run_with_paths(&["add"], paths, cancel))
            .await
    }

    /// `true` only if HEAD is a symbolic ref to a branch that does not exist yet.
    async fn head_is_unborn(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        let sym = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        if sym.code != 0 {
            return Ok(false);
        }
        let target = String::from_utf8_lossy(&sym.stdout).trim().to_owned();
        let exists = run(
            self.command().args(["show-ref", "--verify", "-q", &target]),
            cancel,
        )
        .await?;
        Ok(exists.code == 1)
    }

    /// Removes the given paths from the index, leaving the working tree alone.
    pub async fn unstage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible("unstage", self.unstage_impl(paths, cancel))
            .await
    }

    async fn unstage_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        // On an unborn HEAD (first commit) `restore --staged` cannot resolve
        // HEAD; dropping the index entries is the equivalent.
        let head = run(
            self.command().args(["rev-parse", "--verify", "-q", "HEAD"]),
            cancel,
        )
        .await?;
        match head.code {
            0 => {
                self.run_with_paths(&["restore", "--staged"], paths, cancel)
                    .await
            }
            1 if self.head_is_unborn(cancel).await? => {
                self.run_with_paths(&["rm", "--cached", "-q"], paths, cancel)
                    .await
            }
            // Exit 1 with an existing branch ref (broken ref) or any other
            // code: never guess, an `rm --cached` would corrupt the index.
            code => Err(GitError::BrokenHead(format!(
                "HEAD does not resolve to a commit (git rev-parse exited {code}){}",
                if head.stderr.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {}", head.stderr.trim())
                }
            ))),
        }
    }

    /// Commits the index. The message goes in on stdin; returns the full sha.
    pub async fn commit(
        &self,
        message: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.interruptible("commit", self.commit_impl(message, cancel))
            .await
    }

    async fn commit_impl(
        &self,
        message: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        if message.trim().is_empty() {
            return Err(GitError::InvalidInput("commit message is empty".to_owned()));
        }
        let spec = self
            .command()
            .args(["commit", "-F", "-"])
            .stdin(message.as_bytes().to_vec())
            // Hooks and LFS clean filters can take a long time.
            .timeout(LONG_OPERATION_TIMEOUT);
        // git reports "nothing to commit" on stdout with exit 1; keep that text.
        // stdout (status, hook output) is not redacted by the runner, so
        // redact it before it can reach an error message.
        let mut out = run(spec, cancel).await?;
        if out.code != 0 && out.stderr.trim().is_empty() {
            out.stderr = barrage_process::redact(&String::from_utf8_lossy(&out.stdout));
        }
        if out.code != 0 && out.stderr.trim().is_empty() {
            out.stderr = format!("git commit exited with code {}", out.code);
        }
        out.ensure_success("git commit")?;

        let head = self
            .run_ok(
                self.command().args(["rev-parse", "HEAD"]),
                "git rev-parse HEAD",
                cancel,
            )
            .await?;
        let sha = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        if sha.len() != 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(GitError::Parse(format!("unexpected HEAD sha `{sha}`")));
        }
        Ok(sha)
    }

    /// Reverts working-tree changes of tracked files. Refuses (before touching
    /// anything) if any requested path is untracked: discard never deletes.
    pub async fn discard(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible("discard", self.discard_impl(paths, cancel))
            .await
    }

    async fn discard_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let status = self.status(cancel).await?;
        let untracked: Vec<RepoPath> = paths
            .iter()
            .filter(|p| {
                status
                    .iter()
                    .any(|c| c.path == **p && c.unstaged == Some(ChangeKind::Untracked))
            })
            .cloned()
            .collect();
        if !untracked.is_empty() {
            return Err(GitError::UntrackedDiscard(untracked));
        }
        self.run_with_paths(&["restore", "--worktree"], paths, cancel)
            .await
    }

    /// Rejects names git would parse as options or that are not valid branch
    /// names (`git check-ref-format --branch`, which also expands `@{-1}`).
    async fn validate_branch_name(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if name.is_empty() || name.starts_with('-') {
            return Err(GitError::InvalidRefName(name.to_owned()));
        }
        let out = run(
            self.command().args(["check-ref-format", "--branch", name]),
            cancel,
        )
        .await?;
        if out.code != 0 || String::from_utf8_lossy(&out.stdout).trim() != name {
            return Err(GitError::InvalidRefName(name.to_owned()));
        }
        Ok(())
    }

    /// Fails with `DirtyWorktree` on any tracked change (staged, unstaged or
    /// conflicted). Untracked files alone are not dirty.
    async fn ensure_clean(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        let dirty = self.status(cancel).await?.iter().any(|c| {
            c.conflicted
                || c.staged.is_some()
                || c.unstaged
                    .as_ref()
                    .is_some_and(|k| *k != ChangeKind::Untracked)
        });
        if dirty {
            Err(GitError::DirtyWorktree)
        } else {
            Ok(())
        }
    }

    /// Local branches with upstream tracking counts.
    pub async fn branches(&self, cancel: &CancellationToken) -> Result<Vec<Branch>, GitError> {
        let spec = self.command().args([
            "for-each-ref",
            "refs/heads",
            "--format=%(refname:lstrip=2)%00%(upstream:lstrip=2)%00%(upstream:track,nobracket)%00%(HEAD)",
        ]);
        let out = self.run_ok(spec, "git for-each-ref", cancel).await?;
        // `out.truncated` may be set with complete data; completeness is
        // verified per record below.
        let text = String::from_utf8_lossy(&out.stdout);
        if out.truncated && !out.stdout.ends_with(b"\n") {
            return Err(GitError::Parse("truncated for-each-ref output".to_owned()));
        }
        let mut branches = Vec::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let fields: Vec<&str> = line.split('\0').collect();
            let [name, upstream, track, head] = fields[..] else {
                return Err(GitError::Parse(format!(
                    "incomplete for-each-ref record `{line}`"
                )));
            };
            let (ahead, behind) = parse_track(track)?;
            branches.push(Branch {
                name: name.to_owned(),
                upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
                ahead,
                behind,
                is_head: head == "*",
                gone: track == "gone",
            });
        }
        Ok(branches)
    }

    /// Every local branch, remote-tracking branch and tag (`git for-each-ref`),
    /// with annotated tags peeled to their target. The `refs/remotes/*/HEAD`
    /// symrefs are skipped: they are pointers, not labels. Read-only.
    pub async fn refs(&self, cancel: &CancellationToken) -> Result<Vec<RefEntry>, GitError> {
        let spec = self.command().args([
            "--no-optional-locks",
            "for-each-ref",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
            "--format=%(refname)%00%(objectname)%00%(*objectname)%00%(HEAD)",
        ]);
        let out = self.run_ok(spec, "git for-each-ref", cancel).await?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines: Vec<&str> = text.split('\n').collect();
        // The last element is the empty tail after the final newline, or (when
        // the output was cut off) a partial record that must not be trusted.
        lines.pop();
        let mut refs = Vec::new();
        for line in lines.into_iter().filter(|l| !l.is_empty()) {
            let line = line.trim_end_matches('\r');
            let fields: Vec<&str> = line.split('\0').collect();
            let [name, object, peeled, head] = fields[..] else {
                return Err(GitError::Parse(format!(
                    "incomplete for-each-ref record `{line}`"
                )));
            };
            if name.starts_with("refs/remotes/") && name.ends_with("/HEAD") {
                continue;
            }
            refs.push(RefEntry {
                name: name.to_owned(),
                target: if peeled.is_empty() { object } else { peeled }.to_owned(),
                is_head: head == "*",
            });
        }
        Ok(refs)
    }

    /// Creates `name` at `start` without switching to it. `start` resolves as
    /// a local branch, then a remote-tracking branch, then any other revision
    /// (tag, sha, `HEAD`). Only an exact remote-tracking ref (e.g. `origin/main`) sets
    /// that upstream; expressions like `origin/main~1` create an untracked branch.
    pub async fn create_branch(
        &self,
        name: &str,
        start: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible(
            "create branch",
            self.create_branch_impl(name, start, cancel),
        )
        .await
    }

    async fn create_branch_impl(
        &self,
        name: &str,
        start: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(name, cancel).await?;
        if start.is_empty() || start.starts_with('-') {
            return Err(GitError::InvalidRefName(start.to_owned()));
        }
        // Resolve branches before remote branches before anything else: a
        // plain `rev-parse` prefers tags, which would silently pick the wrong
        // commit when a tag shares the branch's name.
        let mut found = None;
        for (candidate, is_remote) in [
            (format!("refs/heads/{start}"), false),
            (format!("refs/remotes/{start}"), true),
            (start.to_owned(), false),
        ] {
            let out = run(
                self.command()
                    .args(["rev-parse", "--verify", "-q"])
                    .arg(format!("{candidate}^{{commit}}")),
                cancel,
            )
            .await?;
            if out.code == 0 {
                let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                found = Some((sha, is_remote));
                break;
            }
        }
        let Some((sha, is_remote)) = found else {
            return Err(GitError::InvalidRefName(start.to_owned()));
        };
        // Track only an exact remote-tracking ref (not `origin/main~1`), and
        // create the branch with one command from the full ref name so a
        // same-named tag cannot make it ambiguous or leave it half-created.
        let remote_ref = format!("refs/remotes/{start}");
        let exact_remote = is_remote
            && run(
                self.command()
                    .args(["show-ref", "--verify", "-q"])
                    .arg(&remote_ref),
                cancel,
            )
            .await?
            .code
                == 0;
        let spec = if exact_remote {
            self.command()
                .args(["branch", "--track"])
                .arg(name)
                .arg(&remote_ref)
        } else {
            // A sha, so a same-named tag cannot make `git branch` ambiguous.
            self.command().arg("branch").arg(name).arg(sha)
        };
        self.run_ok(spec.timeout(LONG_OPERATION_TIMEOUT), "git branch", cancel)
            .await?;
        Ok(())
    }

    /// Switches branches. Refuses while tracked files have changes. Keeps
    /// `git switch` DWIM: a name that exists only as `origin/<name>` creates
    /// a local tracking branch.
    pub async fn switch(&self, name: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        self.interruptible("switch", async {
            self.validate_branch_name(name, cancel).await?;
            self.ensure_clean(cancel).await?;
            // Checkout runs the LFS smudge filter, which may download gigabytes.
            self.run_ok(
                self.command()
                    .arg("switch")
                    .arg(name)
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git switch",
                cancel,
            )
            .await?;
            Ok(())
        })
        .await
    }

    /// Deletes a fully merged branch (`git branch -d`; never `-D`).
    pub async fn delete_branch(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(name, cancel).await?;
        self.run_ok(
            self.command().args(["branch", "-d"]).arg(name),
            "git branch -d",
            cancel,
        )
        .await?;
        Ok(())
    }

    pub async fn fetch(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        self.run_ok(
            self.command()
                .args(["fetch", "--prune", "origin"])
                .timeout(LONG_OPERATION_TIMEOUT),
            "git fetch",
            cancel,
        )
        .await?;
        Ok(())
    }

    /// Fast-forward-only pull of the current branch.
    /// Updates the index and worktree, so an abort reports `Interrupted`.
    pub async fn pull(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        self.interruptible("pull", async {
            self.run_ok(
                self.command()
                    .args(["pull", "--ff-only"])
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git pull",
                cancel,
            )
            .await?;
            Ok(())
        })
        .await
    }

    /// Pushes `branch` to `origin` with an explicit refspec. Never forces.
    pub async fn push(
        &self,
        branch: &str,
        set_upstream: bool,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(branch, cancel).await?;
        let mut spec = self.command().arg("push");
        if set_upstream {
            spec = spec.arg("-u");
        }
        let spec = spec
            .arg("origin")
            .arg(format!("refs/heads/{branch}:refs/heads/{branch}"))
            .timeout(LONG_OPERATION_TIMEOUT);
        self.run_ok(spec, "git push", cancel).await?;
        Ok(())
    }

    /// Diff of one file: `staged` compares index to HEAD, otherwise worktree
    /// to index. An untracked file (unstaged view only) diffs against
    /// `/dev/null`. Binary files and LFS pointers report both sizes. Output is capped at
    /// 5,000 lines (`truncated`). Read-only: the default timeout applies.
    pub async fn diff_file_with_limit(
        &self,
        path: &RepoPath,
        staged: bool,
        max_lines: Option<usize>,
        cancel: &CancellationToken,
    ) -> Result<FileDiff, GitError> {
        let rel = path.as_str();
        let untracked = !staged && !self.is_in_index(rel, cancel).await?;
        let out = if untracked {
            // `--no-index` exits 1 when the files differ, which is success here.
            let out = run(
                self.command()
                    .args(DIFF_CONFIG)
                    .args([
                        "diff",
                        "--no-index",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-textconv",
                        "-U3",
                    ])
                    .args(DIFF_PREFIXES)
                    .args(["--", "/dev/null", rel]),
                cancel,
            )
            .await?;
            if out.code > 1 {
                return Err(out
                    .ensure_success("git diff --no-index")
                    .unwrap_err()
                    .into());
            }
            out
        } else {
            let mut spec = self
                .command()
                .args(DIFF_CONFIG)
                .args([
                    "--no-optional-locks",
                    "--literal-pathspecs",
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "-U3",
                ])
                .args(DIFF_PREFIXES);
            if staged {
                spec = spec.arg("--cached");
            }
            self.run_ok(spec.args(["--", rel]), "git diff", cancel)
                .await?
        };
        let mut diff = parse_unified(path, &out.stdout, max_lines.unwrap_or(usize::MAX))?;
        if let DiffKind::Binary { is_lfs: false, .. } = diff.kind {
            let old_rev = if staged { "HEAD" } else { "" };
            let old_size = self
                .object_size(&format!("{old_rev}:{rel}"), cancel)
                .await?;
            let new_size = if staged {
                self.object_size(&format!(":{rel}"), cancel).await?
            } else {
                std::fs::metadata(self.root.join(rel))
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
            };
            diff.kind = DiffKind::Binary {
                old_size,
                new_size,
                is_lfs: false,
            };
        }
        Ok(diff)
    }

    pub async fn diff_file(
        &self,
        path: &RepoPath,
        staged: bool,
        cancel: &CancellationToken,
    ) -> Result<FileDiff, GitError> {
        self.diff_file_with_limit(path, staged, Some(DEFAULT_MAX_LINES), cancel)
            .await
    }

    /// `true` if `rel` has an index entry (tracked, or newly staged).
    async fn is_in_index(&self, rel: &str, cancel: &CancellationToken) -> Result<bool, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "--literal-pathspecs"])
                    .args(["ls-files", "--cached", "-z", "--", rel]),
                "git ls-files",
                cancel,
            )
            .await?;
        Ok(!out.stdout.is_empty())
    }

    /// Size in bytes of the blob at `rev:path` (`git cat-file -s`); `None` if
    /// there is no such object.
    pub(crate) async fn object_size(
        &self,
        object: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<u64>, GitError> {
        let out = run(self.command().args(["cat-file", "-s"]).arg(object), cancel).await?;
        if out.code != 0 {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&out.stdout);
        text.trim()
            .parse()
            .map(Some)
            .map_err(|_| GitError::Parse(format!("unexpected cat-file size `{}`", text.trim())))
    }

    /// Working-tree status, including renames and every untracked file.
    pub async fn status(&self, cancel: &CancellationToken) -> Result<Vec<FileChange>, GitError> {
        let spec = self.command().args([
            // Avoids index.lock contention with our own writes and external
            // tools while polling in the background. Not a speed-up: the poll
            // does not refresh stat info; write operations refresh the index.
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--renames",
        ]);
        let out = self.run_ok(spec, "git status", cancel).await?;
        // `out.truncated` may be set merely because a daemon (fsmonitor) holds
        // the pipe open; completeness is verified by the parser instead.
        parse_porcelain_v2_z(&out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_and_plain_versions() {
        assert_eq!(
            parse_git_version("git version 2.53.0.windows.1\n").unwrap(),
            (2, 53)
        );
        assert_eq!(parse_git_version("git version 2.45.0").unwrap(), (2, 45));
        assert!(parse_git_version("hello").is_err());
    }

    #[test]
    fn accepts_minimum_and_newer() {
        check_git_version("git version 2.45.0").unwrap();
        check_git_version("git version 2.53.0.windows.1").unwrap();
        check_git_version("git version 3.0.0").unwrap();
    }

    #[test]
    fn parses_tracking_forms() {
        assert_eq!(parse_track("").unwrap(), (0, 0));
        assert_eq!(parse_track("gone").unwrap(), (0, 0));
        assert_eq!(parse_track("ahead 2").unwrap(), (2, 0));
        assert_eq!(parse_track("behind 3").unwrap(), (0, 3));
        assert_eq!(parse_track("ahead 2, behind 3").unwrap(), (2, 3));
        assert!(parse_track("sideways 1").is_err());
    }

    #[test]
    fn index_lock_probe_sees_a_planted_lock() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!index_lock_exists(dir.path()));
        std::fs::write(dir.path().join("index.lock"), b"").unwrap();
        assert!(index_lock_exists(dir.path()));
    }

    #[test]
    fn rejects_too_old() {
        match check_git_version("git version 2.44.0") {
            Err(GitError::GitTooOld { found, required }) => {
                assert_eq!(found, "2.44.0");
                assert_eq!(required, "2.45");
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
