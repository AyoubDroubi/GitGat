use std::path::PathBuf;

use barrage_core::RepoPath;
use barrage_process::ProcessError;

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error(transparent)]
    Process(#[from] ProcessError),
    #[error("`{}` is not a usable git repository: {detail}", .path.display())]
    NotARepository { path: PathBuf, detail: String },
    #[error("git {found} is too old; Barrage Gate requires git {required} or newer")]
    GitTooOld {
        found: String,
        required: &'static str,
    },
    #[error("the working tree has uncommitted changes to tracked files")]
    DirtyWorktree,
    #[error("refusing to discard {} untracked file(s)", .0.len())]
    UntrackedDiscard(Vec<RepoPath>),
    /// A branch or ref name (or a branch start point) that git rejects or
    /// that does not resolve. Only ever about ref names.
    #[error("invalid ref name `{0}`")]
    InvalidRefName(String),
    /// A caller-supplied argument that is not a ref name and is malformed
    /// (empty commit message, bad attribute name, non-OID tree id, ...).
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// HEAD exists but does not resolve to a commit (e.g. a corrupt branch
    /// ref). Distinct from an unborn HEAD, which is handled normally.
    #[error("HEAD is broken: {0}")]
    BrokenHead(String),
    #[error("no default branch could be determined; {hint}")]
    NoDefaultBranch { hint: &'static str },
    #[error("`{}` overrides lockable attributes and could hide protection", .file.display())]
    AttributesOverridden { file: PathBuf },
    #[error("cannot read `{}`: {source}", .file.display())]
    AttributesUnreadable {
        file: PathBuf,
        source: std::io::Error,
    },
    /// An index- or worktree-writing operation was cancelled or timed out
    /// mid-flight. `index_lock_left` reports whether `<git-dir>/index.lock`
    /// still exists afterwards (git then refuses index writes until it is
    /// removed); the UI should tell the user either way.
    #[error(
        "{operation} was interrupted ({source}){}",
        if *.index_lock_left { "; `index.lock` was left in the git directory" } else { "" }
    )]
    Interrupted {
        operation: &'static str,
        index_lock_left: bool,
        #[source]
        source: ProcessError,
    },
    /// A failure this crate found itself and explains in full.
    #[error("{message}")]
    Specific {
        kind: crate::GitErrorKind,
        message: String,
        /// Every file it is about; the message names only some.
        files: Vec<crate::AffectedFile>,
    },
    #[error("could not parse git output: {0}")]
    Parse(String),
    #[error("gix error: {0}")]
    Gix(String),
}

impl GitError {
    pub(crate) fn specific(kind: crate::GitErrorKind, message: impl Into<String>) -> Self {
        Self::about(kind, message, Vec::new())
    }

    pub(crate) fn about(
        kind: crate::GitErrorKind,
        message: impl Into<String>,
        files: Vec<crate::AffectedFile>,
    ) -> Self {
        Self::Specific {
            kind,
            message: message.into(),
            files,
        }
    }

    /// Every file the error is about, where this crate knows them.
    pub fn files(&self) -> &[crate::AffectedFile] {
        match self {
            Self::Specific { files, .. } => files,
            _ => &[],
        }
    }
}
