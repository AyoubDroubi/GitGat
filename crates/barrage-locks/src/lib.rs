//! The client side of Barrage Keeper's file locks.

mod address;
mod client;
mod error;
mod live;
mod sign_in;

pub use address::KeeperAddress;
pub use client::{HeldLock, KeeperClient, KeeperInfo};
pub use error::LockError;
pub use live::{LinkState, LiveLocks, Snapshot};
pub use sign_in::{RepoIdentity, Token, TokenSource};
