//! The HTTP API, called through the router with stand-ins for Entra and Azure
//! DevOps.

mod common;

use std::cell::RefCell;
use std::io;
use std::sync::{Arc, Once};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use barrage_keeper::access::DenyAll;
use barrage_keeper::api::{AppState, router};
use barrage_keeper::events::EventHub;
use barrage_keeper::store::LockStore;
use common::fakes::{FakeAccess, FakeVerifier, OMAR, REPO, SARA, UNENROLLED};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::net::TcpListener;
use tokio::time::Instant;
use tower::ServiceExt;

const ORG: &str = "contoso";
const TWO_MIB: usize = 2 * 1024 * 1024;

thread_local! {
    /// What this test has logged. Each test runs on a thread of its own.
    static LOG: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

struct ThreadLog;

impl io::Write for ThreadLog {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        LOG.with_borrow_mut(|log| log.extend_from_slice(bytes));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One subscriber for the whole binary, in place before any request. One per
/// test would race over which log statements are enabled.
fn capture_logs() {
    static CAPTURING: Once = Once::new();
    CAPTURING.call_once(|| {
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(|| ThreadLog)
            .init();
    });
}

fn state(pool: PgPool) -> AppState {
    capture_logs();
    AppState {
        store: LockStore::new(pool, ORG.into()),
        verifier: Arc::new(FakeVerifier),
        access: Arc::new(FakeAccess),
        events: EventHub::new(),
    }
}

/// The service on a fresh database with `REPO` enrolled.
async fn app() -> (Router, PgPool) {
    let pool = common::pool().await;
    let state = state(pool.clone());
    state.store.enroll(REPO, "game").await.unwrap();
    (router(state), pool)
}

fn locks_url() -> String {
    format!("/v1/repos/{REPO}/locks")
}

fn force_url() -> String {
    format!("/v1/repos/{REPO}/locks/force-unlock")
}

/// The four lock routes of a repository, each with a body it would accept.
fn routes(repo: &str) -> [(Method, String, Option<Value>); 4] {
    let locks = format!("/v1/repos/{repo}/locks");
    [
        (Method::GET, locks.clone(), None),
        (Method::POST, locks.clone(), Some(json!({"paths": ["a"]}))),
        (Method::DELETE, locks.clone(), Some(json!({"paths": ["a"]}))),
        (
            Method::POST,
            format!("{locks}/force-unlock"),
            Some(json!({"paths": ["a"], "reason": "why"})),
        ),
    ]
}

fn request(method: Method, url: &str, token: Option<&str>, body: Option<&Value>) -> Request<Body> {
    let mut request = Request::builder().method(method).uri(url);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap()
}

/// The status, headers and JSON body of the answer. An empty body is `null`.
async fn answer(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap_or_else(|_| panic!("not JSON: {body:?}"))
    };
    (status, headers, body)
}

async fn call(
    app: &Router,
    method: Method,
    url: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, body) = answer(app, request(method, url, Some(token), body.as_ref())).await;
    (status, body)
}

async fn lock(app: &Router, token: &str, body: Value) -> (StatusCode, Value) {
    call(app, Method::POST, &locks_url(), token, Some(body)).await
}

/// Asserts an error answer in the envelope, without conflicts.
#[track_caller]
fn assert_error((status, body): &(StatusCode, Value), expected: StatusCode, code: &str) {
    assert_eq!(*status, expected, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
    assert!(body["error"]["message"].is_string(), "{body}");
    assert!(body["error"].get("conflicts").is_none(), "{body}");
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn held(pool: &PgPool) -> i64 {
    count(pool, "select count(*) from locks").await
}

/// The `path` of each row.
fn paths_of(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["path"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn lock_list_unlock_round_trip() {
    let (app, pool) = app().await;
    let taken = lock(
        &app,
        "sara",
        json!({"paths": ["Content/Hero.uasset"], "note": "rig"}),
    )
    .await;
    assert_eq!(taken.0, StatusCode::OK, "{}", taken.1);
    let row = &taken.1["locks"][0];
    assert_eq!(row["path"], "Content/Hero.uasset");
    assert_eq!(row["owner_oid"], SARA.to_string());
    assert_eq!(row["owner_name"], "Sara");
    assert_eq!(row["note"], "rig");
    assert!(row["created_at"].is_string());

    // Asking again, with one more file, still lists everything asked for.
    let again = lock(&app, "sara", json!({"paths": ["content/hero.uasset", "b"]})).await;
    assert_eq!(paths_of(&again.1["locks"]), ["b", "Content/Hero.uasset"]);
    assert_eq!(again.1["locks"][1], *row);

    let listed = call(&app, Method::GET, &locks_url(), "omar", None).await;
    assert_eq!(listed, (StatusCode::OK, again.1.clone()));

    let wanted = json!({"paths": ["content/HERO.uasset", "b", "nothing"]});
    let released = call(&app, Method::DELETE, &locks_url(), "sara", Some(wanted)).await;
    assert_eq!(released.0, StatusCode::OK);
    assert_eq!(released.1["released"], again.1["locks"]);
    assert_eq!(held(&pool).await, 0);
}

#[tokio::test]
async fn conflict_is_409_and_names_the_owner() {
    let (app, pool) = app().await;
    lock(&app, "omar", json!({"paths": ["b"]})).await;
    let (status, body) = lock(&app, "sara", json!({"paths": ["a", "B"]})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "locked");
    assert_eq!(body["error"]["conflicts"][0]["owner_name"], "Omar");
    assert_eq!(body["error"]["conflicts"][0]["path"], "b");
    assert_eq!(held(&pool).await, 1);
}

#[tokio::test]
async fn releasing_someone_elses_lock_is_403_with_the_conflicts() {
    let (app, pool) = app().await;
    lock(&app, "omar", json!({"paths": ["b"]})).await;
    let wanted = json!({"paths": ["b"]});
    let (status, body) = call(&app, Method::DELETE, &locks_url(), "sara", Some(wanted)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "not_owner");
    assert_eq!(body["error"]["conflicts"][0]["owner_name"], "Omar");
    assert_eq!(held(&pool).await, 1);
}

#[tokio::test]
async fn no_token_is_401() {
    let (app, pool) = app().await;
    for repo in [REPO.to_string(), "not-a-uuid".into()] {
        for (method, url, body) in routes(&repo) {
            for authorization in [
                None,
                Some("Bearer forged"),
                Some("Bearer "),
                Some("Bearer"),
                Some("Basic sara"),
                Some("sara"),
            ] {
                let mut request = request(method.clone(), &url, None, body.as_ref());
                if let Some(value) = authorization {
                    let value = value.parse().unwrap();
                    request.headers_mut().insert(header::AUTHORIZATION, value);
                }
                let (status, headers, body) = answer(&app, request).await;
                assert_error(&(status, body), StatusCode::UNAUTHORIZED, "unauthenticated");
                assert_eq!(headers[header::WWW_AUTHENTICATE], "Bearer");
            }
        }
    }
    // Nothing about the input rules either.
    let junk = Request::post(locks_url()).body(Body::from("{")).unwrap();
    assert_eq!(answer(&app, junk).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(held(&pool).await, 0);
}

#[tokio::test]
async fn the_bearer_scheme_is_case_insensitive() {
    let (app, _pool) = app().await;
    for scheme in ["bearer", "BEARER"] {
        let request = Request::get(locks_url())
            .header(header::AUTHORIZATION, format!("{scheme} sara"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(answer(&app, request).await.0, StatusCode::OK, "{scheme}");
    }
}

#[tokio::test]
async fn no_access_and_unknown_repository_look_the_same() {
    let (app, pool) = app().await;
    let not_found = call(&app, Method::GET, &locks_url(), "stranger", None).await;
    assert_error(&not_found, StatusCode::NOT_FOUND, "not_found");
    for (token, repo) in [
        ("stranger", REPO.to_string()),
        // Access granted, but the service does not know the repository.
        ("admin", UNENROLLED.to_string()),
        ("admin", "not-a-uuid".into()),
        ("admin", "%FF".into()),
    ] {
        for (method, url, body) in routes(&repo) {
            let outcome = call(&app, method.clone(), &url, token, body).await;
            assert_eq!(outcome, not_found, "{token} {method} {url}");
        }
    }
    // Without access, bad input is not looked at.
    for (method, url, _) in routes(&REPO.to_string()) {
        let body = json!({"paths": "junk"});
        let outcome = call(&app, method, &url, "stranger", Some(body)).await;
        assert_eq!(outcome, not_found, "{url}");
    }
    let bad_query = format!("{}?owner=junk", locks_url());
    let outcome = call(&app, Method::GET, &bad_query, "stranger", None).await;
    assert_eq!(outcome, not_found);
    assert_eq!(held(&pool).await, 0);
}

#[tokio::test]
async fn reader_cannot_force_unlock() {
    let (app, pool) = app().await;
    lock(&app, "omar", json!({"paths": ["a"]})).await;
    for body in [
        json!({"paths": ["a"], "reason": "mine now"}),
        // Refused before the body is judged.
        json!({"paths": []}),
    ] {
        let outcome = call(&app, Method::POST, &force_url(), "sara", Some(body)).await;
        assert_error(&outcome, StatusCode::FORBIDDEN, "forbidden");
    }
    assert_eq!(held(&pool).await, 1);
}

#[tokio::test]
async fn an_admin_can_force_unlock() {
    let (app, pool) = app().await;
    lock(&app, "omar", json!({"paths": ["a"]})).await;
    let body = json!({"paths": ["A"], "reason": "  on leave \n"});
    let (status, body) = call(&app, Method::POST, &force_url(), "admin", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["released"][0]["owner_oid"], OMAR.to_string());
    assert_eq!(held(&pool).await, 0);
    let reason: String =
        sqlx::query_scalar("select reason from audit_events where kind = 'force_unlock'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(reason, "on leave");
}

#[tokio::test]
async fn blank_reason_is_rejected() {
    let (app, pool) = app().await;
    lock(&app, "omar", json!({"paths": ["a"]})).await;
    for body in [
        json!({"paths": ["a"], "reason": "   "}),
        json!({"paths": ["a"], "reason": ""}),
        json!({"paths": ["a"], "reason": null}),
        json!({"paths": ["a"]}),
        json!({"paths": ["a"], "reason": "a\u{0}b"}),
        json!({"paths": ["a"], "reason": "é".repeat(501)}),
    ] {
        let outcome = call(&app, Method::POST, &force_url(), "admin", Some(body)).await;
        assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    }
    assert_eq!(held(&pool).await, 1);
    let body = json!({"paths": ["a"], "reason": format!(" {} ", "é".repeat(500))});
    let outcome = call(&app, Method::POST, &force_url(), "admin", Some(body)).await;
    assert_eq!(outcome.0, StatusCode::OK);
}

#[tokio::test]
async fn bad_paths_are_rejected() {
    let (app, pool) = app().await;
    let long = "a".repeat(1025);
    // 1,026 bytes in 513 characters.
    let wide = "é".repeat(513);
    for paths in [
        json!(["../x"]),
        json!(["C:/x"]),
        json!(["/x"]),
        json!([""]),
        json!([]),
        json!(["a\u{0}b"]),
        json!(["fine", "../x"]),
        json!([long]),
        json!([wide]),
    ] {
        for (method, url, _) in routes(&REPO.to_string()).into_iter().skip(1) {
            let body = json!({"paths": paths, "reason": "why"});
            let outcome = call(&app, method, &url, "admin", Some(body)).await;
            assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
        }
    }
    assert_eq!(held(&pool).await, 0);
    let longest = lock(&app, "sara", json!({"paths": ["a".repeat(1024)]})).await;
    assert_eq!(longest.0, StatusCode::OK);
}

#[tokio::test]
async fn limits_are_enforced() {
    let (app, pool) = app().await;
    let too_many: Vec<String> = (0..5001).map(|i| format!("f{i}")).collect();
    for (method, url, _) in routes(&REPO.to_string()).into_iter().skip(1) {
        let body = json!({"paths": too_many, "reason": "why"});
        let outcome = call(&app, method, &url, "admin", Some(body)).await;
        assert_error(&outcome, StatusCode::PAYLOAD_TOO_LARGE, "too_large");
    }
    for note in ["é".repeat(501), "a\u{0}b".into()] {
        let outcome = lock(&app, "sara", json!({"paths": ["a"], "note": note})).await;
        assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    }
    assert_eq!(held(&pool).await, 0);

    let most = lock(&app, "sara", json!({"paths": too_many[..5000]})).await;
    assert_eq!(most.0, StatusCode::OK);
    assert_eq!(held(&pool).await, 5000);
    let note = "é".repeat(500);
    let noted = lock(&app, "sara", json!({"paths": ["noted"], "note": note})).await;
    assert_eq!(noted.1["locks"][0]["note"], note);
    let blank = lock(&app, "sara", json!({"paths": ["blank"], "note": " \t"})).await;
    assert_eq!(blank.1["locks"][0]["note"], Value::Null);
}

#[tokio::test]
async fn a_body_over_2_mib_is_413() {
    let (app, pool) = app().await;
    // Valid JSON, padded with spaces to an exact size.
    let padded = |size: usize| {
        let mut body = json!({"paths": ["a"]}).to_string();
        body.push_str(&" ".repeat(size - body.len()));
        let mut request = request(Method::POST, &locks_url(), Some("sara"), None);
        request
            .headers_mut()
            .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        *request.body_mut() = Body::from(body);
        request
    };
    let (status, _, body) = answer(&app, padded(TWO_MIB + 1)).await;
    assert_error(&(status, body), StatusCode::PAYLOAD_TOO_LARGE, "too_large");
    assert_eq!(held(&pool).await, 0);
    assert_eq!(answer(&app, padded(TWO_MIB)).await.0, StatusCode::OK);
}

#[tokio::test]
async fn unreadable_bodies_use_the_envelope() {
    let (app, pool) = app().await;
    for (content_type, body) in [
        (Some("application/json"), "{"),
        (Some("application/json"), ""),
        (Some("application/json"), r#"{"paths":"a"}"#),
        (Some("application/json"), r#"{"note":"x"}"#),
        (Some("text/plain"), r#"{"paths":["a"],"reason":"why"}"#),
        (None, r#"{"paths":["a"],"reason":"why"}"#),
    ] {
        for (method, url, _) in routes(&REPO.to_string()).into_iter().skip(1) {
            let mut request = Request::builder()
                .method(method)
                .uri(url)
                .header(header::AUTHORIZATION, "Bearer admin");
            if let Some(content_type) = content_type {
                request = request.header(header::CONTENT_TYPE, content_type);
            }
            let (status, _, answered) = answer(&app, request.body(body.into()).unwrap()).await;
            assert_error(
                &(status, answered),
                StatusCode::BAD_REQUEST,
                "invalid_request",
            );
        }
    }
    assert_eq!(held(&pool).await, 0);
}

#[tokio::test]
async fn list_filters_by_prefix_and_owner() {
    let (app, _pool) = app().await;
    lock(&app, "sara", json!({"paths": ["Content/Maps/A.umap"]})).await;
    lock(&app, "omar", json!({"paths": ["Content/MapsOld/B.umap"]})).await;
    let list = async |query: &str| {
        let url = format!("{}?{query}", locks_url());
        call(&app, Method::GET, &url, "sara", None).await
    };
    let both = ["Content/Maps/A.umap", "Content/MapsOld/B.umap"];
    for (query, expected) in [
        (String::new(), &both[..]),
        ("path_prefix=".into(), &both[..]),
        ("path_prefix=/".into(), &both[..]),
        ("path_prefix=content/maps/".into(), &both[..1]),
        ("path_prefix=Content%5CMaps".into(), &both[..1]),
        (format!("owner={OMAR}"), &both[1..]),
        (format!("owner={OMAR}&path_prefix=content/maps"), &[]),
    ] {
        let (status, body) = list(&query).await;
        assert_eq!(status, StatusCode::OK, "{query}");
        assert_eq!(paths_of(&body["locks"]), expected, "{query}");
    }
    for query in [
        "owner=junk".into(),
        "owner=".into(),
        "path_prefix=..".into(),
        "path_prefix=/Content".into(),
        "path_prefix=C:/x".into(),
        "path_prefix=%00".into(),
        format!("path_prefix={}", "a".repeat(1025)),
    ] {
        let outcome = list(&query).await;
        assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    }
}

#[tokio::test]
async fn unknown_routes_and_methods_use_the_envelope() {
    let (app, _pool) = app().await;
    for url in ["/", "/v1", "/v1/repos", &format!("{}/x", locks_url())] {
        let outcome = call(&app, Method::GET, url, "sara", None).await;
        assert_error(&outcome, StatusCode::NOT_FOUND, "not_found");
    }
    for (method, url) in [
        (Method::PUT, locks_url()),
        (Method::GET, force_url()),
        (Method::POST, "/healthz".into()),
    ] {
        let outcome = call(&app, method, &url, "sara", None).await;
        assert_error(&outcome, StatusCode::METHOD_NOT_ALLOWED, "invalid_request");
    }
}

#[tokio::test]
async fn healthz_needs_no_token() {
    let (app, _pool) = app().await;
    let healthy = request(Method::GET, "/healthz", None, None);
    assert_eq!(answer(&app, healthy).await.0, StatusCode::OK);
}

#[tokio::test]
async fn database_down_is_503() {
    let (app, pool) = app().await;
    pool.close().await;
    let health = request(Method::GET, "/healthz", None, None);
    let mut outcomes = vec![{
        let (status, _, body) = answer(&app, health).await;
        (status, body)
    }];
    for (method, url, body) in routes(&REPO.to_string()) {
        outcomes.push(call(&app, method, &url, "admin", body).await);
    }
    for outcome in outcomes {
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        let shown = outcome.1.to_string().to_lowercase();
        for leak in ["select", "sql", "pool", "127.0.0.1", "postgres"] {
            assert!(!shown.contains(leak), "{shown}");
        }
    }
}

#[tokio::test]
async fn verifier_or_access_outage_is_503() {
    let (app, _pool) = app().await;
    for token in ["outage", "lost"] {
        for (method, url, body) in routes(&REPO.to_string()) {
            let outcome = call(&app, method, &url, token, body).await;
            assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        }
    }
}

#[tokio::test]
async fn deny_all_refuses_everything() {
    let pool = common::pool().await;
    let state = AppState {
        access: Arc::new(DenyAll),
        ..state(pool.clone())
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    for (method, url, body) in routes(&REPO.to_string()) {
        let outcome = call(&app, method, &url, "admin", body).await;
        assert_error(&outcome, StatusCode::NOT_FOUND, "not_found");
    }
    assert_eq!(held(&pool).await, 0);
}

/// A pool on a server that accepts connections and never says anything.
async fn silent_database() -> (PgPool, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("postgres://keeper@127.0.0.1:{port}/keeper");
    (PgPoolOptions::new().connect_lazy(&url).unwrap(), listener)
}

// The clock is paused, so it jumps to the next timer once all is idle.
#[tokio::test(start_paused = true)]
async fn healthz_gives_up_after_2_seconds() {
    let (pool, _listener) = silent_database().await;
    let app = router(state(pool));
    let started = Instant::now();
    let health = request(Method::GET, "/healthz", None, None);
    let (status, _, body) = answer(&app, health).await;
    assert_error(
        &(status, body),
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
    );
    assert_eq!(started.elapsed().as_secs(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_stuck_lock_request_gives_503_after_10_seconds() {
    let (pool, _listener) = silent_database().await;
    let app = router(state(pool));
    for (method, url, body) in routes(&REPO.to_string()) {
        let started = Instant::now();
        let outcome = call(&app, method, &url, "hang", body).await;
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        assert_eq!(started.elapsed().as_secs(), 10);
    }
}

#[tokio::test]
async fn logs_hold_no_paths_names_tokens_or_ids() {
    let (app, pool) = app().await;
    let body = json!({"paths": ["Secret/Plan.uasset"], "note": "quiet"});
    lock(&app, "omar", body).await;
    let url = format!("{}?path_prefix=Secret", locks_url());
    call(&app, Method::GET, &url, "sara", None).await;
    call(&app, Method::GET, "/hidden/route", "sara", None).await;
    pool.close().await;
    call(&app, Method::GET, &locks_url(), "sara", None).await;

    let log = String::from_utf8(LOG.take()).unwrap();
    for expected in [
        "method=POST route=\"/v1/repos/{id}/locks\" status=200 duration_ms=",
        "method=GET route=\"/v1/repos/{id}/locks\" status=200",
        "route=\"unmatched\" status=404",
        "the lock database is unavailable",
        "cause=\"pool_closed\"",
        "status=503",
    ] {
        assert!(log.contains(expected), "{expected}\n{log}");
    }
    let repo = REPO.to_string();
    for secret in [
        "Secret",
        "Plan",
        "quiet",
        "omar",
        "Omar",
        "sara",
        "Sara",
        "hidden",
        "path_prefix",
        &repo,
    ] {
        assert!(!log.contains(secret), "{secret}\n{log}");
    }
}
