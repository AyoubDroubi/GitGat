//! Which Keeper a repository uses, and who is signed in to it.
//!
//! A released build finds neither: signing in and linking are not built. The
//! variables below exist only in development builds, for the tests.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use barrage_locks::{HeldLock, KeeperAddress, KeeperClient, LockError, Token, TokenSource};
use barrage_store::{OwnGrant, Store, StoreError, TakenWith};
use uuid::Uuid;

use crate::{
    codes::{Code, Failure},
    commands::blocking,
};

pub struct Link {
    /// The database that Barrage Gate and `barrage` share.
    store: PathBuf,
    root: PathBuf,
    address: String,
    pub repo_id: Uuid,
}

/// In a development build this variable, in a released one nothing.
fn for_tests(name: &str) -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var(name).ok()
    } else {
        None
    }
}

fn not_linked() -> Failure {
    Failure::new(
        Code::NotLinked,
        "this repository is not linked to a Barrage Keeper",
    )
}

impl From<StoreError> for Failure {
    fn from(e: StoreError) -> Self {
        Failure::new(
            Code::Io,
            format!("the data of Barrage Gate could not be used: {e}"),
        )
    }
}

pub async fn link_of(root: &Path) -> Result<Link, Failure> {
    let store = for_tests("BARRAGE_TEST_STORE").ok_or_else(not_linked)?;
    let (store, root) = (PathBuf::from(store), root.to_path_buf());
    blocking(move || {
        let link = Store::open(&store)?.keeper_link(&root)?;
        let link = link.ok_or_else(not_linked)?;
        let repo_id = link.repo_id.and_then(|id| id.parse().ok());
        Ok(Link {
            repo_id: repo_id.ok_or_else(not_linked)?,
            address: link.address,
            store,
            root,
        })
    })
    .await?
}

impl Link {
    pub fn client(&self) -> Result<KeeperClient, Failure> {
        let signed_in = SignedIn::find().ok_or(LockError::SignInNeeded)?;
        let address = KeeperAddress::parse(&self.address)?;
        Ok(KeeperClient::new(address, Arc::new(signed_in))?)
    }

    pub async fn own_grants(&self) -> Result<Vec<OwnGrant>, Failure> {
        let (store, root) = (self.store.clone(), self.root.clone());
        blocking(move || Ok(Store::open(&store)?.own_grants(&root)?)).await?
    }

    /// These were taken here; those are over.
    pub async fn remember(&self, taken: &[HeldLock], over: &[Uuid]) -> Result<(), Failure> {
        if taken.is_empty() && over.is_empty() {
            return Ok(());
        }
        let (store, root) = (self.store.clone(), self.root.clone());
        let taken: Vec<OwnGrant> = taken
            .iter()
            .map(|lock| OwnGrant {
                lock_id: lock.id.to_string(),
                taken_with: TakenWith::Cli,
            })
            .collect();
        let over: Vec<String> = over.iter().map(Uuid::to_string).collect();
        blocking(move || {
            let store = Store::open(&store)?;
            store.add_own_grants(&root, &taken)?;
            let over: Vec<&str> = over.iter().map(String::as_str).collect();
            Ok(store.remove_own_grants(&root, &over)?)
        })
        .await?
    }
}

struct SignedIn {
    token: String,
    me: Uuid,
}

impl SignedIn {
    fn find() -> Option<Self> {
        Some(Self {
            token: for_tests("BARRAGE_TEST_TOKEN")?,
            me: for_tests("BARRAGE_TEST_ME")?.parse().ok()?,
        })
    }
}

#[async_trait]
impl TokenSource for SignedIn {
    async fn token(&self, refused: Option<&Token>) -> Result<Token, LockError> {
        // There is no newer one.
        match refused {
            None => Ok(Token::new(self.token.clone())),
            Some(_) => Err(LockError::SignInNeeded),
        }
    }

    fn me(&self) -> Option<Uuid> {
        Some(self.me)
    }
}
