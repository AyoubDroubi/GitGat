//! Git LFS lock model and ownership resolution.

use crate::path::RepoPath;

/// A lock as reported by the LFS server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lock {
    pub path: RepoPath,
    pub owner_oid: String,
    pub owner_name: String,
    pub created_at: i64,
}

/// Lock status of a path relative to the current user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockState {
    Unlocked,
    Mine(Lock),
    Theirs(Lock),
}

/// Resolve the lock state of `path`. Matching uses the `RepoPath` key, so it
/// is case-insensitive.
pub fn lock_state(path: &RepoPath, locks: &[Lock], my_oid: &str) -> LockState {
    match locks.iter().find(|l| l.path == *path) {
        None => LockState::Unlocked,
        Some(l) if l.owner_oid == my_oid => LockState::Mine(l.clone()),
        Some(l) => LockState::Theirs(l.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(path: &str, oid: &str) -> Lock {
        Lock {
            path: RepoPath::parse(path).unwrap(),
            owner_oid: oid.to_string(),
            owner_name: format!("user-{oid}"),
            created_at: 1_700_000_000,
        }
    }

    #[test]
    fn mine_when_owner_matches() {
        let l = lock("Content/Hero.uasset", "me");
        let path = RepoPath::parse("Content/Hero.uasset").unwrap();
        assert_eq!(
            lock_state(&path, std::slice::from_ref(&l), "me"),
            LockState::Mine(l)
        );
    }

    #[test]
    fn theirs_when_owner_differs() {
        let l = lock("Content/Hero.uasset", "other");
        let path = RepoPath::parse("Content/Hero.uasset").unwrap();
        assert_eq!(
            lock_state(&path, std::slice::from_ref(&l), "me"),
            LockState::Theirs(l)
        );
    }

    #[test]
    fn unlocked_when_absent() {
        let l = lock("Content/Other.uasset", "me");
        let path = RepoPath::parse("Content/Hero.uasset").unwrap();
        assert_eq!(lock_state(&path, &[l], "me"), LockState::Unlocked);
        assert_eq!(lock_state(&path, &[], "me"), LockState::Unlocked);
    }

    #[test]
    fn matching_is_case_insensitive_and_keeps_display_case() {
        let l = lock("Content/Hero.uasset", "other");
        let path = RepoPath::parse("content/hero.uasset").unwrap();
        match lock_state(&path, &[l], "me") {
            LockState::Theirs(found) => assert_eq!(found.path.as_str(), "Content/Hero.uasset"),
            other => panic!("expected Theirs, got {other:?}"),
        }
    }
}
