//! Blob sizes and small blob contents, read in-process with `gix`. Sync:
//! async callers wrap it in `spawn_blocking`.

use std::path::Path;

use barrage_process::ProcessError;
use tokio_util::sync::CancellationToken;

use crate::{GitError, history::open};

/// What [`read_blobs`] found for one object id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobRead {
    /// Not in the local object store (partial clone). Never downloaded here.
    Missing,
    /// Larger than the limit; the contents were not read.
    Large(u64),
    /// The whole contents, at most the limit.
    Small(Vec<u8>),
}

const MAX_THREADS: usize = 8;
/// Fewer objects than this per thread are not worth a thread.
const MIN_CHUNK: usize = 2_000;

/// Reads every blob of at most `max_bytes` and only the size of the others,
/// in the order of `oids`. The size is known before anything is read, so a
/// large blob never reaches memory. No process is spawned and nothing is
/// fetched. A damaged object is an error, a missing one is not.
pub fn read_blobs(
    root: &Path,
    oids: &[String],
    max_bytes: u64,
    cancel: &CancellationToken,
) -> Result<Vec<BlobRead>, GitError> {
    if oids.is_empty() {
        return Ok(Vec::new());
    }
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MAX_THREADS);
    let chunk = oids.len().div_ceil(threads).max(MIN_CHUNK);
    let parts: Vec<Result<Vec<BlobRead>, GitError>> = std::thread::scope(|scope| {
        let workers: Vec<_> = oids
            .chunks(chunk)
            .map(|part| scope.spawn(move || read_chunk(root, part, max_bytes, cancel)))
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    let mut all = Vec::with_capacity(oids.len());
    for part in parts {
        all.extend(part?);
    }
    Ok(all)
}

fn read_chunk(
    root: &Path,
    oids: &[String],
    max_bytes: u64,
    cancel: &CancellationToken,
) -> Result<Vec<BlobRead>, GitError> {
    let gix_err = |e: &dyn std::fmt::Display| GitError::Gix(e.to_string());
    let repo = open(root)?;
    let mut out = Vec::with_capacity(oids.len());
    for oid in oids {
        if cancel.is_cancelled() {
            return Err(ProcessError::Cancelled.into());
        }
        let id = gix::ObjectId::from_hex(oid.as_bytes()).map_err(|e| gix_err(&e))?;
        let Some(header) = repo.try_find_header(id).map_err(|e| gix_err(&e))? else {
            out.push(BlobRead::Missing);
            continue;
        };
        out.push(if header.size() > max_bytes {
            BlobRead::Large(header.size())
        } else {
            let object = repo.find_object(id).map_err(|e| gix_err(&e))?;
            BlobRead::Small(object.detach().data)
        });
    }
    Ok(out)
}
