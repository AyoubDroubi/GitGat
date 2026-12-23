//! What a caller may do in a repository.

use async_trait::async_trait;
use uuid::Uuid;

use crate::auth::Identity;

/// What a caller may do in one repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    None,
    /// List, lock and release their own locks.
    Read,
    /// Also release other people's locks.
    Admin,
}

/// The permission could not be checked: the caller may well have it.
#[derive(Debug, thiserror::Error)]
#[error("repository permissions could not be checked")]
pub struct AccessError;

#[async_trait]
pub trait RepoAccess: Send + Sync {
    /// `bearer` is the caller's token, without the `Bearer ` prefix.
    async fn access(
        &self,
        caller: &Identity,
        bearer: &str,
        repo: Uuid,
    ) -> Result<Access, AccessError>;
}

/// Refuses everyone, until the real permission check exists.
pub struct DenyAll;

#[async_trait]
impl RepoAccess for DenyAll {
    async fn access(
        &self,
        _caller: &Identity,
        _bearer: &str,
        _repo: Uuid,
    ) -> Result<Access, AccessError> {
        Ok(Access::None)
    }
}
