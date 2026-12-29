use std::path::PathBuf;

use barrage_git::GitError;

/// Why there is no comparison.
#[derive(Debug, thiserror::Error)]
pub enum CompareError {
    #[error("only a .uasset can be compared")]
    NotAnAsset,
    #[error("there is only one version, so there is nothing to compare")]
    OneVersion,
    #[error("no .uproject file that can be read was found above this file")]
    NoProject,
    /// Unreal cuts its command line at the first `-diff`, also in a name.
    #[error("Unreal Editor can't compare files here, because this path contains `-diff`: {}", .folder.display())]
    DiffInPath { folder: PathBuf },
    /// No version: a build of somebody's own.
    #[error("this project uses {}, which was not found on this computer", engine_name(.version.as_deref()))]
    EngineNotFound { version: Option<String> },
    /// Only the repository names it, and a repository must not run a program.
    #[error("this project points to an Unreal Engine that is not registered on this computer: {}", .folder.display())]
    EngineNotTrusted { folder: PathBuf },
    #[error("this folder doesn't contain Unreal Editor")]
    NotAnEngine,
    #[error("Unreal Editor didn't start: {0}")]
    NotStarted(String),
    #[error(transparent)]
    Git(#[from] GitError),
}

fn engine_name(version: Option<&str>) -> String {
    version.map_or_else(
        || "an Unreal Engine build of its own".to_owned(),
        |version| format!("Unreal Engine {version}"),
    )
}
