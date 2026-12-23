mod support;

use barrage_core::{ChangeKind, RepoPath};
use barrage_git::{GitCli, GitError};
use barrage_process::ProcessError;
use support::TestRepo;
use tokio_util::sync::CancellationToken;

// NTFS forbids `"` in file names, so Windows uses a quote-free name here.
#[cfg(windows)]
const HERO: &str = "Content/مستوى 1/-Hero v2.uasset";
#[cfg(not(windows))]
const HERO: &str = "Content/مستوى 1/-Hero \"v2\".uasset";

fn rp(s: &str) -> RepoPath {
    RepoPath::parse(s).unwrap()
}

async fn open(repo: &TestRepo) -> (GitCli, CancellationToken) {
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    (cli, cancel)
}

#[tokio::test]
async fn stage_then_unstage_flips_staged_state() {
    let repo = TestRepo::new();
    repo.write(HERO, b"binary");
    let (cli, cancel) = open(&repo).await;

    cli.stage(&[rp(HERO)], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    let hero = changes.iter().find(|c| c.path.as_str() == HERO).unwrap();
    assert_eq!(hero.staged, Some(ChangeKind::Added));

    cli.unstage(&[rp(HERO)], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    let hero = changes.iter().find(|c| c.path.as_str() == HERO).unwrap();
    assert_eq!(hero.staged, None);
    assert_eq!(hero.unstaged, Some(ChangeKind::Untracked));
}

#[tokio::test]
async fn stage_and_unstage_deleted_tracked_file() {
    let repo = TestRepo::new();
    std::fs::remove_file(repo.work.path().join("README.md")).unwrap();
    let (cli, cancel) = open(&repo).await;

    cli.stage(&[rp("README.md")], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    assert_eq!(changes[0].staged, Some(ChangeKind::Deleted));

    cli.unstage(&[rp("README.md")], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    assert_eq!(changes[0].staged, None);
    assert_eq!(changes[0].unstaged, Some(ChangeKind::Deleted));
}

#[tokio::test]
async fn stage_three_thousand_files_in_one_call() {
    let repo = TestRepo::new();
    let mut paths = Vec::new();
    for i in 0..3000 {
        let rel = format!("bulk/a_rather_long_directory_name_to_inflate_argv/file_{i:05}.txt");
        repo.write(&rel, b"x");
        paths.push(rp(&rel));
    }
    let (cli, cancel) = open(&repo).await;
    cli.stage(&paths, &cancel).await.unwrap();
    let staged = cli
        .status(&cancel)
        .await
        .unwrap()
        .iter()
        .filter(|c| c.staged == Some(ChangeKind::Added))
        .count();
    assert_eq!(staged, 3000);
    cli.unstage(&paths, &cancel).await.unwrap();
    let staged = cli
        .status(&cancel)
        .await
        .unwrap()
        .iter()
        .filter(|c| c.staged.is_some())
        .count();
    assert_eq!(staged, 0);
}

#[tokio::test]
async fn commit_returns_full_sha_and_preserves_message() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    let (cli, cancel) = open(&repo).await;
    cli.stage(&[rp("a.txt")], &cancel).await.unwrap();

    let sha = cli.commit("feat: x\n\nbody", &cancel).await.unwrap();
    assert_eq!(sha.len(), 40, "{sha}");
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), sha);
    assert_eq!(
        repo.git(&["log", "-1", "--format=%B"]).trim_end(),
        "feat: x\n\nbody"
    );
}

#[tokio::test]
async fn cancelled_stage_reports_interrupted_and_the_index_lock_state() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    let (cli, _) = open(&repo).await;
    let cancel = CancellationToken::new();
    cancel.cancel();

    let err = cli.stage(&[rp("a.txt")], &cancel).await.unwrap_err();
    let lock_exists = repo.work.path().join(".git/index.lock").exists();
    match err {
        GitError::Interrupted {
            operation,
            index_lock_left,
            source,
        } => {
            assert_eq!(operation, "stage");
            assert!(matches!(source, ProcessError::Cancelled), "{source:?}");
            assert_eq!(index_lock_left, lock_exists);
        }
        other => panic!("expected Interrupted, got {other:?}"),
    }
}

#[tokio::test]
async fn with_env_applies_to_every_git_invocation() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    let cli = repo.cli().await.with_env("GIT_AUTHOR_NAME", "Env Author");
    let cancel = CancellationToken::new();
    cli.stage(&[rp("a.txt")], &cancel).await.unwrap();
    cli.commit("feat: env", &cancel).await.unwrap();
    assert_eq!(
        repo.git(&["log", "-1", "--format=%an"]).trim(),
        "Env Author"
    );
}

#[tokio::test]
async fn test_cli_reads_only_the_isolated_global_config() {
    let repo = TestRepo::new();
    repo.git(&["config", "--unset", "user.name"]);
    std::fs::write(
        repo.home().join("gitconfig"),
        b"[user]\n\tname = Hermetic Global\n",
    )
    .unwrap();
    repo.write("a.txt", b"a");
    let (cli, cancel) = open(&repo).await;
    cli.stage(&[rp("a.txt")], &cancel).await.unwrap();
    cli.commit("feat: hermetic", &cancel).await.unwrap();
    assert_eq!(
        repo.git(&["log", "-1", "--format=%an"]).trim(),
        "Hermetic Global"
    );
}

#[tokio::test]
async fn commit_rejects_blank_message() {
    let repo = TestRepo::new();
    let (cli, cancel) = open(&repo).await;
    for msg in ["", "   \n\t\n"] {
        let err = cli.commit(msg, &cancel).await.unwrap_err();
        assert!(matches!(err, GitError::InvalidInput(_)), "{err:?}");
    }
}

#[tokio::test]
async fn discard_restores_modified_tracked_file() {
    let repo = TestRepo::new();
    repo.write("README.md", b"changed\n");
    let (cli, cancel) = open(&repo).await;

    cli.discard(&[rp("README.md")], &cancel).await.unwrap();
    assert_eq!(
        std::fs::read(repo.work.path().join("README.md")).unwrap(),
        b"# test\n"
    );
}

#[tokio::test]
async fn discard_with_untracked_path_touches_nothing() {
    let repo = TestRepo::new();
    repo.write("README.md", b"changed\n");
    repo.write(HERO, b"precious");
    let (cli, cancel) = open(&repo).await;

    let err = cli
        .discard(&[rp("README.md"), rp(HERO)], &cancel)
        .await
        .unwrap_err();
    match err {
        GitError::UntrackedDiscard(paths) => {
            assert_eq!(paths.len(), 1);
            assert_eq!(paths[0].as_str(), HERO);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        std::fs::read(repo.work.path().join("README.md")).unwrap(),
        b"changed\n"
    );
    assert_eq!(
        std::fs::read(repo.work.path().join(HERO)).unwrap(),
        b"precious"
    );
}

#[tokio::test]
async fn stage_treats_paths_literally_not_as_globs() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    repo.write("[a].txt", b"b");
    let (cli, cancel) = open(&repo).await;

    cli.stage(&[rp("[a].txt")], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    let staged: Vec<_> = changes
        .iter()
        .filter(|c| c.staged.is_some())
        .map(|c| c.path.as_str().to_owned())
        .collect();
    assert_eq!(staged, ["[a].txt"]);
}

#[tokio::test]
async fn unstage_works_on_unborn_head() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-b", "main", "."])
        .current_dir(dir.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.path().join("gitconfig"))
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .output()
        .unwrap();
    assert!(init.status.success());
    std::fs::write(dir.path().join("first.txt"), b"1").unwrap();

    let cancel = CancellationToken::new();
    let cli = support::open_hermetic(dir.path(), home.path()).await;
    cli.stage(&[rp("first.txt")], &cancel).await.unwrap();
    assert_eq!(
        cli.status(&cancel).await.unwrap()[0].staged,
        Some(ChangeKind::Added)
    );
    cli.unstage(&[rp("first.txt")], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    assert_eq!(changes[0].staged, None);
    assert_eq!(changes[0].unstaged, Some(ChangeKind::Untracked));
    assert!(dir.path().join("first.txt").exists());
}

#[tokio::test]
async fn commit_preserves_arabic_message() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    let (cli, cancel) = open(&repo).await;
    cli.stage(&[rp("a.txt")], &cancel).await.unwrap();
    let msg = "إصلاح: تحديث المستوى\n\nتفاصيل";
    cli.commit(msg, &cancel).await.unwrap();
    assert_eq!(repo.git(&["log", "-1", "--format=%B"]).trim_end(), msg);
}

#[tokio::test]
async fn commit_with_nothing_staged_explains_why() {
    let repo = TestRepo::new();
    let (cli, cancel) = open(&repo).await;
    let err = cli.commit("feat: nothing", &cancel).await.unwrap_err();
    assert!(
        err.to_string().contains("nothing to commit")
            || err.to_string().contains("nothing added to commit"),
        "{err}"
    );
}

#[tokio::test]
async fn commit_failure_text_copied_from_stdout_is_redacted() {
    let repo = TestRepo::new();
    // Nothing staged: git prints the status (listing this untracked file) on
    // stdout with an empty stderr, and that text becomes the error.
    repo.write("ghp_TOPSECRET0123456789.txt", b"x");
    let (cli, cancel) = open(&repo).await;
    let err = cli.commit("feat: nothing", &cancel).await.unwrap_err();
    let text = err.to_string();
    assert!(text.contains("untracked"), "{text}");
    assert!(!text.contains("TOPSECRET"), "{text}");
}

#[tokio::test]
async fn unstage_with_broken_branch_ref_errors_and_keeps_index() {
    let repo = TestRepo::new();
    repo.write("README.md", b"changed\n");
    repo.git(&["add", "--", "README.md"]);
    let before = repo.git(&["status", "--porcelain"]);
    let (cli, cancel) = open(&repo).await;

    // A broken branch ref makes `rev-parse HEAD` exit 1 like an unborn HEAD,
    // but the repository does have history: this must not become `rm --cached`.
    let ref_path = repo.work.path().join(".git/refs/heads/main");
    let good_ref = std::fs::read(&ref_path).unwrap();
    std::fs::write(
        &ref_path,
        b"garbage
",
    )
    .unwrap();
    let result = cli.unstage(&[rp("README.md")], &cancel).await;
    std::fs::write(&ref_path, good_ref).unwrap();

    assert!(matches!(result, Err(GitError::BrokenHead(_))), "{result:?}");
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
}
