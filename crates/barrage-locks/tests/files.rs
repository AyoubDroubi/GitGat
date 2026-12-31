//! Which files are read-only, on real repositories.

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use barrage_core::RepoPath;
use barrage_locks::{Grants, HeldLock, LinkState, Snapshot, apply, release_all};
use support::TestRepo;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const ME: Uuid = Uuid::from_u128(1);
const SARA: Uuid = Uuid::from_u128(2);

fn rp(raw: &str) -> RepoPath {
    RepoPath::parse(raw).unwrap()
}

fn lock(path: &str, owner: Uuid) -> HeldLock {
    HeldLock {
        id: Uuid::from_u128(path.len() as u128 + 100),
        path: rp(path),
        owner_oid: owner,
        owner_name: "x".into(),
        note: None,
        created_at: 1,
        confirmed_at: 1,
    }
}

fn snapshot(state: LinkState, locks: &[HeldLock]) -> Snapshot {
    Snapshot {
        state,
        me: Some(ME),
        locks: Arc::from(locks),
        fetched_at: Some(1),
    }
}

fn here(locks: &[HeldLock]) -> Grants {
    Grants {
        here: locks.iter().map(|lock| lock.id).collect(),
        ..Grants::default()
    }
}

/// `*.uasset` is protected. A clone of somebody else can change the remote.
fn repo() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitattributes", b"*.uasset lockable\n");
    for name in ["Hero", "Door", "Tree"] {
        repo.write(&format!("Content/{name}.uasset"), b"one\n");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "assets"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

fn is_closed(repo: &TestRepo, path: &str) -> bool {
    let meta = std::fs::metadata(repo.work.path().join(path)).unwrap();
    meta.permissions().readonly()
}

/// Windows does not delete read-only files, and the folder has to go.
struct Opened<'a>(&'a TestRepo);

impl Drop for Opened<'_> {
    fn drop(&mut self) {
        let names = self.0.git(&["ls-files", "-z"]);
        let paths: Vec<RepoPath> = names.split_terminator('\0').map(rp).collect();
        barrage_lfs::set_read_only(self.0.work.path(), &paths, false);
    }
}

#[tokio::test]
async fn protected_files_are_read_only_unless_locked_here() {
    let repo = repo();
    let _opened = Opened(&repo);
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let mine = lock("Content/hero.uasset", ME);
    let locks = [mine.clone(), lock("Content/Door.uasset", SARA)];
    let applied = apply(
        &git,
        &snapshot(LinkState::Connected, &locks),
        &here(std::slice::from_ref(&mine)),
        &cancel,
    )
    .await
    .unwrap();
    assert_eq!((applied.read_only, applied.writable), (2, 1));
    assert_eq!(applied.failed, []);
    assert!(!is_closed(&repo, "Content/Hero.uasset"));
    assert!(is_closed(&repo, "Content/Door.uasset"));
    assert!(is_closed(&repo, "Content/Tree.uasset"));
    assert!(!is_closed(&repo, "README.md"));

    // Taken on another computer, it is read-only here.
    let elsewhere = snapshot(LinkState::Connected, &locks);
    apply(&git, &elsewhere, &Grants::default(), &cancel)
        .await
        .unwrap();
    assert!(is_closed(&repo, "Content/Hero.uasset"));

    let released = release_all(&git, &cancel).await.unwrap();
    assert_eq!(released.writable, 3);
    assert!(!is_closed(&repo, "Content/Door.uasset"));
}

#[tokio::test]
async fn changed_and_new_files_are_left_as_they_are_and_listed() {
    let repo = repo();
    let _opened = Opened(&repo);
    let git = repo.cli().await;
    repo.write("Content/Hero.uasset", b"my work\n");
    repo.write("Content/New.uasset", b"new\n");
    repo.write("Content/Door.uasset", b"staged\n");
    repo.git(&["add", "Content/Door.uasset"]);
    let applied = apply(
        &git,
        &snapshot(LinkState::Connected, &[]),
        &Grants::default(),
        &CancellationToken::new(),
    )
    .await
    .unwrap();
    let mut kept: Vec<_> = applied.kept_changed.iter().map(RepoPath::as_str).collect();
    kept.sort_unstable();
    assert_eq!(
        kept,
        [
            "Content/Door.uasset",
            "Content/Hero.uasset",
            "Content/New.uasset"
        ]
    );
    for path in kept {
        assert!(!is_closed(&repo, path), "{path}");
    }
    assert!(is_closed(&repo, "Content/Tree.uasset"));
}

#[tokio::test]
async fn without_an_answer_the_flags_stay() {
    let repo = repo();
    let _opened = Opened(&repo);
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let mine = [lock("Content/Hero.uasset", ME)];
    // The service is away: the last list counts, so my file stays open.
    let away = snapshot(LinkState::Offline { since: 5 }, &mine);
    apply(&git, &away, &here(&mine), &cancel).await.unwrap();
    assert!(!is_closed(&repo, "Content/Hero.uasset"));
    assert!(is_closed(&repo, "Content/Door.uasset"));

    // Nothing was ever heard, or nothing about this file.
    let never = Snapshot {
        fetched_at: None,
        ..snapshot(LinkState::Connecting, &[])
    };
    let applied = apply(&git, &never, &here(&mine), &cancel).await.unwrap();
    assert_eq!((applied.read_only, applied.writable), (0, 0));
    let mut open = Grants::default();
    open.unsettled.insert(rp("Content/Hero.uasset"));
    let connected = snapshot(LinkState::Connected, &[]);
    apply(&git, &connected, &open, &cancel).await.unwrap();
    assert!(!is_closed(&repo, "Content/Hero.uasset"));
}

#[tokio::test]
async fn git_replaces_read_only_files_and_they_are_closed_again() {
    let repo = repo();
    let _opened = Opened(&repo);
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    let none = snapshot(LinkState::Connected, &[]);
    let open = Grants::default();
    let close = || apply(&git, &none, &open, &cancel);
    let read = |path: &str| std::fs::read(repo.work.path().join(path)).unwrap();

    let other = repo.clone_second();
    other.write("Content/Hero.uasset", b"two\n");
    other.git(&["commit", "-am", "two"]);
    other.git(&["push", "origin", "main"]);

    close().await.unwrap();
    git.pull(&cancel).await.unwrap();
    assert_eq!(read("Content/Hero.uasset"), b"two\n");
    close().await.unwrap();
    assert!(is_closed(&repo, "Content/Hero.uasset"));

    repo.git(&["branch", "old", "HEAD~1"]);
    git.switch("old", &cancel).await.unwrap();
    assert_eq!(read("Content/Hero.uasset"), b"one\n");
    close().await.unwrap();
    assert!(is_closed(&repo, "Content/Hero.uasset"));

    // Changed through a program that takes the flag away.
    barrage_lfs::set_read_only(git.root(), &[rp("Content/Hero.uasset")], false);
    repo.write("Content/Hero.uasset", b"mine\n");
    barrage_lfs::set_read_only(git.root(), &[rp("Content/Hero.uasset")], true);
    git.discard(&[rp("Content/Hero.uasset")], &cancel)
        .await
        .unwrap();
    assert_eq!(read("Content/Hero.uasset"), b"one\n");
    close().await.unwrap();
    assert!(is_closed(&repo, "Content/Hero.uasset"));
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// Slow: run by name when this code changes.
#[tokio::test]
#[ignore = "makes 50,000 files"]
async fn fifty_thousand_files_without_a_change_take_two_seconds() {
    let repo = repo();
    let _opened = Opened(&repo);
    for n in 0..50_000 {
        repo.write(&format!("Content/{}/{n}.uasset", n % 200), b"x");
    }
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "many"]);
    let git = repo.cli().await;
    let none = snapshot(LinkState::Connected, &[]);
    let cancel = CancellationToken::new();
    apply(&git, &none, &Grants::default(), &cancel)
        .await
        .unwrap();
    let start = Instant::now();
    apply(&git, &none, &Grants::default(), &cancel)
        .await
        .unwrap();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "{took:?}");
}
