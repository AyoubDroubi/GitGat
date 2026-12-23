mod support;

use barrage_core::ChangeKind;
use barrage_git::{GitCli, GitError};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

// NTFS forbids `"` in file names, so Windows uses a quote-free name here;
// the parser unit tests cover the quoted form on every platform.
#[cfg(windows)]
const HERO: &str = "Content/مستوى 1/-Hero v2.uasset";
#[cfg(not(windows))]
const HERO: &str = "Content/مستوى 1/-Hero \"v2\".uasset";

#[tokio::test]
async fn open_rejects_non_repository() {
    let dir = tempfile::tempdir().unwrap();
    let err = GitCli::open(dir.path(), &CancellationToken::new())
        .await
        .unwrap_err();
    match &err {
        GitError::NotARepository { detail, .. } => assert!(!detail.is_empty(), "{err:?}"),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn open_resolves_toplevel_from_subdirectory() {
    let repo = TestRepo::new();
    repo.write("sub/dir/file.txt", b"x");
    let cli = GitCli::open(&repo.work.path().join("sub/dir"), &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        cli.root().canonicalize().unwrap(),
        repo.work.path().canonicalize().unwrap()
    );
}

#[tokio::test]
async fn open_reports_the_common_dir_of_a_linked_worktree() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let main = GitCli::open(repo.work.path(), &cancel).await.unwrap();
    assert_eq!(main.common_dir(), main.git_dir());

    let holder = tempfile::tempdir().unwrap();
    let wt = holder.path().join("wt");
    repo.git(&["worktree", "add", "-b", "wt-branch", wt.to_str().unwrap()]);
    let linked = GitCli::open(&wt, &cancel).await.unwrap();
    let canon = |p: &std::path::Path| p.canonicalize().unwrap();
    assert_eq!(
        canon(linked.common_dir()),
        canon(&repo.work.path().join(".git"))
    );
    assert_ne!(canon(linked.git_dir()), canon(linked.common_dir()));
}

#[tokio::test]
async fn status_reports_untracked_and_modified_with_exact_paths() {
    let repo = TestRepo::new();
    repo.write(HERO, b"binary");
    repo.write("README.md", b"# changed\n");

    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let changes = cli.status(&cancel).await.unwrap();

    assert_eq!(changes.len(), 2, "{changes:?}");
    let hero = changes.iter().find(|c| c.path.as_str() == HERO).unwrap();
    assert_eq!(hero.unstaged, Some(ChangeKind::Untracked));
    assert_eq!(hero.staged, None);
    let readme = changes
        .iter()
        .find(|c| c.path.as_str() == "README.md")
        .unwrap();
    assert_eq!(readme.unstaged, Some(ChangeKind::Modified));
    assert_eq!(readme.staged, None);
}

#[tokio::test]
async fn status_reports_staged_rename() {
    let repo = TestRepo::new();
    repo.git(&["mv", "README.md", "GUIDE.md"]);
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    let changes = cli.status(&cancel).await.unwrap();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].path.as_str(), "GUIDE.md");
    match &changes[0].staged {
        Some(ChangeKind::Renamed { from }) => assert_eq!(from.as_str(), "README.md"),
        other => panic!("unexpected {other:?}"),
    }
}
