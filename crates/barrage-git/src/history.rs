//! Commit history read through `gix` (no process spawn). Sync: async callers
//! wrap it in `spawn_blocking`.

use std::path::Path;

use gix::revision::walk::Sorting;

use crate::{GitError, GitErrorKind};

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

pub(crate) fn gix_err(e: impl std::fmt::Display) -> GitError {
    GitError::Gix(e.to_string())
}

pub(crate) fn open(root: &Path) -> Result<gix::Repository, GitError> {
    // Refuse repositories owned by someone else, like the git CLI does.
    let mut permissions = gix::open::Permissions::default();
    // Like the runner does for git: the environment of whoever started this
    // must not point to other refs, objects or settings.
    permissions.env.git_prefix = gix::sec::Permission::Deny;
    permissions.env.objects = gix::sec::Permission::Deny;
    permissions.config.env = false;
    let options = gix::open::Options::default()
        .permissions(permissions)
        .bail_if_untrusted(true);
    gix::open_opts(root, options).map_err(gix_err)
}

/// The commit `HEAD` points at, without walking any history. `None` for an
/// unborn `HEAD`.
pub fn head_oid(root: &Path) -> Result<Option<String>, GitError> {
    let repo = open(root)?;
    let mut head = repo.head().map_err(gix_err)?;
    if head.is_unborn() {
        return Ok(None);
    }
    Ok(Some(head.peel_to_commit().map_err(gix_err)?.id.to_string()))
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
    let repo = open(root)?;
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
    walk(&repo, vec![tip], skip, limit)
}

/// Like [`history`], from several tips at once (commit ids): the union of
/// their histories as one topological list without duplicates. Tips are
/// de-duplicated; an empty list yields an empty result.
pub fn history_from(
    root: &Path,
    tips: &[String],
    skip: usize,
    limit: usize,
) -> Result<Vec<CommitSummary>, GitError> {
    if tips.is_empty() {
        return Ok(Vec::new());
    }
    let repo = open(root)?;
    let mut ids: Vec<gix::ObjectId> = Vec::new();
    for tip in tips {
        let id = gix::ObjectId::from_hex(tip.as_bytes()).map_err(gix_err)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    walk(&repo, ids, skip, limit)
}

/// One commit by id (40 hex), read directly: no walk. An unknown or malformed
/// id is a [`GitError::Gix`].
pub fn commit_summary(root: &Path, id: &str) -> Result<CommitSummary, GitError> {
    let repo = open(root)?;
    summary_of(&repo, id)
}

/// The commit that `name` means: an id, also a short one, a branch, a tag, or
/// one of them with `~2` or `^` behind it.
pub fn find_commit(root: &Path, name: &str) -> Result<CommitSummary, GitError> {
    let repo = open(root)?;
    let missing = || {
        GitError::specific(
            GitErrorKind::CommitNotFound,
            format!("`{name}` is not the name of one commit here"),
        )
    };
    if name.is_empty() {
        return Err(missing());
    }
    let id = repo
        .rev_parse_single(name)
        .map_err(|_| missing())?
        .object()
        .map_err(gix_err)?
        .peel_to_commit()
        .map_err(|_| missing())?
        .id;
    summary_of(&repo, &id.to_string())
}

/// The message of a commit after its first line, without the empty lines
/// around it (lossy UTF-8; display only). Empty when there is none.
pub fn commit_body(root: &Path, id: &str) -> Result<String, GitError> {
    let repo = open(root)?;
    let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(gix_err)?;
    let commit = repo.find_commit(oid).map_err(gix_err)?;
    let message = String::from_utf8_lossy(commit.message_raw_sloppy()).replace("\r\n", "\n");
    let body = message.split_once('\n').map_or("", |(_, body)| body);
    Ok(body.trim_start_matches('\n').trim_end().to_owned())
}

/// Several commits by id, in the order given, with the repository opened
/// once (branch tips). Fails like [`commit_summary`] on the first bad id.
pub fn commit_summaries(root: &Path, ids: &[String]) -> Result<Vec<CommitSummary>, GitError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let repo = open(root)?;
    ids.iter().map(|id| summary_of(&repo, id)).collect()
}

pub(crate) fn summary_of(repo: &gix::Repository, id: &str) -> Result<CommitSummary, GitError> {
    let oid = gix::ObjectId::from_hex(id.as_bytes()).map_err(gix_err)?;
    let commit = repo.find_commit(oid).map_err(gix_err)?;
    let message = commit.message_raw_sloppy();
    let first = message.split(|b| *b == b'\n').next().unwrap_or_default();
    let author = commit.author().map_err(gix_err)?;
    let committer = commit.committer().map_err(gix_err)?;
    Ok(CommitSummary {
        id: commit.id.to_string(),
        parents: commit.parent_ids().map(|p| p.to_string()).collect(),
        author_name: author.name.to_string(),
        author_email: author.email.to_string(),
        time: committer.time().map_err(gix_err)?.seconds,
        summary: String::from_utf8_lossy(first)
            .trim_end_matches('\r')
            .to_owned(),
    })
}

fn walk(
    repo: &gix::Repository,
    tips: Vec<gix::ObjectId>,
    skip: usize,
    limit: usize,
) -> Result<Vec<CommitSummary>, GitError> {
    let walk = repo
        .rev_walk(tips)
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
