//! `barrage locks`, `lock` and `unlock`. Hidden, because nothing can be linked
//! or signed in to yet: a released build says that the repository is not linked.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

use barrage_core::{FileChange, RepoPath};
use barrage_git::GitError;
use barrage_locks::{
    Grants, HeldLock, Holder, Holders, KeeperClient, LinkState, LockError, NotTaken, Refusal,
    Snapshot, give_back, take,
};
use barrage_store::TakenWith;
use chrono::DateTime;
use serde::Serialize;
use uuid::Uuid;

use crate::{
    codes::{Code, Failure},
    commands::{Answer, Repo, blocking, cut_note, parse_path},
    link::{Link, link_of},
    output::{clean, note, reply},
};

/// Files that a message names. With more it only says how many there are.
const NAMED: usize = 5;

fn date(seconds: i64) -> Option<String> {
    DateTime::from_timestamp(seconds, 0).map(|d| d.to_rfc3339())
}

/// `a, b and 3 more`
fn list(items: impl ExactSizeIterator<Item = String>) -> String {
    let rest = items.len().saturating_sub(NAMED);
    let named = items.take(NAMED).collect::<Vec<_>>().join(", ");
    match rest {
        0 => named,
        _ => format!("{named} and {rest} more"),
    }
}

fn names<'a>(paths: impl ExactSizeIterator<Item = &'a RepoPath>) -> String {
    list(paths.map(|path| format!("`{path}`")))
}

fn owners(locks: &[HeldLock]) -> String {
    list(locks.iter().map(|lock| {
        let since = date(lock.created_at).map_or_else(String::new, |d| format!(" since {d}"));
        format!("`{}` by {}{since}", lock.path, clean(&lock.owner_name))
    }))
}

impl From<LockError> for Failure {
    fn from(e: LockError) -> Self {
        let code = match &e {
            LockError::SignInNeeded => Code::SignInNeeded,
            LockError::Offline | LockError::TooMany => Code::LocksUnavailable,
            LockError::OutcomeUnknown => Code::OutcomeUnknown,
            LockError::LockedByOthers(locks) | LockError::NotOwner(locks) => {
                return Failure::new(Code::Locked, format!("locked: {}", owners(locks)));
            }
            LockError::Changed(_) => Code::LocksChanged,
            LockError::Address
            | LockError::NoAccess
            | LockError::AdminsOnly
            | LockError::Limit
            | LockError::HoldLimit
            | LockError::Refused(_) => Code::LockRefused,
        };
        Failure::new(code, e.to_string())
    }
}

/// What this clone may assume about the locks now.
struct Known {
    snapshot: Snapshot,
    grants: Grants,
    /// By the id of the lock.
    taken_with: HashMap<Uuid, TakenWith>,
}

impl Known {
    /// Asks Keeper. An old list is never used here.
    async fn ask(link: &Link, client: &KeeperClient) -> Result<Self, Failure> {
        let locks = client.list(link.repo_id).await?;
        let own = link.own_grants().await?;
        let taken_with: HashMap<Uuid, TakenWith> = own
            .into_iter()
            .filter_map(|grant| Some((grant.lock_id.parse().ok()?, grant.taken_with)))
            .collect();
        Ok(Self {
            snapshot: Snapshot {
                state: LinkState::Connected,
                me: client.me(),
                locks: Arc::from(locks),
                fetched_at: Some(0),
            },
            grants: Grants {
                here: taken_with.keys().copied().collect(),
                ..Grants::default()
            },
            taken_with,
        })
    }

    fn holders(&self) -> Holders<'_> {
        Holders::new(&self.snapshot, &self.grants)
    }
}

/// One spelling of each file.
fn parse_all(raw: &[String]) -> Result<Vec<RepoPath>, Failure> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for raw in raw {
        let path = parse_path(raw)?;
        if seen.insert(path.clone()) {
            paths.push(path);
        }
    }
    Ok(paths)
}

// ---- locks --------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Lock {
    path: String,
    owner: String,
    note: Option<String>,
    since: Option<String>,
    /// `here`: this clone may change the file. `elsewhere`: the same person, on
    /// another computer or in another clone. `other`: somebody else.
    held: &'static str,
}

impl Lock {
    fn new(lock: &HeldLock, held: &'static str) -> Self {
        Self {
            path: lock.path.as_str().to_owned(),
            owner: lock.owner_name.clone(),
            note: lock.note.clone(),
            since: date(lock.created_at),
            held,
        }
    }

    fn text(&self) -> String {
        let note = self
            .note
            .as_deref()
            .map_or_else(String::new, |note| format!("  \"{}\"", clean(note)));
        format!(
            "{:<9} {}  {}  {}{note}",
            self.held,
            clean(&self.path),
            clean(&self.owner),
            self.since.as_deref().unwrap_or("-")
        )
    }
}

fn text_of(locks: &[Lock]) -> String {
    locks.iter().map(Lock::text).collect::<Vec<_>>().join("\n")
}

#[derive(Serialize)]
struct Locks {
    locks: Vec<Lock>,
    total: usize,
    truncated: bool,
}

pub async fn locks(repo: &Repo<'_>, mine: bool, folder: Option<String>, limit: usize) -> Answer {
    let folder = folder
        .map(|raw| parse_path(raw.trim_end_matches('/')))
        .transpose()?
        // As the service compares them: without upper and lower case.
        .map(|folder| format!("{}/", folder.key()));
    let link = link_of(repo.git.root()).await?;
    let known = Known::ask(&link, &link.client()?).await?;
    let holders = known.holders();
    let mut found: Vec<Lock> = known
        .snapshot
        .locks
        .iter()
        .filter(|lock| {
            folder
                .as_ref()
                .is_none_or(|folder| lock.path.key().starts_with(folder))
        })
        .map(|lock| {
            let held = match holders.of(&lock.path) {
                Holder::Here(_) => "here",
                Holder::Elsewhere(_) => "elsewhere",
                _ => "other",
            };
            Lock::new(lock, held)
        })
        .filter(|lock| !mine || lock.held != "other")
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let total = found.len();
    found.truncate(limit);
    let answer = Locks {
        truncated: found.len() < total,
        locks: found,
        total,
    };
    Ok(reply(answer, |l| {
        if l.total == 0 {
            return "No file is locked.".to_owned();
        }
        text_of(&l.locks) + &cut_note(l.locks.len(), l.total)
    }))
}

// ---- lock ---------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Locked {
    locked: Vec<Lock>,
    /// Those of `paths` that this clone had locked before.
    already_locked: Vec<Lock>,
    /// Those of `locked` that the same person had locked on another computer or
    /// in another clone. What was not pushed there is not here.
    moved_here: Vec<String>,
}

pub async fn lock(repo: &Repo<'_>, raw: &[String], note_text: Option<&str>) -> Answer {
    let paths = parse_all(raw)?;
    let link = link_of(repo.git.root()).await?;
    let client = link.client()?;
    let known = Known::ask(&link, &client).await?;
    let holders = known.holders();
    let (mut before, mut wanted, mut replaced) = (Vec::new(), Vec::new(), Vec::new());
    let mut elsewhere = HashSet::new();
    for path in paths {
        match holders.of(&path) {
            Holder::Here(lock) => before.push(lock),
            holder => {
                // Locking again moves it here, under a new id.
                if let Holder::Elsewhere(lock) = holder {
                    replaced.push(lock.id);
                    elsewhere.insert(path.clone());
                }
                wanted.push(path);
            }
        }
    }
    let taken = if wanted.is_empty() {
        Vec::new()
    } else {
        let taken = take(
            &client,
            link.repo_id,
            &repo.git,
            &wanted,
            note_text,
            &elsewhere,
            repo.cancel,
        )
        .await;
        match taken {
            Ok(taken) => taken,
            Err(not_taken) => return Err(not_locked(&link, not_taken).await),
        }
    };
    if let Err(failure) = link.remember(&taken, &replaced).await {
        // Without that, no clone could use or release them. But one that was held
        // elsewhere guards work there.
        let (mut held, new): (Vec<_>, Vec<_>) = taken
            .into_iter()
            .partition(|lock| elsewhere.contains(&lock.path));
        if !new.is_empty() && give_back(&client, link.repo_id, &new).await.is_err() {
            held.extend(new);
        }
        if held.is_empty() {
            return Err(failure);
        }
        return Err(Failure::new(
            failure.code,
            format!(
                "{}. These are locked all the same: {}",
                failure.message,
                names(held.iter().map(|lock| &lock.path))
            ),
        ));
    }
    let open: Vec<RepoPath> = before
        .iter()
        .chain(&taken)
        .map(|l| l.path.clone())
        .collect();
    set_read_only(repo.git.root(), open, false).await?;
    let here = |locks: &[HeldLock]| locks.iter().map(|lock| Lock::new(lock, "here")).collect();
    let answer = Locked {
        locked: here(&taken),
        already_locked: here(&before),
        moved_here: taken
            .iter()
            .filter(|lock| elsewhere.contains(&lock.path))
            .map(|lock| lock.path.as_str().to_owned())
            .collect(),
    };
    Ok(reply(answer, |l| {
        let mut text = text_of(&l.locked);
        if !l.already_locked.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text += "Already locked here:\n";
            text += &text_of(&l.already_locked);
        }
        if !l.moved_here.is_empty() {
            text += "\nMoved here from another computer or clone. What was not pushed there is not here:\n";
            let moved: Vec<String> = l.moved_here.iter().map(|path| clean(path)).collect();
            text += &moved.join("\n");
        }
        text
    }))
}

/// Nothing is locked, unless the answer says so.
async fn not_locked(link: &Link, not_taken: NotTaken) -> Failure {
    let mut failure = match not_taken.why {
        Refusal::Lock(e) => e.into(),
        Refusal::NotProtected(paths) => Failure::new(
            Code::NotProtected,
            format!(
                "not protected, so no lock is needed: {}",
                names(paths.iter())
            ),
        ),
        Refusal::OldCopy(paths) => Failure::new(
            Code::OldCopy,
            format!(
                "a newer version is on the default branch: {}",
                names(paths.iter())
            ),
        ),
        Refusal::NotCompared(e) => not_compared(e),
    };
    if !not_taken.still_held.is_empty() {
        // Known here, they can be released from here.
        let _ = link.remember(&not_taken.still_held, &[]).await;
        failure.message = format!(
            "{}. These are locked all the same: {}",
            failure.message,
            names(not_taken.still_held.iter().map(|lock| &lock.path))
        );
    }
    failure
}

fn not_compared(e: GitError) -> Failure {
    let mut failure = Failure::from_network(e);
    failure.message = format!(
        "it could not be checked whether the files here are current: {}",
        failure.message
    );
    failure
}

// ---- unlock -------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Unlocked {
    unlocked: Vec<String>,
    /// Nobody had locked them.
    not_locked: Vec<String>,
}

/// What the caller has already decided.
pub struct Allowed {
    pub taken_in_gate: bool,
    pub before_merge: bool,
}

pub async fn unlock(repo: &Repo<'_>, raw: &[String], allowed: Allowed) -> Answer {
    let paths = parse_all(raw)?;
    let link = link_of(repo.git.root()).await?;
    let client = link.client()?;
    let known = Known::ask(&link, &client).await?;
    let holders = known.holders();
    let (mut held, mut free) = (Vec::new(), Vec::new());
    let (mut others, mut elsewhere, mut in_gate) = (Vec::new(), Vec::new(), Vec::new());
    for path in &paths {
        match holders.of(path) {
            Holder::Here(lock) => {
                if known.taken_with.get(&lock.id) != Some(&TakenWith::Cli) {
                    in_gate.push(path);
                }
                held.push(lock);
            }
            Holder::Elsewhere(_) => elsewhere.push(path),
            Holder::Other(lock) => others.push(lock),
            Holder::Nobody | Holder::NotKnown => free.push(path.as_str().to_owned()),
        }
    }
    // All or none, as with `lock`.
    if !others.is_empty() {
        return Err(LockError::NotOwner(others).into());
    }
    if !elsewhere.is_empty() {
        return Err(Failure::new(
            Code::LockElsewhere,
            format!(
                "you hold this on another computer or in another clone: {}",
                names(elsewhere.into_iter())
            ),
        ));
    }
    if !in_gate.is_empty() && !allowed.taken_in_gate {
        return Err(Failure::new(
            Code::TakenInGate,
            format!(
                "locked in the window of Barrage Gate: {}",
                names(in_gate.into_iter())
            ),
        ));
    }
    let to_release: Vec<RepoPath> = held.iter().map(|lock| lock.path.clone()).collect();
    if !held.is_empty() {
        let changes = repo.git.status(repo.cancel).await?;
        if !allowed.before_merge {
            refuse_unmerged(repo, &to_release, &changes).await?;
        }
        give_back(&client, link.repo_id, &held).await?;
        let ids: Vec<Uuid> = held.iter().map(|lock| lock.id).collect();
        // The locks are gone, so an id too many does no harm.
        if let Err(e) = link.remember(&[], &ids).await {
            note(&format!("warning: {}\n", clean(&e.message)));
        }
        // Work in a file stays possible to save, also without the lock.
        let changed: HashSet<&RepoPath> = changes.iter().map(|change| &change.path).collect();
        let closed = to_release
            .iter()
            .filter(|path| !changed.contains(path))
            .cloned()
            .collect();
        set_read_only(repo.git.root(), closed, true).await?;
    }
    let answer = Unlocked {
        unlocked: to_release.iter().map(|p| p.as_str().to_owned()).collect(),
        not_locked: free,
    };
    Ok(reply(answer, |u| {
        let line = |word: &str, path: &String| format!("{word} {}", clean(path));
        let unlocked = u.unlocked.iter().map(|path| line("unlocked  ", path));
        let free = u.not_locked.iter().map(|path| line("not locked", path));
        unlocked.chain(free).collect::<Vec<_>>().join("\n")
    }))
}

/// The next person would start from the version without this work.
async fn refuse_unmerged(
    repo: &Repo<'_>,
    paths: &[RepoPath],
    changes: &[FileChange],
) -> Result<(), Failure> {
    repo.git.fetch(repo.cancel).await.map_err(not_compared)?;
    let versions = repo.git.branch_versions(paths, repo.cancel).await;
    let versions = versions.map_err(not_compared)?;
    let unmerged: Vec<&RepoPath> = paths
        .iter()
        .zip(&versions)
        .filter(|(path, at)| {
            let is_committed = at.at_head != at.at_merge_base && at.at_head != at.at_default;
            is_committed || changes.iter().any(|change| change.path == **path)
        })
        .map(|(path, _)| path)
        .collect();
    if unmerged.is_empty() {
        return Ok(());
    }
    Err(Failure::new(
        Code::UnmergedWork,
        format!(
            "your changes are not on the default branch yet: {}",
            names(unmerged.into_iter())
        ),
    ))
}

async fn set_read_only(root: &Path, paths: Vec<RepoPath>, read_only: bool) -> Result<(), Failure> {
    let root = root.to_path_buf();
    let failed = blocking(move || barrage_lfs::set_read_only(&root, &paths, read_only)).await?;
    // The lock counts, not the flag.
    for (path, e) in failed {
        note(&format!(
            "warning: could not change whether `{path}` is read-only: {e}\n"
        ));
    }
    Ok(())
}
