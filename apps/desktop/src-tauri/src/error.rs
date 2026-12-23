//! The error type that crosses the IPC boundary.

use barrage_core::PathError;
use barrage_git::GitError;
use barrage_process::ProcessError;
use barrage_store::StoreError;
use serde::Serialize;

/// `{ "kind": "<snake_case variant>", "message": "<display text>" }`.
///
/// `message` is the engine error's `Display` text, which the engine has
/// already redacted; the UI shows it verbatim and never a debug dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiError {
    pub kind: String,
    pub message: String,
}

impl ApiError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.into(),
        }
    }

    /// A command that needs an open repository ran without one.
    pub fn no_repository() -> Self {
        Self::new("no_repository", "no repository is open")
    }

    /// An operation of the same kind is already running.
    pub fn busy(operation: &str) -> Self {
        Self::new("busy", format!("{operation} is already in progress"))
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }
}

/// `git push` refused because the remote has commits we do not have
/// (`! [rejected] … (fetch first)` / `(non-fast-forward)`).
fn is_push_rejected(what: &str, stderr: &str) -> bool {
    what == "git push"
        && stderr.contains("[rejected]")
        && (stderr.contains("non-fast-forward") || stderr.contains("fetch first"))
}

/// The `kind` of a git error: the snake_case variant name.
pub fn git_error_kind(e: &GitError) -> &'static str {
    match e {
        GitError::Process(ProcessError::Cancelled) => "cancelled",
        GitError::Process(ProcessError::Failed { what, stderr, .. })
            if is_push_rejected(what, stderr) =>
        {
            "rejected_non_fast_forward"
        }
        GitError::Process(ProcessError::Timeout { .. }) => "timeout",
        GitError::Process(_) => "process",
        GitError::NotARepository { .. } => "not_a_repository",
        GitError::GitTooOld { .. } => "git_too_old",
        GitError::DirtyWorktree => "dirty_worktree",
        GitError::UntrackedDiscard(_) => "untracked_discard",
        GitError::InvalidRefName(_) => "invalid_ref_name",
        GitError::InvalidInput(_) => "invalid_input",
        GitError::BrokenHead(_) => "broken_head",
        GitError::NoDefaultBranch { .. } => "no_default_branch",
        GitError::AttributesOverridden { .. } => "attributes_overridden",
        GitError::AttributesUnreadable { .. } => "attributes_unreadable",
        GitError::Interrupted { .. } => "interrupted",
        GitError::Parse(_) => "parse",
        GitError::Gix(_) => "gix",
    }
}

impl From<GitError> for ApiError {
    fn from(e: GitError) -> Self {
        Self::new(git_error_kind(&e), e.to_string())
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let kind = match e {
            StoreError::Sqlite(_) => "sqlite",
            StoreError::NonUtf8Path(_) => "non_utf8_path",
            StoreError::SchemaTooNew { .. } => "schema_too_new",
        };
        Self::new(kind, e.to_string())
    }
}

impl From<PathError> for ApiError {
    fn from(e: PathError) -> Self {
        Self::invalid_input(e.to_string())
    }
}
