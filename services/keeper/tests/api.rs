//! The HTTP API, called through the router with stand-ins for Entra and Azure
//! DevOps.

mod common;

use std::cell::RefCell;
use std::io;
use std::sync::{Arc, Once};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use barrage_keeper::access::DenyAll;
use barrage_keeper::api::{AppState, Info, router};
use barrage_keeper::error::hide_panic_text;
use barrage_keeper::events::{Announcement, EventHub};
use barrage_keeper::health::Health;
use barrage_keeper::limits::{CallerLimits, PerCaller};
use barrage_keeper::store::{LockStore, request_pool_options};
use common::fakes::{Answer, FakeAccess, FakeVerifier, OMAR, REPO, SARA, SwitchAccess, UNENROLLED};
use futures_util::StreamExt;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use sqlx::{AssertSqlSafe, PgPool};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tower::ServiceExt;
use uuid::Uuid;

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
    let health = common::health(&pool);
    state_with(pool, health)
}

fn state_with(pool: PgPool, health: Health) -> AppState {
    capture_logs();
    AppState {
        store: LockStore::new(pool, ORG.into()),
        verifier: Arc::new(FakeVerifier),
        access: Arc::new(FakeAccess),
        events: EventHub::new(),
        access_recheck: Duration::from_millis(100),
        limits: CallerLimits::default(),
        health,
        info: Info::new(Uuid::nil(), "api://keeper".into()),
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
    let release = json!({"locks": [{"path": "a", "id": Uuid::nil()}], "reason": "why"});
    [
        (Method::GET, locks.clone(), None),
        (Method::POST, locks.clone(), Some(json!({"paths": ["a"]}))),
        (Method::DELETE, locks.clone(), Some(release.clone())),
        (Method::POST, format!("{locks}/force-unlock"), Some(release)),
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

/// The body of a release of the locks on `paths` as they are now. A path that
/// nobody holds gets an id no lock has. The reason only matters to a forced one.
async fn release_of(app: &Router, paths: &[&str]) -> Value {
    let (status, listed) = call(app, Method::GET, &locks_url(), "admin", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let rows = listed["locks"].as_array().unwrap();
    let id = |path: &str| {
        rows.iter()
            .find(|row| row["path"].as_str().unwrap().eq_ignore_ascii_case(path))
            .map_or(json!(Uuid::nil()), |row| row["id"].clone())
    };
    let locks: Vec<Value> = paths
        .iter()
        .map(|path| json!({"path": path, "id": id(path)}))
        .collect();
    json!({"locks": locks, "reason": "why"})
}

/// A body for any change of `paths`, whatever they are.
fn any_change(paths: &[impl AsRef<str>]) -> Value {
    let paths: Vec<&str> = paths.iter().map(AsRef::as_ref).collect();
    let locks: Vec<Value> = paths
        .iter()
        .map(|path| json!({"path": path, "id": Uuid::nil()}))
        .collect();
    json!({"paths": paths, "locks": locks, "reason": "why"})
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
    assert_eq!(row["confirmed_at"], row["created_at"]);
    assert!(Uuid::parse_str(row["id"].as_str().unwrap()).is_ok());

    // Asking again, with one more file, still lists everything asked for.
    let again = lock(&app, "sara", json!({"paths": ["content/hero.uasset", "b"]})).await;
    assert_eq!(paths_of(&again.1["locks"]), ["b", "Content/Hero.uasset"]);
    let mut confirmed = again.1["locks"][1].clone();
    for field in ["id", "confirmed_at"] {
        assert_ne!(confirmed[field], row[field], "{field}");
        confirmed[field] = row[field].clone();
    }
    assert_eq!(confirmed, *row);

    let listed = call(&app, Method::GET, &locks_url(), "omar", None).await;
    assert_eq!(listed, (StatusCode::OK, again.1.clone()));

    let wanted = release_of(&app, &["content/HERO.uasset", "b", "nothing"]).await;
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
    let wanted = release_of(&app, &["b"]).await;
    let (status, body) = call(&app, Method::DELETE, &locks_url(), "sara", Some(wanted)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "not_owner");
    assert_eq!(body["error"]["conflicts"][0]["owner_name"], "Omar");
    assert_eq!(held(&pool).await, 1);
}

#[tokio::test]
async fn releasing_a_lock_that_changed_is_409_with_the_current_ones() {
    let (app, pool) = app().await;
    lock(&app, "sara", json!({"paths": ["a", "b"]})).await;
    let seen = release_of(&app, &["a", "b"]).await;
    let again = lock(&app, "sara", json!({"paths": ["b"]})).await;
    for (method, url, token) in [
        (Method::DELETE, locks_url(), "sara"),
        (Method::POST, force_url(), "admin"),
    ] {
        let (status, body) = call(&app, method, &url, token, Some(seen.clone())).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "changed");
        assert_eq!(body["error"]["conflicts"], again.1["locks"]);
    }
    assert_eq!(held(&pool).await, 2);
}

#[tokio::test]
async fn a_release_names_every_lock_by_path_and_id_once() {
    let (app, pool) = app().await;
    lock(&app, "admin", json!({"paths": ["a"]})).await;
    let named = release_of(&app, &["a"]).await["locks"][0].clone();
    let id = &named["id"];
    for locks in [
        json!([{"path": "a"}]),
        json!([{"id": id}]),
        json!([{"path": "a", "id": null}]),
        json!([{"path": "a", "id": "junk"}]),
        json!(["a"]),
        json!([named, {"path": "A", "id": Uuid::nil()}]),
    ] {
        for (method, url) in [(Method::DELETE, locks_url()), (Method::POST, force_url())] {
            let body = json!({"locks": locks, "paths": ["a"], "reason": "why"});
            let outcome = call(&app, method, &url, "admin", Some(body)).await;
            assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
        }
    }
    assert_eq!(held(&pool).await, 1);
    let twice = json!({"locks": [named, {"path": "A", "id": id}]});
    let (status, body) = call(&app, Method::DELETE, &locks_url(), "admin", Some(twice)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(paths_of(&body["released"]), ["a"]);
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
        let body = json!({"paths": "junk", "locks": "junk"});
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
        release_of(&app, &["a"]).await,
        // Refused before the body is judged.
        json!({"locks": []}),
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
    let mut body = release_of(&app, &["A"]).await;
    body["reason"] = json!("  on leave \n");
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
    let mut body = release_of(&app, &["a"]).await;
    let without = json!({"locks": body["locks"]});
    let outcome = call(&app, Method::POST, &force_url(), "admin", Some(without)).await;
    assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    for reason in [
        json!("   "),
        json!(""),
        json!(null),
        json!("a\u{0}b"),
        json!("é".repeat(501)),
    ] {
        body["reason"] = reason;
        let body = body.clone();
        let outcome = call(&app, Method::POST, &force_url(), "admin", Some(body)).await;
        assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    }
    assert_eq!(held(&pool).await, 1);
    body["reason"] = json!(format!(" {} ", "é".repeat(500)));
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
        &["../x"][..],
        &["C:/x"],
        &["/x"],
        &[""],
        &[],
        &["a\u{0}b"],
        &["fine", "../x"],
        &[&long],
        &[&wide],
    ] {
        for (method, url, _) in routes(&REPO.to_string()).into_iter().skip(1) {
            let body = any_change(paths);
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
        let body = any_change(&too_many);
        let outcome = call(&app, method, &url, "admin", Some(body)).await;
        assert_error(&outcome, StatusCode::PAYLOAD_TOO_LARGE, "too_large");
    }
    for note in ["é".repeat(501), "a\u{0}b".into()] {
        let outcome = lock(&app, "sara", json!({"paths": ["a"], "note": note})).await;
        assert_error(&outcome, StatusCode::BAD_REQUEST, "invalid_request");
    }
    assert_eq!(held(&pool).await, 0);

    // This is about the limit, not about speed: a busy disk can hold the commit of
    // 5000 locks past the time limit of a request. The outcome is unknown then,
    // and asking again is safe because the locks are Sara's own.
    // A quick refusal has another reason and is a fault.
    let mut most;
    let mut asked = 0;
    loop {
        let start = std::time::Instant::now();
        most = lock(&app, "sara", json!({"paths": too_many[..5000]})).await;
        asked += 1;
        if most.0 != StatusCode::SERVICE_UNAVAILABLE || asked == 6 {
            break;
        }
        let took = start.elapsed();
        assert!(took > Duration::from_secs(9), "refused after {took:?}");
    }
    assert_eq!(most.0, StatusCode::OK, "{}", most.1);
    assert_eq!(held(&pool).await, 5000);
    let body = any_change(&too_many[..5000]);
    let most = call(&app, Method::DELETE, &locks_url(), "admin", Some(body)).await;
    assert_eq!(most.0, StatusCode::FORBIDDEN);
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
    let valid = any_change(&["a"]).to_string();
    for (content_type, body) in [
        (Some("application/json"), "{"),
        (Some("application/json"), ""),
        (Some("application/json"), r#"{"paths":"a","locks":"a"}"#),
        (Some("application/json"), r#"{"note":"x"}"#),
        (Some("text/plain"), &valid),
        (None, &valid),
    ] {
        for (method, url, _) in routes(&REPO.to_string()).into_iter().skip(1) {
            let mut request = Request::builder()
                .method(method)
                .uri(url)
                .header(header::AUTHORIZATION, "Bearer admin");
            if let Some(content_type) = content_type {
                request = request.header(header::CONTENT_TYPE, content_type);
            }
            let (status, _, answered) =
                answer(&app, request.body(body.to_owned().into()).unwrap()).await;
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
async fn every_v1_answer_is_not_to_be_stored() {
    let pool = common::pool().await;
    let access = Arc::new(SwitchAccess::default());
    let state = AppState {
        access: access.clone(),
        ..state(pool)
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    let events = format!("/v1/repos/{REPO}/events");
    let mut answers = Vec::new();
    for (method, url, token, status) in [
        (Method::GET, locks_url(), Some("sara"), 200),
        (Method::GET, events.clone(), Some("sara"), 200),
        (Method::POST, locks_url(), Some("sara"), 400),
        (Method::GET, locks_url(), None, 401),
        (Method::GET, events, None, 401),
        (Method::POST, force_url(), Some("sara"), 403),
        (Method::GET, locks_url(), Some("stranger"), 404),
        (Method::GET, "/v1/nothing".into(), None, 404),
        (Method::PUT, locks_url(), Some("sara"), 405),
        (Method::GET, locks_url(), Some("outage"), 503),
    ] {
        let request = request(method, &url, token, None);
        answers.push((status, app.clone().oneshot(request).await.unwrap()));
    }
    access.switch(Answer::Panic);
    let panicking = request(Method::GET, &locks_url(), Some("sara"), None);
    answers.push((503, app.clone().oneshot(panicking).await.unwrap()));
    for (status, answer) in answers {
        assert_eq!(answer.status(), status);
        let stored: Vec<_> = answer
            .headers()
            .get_all(header::CACHE_CONTROL)
            .iter()
            .collect();
        assert_eq!(stored, ["no-store"], "{status}");
    }
}

#[tokio::test]
async fn health_checks_need_no_token() {
    let (app, _pool) = app().await;
    assert_eq!(readyz(&app).await.0, StatusCode::OK);
    assert_eq!(healthz(&app).await, StatusCode::OK);
}

async fn healthz(app: &Router) -> StatusCode {
    let request = request(Method::GET, "/healthz", None, None);
    app.clone().oneshot(request).await.unwrap().status()
}

async fn readyz(app: &Router) -> (StatusCode, Value) {
    let (status, _, body) = answer(app, request(Method::GET, "/readyz", None, None)).await;
    (status, body)
}

#[tokio::test]
async fn a_busy_service_is_healthy() {
    let pool = common::pool().await;
    let serving = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let app = router(state(serving.clone()));
    let _busy = serving.acquire().await.unwrap();
    let refused = call(&app, Method::GET, &locks_url(), "sara", None).await;
    assert_error(&refused, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert_eq!(readyz(&app).await.0, StatusCode::OK);
}

/// The connections of the health check, and when they last asked something:
/// `None` for a new one that has not asked yet.
async fn health_connections(pool: &PgPool) -> Vec<(i32, Option<chrono::DateTime<chrono::Utc>>)> {
    sqlx::query_as(
        "select pid, query_start from pg_stat_activity \
         where datname = current_database() and application_name = 'barrage-keeper-health'",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn calling_readyz_does_not_reach_the_database() {
    let pool = common::pool().await;
    let database = (*pool.connect_options()).clone();
    let health = Health::watch(database, Duration::from_secs(3600));
    let app = router(state_with(pool.clone(), health));
    assert_eq!(readyz(&app).await.0, StatusCode::OK);
    let before = health_connections(&pool).await;
    assert_eq!(before.len(), 1);
    let calls: Vec<_> = (0..500)
        .map(|_| send(&app, request(Method::GET, "/readyz", None, None)))
        .collect();
    for (number, call) in calls.into_iter().enumerate() {
        // Some callers do not wait for the answer.
        if number % 2 == 0 {
            call.abort();
        } else {
            assert_eq!(call.await.unwrap().0, StatusCode::OK);
        }
    }
    assert_eq!(health_connections(&pool).await, before);
}

/// Returns once `/readyz` answers `expected`.
async fn until_ready_is(app: &Router, expected: StatusCode) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, body) = readyz(app).await;
        if status == expected {
            return body;
        }
        assert!(Instant::now() < deadline, "still {status}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn readyz_follows_an_outage_and_recovers() {
    let (app, pool) = app().await;
    until_ready_is(&app, StatusCode::OK).await;
    let name: String = sqlx::query_scalar("select current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    // A database cannot refuse connections from within.
    let elsewhere = (*pool.connect_options()).clone().database("postgres");
    let elsewhere = PgPoolOptions::new().connect_with(elsewhere).await.unwrap();
    let allow_connections = async |allow: bool| {
        // The tests make the name: nothing needs quoting.
        let sql = format!("alter database {name} allow_connections {allow}");
        sqlx::query(AssertSqlSafe(sql))
            .execute(&elsewhere)
            .await
            .unwrap();
    };
    allow_connections(false).await;
    // A lost connection alone is replaced, so new ones are refused too.
    let end = "select pg_terminate_backend(pid) from pg_stat_activity \
         where datname = current_database() and application_name = 'barrage-keeper-health'";
    sqlx::query(end).execute(&pool).await.unwrap();
    let body = until_ready_is(&app, StatusCode::SERVICE_UNAVAILABLE).await;
    assert_error(
        &(StatusCode::SERVICE_UNAVAILABLE, body),
        StatusCode::SERVICE_UNAVAILABLE,
        "unavailable",
    );
    // Restarting the service would not bring the database back.
    assert_eq!(healthz(&app).await, StatusCode::OK);
    allow_connections(true).await;
    until_ready_is(&app, StatusCode::OK).await;

    let log = String::from_utf8(LOG.take()).unwrap();
    assert_eq!(log.matches("the health check failed").count(), 1, "{log}");
    assert!(log.contains("the health check passes again"), "{log}");
    // The tests' own database calls are logged here too.
    let ours = log.lines().filter(|line| line.contains("barrage_keeper"));
    let log: String = ours.collect();
    for leak in ["postgres", "127.0.0.1", &name] {
        assert!(!log.contains(leak), "{leak}\n{log}");
    }
}

/// One check finds the connection gone and replaces it: nobody is told of an
/// outage that is not there.
#[tokio::test]
async fn a_lost_health_connection_is_replaced_without_a_failure() {
    let (app, pool) = app().await;
    until_ready_is(&app, StatusCode::OK).await;
    let lost = health_connections(&pool).await[0].0;
    sqlx::query("select pg_terminate_backend($1)")
        .bind(lost)
        .execute(&pool)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !matches!(health_connections(&pool).await[..], [(pid, Some(_))] if pid != lost) {
        assert!(Instant::now() < deadline, "it was not replaced");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Let the check that made it finish.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(readyz(&app).await.0, StatusCode::OK);
    let log = String::from_utf8(LOG.take()).unwrap();
    assert!(!log.contains("the health check failed"), "{log}");
}

#[tokio::test]
async fn info_is_public_and_says_only_what_a_sign_in_needs() {
    let (app, _pool) = app().await;
    let (status, _, body) = answer(&app, request(Method::GET, "/v1/info", None, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        json!({
            "service": "barrage-keeper",
            "api_version": 1,
            "tenant_id": Uuid::nil(),
            "audience": "api://keeper",
            "scope": "locks.readwrite",
        })
    );
}

#[tokio::test]
async fn database_down_is_503() {
    let (app, pool) = app().await;
    pool.close().await;
    let mut outcomes = Vec::new();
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
async fn readyz_gives_up_after_2_seconds() {
    let (pool, _listener) = silent_database().await;
    let app = router(state(pool));
    let started = Instant::now();
    let health = request(Method::GET, "/readyz", None, None);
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

#[tokio::test]
async fn an_unknown_method_is_logged_as_other() {
    let (app, _pool) = app().await;
    let method = Method::from_bytes(b"HUNTER2").unwrap();
    call(&app, method, &locks_url(), "sara", None).await;
    let log = String::from_utf8(LOG.take()).unwrap();
    assert!(log.contains("method=other "), "{log}");
    assert!(!log.contains("HUNTER2"), "{log}");
}

#[tokio::test]
async fn repo_access_gets_the_token_without_the_scheme() {
    let pool = common::pool().await;
    let access = Arc::new(SwitchAccess::default());
    let state = AppState {
        access: access.clone(),
        ..state(pool)
    };
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    call(&app, Method::GET, &locks_url(), "sara", None).await;
    assert_eq!(access.seen(), ["sara"]);
}

/// The lock routes reach the database, which never answers. Real time, so that
/// the connection is really made first.
#[tokio::test]
async fn a_silent_database_gives_503_within_the_limit() {
    let (pool, _listener) = silent_database().await;
    let app = router(state(pool));
    let mut calls = Vec::new();
    for (method, url, body) in routes(&REPO.to_string()) {
        let app = app.clone();
        calls.push(tokio::spawn(async move {
            let started = Instant::now();
            let outcome = call(&app, method, &url, "admin", body).await;
            (outcome, started.elapsed())
        }));
    }
    for finished in calls {
        let (outcome, took) = finished.await.unwrap();
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        // The request limit of 10 seconds, with room for a busy machine and none
        // for a longer limit.
        assert!(took >= Duration::from_secs(10), "{took:?}");
        assert!(took < Duration::from_secs(13), "{took:?}");
    }
}

/// A change runs on after its request, so only the database can free the
/// connection of a statement that is stuck.
#[tokio::test]
async fn a_stuck_statement_is_503_and_gives_its_connection_back() {
    let pool = common::pool().await;
    let serving = request_pool_options()
        .max_connections(1)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let state = state(serving);
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    lock(&app, "sara", json!({"paths": ["a"]})).await;
    let wanted = release_of(&app, &["a"]).await;
    let mut hold = pool.begin().await.unwrap();
    sqlx::query("select 1 from locks for update")
        .execute(&mut *hold)
        .await
        .unwrap();

    let started = Instant::now();
    let outcome = call(&app, Method::DELETE, &locks_url(), "sara", Some(wanted)).await;
    let took = started.elapsed();
    assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    assert!(took >= Duration::from_secs(8), "{took:?}");
    // With the row still held, only the statement's own limit can end the wait.
    // Not timed: on a busy machine the request's 10 seconds can pass before the
    // database's answer is read.
    let deadline = Instant::now() + Duration::from_secs(30);
    while count(&pool, LOCK_WAITERS).await > 0 {
        assert!(Instant::now() < deadline, "the statement still waits");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The only connection serves again.
    let listed = call(&app, Method::GET, &locks_url(), "sara", None).await;
    assert_eq!(listed.0, StatusCode::OK, "{}", listed.1);
    assert_eq!(paths_of(&listed.1["locks"]), ["a"]);
    hold.rollback().await.unwrap();

    let log = String::from_utf8(LOG.take()).unwrap();
    // The SQLSTATE of a statement that ran out of time, and no message.
    assert!(log.contains("cause=\"database 57014\""), "{log}");
    assert!(!log.contains("canceling"), "{log}");
}

/// Stops changes halfway: the audit table is held, so their transactions wait
/// with rows written and not committed.
async fn hold_the_audit(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut hold = pool.begin().await.unwrap();
    sqlx::query("lock table audit_events in exclusive mode")
        .execute(&mut *hold)
        .await
        .unwrap();
    hold
}

/// Statements of this test's database that are waiting for a lock.
const LOCK_WAITERS: &str = "select count(*) from pg_stat_activity \
     where datname = current_database() and wait_event_type = 'Lock'";

/// Returns once a statement is waiting for a lock.
async fn until_waiting(pool: &PgPool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while count(pool, LOCK_WAITERS).await == 0 {
        assert!(Instant::now() < deadline, "nothing is waiting");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn next_event(events: &mut broadcast::Receiver<Arc<Announcement>>) -> Value {
    let event = tokio::time::timeout(Duration::from_secs(30), events.recv())
        .await
        .expect("no event")
        .unwrap();
    serde_json::from_str(event.json.as_ref().unwrap()).unwrap()
}

/// The service with Omar holding `a` and Sara holding `b`, and a subscription.
async fn watched() -> (Router, PgPool, broadcast::Receiver<Arc<Announcement>>) {
    let pool = common::pool().await;
    let state = state(pool.clone());
    state.store.enroll(REPO, "game").await.unwrap();
    let hub = state.events.clone();
    let app = router(state);
    lock(&app, "omar", json!({"paths": ["a"]})).await;
    lock(&app, "sara", json!({"paths": ["b"]})).await;
    let events = hub.subscribe();
    (app, pool, events)
}

/// One request of each kind that changes something, and the event it makes.
/// They release `a` and `b` as `app` has them now.
async fn changes(app: &Router) -> [(Method, String, &'static str, Value, &'static str); 3] {
    let a = release_of(app, &["a"]).await;
    let b = release_of(app, &["b"]).await;
    let c = json!({"paths": ["c"]});
    [
        (Method::POST, locks_url(), "sara", c, "locked"),
        (Method::DELETE, locks_url(), "sara", b, "unlocked"),
        (Method::POST, force_url(), "admin", a, "force_unlocked"),
    ]
}

fn send(app: &Router, request: Request<Body>) -> JoinHandle<(StatusCode, HeaderMap, Value)> {
    let app = app.clone();
    tokio::spawn(async move { answer(&app, request).await })
}

#[tokio::test]
async fn an_abandoned_change_is_still_announced() {
    let (app, pool, mut events) = watched().await;
    for (method, url, token, body, kind) in changes(&app).await {
        let hold = hold_the_audit(&pool).await;
        let sent = send(&app, request(method, &url, Some(token), Some(&body)));
        until_waiting(&pool).await;
        // What a disconnect does: the request's future is dropped.
        sent.abort();
        assert!(sent.await.unwrap_err().is_cancelled());
        hold.rollback().await.unwrap();
        assert_eq!(next_event(&mut events).await["kind"], kind);
    }
}

#[tokio::test]
async fn a_timed_out_change_is_answered_on_time_and_still_announced() {
    let (app, pool, mut events) = watched().await;
    let changes = changes(&app).await;
    let hold = hold_the_audit(&pool).await;
    let started = Instant::now();
    let sent: Vec<_> = changes
        .into_iter()
        .map(|(method, url, token, body, _)| {
            send(&app, request(method, &url, Some(token), Some(&body)))
        })
        .collect();
    for answered in sent {
        let (status, _, body) = answered.await.unwrap();
        let outcome = (status, body);
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    }
    let took = started.elapsed();
    assert!(took >= Duration::from_secs(10), "{took:?}");
    assert!(took < Duration::from_secs(20), "{took:?}");
    hold.rollback().await.unwrap();
    let mut kinds = Vec::new();
    for _ in 0..3 {
        kinds.push(next_event(&mut events).await["kind"].clone());
    }
    kinds.sort_by_key(ToString::to_string);
    assert_eq!(kinds, ["force_unlocked", "locked", "unlocked"]);
}

#[tokio::test]
async fn a_panic_is_503_and_its_text_is_not_logged() {
    let pool = common::pool().await;
    let access = Arc::new(SwitchAccess::default());
    access.switch(Answer::Panic);
    let app = router(AppState {
        access,
        ..state(pool)
    });
    for (method, url, body) in routes(&REPO.to_string()) {
        let outcome = call(&app, method, &url, "sara", body).await;
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    }
    let log = String::from_utf8(LOG.take()).unwrap();
    assert!(log.contains("a request handler panicked"), "{log}");
    assert!(log.contains("status=503"), "{log}");
    assert!(!log.contains("secret-panic-text"), "{log}");
}

/// The pool is first used inside a request's own task, so a panic on connecting
/// happens there and nowhere else in the request.
#[tokio::test]
async fn a_panic_inside_the_work_is_503_and_publishes_nothing() {
    let pool = common::pool().await;
    let panicking = PgPoolOptions::new()
        .after_connect(|_, _| Box::pin(async { panic!("secret-panic-text") }))
        .connect_lazy_with((*pool.connect_options()).clone());
    let state = state(panicking);
    let mut events = state.events.subscribe();
    let app = router(state);
    for (method, url, body) in routes(&REPO.to_string()) {
        let outcome = call(&app, method, &url, "admin", body).await;
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    }
    assert!(matches!(
        events.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));

    let log = String::from_utf8(LOG.take()).unwrap();
    assert_eq!(
        log.matches("the work of a request did not finish").count(),
        4,
        "{log}"
    );
    // It did not reach the request's own catch.
    assert!(!log.contains("a request handler panicked"), "{log}");
    assert!(!log.contains("secret-panic-text"), "{log}");
}

/// The service with room for `requests` and `streams` of each person.
async fn limited(requests: usize, streams: usize) -> (Router, PgPool, Arc<SwitchAccess>) {
    let pool = common::pool().await;
    let access = Arc::new(SwitchAccess::default());
    let state = AppState {
        access: access.clone(),
        limits: CallerLimits {
            requests: PerCaller::new(requests),
            streams: PerCaller::new(streams),
        },
        ..state(pool.clone())
    };
    state.store.enroll(REPO, "game").await.unwrap();
    (router(state), pool, access)
}

/// Asserts a 429 that says when to come back.
async fn assert_refused(app: &Router, url: &str, token: &str) {
    let request = request(Method::GET, url, Some(token), None);
    let response = app.clone().oneshot(request).await.unwrap();
    // Judged before the body is read: a stream that is let in has no end.
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_error(
        &(StatusCode::TOO_MANY_REQUESTS, body),
        StatusCode::TOO_MANY_REQUESTS,
        "too_many_requests",
    );
    let seconds: u32 = headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(seconds >= 1);
}

#[tokio::test]
async fn a_change_counts_until_it_is_done_even_without_its_request() {
    let (app, pool, _) = limited(2, 1).await;
    let hold = hold_the_audit(&pool).await;
    let mut sent = Vec::new();
    for path in ["a", "b"] {
        let body = json!({"paths": [path]});
        let change = request(Method::POST, &locks_url(), Some("sara"), Some(&body));
        sent.push(send(&app, change));
        until_waiting(&pool).await;
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    // One waits for the audit table, the other for the first.
    while count(&pool, LOCK_WAITERS).await < 2 {
        assert!(Instant::now() < deadline, "only one is waiting");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_refused(&app, &locks_url(), "sara").await;
    let other = call(&app, Method::GET, &locks_url(), "omar", None).await;
    assert_eq!(other.0, StatusCode::OK);

    for request in sent {
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
    }
    assert_refused(&app, &locks_url(), "sara").await;
    hold.rollback().await.unwrap();
    loop {
        let (status, body) = call(&app, Method::GET, &locks_url(), "sara", None).await;
        if status == StatusCode::OK && body["locks"].as_array().unwrap().len() == 2 {
            break;
        }
        assert!(Instant::now() < deadline, "still {status}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// With room for one request, each of these would leave none for the next.
#[tokio::test]
async fn a_request_that_fails_gives_its_place_back() {
    let (app, _pool, access) = limited(1, 1).await;
    let list = async || call(&app, Method::GET, &locks_url(), "sara", None).await.0;
    for answer in [Answer::Panic, Answer::Fail, Answer::Lost] {
        access.switch(answer);
        for _ in 0..3 {
            assert_ne!(list().await, StatusCode::TOO_MANY_REQUESTS);
        }
    }
    access.switch(Answer::Usual);
    let junk = lock(&app, "sara", json!({"paths": []})).await;
    assert_eq!(junk.0, StatusCode::BAD_REQUEST);
    assert_eq!(list().await, StatusCode::OK);

    // A caller who leaves.
    access.switch(Answer::Hang);
    let checked = access.seen().len();
    let sent = send(&app, request(Method::GET, &locks_url(), Some("sara"), None));
    while access.seen().len() == checked {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_refused(&app, &locks_url(), "sara").await;
    sent.abort();
    assert!(sent.await.unwrap_err().is_cancelled());
    // One that runs out of time.
    assert_eq!(list().await, StatusCode::SERVICE_UNAVAILABLE);
    access.switch(Answer::Usual);
    assert_eq!(list().await, StatusCode::OK);
}

#[tokio::test]
async fn a_change_that_panics_gives_its_place_back() {
    let pool = common::pool().await;
    let panicking = PgPoolOptions::new()
        .after_connect(|_, _| Box::pin(async { panic!("secret-panic-text") }))
        .connect_lazy_with((*pool.connect_options()).clone());
    let app = router(AppState {
        limits: CallerLimits {
            requests: PerCaller::new(1),
            ..CallerLimits::default()
        },
        ..state(panicking)
    });
    for _ in 0..3 {
        let outcome = lock(&app, "sara", json!({"paths": ["a"]})).await;
        assert_error(&outcome, StatusCode::SERVICE_UNAVAILABLE, "unavailable");
    }
}

/// The service's own limits and pool size: whoever leaves early still counts
/// while the database works for them, so the pool never runs out for others.
#[tokio::test]
async fn abandoned_reads_leave_connections_for_others() {
    let pool = common::pool().await;
    let serving = request_pool_options()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let state = state(serving);
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    let status = |url: &str, token: &str| {
        let sent = app
            .clone()
            .oneshot(request(Method::GET, url, Some(token), None));
        tokio::spawn(async move { sent.await.unwrap().status() })
    };
    for (table, url) in [
        ("locks", locks_url()),
        ("repositories", format!("/v1/repos/{REPO}/events")),
    ] {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut hold = pool.begin().await.unwrap();
        let lock = format!("lock table {table} in access exclusive mode");
        sqlx::query(AssertSqlSafe(lock))
            .execute(&mut *hold)
            .await
            .unwrap();
        for _ in 0..12 {
            let before = count(&pool, LOCK_WAITERS).await;
            let sent = status(&url, "sara");
            while !sent.is_finished() && count(&pool, LOCK_WAITERS).await == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            sent.abort();
        }
        assert_eq!(count(&pool, LOCK_WAITERS).await, 8, "{table}");
        assert_refused(&app, &url, "sara").await;
        let other = status(&url, "omar");
        while count(&pool, LOCK_WAITERS).await < 9 {
            assert!(Instant::now() < deadline, "Omar got no connection");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        hold.rollback().await.unwrap();
        assert_eq!(other.await.unwrap(), StatusCode::OK);
        while status(&url, "sara").await.unwrap() != StatusCode::OK {
            assert!(Instant::now() < deadline, "the places are not given back");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

/// An answer takes memory until its last byte is sent.
#[tokio::test]
async fn an_answer_counts_until_it_is_sent() {
    let (app, _pool, _) = limited(1, 1).await;
    lock(&app, "sara", json!({"paths": ["a"]})).await;
    let list = async || {
        let list = request(Method::GET, &locks_url(), Some("omar"), None);
        app.clone().oneshot(list).await.unwrap()
    };
    let unread = list().await;
    assert_eq!(unread.status(), StatusCode::OK);
    assert_refused(&app, &locks_url(), "omar").await;
    // Read from the body, as the connection does before it writes.
    let mut body = unread.into_body().into_data_stream();
    let piece = body.next().await.unwrap().unwrap();
    assert!(body.next().await.is_none());
    drop(body);
    assert_refused(&app, &locks_url(), "omar").await;
    drop(piece);
    assert_eq!(list().await.status(), StatusCode::OK);

    // A refusal can be as large: it lists every conflict.
    let conflict = json!({"paths": ["a"]});
    let conflict = request(Method::POST, &locks_url(), Some("omar"), Some(&conflict));
    let unread = app.clone().oneshot(conflict).await.unwrap();
    assert_eq!(unread.status(), StatusCode::CONFLICT);
    assert_refused(&app, &locks_url(), "omar").await;
    drop(unread);
    assert_eq!(list().await.status(), StatusCode::OK);
}

/// The service's own limit.
#[tokio::test]
async fn one_person_can_open_16_streams() {
    let (app, _pool) = app().await;
    let url = format!("/v1/repos/{REPO}/events");
    let mut open = Vec::new();
    for _ in 0..16 {
        let stream = request(Method::GET, &url, Some("sara"), None);
        let stream = app.clone().oneshot(stream).await.unwrap();
        assert_eq!(stream.status(), StatusCode::OK);
        open.push(stream);
    }
    assert_refused(&app, &url, "sara").await;
}

#[tokio::test]
async fn an_unverified_caller_counts_against_nobody() {
    let (app, _pool, _) = limited(0, 0).await;
    for (token, status) in [
        ("forged", StatusCode::UNAUTHORIZED),
        ("outage", StatusCode::SERVICE_UNAVAILABLE),
        ("sara", StatusCode::TOO_MANY_REQUESTS),
    ] {
        let answered = call(&app, Method::GET, &locks_url(), token, None).await;
        assert_eq!(answered.0, status, "{token}");
    }
}

#[tokio::test]
async fn open_streams_are_limited_per_person() {
    let (app, _pool, _) = limited(1, 2).await;
    let url = format!("/v1/repos/{REPO}/events");
    let open = async |token: &str| {
        let response = app
            .clone()
            .oneshot(request(Method::GET, &url, Some(token), None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response
    };
    let first = open("sara").await;
    let _second = open("sara").await;
    assert_refused(&app, &url, "sara").await;
    let _other = open("omar").await;
    // An open stream is not a running request.
    let listed = call(&app, Method::GET, &locks_url(), "sara", None).await;
    assert_eq!(listed.0, StatusCode::OK);
    drop(first);
    let _third = open("sara").await;
    assert_refused(&app, &url, "sara").await;
    // One that ends by itself, once its response is read to the end.
    let _ = to_bytes(open("omar").await.into_body(), 1).await;
    // One that is refused after it was counted.
    let unknown = format!("/v1/repos/{UNENROLLED}/events");
    for _ in 0..3 {
        let refused = call(&app, Method::GET, &unknown, "admin", None).await;
        assert_error(&refused, StatusCode::NOT_FOUND, "not_found");
    }
}

#[tokio::test]
async fn too_many_locks_is_409_lock_limit() {
    let pool = common::pool().await;
    let mut state = state(pool.clone());
    state.store = state.store.with_max_held(2);
    state.store.enroll(REPO, "game").await.unwrap();
    let app = router(state);
    let outcome = lock(&app, "sara", json!({"paths": ["a", "b", "c"]})).await;
    assert_error(&outcome, StatusCode::CONFLICT, "lock_limit");
    assert_eq!(held(&pool).await, 0);
}

/// Run by `the_panic_hook_keeps_the_text_off_stderr`, in a process of its own:
/// the hook is for the whole process.
#[tokio::test]
#[ignore = "helper process with the service's panic hook"]
async fn panic_with_the_hook() {
    let state = state(common::pool().await);
    hide_panic_text();
    let access = Arc::new(SwitchAccess::default());
    access.switch(Answer::Panic);
    let app = router(AppState { access, ..state });
    let (status, _) = call(&app, Method::GET, &locks_url(), "sara", None).await;
    // No assert: its message would go to the silenced hook.
    print!("status={status}\n{}", String::from_utf8_lossy(&LOG.take()));
}

#[test]
fn the_panic_hook_keeps_the_text_off_stderr() {
    let helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panic_with_the_hook", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&helper.stdout);
    let stderr = String::from_utf8_lossy(&helper.stderr);
    assert!(helper.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("status=503"), "{stdout}\n{stderr}");
    // The hook's line says where.
    assert!(stdout.contains("a panic location="), "{stdout}\n{stderr}");
    assert!(!stdout.contains("secret-panic-text"), "{stdout}");
    assert!(!stderr.contains("secret-panic-text"), "{stderr}");
}
