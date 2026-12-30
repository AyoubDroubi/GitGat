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

/// A filter that fails as Git LFS does when it loses a race with another of
/// its processes: on the first run after `.git/raced` was removed, or always.
fn racing_filter(repo: &TestRepo, always: bool) {
    let again = if always {
        "false"
    } else {
        "test -e .git/raced"
    };
    let clean = format!(
        "if {again}; then cat; else : > .git/raced; cat > /dev/null; \
         echo 'Unable to move x/.git/lfs/tmp/1 to x/.git/lfs/objects/ab/cd' >&2; exit 1; fi"
    );
    repo.git(&["config", "filter.lfs.clean", &clean]);
    repo.git(&["config", "filter.lfs.smudge", "cat"]);
    repo.git(&["config", "filter.lfs.required", "true"]);
}

/// Forgets the run before, and says whether there was one.
fn raced_again(repo: &TestRepo) -> bool {
    std::fs::remove_file(repo.work.path().join(".git/raced")).is_ok()
}

#[tokio::test]
async fn stage_status_and_diff_run_again_when_lfs_lost_a_race() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULE);
    racing_filter(&repo, false);
    repo.write("Content/Hero.uasset", b"asset one");
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let hero = rp("Content/Hero.uasset");

    cli.diff_file_with_limit(&hero, false, None, &cancel)
        .await
        .unwrap();
    assert!(raced_again(&repo), "the diff of a new file ran no filter");
    cli.stage(std::slice::from_ref(&hero), &cancel)
        .await
        .unwrap();
    assert!(raced_again(&repo), "stage ran no filter");
    assert_eq!(
        repo.git(&["cat-file", "blob", ":0:Content/Hero.uasset"]),
        "asset one"
    );

    // The same size, so that git has to read the content to know.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    repo.write("Content/Hero.uasset", b"asset two");
    raced_again(&repo);
    cli.status(&cancel).await.unwrap();
    assert!(raced_again(&repo), "status ran no filter");
    cli.diff_file_with_limit(&hero, false, None, &cancel)
        .await
        .unwrap();
    assert!(raced_again(&repo), "the diff ran no filter");
}

#[tokio::test]
async fn a_filter_that_keeps_failing_is_still_an_error() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULE);
    racing_filter(&repo, true);
    repo.write("Content/Hero.uasset", b"asset");
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let err = cli
        .stage(&[rp("Content/Hero.uasset")], &cancel)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("Unable to move"), "{err}");
    assert_eq!(repo.git(&["ls-files", "--", "Content"]), "");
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

/// The large files that the server has.
fn on_the_server(repo: &TestRepo) -> usize {
    fn files(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).map_or(0, |all| {
            all.flatten()
                .map(|e| {
                    if e.path().is_dir() {
                        files(&e.path())
                    } else {
                        1
                    }
                })
                .sum()
        })
    }
    files(&repo.remote.path().join("lfs/objects"))
}

/// LFS does not touch a hook of somebody else. git then pushes the commits
/// without the files, and says that all went well.
#[tokio::test]
async fn a_push_takes_the_large_files_along_beside_an_own_hook() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let own = "#!/bin/sh\n# git lfs pre-push is not here\nexit 0\n";
    repo.write(".git/hooks/pre-push", own.as_bytes());
    repo.write(".gitattributes", RULE);
    repo.write("Hero.uasset", b"asset");

    let said = cli.set_up_lfs(&cancel).await.unwrap_err().to_string();
    assert!(
        said.contains("hooks/pre-push: git lfs pre-push \"$@\""),
        "{said}"
    );
    let hook = std::fs::read_to_string(repo.work.path().join(".git/hooks/pre-push")).unwrap();
    assert_eq!(hook, own);

    cli.stage(&[rp(".gitattributes"), rp("Hero.uasset")], &cancel)
        .await
        .unwrap();
    repo.git(&["commit", "-q", "-m", "asset"]);
    cli.push("main", false, &cancel).await.unwrap();
    assert_eq!(on_the_server(&repo), 1);

    // Nothing is pushed when they cannot be sent. Nobody listens there.
    let before = repo.git(&["ls-remote", "origin", "refs/heads/main"]);
    repo.git(&["config", "lfs.url", "http://127.0.0.1:1/lfs"]);
    repo.git(&["config", "lfs.transfer.maxretries", "1"]);
    repo.write("Hero.uasset", b"asset, not sent");
    repo.git(&["commit", "-q", "-a", "-m", "not sent"]);
    cli.push("main", false, &cancel).await.unwrap_err();
    let after = repo.git(&["ls-remote", "origin", "refs/heads/main"]);
    assert_eq!(after, before);
    assert_eq!(on_the_server(&repo), 1);
    repo.git(&["config", "--unset", "lfs.url"]);
    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);

    // With hooks in a folder that has none for a push, too.
    repo.git(&["config", "core.hooksPath", "no-hooks"]);
    repo.write("Hero.uasset", b"asset, changed");
    repo.git(&["commit", "-q", "-a", "-m", "again"]);
    let _ = std::fs::remove_file(repo.work.path().join("no-hooks/pre-push"));
    cli.push("main", false, &cancel).await.unwrap();
    assert_eq!(on_the_server(&repo), 2);
}
