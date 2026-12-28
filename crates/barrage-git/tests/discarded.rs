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

#[tokio::test]
async fn a_new_file_is_put_away_and_comes_back() {
    let repo = edited();
    repo.write("Content/New map.umap", b"only\0here");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let new = [rp("Content/New map.umap")];
    let (result, kept) = cli.put_away(&new, &cancel).await;
    result.unwrap();
    let kept = kept.expect("something to take back");
    assert_eq!(kept.files, 1);
    assert!(!repo.work.path().join("Content/New map.umap").exists());
    assert!(cli.undo_discard(&kept.id).await.unwrap().is_empty());
    assert_eq!(read(&repo, "Content/New map.umap"), b"only\0here");
}

/// Only files that git does not know, one by one: never a folder.
#[tokio::test]
async fn only_new_files_are_put_away() {
    let repo = edited();
    repo.write("new/a.txt", b"a");
    repo.write("staged.txt", b"s");
    repo.git(&["add", "staged.txt"]);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    for path in [HERO, "new", "staged.txt", "nowhere.txt"] {
        let (result, kept) = cli.put_away(&[rp("new/a.txt"), rp(path)], &cancel).await;
        assert_eq!(
            result.unwrap_err().kind().as_str(),
            "invalid_input",
            "{path}"
        );
        assert_eq!(kept, None);
    }
    assert_eq!(read(&repo, "new/a.txt"), b"a");
    assert_eq!(read(&repo, "staged.txt"), b"s");
    assert_eq!(kept_folders(&repo), 0);
}

#[tokio::test]
async fn what_is_kept_is_listed_the_latest_first() {
    let repo = edited();
    let cli = repo.cli().await;
    assert!(cli.kept().await.unwrap().is_empty());
    let first = discard(&repo, &[rp(HERO)]).await;
    let second = discard(&repo, &[rp("empty"), rp("gone")]).await;
    // A folder that cannot be read is left out, not an error.
    repo.write(".git/barrage-discarded/7/list", b"half");
    let kept = cli.kept().await.unwrap();
    let ids: Vec<&str> = kept.iter().map(|k| k.id.as_str()).collect();
    assert_eq!(ids, [second.id.as_str(), first.id.as_str()]);
    assert_eq!(kept[0].files, ["empty", "gone"]);
    assert_eq!(kept[1].files, [HERO]);
    assert_eq!(kept[1].time.to_string(), first.id);
}

/// The version of now is kept as well, so nothing is lost either way.
#[tokio::test]
async fn an_older_version_can_replace_a_newer_one() {
    let repo = edited();
    let cli = repo.cli().await;
    let old = discard(&repo, &[rp(HERO)]).await;
    repo.write(HERO, b"newer work");
    assert_eq!(cli.undo_discard(&old.id).await.unwrap(), [rp(HERO)]);
    let (result, newer) = cli.undo_discard_over(&old.id).await;
    result.unwrap();
    let newer = newer.unwrap();
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
    assert!(cli.undo_discard(&newer.id).await.unwrap().is_empty());
    assert_eq!(read(&repo, HERO), b"newer work");
}

fn set_read_only(repo: &TestRepo, path: &str) {
    let file = repo.work.path().join(path);
    let mut permissions = std::fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
}

/// git-lfs makes a lockable asset read-only when it writes it.
#[tokio::test]
async fn a_read_only_file_in_the_place_does_not_stop_an_undo() {
    let repo = edited();
    let cli = repo.cli().await;
    let kept = discard(&repo, &all()).await;
    set_read_only(&repo, HERO);
    set_read_only(&repo, "gone");
    assert!(cli.undo_discard(&kept.id).await.unwrap().is_empty());
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
    assert!(!repo.work.path().join("gone").exists());
}

/// One of two files is held: the other one is replaced, and its newer version
/// has to be found again.
#[cfg(windows)]
#[tokio::test]
async fn a_newer_version_is_named_also_when_another_file_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let repo = edited();
    let cli = repo.cli().await;
    let old = discard(&repo, &[rp(HERO), rp("empty")]).await;
    repo.write(HERO, b"newer work");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(repo.work.path().join("empty"))
        .unwrap();
    let (result, newer) = cli.undo_discard_over(&old.id).await;
    assert_eq!(result.unwrap_err().kind().as_str(), "files_in_use");
    drop(held);
    assert_eq!(read(&repo, HERO), b"my\r\nwork\0");
    let left = cli.undo_discard(&newer.unwrap().id).await.unwrap();
    assert!(left.is_empty());
    assert_eq!(read(&repo, HERO), b"newer work");
}

#[tokio::test]
async fn what_is_too_old_goes_without_another_discard() {
    let repo = edited();
    let cli = repo.cli().await;
    let kept = discard(&repo, &[rp(HERO)]).await;
    let all = repo.work.path().join(".git/barrage-discarded");
    // Of 1970.
    std::fs::create_dir(all.join("7")).unwrap();
    cli.clean_kept().await;
    assert!(!all.join("7").exists());
    assert!(all.join(&kept.id).exists());
}
