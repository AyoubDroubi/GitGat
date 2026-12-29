//! Which changes need a lock, on real repositories.

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::sync::Arc;

use barrage_core::RepoPath;
use barrage_git::{BranchVersions, GitCli};
use barrage_locks::{
    Content, Grants, HeldLock, Holder, LinkState, Snapshot, is_old_copy, missing_locks,
    protected_changes,
};
use support::TestRepo;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const ME: Uuid = Uuid::from_u128(1);
const SARA: Uuid = Uuid::from_u128(2);

fn rp(raw: &str) -> RepoPath {
    RepoPath::parse(raw).unwrap()
}

fn repo() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitattributes", b"*.uasset lockable\n");
    repo.write(
        "Content/Hero.uasset",
        b"one, long enough to be found again\n",
    );
    repo.write("Content/Door.uasset", b"door\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "assets"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

async fn changes(git: &GitCli, content: Content) -> Vec<String> {
    let cancel = CancellationToken::new();
    let status = git.status(&cancel).await.unwrap();
    let found = protected_changes(git, &status, content, &cancel).await;
    let mut found: Vec<String> = found
        .unwrap()
        .iter()
        .map(|path| path.as_str().to_owned())
        .collect();
    found.sort_unstable();
    found
}

#[tokio::test]
async fn every_side_of_a_protected_change_counts() {
    let repo = repo();
    let git = repo.cli().await;
    repo.write("README.md", b"free\n");
    repo.write("Content/Hero.uasset", b"mine\n");
    std::fs::remove_file(repo.work.path().join("Content/Door.uasset")).unwrap();
    repo.write("Content/New.uasset", b"new\n");
    let all = [
        "Content/Door.uasset",
        "Content/Hero.uasset",
        "Content/New.uasset",
    ];
    assert_eq!(changes(&git, Content::OnDisk).await, all);
    assert!(changes(&git, Content::Staged).await.is_empty());
    repo.git(&["add", "-A"]);
    assert_eq!(changes(&git, Content::Staged).await, all);
    assert!(changes(&git, Content::OnDisk).await.is_empty());

    repo.git(&["reset", "-q", "--hard"]);
    repo.git(&["mv", "Content/Hero.uasset", "Content/Heroine.uasset"]);
    assert_eq!(
        changes(&git, Content::Staged).await,
        ["Content/Hero.uasset", "Content/Heroine.uasset"]
    );
}

#[tokio::test]
async fn the_version_of_the_default_branch_needs_no_lock() {
    let repo = repo();
    let git = repo.cli().await;
    repo.git(&["switch", "-qc", "mine"]);
    repo.write("Content/Hero.uasset", b"mine\n");
    repo.git(&["commit", "-qam", "mine"]);
    // Back to what everybody has: as a merge from the default branch does.
    repo.git(&["checkout", "origin/main", "--", "Content/Hero.uasset"]);
    assert!(changes(&git, Content::Staged).await.is_empty());
    repo.git(&["reset", "-q"]);
    assert!(changes(&git, Content::OnDisk).await.is_empty());
}

#[tokio::test]
async fn a_local_rule_change_takes_no_protection_away() {
    let repo = repo();
    let git = repo.cli().await;
    repo.write(".gitattributes", b"\n");
    repo.write("Content/Hero.uasset", b"mine\n");
    assert_eq!(
        changes(&git, Content::OnDisk).await,
        ["Content/Hero.uasset"]
    );
}

#[test]
fn missing_locks_say_who_holds_the_file() {
    let lock = |path: &str, id: u128, owner_oid| HeldLock {
        id: Uuid::from_u128(id),
        path: rp(path),
        owner_oid,
        owner_name: "Sara".into(),
        note: None,
        created_at: 1,
        confirmed_at: 1,
    };
    let held = [
        lock("Content/Hero.uasset", 1, ME),
        lock("Content/Door.uasset", 2, SARA),
        lock("Content/Tree.uasset", 3, ME),
    ];
    let mut locks = Snapshot {
        state: LinkState::Connected,
        me: Some(ME),
        locks: Arc::from(held.clone()),
        fetched_at: Some(1),
    };
    let mut grants = Grants::default();
    grants.here.insert(held[0].id);
    let wanted = || {
        ["hero", "Door", "Tree", "Free"]
            .map(|name| rp(&format!("Content/{name}.uasset")))
            .to_vec()
    };
    let holders = |locks: &Snapshot, grants: &Grants| -> Vec<Holder> {
        missing_locks(wanted(), locks, grants)
            .into_iter()
            .map(|missing| missing.held_by)
            .collect()
    };
    let [_, door, tree] = held.clone();
    assert_eq!(
        holders(&locks, &grants),
        [Holder::Other(door), Holder::Elsewhere(tree), Holder::Nobody]
    );

    grants.unsettled.insert(rp("Content/Hero.uasset"));
    assert_eq!(holders(&locks, &grants)[0], Holder::NotKnown);
    locks.fetched_at = None;
    assert_eq!(holders(&locks, &grants), vec![Holder::NotKnown; 4]);
}

#[test]
fn a_copy_is_old_only_if_the_default_branch_went_on_without_it() {
    let old = |default: &str, base: &str, head: &str| {
        let id = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        is_old_copy(&BranchVersions {
            at_default: id(default),
            at_merge_base: id(base),
            at_head: id(head),
        })
    };
    assert!(old("2", "1", "1"));
    assert!(old("2", "1", "3"), "both changed it");
    assert!(old("2", "", ""), "new there");
    assert!(!old("1", "1", "1"));
    assert!(!old("1", "1", "2"), "only this branch changed it");
    assert!(!old("2", "1", "2"), "taken over in another way");
    assert!(!old("", "", ""), "a new file");
    assert!(!old("", "", "1"));
}

#[tokio::test]
async fn versions_come_from_the_three_places() {
    let repo = repo();
    let git = repo.cli().await;
    let cancel = CancellationToken::new();
    repo.git(&["switch", "-qc", "mine"]);
    repo.write("Content/Door.uasset", b"mine\n");
    repo.git(&["commit", "-qam", "mine"]);
    let other = repo.clone_second();
    other.write("Content/Hero.uasset", b"two\n");
    other.git(&["commit", "-qam", "two"]);
    other.git(&["push", "-q", "origin", "main"]);
    git.fetch(&cancel).await.unwrap();

    let paths = [
        rp("content/hero.uasset"),
        rp("Content/Door.uasset"),
        rp("Content/New.uasset"),
    ];
    let versions = git.branch_versions(&paths, &cancel).await.unwrap();
    let old: Vec<bool> = versions.iter().map(is_old_copy).collect();
    assert_eq!(old, [true, false, false]);
    assert_eq!(versions[2], BranchVersions::default());
}
