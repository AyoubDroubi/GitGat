//! Errors as the HTTP API answers them:
//! `{"error":{"code","message","conflicts"?}}`.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

use crate::access::AccessError;
use crate::auth::AuthError;
use crate::store::{LockRow, StoreError};

/// Why a request was refused. Nothing here describes the service's insides.
#[derive(Debug)]
pub enum ApiError {
    Unauthenticated,
    /// Also the answer to a caller without access to a repository.
    NotFound,
    Forbidden,
    NotOwner(Vec<LockRow>),
    Locked(Vec<LockRow>),
    Changed(Vec<LockRow>),
    Invalid(&'static str),
    MethodNotAllowed,
    TooLarge,
    /// The caller would hold too many locks in one repository.
    LockLimit,
    TooManyRequests,
    TooManyStreams,
    Unavailable,
}

#[derive(Serialize)]
struct Envelope {
    error: ErrorBody,
}

#[derive(Serialize)]
struct ErrorBody {
    code: &'static str,
    message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    conflicts: Option<Vec<LockRow>>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        use StatusCode as S;
        // In seconds. A request is over soon, a stream only when it is closed.
        let retry_after: Option<u16> = match self {
            Self::TooManyRequests => Some(1),
            Self::TooManyStreams => Some(30),
            _ => None,
        };
        let (status, code, message, conflicts) = match self {
            Self::Unauthenticated => (
                S::UNAUTHORIZED,
                "unauthenticated",
                "a valid bearer token is required",
                None,
            ),
            Self::NotFound => (S::NOT_FOUND, "not_found", "not found", None),
            Self::Forbidden => (
                S::FORBIDDEN,
                "forbidden",
                "only an administrator may do this",
                None,
            ),
            Self::NotOwner(rows) => (
                S::FORBIDDEN,
                "not_owner",
                "some locks belong to someone else",
                Some(rows),
            ),
            Self::Locked(rows) => (
                S::CONFLICT,
                "locked",
                "some paths are locked by someone else",
                Some(rows),
            ),
            Self::Changed(rows) => (
                S::CONFLICT,
                "changed",
                "some locks are not the ones named",
                Some(rows),
            ),
            Self::Invalid(message) => (S::BAD_REQUEST, "invalid_request", message, None),
            Self::MethodNotAllowed => (
                S::METHOD_NOT_ALLOWED,
                "invalid_request",
                "method not allowed",
                None,
            ),
            Self::TooLarge => (
                S::PAYLOAD_TOO_LARGE,
                "too_large",
                "the request is too large",
                None,
            ),
            Self::LockLimit => (
                S::CONFLICT,
                "lock_limit",
                "you would hold too many locks in this repository",
                None,
            ),
            Self::TooManyRequests => (
                S::TOO_MANY_REQUESTS,
                "too_many_requests",
                "you have too many requests running",
                None,
            ),
            Self::TooManyStreams => (
                S::TOO_MANY_REQUESTS,
                "too_many_requests",
                "you have too many event streams open",
                None,
            ),
            Self::Unavailable => (
                S::SERVICE_UNAVAILABLE,
                "unavailable",
                "the service is temporarily unavailable",
                None,
            ),
        };
        let body = Json(Envelope {
            error: ErrorBody {
                code,
                message,
                conflicts,
            },
        });
        let mut response = (status, body).into_response();
        let headers = response.headers_mut();
        if status == S::UNAUTHORIZED {
            headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        if let Some(seconds) = retry_after {
            headers.insert(header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// Reports a panic by where it happened only: its message can quote what was
/// being worked on. Replaces the process's panic hook, so it is for the binary.
pub fn hide_panic_text() {
    std::panic::set_hook(Box::new(|panic| {
        let location = panic.location().map(ToString::to_string);
        let location = location.as_deref().unwrap_or("unknown");
        tracing::error!(location, "a panic");
    }));
}

/// A database error reduced to what is safe to log: a word, and the SQLSTATE if
/// the database gave one. Its message and source can describe the connection.
pub fn database_cause(error: &sqlx::Error) -> String {
    let category = match error {
        sqlx::Error::Configuration(_) => "configuration",
        sqlx::Error::Database(_) => "database",
        sqlx::Error::Io(_) => "io",
        sqlx::Error::Tls(_) => "tls",
        sqlx::Error::Protocol(_) => "protocol",
        sqlx::Error::PoolTimedOut => "pool_timeout",
        sqlx::Error::PoolClosed => "pool_closed",
        _ => "other",
    };
    match error.as_database_error().and_then(|error| error.code()) {
        Some(sqlstate) => format!("{category} {sqlstate}"),
        None => category.into(),
    }
}

/// Whether this can pass by itself: the database cannot be reached, is starting
/// or stopping, or has no connection left. All else needs someone to act.
pub fn is_outage(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Io(_) => true,
        sqlx::Error::Database(error) => error.code().is_some_and(|code| {
            // Connection failures, shutdowns and start-up, too many connections.
            code.starts_with("08") || matches!(&*code, "57P01" | "57P02" | "57P03" | "53300")
        }),
        _ => false,
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::UnknownRepository => Self::NotFound,
            StoreError::Conflict(rows) => Self::Locked(rows),
            StoreError::NotOwner(rows) => Self::NotOwner(rows),
            StoreError::Changed(rows) => Self::Changed(rows),
            StoreError::LockLimit => Self::LockLimit,
            StoreError::Unavailable(ref source) => {
                tracing::error!(cause = database_cause(source), "{error}");
                Self::Unavailable
            }
        }
    }
}

impl From<AuthError> for ApiError {
    fn from(error: AuthError) -> Self {
        match error {
            AuthError::Invalid => Self::Unauthenticated,
            AuthError::KeysUnavailable => {
                tracing::warn!("{error}");
                Self::Unavailable
            }
        }
    }
}

impl From<AccessError> for ApiError {
    fn from(error: AccessError) -> Self {
        tracing::warn!("{error}");
        Self::Unavailable
    }
}

impl From<JsonRejection> for ApiError {
    fn from(rejection: JsonRejection) -> Self {
        // The rejection's text can quote the request, so it is not passed on.
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Self::TooLarge
        } else {
            Self::Invalid("the body is not the expected JSON")
        }
    }
}
