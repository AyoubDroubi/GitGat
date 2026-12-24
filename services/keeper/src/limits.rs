//! How much one person may have going at once. A person is the `oid` of a
//! verified token, never an address: many people share the proxy's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
    /// Requests being handled, and changes still running after their request.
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
