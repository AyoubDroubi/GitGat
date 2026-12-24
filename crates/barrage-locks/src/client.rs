//! One method for each thing Keeper can be asked.

use std::sync::Arc;
use std::time::Duration;

use barrage_core::path::RepoPath;
use chrono::{DateTime, Utc};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue, RETRY_AFTER};
use reqwest::{Method, Response, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::{KeeperAddress, LockError, Token, TokenSource};

const CONNECT_LIMIT: Duration = Duration::from_secs(5);
/// Keeper gives up on a request after 10 seconds, and says so.
const REQUEST_LIMIT: Duration = Duration::from_secs(15);
/// Longest pause that is waited out when Keeper is busy.
const LONGEST_PAUSE: Duration = Duration::from_secs(5);
/// Longest silence. On a quiet event stream Keeper says something every 15 s.
const SILENCE_LIMIT: Duration = Duration::from_secs(45);
/// Keeper sends no event over 64 KiB.
const MAX_UNREAD_BYTES: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 5_000;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const SERVICE: &str = "barrage-keeper";
const API_VERSION: u32 = 1;

/// One grant of a lock. Locking the file again gives another `id`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldLock {
    pub id: Uuid,
    pub path: RepoPath,
    pub owner_oid: Uuid,
    pub owner_name: String,
    pub note: Option<String>,
    /// In seconds since 1970, as is `confirmed_at`.
    pub created_at: i64,
    /// When its owner last asked for it.
    pub confirmed_at: i64,
}

/// What signing in needs to know.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct KeeperInfo {
    pub tenant_id: Uuid,
    pub audience: String,
    pub scope: String,
}

#[derive(Deserialize)]
struct InfoAnswer {
    service: String,
    api_version: u32,
    #[serde(flatten)]
    info: KeeperInfo,
}

#[derive(Deserialize)]
pub(crate) struct Row {
    id: Uuid,
    path: String,
    owner_oid: Uuid,
    owner_name: String,
    note: Option<String>,
    created_at: DateTime<Utc>,
    confirmed_at: DateTime<Utc>,
}

/// `None` if a path is not one: then nothing of the answer is believed.
pub(crate) fn held(rows: Vec<Row>) -> Option<Vec<HeldLock>> {
    rows.into_iter()
        .map(|row| {
            Some(HeldLock {
                id: row.id,
                path: RepoPath::parse(&row.path).ok()?,
                owner_oid: row.owner_oid,
                owner_name: row.owner_name,
                note: row.note,
                created_at: row.created_at.timestamp(),
                confirmed_at: row.confirmed_at.timestamp(),
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct Locks {
    #[serde(alias = "released")]
    locks: Vec<Row>,
}

#[derive(Deserialize)]
struct Envelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    code: String,
    #[serde(default)]
    conflicts: Vec<Row>,
}

#[derive(Serialize)]
struct LockBody<'a> {
    paths: Vec<&'a str>,
    note: Option<&'a str>,
}

#[derive(Serialize)]
struct ReleaseBody<'a> {
    locks: Vec<Named<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'a str>,
}

#[derive(Serialize)]
struct Named<'a> {
    path: &'a str,
    id: Uuid,
}

fn named(locks: &[HeldLock]) -> Vec<Named<'_>> {
    locks
        .iter()
        .map(|lock| Named {
            path: lock.path.as_str(),
            id: lock.id,
        })
        .collect()
}

/// Whether a lost answer leaves something open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    ToRead,
    ToChange,
}

impl Asks {
    /// What no answer, or none from Keeper itself, means.
    fn unanswered(self) -> LockError {
        match self {
            Self::ToRead => LockError::Offline,
            Self::ToChange => LockError::OutcomeUnknown,
        }
    }
}

#[derive(Clone)]
pub struct KeeperClient {
    http: reqwest::Client,
    address: KeeperAddress,
    tokens: Arc<dyn TokenSource>,
}

impl KeeperClient {
    pub fn new(address: KeeperAddress, tokens: Arc<dyn TokenSource>) -> Result<Self, LockError> {
        let http = connection(&address)
            .ok_or_else(|| LockError::Refused("encryption could not be set up".into()))?;
        Ok(Self {
            http,
            address,
            tokens,
        })
    }

    /// What Keeper says about itself. Sends no token.
    pub async fn info(&self) -> Result<KeeperInfo, LockError> {
        let request = self.http.get(self.address.join("v1/info"));
        let answer = request.timeout(REQUEST_LIMIT).send().await;
        let answer = answer.map_err(|_| LockError::Offline)?;
        let body = accepted(answer, Asks::ToRead).await?;
        let answer: InfoAnswer = readable(&body, Asks::ToRead)?;
        if answer.service != SERVICE || answer.api_version != API_VERSION {
            return Err(LockError::Refused(
                "it is not a Barrage Keeper that this version can talk to".into(),
            ));
        }
        Ok(answer.info)
    }

    pub async fn list(&self, repo: Uuid) -> Result<Vec<HeldLock>, LockError> {
        self.ask(Method::GET, &locks(repo), None, Asks::ToRead)
            .await
    }

    /// Locks all of `paths` or none.
    pub async fn lock(
        &self,
        repo: Uuid,
        paths: &[RepoPath],
        note: Option<&str>,
    ) -> Result<Vec<HeldLock>, LockError> {
        let body = LockBody {
            paths: paths.iter().map(RepoPath::as_str).collect(),
            note,
        };
        let body = batch(paths.len(), &body)?;
        self.ask(Method::POST, &locks(repo), Some(body), Asks::ToChange)
            .await
    }

    /// Releases these grants and returns those it released. One that changed
    /// hands in the meantime can be missing from the answer.
    pub async fn unlock(&self, repo: Uuid, held: &[HeldLock]) -> Result<Vec<HeldLock>, LockError> {
        let body = ReleaseBody {
            locks: named(held),
            reason: None,
        };
        let body = batch(held.len(), &body)?;
        self.ask(Method::DELETE, &locks(repo), Some(body), Asks::ToChange)
            .await
    }

    /// As [`unlock`](Self::unlock), for the locks of others. Only for
    /// administrators.
    pub async fn force_unlock(
        &self,
        repo: Uuid,
        held: &[HeldLock],
        reason: &str,
    ) -> Result<Vec<HeldLock>, LockError> {
        let body = ReleaseBody {
            locks: named(held),
            reason: Some(reason),
        };
        let body = batch(held.len(), &body)?;
        let path = format!("{}/force-unlock", locks(repo));
        self.ask(Method::POST, &path, Some(body), Asks::ToChange)
            .await
    }

    /// Whoever is signed in.
    pub fn me(&self) -> Option<Uuid> {
        self.tokens.me()
    }

    /// Opens the stream of changes. It has no time limit, only its opening does.
    pub(crate) async fn events(&self, repo: Uuid) -> Result<Events, LockError> {
        let path = format!("v1/repos/{repo}/events");
        let answer = self
            .send(Method::GET, &path, None, None, Asks::ToRead)
            .await?;
        if answer.status() == StatusCode::OK {
            return Ok(Events {
                answer,
                unread: Vec::new(),
            });
        }
        accepted(answer, Asks::ToRead).await?;
        Err(unreadable(Asks::ToRead))
    }

    async fn ask(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        asks: Asks,
    ) -> Result<Vec<HeldLock>, LockError> {
        let answer = self
            .send(method, path, body, Some(REQUEST_LIMIT), asks)
            .await?;
        let body = accepted(answer, asks).await?;
        let locks: Locks = readable(&body, asks)?;
        held(locks.locks).ok_or_else(|| unreadable(asks))
    }

    async fn token(&self, refused: Option<&Token>) -> Result<Token, LockError> {
        timeout(REQUEST_LIMIT, self.tokens.token(refused))
            .await
            .unwrap_or(Err(LockError::Offline))
    }

    /// Sends with a token. A refused token is replaced once and a busy Keeper is
    /// asked again once: it has done nothing yet in either case.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        limit: Option<Duration>,
        asks: Asks,
    ) -> Result<Response, LockError> {
        let mut token = self.token(None).await?;
        let (mut renewed, mut waited) = (false, false);
        loop {
            let mut request = self
                .http
                .request(method.clone(), self.address.join(path))
                .header(AUTHORIZATION, bearer(&token)?);
            if let Some(limit) = limit {
                request = request.timeout(limit);
            }
            if let Some(body) = &body {
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }
            let answer = match timeout(REQUEST_LIMIT, request.send()).await {
                Ok(Ok(answer)) => answer,
                // Without a connection nothing was sent.
                Ok(Err(error)) if error.is_connect() => return Err(LockError::Offline),
                Ok(Err(_)) | Err(_) => return Err(asks.unanswered()),
            };
            match answer.status() {
                StatusCode::UNAUTHORIZED if !renewed => {
                    renewed = true;
                    token = self.token(Some(&token)).await?;
                }
                StatusCode::TOO_MANY_REQUESTS if !waited => {
                    waited = true;
                    let pause = pause(&answer);
                    if pause > LONGEST_PAUSE {
                        return Err(LockError::TooMany);
                    }
                    sleep(pause).await;
                }
                _ => return Ok(answer),
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Ready,
    /// A change, as JSON.
    Locks(String),
    /// `resync`, or one that this version does not know.
    Other,
}

/// An open event stream.
pub(crate) struct Events {
    answer: Response,
    unread: Vec<u8>,
}

impl Events {
    /// The next event, or `None` at the end. Nothing is lost if this is
    /// dropped before it is done.
    pub(crate) async fn next(&mut self) -> Option<Event> {
        loop {
            while let Some(end) = self.unread.windows(2).position(|pair| pair == b"\n\n") {
                let block: Vec<u8> = self.unread.drain(..end + 2).collect();
                if let Some(event) = event(&String::from_utf8_lossy(&block)) {
                    return Some(event);
                }
            }
            if self.unread.len() > MAX_UNREAD_BYTES {
                return None;
            }
            let more = self.answer.chunk().await.ok()??;
            self.unread.extend_from_slice(&more);
        }
    }
}

/// `None` for a comment, which only keeps the connection open.
fn event(block: &str) -> Option<Event> {
    let field = |name| {
        let value = |line: &str| Some(line.strip_prefix(name)?.trim().to_owned());
        block.lines().find_map(value)
    };
    Some(match field("event:")?.as_str() {
        "ready" => Event::Ready,
        "locks" => Event::Locks(field("data:").unwrap_or_default()),
        _ => Event::Other,
    })
}

fn connection(address: &KeeperAddress) -> Option<reqwest::Client> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    // Deprecated for lacking post-quantum key exchange. Keeper uses it too.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let mut http = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(CONNECT_LIMIT)
        .read_timeout(SILENCE_LIMIT)
        .redirect(reqwest::redirect::Policy::none());
    if !address.is_encrypted() {
        // A proxy would read the token.
        http = http.no_proxy();
    }
    http.build().ok()
}

fn locks(repo: Uuid) -> String {
    format!("v1/repos/{repo}/locks")
}

fn batch(entries: usize, body: &impl Serialize) -> Result<Vec<u8>, LockError> {
    if entries > MAX_ENTRIES {
        return Err(LockError::Limit);
    }
    let body = serde_json::to_vec(body)
        .map_err(|_| LockError::Refused("the request could not be written".into()))?;
    if body.len() > MAX_BODY_BYTES {
        return Err(LockError::Limit);
    }
    Ok(body)
}

fn bearer(token: &Token) -> Result<HeaderValue, LockError> {
    let mut value = HeaderValue::from_str(&format!("Bearer {}", token.text()))
        .map_err(|_| LockError::SignInNeeded)?;
    value.set_sensitive(true);
    Ok(value)
}

/// How long Keeper wants to be left alone.
fn pause(answer: &Response) -> Duration {
    let seconds = answer
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.parse().ok());
    Duration::from_secs(seconds.unwrap_or(1))
}

/// The body of a yes, or what the no means.
async fn accepted(answer: Response, asks: Asks) -> Result<Vec<u8>, LockError> {
    let status = answer.status();
    if status.is_server_error() || status == StatusCode::REQUEST_TIMEOUT {
        return Err(asks.unanswered());
    }
    let body = answer.bytes().await;
    if status.is_success() {
        return Ok(body.map_err(|_| asks.unanswered())?.to_vec());
    }
    // Decided by the status and Keeper's own word for it. The rest of the
    // answer could quote the request, so none of it is passed on.
    let refused = || LockError::Refused(format!("status {}", status.as_u16()));
    let body = body.unwrap_or_default();
    let error = match serde_json::from_slice::<Envelope>(&body) {
        Ok(envelope) => envelope.error,
        Err(_) if status == StatusCode::UNAUTHORIZED => return Err(LockError::SignInNeeded),
        Err(_) if status == StatusCode::TOO_MANY_REQUESTS => return Err(LockError::TooMany),
        Err(_) => return Err(refused()),
    };
    let conflicts = held(error.conflicts);
    Err(match (error.code.as_str(), conflicts) {
        ("unauthenticated", _) => LockError::SignInNeeded,
        ("not_found", _) => LockError::NoAccess,
        ("forbidden", _) => LockError::AdminsOnly,
        ("too_many_requests", _) => LockError::TooMany,
        ("too_large", _) => LockError::Limit,
        ("lock_limit", _) => LockError::HoldLimit,
        ("locked", Some(locks)) => LockError::LockedByOthers(locks),
        ("changed", Some(locks)) => LockError::Changed(locks),
        ("not_owner", Some(locks)) => LockError::NotOwner(locks),
        _ => refused(),
    })
}

fn readable<T: DeserializeOwned>(body: &[u8], asks: Asks) -> Result<T, LockError> {
    serde_json::from_slice(body).map_err(|_| unreadable(asks))
}

/// A yes that cannot be read. On a change, something may well have happened.
fn unreadable(asks: Asks) -> LockError {
    match asks {
        Asks::ToRead => LockError::Refused("its answer could not be read".into()),
        Asks::ToChange => LockError::OutcomeUnknown,
    }
}
