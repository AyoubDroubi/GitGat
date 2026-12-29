//! Who holds a file, seen from this clone.
//!
//! Keeper knows the person, not the computer. So each clone remembers which
//! grants it took: a lock its person took on another computer does not allow
//! changes here, where the work of that computer is missing.

use std::collections::{HashMap, HashSet};

use barrage_core::RepoPath;
use uuid::Uuid;

use crate::{HeldLock, Snapshot};

/// What this clone knows about its own locks.
#[derive(Clone, Debug, Default)]
pub struct Grants {
    /// Ids of the locks taken in this clone.
    pub here: HashSet<Uuid>,
    /// Files whose lock was asked for or given back without an answer yet.
    pub unsettled: HashSet<RepoPath>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    Nobody,
    /// This person, in this clone: the only one that may change the file here.
    Here(HeldLock),
    /// This person, on another computer or in another clone.
    Elsewhere(HeldLock),
    Other(HeldLock),
    /// The list was never read, or an answer is missing.
    NotKnown,
}

/// Answers for many files without going through the list each time.
pub struct Holders<'a> {
    by_path: Option<HashMap<&'a RepoPath, &'a HeldLock>>,
    me: Option<Uuid>,
    grants: &'a Grants,
}

impl<'a> Holders<'a> {
    pub fn new(locks: &'a Snapshot, grants: &'a Grants) -> Self {
        let by_path = locks
            .fetched_at
            .map(|_| locks.locks.iter().map(|lock| (&lock.path, lock)).collect());
        Self {
            by_path,
            me: locks.me,
            grants,
        }
    }

    pub fn of(&self, path: &RepoPath) -> Holder {
        let Some(by_path) = &self.by_path else {
            return Holder::NotKnown;
        };
        if self.grants.unsettled.contains(path) {
            return Holder::NotKnown;
        }
        match by_path.get(path) {
            None => Holder::Nobody,
            Some(&lock) if self.me != Some(lock.owner_oid) => Holder::Other(lock.clone()),
            Some(&lock) if self.grants.here.contains(&lock.id) => Holder::Here(lock.clone()),
            Some(&lock) => Holder::Elsewhere(lock.clone()),
        }
    }
}
