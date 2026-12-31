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

/// The rules are not in the last commit any more, but the files are in one
/// that goes to the server with it.
#[tokio::test]
async fn a_push_takes_the_large_files_of_earlier_commits_and_of_own_rules() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    repo.git(&["lfs", "install", "--local", "--skip-repo"]);
    repo.write(".git/hooks/pre-push", b"#!/bin/sh\nexit 0\n");
    repo.write(".gitattributes", RULE);
    repo.write("Hero.uasset", b"asset");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "asset"]);
    repo.git(&["rm", "-q", "Hero.uasset", ".gitattributes"]);
    repo.git(&["commit", "-q", "-m", "without"]);
    cli.push("main", false, &cancel).await.unwrap();
    assert_eq!(on_the_server(&repo), 1);

    let own = repo.work.path().join(".git/info/attributes");
    let of_the_person = repo.home().join("my-attributes");
    let value = of_the_person.to_str().unwrap().replace('\\', "/");
    repo.git(&["config", "core.attributesFile", &value]);
    for (i, file) in [own, of_the_person].iter().enumerate() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, RULE).unwrap();
        repo.write("Other.uasset", format!("asset {i}").as_bytes());
        repo.git(&["add", "Other.uasset"]);
        repo.git(&["commit", "-q", "-m", "own rules"]);
        cli.push("main", false, &cancel).await.unwrap();
        assert_eq!(on_the_server(&repo), 2 + i);
        std::fs::remove_file(file).unwrap();
    }
}

/// Git LFS is installed and has no filter here. The commit was made before that.
#[tokio::test]
async fn a_push_without_the_filter_takes_the_large_files_or_sends_nothing() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let clean = "filter.lfs.clean";
    repo.git(&["config", clean, "git-lfs clean -- %f"]);
    repo.write(".gitattributes", RULE);
    repo.write("Hero.uasset", b"asset");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "asset"]);
    repo.git(&["config", "--unset", clean]);
    assert!(!cli.lfs_ready(&cancel).await.unwrap());
    cli.push("main", false, &cancel).await.unwrap();
    assert_eq!(on_the_server(&repo), 1);

    // Without a new pointer, LFS has no part in it, also when it can't be reached.
    repo.git(&["config", "lfs.url", "http://127.0.0.1:1/lfs"]);
    repo.git(&["config", "lfs.transfer.maxretries", "1"]);
    repo.write("notes.txt", b"text");
    repo.git(&["add", "notes.txt"]);
    repo.git(&["commit", "-q", "-m", "text"]);
    cli.push("main", false, &cancel).await.unwrap();
    repo.git(&["config", "--unset", "lfs.url"]);

    // The file is neither here nor there: the pointer stays here, too.
    repo.git(&["config", clean, "git-lfs clean -- %f"]);
    repo.write("Hero.uasset", b"asset, lost");
    repo.git(&["commit", "-q", "-a", "-m", "lost"]);
    repo.git(&["config", "--unset", clean]);
    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
    let before = repo.git(&["ls-remote", "origin", "refs/heads/main"]);
    cli.push("main", false, &cancel).await.unwrap_err();
    let after = repo.git(&["ls-remote", "origin", "refs/heads/main"]);
    assert_eq!(after, before);
}

#[tokio::test]
async fn an_asset_that_did_not_arrive_is_named_and_downloaded() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    cli.set_up_lfs(&cancel).await.unwrap();
    repo.write(".gitattributes", RULE);
    repo.write("Content/Hero.uasset", b"asset");
    repo.write("Content/Door.uasset", b"another asset");
    repo.write("Content/[a] b.uasset", b"with brackets");
    repo.write("Top.uasset", b"at the top");
    repo.write("Content/Top.uasset", b"deleted here");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "assets"]);
    repo.git(&["push"]);
    assert!(cli.missing_assets(&cancel).await.unwrap().is_empty());

    // As after a download that was skipped or failed.
    let small = |path: &str| {
        let text = repo.git(&["cat-file", "blob", &format!("HEAD:{path}")]);
        repo.write(path, text.as_bytes());
        text
    };
    let hero = small("Content/Hero.uasset");
    small("Content/Door.uasset");
    small("Content/[a] b.uasset");
    small("Top.uasset");
    let deleted = repo.work.path().join("Content/Top.uasset");
    std::fs::remove_file(&deleted).unwrap();
    // A text about LFS is no asset.
    repo.write("notes.txt", hero.as_bytes());
    repo.git(&["add", "notes.txt"]);
    let local = repo.work.path().join(".git/lfs/objects");
    std::fs::remove_dir_all(&local).unwrap();
    let missing = cli.missing_assets(&cancel).await.unwrap();
    let all = [
        "Content/Door.uasset",
        "Content/Hero.uasset",
        "Content/[a] b.uasset",
        "Top.uasset",
    ];
    assert_eq!(missing, all);

    // The server lost one of the two.
    let oid = hero.lines().find_map(|l| l.strip_prefix("oid sha256:"));
    let oid = oid.unwrap();
    let stored = repo.remote.path().join("lfs/objects");
    std::fs::remove_file(stored.join(&oid[..2]).join(&oid[2..4]).join(oid)).unwrap();
    let lacking = cli.download_missing(&cancel).await.unwrap();
    assert_eq!(lacking, ["Content/Hero.uasset"]);
    let door = std::fs::read(repo.work.path().join("Content/Door.uasset")).unwrap();
    assert_eq!(door, b"another asset");
    let read = |path: &str| std::fs::read(repo.work.path().join(path)).unwrap();
    assert_eq!(read("Content/[a] b.uasset"), b"with brackets");
    assert_eq!(read("Top.uasset"), b"at the top");
    assert!(
        !deleted.exists(),
        "a file that the person deleted came back"
    );
}

/// Two versions of an asset on the server, the first one in the folder.
fn behind_by_an_asset() -> TestRepo {
    let repo = TestRepo::new();
    repo.git(&["lfs", "install"]);
    repo.write(".gitattributes", RULE);
    for version in ["one", "two"] {
        repo.write("Hero.uasset", version.as_bytes());
        repo.write("notes.txt", version.as_bytes());
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-q", "-m", version]);
        repo.git(&["push", "-q", "origin", "main"]);
    }
    repo.git(&["reset", "-q", "--hard", "HEAD~1"]);
    // As on a computer that never had the second one.
    std::fs::remove_dir_all(repo.work.path().join(".git/lfs/objects")).unwrap();
    repo
}

fn content(repo: &TestRepo, name: &str) -> String {
    std::fs::read_to_string(repo.work.path().join(name)).unwrap()
}

#[tokio::test]
async fn a_pull_or_switch_whose_assets_do_not_arrive_changes_nothing() {
    let repo = behind_by_an_asset();
    repo.git(&["branch", "side", "origin/main"]);
    // Nobody listens there.
    repo.git(&["config", "lfs.url", "http://127.0.0.1:1/lfs"]);
    repo.git(&["config", "lfs.transfer.maxretries", "1"]);
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    let pull = cli.pull(&cancel).await.unwrap_err();
    let switch = cli.switch("side", &cancel).await.unwrap_err();
    for error in [pull, switch] {
        assert_eq!(error.kind().as_str(), "remote_unavailable", "{error}");
    }
    assert_eq!(content(&repo, "Hero.uasset"), "one");
    assert_eq!(content(&repo, "notes.txt"), "one");
    assert_eq!(repo.git(&["status", "--porcelain"]), "");

    repo.git(&["config", "--unset", "lfs.url"]);
    cli.pull(&cancel).await.unwrap();
    assert_eq!(content(&repo, "Hero.uasset"), "two");
}

/// Otherwise nobody could pull until somebody finds the lost file.
#[tokio::test]
async fn an_asset_that_the_server_lacks_does_not_hold_back_the_rest_of_a_pull() {
    let repo = behind_by_an_asset();
    std::fs::remove_dir_all(repo.remote.path().join("lfs/objects")).unwrap();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    cli.pull(&cancel).await.unwrap();
    assert_eq!(content(&repo, "notes.txt"), "two");
    assert_eq!(cli.missing_assets(&cancel).await.unwrap(), ["Hero.uasset"]);
}
