#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::time::{Duration, Instant};

use barrage_core::RepoPath;
use barrage_git::{GitCli, GitError, LocalSetting};
use barrage_lfs::{configure_repository, lockable_paths, set_read_only};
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
        &tree(&git).await,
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
        &tree(&git).await,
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
    let found = lockable_paths(&git, &tree(&git).await, &[], &CancellationToken::new())
        .await
        .unwrap();
    assert!(found.is_empty());
}

#[tokio::test]
async fn unusual_names_roundtrip() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let name = "Content/مستوى 1/-Hero \"v2\".uasset";
    let found = lockable_paths(
        &git,
        &tree(&git).await,
        &[rp(name)],
        &CancellationToken::new(),
    )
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
    let found = lockable_paths(&git, &tree(&git).await, &paths, &CancellationToken::new())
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

#[tokio::test]
async fn typed_local_setting_writes_only_the_lfs_readonly_key() {
    let repo = TestRepo::new();
    let git = open(repo.work.path()).await;
    let cancel = CancellationToken::new();
    git.set_local_config(LocalSetting::LfsLockableReadOnly(true), &cancel)
        .await
        .unwrap();
    let get = || repo.git(&["config", "--local", "--get", "lfs.setlockablereadonly"]);
    assert_eq!(get().trim(), "true");
    // configure_repository overrides a pre-existing `true`.
    configure_repository(&git, &cancel).await.unwrap();
    assert_eq!(get().trim(), "false");
}

async fn tree(git: &GitCli) -> String {
    git.default_branch_tree(&CancellationToken::new())
        .await
        .unwrap()
}

#[tokio::test]
async fn info_attributes_that_override_lockable_are_an_error() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let info = repo.work.path().join(".git/info");
    std::fs::create_dir_all(&info).unwrap();
    let path = [rp("Content/Hero.uasset")];

    std::fs::write(
        info.join("attributes"),
        "*.txt text\n# lockable in a comment\n",
    )
    .unwrap();
    let ok = lockable_paths(&git, &tree(&git).await, &path, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(ok.len(), 1);

    std::fs::write(info.join("attributes"), "* -lockable\n").unwrap();
    match lockable_paths(&git, &tree(&git).await, &path, &CancellationToken::new()).await {
        Err(GitError::AttributesOverridden { file }) => {
            assert!(file.ends_with("attributes"));
        }
        other => panic!("unexpected {other:?}"),
    }

    std::fs::write(info.join("attributes"), "[attr]mine lockable\n").unwrap();
    assert!(matches!(
        lockable_paths(&git, &tree(&git).await, &path, &CancellationToken::new()).await,
        Err(GitError::AttributesOverridden { .. })
    ));
}

#[tokio::test]
async fn core_attributes_file_cannot_remove_protection() {
    let repo = repo_with_lockable();
    let extra = repo.work.path().join("..").join("extra-attrs.txt");
    std::fs::write(&extra, "* -lockable\n").unwrap();
    repo.git(&[
        "config",
        "--local",
        "core.attributesFile",
        extra.to_str().unwrap(),
    ]);
    let git = open(repo.work.path()).await;
    let found = lockable_paths(
        &git,
        &tree(&git).await,
        &[rp("Content/Hero.uasset")],
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn a_local_branch_named_like_the_remote_cannot_shadow_it() {
    let repo = repo_with_lockable();
    // A branch at a commit that has no attributes.
    repo.git(&["branch", "origin/main", "HEAD~1"]);
    let git = open(repo.work.path()).await;
    let found = lockable_paths(
        &git,
        &tree(&git).await,
        &[rp("Content/Hero.uasset")],
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn lockable_requires_an_object_id() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let r = lockable_paths(
        &git,
        "origin/main",
        &[rp("Content/Hero.uasset")],
        &CancellationToken::new(),
    )
    .await;
    assert!(matches!(r, Err(GitError::InvalidInput(_))), "{r:?}");
}

#[tokio::test]
async fn attribute_plumbing_rejects_a_bad_attribute_name_as_invalid_input() {
    let repo = repo_with_lockable();
    let git = open(repo.work.path()).await;
    let r = git
        .check_attr_in_tree(
            &tree(&git).await,
            "lock able",
            &["Content/Hero.uasset".to_owned()],
            &CancellationToken::new(),
        )
        .await;
    assert!(matches!(r, Err(GitError::InvalidInput(_))), "{r:?}");
}

#[tokio::test]
async fn nested_attributes_match_regardless_of_directory_case() {
    let repo = TestRepo::new();
    repo.write("Content/Sub/.gitattributes", b"*.umap lockable\n");
    repo.write("Content/Sub/L.umap", b"x\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "nested"]);
    repo.git(&["push", "origin", "main"]);
    let git = open(repo.work.path()).await;
    let paths = [
        rp("Content/Sub/L.umap"),
        rp("content/sub/l.umap"),
        rp("CONTENT/SUB/L.UMAP"),
        rp("Content/NewDir/N.umap"),
        rp("Content/Sub/L.txt"),
    ];
    let found = lockable_paths(&git, &tree(&git).await, &paths, &CancellationToken::new())
        .await
        .unwrap();
    // Duplicates by key collapse to the first spelling; the new directory has
    // no attributes file, and `.txt` is not lockable.
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].as_str(), "Content/Sub/L.umap");

    let found = lockable_paths(
        &git,
        &tree(&git).await,
        &[rp("CONTENT/SUB/L.UMAP")],
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(found[0].as_str(), "CONTENT/SUB/L.UMAP");
}

#[cfg(unix)]
#[tokio::test]
async fn read_only_reports_symlinks_and_directories_as_unsupported() {
    let repo = TestRepo::new();
    let root = repo.work.path();
    std::fs::create_dir_all(root.join("Dir")).unwrap();
    std::os::unix::fs::symlink("README.md", root.join("Link.uasset")).unwrap();
    let errors = set_read_only(root, &[rp("Link.uasset"), rp("Dir")], true);
    assert_eq!(errors.len(), 2);
    assert!(
        errors
            .iter()
            .all(|(_, e)| e.kind() == std::io::ErrorKind::Unsupported)
    );
}

#[tokio::test]
async fn read_only_reports_directories_as_unsupported() {
    let repo = TestRepo::new();
    let root = repo.work.path();
    std::fs::create_dir_all(root.join("Dir")).unwrap();
    let errors = set_read_only(root, &[rp("Dir")], true);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].1.kind(), std::io::ErrorKind::Unsupported);
}

fn write_info(repo: &TestRepo, bytes: &[u8]) {
    let info = repo.work.path().join(".git/info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("attributes"), bytes).unwrap();
}

async fn hero_result(repo: &TestRepo) -> Result<Vec<RepoPath>, GitError> {
    let git = open(repo.work.path()).await;
    lockable_paths(
        &git,
        &tree(&git).await,
        &[rp("Content/Hero.uasset")],
        &CancellationToken::new(),
    )
    .await
}

#[tokio::test]
async fn non_utf8_info_attributes_fail_closed() {
    let repo = repo_with_lockable();
    write_info(&repo, b"# caf\xe9\n* -lockable\n");
    assert!(matches!(
        hero_result(&repo).await,
        Err(GitError::AttributesOverridden { .. })
    ));
}

#[tokio::test]
async fn macro_reference_in_info_attributes_fails_closed() {
    let repo = TestRepo::new();
    repo.write(
        ".gitattributes",
        b"[attr]nolock -lockable\n*.uasset lockable\n",
    );
    repo.write("Content/Hero.uasset", b"x\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "macro"]);
    repo.git(&["push", "origin", "main"]);
    write_info(&repo, b"* nolock\n");
    assert!(matches!(
        hero_result(&repo).await,
        Err(GitError::AttributesOverridden { .. })
    ));
}

#[tokio::test]
async fn harmless_info_attributes_with_bom_and_crlf_still_work() {
    let repo = repo_with_lockable();
    write_info(
        &repo,
        b"\xef\xbb\xbf# note\r\n\r\n*.txt text eol=lf\r\n\"a b.dat\" -diff merge=binary\r\n",
    );
    assert_eq!(hero_result(&repo).await.unwrap().len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn unreadable_info_attributes_fail_closed() {
    use std::os::unix::fs::PermissionsExt;
    let repo = repo_with_lockable();
    write_info(&repo, b"*.txt text\n");
    let file = repo.work.path().join(".git/info/attributes");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read(&file).is_ok(); // running as root
    let result = hero_result(&repo).await;
    if !readable {
        assert!(matches!(result, Err(GitError::AttributesUnreadable { .. })));
    }
}

#[cfg(unix)]
#[test]
fn clearing_read_only_checks_the_owner_bit() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("F.uasset");
    std::fs::write(&file, b"x").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o464)).unwrap();
    assert!(set_read_only(dir.path(), &[rp("F.uasset")], false).is_empty());
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_ne!(mode & 0o200, 0);
}

/// Commits a tree holding both `Content/Sub` (lockable `.umap`) and a
/// differently-cased `content/sub` (no attributes), built with plumbing and a
/// scratch index so the work tree's case folding cannot interfere.
fn two_spelling_repo() -> TestRepo {
    let repo = TestRepo::new();
    repo.write("scratch-attrs", b"*.umap lockable\n");
    repo.write("scratch-file", b"x\n");
    let attrs = repo
        .git(&["hash-object", "-w", "scratch-attrs"])
        .trim()
        .to_owned();
    let file = repo
        .git(&["hash-object", "-w", "scratch-file"])
        .trim()
        .to_owned();
    let idx = repo.work.path().join(".git/scratch-index");
    let env = [("GIT_INDEX_FILE", idx.to_str().unwrap())];
    for (path, oid) in [
        ("Content/Sub/.gitattributes", &attrs),
        ("Content/Sub/L.umap", &file),
        ("content/sub/L.umap", &file),
    ] {
        repo.git_env(
            &[
                "-c",
                "core.ignorecase=false",
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},{path}"),
            ],
            &env,
        );
    }
    let tree = repo.git_env(&["write-tree"], &env).trim().to_owned();
    let commit = repo
        .git(&["commit-tree", &tree, "-m", "two spellings"])
        .trim()
        .to_owned();
    repo.git(&["update-ref", "refs/remotes/origin/main", &commit]);
    repo
}

#[tokio::test]
async fn directories_differing_only_in_case_keep_every_spelling() {
    let repo = two_spelling_repo();
    let git = open(repo.work.path()).await;
    let paths = [
        rp("Content/Sub/L.umap"),
        rp("content/sub/L.umap"),
        rp("CONTENT/SUB/L.UMAP"),
    ];
    for path in &paths {
        let found = lockable_paths(
            &git,
            &tree(&git).await,
            std::slice::from_ref(path),
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(found.len(), 1, "{} not lockable", path.as_str());
        assert_eq!(found[0].as_str(), path.as_str());
    }
}

/// Commits a tree made of exactly these `(path, contents)` entries with
/// plumbing and a scratch index, and points `refs/remotes/origin/main` at it.
fn plumbing_repo(entries: &[(&str, &str)]) -> TestRepo {
    let repo = TestRepo::new();
    let idx = repo.work.path().join(".git/scratch-index2");
    let env = [("GIT_INDEX_FILE", idx.to_str().unwrap())];
    for (i, (path, contents)) in entries.iter().enumerate() {
        let scratch = format!("scratch-{i}");
        repo.write(&scratch, contents.as_bytes());
        let oid = repo.git(&["hash-object", "-w", &scratch]).trim().to_owned();
        repo.git_env(
            &[
                "-c",
                "core.ignorecase=false",
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{oid},{path}"),
            ],
            &env,
        );
    }
    let tree = repo.git_env(&["write-tree"], &env).trim().to_owned();
    let commit = repo
        .git(&["commit-tree", &tree, "-m", "plumbing"])
        .trim()
        .to_owned();
    repo.git(&["update-ref", "refs/remotes/origin/main", &commit]);
    repo
}

#[tokio::test]
async fn a_different_spelling_at_a_shorter_level_is_tried() {
    let repo = plumbing_repo(&[
        ("Content/.gitattributes", "*.umap lockable\n"),
        ("Content/A.txt", "x\n"),
        ("content/sub/L.umap", "x\n"),
    ]);
    let git = open(repo.work.path()).await;
    for name in ["content/sub/L.umap", "CONTENT/SUB/L.umap"] {
        let found = lockable_paths(
            &git,
            &tree(&git).await,
            &[rp(name)],
            &CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(found.len(), 1, "{name} not lockable");
    }
}

async fn info_result(info: &[u8]) -> Result<Vec<RepoPath>, GitError> {
    let repo = repo_with_lockable();
    write_info(&repo, info);
    hero_result(&repo).await
}

#[tokio::test]
async fn unterminated_or_invalid_quoted_patterns_fail_closed() {
    for bad in [
        &b"\"abc -lockable\n"[..],
        b"\"\x5cq\" -lockable\n",
        b"\"\x5cq -lockable text=\n",
    ] {
        assert!(
            matches!(
                info_result(bad).await,
                Err(GitError::AttributesOverridden { .. })
            ),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    assert_eq!(
        info_result(b"\"a\x5ctb\x5c101.dat\" text\n")
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn form_feed_is_not_blank_so_it_cannot_hide_a_line() {
    assert!(matches!(
        info_result(b"\x0c# -lockable\n").await,
        Err(GitError::AttributesOverridden { .. })
    ));
}

#[tokio::test]
async fn a_tree_macro_redefining_an_allowlisted_name_fails_closed() {
    let repo = plumbing_repo(&[(
        ".gitattributes",
        "[attr]text -lockable\n*.uasset lockable\n",
    )]);
    write_info(&repo, b"# nothing active\n");
    let git = open(repo.work.path()).await;
    let paths = [rp("Content/Hero.uasset")];
    let ok = lockable_paths(&git, &tree(&git).await, &paths, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(ok.len(), 1);

    write_info(&repo, b"* text\n");
    assert!(matches!(
        lockable_paths(&git, &tree(&git).await, &paths, &CancellationToken::new()).await,
        Err(GitError::AttributesOverridden { .. })
    ));
}
