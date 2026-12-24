//! Serves HTTP/1.1 with limits on what a connection may cost: the parts that
//! `axum::serve` has no settings for.
//!
//! Nothing here looks at the peer's address. A proxy sits in front, so many
//! people share few of them.

use std::io::{self, IoSlice};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::{Service, service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::{Instant, Sleep, sleep};

/// Shortest time between two log lines about having no room.
const FULL_LOG_INTERVAL: Duration = Duration::from_secs(60);
/// Pause after the system refuses a connection, as when out of file handles.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

/// Largest request line and headers, roughly: hyper may read a little more in one
/// go. Railway's proxy lets 32 KB through.
const HEAD_BYTES: usize = 64 * 1024;

/// What a connection may cost.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// From the start of the connection, or the end of the last answer, until
    /// the headers of the next request are complete. So also the longest a
    /// connection may be idle. It does not run while a request is answered.
    pub head: Duration,
    /// Longest a write may wait for room. With nothing to write it does not run,
    /// so a quiet event stream is not cut. The system reports room only after the
    /// peer has read a good part of what is buffered, 130 KB when measured on
    /// Windows, so a peer that reads less than that in this time is cut too.
    pub stalled_write: Duration,
    /// Open connections. More wait to be accepted.
    pub connections: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // Longer than the 60 seconds for which Railway's proxy keeps an idle
            // connection: it must be the one to close, or it could send a
            // request on a connection that is just going away.
            head: Duration::from_secs(75),
            stalled_write: Duration::from_secs(30),
            // Under the 1,024 file handles a process often gets.
            connections: 512,
        }
    }
}

/// Serves until `shutdown` completes, then lets open connections finish what
/// they are answering. That has no limit of its own.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    limits: Limits,
    shutdown: impl Future<Output = ()>,
) {
    let slots = Arc::new(Semaphore::new(limits.connections as usize));
    let (stop, stopping) = watch::channel(false);
    let mut full_logged = None;
    let mut shutdown = pin!(shutdown);
    loop {
        let (stream, slot) = tokio::select! {
            biased;
            () = &mut shutdown => break,
            accepted = accept(&listener, &slots, &mut full_logged) => accepted,
        };
        let (app, stopping) = (app.clone(), stopping.clone());
        tokio::spawn(async move {
            // Freed when the connection ends, by a panic too.
            let _slot = slot;
            connection(stream, app, limits, stopping).await;
        });
    }
    drop(listener);
    stop.send_replace(true);
    // All of them are free once every connection has ended.
    let _ = slots.acquire_many(limits.connections).await;
}

/// The next connection, once there is room for it.
async fn accept(
    listener: &TcpListener,
    slots: &Arc<Semaphore>,
    full_logged: &mut Option<Instant>,
) -> (TcpStream, OwnedSemaphorePermit) {
    if slots.available_permits() == 0
        && full_logged.is_none_or(|logged| logged.elapsed() >= FULL_LOG_INTERVAL)
    {
        tracing::warn!("no room for more connections");
        *full_logged = Some(Instant::now());
    }
    let slot = slots
        .clone()
        .acquire_owned()
        .await
        .expect("the semaphore is never closed");
    loop {
        match listener.accept().await {
            Ok((stream, _)) => return (stream, slot),
            // That one connection failed, not the listener.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::ConnectionReset
                ) => {}
            Err(error) => {
                tracing::error!(cause = %error.kind(), "could not accept a connection");
                sleep(ACCEPT_PAUSE).await;
            }
        }
    }
}

async fn connection(
    stream: TcpStream,
    app: Router,
    limits: Limits,
    mut stopping: watch::Receiver<bool>,
) {
    let io = TokioIo::new(StallGuard::new(stream, limits.stalled_write));
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new())
        .header_read_timeout(limits.head)
        .max_buf_size(HEAD_BYTES);
    let app = TowerToHyperService::new(app);
    let asked = AtomicBool::new(false);
    let service = service_fn(|request: Request<Incoming>| {
        asked.store(true, Ordering::Relaxed);
        app.call(request)
    });
    let mut serving = pin!(http.serve_connection(io, service));
    let stop = async {
        let _ = stopping.wait_for(|stopping| *stopping).await;
    };
    // How a connection ended is the peer's business: errors are not logged.
    tokio::select! {
        _ = serving.as_mut() => return,
        () = stop => {}
    }
    // hyper would wait for the rest of a first request that has only begun. After
    // an answer it does not.
    if !asked.load(Ordering::Relaxed) {
        return;
    }
    serving.as_mut().graceful_shutdown();
    let _ = serving.await;
}

/// Fails a write that has waited too long for the peer to take anything.
struct StallGuard {
    stream: TcpStream,
    limit: Duration,
    /// Set while a write waits.
    deadline: Option<Pin<Box<Sleep>>>,
}

impl StallGuard {
    fn new(stream: TcpStream, limit: Duration) -> Self {
        Self {
            stream,
            limit,
            deadline: None,
        }
    }

    /// `written` is what the stream made of a write just now.
    fn judge(
        &mut self,
        cx: &mut Context<'_>,
        written: Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        if written.is_ready() {
            self.deadline = None;
            return written;
        }
        let limit = self.limit;
        let deadline = self.deadline.get_or_insert_with(|| Box::pin(sleep(limit)));
        ready!(deadline.as_mut().poll(cx));
        tracing::info!("closing a connection whose peer stopped reading");
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl AsyncRead for StallGuard {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buffer)
    }
}

impl AsyncWrite for StallGuard {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, bytes);
        self.judge(cx, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        slices: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, slices);
        self.judge(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    // Neither of these waits for the peer on a TCP stream.
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
