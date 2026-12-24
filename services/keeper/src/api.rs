//! The HTTP API. A request is judged in order: its token, the caller's access
//! to the repository, then what it asks for.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, FromRequestParts, MatchedPath, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use barrage_core::path::RepoPath;
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Access, RepoAccess};
use crate::auth::{Identity, SCOPE, TokenVerifier};
use crate::error::ApiError;
use crate::events::{self, EventHub, LockEvent, Watch};
use crate::health::Health;
use crate::limits::{CallerLimits, Place, count_until_sent};
use crate::store::{Actor, LockRow, LockStore};

const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Paths to lock, or locks to release.
const MAX_ENTRIES: usize = 5_000;
const MAX_PATH_BYTES: usize = 1024;
/// For `note` and `reason`.
const MAX_TEXT_CHARS: usize = 500;
/// Longest a lock request may take, reading its body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Changed only when an existing client could no longer use the API.
const API_VERSION: u32 = 1;

#[derive(Clone)]
pub struct AppState {
    pub store: LockStore,
    pub verifier: Arc<dyn TokenVerifier>,
    pub access: Arc<dyn RepoAccess>,
    pub events: EventHub,
    /// How often an open event stream has its access checked again.
    pub access_recheck: Duration,
    pub limits: CallerLimits,
    pub health: Health,
    pub info: Info,
}

/// What a client needs to know before it can sign in. Public, so nothing else
/// belongs here.
#[derive(Clone, Serialize)]
pub struct Info {
    service: &'static str,
    api_version: u32,
    tenant_id: Uuid,
    audience: String,
    /// The name of the permission alone, as a token's `scp` holds it.
    scope: &'static str,
}

impl Info {
    pub fn new(tenant_id: Uuid, audience: String) -> Self {
        Self {
            service: "barrage-keeper",
            api_version: API_VERSION,
            tenant_id,
            audience,
            scope: SCOPE,
        }
    }
}

pub fn router(state: AppState) -> Router {
    // The body limit and the time limit of a whole request are for these.
    let locks = Router::new()
        .route("/v1/repos/{id}/locks", get(list).post(lock).delete(unlock))
        .route("/v1/repos/{id}/locks/force-unlock", post(force_unlock))
        .route_layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .route_layer(middleware::from_fn(time_limit))
        .route_layer(middleware::from_fn(count_until_sent));
    // The limit ends when the response starts: it bounds the opening of a
    // stream, and the stream itself runs on. It also counts as a request only
    // until then.
    let stream = Router::new()
        .route("/v1/repos/{id}/events", get(watch))
        .route_layer(middleware::from_fn(time_limit));
    Router::new()
        .route("/healthz", get(async || StatusCode::OK))
        .route("/readyz", get(ready))
        .route("/v1/info", get(info))
        .merge(locks)
        .merge(stream)
        .fallback(async || ApiError::NotFound)
        .method_not_allowed_fallback(async || ApiError::MethodNotAllowed)
        .layer(middleware::from_fn(catch_panic))
        .layer(middleware::from_fn(log_request))
        .layer(middleware::map_response(no_store))
        .with_state(state)
}

/// A caller with a valid token and access to the repository in the URL.
struct Caller {
    identity: Identity,
    /// Kept for the re-checks of an event stream. `Caller` has no `Debug`.
    bearer: String,
    access: Access,
    repo: Uuid,
    /// Counts the request against the caller. Work that can outlive the request
    /// takes it along.
    place: Place,
}

impl Caller {
    fn actor(&self) -> Actor {
        Actor {
            oid: self.identity.oid,
            name: self.identity.name.clone(),
        }
    }
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        // Read first, judged only once the token is.
        let id = Path::<String>::from_request_parts(parts, state).await;
        let bearer = bearer(&parts.headers).ok_or(ApiError::Unauthenticated)?;
        let identity = state.verifier.verify(bearer).await?;
        // Before anything is asked of another service or read from the body.
        let permit = state
            .limits
            .requests
            .take(identity.oid)
            .ok_or(ApiError::TooManyRequests)?;
        // Kept until the answer is sent, on the routes that have it so.
        let place = parts.extensions.get::<Place>().cloned();
        let place = place.unwrap_or_default();
        place.fill(permit);
        let repo = id
            .ok()
            .and_then(|Path(id)| Uuid::parse_str(&id).ok())
            .ok_or(ApiError::NotFound)?;
        let access = state.access.access(&identity, bearer, repo).await?;
        if access == Access::None {
            return Err(ApiError::NotFound);
        }
        Ok(Self {
            identity,
            bearer: bearer.to_owned(),
            access,
            repo,
            place,
        })
    }
}

/// The token of an `Authorization: Bearer` header.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then_some(token)
}

#[derive(Deserialize)]
struct ListParams {
    path_prefix: Option<String>,
    owner: Option<Uuid>,
}

#[derive(Deserialize)]
struct LockBody {
    paths: Vec<String>,
    note: Option<String>,
}

/// The lock a caller wants released: the one they saw, not any on its path.
#[derive(Deserialize)]
struct Named {
    path: String,
    id: Uuid,
}

#[derive(Deserialize)]
struct UnlockBody {
    locks: Vec<Named>,
}

#[derive(Deserialize)]
struct ForceUnlockBody {
    locks: Vec<Named>,
    reason: String,
}

#[derive(Serialize)]
struct Locks {
    locks: Vec<LockRow>,
}

#[derive(Serialize)]
struct Released {
    released: Vec<LockRow>,
}

async fn list(
    State(state): State<AppState>,
    caller: Caller,
    query: Result<Query<ListParams>, QueryRejection>,
) -> Result<Json<Locks>, ApiError> {
    let Query(params) = query.map_err(|_| ApiError::Invalid("the query is not valid"))?;
    // Empty and "/" are the root: no filter.
    let prefix = match params.path_prefix.as_deref() {
        None | Some("" | "/") => None,
        Some(raw) => Some(repo_path(raw)?),
    };
    let repo = caller.repo;
    let locks = to_completion(caller.place, async move {
        let prefix = prefix.as_ref().map(RepoPath::as_str);
        Ok(state.store.list(repo, prefix, params.owner).await?)
    })
    .await?;
    Ok(Json(Locks { locks }))
}

async fn lock(
    State(state): State<AppState>,
    caller: Caller,
    body: Result<Json<LockBody>, JsonRejection>,
) -> Result<Json<Locks>, ApiError> {
    let Json(body) = body?;
    let paths = repo_paths(&body.paths)?;
    let note = match body.note.as_deref() {
        Some(note) if !note.trim().is_empty() => Some(text(note)?.to_owned()),
        _ => None,
    };
    let (repo, actor) = (caller.repo, caller.actor());
    let locks = to_completion(caller.place, async move {
        let taken = state
            .store
            .lock(repo, &actor, &paths, note.as_deref())
            .await?;
        if !taken.new.is_empty() {
            state.events.publish(LockEvent::Locked {
                repo,
                locks: taken.new,
            });
        }
        Ok(taken.locks)
    })
    .await?;
    Ok(Json(Locks { locks }))
}

async fn unlock(
    State(state): State<AppState>,
    caller: Caller,
    body: Result<Json<UnlockBody>, JsonRejection>,
) -> Result<Json<Released>, ApiError> {
    let Json(body) = body?;
    let locks = named_locks(&body.locks)?;
    let (repo, actor) = (caller.repo, caller.actor());
    let released = to_completion(caller.place, async move {
        let released = state.store.unlock(repo, &actor, &locks).await?;
        if !released.is_empty() {
            state.events.publish(LockEvent::Unlocked {
                repo,
                locks: released.clone(),
            });
        }
        Ok(released)
    })
    .await?;
    Ok(Json(Released { released }))
}

async fn force_unlock(
    State(state): State<AppState>,
    caller: Caller,
    body: Result<Json<ForceUnlockBody>, JsonRejection>,
) -> Result<Json<Released>, ApiError> {
    if caller.access != Access::Admin {
        return Err(ApiError::Forbidden);
    }
    let Json(body) = body?;
    let locks = named_locks(&body.locks)?;
    let reason = text(body.reason.trim())?.to_owned();
    if reason.is_empty() {
        return Err(ApiError::Invalid("a reason is required"));
    }
    let (repo, actor) = (caller.repo, caller.actor());
    let released = to_completion(caller.place, async move {
        let released = state
            .store
            .force_unlock(repo, &actor, &locks, &reason)
            .await?;
        if !released.is_empty() {
            state.events.publish(LockEvent::ForceUnlocked {
                repo,
                locks: released.clone(),
                by: actor.name,
                by_oid: actor.oid,
                reason,
            });
        }
        Ok(released)
    })
    .await?;
    Ok(Json(Released { released }))
}

/// Runs what a request asks of the database in a task of its own. The time
/// limit, or a caller who leaves, then cannot commit a change and drop its event.
/// Nor can it hide a statement: the database works on until that is done, so it
/// counts as the caller's request until then.
async fn to_completion<T: Send + 'static>(
    place: Place,
    work: impl Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    let counted = async move {
        let _place = place;
        work.await
    };
    tokio::spawn(counted).await.unwrap_or_else(|_| {
        // The join error is not logged: it quotes a panic's message.
        tracing::error!("the work of a request did not finish");
        Err(ApiError::Unavailable)
    })
}

/// The event stream of a repository. Needs only read access.
async fn watch(State(state): State<AppState>, caller: Caller) -> Result<Response, ApiError> {
    let permit = state
        .limits
        .streams
        .take(caller.identity.oid)
        .ok_or(ApiError::TooManyStreams)?;
    // Before the client is told `ready`, so that nothing from then on is missed.
    let changes = state.events.subscribe();
    let closed = state.events.closed();
    let (store, repo) = (state.store, caller.repo);
    to_completion(caller.place, async move {
        Ok(store.check_enrolled(repo).await?)
    })
    .await?;
    Ok(events::stream(
        changes,
        closed,
        Watch {
            repo: caller.repo,
            identity: caller.identity,
            bearer: caller.bearer,
            access: state.access,
            recheck: state.access_recheck,
        },
        permit,
    ))
}

fn repo_path(raw: &str) -> Result<RepoPath, ApiError> {
    if raw.len() > MAX_PATH_BYTES {
        return Err(ApiError::Invalid("a path is longer than 1024 bytes"));
    }
    RepoPath::parse(raw).map_err(|_| ApiError::Invalid("a path is not a repository path"))
}

/// The paths of a request body.
fn repo_paths(raw: &[String]) -> Result<Vec<RepoPath>, ApiError> {
    check_count(raw.len())?;
    raw.iter().map(|path| repo_path(path)).collect()
}

/// The locks a request body names. One named twice is one entry.
fn named_locks(raw: &[Named]) -> Result<HashMap<RepoPath, Uuid>, ApiError> {
    check_count(raw.len())?;
    let mut locks = HashMap::with_capacity(raw.len());
    for named in raw {
        let earlier = locks.insert(repo_path(&named.path)?, named.id);
        if earlier.is_some_and(|id| id != named.id) {
            return Err(ApiError::Invalid("a path is named with two ids"));
        }
    }
    Ok(locks)
}

fn check_count(entries: usize) -> Result<(), ApiError> {
    match entries {
        0 => Err(ApiError::Invalid("no paths were given")),
        1..=MAX_ENTRIES => Ok(()),
        _ => Err(ApiError::TooLarge),
    }
}

/// A `note` or `reason` the database can hold.
fn text(raw: &str) -> Result<&str, ApiError> {
    // Postgres text cannot hold NUL.
    if raw.contains('\0') {
        return Err(ApiError::Invalid("text must not contain NUL characters"));
    }
    if raw.chars().count() > MAX_TEXT_CHARS {
        return Err(ApiError::Invalid("text is longer than 500 characters"));
    }
    Ok(raw)
}

async fn info(State(state): State<AppState>) -> Json<Info> {
    Json(state.info)
}

/// Whether the database answers. Not for a platform that restarts what fails:
/// that would not bring the database back.
async fn ready(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    if state.health.is_good().await {
        Ok(StatusCode::OK)
    } else {
        Err(ApiError::Unavailable)
    }
}

async fn time_limit(request: Request, next: Next) -> Response {
    tokio::time::timeout(REQUEST_TIMEOUT, next.run(request))
        .await
        .unwrap_or_else(|_| {
            tracing::warn!("a request timed out");
            ApiError::Unavailable.into_response()
        })
}

/// Who holds a lock can change at any moment, and errors pass: no answer is for
/// a cache.
async fn no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// A panic in a handler is answered like any other failure.
async fn catch_panic(request: Request, next: Next) -> Response {
    // Nothing of the request is used again after a panic.
    AssertUnwindSafe(next.run(request))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| {
            tracing::error!("a request handler panicked");
            ApiError::Unavailable.into_response()
        })
}

/// The route's template, never the URL: that holds ids and path names.
async fn log_request(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = known_method(request.method());
    let matched = request.extensions().get::<MatchedPath>().cloned();
    let response = next.run(request).await;
    tracing::info!(
        %method,
        route = matched.as_ref().map_or("unmatched", MatchedPath::as_str),
        status = response.status().as_u16(),
        duration_ms = started.elapsed().as_millis(),
        "request"
    );
    response
}

/// The caller chooses the method's text, so only the standard ones are logged.
fn known_method(method: &Method) -> &'static str {
    match method.as_str() {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "PATCH" => "PATCH",
        "DELETE" => "DELETE",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        "CONNECT" => "CONNECT",
        "TRACE" => "TRACE",
        _ => "other",
    }
}
