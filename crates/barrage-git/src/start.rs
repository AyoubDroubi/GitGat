//! A new repository in a folder that has none.

use std::path::Path;

use barrage_process::{CommandSpec, run};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError, protection_rules,
    standard::{self, FileState, IgnoreKind, StandardFile, UnrealChoice},
};

/// An Unreal project without Git, and what a start there would write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Startable {
    /// A `.gitignore` that is there already stays as it is.
    pub has_ignore: bool,
    pub has_attributes: bool,
}

/// Whether a repository can start in `folder`. `None` for a folder that is in
/// one already, that git refuses for another reason, or that is no Unreal
/// project. Read-only.
pub async fn startable(
    folder: &Path,
    cancel: &CancellationToken,
) -> Result<Option<Startable>, GitError> {
    match GitCli::open(folder, cancel).await {
        Ok(_) => return Ok(None),
        // Such as a folder of another owner: there may well be a repository.
        Err(GitError::NotARepository { detail, .. })
            if !detail.to_lowercase().contains("not a git repository") =>
        {
            return Ok(None);
        }
        Err(GitError::NotARepository { .. }) => {}
        Err(e) => return Err(e),
    }
    let folder = folder.to_owned();
    tokio::task::spawn_blocking(move || {
        // A broken `.git` is somebody's repository too.
        if folder.join(".git").symlink_metadata().is_ok()
            || IgnoreKind::guess(&folder)? != IgnoreKind::Unreal
        {
            return Ok(None);
        }
        let files = standard::standard_files(&folder)?;
        let is_there = |wanted: StandardFile| {
            files
                .iter()
                .any(|(file, state)| *file == wanted && *state != FileState::Missing)
        };
        Ok(Some(Startable {
            has_ignore: is_there(StandardFile::GitIgnore),
            has_attributes: is_there(StandardFile::GitAttributes),
        }))
    })
    .await
    .map_err(|e| GitError::InvalidInput(e.to_string()))?
    .map_err(|e: std::io::Error| GitError::InvalidInput(format!("the folder cannot be read: {e}")))
}

/// Starts a repository in `folder`, only where [`startable`] says so, and
/// writes the files that were asked for and are missing. Commits nothing.
/// Returns the names of the files that it wrote.
pub async fn start(
    folder: &Path,
    leave_out: bool,
    protect: bool,
    cancel: &CancellationToken,
) -> Result<Vec<&'static str>, GitError> {
    let Some(found) = startable(folder, cancel).await? else {
        return Err(GitError::InvalidInput(
            "a repository cannot start in this folder".into(),
        ));
    };
    let git = || CommandSpec::new("git", folder);
    let named = run(
        git().args(["config", "--get", "init.defaultBranch"]),
        cancel,
    )
    .await?;
    // Every tool here works with SHA-1 ids only.
    let mut init = git().args(["init", "--quiet", "--object-format=sha1"]);
    if named.stdout.trim_ascii().is_empty() {
        init = init.arg("--initial-branch=main");
    }
    run(init, cancel).await?.ensure_success("git init")?;

    let folder = folder.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut wrote = Vec::new();
        let mut create = |file: StandardFile, more: &str| -> Result<(), GitError> {
            let text =
                standard::suggestion(&folder, file, IgnoreKind::Unreal, UnrealChoice::default())
                    .map_err(|e| GitError::InvalidInput(e.to_string()))?;
            let text = text.unwrap_or_default() + more;
            standard::create(&folder, file, &text)
                .map_err(|e| GitError::InvalidInput(format!("{}: {e}", file.name())))?;
            wrote.push(file.name());
            Ok(())
        };
        if leave_out && !found.has_ignore {
            create(StandardFile::GitIgnore, "")?;
        }
        if protect && !found.has_attributes {
            let types = [".uasset", ".umap"].map(str::to_owned);
            let rules = protection_rules(&types).unwrap_or_default().join("\n");
            let more = format!("\n# Kept in Git LFS, and lockable\n{rules}\n");
            create(StandardFile::GitAttributes, &more)?;
        }
        Ok(wrote)
    })
    .await
    .map_err(|e| GitError::InvalidInput(e.to_string()))?
}
