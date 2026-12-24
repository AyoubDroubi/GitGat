//! Who the person is and which repository this is. The answers come from
//! elsewhere: this crate only asks.

use std::fmt;

use async_trait::async_trait;
use uuid::Uuid;

use crate::LockError;

/// An access token for Keeper. It is never written down or shown.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(token: String) -> Self {
        Self(token)
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token([redacted])")
    }
}

#[async_trait]
pub trait TokenSource: Send + Sync {
    /// A token for Keeper. `refused` is the one Keeper has just turned down:
    /// the answer must then be a newer one, or `SignInNeeded`. It is not waited
    /// for longer than a request, so do not ask the person anything here.
    async fn token(&self, refused: Option<&Token>) -> Result<Token, LockError>;

    /// The `oid` of whoever is signed in, if anyone is.
    fn me(&self) -> Option<Uuid>;
}

#[async_trait]
pub trait RepoIdentity: Send + Sync {
    /// The GUID under which Keeper knows the repository.
    async fn repo_id(&self) -> Result<Uuid, LockError>;
}
