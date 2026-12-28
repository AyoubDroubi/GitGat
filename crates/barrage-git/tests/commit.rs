mod support;

use barrage_core::RepoPath;
use barrage_git::{CommitFile, DiffKind, GitError, commit_summaries};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn rp(s: &str) -> RepoPath {
    RepoPath::parse(s).unwrap()
}

fn head(repo: &TestRepo) -> String {
    repo.git(&["rev-parse", "HEAD"]).trim().to_owned()
}

fn file(path: &str, status: &str, renamed_from: Option<&str>) -> CommitFile {
    CommitFile {
        path: path.to_owned(),
        status: status.to_owned(),
        renamed_from: renamed_from.map(str::to_owned),
    }
}

#[tokio::test]
async fn root_commit_lists_its_files_as_added_and_diffs_them() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let root = head(&repo);
    let files = cli.commit_files(&root, &cancel).await.unwrap();
    assert_eq!(files.files, [file("README.md", "A", None)]);
    assert!(!files.truncated);

    let diff = cli
        .commit_file_diff(&root, &rp("README.md"), Some(5000), &cancel)
        .await
        .unwrap();
    let DiffKind::Text { hunks, truncated } = diff.kind else {
        panic!("expected text, got {:?}", diff.kind);
    };
    assert!(!truncated);
    assert_eq!(hunks[0].lines[0].text, "# test");
}

#[tokio::test]
async fn modified_deleted_renamed_and_arabic_paths() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("a.txt", b"one\ntwo\nthree\nfour\nfive\n");
    repo.write("gone.txt", b"bye\n");
    repo.git(&["add", "--", "a.txt", "gone.txt"]);
    repo.git(&["commit", "-m", "setup"]);

    repo.write("a.txt", b"one\nTWO\nthree\nfour\nfive\n");
    repo.git(&["rm", "-q", "--", "gone.txt"]);
    repo.git(&["mv", "README.md", "Guide.md"]);
    repo.write("Docs/Levels/مستوى الكهف.md", "# مستوى\n".as_bytes());
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "mixed"]);
    let id = head(&repo);

    let mut got = cli.commit_files(&id, &cancel).await.unwrap().files;
    got.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(
        got,
        [
            file("Docs/Levels/مستوى الكهف.md", "A", None),
            file("Guide.md", "R", Some("README.md")),
            file("a.txt", "M", None),
            file("gone.txt", "D", None),
        ]
    );

    let diff = cli
        .commit_file_diff(&id, &rp("Docs/Levels/مستوى الكهف.md"), Some(5000), &cancel)
        .await
        .unwrap();
    let DiffKind::Text { hunks, .. } = diff.kind else {
        panic!("expected text");
    };
    assert_eq!(hunks[0].lines[0].text, "# مستوى");

    let diff = cli
        .commit_file_diff(&id, &rp("a.txt"), Some(5000), &cancel)
        .await
        .unwrap();
    let DiffKind::Text { hunks, .. } = diff.kind else {
        panic!("expected text");
    };
    let changed: Vec<&str> = hunks[0]
        .lines
        .iter()
        .filter(|l| l.old_no.is_none() || l.new_no.is_none())
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(changed, ["two", "TWO"]);
}

#[tokio::test]
async fn a_merge_lists_its_changes_against_the_first_parent() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.git(&["switch", "-c", "side"]);
    repo.write("side.txt", b"side\n");
    repo.git(&["add", "--", "side.txt"]);
    repo.git(&["commit", "-m", "side work"]);
    repo.git(&["switch", "main"]);
    repo.write("main.txt", b"main\n");
    repo.git(&["add", "--", "main.txt"]);
    repo.git(&["commit", "-m", "main work"]);
    repo.git(&["merge", "--no-ff", "-m", "merge side", "side"]);
    let merge = head(&repo);

    let files = cli.commit_files(&merge, &cancel).await.unwrap();
    assert_eq!(files.files, [file("side.txt", "A", None)]);
    let diff = cli
        .commit_file_diff(&merge, &rp("side.txt"), Some(5000), &cancel)
        .await
        .unwrap();
    assert!(matches!(diff.kind, DiffKind::Text { .. }));
}

#[tokio::test]
async fn an_lfs_pointer_in_a_commit_is_binary_with_its_size() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 4096\n",
        "a".repeat(64)
    );
    repo.write("Content/Hero.uasset", pointer.as_bytes());
    repo.git(&["add", "--", "Content/Hero.uasset"]);
    repo.git(&["commit", "-m", "hero"]);
    let diff = cli
        .commit_file_diff(
            &head(&repo),
            &rp("Content/Hero.uasset"),
            Some(5000),
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: None,
            new_size: Some(4096),
            is_lfs: true
        }
    );
}

#[tokio::test]
async fn a_binary_file_in_a_commit_reports_both_sizes() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.write("bin.dat", &[0u8, 1, 2, 3, 0, 5]);
    repo.git(&["add", "--", "bin.dat"]);
    repo.git(&["commit", "-m", "bin"]);
    repo.write("bin.dat", &[0u8, 1, 2, 3, 0, 5, 6, 7]);
    repo.git(&["add", "--", "bin.dat"]);
    repo.git(&["commit", "-m", "bin 2"]);
    let diff = cli
        .commit_file_diff(&head(&repo), &rp("bin.dat"), Some(5000), &cancel)
        .await
        .unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: Some(6),
            new_size: Some(8),
            is_lfs: false
        }
    );
}

#[tokio::test]
async fn long_diffs_are_capped() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let body: String = (0..30).map(|i| format!("line {i}\n")).collect();
    repo.write("long.txt", body.as_bytes());
    repo.git(&["add", "--", "long.txt"]);
    repo.git(&["commit", "-m", "long"]);
    let diff = cli
        .commit_file_diff(&head(&repo), &rp("long.txt"), Some(10), &cancel)
        .await
        .unwrap();
    assert!(matches!(
        diff.kind,
        DiffKind::Text {
            truncated: true,
            ..
        }
    ));
}

#[tokio::test]
async fn more_than_two_thousand_files_are_truncated() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    // 45 files on the disk, and 45 copies of their folder in the index only.
    for i in 0..45 {
        repo.write(&format!("many/f{i:04}.txt"), b"x\n");
    }
    repo.git(&["add", "--", "many"]);
    let tree = repo.git(&["write-tree", "--prefix=many/"]);
    for i in 0..45 {
        repo.git(&["read-tree", &format!("--prefix=copy{i:02}/"), tree.trim()]);
    }
    repo.git(&["commit", "-q", "-m", "many"]);
    let files = cli.commit_files(&head(&repo), &cancel).await.unwrap();
    assert_eq!(files.files.len(), 2000);
    assert!(files.truncated);
}

#[tokio::test]
async fn non_hex_ids_are_invalid_input() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    for bad in ["", "HEAD", "--output=x", "abc", &"g".repeat(40)] {
        assert!(
            matches!(
                cli.commit_files(bad, &cancel).await,
                Err(GitError::InvalidInput(_))
            ),
            "{bad}"
        );
        assert!(matches!(
            cli.commit_file_diff(bad, &rp("README.md"), None, &cancel)
                .await,
            Err(GitError::InvalidInput(_))
        ));
    }
}

#[test]
fn commit_summaries_reads_many_tips_at_once() {
    let repo = TestRepo::new();
    let first = head(&repo);
    let second = repo.commit_at("second", 1_700_000_000);
    let got = commit_summaries(repo.work.path(), &[second.clone(), first.clone()]).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(
        (got[0].id.as_str(), got[0].summary.as_str()),
        (second.as_str(), "second")
    );
    assert_eq!(
        (got[1].id.as_str(), got[1].summary.as_str()),
        (first.as_str(), "initial")
    );
}

#[tokio::test]
async fn prefix_config_of_the_user_does_not_change_commit_diffs() {
    let repo = TestRepo::new();
    repo.git(&["config", "diff.noprefix", "true"]);
    repo.git(&["config", "diff.mnemonicPrefix", "true"]);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let root = head(&repo);
    // Root commit: `diff-tree -p --root`.
    let diff = cli
        .commit_file_diff(&root, &rp("README.md"), None, &cancel)
        .await
        .unwrap();
    let DiffKind::Text { hunks, .. } = diff.kind else {
        panic!("expected text, got {:?}", diff.kind);
    };
    assert_eq!(hunks[0].lines[0].text, "# test");
    // Ordinary commit: `diff <parent> <commit>`.
    repo.write("README.md", b"# test\nmore\n");
    repo.git(&["commit", "-am", "more"]);
    let diff = cli
        .commit_file_diff(&head(&repo), &rp("README.md"), None, &cancel)
        .await
        .unwrap();
    let DiffKind::Text { hunks, .. } = diff.kind else {
        panic!("expected text, got {:?}", diff.kind);
    };
    assert_eq!(hunks[0].header, "@@ -1 +1,2 @@");
}
