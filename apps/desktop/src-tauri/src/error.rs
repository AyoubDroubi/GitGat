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

    /// An operation of the same kind is already running. The message names
    /// the running operation (or its busy slot) in words the UI can show as is.
    pub fn busy(operation: &str) -> Self {
        let message = match operation {
            "network" => "Another sync is running".to_owned(),
            "worktree" | "switch" => "A branch switch is in progress".to_owned(),
            "pull" => "A pull is updating the working tree".to_owned(),
            "commit" => "A commit is in progress".to_owned(),
            other => format!("{other} is already in progress"),
        };
        Self::new("busy", message)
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

/// `git branch -d` refused a branch with unmerged commits
/// (`error: the branch 'x' is not fully merged`).
fn is_not_fully_merged(what: &str, stderr: &str) -> bool {
    what == "git branch -d" && stderr.to_ascii_lowercase().contains("not fully merged")
}

/// `git pull --ff-only` refused because both sides have new commits
/// (`fatal: Not possible to fast-forward, aborting.`).
fn is_diverged(what: &str, stderr: &str) -> bool {
    let s = stderr.to_ascii_lowercase();
    what == "git pull"
        && (s.contains("not possible to fast-forward") || s.contains("diverging branches"))
}

/// Messages Barrage Gate shows instead of git's text for kinds whose git
/// output suggests unsafe follow-ups (`git branch -D`, merge, rebase).
const NOT_FULLY_MERGED_MESSAGE: &str = "This branch has commits that aren't merged. Merge it first — Barrage Gate never force-deletes.";
const DIVERGED_MESSAGE: &str =
    "Your branch and the remote have both changed. Fast-forward isn't possible.";

/// The `kind` of a git error: the snake_case variant name, or a narrower
/// kind for git failures the UI explains itself.
pub fn git_error_kind(e: &GitError) -> &'static str {
    match e {
        GitError::Process(ProcessError::Cancelled) => "cancelled",
        GitError::Process(ProcessError::Failed { what, stderr, .. })
            if is_push_rejected(what, stderr) =>
        {
            "rejected_non_fast_forward"
        }
        GitError::Process(ProcessError::Failed { what, stderr, .. })
            if is_not_fully_merged(what, stderr) =>
        {
            "not_fully_merged"
        }
        GitError::Process(ProcessError::Failed { what, stderr, .. })
            if is_diverged(what, stderr) =>
        {
            "diverged"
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
        let kind = git_error_kind(&e);
        let message = match kind {
            "not_fully_merged" => NOT_FULLY_MERGED_MESSAGE.to_owned(),
            "diverged" => DIVERGED_MESSAGE.to_owned(),
            _ => e.to_string(),
        };
        Self::new(kind, message)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(what: &str, stderr: &str) -> GitError {
        GitError::Process(ProcessError::Failed {
            what: what.to_owned(),
            code: 1,
            stderr: stderr.to_owned(),
        })
    }

    #[test]
    fn unmerged_delete_and_diverged_pull_get_their_own_kinds_and_safe_text() {
        let e = ApiError::from(failed(
            "git branch -d",
            "error: the branch 'wip' is not fully merged\nhint: If you are sure you want to delete it, run 'git branch -D wip'",
        ));
        assert_eq!(e.kind, "not_fully_merged");
        assert!(!e.message.contains("-D"));
        let e = ApiError::from(failed(
            "git pull",
            "hint: Diverging branches can't be fast-forwarded, you need to either:\nhint:   git merge --no-ff\nhint: or:\nhint:   git rebase\nfatal: Not possible to fast-forward, aborting.",
        ));
        assert_eq!(e.kind, "diverged");
        assert!(!e.message.contains("rebase") && !e.message.contains("merge"));
        // Other failures keep git's (redacted) text.
        let e = ApiError::from(failed("git branch -d", "error: branch 'x' not found"));
        assert_eq!(e.kind, "process");
    }
}
