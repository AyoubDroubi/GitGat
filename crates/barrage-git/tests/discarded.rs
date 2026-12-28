//! A discard that can be taken back.

mod support;

use barrage_core::RepoPath;
use barrage_git::Discarded;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

const HERO: &str = "Content/مستوى 1/Hero v2.uasset";

fn rp(path: &str) -> RepoPath {
    RepoPath::parse(path).unwrap()
}

fn read(repo: &TestRepo, path: &str) -> Vec<u8> {
    std::fs::read(repo.work.path().join(path)).unwrap()
}

fn kept_folders(repo: &TestRepo) -> usize {
    std::fs::read_dir(repo.work.path().join(".git/barrage-discarded")).map_or(0, |f| f.count())
}

/// Committed: the hero, an empty file and `gone`. Then all three are changed.
fn edited() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(HERO, b"one");
    repo.write("empty", b"text");
    repo.write("gone", b"text");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "files"]);
    repo.write(HERO, b"my\r\nwork\0");
    repo.write("empty", b"");
    std::fs::remove_file(repo.work.path().join("gone")).unwrap();
    repo
}

fn all() -> Vec<RepoPath> {
    vec![rp(HERO), rp("empty"), rp("gone")]
}

async fn discard(repo: &TestRepo, paths: &[RepoPath]) -> Discarded {
    let cli = repo.cli().await;
    let (result, kept) = cli.discard_kept(paths, &CancellationToken::new()).await;
    result.unwrap();
    kept.expect("something to take back")
}

#[tokio::test]
async fn undo_brings_back_every_byte_and_every_deletion() {
    let repo = edited();
    let cli = repo.cli().await;
    let kept = discard(&repo, &all()).await;
    assert_eq!(kept.files, 3);
    assert_eq!(read(&repo, HERO), b"one");
    assert_eq!(read(&repo, "gone"), b"text");
    assert!(cli.undo_discard(&kept.id).await.unwrap().is_empty());
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
    assert_eq!(read(&repo, "empty"), b"");
    assert!(!repo.work.path().join("gone").exists());
    assert_eq!(kept_folders(&repo), 0);
    // git sees them again, and there is nothing to bring back twice.
    let cancel = CancellationToken::new();
    assert_eq!(cli.status(&cancel).await.unwrap().len(), 3);
    assert!(cli.undo_discard(&kept.id).await.is_err());
}

#[tokio::test]
async fn undo_leaves_what_somebody_changed_since() {
    let repo = edited();
    let cli = repo.cli().await;
    let kept = discard(&repo, &all()).await;
    repo.write(HERO, b"newer work");
    std::fs::remove_file(repo.work.path().join("empty")).unwrap();
    let left = cli.undo_discard(&kept.id).await.unwrap();
    assert_eq!(left, [rp(HERO), rp("empty")]);
    assert_eq!(read(&repo, HERO), b"newer work");
    assert!(!repo.work.path().join("empty").exists());
    assert!(!repo.work.path().join("gone").exists());
    // The first version is still kept.
    assert_eq!(kept_folders(&repo), 1);
}

#[tokio::test]
async fn a_refused_discard_keeps_nothing() {
    let repo = edited();
    repo.write("new.txt", b"new");
    let cli = repo.cli().await;
    let paths = [rp(HERO), rp("new.txt")];
    let (result, kept) = cli.discard_kept(&paths, &CancellationToken::new()).await;
    assert_eq!(result.unwrap_err().kind().as_str(), "untracked_discard");
    assert_eq!(kept, None);
    assert_eq!(kept_folders(&repo), 0);
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
}

#[tokio::test]
async fn nothing_is_discarded_when_no_copy_can_be_kept() {
    let repo = edited();
    repo.write(
        ".git/barrage-discarded",
        b"a file where the folder should be",
    );
    let cli = repo.cli().await;
    let (result, kept) = cli.discard_kept(&all(), &CancellationToken::new()).await;
    assert!(result.is_err());
    assert_eq!(kept, None);
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
}

#[tokio::test]
async fn undo_takes_no_name_that_leads_elsewhere() {
    let repo = edited();
    let cli = repo.cli().await;
    for id in ["", "..", "../hooks", "1/../2", "C:"] {
        let err = cli.undo_discard(id).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "invalid_input", "{id}");
    }
}

/// A program holds one of two files: the other is discarded, and only that one
/// is there to come back.
#[cfg(windows)]
#[tokio::test]
async fn a_file_in_use_stays_and_the_others_can_come_back() {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ_AND_WRITE: u32 = 3;
    let repo = edited();
    let cli = repo.cli().await;
    let hold = |path: &str| {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_AND_WRITE)
            .open(repo.work.path().join(path))
            .unwrap()
    };
    let held = hold(HERO);
    let paths = [rp(HERO), rp("empty")];
    let (result, kept) = cli.discard_kept(&paths, &CancellationToken::new()).await;
    assert_eq!(result.unwrap_err().kind().as_str(), "files_in_use");
    let kept = kept.expect("the other file");
    assert_eq!(kept.files, 1);
    assert_eq!(read(&repo, "empty"), b"text");
    drop(held);
    // Held while it should come back: said, and it can be tried again.
    let held = hold("empty");
    let err = cli.undo_discard(&kept.id).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "files_in_use");
    assert_eq!(read(&repo, "empty"), b"text");
    drop(held);
    assert!(cli.undo_discard(&kept.id).await.unwrap().is_empty());
    assert_eq!(read(&repo, "empty"), b"");
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
}
