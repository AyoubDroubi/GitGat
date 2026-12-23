//! Commit history read through `gix` (no process spawn). Sync: async callers
//! wrap it in `spawn_blocking`.

use std::path::Path;

use gix::revision::walk::Sorting;

use crate::GitError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSummary {
    pub id: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    /// Committer time, seconds since the Unix epoch.
    pub time: i64,
    /// First line of the message (lossy UTF-8; display only).
    pub summary: String,
}

fn gix_err(e: impl std::fmt::Display) -> GitError {
    GitError::Gix(e.to_string())
}

/// Up to `limit` commits reachable from `start`, after skipping `skip`.
///
/// Topological order, newest first: every commit appears before all of its
/// parents (`git log --topo-order`), which `barrage_core::graph::layout`
/// requires. An unborn `HEAD` yields an empty list; an unresolvable `start`
/// is a [`GitError::Gix`].
pub fn history(
    root: &Path,
    start: &str,
    skip: usize,
    limit: usize,
) -> Result<Vec<CommitSummary>, GitError> {
    // Refuse repositories owned by someone else, like the git CLI does.
    let repo = gix::open_opts(root, gix::open::Options::default().bail_if_untrusted(true))
        .map_err(gix_err)?;
    if start == "HEAD" && repo.head().map_err(gix_err)?.is_unborn() {
        return Ok(Vec::new());
    }
    let tip = repo
        .rev_parse_single(start)
        .map_err(gix_err)?
        .object()
        .map_err(gix_err)?
        .peel_to_commit()
        .map_err(gix_err)?
        .id;

    let walk = repo
        .rev_walk([tip])
        .sorting(Sorting::TopoOrder)
        .all()
        .map_err(gix_err)?;

    let mut out = Vec::with_capacity(limit.min(1024));
    for info in walk.skip(skip).take(limit) {
        let info = info.map_err(gix_err)?;
        let commit = info.object().map_err(gix_err)?;
        let message = commit.message_raw_sloppy();
        let first = message.split(|b| *b == b'\n').next().unwrap_or_default();
        let author = commit.author().map_err(gix_err)?;
        let committer = commit.committer().map_err(gix_err)?;
        out.push(CommitSummary {
            id: info.id.to_string(),
            parents: info.parent_ids().map(|p| p.to_string()).collect(),
            author_name: author.name.to_string(),
            author_email: author.email.to_string(),
            time: committer.time().map_err(gix_err)?.seconds,
            summary: String::from_utf8_lossy(first)
                .trim_end_matches('\r')
                .to_owned(),
        });
    }
    Ok(out)
}
