//! `GitCli`: a validated handle on one repository's top-level directory.

use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::Duration,
};

use barrage_core::{ChangeKind, FileChange, PathError, RepoPath};
use barrage_process::{CommandSpec, OnProgress, Output, ProcessError, run};
use tokio_util::sync::CancellationToken;

use crate::{
    AffectedFile, FileState, GitError, GitErrorKind, OpenWork,
    diff::{DEFAULT_MAX_LINES, DIFF_CONFIG, DIFF_PREFIXES, DiffKind, FileDiff, parse_unified},
    kind::{is_too_long, left_ref_lock},
    porcelain::{Status, parse_status},
    restaged::Entries,
    selection::{Selection, renamed_from},
    update::{Update, blocked_files, left_by_earlier, name_files},
};

const REQUIRED_GIT: &str = "2.45";
const MIN_VERSION: (u32, u32) = (2, 45);

/// Whether a folder with something in it stands where the deleted file was, or
/// a file where one of its folders was.
fn place_is_taken(root: &Path, path: &RepoPath) -> bool {
    let full = root.join(path.as_str());
    if std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_dir()) {
        // One that cannot be read may hold something.
        return std::fs::read_dir(&full).map_or(true, |mut inside| inside.next().is_some());
    }
    full.ancestors()
        .skip(1)
        .take_while(|folder| *folder != root)
        .any(|folder| std::fs::metadata(folder).is_ok_and(|m| !m.is_dir()))
}

/// For questions to git or the server that are slow only in a very large
/// repository. They move no file contents.
const READ_LIMIT: Duration = Duration::from_secs(15 * 60);

/// For everything that moves file contents: fetch, pull and push, and what
/// writes the index or the files. `git switch`/`git restore` run the git-lfs
/// smudge filter (which may download gigabytes), `git add` the clean filter,
/// and a commit runs hooks. No clock can tell slow from stuck, so this only
/// ends what nobody waits for any more. Silence on HTTP(S), over ssh and in
/// git-lfs has limits of its own, and the person has `Cancel`.
const WORK_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// Seconds without a single byte after which an HTTP(S) transfer is given up.
/// A server at work keeps talking (git servers send a sign of life every few
/// seconds). After a push it may check the received files in silence.
pub(crate) const QUIET_FETCH: u32 = 60;
pub(crate) const QUIET_PUSH: u32 = 300;

/// `true` if `<git_dir>/index.lock` exists (git left it behind after being
/// killed, and will refuse index writes until it is removed).
fn index_lock_exists(git_dir: &Path) -> bool {
    git_dir.join("index.lock").exists()
}

fn bad_path(e: PathError) -> GitError {
    GitError::Parse(format!("unusable path: {e}"))
}

const POINTER_VERSION: &[u8] = b"version https://git-lfs.github.com/spec/";
/// Two pointers and the marks, with room for long branch names.
const LARGEST_BROKEN_POINTER: u64 = 8 * 1024;

/// Whether `text` is LFS pointers that git merged as text: with the marks of
/// the conflict in it, or with both versions after somebody removed the marks.
fn is_broken_pointer(text: &[u8]) -> bool {
    let lines = |start: &[u8]| {
        text.split(|b| *b == b'\n')
            .filter(|line| line.starts_with(start))
            .count()
    };
    let marked = lines(POINTER_VERSION) > 0 && lines(b"<<<<<<< ") > 0;
    marked || (text.starts_with(POINTER_VERSION) && (lines(b"oid ") != 1 || lines(b"size ") != 1))
}

fn holds_broken_pointer(path: &std::path::Path) -> bool {
    let is_small = std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.len() <= LARGEST_BROKEN_POINTER);
    is_small && std::fs::read(path).is_ok_and(|text| is_broken_pointer(&text))
}

/// The size of the asset that a whole pointer stands for.
pub(crate) fn size_in_pointer(text: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(text).ok()?;
    text.as_bytes()
        .starts_with(POINTER_VERSION)
        .then(|| text.lines().find_map(|l| l.strip_prefix("size ")))??
        .parse()
        .ok()
}

/// Fails if one of `changes` is in conflict.
pub(crate) fn refuse_conflicts<'a>(
    changes: impl Iterator<Item = &'a FileChange>,
    why: &str,
) -> Result<(), GitError> {
    let conflicts: Vec<&str> = changes
        .filter(|c| c.conflicted)
        .map(|c| c.path.as_str())
        .collect();
    if conflicts.is_empty() {
        return Ok(());
    }
    Err(GitError::about(
        GitErrorKind::Conflicts,
        format!("{why}: {}", name_files(&conflicts)),
        conflicts.into_iter().map(AffectedFile::named).collect(),
    ))
}

pub(crate) fn nul_separated(paths: &[RepoPath]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        out.extend_from_slice(path.as_str().as_bytes());
        out.push(0);
    }
    out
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
    /// See [`READ_LIMIT`].
    pub(crate) read_limit: Duration,
    /// See [`WORK_LIMIT`].
    pub(crate) work_limit: Duration,
    /// Before a switch or pull, not only by its failure.
    pub(crate) finds_open_files: bool,
    on_progress: Option<OnProgress>,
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
    async fn checked_git(path: &Path, cancel: &CancellationToken) -> Result<PathBuf, GitError> {
        let git = PathBuf::from("git");

        let version = run(CommandSpec::new(&git, path).arg("--version"), cancel)
            .await?
            .ensure_success("git --version")?;
        check_git_version(&String::from_utf8_lossy(&version.stdout))?;
        Ok(git)
    }

    /// A handle for the few commands that need no repository, run in `folder`.
    pub(crate) async fn outside(
        folder: &Path,
        cancel: &CancellationToken,
    ) -> Result<GitCli, GitError> {
        let git = Self::checked_git(folder, cancel).await?;
        Ok(Self::of(git, [folder, folder, folder].map(Path::to_owned)))
    }

    fn of(git: PathBuf, [root, git_dir, common_dir]: [PathBuf; 3]) -> GitCli {
        GitCli {
            root,
            git_dir,
            common_dir,
            git,
            env: Vec::new(),
            read_limit: READ_LIMIT,
            work_limit: WORK_LIMIT,
            finds_open_files: true,
            on_progress: None,
        }
    }

    /// Opens the repository containing `path`. Checks the git version, then
    /// resolves the top-level directory.
    pub async fn open(path: &Path, cancel: &CancellationToken) -> Result<GitCli, GitError> {
        let git = Self::checked_git(path, cancel).await?;
        let top = run(
            CommandSpec::new(&git, path).args([
                "rev-parse",
                "--show-toplevel",
                "--absolute-git-dir",
                "--path-format=absolute",
                "--git-common-dir",
                "--show-object-format",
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
        // An id has 40 digits everywhere in Barrage.
        if let Some(format) = lines.next().filter(|f| *f != "sha1") {
            return Err(GitError::specific(
                GitErrorKind::UnsupportedRepository,
                format!(
                    "`{}` uses {format} object ids; Barrage works with SHA-1 repositories only",
                    path.display()
                ),
            ));
        }
        // git prints forward slashes on Windows; rebuild with native separators.
        let root: PathBuf = Path::new(top_line).components().collect();
        let git_dir: PathBuf = Path::new(dir_line).components().collect();
        let common_dir: PathBuf = Path::new(common_line).components().collect();
        Ok(Self::of(git, [root, git_dir, common_dir]))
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

    /// Reports how far the commands of this handle are that move files or
    /// talk to the server.
    #[must_use]
    pub fn with_progress(mut self, on_progress: OnProgress) -> Self {
        self.on_progress = Some(on_progress);
        self
    }

    /// The flag that makes git say how far it is, when somebody listens.
    pub(crate) fn progress_flag(&self) -> Option<&'static str> {
        self.on_progress.as_ref().map(|_| "--progress")
    }

    /// Other limits than the real ones, which no test can wait for.
    #[doc(hidden)]
    #[must_use]
    pub fn with_limits(mut self, read: Duration, work: Duration) -> Self {
        self.read_limit = read;
        self.work_limit = work;
        self
    }

    /// As when a program opens a file only after Barrage looked: git finds it
    /// half way then.
    #[doc(hidden)]
    #[must_use]
    pub fn without_look_at_open_files(mut self) -> Self {
        self.finds_open_files = false;
        self
    }

    pub(crate) fn has_env(&self, key: &str) -> bool {
        self.env.iter().any(|(k, _)| k == key)
    }

    /// A command that writes the index, the checked-out files or refs. It
    /// ends with this process: the operation locks do as well, and git must
    /// not go on without them. Killed git can leave an `index.lock`, which
    /// stops the next write and is reported; that is safer than a commit made
    /// later from an index that others have changed meanwhile.
    pub(crate) fn writing_command(&self) -> CommandSpec {
        let spec = self.command().stop_with_parent();
        match &self.on_progress {
            // Git LFS says nothing about it to a pipe otherwise.
            Some(on_progress) => spec
                .env("GIT_LFS_FORCE_PROGRESS", "1")
                .on_progress(on_progress.clone()),
            None => spec,
        }
    }

    /// Starts git's file-watching daemon if the repository uses it. A
    /// [`Self::writing_command`] would start it as well, and end it with
    /// itself. Not needed after a `git status`, which starts it too. Only speed
    /// depends on it, so a failure does not matter; git says so when it is
    /// already running.
    pub(crate) async fn start_file_watcher(
        &self,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let wanted = run(
            self.command()
                .args(["config", "--type=bool", "--get", "core.fsmonitor"]),
            cancel,
        )
        .await?;
        if wanted.stdout.starts_with(b"true") {
            run(self.command().args(["fsmonitor--daemon", "start"]), cancel).await?;
        }
        Ok(())
    }

    /// A command that talks to the remote. HTTP(S) transfers end after `quiet`
    /// seconds without progress, unless the person's own configuration sets a
    /// limit. This does not cover SSH (see `ssh_command`), nor LFS files: git-lfs has a limit of
    /// its own (`lfs.activitytimeout`).
    pub(crate) async fn network_command(
        &self,
        quiet: u32,
        cancel: &CancellationToken,
    ) -> Result<CommandSpec, GitError> {
        let own = run(
            self.command().args([
                "config",
                "--get-regexp",
                r"^(http\..*lowspeed(limit|time)|remote\.origin\.(push)?url)$",
            ]),
            cancel,
        )
        .await?;
        let own = String::from_utf8_lossy(&own.stdout);
        let (urls, limits): (Vec<&str>, Vec<&str>) =
            own.lines().partition(|l| l.starts_with("remote."));
        // git may show the address in what it says.
        for (_, url) in urls.iter().filter_map(|l| l.split_once(' ')) {
            barrage_process::mask_address(url);
        }
        let spec = self.writing_command();
        if !limits.is_empty() {
            return Ok(spec);
        }
        Ok(spec
            .args(["-c", "http.lowSpeedLimit=1", "-c"])
            .arg(format!("http.lowSpeedTime={quiet}")))
    }

    pub(crate) async fn run_ok(
        &self,
        spec: CommandSpec,
        what: &str,
        cancel: &CancellationToken,
    ) -> Result<Output, GitError> {
        let failed = match run(spec, cancel).await?.ensure_success(what) {
            Ok(out) => return Ok(out),
            Err(e) => e,
        };
        if let ProcessError::Failed { stderr, .. } = &failed
            && let Some(file) = left_ref_lock(stderr, &self.common_dir)
        {
            return Err(GitError::specific(
                GitErrorKind::RefLocked,
                format!(
                    "git can't change its branches and tags while the file `{file}` is there. If no other Git program is running, one that was stopped left it: delete that file, then try again."
                ),
            ));
        }
        Err(failed.into())
    }

    /// Runs an index- or worktree-writing operation. A timeout, a
    /// cancellation or the end of the supervisor anywhere inside it becomes [`GitError::Interrupted`],
    /// reporting whether git left `index.lock` behind (killed git never
    /// removes it, and every later index write then fails).
    pub(crate) async fn interruptible<T>(
        &self,
        operation: &'static str,
        work: impl Future<Output = Result<T, GitError>>,
    ) -> Result<T, GitError> {
        match work.await {
            Err(GitError::Process(
                source @ (ProcessError::Timeout { .. }
                | ProcessError::Cancelled
                | ProcessError::Unwatched),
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
    pub(crate) async fn run_with_paths(
        &self,
        subcommand: &[&str],
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let stdin = nul_separated(paths);
        // No `--` on argv: the paths are not on argv at all. They arrive on
        // stdin, where a leading dash cannot be mistaken for an option.
        // `--literal-pathspecs` stops names like `[a].txt` from acting as globs.
        let spec = self
            .writing_command()
            .arg("--literal-pathspecs")
            .args(subcommand)
            .args(["--pathspec-from-file=-", "--pathspec-file-nul"])
            .stdin(stdin)
            // Every caller writes the index or worktree and may run LFS filters.
            .timeout(self.work_limit);
        let what = format!("git {}", subcommand[0]);
        // Only `add` runs the clean filter, and it is safe to run again.
        if subcommand[0] == "add" {
            run_filtering(spec, cancel).await?.ensure_success(&what)?;
        } else {
            self.run_ok(spec, &what, cancel).await?;
        }
        Ok(())
    }

    /// Stages the given files and folders (including deletions). Returns the
    /// changed files that this staged. Staging a conflicted file declares it
    /// resolved, so a folder is refused while it holds one that is not named
    /// itself.
    pub async fn stage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<Vec<RepoPath>, GitError> {
        Ok(self.stage_again(paths, cancel).await?.0)
    }

    /// Also returns the index entries, from before, of files that were staged
    /// and changed again: staging them replaces a version of its own.
    pub(crate) async fn stage_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(Vec<RepoPath>, Entries), GitError> {
        if paths.is_empty() {
            return Ok((Vec::new(), Entries::new()));
        }
        if let Some(path) = paths
            .iter()
            .find(|p| p.key().split('/').any(|part| part == ".git"))
        {
            // git skips these without a word.
            return Err(GitError::InvalidInput(format!(
                "`{path}` belongs to git itself and is never staged"
            )));
        }
        let Status { changes, nested } = self.read_status(cancel).await?;
        let selection = Selection::new(paths);
        // Also a path below one: git looks for it in the wrong repository.
        let inside = Selection::new(&nested);
        let nested: Vec<&str> = nested
            .iter()
            .filter(|p| selection.covers(p))
            .chain(paths.iter().filter(|p| inside.covers(p)))
            .map(RepoPath::as_str)
            .collect();
        if !nested.is_empty() {
            return Err(GitError::about(
                GitErrorKind::NestedRepository,
                format!(
                    "{} is, or lies in, a Git repository of its own: staging it would record a link to a commit, without its files",
                    name_files(&nested)
                ),
                nested.into_iter().map(AffectedFile::named).collect(),
            ));
        }
        refuse_conflicts(
            changes
                .iter()
                .filter(|c| !selection.names(&c.path) && selection.covers(&c.path)),
            "a named folder holds files with conflicts",
        )?;
        self.refuse_broken_pointers(
            changes
                .iter()
                .filter(|c| selection.covers(&c.path) && (c.unstaged.is_some() || c.conflicted)),
            "`git checkout --ours -- <file>` or `git checkout --theirs -- <file>`",
        )
        .await?;
        self.refuse_without_lfs(
            changes
                .iter()
                .filter(|c| selection.covers(&c.path) && (c.unstaged.is_some() || c.conflicted)),
            cancel,
        )
        .await?;
        self.settle(&changes, cancel).await?;
        let twice: Vec<RepoPath> = changes
            .iter()
            .filter(|c| c.staged.is_some() && c.unstaged.is_some() && c.index_oid.is_some())
            .filter(|c| selection.covers(&c.path))
            .map(|c| c.path.clone())
            .collect();
        let before = self.index_entries(&twice, cancel).await?;
        let named = selection.spelled_as(changes.iter().map(|c| &c.path));
        self.run_with_paths(&["add"], &named.map_err(bad_path)?, cancel)
            .await?;
        // git skips some changes without a word, such as edits inside a
        // submodule. Only what is no longer as before was staged.
        let after = self.status(cancel).await?;
        let after: HashMap<&str, &FileChange> =
            after.iter().map(|c| (c.path.as_str(), c)).collect();
        let is_staged = |before: &FileChange| {
            after.get(before.path.as_str()).is_none_or(|now| {
                !now.conflicted && (now.unstaged.is_none() || now.index_oid != before.index_oid)
            })
        };
        let staged = selection
            .pick(&changes, |c| c.unstaged.is_some() || c.conflicted)
            .into_iter()
            .filter(|c| is_staged(c))
            .map(|c| c.path.clone())
            .collect();
        Ok((staged, before))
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

    /// Takes the given files and folders out of the index, leaving the working
    /// tree alone. Returns the files whose staged change this took back: also
    /// the other side of a rename, which would else stay staged as a deletion.
    pub async fn unstage(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<Vec<RepoPath>, GitError> {
        let (files, _) = self
            .interruptible("unstage", self.unstage_impl(paths, cancel))
            .await?;
        Ok(files)
    }

    /// Returns also the staged versions that the folder does not hold.
    pub(crate) async fn unstage_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(Vec<RepoPath>, Entries), GitError> {
        if paths.is_empty() {
            return Ok((Vec::new(), Entries::new()));
        }
        let changes = self.status(cancel).await?;
        let selection = Selection::new(paths);
        // git would drop the marks of the conflict, and then commit the file
        // with whatever is in it.
        refuse_conflicts(
            changes.iter().filter(|c| selection.covers(&c.path)),
            "unstaging would end a conflict without resolving it",
        )?;
        let staged: Vec<&FileChange> = changes
            .iter()
            .filter(|c| c.staged.is_some())
            .filter(|c| {
                selection.covers(&c.path) || renamed_from(c).is_some_and(|f| selection.covers(f))
            })
            .collect();
        // Both sides of every rename. They may differ only in case, so they
        // are told apart by their exact text: `RepoPath` would call them equal.
        let files: Vec<RepoPath> = staged
            .iter()
            .flat_map(|c| renamed_from(c).into_iter().chain([&c.path]))
            .cloned()
            .collect();
        let mut named = selection.spelled_as(&files).map_err(bad_path)?;
        named.extend(files.iter().filter(|p| !selection.covers(p)).cloned());
        let paths = named.as_slice();
        let changed_again: Vec<RepoPath> = staged
            .iter()
            .filter(|c| c.unstaged.is_some())
            .map(|c| c.path.clone())
            .collect();
        let before = self.index_entries(&changed_again, cancel).await?;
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
                    .await?;
            }
            1 if self.head_is_unborn(cancel).await? => {
                // `-f` is for files edited after staging. With `--cached` it
                // still never touches the file itself.
                self.run_with_paths(&["rm", "--cached", "-r", "-f", "-q"], paths, cancel)
                    .await?;
            }
            // Exit 1 with an existing branch ref (broken ref) or any other
            // code: never guess, an `rm --cached` would corrupt the index.
            code => {
                return Err(GitError::BrokenHead(format!(
                    "HEAD does not resolve to a commit (git rev-parse exited {code}){}",
                    if head.stderr.trim().is_empty() {
                        String::new()
                    } else {
                        format!(": {}", head.stderr.trim())
                    }
                )));
            }
        }
        Ok((files, before))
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

    /// Fails if one of `changes` is an LFS file that holds the text of a
    /// conflict. `way_out` names the commands that take one of the versions.
    async fn refuse_broken_pointers<'a>(
        &self,
        changes: impl Iterator<Item = &'a FileChange>,
        way_out: &str,
    ) -> Result<(), GitError> {
        let mut paths: Vec<String> = changes.map(|c| c.path.as_str().to_owned()).collect();
        let root = self.root.clone();
        let broken = tokio::task::spawn_blocking(move || {
            paths.retain(|path| holds_broken_pointer(&root.join(path)));
            paths
        })
        .await
        .map_err(|e| GitError::Parse(format!("reading the changed files failed: {e}")))?;
        Self::refuse_broken(&broken, way_out)
    }

    fn refuse_broken(broken: &[String], way_out: &str) -> Result<(), GitError> {
        if broken.is_empty() {
            return Ok(());
        }
        let names: Vec<&str> = broken.iter().map(String::as_str).collect();
        Err(GitError::about(
            GitErrorKind::Conflicts,
            format!(
                "{} holds the text of a conflict, not the asset. Take one of the two versions first, with {way_out}",
                name_files(&names)
            ),
            names.into_iter().map(AffectedFile::named).collect(),
        ))
    }

    /// Like [`Self::refuse_broken_pointers`] for what is staged, whatever the
    /// disk holds.
    async fn refuse_staged_broken_pointers(
        &self,
        changes: impl Iterator<Item = &FileChange>,
        way_out: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let mut broken = Vec::new();
        for change in changes {
            let staged = format!(":0:{}", change.path.as_str());
            // None: the change is that the file goes away.
            let size = self.object_size(&staged, cancel).await?;
            if size.is_none_or(|size| size > LARGEST_BROKEN_POINTER) {
                continue;
            }
            let read = |how: &'static str| self.command().args(["cat-file", how]).arg(&staged);
            let text = self
                .run_ok(read("-p"), "git cat-file", cancel)
                .await?
                .stdout;
            let mut is_broken = is_broken_pointer(&text);
            if size_in_pointer(&text).is_some_and(|size| size <= LARGEST_BROKEN_POINTER) {
                // git-lfs may have taken the text of the conflict for the asset.
                // An asset that is not here can't be looked at, and is no reason
                // to refuse.
                let asset = run(read("--filters"), cancel).await?;
                is_broken |= asset.code == 0 && is_broken_pointer(&asset.stdout);
            }
            if is_broken {
                broken.push(change.path.as_str().to_owned());
            }
        }
        Self::refuse_broken(&broken, way_out)
    }

    async fn commit_impl(
        &self,
        message: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        if message.trim().is_empty() {
            return Err(GitError::InvalidInput("commit message is empty".to_owned()));
        }
        // Another program may have staged it: git sees no conflict any more.
        let changes = self.read_status(cancel).await?.changes;
        let way_out = "`git checkout HEAD -- <file>` for yours or, in a merge, `git checkout MERGE_HEAD -- <file>` for the other";
        let staged = || changes.iter().filter(|c| c.staged.is_some());
        self.refuse_broken_pointers(staged(), way_out).await?;
        // The disk tells nothing about a file that changed after it was staged.
        self.refuse_staged_broken_pointers(
            staged().filter(|c| c.unstaged.is_some()),
            way_out,
            cancel,
        )
        .await?;
        self.start_file_watcher(cancel).await?;
        let spec = self
            .writing_command()
            .args(["commit", "-F", "-"])
            .stdin(message.as_bytes().to_vec())
            // Hooks and LFS clean filters can take a long time.
            .timeout(self.work_limit);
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
        // What was committed is no leftover any more. The commit exists:
        // nothing here may report a failure.
        if self.may_be_unfinished()
            && let Ok(changes) = self.status(cancel).await
        {
            let _ = self.settle(&changes, cancel).await;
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

    /// Whether something new stands where a deleted file was: a discard of
    /// that file is refused.
    pub fn place_is_taken(&self, path: &RepoPath) -> bool {
        place_is_taken(&self.root, path)
    }

    async fn discard_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.check_discard(paths, cancel).await?;
        self.restore_files(paths, cancel).await
    }

    /// Refuses a discard that would delete something, and changes nothing.
    pub(crate) async fn check_discard(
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
        // A folder would stand for everything in it, also what is not named.
        if let Some(folder) = paths.iter().find(|p| {
            let inside = format!("{}/", p.as_str());
            !status.iter().any(|c| c.path == **p)
                && status.iter().any(|c| c.path.as_str().starts_with(&inside))
        }) {
            return Err(GitError::InvalidInput(format!(
                "`{}` is a folder: name its files",
                folder.as_str()
            )));
        }
        // git would delete what is there now, new files and all.
        let taken: Vec<&str> = paths
            .iter()
            .filter(|p| {
                status
                    .iter()
                    .any(|c| c.path == **p && c.unstaged == Some(ChangeKind::Deleted))
                    && self.place_is_taken(p)
            })
            .map(|p| p.as_str())
            .collect();
        if !taken.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::WouldOverwrite,
                format!(
                    "something new is in the place of {}, move it away first",
                    name_files(&taken)
                ),
            ));
        }
        Ok(())
    }

    /// The second half of a discard, after [`Self::check_discard`].
    pub(crate) async fn restore_files(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        self.run_with_paths(&["restore", "--worktree"], paths, cancel)
            .await
            .map_err(|error| match &error {
                GitError::Process(ProcessError::Failed { stderr, .. })
                    if !is_too_long(stderr) && !blocked_files(stderr).is_empty() =>
                {
                    GitError::specific(
                        GitErrorKind::FilesInUse,
                        format!(
                            "git could not restore {}, probably open in another program",
                            name_files(&blocked_files(stderr))
                        ),
                    )
                }
                _ => error,
            })?;
        if !self.load_record().is_empty() {
            let changes = self.status(cancel).await?;
            self.settle(&changes, cancel).await?;
        }
        Ok(())
    }

    /// Rejects names git would parse as options or that are not valid branch
    /// names (`git check-ref-format --branch`, which also expands `@{-1}`).
    pub(crate) async fn validate_branch_name(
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

    /// The status, if no tracked file has a change (staged, unstaged or
    /// conflicted); untracked files alone are not dirty. Otherwise
    /// `DirtyWorktree`, or `PartlyUpdated` if a switch or pull that did not
    /// finish left some of the changes, or may have.
    async fn require_clean(&self, cancel: &CancellationToken) -> Result<Vec<FileChange>, GitError> {
        let changes = self.status(cancel).await?;
        let (record, files) = self.settle(&changes, cancel).await?;
        let mut files = files.unwrap_or_default();
        let dirty: Vec<&FileChange> = changes
            .iter()
            .filter(|c| {
                c.conflicted
                    || c.staged.is_some()
                    || c.unstaged
                        .as_ref()
                        .is_some_and(|k| *k != ChangeKind::Untracked)
            })
            .collect();
        if dirty.is_empty() {
            return Ok(changes);
        }
        let is_dirty = |f: &AffectedFile| dirty.iter().any(|c| c.path.as_str() == f.path);
        if !files.iter().any(is_dirty) {
            return Err(GitError::DirtyWorktree);
        }
        for change in &dirty {
            if !files.iter().any(|f| f.path == change.path.as_str()) {
                files.push(AffectedFile {
                    path: change.path.as_str().to_owned(),
                    state: FileState::Unknown,
                    is_new: change.head_oid.is_none(),
                    staged: change.staged.is_some(),
                });
            }
        }
        Err(left_by_earlier(&record.operation, files))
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
        let names = self.ref_names(cancel).await?;
        // An exact match is left to git, which says that the branch exists.
        if !names.local(name)? {
            self.require_own_folder(&names, name, cancel).await?;
            names.on_origin(name)?;
        }
        // A branch of origin becomes the upstream, so its name has to be the
        // server's. This disk may show another spelling of it.
        let upstream = start.strip_prefix("origin/").filter(|b| {
            !names.heads().any(|h| h == start) && !b.contains(['~', '^', ':']) && !b.contains("@{")
        });
        let on_origin = match upstream {
            Some(branch) => self.is_on_origin(&names, branch, cancel).await?,
            None => false,
        };
        // Resolve branches before remote branches before anything else: a
        // plain `rev-parse` prefers tags, which would silently pick the wrong
        // commit when a tag shares the branch's name.
        let (revision, remote_ref) = if on_origin {
            let full = format!("refs/remotes/{start}");
            (full.clone(), Some(full))
        } else {
            names.start_point(start)?
        };
        let out = run(
            self.command()
                .args(["rev-parse", "--verify", "-q"])
                .arg(format!("{revision}^{{commit}}")),
            cancel,
        )
        .await?;
        if out.code != 0 {
            return Err(GitError::InvalidRefName(start.to_owned()));
        }
        // Track only an exact remote-tracking ref (not `origin/main~1`), and
        // create the branch with one command from the full ref name so a
        // same-named tag cannot make it ambiguous or leave it half-created.
        let spec = if let Some(remote_ref) = remote_ref {
            self.writing_command()
                .args(["branch", "--track"])
                .arg(name)
                .arg(remote_ref)
        } else {
            // A sha, so a same-named tag cannot make `git branch` ambiguous.
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            self.writing_command().arg("branch").arg(name).arg(sha)
        };
        self.run_ok(spec.timeout(self.read_limit), "git branch", cancel)
            .await?;
        Ok(())
    }

    /// Switches branches. Refuses while tracked files have changes. Keeps
    /// `git switch` DWIM: a name that exists only as `origin/<name>` creates
    /// a local tracking branch.
    pub async fn switch(&self, name: &str, cancel: &CancellationToken) -> Result<(), GitError> {
        self.switch_with(name, OpenWork::Refuse, cancel).await
    }

    /// [`Self::switch`], also with changes to tracked files.
    pub async fn switch_with(
        &self,
        name: &str,
        open: OpenWork,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible("switch", async {
            self.validate_branch_name(name, cancel).await?;
            let names = self.ref_names(cancel).await?;
            let is_local = names.local(name)?;
            if is_local {
                self.require_own_file(&names, name, cancel).await?;
                self.require_not_checked_out(name, true, cancel).await?;
            } else {
                self.require_own_folder(&names, name, cancel).await?;
            }
            let mut before = match open {
                OpenWork::Refuse => self.require_clean(cancel).await?,
                OpenWork::Bring | OpenWork::Aside => self.ready_for_update(cancel).await?,
            };
            self.require_referenced_head(cancel).await?;
            let local = format!("refs/heads/{name}");
            let tracked = format!("refs/remotes/origin/{name}");
            let mut spec = self
                .writing_command()
                .args(["switch", "--no-overwrite-ignore"])
                .args(self.progress_flag());
            let to = if is_local {
                spec = spec.arg(name);
                self.commit_of(&local, cancel).await?
            } else if self.is_on_origin(&names, name, cancel).await?
                && let Some(to) = self.commit_of(&tracked, cancel).await?
            {
                // The upstream gets the server's spelling of the name.
                spec = spec.args(["--create", name, "--track", &tracked]);
                Some(to)
            } else {
                // git creates it if another remote has it.
                spec = spec.arg(name);
                match names.tracking(name) {
                    Some(tracking) => self.commit_of(&tracking, cancel).await?,
                    None => None,
                }
            };
            if let (OpenWork::Aside, Some(to)) = (open, &to) {
                // Before the work is put aside: that replaces files too.
                let from = self.head_or_empty(cancel).await?;
                self.fetch_large_files(to, cancel).await?;
                self.refuse_open_files(&from, to, &[], cancel).await?;
            }
            let aside = match open {
                OpenWork::Aside => self.set_aside(&before, cancel).await?,
                OpenWork::Refuse | OpenWork::Bring => None,
            };
            if aside.is_some() {
                before = self.status(cancel).await?;
            }
            let update = Update {
                operation: "switch",
                branch: name,
                to: to.as_deref(),
                before: &before,
            };
            // Checkout runs the LFS smudge filter, which may download gigabytes.
            let result = self
                .update_files(&update, spec.timeout(self.work_limit), cancel)
                .await;
            // Half way, the files belong to two branches: the work waits then.
            if let (Err(e), Some(aside)) = (&result, &aside)
                && !matches!(
                    e.kind(),
                    GitErrorKind::PartlyUpdated
                        | GitErrorKind::FilesInUse
                        | GitErrorKind::Cancelled
                        | GitErrorKind::Timeout
                )
            {
                self.put_back(aside).await;
            }
            result
        })
        .await
    }

    /// `true` if HEAD names a commit instead of a branch.
    pub async fn is_detached(&self, cancel: &CancellationToken) -> Result<bool, GitError> {
        let out = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        match out.code {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(GitError::BrokenHead(out.stderr.trim().to_owned())),
        }
    }

    /// Fails if HEAD is detached at a commit that no branch or tag contains:
    /// nothing would lead back to it. A stash does not count, it is dropped.
    async fn require_referenced_head(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        if !self.is_detached(cancel).await? {
            return Ok(());
        }
        let holders = self
            .run_ok(
                self.command()
                    .args(["for-each-ref", "--contains", "HEAD", "--count=1"])
                    .args(["--format=%(refname)", "refs/heads", "refs/remotes"])
                    .arg("refs/tags")
                    .timeout(self.read_limit),
                "git for-each-ref",
                cancel,
            )
            .await?;
        if !holders.stdout.is_empty() {
            return Ok(());
        }
        let head = self
            .run_ok(
                self.command().args(["rev-parse", "HEAD"]),
                "git rev-parse HEAD",
                cancel,
            )
            .await?;
        Err(GitError::specific(
            GitErrorKind::UnreferencedCommits,
            format!(
                "no branch or tag holds the commits up to {}: switching away would lose them",
                String::from_utf8_lossy(&head.stdout).trim()
            ),
        ))
    }

    /// Deletes a fully merged branch (`git branch -d`; never `-D`). It can be
    /// brought back with [`Self::get_commit_back`].
    pub async fn delete_branch(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(name, cancel).await?;
        let names = self.ref_names(cancel).await?;
        if names.local(name)? {
            self.require_own_file(&names, name, cancel).await?;
            self.require_not_checked_out(name, false, cancel).await?;
        }
        let full = format!("refs/heads/{name}");
        let kept = match self.commit_of(&full, cancel).await? {
            Some(tip) => {
                let gone = crate::get_back::Gone::Branch(name);
                Some((self.remember(gone, &tip, cancel).await?, tip))
            }
            None => None,
        };
        let deleted = self
            .run_ok(
                self.writing_command().args(["branch", "-d"]).arg(name),
                "git branch -d",
                cancel,
            )
            .await;
        if let (Err(_), Some((kept, tip))) = (&deleted, &kept) {
            self.forget_if_still_there(kept, &full, tip).await;
        }
        deleted.map(|_| ())
    }

    pub async fn fetch(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        self.run_ok(
            self.network_command(QUIET_FETCH, cancel)
                .await?
                .arg("fetch")
                .args(self.progress_flag())
                .args(["--prune", "origin"])
                .timeout(self.work_limit),
            "git fetch",
            cancel,
        )
        .await?;
        Ok(())
    }

    /// Fast-forward-only pull of the current branch. Files that git could not
    /// replace, or that would be lost, are an error.
    /// Updates the index and worktree, so an abort reports `Interrupted`.
    pub async fn pull(&self, cancel: &CancellationToken) -> Result<(), GitError> {
        self.interruptible("pull", self.pull_impl(cancel)).await
    }

    /// Whether the upstream of `branch` is the branch of the same name on
    /// origin, letter for letter.
    pub(crate) async fn tracks_its_own_name(
        &self,
        branch: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["for-each-ref", "--format=%(upstream)"])
                    .arg(format!("refs/heads/{branch}")),
                "git for-each-ref",
                cancel,
            )
            .await?;
        let upstream = String::from_utf8_lossy(&out.stdout);
        Ok(upstream.trim() == format!("refs/remotes/origin/{branch}"))
    }

    /// Pushes `branch` to `origin` with an explicit refspec. Never forces.
    pub async fn push(
        &self,
        branch: &str,
        set_upstream: bool,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.validate_branch_name(branch, cancel).await?;
        let names = self.ref_names(cancel).await?;
        // A branch that tracks itself has its name on the server already,
        // unless this disk ignores case and shows it in a wrong spelling.
        if names.local(branch)?
            && (self.ignores_case(cancel).await?
                || !self.tracks_its_own_name(branch, cancel).await?)
        {
            self.require_own_name_on_server(branch, cancel).await?;
        }
        // Without the branch, git says so below.
        if names.local(branch)? {
            self.send_large_files(branch, cancel).await?;
        }
        let mut spec = self
            .network_command(QUIET_PUSH, cancel)
            .await?
            .arg("push")
            .args(self.progress_flag());
        if set_upstream {
            spec = spec.arg("-u");
        }
        let spec = spec
            .arg("origin")
            .arg(format!("refs/heads/{branch}:refs/heads/{branch}"))
            .timeout(self.work_limit);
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
        self.diff_file_with(path, staged, max_lines, false, cancel)
            .await
    }

    /// [`Self::diff_file_with_limit`], where `ignore_spaces` leaves out lines
    /// that differ only in spaces. Such a diff is to read: it is no patch.
    pub async fn diff_file_with(
        &self,
        path: &RepoPath,
        staged: bool,
        max_lines: Option<usize>,
        ignore_spaces: bool,
        cancel: &CancellationToken,
    ) -> Result<FileDiff, GitError> {
        let raw = self.raw_diff(path, staged, ignore_spaces, cancel).await?;
        let rel = path.as_str();
        let mut diff = parse_unified(path, &raw, max_lines.unwrap_or(usize::MAX))?;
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

    /// What git prints for [`Self::diff_file`].
    pub(crate) async fn raw_diff(
        &self,
        path: &RepoPath,
        staged: bool,
        ignore_spaces: bool,
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, GitError> {
        let rel = path.as_str();
        let untracked = !staged && !self.is_in_index(rel, cancel).await?;
        let out = if untracked {
            // `--no-index` exits 1 when the files differ, which is success here.
            let out = run_filtering(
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
            if ignore_spaces {
                spec = spec.arg("--ignore-all-space");
            }
            run_filtering(spec.args(["--", rel]), cancel)
                .await?
                .ensure_success("git diff")?
        };
        Ok(out.stdout)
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

    /// `true` if the index holds `path` in any spelling of its case.
    pub async fn is_tracked(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<bool, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "ls-files", "--cached", "-z", "--"])
                    .arg(format!(":(top,literal,icase){}", path.as_str())),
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
        Ok(self.read_status(cancel).await?.changes)
    }

    async fn read_status(&self, cancel: &CancellationToken) -> Result<Status, GitError> {
        let spec = self.command().args([
            // Avoids index.lock contention with our own writes and external
            // tools while polling in the background. Not a speed-up: the poll
            // does not refresh stat info; write operations refresh the index.
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--branch",
            "--untracked-files=all",
            "--renames",
        ]);
        let out = run_filtering(spec, cancel)
            .await?
            .ensure_success("git status")?;
        // `out.truncated` may be set merely because a daemon (fsmonitor) holds
        // the pipe open; completeness is verified by the parser instead.
        if out.read_failed {
            return Err(GitError::Parse("git status could not be read".to_owned()));
        }
        parse_status(&out.stdout)
    }
}

/// Runs a git command that may run the clean filter of Git LFS, and runs it
/// again when that filter lost a race. Two of its processes that keep the same
/// new content at the same moment, as `git add` beside a `git status` or a
/// `git diff`, end with one of them refused by Windows. The content is kept by
/// then, so the next run finds it. Only for commands that are safe to repeat.
async fn run_filtering(
    spec: CommandSpec,
    cancel: &CancellationToken,
) -> Result<Output, ProcessError> {
    for _ in 0..2 {
        let out = run(spec.clone(), cancel).await?;
        let lost = out.code != 0
            && out.stderr.contains("Unable to move")
            && out.stderr.replace('\\', "/").contains("/lfs/objects/");
        if !lost {
            return Ok(out);
        }
    }
    run(spec, cancel).await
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
