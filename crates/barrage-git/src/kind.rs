//! Stable names for every way a git operation fails, for programs to act on.

use std::path::Path;

use barrage_process::ProcessError;

use crate::GitError;

macro_rules! kinds {
    ($($(#[$doc:meta])* $variant:ident => $name:literal,)*) => {
        /// The reason behind a [`GitError`]. Names are stable. The kinds the
        /// desktop app already reports keep the names it uses.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum GitErrorKind {
            $($(#[$doc])* $variant,)*
        }

        impl GitErrorKind {
            pub const ALL: &'static [GitErrorKind] = &[$(Self::$variant,)*];

            /// Stable snake_case name.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }
        }
    };
}

kinds! {
    Cancelled => "cancelled",
    Timeout => "timeout",
    Interrupted => "interrupted",
    /// git failed for a reason that has no kind of its own.
    Process => "process",
    GitMissing => "git_missing",
    GitTooOld => "git_too_old",
    NotARepository => "not_a_repository",
    /// A repository of a kind Barrage cannot work with (SHA-256 ids).
    UnsupportedRepository => "unsupported_repository",
    DirtyWorktree => "dirty_worktree",
    WouldOverwrite => "would_overwrite",
    UntrackedDiscard => "untracked_discard",
    Conflicts => "conflicts",
    NothingToCommit => "nothing_to_commit",
    IdentityUnknown => "identity_unknown",
    IndexLocked => "index_locked",
    /// A lock of a branch, a tag or their list is there: another git runs, or
    /// one that was stopped left it.
    RefLocked => "ref_locked",
    PathNotFound => "path_not_found",
    /// No commit has this name, or more than one starts like it.
    CommitNotFound => "commit_not_found",
    /// The lines to stage are not in the file any more.
    DiffChanged => "diff_changed",
    /// Windows stops at 260 characters unless git is told otherwise.
    PathTooLong => "path_too_long",
    /// An untracked folder is a repository of its own.
    NestedRepository => "nested_repository",
    /// Files belong in Git LFS, but git has no filter for it.
    LfsNotSetUp => "lfs_not_set_up",
    /// The server of Git LFS has no such file.
    LfsNotOnServer => "lfs_not_on_server",
    /// Git LFS did not bring the file, and it may work another time.
    LfsDownload => "lfs_download",
    /// A copy beside the repository could not be written.
    TempWrite => "temp_write",
    InvalidRefName => "invalid_ref_name",
    InvalidInput => "invalid_input",
    BranchNotFound => "branch_not_found",
    BranchExists => "branch_exists",
    BranchInUse => "branch_in_use",
    /// Only a branch that differs in upper and lower case exists.
    BranchCaseMismatch => "branch_case_mismatch",
    /// git could not replace files because a program holds them open.
    FilesInUse => "files_in_use",
    /// A switch or a pull stopped half way: some files are not what the
    /// checked-out branch holds, and nobody changed them.
    PartlyUpdated => "partly_updated",
    DetachedHead => "detached_head",
    /// Leaving the detached HEAD would lose commits that no ref contains.
    UnreferencedCommits => "unreferenced_commits",
    NoUpstream => "no_upstream",
    NotFullyMerged => "not_fully_merged",
    Diverged => "diverged",
    RejectedNonFastForward => "rejected_non_fast_forward",
    RemoteRejected => "remote_rejected",
    AuthenticationFailed => "authentication_failed",
    RemoteUnavailable => "remote_unavailable",
    BrokenHead => "broken_head",
    NoDefaultBranch => "no_default_branch",
    AttributesOverridden => "attributes_overridden",
    AttributesUnreadable => "attributes_unreadable",
    Parse => "parse",
    Gix => "gix",
}

/// The way out when a path is too long.
pub(crate) const ALLOW_LONG_PATHS: &str = "A path is too long for Windows, which stops at 260 characters. Allow long paths in this repository with `git config core.longpaths true`, then try again.";

/// Whether git says that this is why it stopped. A warning alone may stand
/// beside another failure.
pub(crate) fn is_too_long(stderr: &str) -> bool {
    stderr.lines().any(|line| {
        (line.starts_with("fatal: ") || line.starts_with("error: "))
            && line.trim_end().ends_with(": Filename too long")
    })
}

/// The lock file that kept git from writing a ref, unless it is `index.lock`.
/// A fetch names only the ref, so the file is looked for in `common_dir`.
pub(crate) fn left_ref_lock(stderr: &str, common_dir: &Path) -> Option<String> {
    stderr.lines().find_map(|line| {
        if let Some((_, rest)) = line.split_once("Unable to create '") {
            let (file, _) = rest.split_once("': File exists")?;
            return (file.ends_with(".lock") && !file.ends_with("index.lock"))
                .then(|| file.to_owned());
        }
        let (_, rest) = line.split_once("fetching ref ")?;
        let (name, _) = rest.split_once(" failed: reference already exists")?;
        let file = common_dir.join(format!("{name}.lock"));
        file.exists()
            .then(|| file.to_string_lossy().replace('\\', "/"))
    })
}

/// Classifies the text of a failed git command (always English: the runner
/// forces `LC_ALL=C`). An unknown text is `Process`, never a guess.
fn failed_kind(what: &str, stderr: &str) -> GitErrorKind {
    use GitErrorKind::*;
    let s = stderr.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| s.contains(n));
    let network = matches!(
        what,
        "git clone"
            | "git fetch"
            | "git pull"
            | "git push"
            | "git lfs push"
            | "git lfs fetch"
            | "git ls-remote"
            | "git remote set-head"
    );
    if has(&["index.lock': file exists"]) {
        return IndexLocked;
    }
    if has(&["'lfs' is not a git command"]) {
        return LfsNotSetUp;
    }
    if is_too_long(stderr) {
        return PathTooLong;
    }
    match what {
        "git push" if has(&["[rejected]"]) && has(&["non-fast-forward", "fetch first"]) => {
            return RejectedNonFastForward;
        }
        "git push" if has(&["[remote rejected]"]) => return RemoteRejected,
        "git push" if has(&["src refspec"]) => return BranchNotFound,
        "git branch -d" if has(&["not fully merged"]) => return NotFullyMerged,
        "git branch -d" if has(&["cannot delete branch"]) => return BranchInUse,
        "git branch -d" if has(&["not found"]) => return BranchNotFound,
        "git branch" if has(&["already exists"]) => return BranchExists,
        "git switch" if has(&["invalid reference"]) => return BranchNotFound,
        "git switch" if has(&["already used by worktree", "already checked out at"]) => {
            return BranchInUse;
        }
        "git pull" if has(&["not possible to fast-forward", "diverging branches"]) => {
            return Diverged;
        }
        "git commit"
            if has(&[
                "nothing to commit",
                "nothing added to commit",
                "no changes added",
            ]) =>
        {
            return NothingToCommit;
        }
        "git commit" if has(&["tell me who you are", "empty ident name"]) => {
            return IdentityUnknown;
        }
        _ => {}
    }
    if has(&[
        "would be overwritten by",
        "would lose untracked files in them",
    ]) {
        return WouldOverwrite;
    }
    if has(&[
        "unmerged files",
        "needs merge",
        "you need to resolve your current index",
    ]) {
        return Conflicts;
    }
    if has(&["is in submodule"]) {
        return NestedRepository;
    }
    if has(&["did not match any file", "could not access"]) {
        return PathNotFound;
    }
    if network {
        if has(&[
            "authentication failed",
            "terminal prompts disabled",
            "could not read username",
            "could not read password",
            // ssh: `git@host: Permission denied (publickey).` A file that cannot
            // be written also says "Permission denied", without the bracket.
            "permission denied (",
            "host key verification failed",
            "returned error: 401",
            "returned error: 403",
        ]) {
            return AuthenticationFailed;
        }
        if has(&[
            "could not resolve host",
            "operation too slow",
            // The connection ended in the middle. `RPC failed; HTTP 413` is an
            // answer of the server.
            "rpc failed; curl",
            "unexpected disconnect",
            // Git LFS, whatever stopped it.
            "failed to fetch some objects",
            "unable to access",
            "failed to connect",
            "connection refused",
            "connection timed out",
            "connection reset",
            "connection closed",
            "operation timed out",
            "network is unreachable",
            "the remote end hung up",
            "could not read from remote repository",
            "does not appear to be a git repository",
        ]) {
            return RemoteUnavailable;
        }
    }
    Process
}

impl GitError {
    pub fn kind(&self) -> GitErrorKind {
        match self {
            GitError::Process(ProcessError::Cancelled) => GitErrorKind::Cancelled,
            GitError::Process(ProcessError::Timeout { .. }) => GitErrorKind::Timeout,
            GitError::Process(ProcessError::Spawn { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                GitErrorKind::GitMissing
            }
            GitError::Process(ProcessError::Failed { what, stderr, .. }) => {
                failed_kind(what, stderr)
            }
            GitError::Process(_) => GitErrorKind::Process,
            GitError::NotARepository { .. } => GitErrorKind::NotARepository,
            GitError::GitTooOld { .. } => GitErrorKind::GitTooOld,
            GitError::DirtyWorktree => GitErrorKind::DirtyWorktree,
            GitError::UntrackedDiscard(_) => GitErrorKind::UntrackedDiscard,
            GitError::InvalidRefName(_) => GitErrorKind::InvalidRefName,
            GitError::InvalidInput(_) => GitErrorKind::InvalidInput,
            GitError::BrokenHead(_) => GitErrorKind::BrokenHead,
            GitError::NoDefaultBranch { .. } => GitErrorKind::NoDefaultBranch,
            GitError::AttributesOverridden { .. } => GitErrorKind::AttributesOverridden,
            GitError::AttributesUnreadable { .. } => GitErrorKind::AttributesUnreadable,
            GitError::Interrupted { .. } => GitErrorKind::Interrupted,
            GitError::Specific { kind, .. } => *kind,
            GitError::Parse(_) => GitErrorKind::Parse,
            GitError::Gix(_) => GitErrorKind::Gix,
        }
    }

    /// Text to show a person or an agent. git's own text is replaced where it
    /// suggests a follow-up Barrage never does (`branch -D`, merge, rebase).
    pub fn user_message(&self) -> String {
        match self.kind() {
            GitErrorKind::NotFullyMerged => "This branch has commits that aren't merged. Merge it first — Barrage Gate never force-deletes.".to_owned(),
            GitErrorKind::Diverged => {
                "Your branch and the remote have both changed. Fast-forward isn't possible."
                    .to_owned()
            }
            GitErrorKind::PathTooLong => ALLOW_LONG_PATHS.to_owned(),
            _ => self.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(what: &str, stderr: &str) -> GitErrorKind {
        GitError::Process(ProcessError::Failed {
            what: what.to_owned(),
            code: 1,
            stderr: stderr.to_owned(),
        })
        .kind()
    }

    #[test]
    fn git_texts_map_to_kinds() {
        use GitErrorKind::*;
        let table = [
            (
                "git lfs push",
                "git: 'lfs' is not a git command. See 'git --help'.",
                LfsNotSetUp,
            ),
            (
                "git push",
                " ! [rejected] main -> main (fetch first)",
                RejectedNonFastForward,
            ),
            (
                "git push",
                " ! [remote rejected] main -> main (pre-receive hook declined)",
                RemoteRejected,
            ),
            (
                "git push",
                "error: src refspec refs/heads/x does not match any",
                BranchNotFound,
            ),
            (
                "git branch -d",
                "error: the branch 'x' is not fully merged",
                NotFullyMerged,
            ),
            (
                "git branch -d",
                "error: cannot delete branch 'x' used by worktree at 'C:/x'",
                BranchInUse,
            ),
            (
                "git branch",
                "fatal: a branch named 'x' already exists",
                BranchExists,
            ),
            ("git switch", "fatal: invalid reference: x", BranchNotFound),
            (
                "git switch",
                "error: The following untracked working tree files would be overwritten by checkout:",
                WouldOverwrite,
            ),
            (
                "git merge",
                "error: Updating the following directories would lose untracked files in them:",
                WouldOverwrite,
            ),
            (
                "git pull",
                "fatal: Not possible to fast-forward, aborting.",
                Diverged,
            ),
            (
                "git commit",
                "nothing to commit, working tree clean",
                NothingToCommit,
            ),
            (
                "git add",
                "fatal: Unable to create 'C:/r/.git/index.lock': File exists.",
                IndexLocked,
            ),
            (
                "git add",
                "fatal: pathspec 'x' did not match any files",
                PathNotFound,
            ),
            (
                "git fetch",
                "fatal: unable to access 'https://h/': Could not resolve host: h",
                RemoteUnavailable,
            ),
            (
                "git fetch",
                "fatal: unable to access 'https://h/': The requested URL returned error: 403",
                AuthenticationFailed,
            ),
            (
                "git fetch",
                "fatal: could not read Username for 'https://h': terminal prompts disabled",
                AuthenticationFailed,
            ),
            (
                "git fetch",
                "git@host: Permission denied (publickey,password).\nfatal: Could not read from remote repository.",
                AuthenticationFailed,
            ),
            (
                "git pull",
                "error: RPC failed; curl 18 transfer closed with outstanding read data remaining\nfatal: early EOF",
                RemoteUnavailable,
            ),
            (
                "git pull",
                "error: cannot update the ref 'refs/remotes/origin/main': Permission denied",
                Process,
            ),
            // The same words in a local command say nothing about a network.
            (
                "git add",
                "error: unable to access 'x': Permission denied",
                Process,
            ),
            (
                "git switch",
                "fatal: cannot create directory at 'x/y': Filename too long\r\n",
                PathTooLong,
            ),
            (
                "git switch",
                "warning: could not open directory 'x/': Filename too long\nfatal: invalid reference: x",
                BranchNotFound,
            ),
            ("git status", "something new", Process),
        ];
        for (what, stderr, expected) in table {
            assert_eq!(kind(what, stderr), expected, "{stderr}");
        }
    }

    #[test]
    fn the_lock_of_a_ref_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let left = |stderr: &str| left_ref_lock(stderr, dir.path());
        assert_eq!(
            left("error: could not delete reference refs/tags/v1: Unable to create 'C:/r/.git/packed-refs.lock': File exists.\n\nAnother git process seems to be running")
                .as_deref(),
            Some("C:/r/.git/packed-refs.lock")
        );
        assert_eq!(
            left("fatal: Unable to create 'C:/r/.git/index.lock': File exists."),
            None
        );
        let fetch = "error: fetching ref refs/remotes/origin/main failed: reference already exists";
        assert_eq!(left(fetch), None);
        let refs = dir.path().join("refs/remotes/origin");
        std::fs::create_dir_all(&refs).unwrap();
        std::fs::write(refs.join("main.lock"), b"").unwrap();
        assert!(
            left(fetch)
                .unwrap()
                .ends_with("refs/remotes/origin/main.lock")
        );
    }

    #[test]
    fn names_are_unique() {
        let names: std::collections::HashSet<_> =
            GitErrorKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(names.len(), GitErrorKind::ALL.len());
    }
}
