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
async fn stage_more_paths_than_a_command_line_holds() {
    let repo = TestRepo::new();
    // Windows allows 32,767 characters.
    const FILES: usize = 700;
    let mut paths = Vec::new();
    for i in 0..FILES {
        let rel = format!("bulk/a_rather_long_directory_name_to_inflate_argv/file_{i:05}.txt");
        repo.write(&rel, b"x");
        paths.push(rp(&rel));
    }
    let length: usize = paths.iter().map(|p| p.as_str().len() + 1).sum();
    assert!(length > 32_767, "{length}");
    let (cli, cancel) = open(&repo).await;
    cli.stage(&paths, &cancel).await.unwrap();
    let staged = cli
        .status(&cancel)
        .await
        .unwrap()
        .iter()
        .filter(|c| c.staged == Some(ChangeKind::Added))
        .count();
    assert_eq!(staged, FILES);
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
async fn discard_never_deletes_what_took_the_place_of_a_file() {
    let repo = TestRepo::new();
    repo.write("a", b"file\n");
    repo.write("dir/b", b"file\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-q", "-m", "files"]);
    let work = repo.work.path();
    std::fs::remove_file(work.join("a")).unwrap();
    repo.write("a/new.txt", b"precious");
    std::fs::remove_dir_all(work.join("dir")).unwrap();
    repo.write("dir", b"precious");
    let (cli, cancel) = open(&repo).await;
    for (path, new) in [("a", "a/new.txt"), ("dir/b", "dir")] {
        let err = cli.discard(&[rp(path)], &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "would_overwrite", "{err}");
        assert!(err.to_string().contains(&format!("`{path}`")), "{err}");
        assert_eq!(std::fs::read(work.join(new)).unwrap(), b"precious");
    }
    // A folder is no file.
    repo.write("README.md", b"edited");
    repo.write("docs/x", b"new");
    repo.git(&["add", "docs/x"]);
    repo.write("docs/x", b"newer");
    let err = cli.discard(&[rp("docs")], &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "invalid_input", "{err}");
    repo.git(&["rm", "-q", "-f", "docs/x"]);
    repo.git(&["checkout", "-q", "--", "README.md"]);
    // Out of the way, the files come back.
    std::fs::remove_file(work.join("a/new.txt")).unwrap();
    std::fs::remove_file(work.join("dir")).unwrap();
    cli.discard(&[rp("a"), rp("dir/b")], &cancel).await.unwrap();
    assert!(cli.status(&cancel).await.unwrap().is_empty());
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

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

/// A repository in the middle of a merge, with `d/both.txt` in conflict.
fn with_conflict() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("d/both.txt", b"base\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "base"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write("d/both.txt", b"side\n");
    repo.git(&["commit", "-am", "side"]);
    repo.git(&["switch", "main"]);
    repo.write("d/both.txt", b"main\n");
    repo.git(&["commit", "-am", "main"]);
    let merge = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    repo
}

#[tokio::test]
async fn staging_a_folder_does_not_resolve_a_conflict_in_it() {
    let repo = with_conflict();
    repo.write("d/other.txt", b"new\n");
    let (cli, cancel) = open(&repo).await;
    for folder in ["d", "D"] {
        let err = cli.stage(&[rp(folder)], &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "conflicts");
        assert!(err.to_string().contains("d/both.txt"), "{err}");
    }
    assert!(
        repo.git(&["status", "--porcelain"])
            .contains("AA d/both.txt")
            || repo
                .git(&["status", "--porcelain"])
                .contains("UU d/both.txt")
    );
    // Naming the file is the way to say that it is resolved.
    cli.stage(&[rp("d"), rp("d/both.txt")], &cancel)
        .await
        .unwrap();
    assert!(
        !cli.status(&cancel)
            .await
            .unwrap()
            .iter()
            .any(|c| c.conflicted)
    );
}

#[tokio::test]
async fn unstaging_a_folder_takes_back_both_sides_of_a_rename() {
    // `new/` is one side of the renames, `old/` the other; either will do.
    for folder in ["new", "old"] {
        let repo = TestRepo::new();
        for n in 0..3 {
            repo.write(&format!("old/{n}.txt"), format!("file {n}\n").as_bytes());
        }
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-m", "files"]);
        repo.git(&["mv", "old", "new"]);
        repo.write("staged.txt", b"stays staged\n");
        repo.git(&["add", "staged.txt"]);
        let (cli, cancel) = open(&repo).await;
        cli.unstage(&[rp(folder)], &cancel).await.unwrap();
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            "staged.txt\n",
            "{folder}"
        );
    }
}

/// A new repository without a commit, and its git home.
fn unborn(extra: &[&str]) -> (tempfile::TempDir, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    init(dir.path(), home.path(), extra);
    (dir, home)
}

fn init(dir: &std::path::Path, home: &std::path::Path, extra: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .args(extra)
        .arg(".")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .output()
        .unwrap();
    assert!(init.status.success());
}

#[tokio::test]
async fn unstage_before_the_first_commit_takes_folders_and_edited_files() {
    let (dir, home) = unborn(&[]);
    std::fs::create_dir(dir.path().join("d")).unwrap();
    std::fs::write(dir.path().join("d/a.txt"), b"1").unwrap();
    std::fs::write(dir.path().join("b.txt"), b"1").unwrap();
    let cancel = CancellationToken::new();
    let cli = support::open_hermetic(dir.path(), home.path()).await;
    cli.stage(&[rp("d"), rp("b.txt")], &cancel).await.unwrap();
    std::fs::write(dir.path().join("b.txt"), b"edited").unwrap();
    cli.unstage(&[rp("d")], &cancel).await.unwrap();
    cli.unstage(&[rp("b.txt")], &cancel).await.unwrap();
    let changes = cli.status(&cancel).await.unwrap();
    assert_eq!(changes.len(), 2);
    assert!(changes.iter().all(|c| c.staged.is_none()));
    assert_eq!(std::fs::read(dir.path().join("b.txt")).unwrap(), b"edited");
}

#[tokio::test]
async fn a_repository_with_sha256_ids_is_refused_on_open() {
    let (dir, _home) = unborn(&["--object-format=sha256"]);
    let result = GitCli::open(dir.path(), &CancellationToken::new()).await;
    assert_eq!(code(result), "unsupported_repository");
}

#[tokio::test]
async fn gits_own_folder_is_not_staged_as_if_it_were() {
    let repo = TestRepo::new();
    let (cli, cancel) = open(&repo).await;
    for path in [".git/config", ".git", "sub/.GIT/x"] {
        assert_eq!(
            code(cli.stage(&[rp(path)], &cancel).await),
            "invalid_input",
            "{path}"
        );
    }
    // An unchanged file is no error, but the answer does not claim it either.
    let staged = cli.stage(&[rp("README.md")], &cancel).await.unwrap();
    assert!(staged.is_empty());
}

#[tokio::test]
async fn a_nested_repository_is_not_staged_as_a_bare_link() {
    let repo = TestRepo::new();
    let nested = repo.work.path().join("tools/nested");
    init(&nested, repo.home(), &[]);
    std::fs::write(nested.join("x"), b"x").unwrap();
    let nested = nested.to_str().unwrap();
    repo.git(&["-C", nested, "add", "x"]);
    repo.git(&[
        "-C",
        nested,
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@e.invalid",
        "commit",
        "-m",
        "x",
    ]);
    repo.write("tools/own.txt", b"own\n");
    let (cli, cancel) = open(&repo).await;
    for path in ["tools", "tools/nested"] {
        let err = cli.stage(&[rp(path)], &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "nested_repository", "{path}");
        assert!(err.to_string().contains("tools/nested"), "{err}");
    }
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    cli.stage(&[rp("tools/own.txt")], &cancel).await.unwrap();
}

/// Two files whose folder was renamed only in case, plus one unrelated staged
/// file. On a file system that ignores case, both spellings are one folder.
#[cfg(windows)]
fn with_case_only_rename() -> TestRepo {
    let repo = TestRepo::new();
    for name in ["a", "b"] {
        repo.write(
            &format!("maps/{name}.umap"),
            format!("map {name}\n").as_bytes(),
        );
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "maps"]);
    repo.git(&["mv", "maps", "t"]);
    repo.git(&["mv", "t", "Maps"]);
    repo.write("other.txt", b"other\n");
    repo.git(&["add", "other.txt"]);
    repo
}

#[cfg(windows)]
#[tokio::test]
async fn unstaging_a_case_only_rename_loses_no_file() {
    let both = ["Maps/a.umap", "Maps/b.umap"];
    for (named, left) in [
        (&["Maps"][..], "other.txt\n"),
        (&["maps"], "other.txt\n"),
        (&both, "other.txt\n"),
        (&["Maps/a.umap", "Maps/b.umap", "other.txt"], ""),
        (&["maps/A.umap", "MAPS/b.umap"], "other.txt\n"),
    ] {
        let repo = with_case_only_rename();
        let (cli, cancel) = open(&repo).await;
        let paths: Vec<RepoPath> = named.iter().map(|p| rp(p)).collect();
        cli.unstage(&paths, &cancel).await.unwrap();
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]),
            left,
            "{named:?}"
        );
        if !left.is_empty() {
            cli.commit("other", &cancel).await.unwrap();
        }
        let tree = repo.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(
            tree.contains("maps/a.umap\nmaps/b.umap\n"),
            "{named:?}: {tree}"
        );
    }
    // One file of the two: the other rename stays staged, whole.
    let repo = with_case_only_rename();
    let (cli, cancel) = open(&repo).await;
    cli.unstage(&[rp("Maps/a.umap")], &cancel).await.unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status", "-M"]),
        "R100\tmaps/b.umap\tMaps/b.umap\nA\tother.txt\n"
    );
}

#[tokio::test]
async fn unstaging_does_not_end_a_conflict() {
    let repo = with_conflict();
    repo.write("d/other.txt", b"new\n");
    repo.git(&["add", "d/other.txt"]);
    let (cli, cancel) = open(&repo).await;
    let before = repo.git(&["status", "--porcelain"]);
    for path in ["d/both.txt", "d", "D"] {
        let err = cli.unstage(&[rp(path)], &cancel).await.unwrap_err();
        assert_eq!(err.kind().as_str(), "conflicts", "{path}");
        assert!(err.to_string().contains("d/both.txt"), "{err}");
    }
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
    cli.unstage(&[rp("d/other.txt")], &cancel).await.unwrap();
}

/// On Windows a person may type a folder in another case.
#[cfg(windows)]
#[tokio::test]
async fn a_folder_in_another_spelling_is_staged_and_the_answer_is_true() {
    let repo = TestRepo::new();
    repo.write("Content/a.txt", b"1\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "a"]);
    repo.write("Content/a.txt", b"2\n");
    repo.write("Content/Sub/new.txt", b"new\n");
    let (cli, cancel) = open(&repo).await;
    let staged = cli.stage(&[rp("content")], &cancel).await.unwrap();
    let mut staged: Vec<&str> = staged.iter().map(RepoPath::as_str).collect();
    staged.sort_unstable();
    assert_eq!(staged, ["Content/Sub/new.txt", "Content/a.txt"]);
    let index = || repo.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(index(), "Content/Sub/new.txt\nContent/a.txt\n");
    cli.unstage(&[rp("CONTENT/sub")], &cancel).await.unwrap();
    assert_eq!(index(), "Content/a.txt\n");
}

/// Commits a file in a new repository at `tools/nested`.
fn with_nested_repository(repo: &TestRepo) -> String {
    let nested = repo.work.path().join("tools/nested");
    init(&nested, repo.home(), &[]);
    repo.write("tools/nested/x", b"x");
    let nested = nested.to_str().unwrap().to_owned();
    repo.git(&["-C", &nested, "add", "x"]);
    let identity = ["-c", "user.name=t", "-c", "user.email=t@e.invalid"];
    let mut commit = vec!["-C", &nested];
    commit.extend(identity);
    commit.extend(["commit", "-m", "x"]);
    repo.git(&commit);
    nested
}

#[tokio::test]
async fn stage_only_reports_what_the_index_holds() {
    let repo = TestRepo::new();
    with_nested_repository(&repo);
    repo.git(&["-c", "advice.addEmbeddedRepo=false", "add", "tools/nested"]);
    repo.git(&["commit", "-m", "submodule"]);
    // An edit inside a submodule is a change that git cannot stage here.
    repo.write("tools/nested/x", b"edited");
    repo.write("tools/a.txt", b"1\n");
    let (cli, cancel) = open(&repo).await;
    assert_eq!(cli.status(&cancel).await.unwrap().len(), 2);
    let staged = cli.stage(&[rp("tools")], &cancel).await.unwrap();
    assert_eq!(staged, [rp("tools/a.txt")]);
}

#[tokio::test]
async fn a_path_inside_a_nested_repository_says_so() {
    let repo = TestRepo::new();
    with_nested_repository(&repo);
    let (cli, cancel) = open(&repo).await;
    let kind = |r| code::<Vec<RepoPath>>(r);
    for path in ["tools/nested/x", "tools/nested/deep/y"] {
        let result = cli.stage(&[rp(path)], &cancel).await;
        assert_eq!(kind(result), "nested_repository", "{path}");
    }
    // The same once the outer repository records it as a link.
    repo.git(&["-c", "advice.addEmbeddedRepo=false", "add", "tools/nested"]);
    let result = cli.stage(&[rp("tools/nested/x")], &cancel).await;
    assert_eq!(kind(result), "nested_repository");
}

/// A merge that stopped at an LFS asset. git merges the pointers as text, so
/// staging the result would put that text in place of the asset.
fn clash_of_pointers() -> TestRepo {
    let repo = TestRepo::new();
    let pointer = |digit: &str| {
        let id = digit.repeat(64);
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{id}\nsize 12\n")
    };
    let commit = |digit: &str| {
        repo.write("Content/Door.uasset", pointer(digit).as_bytes());
        repo.git(&["add", "-A"]);
        repo.git(&["commit", "-m", digit]);
    };
    commit("a");
    repo.git(&["switch", "-c", "side"]);
    commit("b");
    repo.git(&["switch", "main"]);
    commit("c");
    let merge = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    repo
}

#[tokio::test]
async fn a_pointer_with_conflict_marks_is_never_staged() {
    let repo = clash_of_pointers();
    let (cli, cancel) = open(&repo).await;
    let door = [rp("Content/Door.uasset")];
    let err = cli.stage(&door, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts");
    assert!(err.to_string().contains("Content/Door.uasset"), "{err}");
    let conflicts = repo.git(&["diff", "--name-only", "--diff-filter=U"]);
    assert_eq!(conflicts.trim(), "Content/Door.uasset");

    // One of the two versions is fine.
    repo.git(&["checkout", "--theirs", "--", "Content/Door.uasset"]);
    cli.stage(&door, &cancel).await.unwrap();
    assert_eq!(repo.git(&["diff", "--name-only", "--diff-filter=U"]), "");
}

#[tokio::test]
async fn a_pointer_with_conflict_marks_staged_elsewhere_is_never_committed() {
    let repo = clash_of_pointers();
    let (cli, cancel) = open(&repo).await;
    repo.git(&["add", "Content/Door.uasset"]);
    let before = repo.git(&["rev-parse", "HEAD"]);

    let err = cli.commit("Merge side", &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts");
    assert!(err.to_string().contains("Content/Door.uasset"), "{err}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);

    // The way out that the message names.
    assert!(err.to_string().contains("git checkout MERGE_HEAD"), "{err}");
    repo.git(&["checkout", "MERGE_HEAD", "--", "Content/Door.uasset"]);
    cli.commit("Merge side", &cancel).await.unwrap();
}

/// The disk holds one of the versions again, but the commit takes what is staged.
#[tokio::test]
async fn staged_conflict_text_is_found_when_the_file_on_disk_is_fine() {
    let repo = clash_of_pointers();
    let (cli, cancel) = open(&repo).await;
    let door = "Content/Door.uasset";
    let ours = repo.git(&["show", "HEAD:Content/Door.uasset"]);
    repo.git(&["add", door]);
    repo.write(door, (ours.clone() + "\n").as_bytes());
    let err = cli.commit("Merge side", &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts");
    assert!(err.to_string().contains(door), "{err}");
}

/// With its filter git-lfs stores the conflict text as an asset, and what is
/// staged is a whole pointer to it.
#[tokio::test]
async fn staged_conflict_text_is_found_behind_a_whole_pointer() {
    let repo = clash_of_pointers();
    let (cli, cancel) = open(&repo).await;
    let door = "Content/Door.uasset";
    repo.git(&["lfs", "install", "--local"]);
    repo.write(".git/info/attributes", b"*.uasset filter=lfs -text\n");
    repo.git(&["add", door]);
    let staged = repo.git(&["cat-file", "blob", ":0:Content/Door.uasset"]);
    assert_eq!(staged.matches("oid sha256:").count(), 1, "{staged}");
    assert!(!staged.contains("<<<<<<<"), "{staged}");
    repo.write(door, b"the asset, saved again");

    let err = cli.commit("Merge side", &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts");
    assert!(err.to_string().contains(door), "{err}");

    // Staging the asset itself is the way out.
    repo.git(&["add", door]);
    repo.write(door, b"and changed once more");
    cli.commit("Merge side", &cancel).await.unwrap();
}

#[tokio::test]
async fn a_pointer_with_both_versions_in_it_is_never_staged() {
    let repo = clash_of_pointers();
    let (cli, cancel) = open(&repo).await;
    // Somebody removed only the marks.
    let text = std::fs::read_to_string(repo.work.path().join("Content/Door.uasset")).unwrap();
    let marks = ["<<<<<<<", "=======", ">>>>>>>"];
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !marks.iter().any(|m| l.starts_with(m)))
        .collect();
    let kept = kept.join("\n") + "\n";
    assert_eq!(kept.matches("oid sha256:").count(), 2, "{kept}");
    repo.write("Content/Door.uasset", kept.as_bytes());

    let door = [rp("Content/Door.uasset")];
    let err = cli.stage(&door, &cancel).await.unwrap_err();
    assert_eq!(err.kind().as_str(), "conflicts");
}
