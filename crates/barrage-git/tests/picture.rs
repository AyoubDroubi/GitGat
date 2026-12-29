//! The versions of a picture.

mod support;

use barrage_core::RepoPath;
use barrage_git::{Picture, PictureAt};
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
}
