//! Protected files that somebody changed on another branch.

use std::collections::{HashMap, HashSet};

use barrage_core::RepoPath;
use barrage_git::Elsewhere;
use serde::Serialize;

use crate::{error::ApiError, state::AppState};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElsewhereView {
    pub path: RepoPath,
    pub branch: String,
    /// It is on the default branch.
    pub newer: bool,
    pub commit: String,
    pub author: String,
    pub time: i64,
}

/// As of the last fetch.
pub async fn load(state: &AppState, repo: u64) -> Result<Vec<ElsewhereView>, ApiError> {
    let repo = state.repo(repo).await?;
    let mut found: HashMap<RepoPath, Elsewhere> = HashMap::new();
    for file in repo.git.changed_elsewhere(&repo.cancel).await? {
        if let Ok(path) = RepoPath::parse(&file.path) {
            found.insert(path, file);
        }
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    let tree = repo.git.default_branch_tree(&repo.cancel).await?;
    let paths: Vec<RepoPath> = found.keys().cloned().collect();
    let protected = barrage_lfs::lockable_paths(&repo.git, &tree, &paths, &repo.cancel).await?;
    let protected: HashSet<RepoPath> = protected.into_iter().collect();
    let mut views: Vec<ElsewhereView> = found
        .into_iter()
        .filter(|(path, _)| protected.contains(path))
        .map(|(path, file)| ElsewhereView {
            path,
            branch: file.branch,
            newer: file.is_default,
            commit: file.commit,
            author: file.author,
            time: file.time,
        })
        .collect();
    views.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(views)
}
