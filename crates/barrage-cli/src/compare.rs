//! `barrage compare`: two versions of an asset, in Unreal Editor or as files.

use std::path::PathBuf;

use barrage_git::CompareTarget;
use barrage_unreal::{EngineSources, check_asset, check_paths, find_project, prepare, start};
use serde::Serialize;

use crate::{
    commands::{Answer, Repo, blocking, changed_in, find_commit, parse_path, spelled_like},
    output::{clean, reply},
};

/// Both are copies: changing them changes nothing in the repository. They are
/// removed by a later comparison, once they are a day old.
#[derive(Serialize)]
struct Files {
    before: PathBuf,
    after: PathBuf,
}

/// With `only_files` nothing is opened, and no project or engine is needed.
pub async fn compare(
    repo: &Repo<'_>,
    path: &str,
    staged: bool,
    commit: Option<String>,
    only_files: bool,
) -> Answer {
    let path = parse_path(path)?;
    check_asset(&path)?;
    let target = match commit {
        Some(name) => {
            let commit = find_commit(repo, &name).await?;
            let path = changed_in(repo, &commit, path).await?;
            CompareTarget::Commit {
                id: commit.id,
                path,
            }
        }
        None => {
            // Git tells upper and lower case apart, people often do not.
            let changes = repo.git.status(repo.cancel).await?;
            let path = spelled_like(&changes, &path).map_or(path, |c| c.path.clone());
            if staged {
                CompareTarget::Staged(path)
            } else {
                CompareTarget::Unstaged(path)
            }
        }
    };
    if only_files {
        let (before, after) = prepare(&repo.git, &target, repo.cancel).await?.keep();
        let text = |files: &Files| {
            format!(
                "{}\n{}",
                clean(&files.before.display().to_string()),
                clean(&files.after.display().to_string())
            )
        };
        return Ok(reply(Files { before, after }, text));
    }

    // Before a download that would be for nothing.
    let file = repo.git.root().join(target.path().as_str());
    let (project, engine) = blocking(move || {
        let project = find_project(&file)?;
        let engine = EngineSources::of_this_computer(Vec::new()).engine_for(&project)?;
        check_paths(&project, &engine)?;
        Ok::<_, barrage_unreal::CompareError>((project, engine))
    })
    .await??;
    let prepared = prepare(&repo.git, &target, repo.cancel).await?;
    let opened = Opened {
        project: project.file.clone(),
        engine: engine.version.clone(),
    };
    blocking(move || start(&project, &engine, prepared)).await??;
    Ok(reply(opened, |opened| {
        format!(
            "Unreal Editor {} was started with both versions of the asset.",
            clean(&opened.engine)
        )
    }))
}

#[derive(Serialize)]
struct Opened {
    project: PathBuf,
    engine: String,
}
