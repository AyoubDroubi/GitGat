//! Git LFS that is not set up: git would take large files itself, for good.

mod support;

use barrage_core::RepoPath;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const RULE: &[u8] = b"# *.png filter=lfs\n*.uasset filter=lfs diff=lfs merge=lfs -text\n";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

#[tokio::test]
async fn an_asset_is_not_staged_until_lfs_is_set_up() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULE);
    repo.write("Content/Hero.uasset", b"asset");
    repo.write("notes.txt", b"text");
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert!(cli.lfs_missing(&cancel).await.unwrap());

    for path in ["Content/Hero.uasset", "Content"] {
        let err = cli.stage(&[rp(path)], &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "lfs_not_set_up", "{path}");
        assert!(err.to_string().contains("Git LFS is not set up"), "{err}");
    }
    assert_eq!(repo.git(&["ls-files", "--", "Content"]), "");
    // What LFS has no part in goes on as before.
    cli.stage(&[rp("notes.txt"), rp(".gitattributes")], &cancel)
        .await
        .unwrap();

    cli.set_up_lfs(&cancel).await.unwrap();
    assert!(!cli.lfs_missing(&cancel).await.unwrap());
    cli.stage(&[rp("Content/Hero.uasset")], &cancel)
        .await
        .unwrap();
    let staged = repo.git(&["cat-file", "blob", ":0:Content/Hero.uasset"]);
    assert!(staged.starts_with("version https://git-lfs"), "{staged}");
}

/// Set up for the person, as Git for Windows does it, and not here.
#[tokio::test]
async fn a_filter_outside_the_repository_counts() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULE);
    repo.git(&["lfs", "install", "--skip-repo"]);
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert!(!cli.lfs_missing(&cancel).await.unwrap());
}

#[tokio::test]
async fn a_repository_without_lfs_rules_misses_nothing() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert!(!cli.lfs_missing(&cancel).await.unwrap());
    repo.write(".gitattributes", b"# *.png filter=lfs\n*.txt text\n");
    assert!(!cli.lfs_missing(&cancel).await.unwrap());
    repo.write("Hero.uasset", b"asset");
    cli.stage(&[rp("Hero.uasset")], &cancel).await.unwrap();
}

#[tokio::test]
async fn rules_in_a_folder_count_and_a_deleted_asset_can_be_staged() {
    let repo = TestRepo::new();
    repo.write("Content/Hero.uasset", b"asset");
    repo.write("Content/.gitattributes", RULE);
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "assets"]);
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert!(cli.lfs_missing(&cancel).await.unwrap());
    std::fs::remove_file(repo.work.path().join("Content/Hero.uasset")).unwrap();
    cli.stage(&[rp("Content/Hero.uasset")], &cancel)
        .await
        .unwrap();
}
