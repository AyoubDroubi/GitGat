//! Token validation against keys generated for this run. No database, and no
//! calls to Microsoft.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use barrage_keeper::auth::{AuthError, EntraVerifier, Identity, KeySource, TokenVerifier};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use getrandom::SysRng;
use jsonwebtoken::jwk::{Jwk, JwkSet, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rsa::PrivateKey;
use rsa::pkcs1::EncodeRsaPrivateKey;
use rsa::pkcs8::{EncodePublicKey, LineEnding};
use serde_json::{Value, json};
use tokio::time::advance;
use uuid::Uuid;

const TENANT: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
const OID: &str = "a1b2c3d4-e5f6-4a5b-8c9d-0e1f2a3b4c5d";
const AUDIENCE: &str = "api://keeper";

struct TestKey {
    signing: EncodingKey,
    public_pem: String,
}

impl TestKey {
    fn generate() -> Self {
        let private = PrivateKey::new(&mut SysRng, 2048).unwrap();
        let der = private.to_pkcs1_der().unwrap();
        Self {
            signing: EncodingKey::from_rsa_der(der.as_bytes()),
            public_pem: private
                .to_public_key()
                .to_public_key_pem(LineEnding::LF)
                .unwrap(),
        }
    }

    fn jwk(&self, kid: &str) -> Jwk {
        let mut jwk = Jwk::from_encoding_key(&self.signing, Algorithm::RS256).unwrap();
        jwk.common.key_id = Some(kid.into());
        jwk.common.public_key_use = Some(PublicKeyUse::Signature);
        jwk
    }

    fn sign(&self, kid: &str, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some(kid.into());
        jsonwebtoken::encode(&header, claims, &self.signing).unwrap()
    }
}

/// The tenant's key. Generation is slow in debug builds: once per binary.
fn key() -> &'static TestKey {
    static KEY: OnceLock<TestKey> = OnceLock::new();
    KEY.get_or_init(TestKey::generate)
}

/// A key the tenant has not published under "first".
fn other_key() -> &'static TestKey {
    static KEY: OnceLock<TestKey> = OnceLock::new();
    KEY.get_or_init(TestKey::generate)
}

struct FakeKeys {
    fetches: AtomicUsize,
    answer: Mutex<Result<JwkSet, AuthError>>,
    /// Held by a test to keep a fetch from finishing.
    hold: tokio::sync::Mutex<()>,
}

impl FakeKeys {
    fn new(answer: Result<JwkSet, AuthError>) -> Arc<Self> {
        Arc::new(Self {
            fetches: AtomicUsize::new(0),
            answer: Mutex::new(answer),
            hold: tokio::sync::Mutex::new(()),
        })
    }

    fn publishing(keys: Vec<Jwk>) -> Arc<Self> {
        Self::new(Ok(JwkSet { keys }))
    }

    fn set(&self, answer: Result<JwkSet, AuthError>) {
        *self.answer.lock().unwrap() = answer;
    }

    fn publish(&self, keys: Vec<Jwk>) {
        self.set(Ok(JwkSet { keys }));
    }

    fn fetches(&self) -> usize {
        self.fetches.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl KeySource for FakeKeys {
    async fn fetch(&self) -> Result<JwkSet, AuthError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let _released = self.hold.lock().await;
        self.answer.lock().unwrap().clone()
    }
}

fn source() -> Arc<FakeKeys> {
    FakeKeys::publishing(vec![key().jwk("first")])
}

fn verifier(keys: &Arc<FakeKeys>) -> Arc<EntraVerifier> {
    Arc::new(EntraVerifier::new(
        keys.clone(),
        TENANT.parse().unwrap(),
        AUDIENCE.into(),
    ))
}

fn seconds_from_now(seconds: i64) -> i64 {
    Utc::now().timestamp() + seconds
}

fn claims() -> Value {
    json!({
        "aud": AUDIENCE,
        "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
        "tid": TENANT,
        "oid": OID,
        "scp": "locks.readwrite",
        "name": "Sara Haddad",
        "preferred_username": "sara@contoso.example",
        "nbf": seconds_from_now(-60),
        "exp": seconds_from_now(3600),
    })
}

/// The valid claims with one of them replaced.
fn with(claim: &str, value: Value) -> Value {
    let mut claims = claims();
    claims[claim] = value;
    claims
}

fn without(claim: &str) -> Value {
    let mut claims = claims();
    assert!(claims.as_object_mut().unwrap().remove(claim).is_some());
    claims
}

fn token() -> String {
    key().sign("first", &claims())
}

async fn verify(verifier: &EntraVerifier, token: &str) -> Result<Identity, AuthError> {
    verifier.verify(token).await
}

async fn outcome(verifier: &EntraVerifier, token: &str) -> Option<AuthError> {
    verify(verifier, token).await.err()
}

/// A token nobody signed, under a header of the test's choosing.
fn unsigned(header: Value, claims: &Value) -> String {
    let encode = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    format!("{}.{}.", encode(&header), encode(claims))
}

#[tokio::test]
async fn valid_token_gives_oid_and_name() {
    let claims = claims();
    let identity = verify(&verifier(&source()), &key().sign("first", &claims))
        .await
        .unwrap();
    assert_eq!(identity.oid, OID.parse::<Uuid>().unwrap());
    assert_eq!(identity.name, "Sara Haddad");
    assert_eq!(
        identity.expires_at,
        DateTime::from_timestamp(claims["exp"].as_i64().unwrap(), 0).unwrap()
    );
}

#[tokio::test]
async fn name_falls_back_to_the_username_then_the_oid() {
    let verifier = verifier(&source());
    let mut claims = without("name");
    let identity = verify(&verifier, &key().sign("first", &claims)).await;
    assert_eq!(identity.unwrap().name, "sara@contoso.example");

    claims.as_object_mut().unwrap().remove("preferred_username");
    let identity = verify(&verifier, &key().sign("first", &claims)).await;
    assert_eq!(identity.unwrap().name, OID);
}

#[tokio::test]
async fn accepts() {
    let verifier = verifier(&source());
    for (case, claims) in [
        ("unmodified", claims()),
        (
            "several scopes",
            with("scp", json!("user.read locks.readwrite")),
        ),
        ("upper case tid", with("tid", json!(TENANT.to_uppercase()))),
        ("upper case oid", with("oid", json!(OID.to_uppercase()))),
        (
            "expired within the leeway",
            with("exp", json!(seconds_from_now(-30))),
        ),
        (
            "not yet valid within the leeway",
            with("nbf", json!(seconds_from_now(30))),
        ),
    ] {
        let identity = verify(&verifier, &key().sign("first", &claims)).await;
        assert_eq!(
            identity.map(|identity| identity.oid),
            Ok(OID.parse().unwrap()),
            "{case}"
        );
    }
}

#[tokio::test]
async fn rejects() {
    let signed = |claims: Value| key().sign("first", &claims);
    let hs256 = {
        let mut header = Header::new(Algorithm::HS256);
        header.kid = Some("first".into());
        let secret = EncodingKey::from_secret(key().public_pem.as_bytes()).unwrap();
        jsonwebtoken::encode(&header, &claims(), &secret).unwrap()
    };
    // The tenant's real key, under algorithms that are not accepted.
    let with_alg = |alg| {
        let mut header = Header::new(alg);
        header.kid = Some("first".into());
        jsonwebtoken::encode(&header, &claims(), &key().signing).unwrap()
    };
    let cases = [
        ("RS384", with_alg(Algorithm::RS384)),
        ("PS256", with_alg(Algorithm::PS256)),
        ("wrong audience", signed(with("aud", json!("api://other")))),
        (
            "audience among others",
            signed(with("aud", json!([AUDIENCE, "api://other"]))),
        ),
        (
            "wrong issuer",
            signed(with(
                "iss",
                json!(format!("https://sts.windows.net/{TENANT}/")),
            )),
        ),
        ("wrong tid", signed(with("tid", json!(Uuid::from_u128(1))))),
        (
            "expired by 5 minutes",
            signed(with("exp", json!(seconds_from_now(-300)))),
        ),
        (
            "nbf 5 minutes ahead",
            signed(with("nbf", json!(seconds_from_now(300)))),
        ),
        (
            "signed by another key",
            other_key().sign("first", &claims()),
        ),
        (
            "alg none",
            unsigned(json!({"alg": "none", "kid": "first"}), &claims()),
        ),
        ("HS256 signed with the public key", hs256),
        ("missing exp", signed(without("exp"))),
        ("missing nbf", signed(without("nbf"))),
        ("missing aud", signed(without("aud"))),
        ("missing iss", signed(without("iss"))),
        ("missing tid", signed(without("tid"))),
        ("missing oid", signed(without("oid"))),
        ("oid not a UUID", signed(with("oid", json!("sara")))),
        ("missing scp", signed(without("scp"))),
        (
            "scp without locks.readwrite",
            signed(with("scp", json!("locks.read user.read"))),
        ),
        (
            "scp that only contains the word",
            signed(with("scp", json!("locks.readwrite.all xlocks.readwrite"))),
        ),
        ("not a token", "not-a-token".into()),
        ("empty", String::new()),
    ];
    // Every row is this token with one thing wrong.
    assert!(verify(&verifier(&source()), &token()).await.is_ok());
    for (case, token) in cases {
        let outcome = outcome(&verifier(&source()), &token).await;
        assert_eq!(outcome, Some(AuthError::Invalid), "{case}");
    }
}

#[tokio::test]
async fn bad_headers_cause_no_fetch() {
    let keys = source();
    let verifier = verifier(&keys);
    let mut hs256 = Header::new(Algorithm::HS256);
    hs256.kid = Some("first".into());
    let secret = EncodingKey::from_secret(b"test").unwrap();
    let without_kid =
        jsonwebtoken::encode(&Header::new(Algorithm::RS256), &claims(), &key().signing).unwrap();
    for token in [
        unsigned(json!({"alg": "none", "kid": "first"}), &claims()),
        jsonwebtoken::encode(&hs256, &claims(), &secret).unwrap(),
        without_kid,
        "not-a-token".into(),
    ] {
        assert_eq!(outcome(&verifier, &token).await, Some(AuthError::Invalid));
    }
    assert_eq!(keys.fetches(), 0);
}

#[tokio::test]
async fn only_rsa_signing_keys_are_used() {
    let mut encryption = key().jwk("encryption");
    encryption.common.public_key_use = Some(PublicKeyUse::Encryption);
    let mut unmarked = key().jwk("unmarked");
    unmarked.common.public_key_use = None;
    let symmetric =
        serde_json::from_value(json!({"kty": "oct", "kid": "symmetric", "k": "dGVzdA"})).unwrap();
    let broken = serde_json::from_value(
        json!({"kty": "RSA", "kid": "broken", "n": "not base64!", "e": "AQAB"}),
    )
    .unwrap();
    let verifier = verifier(&FakeKeys::publishing(vec![
        encryption, symmetric, broken, unmarked,
    ]));

    assert!(
        verify(&verifier, &key().sign("unmarked", &claims()))
            .await
            .is_ok()
    );
    for kid in ["encryption", "symmetric", "broken"] {
        let outcome = outcome(&verifier, &key().sign(kid, &claims())).await;
        assert_eq!(outcome, Some(AuthError::Invalid), "{kid}");
    }
}

#[tokio::test]
async fn a_key_declared_for_another_algorithm_is_skipped() {
    let mut declared = key().jwk("rs384");
    declared.common.key_algorithm = Some(KeyAlgorithm::RS384);
    let mut undeclared = key().jwk("undeclared");
    undeclared.common.key_algorithm = None;
    let verifier = verifier(&FakeKeys::publishing(vec![declared, undeclared]));

    let accepted = key().sign("undeclared", &claims());
    assert!(verify(&verifier, &accepted).await.is_ok());
    let refused = key().sign("rs384", &claims());
    assert_eq!(outcome(&verifier, &refused).await, Some(AuthError::Invalid));
}

#[tokio::test]
async fn reads_a_key_as_entra_publishes_it() {
    let public = serde_json::to_value(key().jwk("first")).unwrap();
    let set: JwkSet = serde_json::from_value(json!({"keys": [{
        "kty": "RSA",
        "use": "sig",
        "kid": "first",
        "x5t": "first",
        "n": public["n"],
        "e": public["e"],
        "x5c": ["MIIDBTCCAe2gAwIBAgIQ"],
        "cloud_instance_name": "microsoftonline.com",
        "issuer": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
    }]}))
    .unwrap();
    let verifier = verifier(&FakeKeys::new(Ok(set)));
    assert!(verify(&verifier, &token()).await.is_ok());
}

/// A source with a bug in it.
#[derive(Default)]
struct PanickingKeys {
    fetches: AtomicUsize,
}

#[async_trait]
impl KeySource for PanickingKeys {
    async fn fetch(&self) -> Result<JwkSet, AuthError> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        panic!("fetch failed badly");
    }
}

#[tokio::test(start_paused = true)]
async fn a_panicking_fetch_counts_as_a_failed_one() {
    let keys = Arc::new(PanickingKeys::default());
    let verifier = EntraVerifier::new(keys.clone(), TENANT.parse().unwrap(), AUDIENCE.into());
    for _ in 0..3 {
        assert_eq!(
            outcome(&verifier, &token()).await,
            Some(AuthError::KeysUnavailable)
        );
    }
    assert_eq!(keys.fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn unknown_key_id_refreshes_once() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();
    assert_eq!(keys.fetches(), 1);

    keys.publish(vec![other_key().jwk("second")]);
    let rotated = other_key().sign("second", &claims());
    verify(&verifier, &rotated).await.unwrap();
    verify(&verifier, &rotated).await.unwrap();
    assert_eq!(keys.fetches(), 2);
}

#[tokio::test(start_paused = true)]
async fn unknown_key_ids_cannot_flood_fetches() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();

    for i in 0..100 {
        let token = key().sign(&format!("random-{i}"), &claims());
        assert_eq!(outcome(&verifier, &token).await, Some(AuthError::Invalid));
        advance(Duration::from_millis(500)).await;
    }
    assert_eq!(keys.fetches(), 2);

    advance(Duration::from_secs(11)).await;
    let token = key().sign("late", &claims());
    assert_eq!(outcome(&verifier, &token).await, Some(AuthError::Invalid));
    assert_eq!(keys.fetches(), 3);
}

#[tokio::test(start_paused = true)]
async fn keys_unavailable_is_not_invalid() {
    let keys = FakeKeys::new(Err(AuthError::KeysUnavailable));
    let verifier = verifier(&keys);
    assert_eq!(
        outcome(&verifier, &token()).await,
        Some(AuthError::KeysUnavailable)
    );
}

#[tokio::test(start_paused = true)]
async fn a_failed_fetch_is_retried_after_5_seconds() {
    let keys = FakeKeys::new(Err(AuthError::KeysUnavailable));
    let verifier = verifier(&keys);
    for _ in 0..3 {
        assert_eq!(
            outcome(&verifier, &token()).await,
            Some(AuthError::KeysUnavailable)
        );
    }
    assert_eq!(keys.fetches(), 1);

    keys.publish(vec![key().jwk("first")]);
    advance(Duration::from_millis(4_900)).await;
    assert_eq!(
        outcome(&verifier, &token()).await,
        Some(AuthError::KeysUnavailable)
    );
    assert_eq!(keys.fetches(), 1);

    advance(Duration::from_millis(200)).await;
    assert!(verify(&verifier, &token()).await.is_ok());
    assert_eq!(keys.fetches(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_set_without_usable_keys_counts_as_a_failed_fetch() {
    let keys = FakeKeys::publishing(Vec::new());
    let verifier = verifier(&keys);
    assert_eq!(
        outcome(&verifier, &token()).await,
        Some(AuthError::KeysUnavailable)
    );
}

#[tokio::test(start_paused = true)]
async fn keys_expire_after_24_hours() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();

    advance(Duration::from_secs(24 * 60 * 60 - 1)).await;
    keys.set(Err(AuthError::KeysUnavailable));
    verify(&verifier, &token()).await.unwrap();
    assert_eq!(keys.fetches(), 1);

    advance(Duration::from_secs(1)).await;
    assert_eq!(
        outcome(&verifier, &token()).await,
        Some(AuthError::KeysUnavailable)
    );
    assert_eq!(keys.fetches(), 2);

    keys.publish(vec![key().jwk("first")]);
    advance(Duration::from_secs(5)).await;
    verify(&verifier, &token()).await.unwrap();
    assert_eq!(keys.fetches(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_withdrawn_key_stops_working_when_the_cache_expires() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();

    keys.publish(vec![other_key().jwk("second")]);
    advance(Duration::from_secs(24 * 60 * 60)).await;
    assert_eq!(outcome(&verifier, &token()).await, Some(AuthError::Invalid));
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_for_an_unknown_key_id_is_unavailable() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();

    keys.set(Err(AuthError::KeysUnavailable));
    let rotated = other_key().sign("second", &claims());
    for _ in 0..3 {
        assert_eq!(
            outcome(&verifier, &rotated).await,
            Some(AuthError::KeysUnavailable)
        );
    }
    assert_eq!(keys.fetches(), 2);
    // The cached keys are still good.
    verify(&verifier, &token()).await.unwrap();

    keys.publish(vec![other_key().jwk("second")]);
    advance(Duration::from_secs(5)).await;
    verify(&verifier, &rotated).await.unwrap();
    assert_eq!(keys.fetches(), 3);
}

/// Lets spawned tasks run until they are all waiting.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

fn spawn_verify(
    verifier: &Arc<EntraVerifier>,
    token: String,
) -> tokio::task::JoinHandle<Result<Identity, AuthError>> {
    let verifier = verifier.clone();
    tokio::spawn(async move { verifier.verify(&token).await })
}

#[tokio::test]
async fn concurrent_requests_share_one_fetch() {
    let keys = source();
    let verifier = verifier(&keys);
    let held = keys.hold.lock().await;
    let requests: Vec<_> = (0..20).map(|_| spawn_verify(&verifier, token())).collect();
    settle().await;
    drop(held);
    for request in requests {
        assert!(request.await.unwrap().is_ok());
    }
    assert_eq!(keys.fetches(), 1);
}

#[tokio::test]
async fn a_slow_refresh_does_not_block_cached_keys() {
    let keys = source();
    let verifier = verifier(&keys);
    verify(&verifier, &token()).await.unwrap();

    keys.publish(vec![key().jwk("first"), other_key().jwk("second")]);
    let held = keys.hold.lock().await;
    let rotated = spawn_verify(&verifier, other_key().sign("second", &claims()));
    let also_rotated = spawn_verify(&verifier, other_key().sign("second", &claims()));
    settle().await;
    assert_eq!(keys.fetches(), 2);

    let cached = tokio::time::timeout(Duration::from_secs(5), verify(&verifier, &token())).await;
    assert!(cached.expect("blocked by the fetch").is_ok());

    drop(held);
    assert!(rotated.await.unwrap().is_ok());
    assert!(also_rotated.await.unwrap().is_ok());
    assert_eq!(keys.fetches(), 2);
}

#[tokio::test]
async fn a_cancelled_request_does_not_cancel_the_fetch() {
    let keys = source();
    let verifier = verifier(&keys);
    let held = keys.hold.lock().await;
    let abandoned = spawn_verify(&verifier, token());
    settle().await;
    abandoned.abort();
    settle().await;

    let next = spawn_verify(&verifier, token());
    settle().await;
    drop(held);
    assert!(next.await.unwrap().is_ok());
    assert_eq!(keys.fetches(), 1);
}
