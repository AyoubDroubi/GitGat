//! What a person will regret about the next commit: only hints, they stop
//! nothing. Passwords have a file of their own, `secrets`.

use std::{collections::BTreeMap, path::Path};

use barrage_core::{FileChange, level_of};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    BlobRead, GitCli, GitError, read_blobs,
    secrets::{Staged, lines, parse_raw},
};

/// A file above this size that is not in Git LFS makes every clone slow.
const LARGE: u64 = 50 * 1024 * 1024;
/// Larger files are not read for signs and line endings.
const MAX_TEXT: u64 = 512 * 1024;
/// So many files are in memory at once.
const TOGETHER: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Warning {
    /// Not in Git LFS, so its content stays in the history for good.
    Large { path: String, bytes: u64 },
    /// A folder that Unreal makes again by itself, with its new staged files.
    UnrealFolder { path: String, files: usize },
    /// The signs git leaves in a file with a conflict. `line` counts from 1.
    ConflictSigns { path: String, line: usize },
    /// Every changed line differs only in how it ends.
    LineEndings { path: String },
    /// Some changed files of the level `path` are staged, `files` others not.
    HalfLevel { path: String, files: usize },
}

/// The levels of which only a part is staged. The others would get a level with
/// holes, and the names of its actors say nothing to a person.
pub fn half_levels(changes: &[FileChange]) -> Vec<Warning> {
    let mut levels: BTreeMap<String, (bool, usize)> = BTreeMap::new();
    for change in changes {
        if let Some(level) = level_of(&change.path) {
            let (staged, left) = levels.entry(level).or_default();
            *staged |= change.staged.is_some();
            *left += usize::from(change.unstaged.is_some() || change.conflicted);
        }
    }
    levels
        .into_iter()
        .filter(|(_, (staged, left))| *staged && *left > 0)
        .map(|(path, (_, files))| Warning::HalfLevel { path, files })
        .collect()
}

impl GitCli {
    /// Read-only.
    pub async fn staged_warnings(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<Warning>, GitError> {
        let staged = self.staged_contents(cancel).await?;
        let (root, cancel) = (self.root().to_path_buf(), cancel.clone());
        tokio::task::spawn_blocking(move || warnings(&root, &staged, &cancel))
            .await
            .map_err(|e| GitError::Gix(format!("the staged files could not be read: {e}")))?
    }

    async fn staged_contents(&self, cancel: &CancellationToken) -> Result<Vec<Staged>, GitError> {
        let out = self.run_ok(self.staged_blobs(), "git diff", cancel).await?;
        parse_raw(&out.stdout)
    }
}

fn warnings(
    root: &Path,
    staged: &[Staged],
    cancel: &CancellationToken,
) -> Result<Vec<Warning>, GitError> {
    let mut found = Vec::new();
    let mut folders: Vec<(String, usize)> = Vec::new();
    for some in staged.chunks(TOGETHER) {
        let ids: Vec<String> = some.iter().map(|s| s.new.clone()).collect();
        for (file, blob) in some.iter().zip(read_blobs(root, &ids, MAX_TEXT, cancel)?) {
            // Files that are in git already are there on purpose.
            if file.old.is_none()
                && let Some(folder) = unreal_folder(root, &file.path)
            {
                match folders.iter_mut().find(|(path, _)| path == folder) {
                    Some((_, files)) => *files += 1,
                    None => folders.push((folder.to_owned(), 1)),
                }
                continue;
            }
            let path = file.path.clone();
            let new = match blob {
                BlobRead::Large(bytes) if bytes > LARGE => {
                    found.push(Warning::Large { path, bytes });
                    continue;
                }
                BlobRead::Small(new) if !new.contains(&0) => new,
                _ => continue,
            };
            let old = match &file.old {
                Some(old) => read_blobs(root, std::slice::from_ref(old), MAX_TEXT, cancel)?.pop(),
                None => None,
            };
            let old = match old {
                Some(BlobRead::Small(old)) => Some(old),
                _ => None,
            };
            if let Some(line) = conflict_signs(&new) {
                if old.as_deref().and_then(conflict_signs).is_none() {
                    found.push(Warning::ConflictSigns { path, line });
                }
            } else if old.is_some_and(|old| old != new && lines(&old).eq(lines(&new))) {
                found.push(Warning::LineEndings { path });
            }
        }
    }
    let folders = folders
        .into_iter()
        .map(|(path, files)| Warning::UnrealFolder { path, files });
    found.splice(0..0, folders);
    Ok(found)
}

/// The folder of `path` that Unreal makes itself, with a `/` at its end: next to
/// a project all of them, next to a plugin only what a build leaves. The
/// `Binaries` of a plugin are often committed on purpose.
fn unreal_folder<'a>(root: &Path, path: &'a str) -> Option<&'a str> {
    let mut start = 0;
    while let Some(len) = path[start..].find('/') {
        let end = start + len;
        let name = path[start..end].to_ascii_lowercase();
        let beside: &[&str] = match name.as_str() {
            "intermediate" => &["uproject", "uplugin"],
            "saved" | "deriveddatacache" | "binaries" => &["uproject"],
            _ => &[],
        };
        if !beside.is_empty() && has_file_with(&root.join(&path[..start]), beside) {
            return Some(&path[..=end]);
        }
        start = end + 1;
    }
    None
}

fn has_file_with(folder: &Path, endings: &[&str]) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.path();
            let ending = name.extension().unwrap_or_default().to_string_lossy();
            endings.iter().any(|x| ending.eq_ignore_ascii_case(x))
        })
    })
}

/// The line of the first sign, when all three are there in their order. One
/// alone can be part of a text, such as a line under a heading.
fn conflict_signs(text: &[u8]) -> Option<usize> {
    let mut all = lines(text).enumerate();
    let (first, _) = all.find(|(_, l)| l.starts_with(b"<<<<<<< "))?;
    all.find(|(_, l)| *l == b"=======")?;
    all.find(|(_, l)| l.starts_with(b">>>>>>> "))?;
    Some(first + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use barrage_core::{ChangeKind, RepoPath};

    #[test]
    fn a_level_is_half_when_some_of_its_files_stay_behind() {
        let change = |path: &str, staged: bool, unstaged: bool| FileChange {
            path: RepoPath::parse(path).unwrap(),
            staged: staged.then_some(ChangeKind::Modified),
            unstaged: unstaged.then_some(ChangeKind::Modified),
            conflicted: false,
            head_oid: None,
            index_oid: None,
        };
        let town = "Content/Maps/Town.umap";
        let actor = "Content/__ExternalActors__/Maps/Town/A/BC/X.uasset";
        let other = "Content/__ExternalActors__/Maps/Cave/A/BC/X.uasset";
        let half = |changes: &[FileChange]| half_levels(changes);
        assert_eq!(
            half(&[change(town, true, false), change(actor, true, false)]),
            []
        );
        assert_eq!(
            half(&[change(town, false, true), change(actor, false, true)]),
            []
        );
        assert_eq!(
            half(&[
                change(town, true, false),
                change(actor, false, true),
                change(other, false, true),
            ]),
            [Warning::HalfLevel {
                path: town.to_owned(),
                files: 1
            }]
        );
        // Saved again after it was staged: the newest is not in the commit.
        assert_eq!(half(&[change(town, true, true)]).len(), 1);
    }

    #[test]
    fn a_conflict_has_its_three_signs_in_order() {
        let signs = b"a\r\n<<<<<<< HEAD\r\nb\r\n=======\r\nc\r\n>>>>>>> main\r\n";
        assert_eq!(conflict_signs(signs), Some(2));
        assert_eq!(conflict_signs(b"Title\n=======\ntext\n"), None);
        assert_eq!(conflict_signs(b">>>>>>> a\n=======\n<<<<<<< b\n"), None);
    }

    #[test]
    fn only_folders_beside_a_project_are_made_by_unreal() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("Game/Plugins/Water");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(dir.path().join("Game/Hero.uproject"), "{}").unwrap();
        std::fs::write(plugin.join("Water.uplugin"), "{}").unwrap();
        let of = |path| unreal_folder(dir.path(), path);
        assert_eq!(of("Game/Saved/Logs/a.log"), Some("Game/Saved/"));
        assert_eq!(of("Game/Content/Saved/Door.uasset"), None);
        assert_eq!(of("Saved/a.log"), None);
        assert_eq!(
            of("Game/Plugins/Water/Intermediate/a.obj"),
            Some("Game/Plugins/Water/Intermediate/")
        );
        assert_eq!(of("Game/Plugins/Water/Binaries/Win64/a.dll"), None);
        assert_eq!(of("Game/Saved"), None, "a file with that name");
    }
}
