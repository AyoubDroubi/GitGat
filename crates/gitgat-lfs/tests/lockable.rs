#[path = "../../gitgat-git/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use gitgat_core::RepoPath;
use gitgat_git::GitCli;
use gitgat_lfs::{configure_repository, lockable_paths, set_read_only};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn rp(s: &str) -> RepoPath {
    RepoPath::parse(s).unwrap()
}

/// Repo whose `origin/main` marks `*.uasset` lockable, with the work tree's
/// `.gitattributes` then edited to drop it.
fn repo_with_lockable() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitattributes", b"*.uasset lockable\n");
    repo.write("Content/Hero.uasset", b"original\n");
    repo.git(&["add", "--", ".gitattributes", "Content/Hero.uasset"]);
    repo.git(&["commit", "-m", "attrs"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

async fn open(path: &std::path::Path) -> GitCli {
    GitCli::open(path, &CancellationToken::new()).await.unwrap()
}

#[tokio::test]
async fn lockability_comes_from_the_default_branch_not_the_work_tree() {
    let repo = repo_with_lockable();
    repo.write(".gitattributes", b"# lockable removed locally\n");
    let git = open(repo.work.path()).await;
    let cancel = CancellationToken::new();
    let found = lockable_paths(
        &git,
        "origin/main",
        &[rp("Content/Hero.uasset"), rp("README.md")],
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].as_str(), "Content/Hero.uasset");
}

#[tokio::test]
async fn lockability_is_case_insensitive_and_deduplicated() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let cancel = CancellationToken::new();
    let found = lockable_paths(
        &git,
        "origin/main",
        &[
            rp("Content/HERO.UASSET"),
            rp("content/hero.uasset"),
            rp("README.md"),
        ],
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].as_str(), "Content/HERO.UASSET");
}

#[tokio::test]
async fn empty_input_returns_empty() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let found = lockable_paths(&git, "origin/main", &[], &CancellationToken::new())
        .await
        .unwrap();
    assert!(found.is_empty());
}

#[tokio::test]
async fn unusual_names_roundtrip() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let name = "Content/مستوى 1/-Hero \"v2\".uasset";
    let found = lockable_paths(&git, "origin/main", &[rp(name)], &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].as_str(), name);
}

#[tokio::test]
async fn ten_thousand_paths_in_one_invocation_under_five_seconds() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let paths: Vec<RepoPath> = (0..10_000)
        .map(|i| {
            if i % 2 == 0 {
                rp(&format!("Content/Dir{}/Asset{i}.uasset", i % 50))
            } else {
                rp(&format!("Source/Dir{}/File{i}.cpp", i % 50))
            }
        })
        .collect();
    let start = Instant::now();
    let found = lockable_paths(&git, "origin/main", &paths, &CancellationToken::new())
        .await
        .unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(found.len(), 5_000);
    assert!(found.iter().all(|p| p.as_str().ends_with(".uasset")));
}

#[tokio::test]
async fn discard_restores_a_read_only_lockable_file() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let cancel = CancellationToken::new();
    let root = repo.work.path();
    let file = root.join("Content/Hero.uasset");
    let path = rp("Content/Hero.uasset");

    std::fs::write(&file, b"modified\n").unwrap();
    assert!(set_read_only(root, std::slice::from_ref(&path), true).is_empty());
    assert!(std::fs::metadata(&file).unwrap().permissions().readonly());

    git.discard(std::slice::from_ref(&path), &cancel)
        .await
        .unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"original\n");

    // The caller re-applies flags after any checkout/discard.
    assert!(set_read_only(root, std::slice::from_ref(&path), true).is_empty());
    assert!(std::fs::metadata(&file).unwrap().permissions().readonly());

    assert!(set_read_only(root, std::slice::from_ref(&path), false).is_empty());
    assert!(!std::fs::metadata(&file).unwrap().permissions().readonly());
}

#[tokio::test]
async fn set_read_only_skips_missing_files_silently() {
    let repo = TestRepo::new();
    let root = repo.work.path();
    let errors = set_read_only(root, &[rp("Content/Missing.uasset")], true);
    assert!(errors.is_empty());
}

#[tokio::test]
async fn configure_repository_disables_lfs_readonly() {
    let repo = TestRepo::new();
    let git = open(repo.work.path()).await;
    configure_repository(&git, &CancellationToken::new())
        .await
        .unwrap();
    let value = repo.git(&["config", "--local", "--get", "lfs.setlockablereadonly"]);
    assert_eq!(value.trim(), "false");
}
