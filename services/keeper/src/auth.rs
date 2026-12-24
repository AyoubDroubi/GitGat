//! Who is calling: Entra access tokens, checked against the tenant's published
//! keys.
//!
//! Whatever is accepted here is treated as that person. The bearer token is
//! never logged, formatted or put in an error.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use jsonwebtoken::jwk::{AlgorithmParameters, JwkSet, KeyAlgorithm, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use tokio::time::Instant;
use uuid::Uuid;

/// The delegated permission a caller's token must carry.
pub(crate) const SCOPE: &str = "locks.readwrite";
/// Allowed clock difference with Entra, in seconds.
const LEEWAY_SECONDS: u64 = 60;
/// How long fetched keys are trusted.
const KEY_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
/// Shortest time between two refreshes caused by unknown key ids.
const UNKNOWN_KID_INTERVAL: Duration = Duration::from_secs(60);
/// Shortest time between a failed fetch and the next attempt.
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
/// Longest a key download may take, start to finish.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest key download accepted.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// The person a valid token belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The token's `oid`: this is the identity, `name` is only shown.
    pub oid: Uuid,
    pub name: String,
    pub expires_at: DateTime<Utc>,
}

/// Why a caller was not identified. Carries nothing from the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("the token is not valid")]
    Invalid,
    /// The token could not be checked: it may well be good.
    #[error("the token signing keys are unavailable")]
    KeysUnavailable,
}

#[async_trait]
pub trait TokenVerifier: Send + Sync {
    /// `bearer` is the token alone, without the `Bearer ` prefix.
    async fn verify(&self, bearer: &str) -> Result<Identity, AuthError>;
}

/// Where the tenant's signing keys come from.
#[async_trait]
pub trait KeySource: Send + Sync {
    async fn fetch(&self) -> Result<JwkSet, AuthError>;
}

/// The tenant's published keys, over HTTPS.
pub struct HttpKeySource {
    client: reqwest::Client,
    url: String,
}

impl HttpKeySource {
    /// Fails only if the HTTP client cannot be set up.
    pub fn new(tenant_id: Uuid) -> Result<Self, AuthError> {
        Self::build(
            format!("https://login.microsoftonline.com/{tenant_id}/discovery/v2.0/keys"),
            true,
        )
    }

    /// Only the tests pass `https_only: false`, to use a loopback server.
    fn build(url: String, https_only: bool) -> Result<Self, AuthError> {
        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        // Deprecated for lacking post-quantum key exchange. It is kept because
        // ring is what the database connection already uses.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| AuthError::KeysUnavailable)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .https_only(https_only)
            .timeout(FETCH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| AuthError::KeysUnavailable)?;
        Ok(Self { client, url })
    }

    async fn download(&self) -> Result<JwkSet, FetchFailure> {
        let mut response = self.client.get(&self.url).send().await?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(FetchFailure::Status(response.status().as_u16()));
        }
        // Read piece by piece: the length the server declares proves nothing.
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(FetchFailure::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        let published: PublishedKeys =
            serde_json::from_slice(&body).map_err(|_| FetchFailure::BadJson)?;
        Ok(JwkSet {
            keys: published
                .keys
                .into_iter()
                .filter_map(|key| serde_json::from_value(key).ok())
                .collect(),
        })
    }
}

/// Why a key download failed, in words safe to log.
#[derive(Debug, thiserror::Error)]
enum FetchFailure {
    #[error("timed out")]
    Timeout,
    #[error("request failed")]
    Request,
    #[error("status {0}")]
    Status(u16),
    #[error("too large")]
    TooLarge,
    #[error("bad JSON")]
    BadJson,
}

impl From<reqwest::Error> for FetchFailure {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Request
        }
    }
}

/// A key set whose entries are parsed one by one.
#[derive(Deserialize)]
struct PublishedKeys {
    keys: Vec<serde_json::Value>,
}

#[async_trait]
impl KeySource for HttpKeySource {
    async fn fetch(&self) -> Result<JwkSet, AuthError> {
        self.download().await.map_err(|cause| {
            tracing::warn!(%cause, "could not fetch the token signing keys");
            AuthError::KeysUnavailable
        })
    }
}

/// The claims read from a token. A missing or mistyped one rejects it.
#[derive(Deserialize)]
struct Claims {
    // Single strings, so that a list naming other parties too is refused.
    #[serde(rename = "aud")]
    _aud: String,
    #[serde(rename = "iss")]
    _iss: String,
    exp: i64,
    tid: Uuid,
    oid: Uuid,
    /// Space separated.
    scp: String,
    name: Option<String>,
    preferred_username: Option<String>,
}

/// Verifies access tokens issued by one Entra tenant for one audience.
pub struct EntraVerifier {
    tenant_id: Uuid,
    validation: Validation,
    cache: Arc<KeyCache>,
}

impl EntraVerifier {
    pub fn new(keys: Arc<dyn KeySource>, tenant_id: Uuid, audience: String) -> Self {
        let mut validation = Validation::new(Algorithm::RS256);
        validation.leeway = LEEWAY_SECONDS;
        validation.validate_nbf = true;
        validation.set_audience(&[audience]);
        validation.set_issuer(&[format!(
            "https://login.microsoftonline.com/{tenant_id}/v2.0"
        )]);
        validation.set_required_spec_claims(&["exp", "nbf", "aud", "iss"]);
        Self {
            tenant_id,
            validation,
            cache: Arc::new(KeyCache {
                source: keys,
                state: Mutex::default(),
                fetching: Arc::default(),
            }),
        }
    }
}

#[async_trait]
impl TokenVerifier for EntraVerifier {
    async fn verify(&self, bearer: &str) -> Result<Identity, AuthError> {
        // The header is not yet trusted. It is checked before any key lookup,
        // so that junk cannot cause a fetch.
        let header = jsonwebtoken::decode_header(bearer).map_err(|_| AuthError::Invalid)?;
        if header.alg != Algorithm::RS256 {
            return Err(AuthError::Invalid);
        }
        let kid = header.kid.ok_or(AuthError::Invalid)?;
        let key = self.cache.key(&kid).await?;

        let claims = jsonwebtoken::decode::<Claims>(bearer, &key, &self.validation)
            .map_err(|_| AuthError::Invalid)?
            .claims;
        if claims.tid != self.tenant_id || !claims.scp.split(' ').any(|scope| scope == SCOPE) {
            return Err(AuthError::Invalid);
        }
        Ok(Identity {
            oid: claims.oid,
            name: claims
                .name
                .or(claims.preferred_username)
                .unwrap_or_else(|| claims.oid.to_string()),
            expires_at: DateTime::from_timestamp(claims.exp, 0).ok_or(AuthError::Invalid)?,
        })
    }
}

/// The signing keys, by key id.
struct KeyCache {
    source: Arc<dyn KeySource>,
    /// Never held across an await, so cached keys are always readable.
    state: Mutex<CacheState>,
    /// Held while fetching: requests that need a fetch queue here and then see
    /// its outcome.
    fetching: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct CacheState {
    keys: HashMap<String, DecodingKey>,
    fetched_at: Option<Instant>,
    /// Set while the latest fetch is a failed one.
    failed_at: Option<Instant>,
    /// When an unknown key id last caused a successful refresh.
    unknown_kid_refreshed_at: Option<Instant>,
}

/// What can be done about a key id right now.
enum Lookup {
    Found(DecodingKey),
    Invalid,
    Unavailable,
    Fetch { for_unknown_kid: bool },
}

impl CacheState {
    fn is_fresh(&self) -> bool {
        self.fetched_at
            .is_some_and(|at| at.elapsed() < KEY_LIFETIME)
    }

    fn fresh_key(&self, kid: &str) -> Option<DecodingKey> {
        self.keys.get(kid).filter(|_| self.is_fresh()).cloned()
    }

    fn lookup(&self, kid: &str) -> Lookup {
        let within =
            |since: Option<Instant>, interval| since.is_some_and(|at| at.elapsed() < interval);
        if let Some(key) = self.fresh_key(kid) {
            Lookup::Found(key)
        } else if within(self.failed_at, RETRY_INTERVAL) {
            Lookup::Unavailable
        } else if !self.is_fresh() {
            Lookup::Fetch {
                for_unknown_kid: false,
            }
        } else if within(self.unknown_kid_refreshed_at, UNKNOWN_KID_INTERVAL) {
            Lookup::Invalid
        } else {
            Lookup::Fetch {
                for_unknown_kid: true,
            }
        }
    }
}

impl KeyCache {
    fn state(&self) -> MutexGuard<'_, CacheState> {
        // Every update leaves the state consistent, so a poisoned lock is usable.
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    async fn key(self: &Arc<Self>, kid: &str) -> Result<DecodingKey, AuthError> {
        if let Some(key) = self.state().fresh_key(kid) {
            return Ok(key);
        }
        let fetching = self.fetching.clone().lock_owned().await;
        // A fetch may have finished while this request waited.
        let lookup = self.state().lookup(kid);
        match lookup {
            Lookup::Found(key) => Ok(key),
            Lookup::Invalid => Err(AuthError::Invalid),
            Lookup::Unavailable => Err(AuthError::KeysUnavailable),
            Lookup::Fetch { for_unknown_kid } => {
                let cache = self.clone();
                // A task of its own: a caller that goes away must not cancel a
                // fetch others are waiting for, or evade the limits on it.
                tokio::spawn(async move {
                    let _fetching = fetching;
                    cache.refresh(for_unknown_kid).await
                })
                .await
                .map_err(|_| AuthError::KeysUnavailable)??;
                self.state().fresh_key(kid).ok_or(AuthError::Invalid)
            }
        }
    }

    async fn refresh(&self, for_unknown_kid: bool) -> Result<(), AuthError> {
        // A task of its own, so that a panic is a failed fetch like any other.
        let source = self.source.clone();
        let fetched = match tokio::spawn(async move { source.fetch().await }).await {
            Ok(fetched) => fetched.map(signing_keys),
            Err(_) => {
                tracing::error!("the token signing key fetch stopped unexpectedly");
                Err(AuthError::KeysUnavailable)
            }
        };
        let now = Instant::now();
        let mut state = self.state();
        match fetched {
            // A set nobody could be verified with is a fault on the way, not a
            // reason to start refusing tokens as invalid.
            Ok(keys) if !keys.is_empty() => {
                state.keys = keys;
                state.fetched_at = Some(now);
                state.failed_at = None;
                if for_unknown_kid {
                    state.unknown_kid_refreshed_at = Some(now);
                }
                Ok(())
            }
            fetched => {
                if fetched.is_ok() {
                    tracing::warn!("the token signing key set holds no usable key");
                }
                state.failed_at = Some(now);
                Err(AuthError::KeysUnavailable)
            }
        }
    }
}

/// The RSA signing keys of a set. Entries that cannot be used are skipped.
fn signing_keys(set: JwkSet) -> HashMap<String, DecodingKey> {
    set.keys
        .iter()
        .filter(|jwk| {
            matches!(
                jwk.common.public_key_use,
                None | Some(PublicKeyUse::Signature)
            ) && matches!(jwk.common.key_algorithm, None | Some(KeyAlgorithm::RS256))
                && matches!(jwk.algorithm, AlgorithmParameters::RSA(_))
        })
        .filter_map(|jwk| {
            let kid = jwk.common.key_id.clone()?;
            Some((kid, DecodingKey::from_jwk(jwk).ok()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    const TENANT: &str = "6f9619ff-8b86-4d01-b42d-00cf4fc964ff";
    const KEYS: &str = r#"{"keys":[{"kty":"RSA","use":"sig","kid":"a","n":"AQAB","e":"AQAB"}]}"#;

    /// A loopback server that answers every request with `response`, or never
    /// answers when it is empty. Returns its URL and a count of requests.
    async fn serve(response: String) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/keys", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        tokio::spawn(async move {
            let mut silent = Vec::new();
            loop {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = connection.read(&mut request).await.unwrap();
                counter.fetch_add(1, Ordering::SeqCst);
                if response.is_empty() {
                    silent.push(connection);
                    continue;
                }
                // The client may hang up before reading it all.
                let _ = connection.write_all(response.as_bytes()).await;
                let _ = connection.shutdown().await;
            }
        });
        (url, requests)
    }

    fn response(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    async fn fetch_from(response: String) -> Result<JwkSet, AuthError> {
        let (url, _) = serve(response).await;
        HttpKeySource::build(url, false).unwrap().fetch().await
    }

    fn kids(set: &JwkSet) -> Vec<&str> {
        set.keys
            .iter()
            .filter_map(|jwk| jwk.common.key_id.as_deref())
            .collect()
    }

    #[test]
    fn reads_the_tenant_keys_from_microsoft_over_https() {
        let source = HttpKeySource::new(TENANT.parse().unwrap()).unwrap();
        assert_eq!(
            source.url,
            format!("https://login.microsoftonline.com/{TENANT}/discovery/v2.0/keys")
        );
    }

    /// Proves the TLS setup and the parsing against what Microsoft publishes.
    /// The `common` keys are public and the request names nobody.
    #[tokio::test]
    #[ignore = "reaches Microsoft over the network"]
    async fn reads_microsofts_published_keys() {
        let url = "https://login.microsoftonline.com/common/discovery/v2.0/keys";
        let source = HttpKeySource::build(url.into(), true).unwrap();
        let set = source.fetch().await.unwrap();
        let published = set.keys.len();
        let usable = signing_keys(set).len();
        println!("{published} keys published, {usable} usable");
        assert!(usable > 0);
    }

    #[tokio::test]
    async fn returns_the_published_keys() {
        let set = fetch_from(response("200 OK", "", KEYS)).await.unwrap();
        assert_eq!(kids(&set), ["a"]);
    }

    #[tokio::test]
    async fn skips_entries_it_cannot_parse() {
        let body = r#"{"keys":[
            "junk",
            {"kty":"RSA","use":"sig","kid":"a","n":"AQAB","e":"AQAB"},
            {"kty":"RSA","kid":7,"n":"AQAB","e":"AQAB"}
        ]}"#;
        let set = fetch_from(response("200 OK", "", body)).await.unwrap();
        assert_eq!(kids(&set), ["a"]);
    }

    #[tokio::test]
    async fn anything_but_a_200_with_a_key_set_is_unavailable() {
        let too_big = format!("{KEYS}{}", " ".repeat(MAX_RESPONSE_BYTES));
        for (case, response) in [
            ("201", response("201 Created", "", KEYS)),
            ("404", response("404 Not Found", "", KEYS)),
            ("500", response("500 Internal Server Error", "", KEYS)),
            ("not JSON", response("200 OK", "", "<html>")),
            ("no keys member", response("200 OK", "", "{}")),
            ("over 1 MiB", response("200 OK", "", &too_big)),
            (
                "over 1 MiB without a length",
                format!("HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n{too_big}"),
            ),
        ] {
            assert_eq!(
                fetch_from(response).await,
                Err(AuthError::KeysUnavailable),
                "{case}"
            );
        }
    }

    #[tokio::test]
    async fn names_why_a_download_failed() {
        let too_big = " ".repeat(MAX_RESPONSE_BYTES + 1);
        for (response, expected) in [
            (response("404 Not Found", "", KEYS), "status 404"),
            (response("200 OK", "", &too_big), "too large"),
            (response("200 OK", "", "<html>"), "bad JSON"),
            (String::from("nonsense\r\n\r\n"), "request failed"),
        ] {
            let (url, _) = serve(response).await;
            let source = HttpKeySource::build(url, false).unwrap();
            let failure = source.download().await.err().unwrap();
            assert_eq!(failure.to_string(), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn names_a_timeout() {
        let (url, _) = serve(String::new()).await;
        let source = HttpKeySource::build(url, false).unwrap();
        let failure = source.download().await.err().unwrap();
        assert_eq!(failure.to_string(), "timed out");
    }

    #[tokio::test]
    async fn accepts_exactly_1_mib() {
        let body = format!("{KEYS}{}", " ".repeat(MAX_RESPONSE_BYTES - KEYS.len()));
        assert!(fetch_from(response("200 OK", "", &body)).await.is_ok());
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let (target, followed) = serve(response("200 OK", "", KEYS)).await;
        let location = format!("location: {target}\r\n");
        let fetched = fetch_from(response("302 Found", &location, "")).await;
        assert_eq!(fetched, Err(AuthError::KeysUnavailable));
        assert_eq!(followed.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn refuses_plain_http_outside_tests() {
        let (url, requests) = serve(response("200 OK", "", KEYS)).await;
        let fetched = HttpKeySource::build(url, true).unwrap().fetch().await;
        assert_eq!(fetched, Err(AuthError::KeysUnavailable));
        assert_eq!(requests.load(Ordering::SeqCst), 0);
    }

    // The clock is paused, so it jumps to the next timer once all is idle.
    #[tokio::test(start_paused = true)]
    async fn gives_up_after_10_seconds() {
        let started = Instant::now();
        assert_eq!(
            fetch_from(String::new()).await,
            Err(AuthError::KeysUnavailable)
        );
        assert_eq!(started.elapsed().as_secs(), 10);
    }
}
