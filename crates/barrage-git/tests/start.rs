//! A new repository in the folder of an Unreal project.

use std::{fs, path::Path};

use barrage_git::{GitCli, Startable, start, startable};
use tokio_util::sync::CancellationToken;

const NOTHING_THERE: Startable = Startable {
    has_ignore: false,
    has_attributes: false,
};

fn project(root: &Path) {
    fs::write(root.join("Hero.uproject"), "{}").unwrap();
    fs::create_dir_all(root.join("Content")).unwrap();
    fs::write(root.join("Content/A.umap"), "map").unwrap();
    fs::create_dir_all(root.join("Saved")).unwrap();
    fs::write(root.join("Saved/a.sav"), "x").unwrap();
}

#[tokio::test]
async fn a_project_without_git_gets_a_repository_with_its_rules_and_no_commit() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    project(dir.path());
    let found = startable(dir.path(), &cancel).await.unwrap();
    assert_eq!(found, Some(NOTHING_THERE));

    let wrote = start(dir.path(), true, true, &cancel).await.unwrap();
    assert_eq!(wrote, [".gitignore", ".gitattributes"]);
    let git = GitCli::open(dir.path(), &cancel).await.unwrap();
    assert!(git.unprotected(&cancel).await.unwrap().is_empty());
    let new: Vec<String> = git
        .status(&cancel)
        .await
        .unwrap()
        .iter()
        .map(|c| c.path.as_str().to_owned())
        .collect();
    assert!(new.contains(&"Content/A.umap".to_owned()), "{new:?}");
    assert!(!new.iter().any(|p| p.starts_with("Saved")), "{new:?}");

    // There is one now, also for a folder in it.
    assert_eq!(startable(dir.path(), &cancel).await.unwrap(), None);
    let inside = dir.path().join("Content");
    assert_eq!(startable(&inside, &cancel).await.unwrap(), None);
    assert!(start(dir.path(), true, true, &cancel).await.is_err());
}

#[tokio::test]
async fn files_that_are_there_stay_and_other_folders_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    fs::write(dir.path().join("notes.txt"), "x").unwrap();
    assert_eq!(startable(dir.path(), &cancel).await.unwrap(), None);
    assert!(start(dir.path(), true, true, &cancel).await.is_err());
    assert!(!dir.path().join(".git").exists());

    project(dir.path());
    fs::write(dir.path().join(".gitignore"), "mine\n").unwrap();
    let wrote = start(dir.path(), true, false, &cancel).await.unwrap();
    assert!(wrote.is_empty());
    let kept = fs::read_to_string(dir.path().join(".gitignore")).unwrap();
    assert_eq!(kept, "mine\n");
}
