//! The error type that crosses the IPC boundary.

use barrage_core::PathError;
use barrage_git::{AffectedFile, GitError, OperationError, OperationSlot};
use barrage_store::StoreError;
use barrage_unreal::CompareError;
use serde::Serialize;

/// `{ "kind": "<snake_case variant>", "message": "<display text>" }`, and
/// `"files": [{ "path", "state", "isNew" }]` where the engine knows them.
///
/// `message` is the engine error's `Display` text, which the engine has
/// already redacted; the UI shows it verbatim and never a debug dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApiError {
    pub kind: String,
    pub message: String,
    /// Every file it is about; the message names only some.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<AffectedFile>,
}

impl ApiError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_owned(),
            message: message.into(),
            files: Vec::new(),
        }
    }

    /// A command that needs an open repository ran without one.
    pub fn no_repository() -> Self {
        Self::new("no_repository", "no repository is open")
    }

    /// The command is meant for a repository that is not the open one any more.
    /// Nothing was done.
    pub fn repository_changed() -> Self {
        Self::new("repository_changed", "Another repository was opened.")
    }

    /// An operation of the same kind is already running. The message names
    /// the running operation (or its busy slot) in words the UI can show as is.
    pub fn busy(operation: &str) -> Self {
        let message = match operation {
            "network" | "push" | "check" => "Another sync is running".to_owned(),
            "switch" => "A branch switch is in progress".to_owned(),
            "pull" => "A pull is updating the working tree".to_owned(),
            "commit" => "A commit is in progress".to_owned(),
            "index" => "Files are being staged or unstaged".to_owned(),
            "merge" => "A conflict is being solved".to_owned(),
            "revert" => "A commit is being reverted".to_owned(),
            "combine" => "New commits are being combined".to_owned(),
            "download" => "Missing assets are being downloaded".to_owned(),
            "discard" => "Changes are being discarded".to_owned(),
            "repository_file" => "A repository file is being written".to_owned(),
            "branch" => "A branch is being created or deleted".to_owned(),
            "large_repo_settings" => "Repository settings are being changed".to_owned(),
            "set_up_lfs" => "Git LFS is being set up".to_owned(),
            "long_paths" => "Long paths are being allowed".to_owned(),
            other => format!("{other} is already in progress"),
        };
        Self::new("busy", message)
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }
}

impl From<GitError> for ApiError {
    fn from(e: GitError) -> Self {
        Self {
            files: e.files().to_vec(),
            ..Self::new(e.kind().as_str(), e.user_message())
        }
    }
}

/// The slot is held by another process: the `barrage` command line, or a
/// second Barrage Gate window. (An operation of this app is `busy` instead.)
impl From<OperationError> for ApiError {
    fn from(e: OperationError) -> Self {
        match e {
            OperationError::Busy(OperationSlot::Worktree) => Self::new(
                "busy_elsewhere",
                "Another Barrage program, such as the barrage command line, is changing this repository. Try again when it has finished.",
            ),
            OperationError::Busy(OperationSlot::Network) => Self::new(
                "busy_elsewhere",
                "Another Barrage program, such as the barrage command line, is syncing this repository. Try again when it has finished.",
            ),
            OperationError::Io { .. } => Self::new("operation_lock", e.to_string()),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        let kind = match e {
            StoreError::Sqlite(_) => "sqlite",
            StoreError::Io(_) => "io",
            StoreError::NonUtf8Path(_) => "non_utf8_path",
            StoreError::SchemaTooNew { .. } => "schema_too_new",
        };
        Self::new(kind, e.to_string())
    }
}

/// The message is the part that the window puts in its own sentence: the
/// version, the folder or the reason of the system.
impl From<CompareError> for ApiError {
    fn from(e: CompareError) -> Self {
        let text = e.to_string();
        let (kind, message) = match e {
            CompareError::Git(e) => return e.into(),
            CompareError::NotAnAsset => ("not_an_asset", text),
            CompareError::OneVersion => ("one_version", text),
            CompareError::NoProject => ("no_project", text),
            CompareError::NotAnEngine => ("not_an_engine", text),
            CompareError::EngineNotFound { version: None } => ("custom_engine_not_found", text),
            CompareError::EngineNotFound {
                version: Some(version),
            } => ("engine_not_found", version),
            CompareError::DiffInPath { folder } => ("diff_in_path", folder.display().to_string()),
            CompareError::EngineNotTrusted { folder } => {
                ("engine_not_trusted", folder.display().to_string())
            }
            CompareError::NotStarted(why) => ("editor_not_started", why),
        };
        Self::new(kind, message)
    }
}

impl From<PathError> for ApiError {
    fn from(e: PathError) -> Self {
        Self::invalid_input(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use barrage_process::ProcessError;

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
        assert_eq!(e.kind, "branch_not_found");
        assert!(e.message.contains("branch 'x' not found"));
    }
}
