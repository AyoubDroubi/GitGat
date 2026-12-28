//! One file as an earlier commit had it.

mod support;

use barrage_core::RepoPath;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const DOOR: &str = "Content/مستوى 1/BP [Door].uasset";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

fn read(repo: &TestRepo, path: &str) -> String {
    std::fs::read_to_string(repo.work.path().join(path)).unwrap()
}

/// The first commit has the door under another name.
fn with_two_versions() -> (TestRepo, String) {
    let repo = TestRepo::new();
    repo.git(&["lfs", "install", "--local"]);
    repo.write(
        ".gitattributes",
        b"*.uasset filter=lfs diff=lfs merge=lfs -text\n",
    );
    repo.write("Content/Old.uasset", b"first");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "first"]);
    let first = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["rm", "-q", "Content/Old.uasset"]);
    repo.write(DOOR, b"second");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "second"]);
    (repo, first)
}

#[tokio::test]
async fn an_old_version_stands_in_the_folder_and_can_be_taken_back() {
    let (repo, first) = with_two_versions();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    repo.write("notes.txt", b"staged");
    repo.git(&["add", "notes.txt"]);
    repo.write(DOOR, b"not committed");
    let staged = repo.git(&["ls-files", "--stage"]);

    let (result, kept) = cli
        .put_old_version(&rp(DOOR), &first, &rp("Content/Old.uasset"), &cancel)
        .await;
    result.unwrap();
    assert_eq!(read(&repo, DOOR), "first");
    assert_eq!(repo.git(&["ls-files", "--stage"]), staged);
    assert!(!repo.work.path().join("Content/Old.uasset").exists());
    assert!(!repo.work.path().join(".git/barrage-old-version").exists());

    let left = cli.undo_discard(&kept.unwrap().id).await.unwrap();
    assert!(left.is_empty());
    assert_eq!(read(&repo, DOOR), "not committed");
}

#[tokio::test]
async fn a_version_that_cannot_be_had_changes_nothing() {
    let (repo, first) = with_two_versions();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    // Not in that commit under this name.
    let (result, kept) = cli
        .put_old_version(&rp(DOOR), &first, &rp(DOOR), &cancel)
        .await;
    assert_eq!(result.unwrap_err().kind().as_str(), "invalid_input");
    assert!(kept.is_none());
    // LFS holds it no more, and there is no server.
    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
    let (result, kept) = cli
        .put_old_version(&rp(DOOR), &first, &rp("Content/Old.uasset"), &cancel)
        .await;
    assert!(result.is_err());
    assert!(kept.is_none());
    assert_eq!(read(&repo, DOOR), "second");
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}
