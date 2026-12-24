//! How much one person may have going at once. A person is the `oid` of a
//! verified token, never an address: many people share the proxy's.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, ready};

use axum::body::{Body, Bytes, HttpBody};
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use hyper::body::{Frame, SizeHint};
use uuid::Uuid;

/// Fewer than the database connections that serve requests, so that one person
/// cannot take them all.
const REQUESTS: usize = 8;
/// One per open repository and machine, with room for streams that broke and are
/// not yet noticed.
const STREAMS: usize = 16;

/// The limits of the service, shared by its clones.
#[derive(Clone)]
pub struct CallerLimits {
    /// Requests from the check of their token until their answer is sent, and
    /// what the database still does for them once they are gone.
    pub requests: PerCaller,
    /// Open event streams.
    pub streams: PerCaller,
}

impl Default for CallerLimits {
    fn default() -> Self {
        Self {
            requests: PerCaller::new(REQUESTS),
            streams: PerCaller::new(STREAMS),
        }
    }
}

/// Counts what each person has, up to a limit. Clones share the counts.
#[derive(Clone)]
pub struct PerCaller {
    most: usize,
    /// Only people who have something: it does not grow with everyone seen.
    held: Arc<Mutex<HashMap<Uuid, usize>>>,
}

impl PerCaller {
    pub fn new(most: usize) -> Self {
        Self {
            most,
            held: Arc::default(),
        }
    }

    /// One more for `oid`, until the permit is dropped. `None` at the limit.
    pub(crate) fn take(&self, oid: Uuid) -> Option<Permit> {
        let mut held = self.held();
        let count = held.get(&oid).copied().unwrap_or(0);
        if count >= self.most {
            return None;
        }
        held.insert(oid, count + 1);
        Some(Permit {
            oid,
            limit: self.clone(),
        })
    }

    fn held(&self) -> MutexGuard<'_, HashMap<Uuid, usize>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Counts against its owner for as long as it exists.
pub(crate) struct Permit {
    oid: Uuid,
    limit: PerCaller,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut held = self.limit.held();
        match held.get_mut(&self.oid) {
            Some(count) if *count > 1 => *count -= 1,
            _ => {
                held.remove(&self.oid);
            }
        }
    }
}

/// Where the permit of a request is kept once its caller is known. Clones are one
/// place.
#[derive(Clone, Default)]
pub(crate) struct Place(Arc<OnceLock<Permit>>);

impl Place {
    /// Holds `permit` until the last clone is dropped.
    pub(crate) fn fill(&self, permit: Permit) {
        // Filled once: a request has one caller.
        let _ = self.0.set(permit);
    }
}

/// Gives a request its [`Place`], and keeps that until the answer is sent,
/// whatever the answer is.
pub(crate) async fn count_until_sent(mut request: Request, next: Next) -> Response {
    let place = Place::default();
    request.extensions_mut().insert(place.clone());
    let response = next.run(request).await;
    response.map(|body| Body::new(Counted { body, place }))
}

/// A body whose bytes hold a place. The connection takes them out of the body
/// before it writes them, so the body alone would let go too early.
struct Counted {
    body: Body,
    place: Place,
}

impl HttpBody for Counted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let frame = ready!(Pin::new(&mut self.body).poll_frame(cx));
        Poll::Ready(frame.map(|frame| {
            frame.map(|frame| {
                frame.map_data(|bytes| {
                    Bytes::from_owner(CountedBytes {
                        bytes,
                        _place: self.place.clone(),
                    })
                })
            })
        }))
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

struct CountedBytes {
    bytes: Bytes,
    _place: Place,
}

impl AsRef<[u8]> for CountedBytes {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_per_person_and_forgets_who_has_nothing() {
        let limit = PerCaller::new(2);
        let (sara, omar) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let first = limit.take(sara).unwrap();
        let second = limit.clone().take(sara).unwrap();
        assert!(limit.take(sara).is_none());
        let other = limit.take(omar).unwrap();
        drop(first);
        let third = limit.take(sara).unwrap();
        assert!(limit.take(sara).is_none());
        drop((second, third, other));
        assert!(limit.held().is_empty());
    }
}
