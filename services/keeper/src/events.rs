//! Changes to locks, announced to whoever is watching.

use serde::Serialize;
use uuid::Uuid;

use crate::store::LockRow;

/// Rows that changed in one repository.
#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LockEvent {
    Locked {
        repo: Uuid,
        locks: Vec<LockRow>,
    },
    Unlocked {
        repo: Uuid,
        locks: Vec<LockRow>,
    },
    ForceUnlocked {
        repo: Uuid,
        locks: Vec<LockRow>,
        by: String,
        reason: String,
    },
}

/// Where changes are published. Nothing listens yet.
#[derive(Clone, Default)]
pub struct EventHub;

impl EventHub {
    pub fn new() -> Self {
        Self
    }

    pub fn publish(&self, _event: LockEvent) {}
}
