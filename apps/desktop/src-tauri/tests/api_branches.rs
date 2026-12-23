#[path = "../../../../crates/barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    ffi::OsString,
    net::TcpListener,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use barrage_core::graph::{CommitNode, layout};
use barrage_gate_lib::{
    AppState,
    api::{
        branches, changes, history,
        history::{HistoryPage, RefKind},
        repo,
    },
    error::ApiError,
};
use barrage_store::Store;
use serde_json::json;
use support::TestRepo;

fn hermetic_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), home.join("gitconfig").into()),
        ("HOME".into(), home.into()),
        ("USERPROFILE".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.into()),
    ]
}

fn state_for(repo: &TestRepo) -> AppState {
    AppState::new(Store::open_in_memory().unwrap()).with_git_env(hermetic_env(repo.home()))
}

fn path_str(repo: &TestRepo) -> String {
    repo.work.path().to_str().unwrap().to_owned()
}

async fn opened() -> (TestRepo, AppState) {
    let repo = TestRepo::new();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    (repo, state)
}

// ---------------------------------------------------------------- branches

#[tokio::test]
async fn list_reports_head_upstream_and_counts() {
    let (repo, state) = opened().await;
    repo.commit_at("local only", 1_700_000_100);
    let listed = branches::list(&state).await.unwrap();
    assert_eq!(listed.len(), 1);
    let main = &listed[0];
    assert_eq!(main.name, "main");
    assert!(main.is_head);
    assert_eq!(main.upstream.as_deref(), Some("origin/main"));
    assert_eq!((main.ahead, main.behind), (1, 0));
    assert_eq!(
        serde_json::to_value(main).unwrap(),
        json!({"name":"main","upstream":"origin/main","ahead":1,"behind":0,"isHead":true})
    );
}

#[tokio::test]
async fn create_switch_and_delete_a_branch() {
    let (repo, state) = opened().await;
    branches::create(&state, "feature/hero", "main")
        .await
        .unwrap();
    let names = |l: Vec<branches::BranchView>| l.into_iter().map(|b| b.name).collect::<Vec<_>>();
    assert_eq!(
        names(branches::list(&state).await.unwrap()),
        ["feature/hero", "main"]
    );

    branches::switch(&state, "feature/hero").await.unwrap();
    let head = branches::list(&state)
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.is_head)
        .unwrap();
    assert_eq!(head.name, "feature/hero");
    assert_eq!(
        repo.git(&["branch", "--show-current"]).trim(),
        "feature/hero"
    );

    branches::switch(&state, "main").await.unwrap();
    branches::delete(&state, "feature/hero").await.unwrap();
    assert_eq!(names(branches::list(&state).await.unwrap()), ["main"]);
}

#[tokio::test]
async fn switch_on_a_dirty_tree_is_dirty_worktree() {
    let (repo, state) = opened().await;
    branches::create(&state, "other", "main").await.unwrap();
    repo.write("README.md", b"changed\n");
    let err = branches::switch(&state, "other").await.unwrap_err();
    assert_eq!(err.kind, "dirty_worktree");
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
}

#[tokio::test]
async fn bad_names_and_unmerged_deletes_are_rejected() {
    let (repo, state) = opened().await;
    assert_eq!(
        branches::create(&state, "bad name", "main")
            .await
            .unwrap_err()
            .kind,
        "invalid_ref_name"
    );
    assert_eq!(
        branches::create(&state, "x", "no-such-start")
            .await
            .unwrap_err()
            .kind,
        "invalid_ref_name"
    );
    // `-d` only: an unmerged branch is refused (git exits non-zero).
    branches::create(&state, "wip", "main").await.unwrap();
    branches::switch(&state, "wip").await.unwrap();
    repo.commit_at("wip work", 1_700_000_200);
    branches::switch(&state, "main").await.unwrap();
    assert_eq!(
        branches::delete(&state, "wip").await.unwrap_err().kind,
        "process"
    );
}

#[tokio::test]
async fn fetch_pull_and_push_move_commits() {
    let (repo, state) = opened().await;
    // Someone else pushes.
    let other = repo.clone_second();
    other.write("theirs.txt", b"hi\n");
    other.git(&["add", "--", "theirs.txt"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);

    branches::fetch(&state).await.unwrap();
    let main = &branches::list(&state).await.unwrap()[0];
    assert_eq!((main.ahead, main.behind), (0, 1));

    branches::pull(&state).await.unwrap();
    assert!(repo.work.path().join("theirs.txt").exists());

    repo.commit_at("mine", 1_700_000_300);
    branches::push(&state, "main", false).await.unwrap();
    let main = &branches::list(&state).await.unwrap()[0];
    assert_eq!((main.ahead, main.behind), (0, 0));
}

#[tokio::test]
async fn push_with_set_upstream_publishes_a_new_branch() {
    let (repo, state) = opened().await;
    branches::create(&state, "feature", "main").await.unwrap();
    branches::switch(&state, "feature").await.unwrap();
    repo.commit_at("feature work", 1_700_000_400);
    branches::push(&state, "feature", true).await.unwrap();
    let feature = branches::list(&state)
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.name == "feature")
        .unwrap();
    assert_eq!(feature.upstream.as_deref(), Some("origin/feature"));
}

#[tokio::test]
async fn diverged_pull_is_refused_not_merged() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.write("theirs.txt", b"hi\n");
    other.git(&["add", "--", "theirs.txt"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);
    repo.commit_at("mine", 1_700_000_500);
    let err = branches::pull(&state).await.unwrap_err();
    assert_eq!(err.kind, "process", "ff-only pull must fail on divergence");
}

#[tokio::test]
async fn branch_operations_are_journaled() {
    let (_repo, state) = opened().await;
    let before = state.journal_len().unwrap();
    branches::create(&state, "j", "main").await.unwrap();
    branches::switch(&state, "j").await.unwrap();
    branches::switch(&state, "main").await.unwrap();
    branches::delete(&state, "j").await.unwrap();
    assert_eq!(state.journal_len().unwrap(), before + 4);
}

#[tokio::test]
async fn every_command_without_a_repo_is_no_repository() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    let kind = |e: ApiError| e.kind;
    assert_eq!(
        kind(branches::list(&state).await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::create(&state, "a", "HEAD").await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::switch(&state, "a").await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::delete(&state, "a").await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::fetch(&state).await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::pull(&state).await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::push(&state, "a", false).await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(branches::cancel_network(&state).await.unwrap_err()),
        "no_repository"
    );
    assert_eq!(
        kind(history::page(&state, 0, 10).await.unwrap_err()),
        "no_repository"
    );
}

// -------------------------------------------------------- busy and cancel

/// A TCP server that accepts connections and never answers, so a git
/// transfer to it hangs until cancelled.
struct HangingRemote {
    port: u16,
    accepted: Arc<AtomicUsize>,
}

impl HangingRemote {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming().flatten() {
                held.push(stream); // keep open, never reply
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { port, accepted }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/x.git", self.port)
    }

    async fn wait_for_connection(&self) {
        for _ in 0..300 {
            if self.accepted.load(Ordering::SeqCst) > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("git never connected to the hanging remote");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_network_operation_is_busy_and_cancel_ends_the_first() {
    let (repo, state) = opened().await;
    let remote = HangingRemote::start();
    repo.git(&["remote", "set-url", "--push", "origin", &remote.url()]);

    let first = tokio::spawn({
        let state = state.clone();
        async move { branches::push(&state, "main", false).await }
    });
    remote.wait_for_connection().await;

    // Same slot for every network operation.
    assert_eq!(
        branches::push(&state, "main", false)
            .await
            .unwrap_err()
            .kind,
        "busy"
    );
    assert_eq!(branches::fetch(&state).await.unwrap_err().kind, "busy");
    assert_eq!(branches::pull(&state).await.unwrap_err().kind, "busy");

    // Other work in the same repository is unaffected by the running push.
    changes::status(&state).await.unwrap();
    branches::list(&state).await.unwrap();

    branches::cancel_network(&state).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(20), first)
        .await
        .expect("push did not end after cancel")
        .unwrap();
    // `git push` is not index-writing, so the engine reports the process
    // layer's cancellation directly.
    assert_eq!(result.unwrap_err().kind, "cancelled");

    // The slot is free again and the replacement token is live: a fetch from
    // the (unchanged) fetch URL works, and other operations still do.
    branches::fetch(&state).await.unwrap();
    changes::status(&state).await.unwrap();
}

#[tokio::test]
async fn cancel_network_with_nothing_running_is_harmless() {
    let (_repo, state) = opened().await;
    branches::cancel_network(&state).await.unwrap();
    branches::fetch(&state).await.unwrap();
}

// ------------------------------------------------------------------ history

/// Linear root, two side branches merged back, then a run of linear commits,
/// so older pages hold lanes that open and close.
fn branchy_repo() -> TestRepo {
    let repo = TestRepo::new();
    let mut t = 1_700_001_000;
    let mut tick = || {
        t += 60;
        t
    };
    repo.commit_at("base 1", tick());
    repo.git(&["switch", "-c", "side"]);
    repo.commit_at("side 1", tick());
    repo.commit_at("side 2", tick());
    repo.git(&["switch", "main"]);
    repo.commit_at("main 1", tick());
    repo.git(&["switch", "-c", "side2"]);
    repo.commit_at("side2 1", tick());
    repo.git(&["switch", "main"]);
    repo.commit_at("main 2", tick());
    let date = format!("{} +0000", tick());
    for branch in ["side", "side2"] {
        repo.git_env(
            &["merge", "--no-ff", "-m", &format!("merge {branch}"), branch],
            &[("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)],
        );
    }
    for i in 0..6 {
        repo.commit_at(&format!("tail {i}"), tick());
    }
    repo
}

fn nodes_of(repo: &TestRepo) -> Vec<CommitNode> {
    barrage_git::history(repo.work.path(), "HEAD", 0, 10_000)
        .unwrap()
        .into_iter()
        .map(|c| CommitNode {
            id: c.id,
            parents: c.parents,
        })
        .collect()
}

async fn all_pages(state: &AppState, size: usize) -> Vec<history::HistoryRow> {
    let mut rows = Vec::new();
    loop {
        let page = history::page(state, rows.len(), size).await.unwrap();
        rows.extend(page.rows);
        if !page.has_more {
            return rows;
        }
    }
}

#[tokio::test]
async fn paged_graph_columns_equal_one_full_layout() {
    let repo = branchy_repo();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let nodes = nodes_of(&repo);
    let expected = layout(&nodes);
    assert!(nodes.len() >= 12, "need several pages: {}", nodes.len());

    for size in [2, 3, 5, 50] {
        let rows = all_pages(&state, size).await;
        assert_eq!(rows.len(), nodes.len(), "page size {size}");
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.id, nodes[i].id, "order, page size {size}, row {i}");
            let g = &expected[i];
            assert_eq!(
                (row.graph.column, &row.graph.parent_columns, row.graph.width),
                (g.column, &g.parent_columns, g.width),
                "graph of row {i} with page size {size}"
            );
        }
    }

    // The test is only meaningful if pages laid out on their own would differ
    // somewhere (open lanes crossing a page boundary).
    let differs = (0..nodes.len()).step_by(2).any(|start| {
        let end = (start + 2).min(nodes.len());
        layout(&nodes[start..end]).as_slice() != &expected[start..end]
    });
    assert!(
        differs,
        "fixture must leave lanes open across a boundary: {:?}",
        expected
            .iter()
            .map(|g| (g.column, g.width))
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn pages_have_has_more_and_row_fields() {
    let (repo, state) = opened().await;
    for i in 0..4 {
        repo.commit_at(&format!("c{i}"), 1_700_002_000 + i * 10);
    }
    // 5 commits: initial + 4.
    let p0 = history::page(&state, 0, 2).await.unwrap();
    assert_eq!(p0.rows.len(), 2);
    assert!(p0.has_more);
    let p2 = history::page(&state, 4, 2).await.unwrap();
    assert_eq!(p2.rows.len(), 1);
    assert!(!p2.has_more);
    let exact = history::page(&state, 0, 5).await.unwrap();
    assert!(!exact.has_more, "exactly the last commit: nothing more");
    let beyond = history::page(&state, 50, 5).await.unwrap();
    assert!(beyond.rows.is_empty() && !beyond.has_more);

    let first = &p0.rows[0];
    assert_eq!(first.summary, "c3");
    assert_eq!(first.author_name, "Barrage Test");
    assert_eq!(first.time, 1_700_002_030);
    assert_eq!(first.id.len(), 40);
    assert_eq!(first.short_id, first.id[..7]);
    assert_eq!(first.parents, [p0.rows[1].id.clone()]);
    let json = serde_json::to_value(first).unwrap();
    for key in [
        "id",
        "shortId",
        "parents",
        "summary",
        "authorName",
        "time",
        "refs",
        "graph",
    ] {
        assert!(json.get(key).is_some(), "missing key {key}: {json}");
    }
    assert!(json["graph"].get("parentColumns").is_some());
    assert_eq!(json["graph"]["column"], 0);
    let page = serde_json::to_value(&p0).unwrap();
    assert!(page.get("hasMore").is_some());
}

#[tokio::test]
async fn ref_labels_cover_head_remote_local_and_tags() {
    let (repo, state) = opened().await;
    repo.git(&["tag", "v1"]);
    repo.git(&["tag", "-a", "v1-annotated", "-m", "release"]);
    repo.git(&["branch", "topic"]);
    let page = history::page(&state, 0, 10).await.unwrap();
    let tip = &page.rows[0];
    let has = |name: &str, kind: RefKind| tip.refs.iter().any(|r| r.name == name && r.kind == kind);
    assert!(has("main", RefKind::Head), "{:?}", tip.refs);
    assert!(has("origin/main", RefKind::Remote), "{:?}", tip.refs);
    assert!(has("topic", RefKind::Local), "{:?}", tip.refs);
    assert!(has("v1", RefKind::Tag), "{:?}", tip.refs);
    assert!(has("v1-annotated", RefKind::Tag), "{:?}", tip.refs);
    assert!(
        !tip.refs.iter().any(|r| r.name.ends_with("HEAD")),
        "origin/HEAD is not a label"
    );
    // Head first, then local, remote, tags.
    assert_eq!(tip.refs[0].kind, RefKind::Head);
    let json = serde_json::to_value(&tip.refs[0]).unwrap();
    assert_eq!(json, json!({"name":"main","kind":"head"}));

    // A new branch at the same commit shows up without any new commit: labels
    // are not cached with the tip.
    repo.git(&["branch", "late"]);
    let page = history::page(&state, 0, 10).await.unwrap();
    assert!(page.rows[0].refs.iter().any(|r| r.name == "late"));
}

#[tokio::test]
async fn the_walk_is_cached_per_tip_and_dropped_when_head_moves() {
    let repo = branchy_repo();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let p0 = history::page(&state, 0, 5).await.unwrap();
    let walks = state.history_walk_count();
    assert!(walks >= 1);
    // Re-reading rows that are already cached walks nothing.
    let again = history::page(&state, 0, 5).await.unwrap();
    let inner = history::page(&state, 2, 3).await.unwrap();
    assert_eq!(state.history_walk_count(), walks);
    assert_eq!(again.rows[0].id, p0.rows[0].id);
    assert_eq!(inner.rows[0].id, p0.rows[2].id);

    // HEAD moves: the cache is dropped and the new commit leads.
    let new = repo.commit_at("fresh", 1_800_000_000);
    let after = history::page(&state, 0, 5).await.unwrap();
    assert_eq!(after.rows[0].id, new);
    assert!(state.history_walk_count() > walks);
    assert_eq!(after.rows[1].id, p0.rows[0].id);
}

#[tokio::test]
async fn switching_repositories_drops_the_history_cache() {
    let first = branchy_repo();
    let second = TestRepo::new();
    let state = state_for(&first);
    repo::open(&state, &path_str(&first)).await.unwrap();
    let a = history::page(&state, 0, 3).await.unwrap();
    repo::open(&state, &path_str(&second)).await.unwrap();
    let b = history::page(&state, 0, 3).await.unwrap();
    assert_eq!(b.rows.len(), 1, "second repo has one commit");
    assert_ne!(a.rows[0].id, b.rows[0].id);
}

#[test]
fn history_page_type_is_exported() {
    let _ = |p: HistoryPage| p.has_more;
}
