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
        repo, settings,
    },
    error::ApiError,
};
use barrage_git::OperationSlot;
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
    let listed = branches::list(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    let main = &listed[0];
    assert_eq!(main.name, "main");
    assert!(main.is_head);
    assert_eq!(main.upstream.as_deref(), Some("origin/main"));
    assert_eq!((main.ahead, main.behind), (1, 0));
    assert_eq!(
        serde_json::to_value(main).unwrap(),
        json!({"name":"main","upstream":"origin/main","ahead":1,"behind":0,"isHead":true,"gone":false,"tipSummary":"local only"})
    );
}

#[tokio::test]
async fn a_push_is_measured_without_changing_anything() {
    let (repo, state) = opened().await;
    repo.write("a.txt", b"four");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "text"]);
    let size = branches::push_size(&state, state.current_generation(), "main")
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(size).unwrap(),
        serde_json::json!({ "commits": 1, "files": 1, "bytes": 4, "unmeasured": 0 })
    );
}

#[tokio::test]
async fn list_remote_reports_remote_branches_with_their_tip() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.git(&["switch", "-c", "feature/archer-ai"]);
    other.write("ai.txt", b"ai\n");
    other.git(&["add", "--", "ai.txt"]);
    other.git(&["commit", "-m", "archer ai"]);
    other.git(&["push", "-u", "origin", "feature/archer-ai"]);
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();

    let remote = branches::list_remote(&state, state.current_generation())
        .await
        .unwrap();
    let names: Vec<&str> = remote.iter().map(|b| b.name.as_str()).collect();
    // Sorted by name; `origin/HEAD` is a pointer, not a branch.
    assert_eq!(names, ["origin/feature/archer-ai", "origin/main"]);
    let archer = &remote[0];
    assert_eq!(archer.summary, "archer ai");
    assert_eq!(archer.author_name, "Barrage Test B");
    assert_eq!(
        archer.target,
        repo.git(&["rev-parse", "origin/feature/archer-ai"]).trim()
    );
    let value = serde_json::to_value(archer).unwrap();
    let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["authorName", "name", "summary", "target", "time"]);
}

#[tokio::test]
async fn create_switch_and_delete_a_branch() {
    let (repo, state) = opened().await;
    branches::create(&state, state.current_generation(), "feature/hero", "main")
        .await
        .unwrap();
    let names = |l: Vec<branches::BranchView>| l.into_iter().map(|b| b.name).collect::<Vec<_>>();
    assert_eq!(
        names(
            branches::list(&state, state.current_generation())
                .await
                .unwrap()
        ),
        ["feature/hero", "main"]
    );

    branches::switch(&state, state.current_generation(), "feature/hero")
        .await
        .unwrap();
    let head = branches::list(&state, state.current_generation())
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

    branches::switch(&state, state.current_generation(), "main")
        .await
        .unwrap();
    branches::delete(&state, state.current_generation(), "feature/hero")
        .await
        .unwrap();
    assert_eq!(
        names(
            branches::list(&state, state.current_generation())
                .await
                .unwrap()
        ),
        ["main"]
    );
}

#[tokio::test]
async fn switch_on_a_dirty_tree_is_dirty_worktree() {
    let (repo, state) = opened().await;
    branches::create(&state, state.current_generation(), "other", "main")
        .await
        .unwrap();
    repo.write("README.md", b"changed\n");
    let err = branches::switch(&state, state.current_generation(), "other")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "dirty_worktree");
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
}

#[tokio::test]
async fn bad_names_and_unmerged_deletes_are_rejected() {
    let (repo, state) = opened().await;
    assert_eq!(
        branches::create(&state, state.current_generation(), "bad name", "main")
            .await
            .unwrap_err()
            .kind,
        "invalid_ref_name"
    );
    assert_eq!(
        branches::create(&state, state.current_generation(), "x", "no-such-start")
            .await
            .unwrap_err()
            .kind,
        "invalid_ref_name"
    );
    // `-d` only: an unmerged branch is refused with its own kind, and the
    // message never suggests git's `-D`.
    branches::create(&state, state.current_generation(), "wip", "main")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "wip")
        .await
        .unwrap();
    repo.commit_at("wip work", 1_700_000_200);
    branches::switch(&state, state.current_generation(), "main")
        .await
        .unwrap();
    let err = branches::delete(&state, state.current_generation(), "wip")
        .await
        .unwrap_err();
    assert_eq!(err.kind, "not_fully_merged");
    assert_eq!(
        err.message,
        "This branch has commits that aren't merged. Merge it first — Barrage Gate never force-deletes."
    );
    assert!(!err.message.contains("-D"));
    assert!(repo.git(&["branch", "--list", "wip"]).contains("wip"));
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

    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    let main = &branches::list(&state, state.current_generation())
        .await
        .unwrap()[0];
    assert_eq!((main.ahead, main.behind), (0, 1));

    branches::pull(&state, state.current_generation())
        .await
        .unwrap();
    assert!(repo.work.path().join("theirs.txt").exists());

    repo.commit_at("mine", 1_700_000_300);
    branches::push(&state, state.current_generation(), "main", false)
        .await
        .unwrap();
    let main = &branches::list(&state, state.current_generation())
        .await
        .unwrap()[0];
    assert_eq!((main.ahead, main.behind), (0, 0));
}

#[tokio::test]
async fn push_with_set_upstream_publishes_a_new_branch() {
    let (repo, state) = opened().await;
    branches::create(&state, state.current_generation(), "feature", "main")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "feature")
        .await
        .unwrap();
    repo.commit_at("feature work", 1_700_000_400);
    branches::push(&state, state.current_generation(), "feature", true)
        .await
        .unwrap();
    let feature = branches::list(&state, state.current_generation())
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
    let err = branches::pull(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "diverged", "ff-only pull must fail on divergence");
    assert_eq!(
        err.message,
        "Your branch and the remote have both changed. Fast-forward isn't possible."
    );
    for hint in ["rebase", "merge", "hint:"] {
        assert!(!err.message.contains(hint), "{hint} in {}", err.message);
    }
    assert!(!repo.work.path().join("theirs.txt").exists());
}

#[tokio::test]
async fn a_combine_does_what_was_shown() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.write("theirs.txt", b"hi\n");
    other.git(&["add", "--", "theirs.txt"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);
    repo.commit_at("mine", 1_700_000_500);
    let id = state.current_generation();
    branches::fetch(&state, id).await.unwrap();
    let plan = branches::combine_preview(&state, id).await.unwrap();
    assert_eq!(plan.files, ["theirs.txt"]);
    let shown = serde_json::to_value(&plan).unwrap();
    assert_eq!(shown["theirsCount"], 1);
    assert_eq!(shown["inTheWay"], serde_json::json!([]));
    assert_eq!(shown["commits"][0]["summary"], "theirs");
    assert!(!repo.work.path().join("theirs.txt").exists());
    branches::combine(&state, id, &plan.ours, &plan.theirs, &Default::default())
        .await
        .unwrap();
    assert!(repo.work.path().join("theirs.txt").exists());
    let list = branches::list(&state, id).await.unwrap();
    let main = list.iter().find(|b| b.name == "main").unwrap();
    assert_eq!((main.ahead, main.behind), (2, 0));
}

#[tokio::test]
async fn a_check_of_the_server_finds_commits_and_is_not_recorded() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.write("theirs.txt", b"hi\n");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);
    let before = state.journal_len().unwrap();
    let id = state.current_generation();
    branches::check_server(&state, id).await.unwrap();
    assert_eq!(branches::list(&state, id).await.unwrap()[0].behind, 1);
    assert_eq!(state.journal_len().unwrap(), before);
    assert!(!repo.work.path().join("theirs.txt").exists());
}

#[tokio::test]
async fn branch_operations_are_journaled() {
    let (_repo, state) = opened().await;
    let before = state.journal_len().unwrap();
    branches::create(&state, state.current_generation(), "j", "main")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "j")
        .await
        .unwrap();
    branches::switch(&state, state.current_generation(), "main")
        .await
        .unwrap();
    branches::delete(&state, state.current_generation(), "j")
        .await
        .unwrap();
    assert_eq!(state.journal_len().unwrap(), before + 4);
}

#[tokio::test]
async fn every_command_without_a_repo_is_no_repository() {
    let state = AppState::new(Store::open_in_memory().unwrap());
    let kind = |e: ApiError| e.kind;
    assert_eq!(
        kind(
            branches::list(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::create(&state, state.current_generation(), "a", "HEAD")
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::switch(&state, state.current_generation(), "a")
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::delete(&state, state.current_generation(), "a")
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::list_remote(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::fetch(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::pull(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::push(&state, state.current_generation(), "a", false)
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::cancel_network(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            branches::detect_default_branch(&state, state.current_generation())
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            history::page(&state, state.current_generation(), 0, 10)
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            history::files(&state, state.current_generation(), &"a".repeat(40))
                .await
                .unwrap_err()
        ),
        "no_repository"
    );
    assert_eq!(
        kind(
            history::file_diff(
                &state,
                state.current_generation(),
                &"a".repeat(40),
                "a.txt",
                false,
                false
            )
            .await
            .unwrap_err()
        ),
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

/// The window shows a commit as soon as it is there. On a busy disk its line in
/// the journal comes seconds later, and a click in between was refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_click_waits_for_the_journal_of_the_operation_before() {
    let repo = TestRepo::new();
    let folder = tempfile::tempdir().unwrap();
    let data = folder.path().join("data.db");
    let state = AppState::new(Store::open(&data).unwrap()).with_git_env(hermetic_env(repo.home()));
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let id = state.current_generation();
    repo.write("one.txt", b"one\n");
    repo.write("two.txt", b"two\n");
    repo.git(&["add", "one.txt"]);
    let head = repo.git(&["rev-parse", "HEAD"]);

    // Nothing can be written into the data of Gate now.
    let slow = rusqlite::Connection::open(&data).unwrap();
    slow.execute_batch("BEGIN IMMEDIATE").unwrap();
    let commit = tokio::spawn({
        let state = state.clone();
        async move { changes::commit(&state, id, "One").await }
    });
    for _ in 0..200 {
        if repo.git(&["rev-parse", "HEAD"]) != head {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_ne!(repo.git(&["rev-parse", "HEAD"]), head);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let stage = tokio::spawn({
        let state = state.clone();
        async move { changes::stage(&state, id, vec!["two.txt".to_owned()]).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!commit.is_finished(), "the journal did not wait");
    slow.execute_batch("COMMIT").unwrap();

    stage.await.unwrap().unwrap();
    commit.await.unwrap().unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]).trim(),
        "two.txt"
    );
    assert_eq!(state.journal_len().unwrap(), 1);
}

/// Nobody started the check, so nobody may have to wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_hangs_ends_for_what_a_person_clicks() {
    let (repo, state) = opened().await;
    repo.write("later.txt", b"later\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "later"]);
    let head = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let remote = HangingRemote::start();
    repo.git(&["remote", "set-url", "origin", &remote.url()]);
    let id = state.current_generation();
    let check = tokio::spawn({
        let state = state.clone();
        async move { branches::check_server(&state, id).await }
    });
    remote.wait_for_connection().await;
    assert_eq!(
        branches::check_server(&state, id).await.unwrap_err().kind,
        "busy"
    );

    branches::revert(&state, id, &head, &head).await.unwrap();
    assert!(!repo.work.path().join("later.txt").exists());
    assert_eq!(check.await.unwrap().unwrap_err().kind, "cancelled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_network_operation_is_busy_and_cancel_ends_the_first() {
    let (repo, state) = opened().await;
    let remote = HangingRemote::start();
    repo.git(&["remote", "set-url", "--push", "origin", &remote.url()]);

    let first = tokio::spawn({
        let state = state.clone();
        async move { branches::push(&state, state.current_generation(), "main", false).await }
    });
    remote.wait_for_connection().await;

    // Same slot for every network operation.
    assert_eq!(
        branches::push(&state, state.current_generation(), "main", false)
            .await
            .unwrap_err()
            .kind,
        "busy"
    );
    assert_eq!(
        branches::fetch(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "busy"
    );
    assert_eq!(
        branches::pull(&state, state.current_generation())
            .await
            .unwrap_err()
            .kind,
        "busy"
    );

    // Other work in the same repository is unaffected by the running push.
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
    branches::list(&state, state.current_generation())
        .await
        .unwrap();

    branches::cancel_network(&state, state.current_generation())
        .await
        .unwrap();
    let result = tokio::time::timeout(Duration::from_secs(20), first)
        .await
        .expect("push did not end after cancel")
        .unwrap();
    // `git push` is not index-writing, so the engine reports the process
    // layer's cancellation directly.
    assert_eq!(result.unwrap_err().kind, "cancelled");

    // The slot is free again and the replacement token is live: a fetch from
    // the (unchanged) fetch URL works, and other operations still do.
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    changes::status(&state, state.current_generation())
        .await
        .unwrap();
}

#[tokio::test]
async fn cancel_network_with_nothing_running_is_harmless() {
    let (_repo, state) = opened().await;
    branches::cancel_network(&state, state.current_generation())
        .await
        .unwrap();
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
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
        let page = history::page(state, state.current_generation(), rows.len(), size)
            .await
            .unwrap();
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
    let p0 = history::page(&state, state.current_generation(), 0, 2)
        .await
        .unwrap();
    assert_eq!(p0.rows.len(), 2);
    assert!(p0.has_more);
    let p2 = history::page(&state, state.current_generation(), 4, 2)
        .await
        .unwrap();
    assert_eq!(p2.rows.len(), 1);
    assert!(!p2.has_more);
    let exact = history::page(&state, state.current_generation(), 0, 5)
        .await
        .unwrap();
    assert!(!exact.has_more, "exactly the last commit: nothing more");
    let beyond = history::page(&state, state.current_generation(), 50, 5)
        .await
        .unwrap();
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
    let page = history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap();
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
    let page = history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap();
    assert!(page.rows[0].refs.iter().any(|r| r.name == "late"));
}

#[tokio::test]
async fn the_walk_is_cached_per_tip_and_dropped_when_head_moves() {
    let repo = branchy_repo();
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();
    let p0 = history::page(&state, state.current_generation(), 0, 5)
        .await
        .unwrap();
    let walks = state.history_walk_count();
    assert!(walks >= 1);
    // Re-reading rows that are already cached walks nothing.
    let again = history::page(&state, state.current_generation(), 0, 5)
        .await
        .unwrap();
    let inner = history::page(&state, state.current_generation(), 2, 3)
        .await
        .unwrap();
    assert_eq!(state.history_walk_count(), walks);
    assert_eq!(again.rows[0].id, p0.rows[0].id);
    assert_eq!(inner.rows[0].id, p0.rows[2].id);

    // HEAD moves: the cache is dropped and the new commit leads.
    let new = repo.commit_at("fresh", 1_800_000_000);
    let after = history::page(&state, state.current_generation(), 0, 5)
        .await
        .unwrap();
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
    let a = history::page(&state, state.current_generation(), 0, 3)
        .await
        .unwrap();
    repo::open(&state, &path_str(&second)).await.unwrap();
    let b = history::page(&state, state.current_generation(), 0, 3)
        .await
        .unwrap();
    assert_eq!(b.rows.len(), 1, "second repo has one commit");
    assert_ne!(a.rows[0].id, b.rows[0].id);
}

#[test]
fn history_page_type_is_exported() {
    let _ = |p: HistoryPage| p.has_more;
}

// ------------------------------------------------- all-branches history

/// Tips the way the UI's "all branches" view sees them: every local and
/// remote branch plus HEAD.
fn all_tips(repo: &TestRepo) -> Vec<String> {
    let mut tips: Vec<String> = repo
        .git(&[
            "for-each-ref",
            "--format=%(objectname)",
            "refs/heads",
            "refs/remotes",
        ])
        .lines()
        .map(str::to_owned)
        .collect();
    tips.push(repo.git(&["rev-parse", "HEAD"]).trim().to_owned());
    tips
}

#[tokio::test]
async fn a_commit_only_on_a_remote_branch_is_listed_with_its_chip() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.git(&["switch", "-c", "feature/archer-ai"]);
    other.write("ai.txt", b"ai\n");
    other.git(&["add", "--", "ai.txt"]);
    other.git(&["commit", "-m", "archer ai"]);
    other.git(&["push", "-u", "origin", "feature/archer-ai"]);

    // Before the fetch nothing is known locally.
    let before = history::page(&state, state.current_generation(), 0, 20)
        .await
        .unwrap();
    assert!(before.rows.iter().all(|r| r.summary != "archer ai"));

    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    let page = history::page(&state, state.current_generation(), 0, 20)
        .await
        .unwrap();
    let row = page
        .rows
        .iter()
        .find(|r| r.summary == "archer ai")
        .unwrap_or_else(|| panic!("teammate's commit missing: {:?}", page.rows));
    assert!(
        row.refs
            .iter()
            .any(|l| l.name == "origin/feature/archer-ai" && l.kind == RefKind::Remote),
        "{:?}",
        row.refs
    );

    // A local branch that is not checked out shows up too.
    repo.git(&["switch", "-c", "wip"]);
    repo.commit_at("wip only", 1_700_003_000);
    repo.git(&["switch", "main"]);
    let page = history::page(&state, state.current_generation(), 0, 20)
        .await
        .unwrap();
    let wip = page.rows.iter().find(|r| r.summary == "wip only").unwrap();
    assert!(
        wip.refs
            .iter()
            .any(|l| l.name == "wip" && l.kind == RefKind::Local)
    );
}

#[tokio::test]
async fn paged_graph_equals_one_full_layout_with_several_tips() {
    let repo = branchy_repo();
    // Unmerged branches and a remote-only line, so lanes depend on the tips.
    repo.git(&["switch", "-c", "lone"]);
    repo.commit_at("lone 1", 1_700_005_000);
    repo.commit_at("lone 2", 1_700_005_100);
    repo.git(&["push", "origin", "lone"]);
    repo.commit_at("lone 3", 1_700_005_200);
    repo.git(&["switch", "main"]);
    repo.git(&["switch", "-c", "other", "HEAD~3"]);
    repo.commit_at("other 1", 1_700_006_000);
    repo.git(&["switch", "main"]);
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let all = barrage_git::history_from(repo.work.path(), &all_tips(&repo), 0, 10_000).unwrap();
    let nodes: Vec<CommitNode> = all
        .iter()
        .map(|c| CommitNode {
            id: c.id.clone(),
            parents: c.parents.clone(),
        })
        .collect();
    let expected = layout(&nodes);
    for size in [2, 4, 50] {
        let rows = all_pages(&state, size).await;
        assert_eq!(rows.len(), nodes.len(), "page size {size}");
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.id, nodes[i].id);
            let g = &expected[i];
            assert_eq!(
                (row.graph.column, &row.graph.parent_columns, row.graph.width),
                (g.column, &g.parent_columns, g.width),
                "row {i}, page size {size}"
            );
        }
    }
}

#[tokio::test]
async fn a_detached_head_gets_a_head_label() {
    let (repo, state) = opened().await;
    repo.commit_at("second", 1_700_007_000);
    repo.git(&["checkout", "--detach", "HEAD~1"]);
    let page = history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap();
    let detached_oid = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let row = page.rows.iter().find(|r| r.id == detached_oid).unwrap();
    assert!(
        row.refs
            .iter()
            .any(|l| l.name == "HEAD" && l.kind == RefKind::Head),
        "{:?}",
        row.refs
    );
    // The branch commit above it is still listed (all branches).
    assert!(page.rows.iter().any(|r| r.summary == "second"));
}

/// `n` empty commits on top of `main` through `git fast-import`.
fn fast_import(repo: &TestRepo, n: usize) {
    use std::io::Write;
    let mut stream = String::new();
    for i in 0..n {
        let msg = format!("bulk {i}");
        stream.push_str(&format!(
            "commit refs/heads/bulk\ncommitter T <t@example.invalid> {} +0000\ndata {}\n{msg}\n",
            1_700_100_000 + i,
            msg.len()
        ));
        if i == 0 {
            stream.push_str("from refs/heads/main\n");
        }
        stream.push('\n');
    }
    let mut child = std::process::Command::new("git")
        .args(["fast-import", "--quiet"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .env("HOME", repo.home())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    repo.git(&["reset", "--hard", "-q", "bulk"]);
    repo.git(&["branch", "-D", "bulk"]);
}

#[tokio::test]
async fn deep_scrolling_grows_the_walk_geometrically() {
    let repo = TestRepo::new();
    fast_import(&repo, 3000);
    let state = state_for(&repo);
    repo::open(&state, &path_str(&repo)).await.unwrap();

    let mut skip = 0;
    loop {
        let before = state.history_walk_count();
        let page = history::page(&state, state.current_generation(), skip, 50)
            .await
            .unwrap();
        skip += page.rows.len();
        if page.rows.is_empty() || !page.has_more {
            break;
        }
        // A page inside the cache never walks.
        let again = state.history_walk_count();
        let repeat = history::page(&state, state.current_generation(), skip - 50, 50)
            .await
            .unwrap();
        assert_eq!(repeat.rows.len(), 50);
        assert_eq!(state.history_walk_count(), again, "re-read walked");
        let _ = before;
    }
    assert_eq!(skip, 3001, "3000 bulk commits plus the initial one");
    assert!(
        state.history_walk_count() <= 4,
        "{} walks for 3000 commits",
        state.history_walk_count()
    );
}

// ---------------------------------------------------------------- rejected

#[tokio::test]
async fn pushing_while_behind_is_rejected_and_the_remote_is_unchanged() {
    let (repo, state) = opened().await;
    let other = repo.clone_second();
    other.write("theirs.txt", b"hi\n");
    other.git(&["add", "--", "theirs.txt"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);
    let remote_tip = repo.git(&["ls-remote", "origin", "refs/heads/main"]);

    // Remote has commits we have not fetched: "(fetch first)".
    repo.commit_at("mine", 1_700_008_000);
    let err = branches::push(&state, state.current_generation(), "main", false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, "rejected_non_fast_forward", "{}", err.message);
    assert_eq!(
        repo.git(&["ls-remote", "origin", "refs/heads/main"]),
        remote_tip
    );

    // After a fetch the branches have diverged: "(non-fast-forward)".
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    let err = branches::push(&state, state.current_generation(), "main", false)
        .await
        .unwrap_err();
    assert_eq!(err.kind, "rejected_non_fast_forward", "{}", err.message);
    assert_eq!(
        repo.git(&["ls-remote", "origin", "refs/heads/main"]),
        remote_tip
    );
}

// ------------------------------------------------------- gone and commits

#[tokio::test]
async fn a_branch_whose_upstream_was_deleted_is_gone() {
    let (repo, state) = opened().await;
    branches::create(&state, state.current_generation(), "topic", "main")
        .await
        .unwrap();
    branches::push(&state, state.current_generation(), "topic", true)
        .await
        .unwrap();
    repo.git(&["push", "origin", "--delete", "topic"]);
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    let topic = branches::list(&state, state.current_generation())
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.name == "topic")
        .unwrap();
    assert!(topic.gone);
    assert_eq!(topic.upstream.as_deref(), Some("origin/topic"));
    assert_eq!(serde_json::to_value(&topic).unwrap()["gone"], json!(true));
}

#[tokio::test]
async fn commit_files_and_their_diffs() {
    let (repo, state) = opened().await;
    repo.write(
        "Docs/مستوى.md",
        "# مستوى
"
        .as_bytes(),
    );
    repo.git(&["add", "--", "Docs/مستوى.md"]);
    repo.git(&["commit", "-m", "arabic doc"]);
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();

    let files = history::files(&state, state.current_generation(), &id)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&files).unwrap(),
        json!({"files":[{"path":"Docs/مستوى.md","status":"A","renamedFrom":null}],"truncated":false})
    );
    let diff = history::file_diff(
        &state,
        state.current_generation(),
        &id,
        "Docs/مستوى.md",
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(&diff).unwrap()["kind"]["type"], "text");

    let bad = history::files(&state, state.current_generation(), "HEAD")
        .await
        .unwrap_err();
    assert_eq!(bad.kind, "invalid_input");
    let bad = history::file_diff(
        &state,
        state.current_generation(),
        &id,
        "../x",
        false,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(bad.kind, "invalid_input");
}

#[tokio::test]
async fn the_description_of_a_commit() {
    let (repo, state) = opened().await;
    repo.git(&["commit", "--allow-empty", "-m", "title\n\nfirst\nsecond"]);
    let id = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    let generation = state.current_generation();
    assert_eq!(
        history::description(&state, generation, &id).await.unwrap(),
        "first\nsecond"
    );
    assert!(
        history::description(&state, generation, "HEAD")
            .await
            .is_err()
    );
}

/// A commit or switch made outside the app (git CLI) changes the tips
/// signature, so the UI refetches history from the top instead of appending
/// pages at a stale offset; the branch list sees the new head.
#[tokio::test]
async fn an_outside_commit_or_switch_changes_the_tips_signature() {
    let (repo, state) = opened().await;
    let sig = |p: &HistoryPage| {
        serde_json::to_value(p).unwrap()["tipsSignature"]
            .as_str()
            .map(str::to_owned)
    };
    let a = sig(&history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap());
    assert!(a.is_some(), "history pages carry tipsSignature");
    assert_eq!(
        a,
        sig(&history::page(&state, state.current_generation(), 10, 10)
            .await
            .unwrap()),
        "stable while nothing moves"
    );

    repo.commit_at("made in a terminal", 1_700_000_900);
    let b = sig(&history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap());
    assert_ne!(a, b, "an outside commit moves a tip");

    // Same commit, another branch checked out: only HEAD moves.
    repo.git(&["switch", "-c", "elsewhere"]);
    let c = sig(&history::page(&state, state.current_generation(), 0, 10)
        .await
        .unwrap());
    assert_ne!(b, c, "an outside switch changes the signature");
    let head = branches::list(&state, state.current_generation())
        .await
        .unwrap()
        .into_iter()
        .find(|b| b.is_head)
        .unwrap();
    assert_eq!(head.name, "elsewhere");
}

/// Without `origin/HEAD` lockability is unavailable (`no_default_branch`);
/// "Detect default branch" runs `git remote set-head origin --auto` and
/// lockability comes back.
#[tokio::test]
async fn detect_default_branch_restores_origin_head() {
    let (repo, state) = opened().await;
    repo.write("x.txt", b"x\n");
    repo.git(&["remote", "set-head", "origin", "-d"]);
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&view.lockability).unwrap()["kind"],
        "no_default_branch"
    );

    assert_eq!(
        branches::detect_default_branch(&state, state.current_generation())
            .await
            .unwrap(),
        "origin/main"
    );
    let view = changes::status(&state, state.current_generation())
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&view.lockability).unwrap()["state"],
        "ok"
    );
}

#[tokio::test]
async fn detect_default_branch_without_origin_is_no_remote() {
    let (repo, state) = opened().await;
    repo.git(&["remote", "remove", "origin"]);
    let err = branches::detect_default_branch(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "no_remote");
}

#[tokio::test]
async fn detect_default_branch_uses_the_network_slot() {
    let (_repo, state) = opened().await;
    let open = state.repo(state.current_generation()).await.unwrap();
    let _held = state
        .begin_as(OperationSlot::Network, "network", &open)
        .await
        .unwrap();
    let err = branches::detect_default_branch(&state, state.current_generation())
        .await
        .unwrap_err();
    assert_eq!(err.kind, "busy");
}

/// `repo.cli()` stands for another process: a second handle on the lock file
/// is excluded in the same way.
#[tokio::test]
async fn operations_of_the_command_line_and_the_app_exclude_each_other() {
    let (repo, state) = opened().await;
    let cli = repo.cli().await;
    let file = || vec!["README.md".to_owned()];
    repo.write("README.md", b"changed\n");

    let held = cli.begin_operation(OperationSlot::Worktree).unwrap();
    let refused = [
        changes::stage(&state, state.current_generation(), file())
            .await
            .unwrap_err(),
        changes::unstage(&state, state.current_generation(), file())
            .await
            .unwrap_err(),
        changes::discard(&state, state.current_generation(), file())
            .await
            .unwrap_err(),
        changes::commit(&state, state.current_generation(), "x")
            .await
            .unwrap_err(),
        branches::switch(&state, state.current_generation(), "x")
            .await
            .unwrap_err(),
        branches::create(&state, state.current_generation(), "x", "HEAD")
            .await
            .unwrap_err(),
        branches::delete(&state, state.current_generation(), "x")
            .await
            .unwrap_err(),
        branches::pull(&state, state.current_generation())
            .await
            .unwrap_err(),
        settings::apply_large_repo_settings(&state, state.current_generation())
            .await
            .unwrap_err(),
    ];
    for e in refused {
        assert_eq!(e.kind, "busy_elsewhere");
        assert!(e.message.contains("barrage command line"), "{}", e.message);
    }
    // Reading and fetching do not touch the working tree.
    assert_eq!(
        changes::status(&state, state.current_generation())
            .await
            .unwrap()
            .entries
            .len(),
        1
    );
    branches::fetch(&state, state.current_generation())
        .await
        .unwrap();
    drop(held);
    changes::stage(&state, state.current_generation(), file())
        .await
        .unwrap();

    let held = cli.begin_operation(OperationSlot::Network).unwrap();
    for e in [
        branches::fetch(&state, state.current_generation())
            .await
            .unwrap_err(),
        branches::pull(&state, state.current_generation())
            .await
            .unwrap_err(),
        branches::push(&state, state.current_generation(), "main", false)
            .await
            .unwrap_err(),
        branches::detect_default_branch(&state, state.current_generation())
            .await
            .unwrap_err(),
    ] {
        assert_eq!(e.kind, "busy_elsewhere");
        assert!(e.message.contains("syncing"), "{}", e.message);
    }
    drop(held);

    // The other way round, and the slot is free again afterwards.
    let open = state.repo(state.current_generation()).await.unwrap();
    let busy = state
        .begin_as(OperationSlot::Worktree, "switch", &open)
        .await
        .unwrap();
    assert!(cli.begin_operation(OperationSlot::Worktree).is_err());
    assert_eq!(
        changes::stage(&state, state.current_generation(), file())
            .await
            .unwrap_err()
            .kind,
        "busy"
    );
    drop(busy);
    assert!(cli.begin_operation(OperationSlot::Worktree).is_ok());
}
