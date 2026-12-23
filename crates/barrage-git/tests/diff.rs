mod support;

use barrage_core::RepoPath;
use barrage_git::{DiffKind, FileDiff, GitError, Hunk, LineKind, parse_unified};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn rp(s: &str) -> RepoPath {
    RepoPath::parse(s).unwrap()
}

fn text(diff: &FileDiff) -> (&Vec<Hunk>, bool) {
    match &diff.kind {
        DiffKind::Text { hunks, truncated } => (hunks, *truncated),
        other => panic!("expected text diff, got {other:?}"),
    }
}

const SAMPLE: &[u8] = b"diff --git a/a.txt b/a.txt\nindex 1111111..2222222 100644\n--- a/a.txt\n+++ b/a.txt\n@@ -1,4 +1,4 @@ fn main\n one\n-two\n+TWO\n three\n+four\n";

#[test]
fn parses_hunk_with_line_numbers() {
    let diff = parse_unified(&rp("a.txt"), SAMPLE, 5000).unwrap();
    assert_eq!(diff.path.as_str(), "a.txt");
    let (hunks, truncated) = text(&diff);
    assert!(!truncated);
    assert_eq!(hunks.len(), 1);
    let h = &hunks[0];
    assert_eq!(h.header, "@@ -1,4 +1,4 @@ fn main");
    assert_eq!((h.old_start, h.new_start), (1, 1));
    let got: Vec<_> = h
        .lines
        .iter()
        .map(|l| (l.kind, l.old_no, l.new_no, l.text.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            (LineKind::Context, Some(1), Some(1), "one"),
            (LineKind::Deleted, Some(2), None, "two"),
            (LineKind::Added, None, Some(2), "TWO"),
            (LineKind::Context, Some(3), Some(3), "three"),
            (LineKind::Added, None, Some(4), "four"),
        ]
    );
}

#[test]
fn deleted_line_starting_with_dashes_is_content_not_header() {
    let raw = b"--- a/x\n+++ b/x\n@@ -1,2 +1 @@\n--- not a header\n keep\n";
    let diff = parse_unified(&rp("x"), raw, 5000).unwrap();
    let (hunks, _) = text(&diff);
    assert_eq!(hunks[0].lines[0].kind, LineKind::Deleted);
    assert_eq!(hunks[0].lines[0].text, "-- not a header");
}

#[test]
fn no_newline_marker_has_no_line_numbers() {
    let raw = b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n\\ No newline at end of file\n";
    let diff = parse_unified(&rp("x"), raw, 5000).unwrap();
    let (hunks, _) = text(&diff);
    let lines = &hunks[0].lines;
    assert_eq!(lines.len(), 4);
    assert_eq!(lines[1].kind, LineKind::NoNewline);
    assert_eq!((lines[1].old_no, lines[1].new_no), (None, None));
    assert_eq!(lines[3].kind, LineKind::NoNewline);
    assert_eq!(lines[2].new_no, Some(1));
}

#[test]
fn binary_line_yields_binary_without_sizes() {
    let raw = b"diff --git a/x.uasset b/x.uasset\nindex 1..2 100644\nBinary files a/x.uasset and b/x.uasset differ\n";
    let diff = parse_unified(&rp("x.uasset"), raw, 5000).unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: None,
            new_size: None
        }
    );
}

#[test]
fn truncates_at_max_lines() {
    let mut raw = String::from("--- /dev/null\n+++ b/big.txt\n@@ -0,0 +1,6000 @@\n");
    for i in 0..6000 {
        raw.push_str(&format!("+line {i}\n"));
    }
    let diff = parse_unified(&rp("big.txt"), raw.as_bytes(), 5000).unwrap();
    let (hunks, truncated) = text(&diff);
    assert!(truncated);
    assert_eq!(hunks.iter().map(|h| h.lines.len()).sum::<usize>(), 5000);
}

#[test]
fn exactly_max_lines_is_not_truncated() {
    let mut raw = String::from("--- /dev/null\n+++ b/big.txt\n@@ -0,0 +1,3 @@\n");
    for i in 0..3 {
        raw.push_str(&format!("+line {i}\n"));
    }
    let diff = parse_unified(&rp("big.txt"), raw.as_bytes(), 3).unwrap();
    assert!(!text(&diff).1);
}

#[test]
fn truncation_spans_hunks() {
    let raw = b"--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b\n@@ -10 +10 @@\n-c\n+d\n";
    let diff = parse_unified(&rp("x"), raw, 3).unwrap();
    let (hunks, truncated) = text(&diff);
    assert!(truncated);
    assert_eq!(hunks.iter().map(|h| h.lines.len()).sum::<usize>(), 3);
}

#[test]
fn empty_diff_is_empty_text() {
    let diff = parse_unified(&rp("x"), b"", 5000).unwrap();
    let (hunks, truncated) = text(&diff);
    assert!(hunks.is_empty() && !truncated);
}

#[test]
fn malformed_hunk_header_is_a_parse_error() {
    let raw = b"--- a/x\n+++ b/x\n@@ garbage @@\n+x\n";
    assert!(matches!(
        parse_unified(&rp("x"), raw, 5000),
        Err(GitError::Parse(_))
    ));
}

#[test]
fn serialises_camel_case() {
    let diff = parse_unified(&rp("a.txt"), SAMPLE, 5000).unwrap();
    let v = serde_json::to_value(&diff).unwrap();
    assert_eq!(v["path"], "a.txt");
    assert_eq!(v["kind"]["type"], "text");
    assert_eq!(v["kind"]["hunks"][0]["oldStart"], 1);
    assert_eq!(v["kind"]["hunks"][0]["lines"][1]["kind"], "deleted");
    assert_eq!(v["kind"]["hunks"][0]["lines"][1]["oldNo"], 2);
    let bin = parse_unified(&rp("b"), b"Binary files a/b and b/b differ\n", 5).unwrap();
    let v = serde_json::to_value(&bin).unwrap();
    assert_eq!(v["kind"]["type"], "binary");
    assert!(v["kind"].get("oldSize").is_some());
}

// ---- integration against real git ----

#[tokio::test]
async fn unstaged_modification() {
    let repo = TestRepo::new();
    repo.write("README.md", b"# test\nsecond\n");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let diff = cli
        .diff_file(&rp("README.md"), false, &cancel)
        .await
        .unwrap();
    let (hunks, truncated) = text(&diff);
    assert!(!truncated);
    let added: Vec<_> = hunks[0]
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Added)
        .map(|l| (l.new_no, l.text.as_str()))
        .collect();
    assert_eq!(added, vec![(Some(2), "second")]);
    // Nothing is staged yet.
    let staged = cli
        .diff_file(&rp("README.md"), true, &cancel)
        .await
        .unwrap();
    assert!(text(&staged).0.is_empty());
}

#[tokio::test]
async fn staged_modification() {
    let repo = TestRepo::new();
    repo.write("README.md", b"changed\n");
    repo.git(&["add", "--", "README.md"]);
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let diff = cli
        .diff_file(&rp("README.md"), true, &cancel)
        .await
        .unwrap();
    let (hunks, _) = text(&diff);
    let kinds: Vec<_> = hunks[0].lines.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, vec![LineKind::Deleted, LineKind::Added]);
    let unstaged = cli
        .diff_file(&rp("README.md"), false, &cancel)
        .await
        .unwrap();
    assert!(text(&unstaged).0.is_empty());
}

#[tokio::test]
async fn untracked_file_diffs_against_dev_null() {
    let repo = TestRepo::new();
    repo.write("notes/new file.txt", b"alpha\nbeta\n");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let diff = cli
        .diff_file(&rp("notes/new file.txt"), false, &cancel)
        .await
        .unwrap();
    assert_eq!(diff.path.as_str(), "notes/new file.txt");
    let (hunks, _) = text(&diff);
    assert_eq!(hunks.len(), 1);
    let lines = &hunks[0].lines;
    assert_eq!(lines.len(), 2);
    assert!(
        lines
            .iter()
            .all(|l| l.kind == LineKind::Added && l.old_no.is_none())
    );
    assert_eq!(lines[1].new_no, Some(2));
    assert_eq!(lines[1].text, "beta");
    // Untracked has no staged diff.
    let staged = cli
        .diff_file(&rp("notes/new file.txt"), true, &cancel)
        .await
        .unwrap();
    assert!(text(&staged).0.is_empty());
}

#[tokio::test]
async fn binary_uasset_reports_both_sizes() {
    let repo = TestRepo::new();
    repo.write("Content/Hero.uasset", b"\x00\x01\x02\x03old");
    repo.git(&["add", "--", "Content/Hero.uasset"]);
    repo.git(&["commit", "-m", "add uasset"]);
    repo.write("Content/Hero.uasset", b"\x00\x01\x02\x03new-longer\x00");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    let diff = cli
        .diff_file(&rp("Content/Hero.uasset"), false, &cancel)
        .await
        .unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: Some(7),
            new_size: Some(15)
        }
    );
    // Staged: HEAD side vs index side.
    repo.git(&["add", "--", "Content/Hero.uasset"]);
    let staged = cli
        .diff_file(&rp("Content/Hero.uasset"), true, &cancel)
        .await
        .unwrap();
    assert_eq!(
        staged.kind,
        DiffKind::Binary {
            old_size: Some(7),
            new_size: Some(15)
        }
    );
}

#[tokio::test]
async fn untracked_binary_has_only_new_size() {
    let repo = TestRepo::new();
    repo.write("Content/New.uasset", b"\x00\x00\x00\x00\x00");
    let cli = repo.cli().await;
    let diff = cli
        .diff_file(&rp("Content/New.uasset"), false, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: None,
            new_size: Some(5)
        }
    );
}

#[tokio::test]
async fn deleted_binary_has_no_new_size() {
    let repo = TestRepo::new();
    repo.write("a.uasset", b"\x00abc");
    repo.git(&["add", "--", "a.uasset"]);
    repo.git(&["commit", "-m", "x"]);
    std::fs::remove_file(repo.work.path().join("a.uasset")).unwrap();
    let cli = repo.cli().await;
    let diff = cli
        .diff_file(&rp("a.uasset"), false, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        diff.kind,
        DiffKind::Binary {
            old_size: Some(4),
            new_size: None
        }
    );
}

#[tokio::test]
async fn arabic_and_dash_names_work() {
    let repo = TestRepo::new();
    repo.write("Docs/Levels/مستوى_الكهف.md", "سطر\n".as_bytes());
    repo.write("-dash [x].txt", b"hi\n");
    let cli = repo.cli().await;
    let cancel = CancellationToken::new();
    for name in ["Docs/Levels/مستوى_الكهف.md", "-dash [x].txt"] {
        let diff = cli.diff_file(&rp(name), false, &cancel).await.unwrap();
        assert_eq!(diff.path.as_str(), name);
        let (hunks, _) = text(&diff);
        assert_eq!(hunks[0].lines.len(), 1, "{name}");
    }
    let diff = cli
        .diff_file(&rp("Docs/Levels/مستوى_الكهف.md"), false, &cancel)
        .await
        .unwrap();
    assert_eq!(text(&diff).0[0].lines[0].text, "سطر");
}

#[tokio::test]
async fn crlf_is_kept_as_git_prints_it() {
    let repo = TestRepo::new();
    repo.write("w.txt", b"a\r\nb\r\n");
    let cli = repo.cli().await;
    let diff = cli
        .diff_file(&rp("w.txt"), false, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(text(&diff).0[0].lines[0].text, "a\r");
}
