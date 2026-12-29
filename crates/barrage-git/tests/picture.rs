//! The versions of a picture.

mod support;

use barrage_core::RepoPath;
use barrage_git::{GitErrorKind, Picture, PictureAt};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const HEAD: &[u8] = b"\x89PNG\r\n\x1a\n";

fn png(what: &str) -> Vec<u8> {
    [HEAD, what.as_bytes()].concat()
}

fn here(what: &str) -> Picture {
    Picture::Here {
        kind: "image/png",
        bytes: png(what),
    }
}

#[tokio::test]
async fn every_place_has_its_own_version() {
    let repo = TestRepo::new();
    let path = RepoPath::parse("Art/Stone.png").unwrap();
    repo.write("Art/Stone.png", &png("first"));
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "first"]);
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.write("Art/Stone.png", &png("staged"));
    repo.git(&["add", "-A"]);
    repo.write("Art/Stone.png", &png("now"));
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    for (at, wanted) in [
        ("folder", here("now")),
        ("index", here("staged")),
        ("HEAD", here("first")),
        (&id, here("first")),
        (&format!("{id}^"), Picture::None),
    ] {
        let at = PictureAt::parse(at).unwrap();
        assert_eq!(
            cli.picture(&path, &at, &cancel).await.unwrap(),
            wanted,
            "{at:?}"
        );
    }
    repo.write("Art/Stone.png", b"no picture");
    assert_eq!(
        cli.picture(&path, &PictureAt::Folder, &cancel)
            .await
            .unwrap(),
        Picture::Other(10)
    );
}

#[tokio::test]
async fn what_cannot_be_read_is_not_said_to_be_deleted() {
    let repo = TestRepo::new();
    let path = RepoPath::parse("Art/Stone.png").unwrap();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let at = PictureAt::parse("HEAD").unwrap();
    // Before the first commit nothing is wrong.
    let nothing = cli.picture(&path, &at, &cancel).await.unwrap();
    assert_eq!(nothing, Picture::None);
    repo.write("Art/Stone.png", &png("first"));
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "first"]);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        let file = repo.work.path().join("Art/Stone.png");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(file)
            .unwrap();
        cli.picture(&path, &PictureAt::Folder, &cancel)
            .await
            .unwrap_err();
        drop(held);
    }
    std::fs::remove_file(repo.work.path().join("Art/Stone.png")).unwrap();
    assert_eq!(
        cli.picture(&path, &PictureAt::Folder, &cancel)
            .await
            .unwrap(),
        Picture::None
    );

    // Git has lost the content, a folder, the commit, or the one before.
    repo.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let id = |name: &str| repo.git(&["rev-parse", name]).trim().to_owned();
    let (second, first) = (id("HEAD"), id("HEAD^"));
    let before = format!("{second}^");
    let cases = [
        (
            id("HEAD:Art/Stone.png"),
            vec!["HEAD", second.as_str(), before.as_str()],
        ),
        (
            id("HEAD:Art"),
            vec!["HEAD", second.as_str(), before.as_str()],
        ),
        (
            second.clone(),
            vec!["HEAD", second.as_str(), before.as_str()],
        ),
        (first.clone(), vec![first.as_str(), before.as_str()]),
    ];
    for (lost, asked) in cases {
        let (folder, name) = lost.split_at(2);
        let objects = repo.work.path().join(".git/objects");
        let (object, away) = (objects.join(folder).join(name), repo.home().join("lost"));
        std::fs::rename(&object, &away).unwrap();
        for at in asked {
            let place = PictureAt::parse(at).unwrap();
            let answer = cli.picture(&path, &place, &cancel).await;
            assert!(answer.is_err(), "{at} without {lost}: {answer:?}");
        }
        std::fs::rename(&away, &object).unwrap();
    }
    let place = PictureAt::parse(&format!("{first}^")).unwrap();
    let answer = cli.picture(&path, &place, &cancel).await.unwrap();
    assert_eq!(answer, Picture::None);
}

#[tokio::test]
async fn in_a_conflict_the_version_before_is_ours() {
    let repo = TestRepo::new();
    let path = RepoPath::parse("Stone.png").unwrap();
    let commit = |what: &str| {
        repo.write("Stone.png", &png(what));
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", what]);
    };
    commit("first");
    repo.git(&["switch", "-q", "-c", "theirs"]);
    commit("theirs");
    repo.git(&["switch", "-q", "main"]);
    commit("ours");
    let merge = std::process::Command::new("git")
        .args(["merge", "-q", "theirs"])
        .current_dir(repo.work.path())
        .envs(support::hermetic_env(repo.home()))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert_eq!(
        cli.picture(&path, &PictureAt::Index, &cancel)
            .await
            .unwrap(),
        here("ours")
    );
}

#[tokio::test]
async fn a_version_in_lfs_is_shown_when_it_is_here_and_downloaded_when_asked() {
    let repo = TestRepo::new();
    let path = RepoPath::parse("Stone.png").unwrap();
    repo.git(&["lfs", "install"]);
    repo.write(
        ".gitattributes",
        b"*.png filter=lfs diff=lfs merge=lfs -text\n",
    );
    repo.write("Stone.png", &png("first"));
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-q", "-m", "first"]);
    repo.git(&["push", "-q", "origin", "main"]);
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let at = PictureAt::parse("HEAD").unwrap();
    assert_eq!(
        cli.picture(&path, &at, &cancel).await.unwrap(),
        here("first")
    );

    // git-lfs would answer with the pointer, and say that all went well.
    repo.git(&["config", "lfs.fetchexclude", "*"]);
    repo.git(&["config", "lfs.skipdownloaderrors", "true"]);
    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
    repo.write("Stone.png", &png("now"));
    let size = png("first").len() as u64;
    assert_eq!(
        cli.picture(&path, &at, &cancel).await.unwrap(),
        Picture::NotHere(size)
    );
    cli.fetch_picture(&path, &at, &cancel).await.unwrap();
    assert_eq!(
        cli.picture(&path, &at, &cancel).await.unwrap(),
        here("first")
    );
    assert_eq!(
        std::fs::read(repo.work.path().join("Stone.png")).unwrap(),
        png("now")
    );
    cli.fetch_picture(&path, &PictureAt::Folder, &cancel)
        .await
        .unwrap_err();

    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
    std::fs::remove_dir_all(repo.remote.path().join("lfs/objects")).unwrap();
    let error = cli.fetch_picture(&path, &at, &cancel).await.unwrap_err();
    assert_eq!(error.kind(), GitErrorKind::LfsNotOnServer);
}
