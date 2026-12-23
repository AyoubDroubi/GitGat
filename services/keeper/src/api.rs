//! The HTTP API. A request is judged in order: its token, the caller's access
//! to the repository, then what it asks for.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, FromRequestParts, MatchedPath, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use barrage_core::path::RepoPath;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Access, RepoAccess};
use crate::auth::TokenVerifier;
use crate::error::ApiError;
use crate::events::{EventHub, LockEvent};
use crate::store::{Actor, LockRow, LockStore};

const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATHS: usize = 5_000;
const MAX_PATH_BYTES: usize = 1024;
/// For `note` and `reason`.
const MAX_TEXT_CHARS: usize = 500;
/// Longest a lock request may take, reading its body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct AppState {
    pub store: LockStore,
    pub verifier: Arc<dyn TokenVerifier>,
    pub access: Arc<dyn RepoAccess>,
    pub events: EventHub,
}

pub fn router(state: AppState) -> Router {
    // The limits are on these routes only: an event stream must outlive them.
    let locks = Router::new()
        .route("/v1/repos/{id}/locks", get(list).post(lock).delete(unlock))
        .route("/v1/repos/{id}/locks/force-unlock", post(force_unlock))
        .route_layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .route_layer(middleware::from_fn(time_limit));
    Router::new()
        .route("/healthz", get(health))
        .merge(locks)
        .fallback(async || ApiError::NotFound)
        .method_not_allowed_fallback(async || ApiError::MethodNotAllowed)
        .layer(middleware::from_fn(log_request))
        .with_state(state)
}

/// A caller with a valid token and access to the repository in the URL.
struct Caller {
    actor: Actor,
    access: Access,
    repo: Uuid,
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        // Read first, judged only once the token is.
        let id = Path::<String>::from_request_parts(parts, state).await;
        let bearer = bearer(&parts.headers).ok_or(ApiError::Unauthenticated)?;
        let identity = state.verifier.verify(bearer).await?;
        let repo = id
            .ok()
            .and_then(|Path(id)| Uuid::parse_str(&id).ok())
            .ok_or(ApiError::NotFound)?;
        let access = state.access.access(&identity, bearer, repo).await?;
        if access == Access::None {
            return Err(ApiError::NotFound);
        }
        Ok(Self {
            actor: Actor {
                oid: identity.oid,
                name: identity.name,
            },
            access,
            repo,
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

#[derive(Deserialize)]
struct UnlockBody {
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct ForceUnlockBody {
    paths: Vec<String>,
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
    let prefix = prefix.as_ref().map(RepoPath::as_str);
    let locks = state.store.list(caller.repo, prefix, params.owner).await?;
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
        Some(note) if !note.trim().is_empty() => Some(text(note)?),
        _ => None,
    };
    let taken = state
        .store
        .lock(caller.repo, &caller.actor, &paths, note)
        .await?;
    if !taken.new.is_empty() {
        state.events.publish(LockEvent::Locked {
            repo: caller.repo,
            locks: taken.new,
        });
    }
    Ok(Json(Locks { locks: taken.locks }))
}

async fn unlock(
    State(state): State<AppState>,
    caller: Caller,
    body: Result<Json<UnlockBody>, JsonRejection>,
) -> Result<Json<Released>, ApiError> {
    let Json(body) = body?;
    let paths = repo_paths(&body.paths)?;
    let released = state
        .store
        .unlock(caller.repo, &caller.actor, &paths)
        .await?;
    if !released.is_empty() {
        state.events.publish(LockEvent::Unlocked {
            repo: caller.repo,
            locks: released.clone(),
        });
    }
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
    let paths = repo_paths(&body.paths)?;
    let reason = text(body.reason.trim())?;
    if reason.is_empty() {
        return Err(ApiError::Invalid("a reason is required"));
    }
    let released = state
        .store
        .force_unlock(caller.repo, &caller.actor, &paths, reason)
        .await?;
    if !released.is_empty() {
        state.events.publish(LockEvent::ForceUnlocked {
            repo: caller.repo,
            locks: released.clone(),
            by: caller.actor.name,
            reason: reason.to_owned(),
        });
    }
    Ok(Json(Released { released }))
}

fn repo_path(raw: &str) -> Result<RepoPath, ApiError> {
    if raw.len() > MAX_PATH_BYTES {
        return Err(ApiError::Invalid("a path is longer than 1024 bytes"));
    }
    RepoPath::parse(raw).map_err(|_| ApiError::Invalid("a path is not a repository path"))
}

/// The paths of a request body.
fn repo_paths(raw: &[String]) -> Result<Vec<RepoPath>, ApiError> {
    if raw.is_empty() {
        return Err(ApiError::Invalid("no paths were given"));
    }
    if raw.len() > MAX_PATHS {
        return Err(ApiError::TooLarge);
    }
    raw.iter().map(|path| repo_path(path)).collect()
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

async fn health(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    match tokio::time::timeout(HEALTH_TIMEOUT, state.store.ping()).await {
        Ok(pinged) => {
            pinged?;
            Ok(StatusCode::OK)
        }
        Err(_) => {
            tracing::warn!("the health check timed out");
            Err(ApiError::Unavailable)
        }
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

/// The route's template, never the URL: that holds ids and path names.
async fn log_request(request: Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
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
