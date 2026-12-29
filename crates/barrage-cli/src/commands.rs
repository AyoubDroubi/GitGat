//! The commands. Each returns its whole answer; nothing here prints one.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use barrage_core::{AssetKind, ChangeKind, FileChange, RepoPath};
use barrage_git::{
    AffectedFile, Branch, ChangedOnBoth, CommitFile, CommitSummary, DiffKind, FileDiff, FileState,
    GitCli, GitError, GitErrorKind, LineKind, OperationGuard, OperationSlot, RefEntry, Secret,
    Side, Suspect, Unfinished, Warning, standard::UnrealChoice,
};
use barrage_lfs::{Asset, LockRules, UnlistedFile};
use chrono::DateTime;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    args::{BranchCommand, Cli, Command, FilesCommand, Message, Paths, TagCommand},
    codes::{Code, Failure},
    compare::compare,
    describe::describe,
    doctor::doctor,
    files, locks,
    output::{Reply, clean, note, reply},
    skill::skill,
};

pub type Answer = Result<Box<dyn Reply>, Failure>;

/// Characters of the abbreviated commit id in text output.
const SHORT_ID: usize = 7;

pub async fn run(cli: Cli, cancel: &CancellationToken) -> Answer {
    use OperationSlot::{Network, Worktree};
    let dir = cli.repo.unwrap_or_else(|| PathBuf::from("."));
    let open = async |slots: &'static [OperationSlot]| Repo::open(&dir, slots, cancel).await;
    match cli.command {
        Command::Status { list } => status(&open(&[]).await?, list.count()).await,
        Command::Assets { kind, search, list } => {
            assets(&open(&[]).await?, kind, search, list.count()).await
        }
        Command::Diff {
            path,
            staged,
            commit,
            list,
        } => {
            let repo = open(&[]).await?;
            match commit {
                Some(commit) => commit_diff(&repo, &path, &commit, list.limit).await,
                None => diff(&repo, &path, staged, list.limit).await,
            }
        }
        Command::Locks { mine, folder, list } => {
            locks::locks(&open(&[]).await?, mine, folder, list.count()).await
        }
        Command::Lock { paths, note } => {
            locks::lock(&open(&[Network]).await?, &paths, note.as_deref()).await
        }
        Command::Unlock {
            paths,
            taken_in_gate,
            before_merge,
        } => {
            let allowed = locks::Allowed {
                taken_in_gate,
                before_merge,
            };
            locks::unlock(&open(&[Network]).await?, &paths, allowed).await
        }
        Command::Compare {
            path,
            staged,
            commit,
        } => compare(&open(&[]).await?, &path, staged, commit, cli.json).await,
        Command::Log {
            skip,
            body,
            search,
            path,
            list,
        } => {
            let only = match (search, path) {
                (Some(text), _) => Only::Words(text),
                (None, Some(path)) => Only::File(path),
                (None, None) => Only::All,
            };
            log(&open(&[]).await?, only, skip, body, list.count()).await
        }
        Command::Show { commit, list } => show(&open(&[]).await?, &commit, list.count()).await,
        Command::Branches { remote, list } => {
            branches(&open(&[]).await?, remote, list.count()).await
        }
        Command::Rules => rules(&open(&[]).await?).await,
        Command::Files(FilesCommand::List { list }) => {
            files::list(&open(&[]).await?, list.count()).await
        }
        Command::Files(FilesCommand::Create {
            file,
            kind,
            ignore_plugin_programs,
            ignore_baked_lighting,
            write,
            list,
        }) => {
            // Only looking leaves no trace.
            let slots: &'static [OperationSlot] = if write { &[Worktree] } else { &[] };
            let choice = UnrealChoice {
                plugin_programs: ignore_plugin_programs,
                baked_lighting: ignore_baked_lighting,
            };
            files::create(&open(slots).await?, file, kind, choice, write, list.count()).await
        }
        Command::Why { path } => files::why(&open(&[]).await?, &path).await,
        Command::TryRule { rule, list } => {
            files::try_rule(&open(&[]).await?, &rule, list.count()).await
        }
        Command::Stage(paths) => stage(&open(&[Worktree]).await?, paths).await,
        Command::Unstage(paths) => unstage(&open(&[Worktree]).await?, paths).await,
        Command::Commit {
            message,
            with_left_over,
        } => commit(&open(&[Worktree]).await?, message, with_left_over).await,
        Command::UndoCommit => undo_commit(&open(&[Worktree]).await?).await,
        Command::Revert { commit } => revert(&open(&[Worktree]).await?, &commit).await,
        Command::Resolve { path, side } => resolve(&open(&[Worktree]).await?, &path, &side).await,
        Command::Switch { branch } => switch(&open(&[Worktree]).await?, &branch).await,
        Command::Branch(BranchCommand::Create { name, from }) => {
            create_branch(&open(&[Worktree]).await?, name, &from).await
        }
        Command::Branch(BranchCommand::Delete { name }) => {
            delete_branch(&open(&[Worktree]).await?, name).await
        }
        Command::Tags { list } => tags(&open(&[]).await?, list.count()).await,
        Command::Tag(TagCommand::Create { name, at, message }) => {
            create_tag(&open(&[Worktree]).await?, name, &at, message).await
        }
        Command::Tag(TagCommand::Push { name }) => {
            let repo = open(&[Network]).await?;
            let sent = repo.git.push_tag(&name, cancel).await;
            sent.map_err(Failure::from_push)?;
            Ok(reply(OneTag { tag: name }, |t| {
                format!("Pushed the tag {}", clean(&t.tag))
            }))
        }
        Command::Tag(TagCommand::Delete { name }) => {
            let repo = open(&[Network, Worktree]).await?;
            let gone = repo.git.delete_tag(&name, cancel).await;
            gone.map_err(Failure::from_network)?;
            Ok(reply(OneTag { tag: name }, |t| {
                format!("Deleted the tag {}", clean(&t.tag))
            }))
        }
        Command::Fetch => fetch(&open(&[Network]).await?).await,
        Command::Pull => pull(&open(&[Network, Worktree]).await?).await,
        Command::Combine {
            from,
            mine,
            theirs,
            write,
        } => {
            // Files that come can be with LFS on the server.
            let slots: &'static [OperationSlot] = match write {
                Some(_) => &[Network, Worktree],
                None => &[],
            };
            let choices = sides(&mine, &theirs)?;
            combine(&open(slots).await?, from.as_deref(), &choices, write).await
        }
        Command::Push {
            branch,
            set_upstream,
        } => push(&open(&[Network]).await?, branch, set_upstream).await,
        Command::Doctor => Ok(doctor(&dir, cancel).await),
        Command::Describe { command } => describe(&command),
        Command::Skill { install, remove } => skill(install, remove),
    }
}

/// An open repository with the slots the command needs.
pub struct Repo<'a> {
    pub git: GitCli,
    pub cancel: &'a CancellationToken,
    _slots: Vec<OperationGuard>,
}

/// `GitCli::open`, with the app's check that the folder exists (git would
/// only fail to start in it).
pub async fn open_folder(dir: &Path, cancel: &CancellationToken) -> Result<GitCli, Failure> {
    if !dir.is_dir() {
        return Err(Failure::new(
            Code::Git(GitErrorKind::NotARepository),
            format!("`{}` is not an existing folder", dir.display()),
        ));
    }
    Ok(GitCli::open(dir, cancel).await?)
}

impl<'a> Repo<'a> {
    /// A command without slots only reads and leaves no trace.
    async fn open(
        dir: &Path,
        slots: &[OperationSlot],
        cancel: &'a CancellationToken,
    ) -> Result<Repo<'a>, Failure> {
        let mut git = open_folder(dir, cancel).await?;
        let mut held = Vec::with_capacity(slots.len());
        for slot in slots {
            held.push(git.begin_operation(*slot)?);
        }
        if slots.contains(&OperationSlot::Worktree) {
            // As the app does when it opens a repository, and like there not a
            // reason to stop: git-lfs must not set read-only flags itself.
            if let Err(e) = barrage_lfs::ensure_configured(&git, cancel).await {
                note(&format!(
                    "warning: could not set lfs.setlockablereadonly=false: {e}\n"
                ));
            }
        }
        if slots.contains(&OperationSlot::Network) {
            git = git.without_ssh_prompts(cancel).await?;
            if git.origin_url(cancel).await?.is_none() {
                return Err(Failure::new(
                    Code::NoRemote,
                    "this repository has no remote named origin",
                ));
            }
        }
        Ok(Repo {
            git,
            cancel,
            _slots: held,
        })
    }

    /// The checked-out branch; `None` when HEAD is detached or unborn.
    async fn current_branch(&self) -> Result<Option<Branch>, GitError> {
        let branches = self.git.branches(self.cancel).await?;
        Ok(branches.into_iter().find(|b| b.is_head))
    }

    async fn head(&self) -> Result<Option<String>, Failure> {
        let root = self.git.root().to_path_buf();
        Ok(blocking(move || barrage_git::head_oid(&root)).await??)
    }

    /// The checked-out branch, or why there is none to work with.
    async fn require_branch(&self) -> Result<Branch, Failure> {
        if let Some(branch) = self.current_branch().await? {
            return Ok(branch);
        }
        Err(match self.head().await? {
            Some(_) => Failure::new(
                Code::Git(GitErrorKind::DetachedHead),
                "HEAD is detached: no branch is checked out",
            ),
            None => Failure::new(Code::NoCommits, "the current branch has no commits yet"),
        })
    }
}

/// Runs `f` where it may block. A panic in it stays a panic.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Failure> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(e) => Failure::new(
                Code::Internal,
                format!("a background task ended early: {e}"),
            ),
        })
}

/// `", 5 of 9 shown"` when a list was cut.
pub fn cut_note(shown: usize, total: usize) -> String {
    if shown < total {
        format!("\n{shown} of {total} shown; use --limit 0 for all")
    } else {
        String::new()
    }
}

pub fn parse_path(raw: &str) -> Result<RepoPath, Failure> {
    RepoPath::parse(raw).map_err(|e| {
        Failure::new(
            Code::Git(GitErrorKind::InvalidInput),
            format!("invalid path `{raw}`: {e}"),
        )
    })
}

// ---- status -------------------------------------------------------------

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
enum Lockability {
    Ok,
    /// `lockable` is `null` everywhere: unknown is not the same as free.
    Unavailable {
        code: &'static str,
        message: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangedFile {
    path: String,
    /// `A M D R C T`, or `null` for nothing staged.
    staged: Option<&'static str>,
    /// `A M D R C T ?` (`?` is untracked), or `null`.
    unstaged: Option<&'static str>,
    conflicted: bool,
    renamed_from: Option<String>,
    lockable: Option<bool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    root: String,
    /// `null` when HEAD is detached or the branch has no commits yet.
    branch: Option<String>,
    head: Option<String>,
    detached: bool,
    upstream: Option<String>,
    ahead: u32,
    behind: u32,
    /// No tracked file has changes, so switching is allowed.
    clean: bool,
    /// Files a stopped switch or pull left here: not the person's changes.
    /// `null` when there are none.
    unfinished: Option<Unfinished>,
    /// Why that could not be told.
    unfinished_error: Option<String>,
    lockability: Lockability,
    files: Vec<ChangedFile>,
    total: usize,
    truncated: bool,
    /// What the person may regret about the staged files. `null` when that
    /// could not be told.
    warnings: Option<Vec<Warning>>,
}

fn write_warnings(out: &mut String, warnings: Option<&[Warning]>) {
    for w in warnings.into_iter().flatten() {
        let says = match w {
            Warning::Large { path, bytes } => format!(
                "{} is {} MB and not in Git LFS. It stays in the history for good.",
                clean(path),
                bytes.div_ceil(1024 * 1024)
            ),
            Warning::UnrealFolder { path, files } => format!(
                "{} ({files} staged) is a folder that Unreal makes itself. Ignore it.",
                clean(path)
            ),
            Warning::ConflictSigns { path, line } => {
                format!("{}:{line} still has the signs of a conflict.", clean(path))
            }
            Warning::LineEndings { path } => {
                format!("{}: only the line endings changed.", clean(path))
            }
            Warning::Unprotected { path, types, files } => format!(
                "{} changes the rules: {files} files of these types are no longer protected: {}",
                clean(path),
                clean(&types.join(", "))
            ),
            Warning::HalfLevel { path, files } => format!(
                "{files} more changed files of the level {} are not staged.",
                clean(path)
            ),
        };
        let _ = write!(out, "\n{says}");
    }
}

fn letter(kind: &ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed { .. } => "R",
        ChangeKind::Copied { .. } => "C",
        ChangeKind::TypeChanged => "T",
        ChangeKind::Untracked => "?",
    }
}

fn origin_of(change: &FileChange) -> Option<&RepoPath> {
    [&change.staged, &change.unstaged]
        .into_iter()
        .find_map(|side| match side {
            Some(ChangeKind::Renamed { from } | ChangeKind::Copied { from }) => Some(from),
            _ => None,
        })
}

fn is_untracked(change: &FileChange) -> bool {
    change.unstaged == Some(ChangeKind::Untracked)
}

/// How to put a file in order that a switch or pull left.
fn advice(f: &AffectedFile) -> &'static str {
    match (f.state, f.staged, f.is_new) {
        (FileState::Unknown, ..) => "look at it first",
        (_, false, true) => "delete it",
        (_, false, false) => "restore it",
        (_, true, true) => "unstage it, then delete it",
        (_, true, false) => "unstage it, then restore it",
    }
}

async fn status(repo: &Repo<'_>, limit: usize) -> Answer {
    let branch = repo.current_branch().await?;
    let head = repo.head().await?;
    let mut changes = repo.git.status(repo.cancel).await?;
    let total = changes.len();
    let is_clean = changes.iter().all(is_untracked);
    let (unfinished, unfinished_error) = match repo.git.unfinished(&changes, repo.cancel).await {
        Ok(found) => (found, None),
        Err(e) if e.kind() == GitErrorKind::Cancelled => return Err(e.into()),
        Err(e) => (None, Some(barrage_process::redact(&e.user_message()))),
    };
    let half = barrage_git::half_levels(&changes);
    changes.truncate(limit);

    let paths: Vec<RepoPath> = changes.iter().map(|c| c.path.clone()).collect();
    let lockable = async {
        let tree = repo.git.default_branch_tree(repo.cancel).await?;
        barrage_lfs::lockable_paths(&repo.git, &tree, &paths, repo.cancel).await
    };
    let (lockable, lockability) = match lockable.await {
        Ok(found) => (
            Some(found.into_iter().collect::<HashSet<_>>()),
            Lockability::Ok,
        ),
        Err(e) if e.kind() == GitErrorKind::Cancelled => return Err(e.into()),
        Err(e) => (
            None,
            Lockability::Unavailable {
                code: e.kind().as_str(),
                message: barrage_process::redact(&e.user_message()),
            },
        ),
    };
    let files = changes
        .iter()
        .map(|c| ChangedFile {
            path: c.path.as_str().to_owned(),
            staged: c.staged.as_ref().map(letter),
            unstaged: c.unstaged.as_ref().map(letter),
            conflicted: c.conflicted,
            renamed_from: origin_of(c).map(|p| p.as_str().to_owned()),
            lockable: lockable.as_ref().map(|l| l.contains(&c.path)),
        })
        .collect();
    let warnings = repo.git.staged_warnings(repo.cancel).await.ok();
    let warnings = warnings.map(|mut found| {
        found.extend(half);
        found
    });
    let detached = branch.is_none() && head.is_some();
    let (upstream, ahead, behind, name) = match branch {
        Some(b) => (b.upstream, b.ahead, b.behind, Some(b.name)),
        None => (None, 0, 0, None),
    };
    Ok(reply(
        Status {
            root: repo.git.root().to_string_lossy().into_owned(),
            branch: name,
            head,
            detached,
            upstream,
            ahead,
            behind,
            clean: is_clean,
            unfinished,
            unfinished_error,
            lockability,
            files,
            total,
            truncated: total > limit,
            warnings,
        },
        |s| {
            let mut out = match (&s.branch, s.detached) {
                (Some(b), _) => format!("On {}", clean(b)),
                (None, true) => "HEAD is detached".to_owned(),
                (None, false) => "No commits yet".to_owned(),
            };
            if let Some(u) = &s.upstream {
                let _ = write!(out, " ({}, +{} -{})", clean(u), s.ahead, s.behind);
            }
            if let Lockability::Unavailable { message, .. } = &s.lockability {
                let _ = write!(out, "\nProtection is unknown: {}", clean(message));
            }
            if let Some(e) = &s.unfinished_error {
                let _ = write!(
                    out,
                    "\nA switch or pull may not have finished. Look at each file before you commit it: {}",
                    clean(e)
                );
            }
            if let Some(u) = &s.unfinished {
                let _ = write!(out, "\nAn earlier {} did not finish.", clean(&u.operation));
                if u.index_lock_left {
                    out.push_str(
                        " It left `index.lock` in the git directory, and git changes nothing until that is gone. If no git program is running, a person has to remove it.",
                    );
                }
                if !u.files.is_empty() {
                    out.push_str(" These files are not your changes; do not commit them");
                    if u.files.iter().any(|f| f.state == FileState::Unknown) {
                        out.push_str(" (one to look at first may hold your work, or half a file)");
                    }
                    out.push(':');
                }
                for f in &u.files {
                    let _ = write!(out, "\n  {} ({})", clean(&f.path), advice(f));
                }
                out.push_str("\nAll changes:");
            }
            if s.files.is_empty() {
                out.push_str("\nNothing changed");
            }
            for f in &s.files {
                let (x, y) = if f.conflicted {
                    ("U", "U")
                } else {
                    (f.staged.unwrap_or(" "), f.unstaged.unwrap_or(" "))
                };
                let _ = write!(out, "\n{x}{y} {}", clean(&f.path));
                if let Some(from) = &f.renamed_from {
                    let _ = write!(out, " (from {})", clean(from));
                }
                if f.lockable == Some(true) {
                    out.push_str(" [protected]");
                }
            }
            out.push_str(&cut_note(s.files.len(), s.total));
            write_warnings(&mut out, s.warnings.as_deref());
            out
        },
    ))
}

// ---- assets and rules ---------------------------------------------------

/// A change that is not in the checked-out commit, as of the last fetch.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ElsewhereLine {
    branch: String,
    commit: String,
    author: String,
    /// In seconds since 1970.
    time: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AssetLine {
    #[serde(flatten)]
    asset: Asset,
    /// Somebody changed it on the default branch.
    newer_on: Option<ElsewhereLine>,
    /// Somebody changed it on another branch in the last 30 days.
    also_changed_on: Option<ElsewhereLine>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Assets {
    source: String,
    /// How many of the matching assets there are of each kind.
    counts: BTreeMap<&'static str, usize>,
    assets: Vec<AssetLine>,
    total: usize,
    truncated: bool,
    /// Files whose names cannot be used: whether they are protected is not
    /// known. Never filtered, cut at the same limit.
    unlisted: Vec<UnlistedFile>,
    unlisted_total: usize,
    /// `false`: the other branches could not be read, so nothing is said about
    /// changes there.
    other_branches_known: bool,
}

async fn assets(
    repo: &Repo<'_>,
    kind: Option<AssetKind>,
    search: Option<String>,
    limit: usize,
) -> Answer {
    let list = barrage_lfs::list_assets(&repo.git, repo.cancel).await?;
    let search = search.map(|s| s.to_lowercase());
    let mut assets = list.assets;
    assets.retain(|a| {
        kind.is_none_or(|k| a.kind == k) && search.as_ref().is_none_or(|s| a.path.key().contains(s))
    });
    let total = assets.len();
    let mut counts = BTreeMap::new();
    for a in &assets {
        *counts.entry(a.kind.as_str()).or_insert(0) += 1;
    }
    assets.truncate(limit);
    // Only a hint: without it the list is still right.
    let (elsewhere, other_branches_known) = match repo.git.changed_elsewhere(repo.cancel).await {
        Ok(found) => (found, true),
        Err(e) if repo.cancel.is_cancelled() => return Err(e.into()),
        Err(_) => (Vec::new(), false),
    };
    let mut elsewhere: BTreeMap<String, barrage_git::Elsewhere> =
        elsewhere.into_iter().map(|e| (e.path.clone(), e)).collect();
    let assets: Vec<AssetLine> = assets
        .into_iter()
        .map(|asset| {
            let found = elsewhere.remove(asset.path.as_str());
            let is_default = found.as_ref().is_some_and(|e| e.is_default);
            let line = found.map(|e| ElsewhereLine {
                branch: e.branch,
                commit: e.commit,
                author: e.author,
                time: e.time,
            });
            let (newer_on, also_changed_on) = if is_default {
                (line, None)
            } else {
                (None, line)
            };
            AssetLine {
                asset,
                newer_on,
                also_changed_on,
            }
        })
        .collect();
    let unlisted_total = list.unlisted.len();
    let mut unlisted = list.unlisted;
    unlisted.truncate(limit);
    Ok(reply(
        Assets {
            source: list.source,
            counts,
            assets,
            total,
            truncated: total > limit,
            unlisted,
            unlisted_total,
            other_branches_known,
        },
        |l| {
            let mut out = format!("{} protected files ({})", l.total, clean(&l.source));
            for a in &l.assets {
                let asset = &a.asset;
                let size = asset
                    .size
                    .map_or_else(|| "?".to_owned(), |bytes| bytes.to_string());
                let _ = write!(
                    out,
                    "\n{:<10} {size:>12} {}{}",
                    asset.kind.as_str(),
                    clean(asset.path.as_str()),
                    if asset.is_new { " [new]" } else { "" }
                );
                if let Some(e) = &a.newer_on {
                    let _ = write!(
                        out,
                        " [newer on {}, by {}]",
                        clean(&e.branch),
                        clean(&e.author)
                    );
                }
                if let Some(e) = &a.also_changed_on {
                    let _ = write!(
                        out,
                        " [also on {}, by {}]",
                        clean(&e.branch),
                        clean(&e.author)
                    );
                }
            }
            out.push_str(&cut_note(l.assets.len(), l.total));
            if !l.other_branches_known {
                out.push_str("\nwarning: the other branches could not be read, so changes there are not named");
            }
            if l.unlisted_total > 0 {
                let _ = write!(
                    out,
                    "\nwarning: {} file name(s) cannot be used, so it is not known whether these files are protected:",
                    l.unlisted_total
                );
                for f in &l.unlisted {
                    let _ = write!(out, "\n  {}", clean(&f.name));
                }
                out.push_str(&cut_note(l.unlisted.len(), l.unlisted_total));
            }
            out
        },
    ))
}

async fn rules(repo: &Repo<'_>) -> Answer {
    let rules: LockRules = barrage_lfs::lock_rules(&repo.git, repo.cancel).await?;
    Ok(reply(rules, |r| {
        let mut out = format!("Protected by {}:", clean(&r.source));
        if r.patterns.is_empty() {
            out.push_str("\n(no patterns)");
        }
        for p in &r.patterns {
            let _ = write!(out, "\n{}", clean(p));
        }
        for n in &r.nested {
            let _ = write!(out, "\nMore rules may be in {}", clean(n));
        }
        out
    }))
}

// ---- diff and log -------------------------------------------------------

/// `path` as the change list spells it: on Windows a person may type another
/// case, which git would take for a file it does not know.
pub fn spelled_like<'a>(changes: &'a [FileChange], path: &RepoPath) -> Option<&'a FileChange> {
    changes
        .iter()
        .find(|c| c.path.as_str() == path.as_str())
        .or_else(|| changes.iter().find(|c| c.path == *path))
}

async fn diff(repo: &Repo<'_>, path: &str, staged: bool, limit: usize) -> Answer {
    let path = parse_path(path)?;
    if repo.git.root().join(path.as_str()).is_dir() {
        return Err(Failure::new(
            Code::Git(GitErrorKind::InvalidInput),
            format!("`{path}` is a folder; `diff` takes one file"),
        ));
    }
    let changes = repo.git.status(repo.cancel).await?;
    let diff = match spelled_like(&changes, &path) {
        Some(change) => {
            let limit = (limit != 0).then_some(limit);
            repo.git
                .diff_file_with_limit(&change.path, staged, limit, repo.cancel)
                .await?
        }
        None if repo.git.is_tracked(&path, repo.cancel).await? => FileDiff {
            path,
            kind: DiffKind::Text {
                hunks: Vec::new(),
                truncated: false,
            },
        },
        None => {
            return Err(Failure::new(
                Code::Git(GitErrorKind::PathNotFound),
                format!("`{path}` is neither tracked nor changed"),
            ));
        }
    };
    Ok(diff_reply(diff))
}

/// The path as the commit has it, if it changed that file.
pub async fn changed_in(
    repo: &Repo<'_>,
    commit: &CommitSummary,
    path: RepoPath,
) -> Result<RepoPath, Failure> {
    let changed = repo.git.commit_files(&commit.id, repo.cancel).await?;
    let parsed: Vec<RepoPath> = changed
        .files
        .iter()
        .filter_map(|f| RepoPath::parse(&f.path).ok())
        .collect();
    let spelled = parsed
        .iter()
        .find(|p| p.as_str() == path.as_str())
        .or_else(|| parsed.iter().find(|p| **p == path));
    Ok(match spelled {
        Some(found) => found.clone(),
        // The list was cut, so git has to say.
        None if changed.truncated => path,
        None => {
            return Err(Failure::new(
                Code::Git(GitErrorKind::PathNotFound),
                format!(
                    "`{path}` is not among the files that {} changed",
                    short(&commit.id)
                ),
            ));
        }
    })
}

/// What a commit changed in one file, compared with its first parent.
async fn commit_diff(repo: &Repo<'_>, path: &str, commit: &str, limit: usize) -> Answer {
    let path = parse_path(path)?;
    let commit = find_commit(repo, commit).await?;
    let path = changed_in(repo, &commit, path).await?;
    let limit = (limit != 0).then_some(limit);
    let diff = repo
        .git
        .commit_file_diff(&commit.id, &path, limit, repo.cancel)
        .await?;
    Ok(diff_reply(diff))
}

fn diff_reply(diff: FileDiff) -> Box<dyn Reply> {
    reply(diff, |d| match &d.kind {
        DiffKind::Binary {
            old_size,
            new_size,
            is_lfs,
        } => {
            let size = |s: &Option<u64>| s.map_or_else(|| "none".to_owned(), |b| b.to_string());
            format!(
                "Binary file{}: {} -> {} bytes",
                if *is_lfs { " (LFS)" } else { "" },
                size(old_size),
                size(new_size)
            )
        }
        DiffKind::Text { hunks, truncated } => {
            if hunks.is_empty() {
                return "No changes".to_owned();
            }
            let mut out = Vec::new();
            for h in hunks {
                out.push(clean(&h.header));
                for l in &h.lines {
                    let mark = match l.kind {
                        LineKind::Context => " ",
                        LineKind::Added => "+",
                        LineKind::Deleted => "-",
                        LineKind::NoNewline => "",
                    };
                    out.push(format!("{mark}{}", clean(l.text.trim_end_matches('\r'))));
                }
            }
            if *truncated {
                out.push("Cut; use --limit 0 for all".to_owned());
            }
            out.join("\n")
        }
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    id: String,
    parents: Vec<String>,
    author: String,
    /// Committer time, unix seconds.
    time: i64,
    /// The same as RFC 3339, in UTC.
    date: Option<String>,
    summary: String,
    /// The message after its first line; only when it was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

impl Commit {
    fn new(c: CommitSummary, body: Option<String>) -> Commit {
        Commit {
            id: c.id,
            parents: c.parents,
            author: c.author_name,
            time: c.time,
            date: DateTime::from_timestamp(c.time, 0).map(|d| d.to_rfc3339()),
            summary: c.summary,
            body,
        }
    }

    /// One line, and the rest of the message below it.
    fn text(&self) -> String {
        let mut out = format!(
            "{} {} ({})",
            short(&self.id),
            clean(&self.summary),
            clean(&self.author)
        );
        for line in self.body.iter().flat_map(|b| b.lines()) {
            let _ = write!(out, "\n    {}", clean(line));
        }
        out
    }
}

fn short(id: &str) -> &str {
    id.get(..SHORT_ID).unwrap_or(id)
}

pub async fn find_commit(repo: &Repo<'_>, name: &str) -> Result<CommitSummary, Failure> {
    let root = repo.git.root().to_path_buf();
    let name = name.to_owned();
    blocking(move || {
        if name == "HEAD" && barrage_git::head_oid(&root)?.is_none() {
            return Err(Failure::new(
                Code::NoCommits,
                "the current branch has no commits yet",
            ));
        }
        Ok(barrage_git::find_commit(&root, &name)?)
    })
    .await?
}

#[derive(Serialize)]
struct Show {
    #[serde(flatten)]
    commit: Commit,
    /// Against the first parent.
    files: Vec<CommitFile>,
    /// It changed more files.
    truncated: bool,
}

async fn show(repo: &Repo<'_>, name: &str, limit: usize) -> Answer {
    let found = find_commit(repo, name).await?;
    let root = repo.git.root().to_path_buf();
    let id = found.id.clone();
    let body = blocking(move || barrage_git::commit_body(&root, &id)).await??;
    let mut changed = repo.git.commit_files(&found.id, repo.cancel).await?;
    let truncated = changed.truncated || changed.files.len() > limit;
    changed.files.truncate(limit);
    Ok(reply(
        Show {
            commit: Commit::new(found, Some(body)),
            files: changed.files,
            truncated,
        },
        |s| {
            let mut out = s.commit.text();
            for f in &s.files {
                let _ = write!(out, "\n{} {}", clean(&f.status), clean(&f.path));
                if let Some(from) = &f.renamed_from {
                    let _ = write!(out, " (from {})", clean(from));
                }
            }
            if s.files.is_empty() {
                out.push_str("\nNo files changed");
            }
            if s.truncated {
                out.push_str("\nMore files follow");
            }
            out
        },
    ))
}

#[derive(Serialize)]
struct Log {
    commits: Vec<Commit>,
    /// `None` for one file whose list was cut: counting would read it whole.
    total: Option<usize>,
    /// Older commits exist.
    truncated: bool,
}

/// Which commits `log` lists.
enum Only {
    All,
    Words(String),
    File(String),
}

async fn log(repo: &Repo<'_>, only: Only, skip: usize, body: bool, limit: usize) -> Answer {
    let root = repo.git.root().to_path_buf();
    // One more than asked for tells whether there are more.
    let wanted = limit.saturating_add(1);
    let of_file = match &only {
        Only::File(path) => {
            let path = parse_path(path)?;
            let found = repo
                .git
                .file_history(&path, skip, wanted, repo.cancel)
                .await?;
            Some(found.into_iter().map(|f| f.commit).collect::<Vec<_>>())
        }
        _ => None,
    };
    let counted = match &only {
        Only::All => Some(repo.git.count_commits(repo.cancel).await?),
        _ => None,
    };
    let cancel = repo.cancel.clone();
    let (commits, total, truncated) = blocking(move || {
        let mut total = counted;
        let mut found = match (of_file, only) {
            (Some(found), _) => found,
            (None, Only::Words(text)) => {
                let tips: Vec<String> = barrage_git::head_oid(&root)?.into_iter().collect();
                let all = barrage_git::search_history(&root, &tips, &text, 0, usize::MAX, &cancel)?;
                total = Some(all.commits.len());
                all.commits.into_iter().skip(skip).take(wanted).collect()
            }
            _ => barrage_git::history(&root, "HEAD", skip, wanted)?,
        };
        let truncated = found.len() > limit;
        if !truncated && (skip == 0 || !found.is_empty()) {
            total = Some(skip + found.len());
        }
        found.truncate(limit);
        let commits = found
            .into_iter()
            .map(|c| {
                let text = body
                    .then(|| barrage_git::commit_body(&root, &c.id))
                    .transpose()?;
                Ok(Commit::new(c, text))
            })
            .collect::<Result<Vec<_>, GitError>>()?;
        Ok::<_, GitError>((commits, total, truncated))
    })
    .await??;
    let log = Log {
        commits,
        total,
        truncated,
    };
    Ok(reply(log, |l| {
        let mut out: Vec<String> = l.commits.iter().map(Commit::text).collect();
        if out.is_empty() {
            out.push("No commits".to_owned());
        }
        if l.truncated {
            let all = l.total.map(|n| format!(" of {n}")).unwrap_or_default();
            let shown = l.commits.len();
            out.push(format!(
                "{shown}{all} shown; use --limit or --skip for more"
            ));
        }
        out.join("\n")
    }))
}

// ---- branches -----------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BranchInfo {
    name: String,
    /// Commit id of the tip.
    target: Option<String>,
    is_head: bool,
    upstream: Option<String>,
    ahead: u32,
    behind: u32,
    /// The upstream no longer exists on the remote.
    gone: bool,
}

#[derive(Serialize)]
struct Branches {
    branches: Vec<BranchInfo>,
    total: usize,
    truncated: bool,
}

async fn branches(repo: &Repo<'_>, remote: bool, limit: usize) -> Answer {
    let refs: Vec<RefEntry> = repo.git.refs(repo.cancel).await?;
    let under = |prefix: &'static str| {
        refs.iter().filter_map(move |r| {
            r.name
                .strip_prefix(prefix)
                .map(|n| (n.to_owned(), r.target.clone()))
        })
    };
    let mut branches: Vec<BranchInfo> = if remote {
        under("refs/remotes/")
            .map(|(name, target)| BranchInfo {
                name,
                target: Some(target),
                is_head: false,
                upstream: None,
                ahead: 0,
                behind: 0,
                gone: false,
            })
            .collect()
    } else {
        let mut tips: HashMap<String, String> = under("refs/heads/").collect();
        repo.git
            .branches(repo.cancel)
            .await?
            .into_iter()
            .map(|b| BranchInfo {
                target: tips.remove(&b.name),
                name: b.name,
                is_head: b.is_head,
                upstream: b.upstream,
                ahead: b.ahead,
                behind: b.behind,
                gone: b.gone,
            })
            .collect()
    };
    branches.sort_by(|a, b| a.name.cmp(&b.name));
    let total = branches.len();
    branches.truncate(limit);
    Ok(reply(
        Branches {
            branches,
            total,
            truncated: total > limit,
        },
        |l| {
            let mut out: Vec<String> = l
                .branches
                .iter()
                .map(|b| {
                    let mut line =
                        format!("{} {}", if b.is_head { "*" } else { " " }, clean(&b.name));
                    if let Some(u) = &b.upstream {
                        let state = if b.gone {
                            "gone".to_owned()
                        } else {
                            format!("+{} -{}", b.ahead, b.behind)
                        };
                        let _ = write!(line, " ({}, {state})", clean(u));
                    }
                    line
                })
                .collect();
            if out.is_empty() {
                out.push("No branches".to_owned());
            }
            out.join("\n") + &cut_note(l.branches.len(), l.total)
        },
    ))
}

#[derive(Serialize)]
struct OneBranch {
    branch: String,
}

async fn switch(repo: &Repo<'_>, branch: &str) -> Answer {
    repo.git.switch(branch, repo.cancel).await?;
    Ok(reply(
        OneBranch {
            branch: branch.to_owned(),
        },
        |b| format!("Switched to {}", clean(&b.branch)),
    ))
}

async fn create_branch(repo: &Repo<'_>, name: String, from: &str) -> Answer {
    if from == "HEAD" && repo.head().await?.is_none() {
        repo.require_branch().await?;
    }
    repo.git.create_branch(&name, from, repo.cancel).await?;
    Ok(reply(OneBranch { branch: name }, |b| {
        format!("Created {}", clean(&b.branch))
    }))
}

async fn delete_branch(repo: &Repo<'_>, name: String) -> Answer {
    repo.git.delete_branch(&name, repo.cancel).await?;
    Ok(reply(OneBranch { branch: name }, |b| {
        format!("Deleted {}", clean(&b.branch))
    }))
}

// ---- tags ---------------------------------------------------------------

#[derive(Serialize)]
struct OneTag {
    tag: String,
}

#[derive(Serialize)]
struct TagInfo {
    name: String,
    commit: String,
    /// Unix seconds.
    time: i64,
    /// First line of its message, or of the commit's.
    summary: String,
}

#[derive(Serialize)]
struct Tags {
    tags: Vec<TagInfo>,
    total: usize,
    truncated: bool,
}

async fn tags(repo: &Repo<'_>, limit: usize) -> Answer {
    let all = repo.git.tags(repo.cancel).await?;
    let total = all.len();
    let tags = all
        .into_iter()
        .take(limit)
        .map(|t| TagInfo {
            name: t.name,
            commit: t.commit,
            time: t.time,
            summary: t.summary,
        })
        .collect();
    Ok(reply(
        Tags {
            tags,
            total,
            truncated: total > limit,
        },
        |t| {
            if t.total == 0 {
                return "No tags".to_owned();
            }
            let mut out: Vec<String> = t
                .tags
                .iter()
                .map(|t| {
                    format!(
                        "{} {} {}",
                        clean(&t.name),
                        short(&t.commit),
                        clean(&t.summary)
                    )
                })
                .collect();
            if t.truncated {
                out.push(format!(
                    "{} of {}; use --limit 0 for all",
                    t.tags.len(),
                    t.total
                ));
            }
            out.join("\n")
        },
    ))
}

async fn create_tag(repo: &Repo<'_>, name: String, at: &str, message: Option<String>) -> Answer {
    let commit = find_commit(repo, at).await?.id;
    let made = repo
        .git
        .create_tag(&name, &commit, message.as_deref(), repo.cancel);
    made.await?;
    Ok(reply(OneTag { tag: name }, |t| {
        format!("Made the tag {} on this computer", clean(&t.tag))
    }))
}

// ---- stage, unstage, commit ---------------------------------------------

#[derive(Serialize)]
struct Touched {
    /// The paths handed to git, as git spells them.
    paths: Vec<String>,
}

fn touched(paths: &[RepoPath], text: fn(&Touched) -> String) -> Box<dyn Reply> {
    let paths = paths.iter().map(|p| p.as_str().to_owned()).collect();
    reply(Touched { paths }, text)
}

fn refuse_conflicts(changes: &[FileChange], so: &str) -> Result<(), Failure> {
    let files: Vec<AffectedFile> = changes
        .iter()
        .filter(|c| c.conflicted)
        .map(|c| AffectedFile {
            path: c.path.as_str().to_owned(),
            state: FileState::Named,
            is_new: false,
            staged: false,
        })
        .collect();
    let Some(first) = files.first() else {
        return Ok(());
    };
    let message = format!("`{}` has conflicts, {so}", first.path);
    Err(Failure {
        files,
        ..Failure::new(Code::Git(GitErrorKind::Conflicts), message)
    })
}

/// The files a stopped switch or pull left that a commit would take now.
async fn staged_left_over(repo: &Repo<'_>) -> Result<Vec<AffectedFile>, GitError> {
    if !repo.git.may_be_unfinished() {
        return Ok(Vec::new());
    }
    let changes = repo.git.status(repo.cancel).await?;
    let found = repo.git.unfinished(&changes, repo.cancel).await?;
    let mut files = found.map(|u| u.files).unwrap_or_default();
    files.retain(|f| f.staged);
    Ok(files)
}

/// A staged file that looks as if it holds a password. Never what it holds.
#[derive(Serialize)]
struct SuspectFile {
    path: String,
    /// `name`, `privateKey`, `token` or `password`.
    secret: &'static str,
    /// Where it is, from 1. `null` for a name.
    line: Option<usize>,
    #[serde(skip)]
    says: String,
}

impl From<Suspect> for SuspectFile {
    fn from(s: Suspect) -> Self {
        let what = match s.secret {
            Secret::Name => "looks like a file with passwords",
            Secret::Password => "seems to hold a password",
            Secret::PrivateKey | Secret::Token => "seems to hold a secret key",
        };
        let place = s.line.map(|l| format!(" in line {l}")).unwrap_or_default();
        Self {
            says: format!("{} {what}{place}", clean(&s.path)),
            path: s.path,
            secret: s.secret.as_str(),
            line: s.line,
        }
    }
}

/// Only a hint, so `None` when it could not be told.
async fn suspects(repo: &Repo<'_>) -> Option<Vec<SuspectFile>> {
    let found = repo.git.staged_secrets(repo.cancel).await.ok()?;
    Some(found.into_iter().map(SuspectFile::from).collect())
}

fn write_suspects(out: &mut String, suspects: Option<&[SuspectFile]>, advice: &str) {
    let Some(suspects) = suspects else {
        out.push_str("\n  The check for passwords could not run.");
        return;
    };
    for s in suspects {
        let _ = write!(out, "\n  {}. {advice}", s.says);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Staged {
    /// The paths handed to git, as git spells them.
    paths: Vec<String>,
    /// Those that are staged now, but were left by a stopped switch or pull.
    /// `null` when that could not be told.
    left_over: Option<Vec<AffectedFile>>,
    /// Staged files that look as if they hold a password, also ones that were
    /// staged before. `null` when that could not be told.
    suspects: Option<Vec<SuspectFile>>,
}

async fn stage(repo: &Repo<'_>, args: Paths) -> Answer {
    let paths: Vec<RepoPath> = if args.all {
        let changes = repo.git.status(repo.cancel).await?;
        // Staging a conflicted file declares it resolved. That takes naming it.
        refuse_conflicts(&changes, "so --all is refused")?;
        changes
            .iter()
            .filter_map(|c| Some((c, c.unstaged.as_ref()?)))
            .flat_map(|(c, kind)| {
                let from = match kind {
                    ChangeKind::Renamed { from } => Some(from),
                    _ => None,
                };
                from.into_iter().chain([&c.path])
            })
            .cloned()
            .collect()
    } else {
        parse_paths(&args.paths)?
    };
    let staged = repo.git.stage(&paths, repo.cancel).await?;
    // They are staged: nothing after this may report a failure.
    let left_over = staged_left_over(repo).await.ok();
    let suspects = suspects(repo).await;
    Ok(reply(
        Staged {
            paths: staged.iter().map(|p| p.as_str().to_owned()).collect(),
            left_over,
            suspects,
        },
        |s| {
            let mut out = format!("Staged {}", s.paths.len());
            if s.left_over.is_none() {
                out.push_str(
                    "\n  The check for files that a stopped switch or pull left could not run.",
                );
            }
            for f in s.left_over.iter().flatten() {
                let is = match f.state {
                    FileState::Unknown => "may be half a file",
                    _ => "is not your change",
                };
                let _ = write!(
                    out,
                    "\n  {} {is}: a stopped switch or pull left it ({})",
                    clean(&f.path),
                    advice(f)
                );
            }
            write_suspects(&mut out, s.suspects.as_deref(), "Unstage it if that is so.");
            out
        },
    ))
}

async fn unstage(repo: &Repo<'_>, args: Paths) -> Answer {
    let paths: Vec<RepoPath> = if args.all {
        let changes = repo.git.status(repo.cancel).await?;
        changes
            .into_iter()
            .filter(|c| c.staged.is_some())
            .map(|c| c.path)
            .collect()
    } else {
        parse_paths(&args.paths)?
    };
    let unstaged = repo.git.unstage(&paths, repo.cancel).await?;
    Ok(touched(&unstaged, |t| {
        format!("Unstaged {}", t.paths.len())
    }))
}

fn parse_paths(raw: &[String]) -> Result<Vec<RepoPath>, Failure> {
    raw.iter().map(|raw| parse_path(raw)).collect()
}

#[derive(Serialize)]
struct Committed {
    id: String,
    /// No branch is checked out, so none holds this commit. `null` if unknown.
    detached: Option<bool>,
    /// What the commit holds: everything that was staged, also by others
    /// working in this folder. `null` if it could not be read afterwards.
    files: Option<Vec<CommitFile>>,
    truncated: bool,
    /// Files of it that look as if they hold a password. `null` when that could
    /// not be told.
    suspects: Option<Vec<SuspectFile>>,
}

async fn commit(repo: &Repo<'_>, message: Message, with_left_over: bool) -> Answer {
    let message = match (message.message, message.message_file) {
        (Some(text), _) => text,
        (None, Some(file)) => {
            blocking(move || {
                std::fs::read_to_string(&file).map_err(|e| {
                    Failure::new(Code::Io, format!("cannot read `{}`: {e}", file.display()))
                })
            })
            .await??
        }
        (None, None) => String::new(), // refused below, like any empty message
    };
    // PowerShell 5.1 starts UTF-8 files with a byte order mark.
    let message = message.strip_prefix('\u{feff}').unwrap_or(&message);
    if message.trim().is_empty() {
        return Err(Failure::new(
            Code::Git(GitErrorKind::InvalidInput),
            "the commit message is empty",
        ));
    }
    // git says these two only among other text, which a warning can displace.
    let changes = repo.git.status(repo.cancel).await?;
    refuse_conflicts(&changes, "so nothing can be committed")?;
    // A merge may be concluded without changing a file.
    let merging = repo.git.git_dir().join("MERGE_HEAD").exists();
    if !merging && changes.iter().all(|c| c.staged.is_none()) {
        return Err(Failure::new(
            Code::Git(GitErrorKind::NothingToCommit),
            "nothing is staged",
        ));
    }
    if !with_left_over {
        // When it cannot be told, nothing is committed: `--with-left-over` does.
        let files = staged_left_over(repo).await?;
        if !files.is_empty() {
            let message = "the commit would contain files that a stopped switch or pull left, which would undo or repeat somebody's work";
            return Err(Failure {
                files,
                ..Failure::new(Code::LeftOverStaged, message)
            });
        }
    }
    let suspects = suspects(repo).await;
    let id = repo.git.commit(message, repo.cancel).await?;
    // The commit exists: nothing after this may report a failure.
    let files = repo.git.commit_files(&id, repo.cancel).await.ok();
    let detached = repo.git.is_detached(repo.cancel).await.ok();
    Ok(reply(
        Committed {
            id,
            detached,
            truncated: files.as_ref().is_some_and(|f| f.truncated),
            files: files.map(|f| f.files),
            suspects,
        },
        |c| {
            let mut out = format!("Committed {}", c.id);
            if c.detached == Some(true) {
                out.push_str(
                    "\nNo branch holds this commit. Keep it with `barrage branch create <name>`.",
                );
            }
            for f in c.files.iter().flatten() {
                let _ = write!(out, "\n{} {}", f.status, clean(&f.path));
            }
            write_suspects(
                &mut out,
                c.suspects.as_deref(),
                "Do not push it if that is so: once pushed, it must be replaced, not only deleted.",
            );
            out
        },
    ))
}

#[derive(Serialize)]
struct TakenBack {
    /// The commit that is no longer there.
    id: String,
    /// Its whole message, for the next try.
    message: String,
}

async fn undo_commit(repo: &Repo<'_>) -> Answer {
    let id = find_commit(repo, "HEAD").await?.id;
    let message = repo.git.undo_commit(&id, repo.cancel).await?.message;
    Ok(reply(TakenBack { id, message }, |t| {
        format!(
            "Took back {}. Its files are staged.\nIts message was: {}",
            short(&t.id),
            clean(t.message.lines().next().unwrap_or_default())
        )
    }))
}

#[derive(Serialize)]
struct Reverted {
    /// The new commit.
    id: String,
    /// The one it undoes.
    reverts: String,
    files: Vec<String>,
}

async fn revert(repo: &Repo<'_>, name: &str) -> Answer {
    let reverts = find_commit(repo, name).await?.id;
    let plan = repo.git.revert_plan(&reverts, repo.cancel).await?;
    let id = repo.git.revert(&reverts, &plan.head, repo.cancel).await?;
    Ok(reply(
        Reverted {
            id,
            reverts,
            files: plan.files,
        },
        |r| {
            let mut out = format!("{} undoes {}", short(&r.id), short(&r.reverts));
            for path in &r.files {
                let _ = write!(out, "\n{}", clean(path));
            }
            out
        },
    ))
}

#[derive(Serialize)]
struct Resolved {
    path: String,
    /// `mine` or `theirs`.
    used: String,
    /// Files that still have a conflict.
    left: usize,
}

async fn resolve(repo: &Repo<'_>, path: &str, side: &str) -> Answer {
    let path = parse_path(path)?;
    let which = if side == "mine" {
        Side::Mine
    } else {
        Side::Theirs
    };
    repo.git.take_version(&path, which, repo.cancel).await.0?;
    let changes = repo.git.status(repo.cancel).await?;
    Ok(reply(
        Resolved {
            path: path.as_str().to_owned(),
            used: side.to_owned(),
            left: changes.iter().filter(|c| c.conflicted).count(),
        },
        |r| {
            let path = clean(&r.path);
            match r.left {
                0 => format!("{path} is solved. `barrage commit` finishes the merge."),
                n => format!("{path} is solved. Files with a conflict: {n}"),
            }
        },
    ))
}

// ---- network ------------------------------------------------------------

#[derive(Serialize)]
struct Fetched {
    remote: &'static str,
}

async fn fetch(repo: &Repo<'_>) -> Answer {
    repo.git
        .fetch(repo.cancel)
        .await
        .map_err(Failure::from_network)?;
    Ok(reply(Fetched { remote: "origin" }, |f| {
        format!("Fetched {}", f.remote)
    }))
}

#[derive(Serialize)]
struct Pulled {
    branch: String,
    before: Option<String>,
    after: Option<String>,
    updated: bool,
}

async fn pull(repo: &Repo<'_>) -> Answer {
    let before = repo.head().await?;
    // A clone of a repository that was empty has a branch without commits. It
    // is not listed, and the pull itself looks for its upstream.
    if before.is_some() {
        let branch = repo.require_branch().await?;
        if branch.upstream.is_none() {
            return Err(Failure::new(
                Code::Git(GitErrorKind::NoUpstream),
                format!("`{}` has no upstream to pull from", branch.name),
            ));
        }
    }
    repo.git
        .pull(repo.cancel)
        .await
        .map_err(Failure::from_network)?;
    // The pull is done: failing to read the new tip must not hide that.
    let after = repo.head().await.unwrap_or(None);
    let branch = repo.current_branch().await.unwrap_or(None);
    Ok(reply(
        Pulled {
            branch: branch.map(|b| b.name).unwrap_or_default(),
            updated: before != after,
            before,
            after,
        },
        |p| {
            if p.updated {
                format!("Updated {}", clean(&p.branch))
            } else {
                format!("{} is up to date", clean(&p.branch))
            }
        },
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Combined {
    /// The new tip of the branch; `null` when this only shows what would happen.
    commit: Option<String>,
    branch: String,
    /// `origin/main`
    from: String,
    ours: String,
    /// The id for --write.
    theirs: String,
    ours_count: usize,
    theirs_count: usize,
    /// The newest ones that come.
    commits: Vec<Commit>,
    /// Files that change in the folder. Empty while a version is not chosen.
    files: Vec<String>,
    /// Changed on both sides, and no version is chosen.
    both: Vec<OnBoth>,
    /// `false` when choosing versions cannot solve `both`.
    choosable: bool,
    /// Files with changes that are not committed, which would have to change.
    in_the_way: Vec<OnBoth>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OnBoth {
    path: String,
    /// How it is written here, when only that differs.
    #[serde(skip_serializing_if = "Option::is_none")]
    yours: Option<String>,
    /// Who changed it last on the other side; empty when that is not known.
    author: String,
}

impl From<ChangedOnBoth> for OnBoth {
    fn from(f: ChangedOnBoth) -> Self {
        OnBoth {
            path: f.path,
            yours: f.yours,
            author: f.author_name,
        }
    }
}

/// The version that stays for each named file.
fn sides(mine: &[String], theirs: &[String]) -> Result<BTreeMap<String, Side>, Failure> {
    let mut out = BTreeMap::new();
    let named = mine.iter().map(|path| (path, Side::Mine));
    for (path, side) in named.chain(theirs.iter().map(|path| (path, Side::Theirs))) {
        let path = parse_path(path)?.as_str().to_owned();
        if out.get(&path).is_some_and(|other| *other != side) {
            return Err(Failure::new(
                Code::Usage,
                format!("`{path}` has both --mine and --theirs"),
            ));
        }
        out.insert(path, side);
    }
    Ok(out)
}

async fn combine(
    repo: &Repo<'_>,
    from: Option<&str>,
    choices: &BTreeMap<String, Side>,
    write: Option<String>,
) -> Answer {
    let look = async |choices: &BTreeMap<String, Side>| {
        repo.git.preview_choosing(from, choices, repo.cancel).await
    };
    let mut plan = look(&BTreeMap::new()).await?;
    if let Some(path) = choices
        .keys()
        .find(|p| plan.both.iter().all(|f| f.path != **p))
    {
        return Err(Failure::new(
            Code::Git(GitErrorKind::InvalidInput),
            format!("`{path}` was not changed on both sides: there is no version to choose"),
        ));
    }
    let mut commit = None;
    if let Some(id) = write {
        if id.len() < SHORT_ID || !plan.theirs.starts_with(&id) {
            return Err(Failure::new(
                Code::Git(GitErrorKind::InvalidInput),
                format!(
                    "`{}` is at {} now, not at `{id}`. Look at the preview again",
                    plan.upstream,
                    short(&plan.theirs)
                ),
            ));
        }
        let open: Vec<&str> = plan
            .both
            .iter()
            .map(|f| f.path.as_str())
            .filter(|path| !choices.contains_key(*path))
            .collect();
        if plan.choosable && !open.is_empty() {
            return Err(Failure::new(
                Code::Git(GitErrorKind::Conflicts),
                format!(
                    "changed on both sides, and no version is chosen: {}",
                    open.join(", ")
                ),
            ));
        }
        if !choices.is_empty() {
            plan = look(choices).await?;
        }
        let (ours, theirs) = (&plan.ours, &plan.theirs);
        let made = match from {
            Some(from) => {
                let work = repo
                    .git
                    .update_from(from, ours, theirs, choices, repo.cancel);
                work.await
            }
            None => {
                let work = repo
                    .git
                    .combine_choosing(ours, theirs, choices, repo.cancel);
                work.await
            }
        };
        commit = Some(made.map_err(Failure::from_network)?);
    } else if !choices.is_empty() {
        let chosen = look(choices).await?;
        // While one is missing, only those that are still to be chosen are named.
        plan.both.retain(|f| !choices.contains_key(&f.path));
        if plan.both.is_empty() {
            plan = chosen;
        }
    }
    Ok(reply(
        Combined {
            commit,
            branch: plan.branch,
            from: plan.upstream,
            ours: plan.ours,
            theirs: plan.theirs,
            ours_count: plan.ours_count,
            theirs_count: plan.theirs_count,
            commits: plan
                .commits
                .into_iter()
                .map(|c| Commit::new(c, None))
                .collect(),
            files: plan.files,
            both: plan.both.into_iter().map(Into::into).collect(),
            choosable: plan.choosable,
            in_the_way: plan.in_the_way.into_iter().map(Into::into).collect(),
        },
        combined_text,
    ))
}

fn combined_text(c: &Combined) -> String {
    let (branch, from) = (clean(&c.branch), clean(&c.from));
    if let Some(id) = &c.commit {
        return format!(
            "{branch} is at {} now, with {} new commits of {from}. Nothing is pushed.",
            short(id),
            c.theirs_count
        );
    }
    let mut out = format!(
        "Nothing has changed yet. {branch} has {} commits of its own, {from} has {} new ones.",
        c.ours_count, c.theirs_count
    );
    for commit in &c.commits {
        let _ = write!(out, "\n  {}", commit.text());
    }
    if c.commits.len() < c.theirs_count {
        let _ = write!(
            out,
            "\n  and {} older ones",
            c.theirs_count - c.commits.len()
        );
    }
    let mut list = |title: &str, files: &[OnBoth]| {
        if !files.is_empty() {
            let _ = write!(out, "\n{title}");
        }
        for f in files {
            let _ = write!(out, "\n  {}", clean(&f.path));
            if let Some(yours) = &f.yours {
                let _ = write!(out, ", here {}", clean(yours));
            }
            if !f.author.is_empty() {
                let _ = write!(out, " ({})", clean(&f.author));
            }
        }
    };
    list("Changed on both sides:", &c.both);
    list("In the way, changed here and not committed:", &c.in_the_way);
    if !c.files.is_empty() {
        out.push_str("\nFiles that change:");
        for path in &c.files {
            let _ = write!(out, "\n  {}", clean(path));
        }
    }
    if !c.both.is_empty() {
        out.push_str(if c.choosable {
            "\nChoose a version for each: --mine <path> or --theirs <path>."
        } else {
            "\nChoosing a version does not solve this. A person has to look at these files."
        });
    } else if c.in_the_way.is_empty() {
        let _ = write!(
            out,
            "\nThe same command with --write {} does it.",
            short(&c.theirs)
        );
    }
    out
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Pushed {
    branch: String,
    remote: &'static str,
    upstream_set: bool,
}

async fn push(repo: &Repo<'_>, branch: Option<String>, set_upstream: bool) -> Answer {
    let branch = match branch {
        Some(name) => name,
        None => repo.require_branch().await?.name,
    };
    repo.git
        .push(&branch, set_upstream, repo.cancel)
        .await
        .map_err(Failure::from_push)?;
    Ok(reply(
        Pushed {
            branch,
            remote: "origin",
            upstream_set: set_upstream,
        },
        |p| format!("Pushed {} to {}", clean(&p.branch), p.remote),
    ))
}
