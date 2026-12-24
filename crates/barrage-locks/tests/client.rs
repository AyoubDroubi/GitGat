//! What the client makes of answers that the real Keeper does not give on
//! demand. `services/keeper-contract` tests it against the real one.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use barrage_core::path::RepoPath;
use barrage_locks::{KeeperAddress, KeeperClient, LockError, Token, TokenSource};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const SECRET: &str = "distinctive.token.text";
const EMPTY: &str = r#"{"locks":[]}"#;

/// Hands out `SECRET`, and `renewed` in place of a refused one.
struct Tokens;

#[async_trait]
impl TokenSource for Tokens {
    async fn token(&self, refused: Option<&Token>) -> Result<Token, LockError> {
        Ok(Token::new(match refused {
            None => SECRET.into(),
            Some(_) => "renewed".into(),
        }))
    }

    fn me(&self) -> Option<Uuid> {
        None
    }
}

type Seen = Arc<Mutex<Vec<String>>>;

/// Gives each connection the next answer, and keeps the requests.
async fn stub(answers: Vec<String>) -> (KeeperClient, Seen, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Seen::default();
    let requests = seen.clone();
    tokio::spawn(async move {
        for answer in answers {
            let (mut connection, _) = listener.accept().await.unwrap();
            let request = read_request(&mut connection).await;
            requests.lock().unwrap().push(request);
            connection.write_all(answer.as_bytes()).await.unwrap();
            connection.shutdown().await.unwrap();
        }
    });
    let address = KeeperAddress::parse(&url).unwrap();
    let client = KeeperClient::new(address, Arc::new(Tokens)).unwrap();
    (client, seen, url)
}

async fn read_request(connection: &mut tokio::net::TcpStream) -> String {
    let mut bytes = Vec::new();
    loop {
        let mut part = [0; 4096];
        let read = connection.read(&mut part).await.unwrap();
        bytes.extend_from_slice(&part[..read]);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
                .unwrap_or(0);
            if body.len() >= length {
                return text;
            }
        }
        assert_ne!(read, 0, "the request ended early: {text}");
    }
}

fn answer(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{headers}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn hero() -> Vec<RepoPath> {
    vec![RepoPath::parse("Content/Hero.uasset").unwrap()]
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let (_other, other_seen, other_url) = stub(vec![answer("200 OK", "", EMPTY)]).await;
    let location = format!("Location: {other_url}/\r\n");
    let (client, _, _) = stub(vec![
        answer("302 Found", &location, ""),
        answer("307 Temporary Redirect", &location, ""),
    ])
    .await;

    let listed = client.list(Uuid::nil()).await;
    assert!(matches!(listed, Err(LockError::Refused(_))), "{listed:?}");
    let locked = client.lock(Uuid::nil(), &hero(), None).await;
    assert!(matches!(locked, Err(LockError::Refused(_))), "{locked:?}");
    assert!(other_seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_refused_token_is_replaced_once() {
    let refusal = r#"{"error":{"code":"unauthenticated","message":""}}"#;
    let refused = answer("401 Unauthorized", "", refusal);
    let (client, seen, _) = stub(vec![refused.clone(), answer("200 OK", "", EMPTY)]).await;
    assert!(client.list(Uuid::nil()).await.unwrap().is_empty());
    let requests = seen.lock().unwrap().clone();
    assert!(requests[0].contains(SECRET));
    assert!(requests[1].contains("Bearer renewed"));

    let (client, _, _) = stub(vec![refused.clone(), refused]).await;
    let listed = client.list(Uuid::nil()).await;
    assert!(matches!(listed, Err(LockError::SignInNeeded)), "{listed:?}");
}

#[tokio::test]
async fn a_busy_service_is_asked_again_after_its_pause() {
    let busy = answer(
        "429 Too Many Requests",
        "Retry-After: 1\r\n",
        r#"{"error":{"code":"too_many_requests","message":""}}"#,
    );
    let (client, _, _) = stub(vec![busy.clone(), answer("200 OK", "", EMPTY)]).await;
    let started = Instant::now();
    assert!(client.list(Uuid::nil()).await.unwrap().is_empty());
    assert!(started.elapsed() >= Duration::from_secs(1));

    let (client, _, _) = stub(vec![busy.clone(), busy]).await;
    let listed = client.list(Uuid::nil()).await;
    assert!(matches!(listed, Err(LockError::TooMany)), "{listed:?}");
}

#[tokio::test]
async fn an_unreadable_yes_to_a_change_is_unknown() {
    for body in ["", "<html>", r#"{"locks":[{"id":1}]}"#] {
        let yes = answer("200 OK", "", body);
        let (client, _, _) = stub(vec![yes.clone(), yes]).await;
        let locked = client.lock(Uuid::nil(), &hero(), None).await;
        assert!(
            matches!(locked, Err(LockError::OutcomeUnknown)),
            "{locked:?}"
        );
        let listed = client.list(Uuid::nil()).await;
        assert!(matches!(listed, Err(LockError::Refused(_))), "{listed:?}");
    }
}

#[tokio::test]
async fn a_gateway_error_on_a_change_is_unknown() {
    for status in [
        "502 Bad Gateway",
        "503 Service Unavailable",
        "504 Gateway Timeout",
    ] {
        let failed = answer(status, "", "");
        let (client, _, _) = stub(vec![failed.clone(), failed]).await;
        let locked = client.lock(Uuid::nil(), &hero(), None).await;
        assert!(
            matches!(locked, Err(LockError::OutcomeUnknown)),
            "{status}: {locked:?}"
        );
        let listed = client.list(Uuid::nil()).await;
        assert!(matches!(listed, Err(LockError::Offline)), "{listed:?}");
    }
}

#[tokio::test]
async fn nobody_listening_means_nothing_was_changed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let address = KeeperAddress::parse(&url).unwrap();
    let client = KeeperClient::new(address, Arc::new(Tokens)).unwrap();
    let locked = client.lock(Uuid::nil(), &hero(), None).await;
    assert!(matches!(locked, Err(LockError::Offline)), "{locked:?}");
}

#[tokio::test]
async fn a_batch_over_the_limit_is_refused_unsent() {
    let (client, seen, _) = stub(vec![answer("200 OK", "", EMPTY)]).await;
    let paths: Vec<_> = (0..5_001)
        .map(|number| RepoPath::parse(&format!("Content/{number}.uasset")).unwrap())
        .collect();
    let locked = client.lock(Uuid::nil(), &paths, None).await;
    assert!(matches!(locked, Err(LockError::Limit)), "{locked:?}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn info_sends_no_token_and_knows_the_service() {
    let keeper = r#"{"service":"barrage-keeper","api_version":1,
        "tenant_id":"00000000-0000-0000-0000-000000000000","audience":"a","scope":"s"}"#;
    let (client, seen, _) = stub(vec![
        answer("200 OK", "", keeper),
        answer("200 OK", "", &keeper.replace("barrage-keeper", "other")),
        answer(
            "200 OK",
            "",
            &keeper.replace("\"api_version\":1", "\"api_version\":2"),
        ),
    ])
    .await;
    assert_eq!(client.info().await.unwrap().audience, "a");
    assert!(
        !seen.lock().unwrap()[0]
            .to_lowercase()
            .contains("authorization")
    );
    for _ in 0..2 {
        let info = client.info().await;
        assert!(matches!(info, Err(LockError::Refused(_))), "{info:?}");
    }
}

#[tokio::test]
async fn no_token_in_text() {
    let echo = format!(r#"{{"error":{{"code":"{SECRET}","message":"{SECRET}"}}}}"#);
    let (client, _, _) = stub(vec![answer("400 Bad Request", "", &echo)]).await;
    let error = client.list(Uuid::nil()).await.unwrap_err();
    let text = format!("{error:?} {error} {:?}", Token::new(SECRET.into()));
    assert!(!text.contains(SECRET), "{text}");
}
