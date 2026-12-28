mod support;

use barrage_core::graph::{CommitNode, layout};
use barrage_git::{GitError, commit_body, commit_summary, history};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn rev_list(repo: &TestRepo) -> Vec<(String, Vec<String>)> {
    repo.git(&["rev-list", "--parents", "--topo-order", "HEAD"])
        .lines()
        .map(|l| {
            let mut ids = l.split(' ').map(str::to_owned);
            (ids.next().unwrap(), ids.collect())
        })
        .collect()
}

#[test]
fn three_commits_newest_first_with_parents() {
    let repo = TestRepo::new();
    repo.git(&["commit", "--allow-empty", "-m", "second\n\nbody line"]);
    repo.git(&["commit", "--allow-empty", "-m", "third"]);

    let all = history(repo.work.path(), "HEAD", 0, 10).unwrap();
    assert_eq!(all.len(), 3);
    let expected = rev_list(&repo);
    for (got, (id, parents)) in all.iter().zip(&expected) {
        assert_eq!(&got.id, id);
        assert_eq!(&got.parents, parents);
    }
    assert_eq!(all[0].summary, "third");
    assert_eq!(all[1].summary, "second");
    assert_eq!(all[2].summary, "initial");
    assert_eq!(all[0].author_name, "Barrage Test");
    assert_eq!(all[0].author_email, "test@example.invalid");
    assert!(all[0].time > 0);

    let middle = history(repo.work.path(), "HEAD", 1, 1).unwrap();
    assert_eq!(middle.len(), 1);
    assert_eq!(middle[0].summary, "second");
}

#[test]
fn merge_commit_has_two_parents_and_feeds_layout() {
    let repo = TestRepo::new();
    repo.git(&["switch", "-c", "side"]);
    repo.git(&["commit", "--allow-empty", "-m", "side work"]);
    repo.git(&["switch", "main"]);
    repo.git(&["commit", "--allow-empty", "-m", "main work"]);
    repo.git(&["merge", "--no-ff", "-m", "merge side", "side"]);

    let commits = history(repo.work.path(), "HEAD", 0, 100).unwrap();
    assert_eq!(commits.len(), 4);
    assert_eq!(commits[0].parents.len(), 2);
    let nodes: Vec<CommitNode> = commits
        .iter()
        .map(|c| CommitNode {
            id: c.id.clone(),
            parents: c.parents.clone(),
        })
        .collect();
    let rows = layout(&nodes);
    assert_eq!(rows.len(), 4);
}

#[test]
fn every_commit_precedes_its_parents_even_when_dates_disagree() {
    let repo = TestRepo::new();
    // Parent dates are LATER than their children's, so a plain date sort
    // would put a parent before its child.
    let root = repo.commit_at("root", 1_700_003_000);
    repo.git(&["switch", "-c", "side"]);
    repo.commit_at("side child", 1_700_002_000);
    repo.git(&["switch", "main"]);
    repo.commit_at("main child", 1_700_001_000);
    repo.git(&["merge", "--no-ff", "-m", "merge", "side"]);
    let _ = root;

    let commits = history(repo.work.path(), "HEAD", 0, 100).unwrap();
    let pos = |id: &str| commits.iter().position(|c| c.id == id);
    for (i, c) in commits.iter().enumerate() {
        for p in &c.parents {
            let pi = pos(p).expect("parent present in full history");
            assert!(i < pi, "{} appears after its parent {p}", c.id);
        }
    }
    // And the layout contract holds: no lane stays open past the last row.
    let nodes: Vec<CommitNode> = commits
        .iter()
        .map(|c| CommitNode {
            id: c.id.clone(),
            parents: c.parents.clone(),
        })
        .collect();
    assert_eq!(layout(&nodes).len(), nodes.len());
}

#[test]
fn unborn_head_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(dir.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success());
    assert!(history(dir.path(), "HEAD", 0, 10).unwrap().is_empty());
}

#[test]
fn unknown_start_is_a_gix_error() {
    let repo = TestRepo::new();
    match history(repo.work.path(), "no-such-ref", 0, 10) {
        Err(GitError::Gix(msg)) => assert!(!msg.is_empty()),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn default_branch_and_missing_origin_head() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    assert_eq!(cli.default_branch(&cancel).await.unwrap(), "origin/main");

    repo.git(&["remote", "set-head", "origin", "-d"]);
    match cli.default_branch(&cancel).await {
        Err(GitError::NoDefaultBranch { hint }) => {
            assert_eq!(hint, "git remote set-head origin --auto");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn large_repo_settings_are_written_locally() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    cli.apply_large_repo_settings(&cancel).await.unwrap();

    // core.fsmonitor starts a daemon on the next status; never leak it.
    let _ = std::process::Command::new("git")
        .args(["fsmonitor--daemon", "stop"])
        .current_dir(repo.work.path())
        .output();

    let local = repo.git(&[
        "config",
        "--local",
        "--get-regexp",
        r"^(feature|core|index)\.",
    ]);
    for (k, v) in [
        ("feature.manyfiles", "true"),
        ("core.fsmonitor", "true"),
        ("core.untrackedcache", "true"),
        ("index.version", "4"),
    ] {
        assert!(
            local.lines().any(|l| l == format!("{k} {v}")),
            "missing {k}={v} in:\n{local}"
        );
    }
    assert!(cli.has_large_repo_settings(&cancel).await.unwrap());

    // Somebody else's value is not ours to take away.
    repo.git(&["config", "--local", "index.version", "3"]);
    assert!(!cli.has_large_repo_settings(&cancel).await.unwrap());
    cli.remove_large_repo_settings(&cancel).await.unwrap();
    let local = repo.git(&["config", "--local", "--list"]);
    assert!(local.contains("index.version=3"));
    for key in ["feature.manyfiles", "core.fsmonitor", "core.untrackedcache"] {
        assert!(!local.contains(key), "{key} is still in:\n{local}");
    }
}

#[tokio::test]
async fn default_branch_ignores_a_local_branch_named_like_the_remote() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = repo.cli().await;
    // `--short` would print the ambiguous `remotes/origin/main` here.
    repo.git(&["branch", "origin/main", "main"]);
    assert_eq!(cli.default_branch(&cancel).await.unwrap(), "origin/main");
}

#[test]
fn history_from_several_tips_is_one_topological_list_without_duplicates() {
    let repo = TestRepo::new();
    repo.commit_at("main 2", 1_700_000_100);
    repo.git(&["switch", "-c", "feature"]);
    repo.commit_at("feature 1", 1_700_000_200);
    let feature = repo.commit_at("feature 2", 1_700_000_300);
    repo.git(&["switch", "main"]);
    let main = repo.commit_at("main 3", 1_700_000_400);

    let tips = [main.clone(), feature.clone(), main.clone()];
    let all = barrage_git::history_from(repo.work.path(), &tips, 0, 100).unwrap();
    let ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "no duplicates: {ids:?}");
    assert_eq!(
        ids.len(),
        5,
        "initial, main 2, main 3, feature 1, feature 2"
    );
    assert!(ids.contains(&feature.as_str()) && ids.contains(&main.as_str()));
    for (i, c) in all.iter().enumerate() {
        for p in &c.parents {
            let at = ids.iter().position(|x| x == p).unwrap();
            assert!(at > i, "parent {p} must come after its child");
        }
    }
    // Paging is a window over the same order.
    let page = barrage_git::history_from(repo.work.path(), &tips, 2, 2).unwrap();
    assert_eq!(page, all[2..4]);
    assert!(
        barrage_git::history_from(repo.work.path(), &[], 0, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn head_oid_resolves_without_walking_and_is_none_when_unborn() {
    let repo = TestRepo::new();
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(
        barrage_git::head_oid(repo.work.path()).unwrap().as_deref(),
        Some(head.as_str())
    );
    repo.git(&["checkout", "--detach"]);
    assert_eq!(
        barrage_git::head_oid(repo.work.path()).unwrap().as_deref(),
        Some(head.as_str())
    );
    let empty = tempfile::tempdir().unwrap();
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(empty.path())
        .output()
        .unwrap();
    assert_eq!(barrage_git::head_oid(empty.path()).unwrap(), None);
}

#[test]
fn commit_body_is_the_message_after_its_first_line() {
    let repo = TestRepo::new();
    let body_of = |message: &str| {
        repo.git(&[
            "commit",
            "--allow-empty",
            "--cleanup=verbatim",
            "-m",
            message,
        ]);
        let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        commit_body(repo.work.path(), &id).unwrap()
    };
    assert_eq!(body_of("only a title"), "");
    assert_eq!(
        body_of("title\n\n\nfirst\n\n  - second\n\n"),
        "first\n\n  - second"
    );
    // Written on Windows, and without the empty line that git asks for.
    assert_eq!(body_of("title\r\nfirst\r\nsecond\r\n"), "first\nsecond");

    assert!(matches!(
        commit_body(repo.work.path(), "not-hex"),
        Err(GitError::Gix(_))
    ));
}

#[test]
fn commit_summary_reads_one_commit_without_a_walk() {
    let repo = TestRepo::new();
    repo.git(&["commit", "--allow-empty", "-m", "tip\n\nbody"]);
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let parent = repo.git(&["rev-parse", "HEAD~1"]).trim().to_owned();

    let c = commit_summary(repo.work.path(), &id).unwrap();
    assert_eq!(c.id, id);
    assert_eq!(c.parents, [parent]);
    assert_eq!(c.summary, "tip");
    assert_eq!(c.author_name, "Barrage Test");
    assert!(c.time > 0);

    assert!(matches!(
        commit_summary(repo.work.path(), "not-hex"),
        Err(GitError::Gix(_))
    ));
}
