//! A clone into a new folder.

mod support;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use barrage_git::{GitCli, GitErrorKind, Lacks, NewClone, OnProgress, Step};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const RULE: &[u8] = b"*.uasset filter=lfs diff=lfs merge=lfs -text lockable\n";

fn clone_to(repo: &TestRepo, address: &str, folder: &Path, on_progress: OnProgress) -> NewClone {
    NewClone {
        address: address.to_owned(),
        folder: folder.to_owned(),
        env: support::hermetic_env(repo.home()),
        on_progress,
    }
}

fn server(repo: &TestRepo) -> String {
    repo.remote.path().to_str().unwrap().to_owned()
}

fn names(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

/// A server with an asset in Git LFS.
fn with_asset() -> TestRepo {
    let repo = TestRepo::new();
    repo.git(&["lfs", "install"]);
    repo.write(".gitattributes", RULE);
    repo.write("Hero.uasset", b"the asset itself");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "asset"]);
    repo.git(&["push", "-q", "origin", "main"]);
    repo
}

#[tokio::test]
async fn a_clone_has_the_files_and_the_assets_and_says_how_far_it_is() {
    let repo = with_asset();
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("My Game");
    let heard = Arc::new(Mutex::new(Vec::new()));
    let into = heard.clone();
    let on = OnProgress::new(move |p| into.lock().unwrap().push(p.step));
    let cancel = CancellationToken::new();
    let lacks = clone_to(&repo, &server(&repo), &folder, on)
        .run(&cancel)
        .await
        .unwrap();
    assert!(
        lacks.files.is_empty() && lacks.failed.is_none(),
        "{lacks:?}"
    );
    assert_eq!(
        fs::read(folder.join("Hero.uasset")).unwrap(),
        b"the asset itself"
    );
    assert!(
        !fs::metadata(folder.join("Hero.uasset"))
            .unwrap()
            .permissions()
            .readonly()
    );
    assert_eq!(fs::read(folder.join("README.md")).unwrap(), b"# test\n");
    let git = GitCli::open(&folder, &cancel).await.unwrap();
    assert!(git.status(&cancel).await.unwrap().is_empty());
    let heard = heard.lock().unwrap();
    assert!(heard.contains(&Step::ReceivingAssets), "{heard:?}");
}

/// The rest of the project is worth keeping.
#[tokio::test]
async fn an_asset_that_the_server_lacks_is_named_and_the_clone_stays() {
    let repo = with_asset();
    fs::remove_dir_all(repo.remote.path().join("lfs/objects")).unwrap();
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("Game");
    let Lacks { files, .. } = clone_to(&repo, &server(&repo), &folder, OnProgress::new(|_| ()))
        .run(&CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(files, ["Hero.uasset"]);
    assert!(folder.join("README.md").exists());
}

#[tokio::test]
async fn a_clone_that_fails_or_is_cancelled_leaves_nothing() {
    let repo = TestRepo::new();
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("Game");
    let nowhere = place.path().join("no-server.git");
    let cancel = CancellationToken::new();
    let quiet = || OnProgress::new(|_| ());
    clone_to(&repo, nowhere.to_str().unwrap(), &folder, quiet())
        .run(&cancel)
        .await
        .unwrap_err();
    assert_eq!(names(place.path()), Vec::<PathBuf>::new());

    // In the middle: as soon as git says something.
    let stop = cancel.clone();
    let on = OnProgress::new(move |_| stop.cancel());
    // Over `file://`, because git copies a plain folder without a word.
    let address = format!(
        "file:///{}",
        server(&repo).replace('\\', "/").trim_start_matches('/')
    );
    let error = clone_to(&repo, &address, &folder, on)
        .run(&cancel)
        .await
        .unwrap_err();
    assert!(
        matches!(
            error.kind(),
            GitErrorKind::Cancelled | GitErrorKind::Interrupted
        ),
        "{error}"
    );
    assert_eq!(names(place.path()), Vec::<PathBuf>::new());
}

/// Nothing that was there before is written to or deleted.
#[tokio::test]
async fn a_folder_that_is_there_stays_as_it_is() {
    let repo = TestRepo::new();
    let place = tempfile::tempdir().unwrap();
    let folder = place.path().join("Game");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("mine.txt"), "mine").unwrap();
    let cancel = CancellationToken::new();
    let run = async |address: &str, folder: &Path| {
        clone_to(&repo, address, folder, OnProgress::new(|_| ()))
            .run(&cancel)
            .await
            .unwrap_err()
            .to_string()
    };
    assert!(
        run(&server(&repo), &folder)
            .await
            .contains("is there already")
    );
    assert_eq!(names(&folder), [folder.join("mine.txt")]);

    let new = place.path().join("New");
    assert!(
        run("https://me:word@example.invalid/a.git", &new)
            .await
            .contains("password")
    );
    assert!(run(" ", &new).await.contains("empty"));
    assert!(
        run(&server(&repo), &new.join("deeper"))
            .await
            .contains("no folder")
    );
    assert!(
        run(&server(&repo), Path::new("Game"))
            .await
            .contains("whole path")
    );
    assert!(!new.exists());
}
