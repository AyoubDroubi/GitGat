mod support;

use barrage_core::graph::{CommitNode, layout};
use barrage_git::{GitCli, GitError, history};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

async fn open(path: &std::path::Path) -> GitCli {
    GitCli::open(path, &CancellationToken::new()).await.unwrap()
}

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
    let cli = open(repo.work.path()).await;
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
    let cli = open(repo.work.path()).await;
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
}

#[tokio::test]
async fn default_branch_ignores_a_local_branch_named_like_the_remote() {
    let repo = TestRepo::new();
    let cancel = CancellationToken::new();
    let cli = open(repo.work.path()).await;
    // `--short` would print the ambiguous `remotes/origin/main` here.
    repo.git(&["branch", "origin/main", "main"]);
    assert_eq!(cli.default_branch(&cancel).await.unwrap(), "origin/main");
}
