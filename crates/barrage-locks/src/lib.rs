//! The client side of Barrage Keeper's file locks.

mod address;
mod client;
mod error;
mod files;
mod gate;
mod grants;
mod live;
mod sign_in;
mod take;

pub use address::KeeperAddress;
pub use client::{HeldLock, KeeperClient, KeeperInfo};
pub use error::LockError;
pub use files::{Applied, apply, release_all};
pub use gate::{Content, Missing, is_old_copy, missing_locks, protected_changes};
pub use grants::{Grants, Holder, Holders};
pub use live::{LinkState, LiveLocks, Snapshot};
pub use sign_in::{RepoIdentity, Token, TokenSource};
pub use take::{NotTaken, Refusal, give_back, take};
