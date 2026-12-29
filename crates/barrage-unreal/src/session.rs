//! The two files of a comparison, and the start of the editor with them.

use std::{
    ffi::OsString,
    fs,
    hash::{BuildHasher, Hasher, RandomState},
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

use barrage_core::RepoPath;
use barrage_git::{CompareTarget, Compared, GitCli, GitError};
use tokio_util::sync::CancellationToken;

use crate::{CompareError, Engine, Project};

/// In the git directory: on the drive of the repository, and never in its
/// status.
const FOLDER: &str = "barrage-compare";
/// Older ones were left by a program that ended before the editor did.
const KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);

/// Both versions as files. They go when this is dropped, unless
/// [`Self::keep`] was called.
#[derive(Debug)]
pub struct Prepared {
    folder: Option<PathBuf>,
    before: PathBuf,
    after: PathBuf,
}

impl Prepared {
    /// Leaves the files there. The next comparison takes them away once they
    /// are a day old.
    pub fn keep(mut self) -> (PathBuf, PathBuf) {
        self.folder = None;
        (
            std::mem::take(&mut self.before),
            std::mem::take(&mut self.after),
        )
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(folder) = &self.folder {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

/// Whether we gave the folder this name.
fn is_ours(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn remove_older(all: &Path, than: Duration) {
    for entry in fs::read_dir(all).into_iter().flatten().flatten() {
        // `file_type` does not follow a link.
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let is_old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > than));
        if is_folder && is_old && is_ours(&entry.file_name().to_string_lossy()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Unreal shows what stands behind `#` as the revision.
fn file_name(version: &Compared) -> String {
    let path = version.path.as_str();
    let name = path.rsplit('/').next().unwrap_or(path);
    match (&version.label, name.rsplit_once('.')) {
        (Some(label), Some((stem, extension))) => format!("{stem}#{label}.{extension}"),
        _ => name.to_owned(),
    }
}

/// Unreal compares no other file this way.
pub fn check_asset(path: &RepoPath) -> Result<(), CompareError> {
    if path.as_str().to_ascii_lowercase().ends_with(".uasset") {
        Ok(())
    } else {
        Err(CompareError::NotAnAsset)
    }
}

/// Writes both versions of an asset to files of their own. What is missing is
/// downloaded. Changes nothing in the folder, in the index or in a branch.
pub async fn prepare(
    git: &GitCli,
    target: &CompareTarget,
    cancel: &CancellationToken,
) -> Result<Prepared, CompareError> {
    check_asset(target.path())?;
    let versions = git.compare_versions(target, cancel).await?;
    let (before, after) = versions.ok_or(CompareError::OneVersion)?;

    let all = git.git_dir().join(FOLDER);
    remove_older(&all, KEPT_FOR);
    let id = format!("{:016x}", RandomState::new().build_hasher().finish());
    let folder = all.join(id);
    // Two folders: both files may have one name.
    let prepared = Prepared {
        before: folder.join("before").join(file_name(&before)),
        after: folder.join("after").join(file_name(&after)),
        folder: Some(folder),
    };
    for (version, to) in [(before, &prepared.before), (after, &prepared.after)] {
        let parent = to.parent().unwrap_or(to);
        fs::create_dir_all(parent).map_err(|e| GitError::Specific {
            kind: barrage_git::GitErrorKind::TempWrite,
            message: format!("the copy for the comparison could not be written: {e}"),
            files: Vec::new(),
        })?;
        git.write_contents(&version, to, cancel).await?;
    }
    Ok(prepared)
}

/// The folder up to the first part of `path` with `-diff` in it.
fn diff_in(path: &Path) -> Option<PathBuf> {
    let has = |part: &std::ffi::OsStr| part.to_string_lossy().to_lowercase().contains("-diff");
    path.ancestors()
        .filter(|folder| folder.file_name().is_some_and(has))
        .last()
        .map(Path::to_owned)
}

/// Whether Unreal can be given these paths. Worth asking before a download.
pub fn check_paths(project: &Project, engine: &Engine) -> Result<(), CompareError> {
    match diff_in(&engine.editor()).or_else(|| diff_in(&project.file)) {
        Some(folder) => Err(CompareError::DiffInPath { folder }),
        None => Ok(()),
    }
}

/// Opens both versions in the editor of `project` and leaves it alone. The
/// files stay, because the editor may read them at any time.
pub fn start(project: &Project, engine: &Engine, prepared: Prepared) -> Result<(), CompareError> {
    let args = arguments(project, engine, &prepared)?;
    let home = project.file.parent().unwrap_or(&project.file);
    barrage_process::apart::start_alone(&engine.editor(), &args, home)
        .map_err(|e| CompareError::NotStarted(e.to_string()))?;
    prepared.keep();
    Ok(())
}

/// An editor that this program started.
#[derive(Debug)]
pub struct Running {
    editor: Child,
    prepared: Prepared,
}

impl Running {
    /// Returns when the editor has ended. Its files go then.
    pub fn wait(mut self) {
        let _ = self.editor.wait();
        drop(self.prepared);
    }
}

/// As [`start`], for a program that stays open itself and wants to know when
/// the editor has ended.
pub fn start_and_follow(
    project: &Project,
    engine: &Engine,
    prepared: Prepared,
) -> Result<Running, CompareError> {
    let args = arguments(project, engine, &prepared)?;
    let home = project.file.parent().unwrap_or(&project.file);
    let editor = barrage_process::apart::start_and_follow(&engine.editor(), &args, home)
        .map_err(|e| CompareError::NotStarted(e.to_string()))?;
    Ok(Running { editor, prepared })
}

fn arguments(
    project: &Project,
    engine: &Engine,
    prepared: &Prepared,
) -> Result<[OsString; 4], CompareError> {
    check_paths(project, engine)?;
    // The project first: without one, Unreal may ask for it and compare nothing.
    Ok([
        project.file.clone().into(),
        "-diff".into(),
        prepared.before.clone().into(),
        prepared.after.clone().into(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_diff_is_found_where_it_begins() {
        let found = |path: &str| diff_in(Path::new(path));
        let folder = Path::new("/x/hero-Diff-tests").to_owned();
        assert_eq!(
            found("/x/hero-Diff-tests/Game-diff/A.uproject"),
            Some(folder)
        );
        assert_eq!(found("/x/different/A.uproject"), None);
    }

    #[test]
    fn only_old_folders_of_our_own_go() {
        let all = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let folder = all.path().join(name);
            fs::create_dir(&folder).unwrap();
            folder
        };
        let ours = folder("0123456789abcdef");
        let other = folder("somebody-elses-1");
        remove_older(all.path(), KEPT_FOR);
        assert!(ours.exists());
        std::thread::sleep(Duration::from_millis(50));
        remove_older(all.path(), Duration::ZERO);
        assert!(!ours.exists() && other.exists());
    }
}
