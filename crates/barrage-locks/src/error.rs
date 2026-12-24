use crate::HeldLock;

/// Why Keeper did not do as asked. No text here comes from the network.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LockError {
    #[error("the address must start with https:// and name only the server")]
    Address,
    #[error("sign in to use locks")]
    SignInNeeded,
    /// Keeper does not say whether the repository or the permission is missing.
    #[error("the lock service does not know this repository, or you have no access to it")]
    NoAccess,
    /// Nothing was changed.
    #[error("the lock service cannot be reached")]
    Offline,
    /// The change may have happened, or may still happen: list to find out.
    #[error("the lock service did not answer, so it is not known whether the change was made")]
    OutcomeUnknown,
    #[error("some files are locked by someone else")]
    LockedByOthers(Vec<HeldLock>),
    /// The locks are not the ones that were named. These are there now.
    #[error("some locks have changed in the meantime")]
    Changed(Vec<HeldLock>),
    #[error("some locks belong to someone else")]
    NotOwner(Vec<HeldLock>),
    #[error("only an administrator can release the lock of someone else")]
    AdminsOnly,
    #[error("too many requests are running")]
    TooMany,
    /// More than one request may hold. It is not split: the parts would no
    /// longer be all or nothing.
    #[error("too many files at once")]
    Limit,
    #[error("you would hold too many locks in this repository")]
    HoldLimit,
    #[error("the lock service refused: {0}")]
    Refused(String),
}
