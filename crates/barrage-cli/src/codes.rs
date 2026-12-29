//! Every error the program can report, with its exit code and advice.

use barrage_git::{AffectedFile, GitError, GitErrorKind, OperationError};
use barrage_unreal::CompareError;

/// Exit codes (spec section 5).
pub const FAILED: u8 = 1;
pub const USAGE: u8 = 2;
pub const REFUSED: u8 = 3;
pub const NETWORK: u8 = 4;

pub const EXIT_CODES: [(u8, &str); 5] = [
    (0, "done"),
    (FAILED, "failed"),
    (USAGE, "wrong usage"),
    (REFUSED, "refused by a safety rule"),
    (NETWORK, "network or service unavailable"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Git(GitErrorKind),
    Usage,
    Busy,
    NoCommits,
    NoRemote,
    LeftOverStaged,
    AlreadyExists,
    RemoteTimeout,
    OneVersion,
    NoProject,
    DiffInPath,
    EngineNotFound,
    EngineNotTrusted,
    EditorNotStarted,
    NotLinked,
    SignInNeeded,
    Locked,
    LockElsewhere,
    TakenInGate,
    UnmergedWork,
    OldCopy,
    NotProtected,
    LocksChanged,
    LockRefused,
    LocksUnavailable,
    OutcomeUnknown,
    Io,
    Internal,
}

impl Code {
    /// Every code this program can report.
    pub fn all() -> impl Iterator<Item = Code> {
        GitErrorKind::ALL
            .iter()
            // Only what the window alone can do fails this way.
            .filter(|k| {
                !matches!(
                    k,
                    GitErrorKind::UntrackedDiscard | GitErrorKind::DiffChanged
                )
            })
            .map(|k| Code::Git(*k))
            .chain([
                Code::Usage,
                Code::Busy,
                Code::NoCommits,
                Code::NoRemote,
                Code::LeftOverStaged,
                Code::AlreadyExists,
                Code::RemoteTimeout,
                Code::OneVersion,
                Code::NoProject,
                Code::DiffInPath,
                Code::EngineNotFound,
                Code::EngineNotTrusted,
                Code::EditorNotStarted,
                Code::NotLinked,
                Code::SignInNeeded,
                Code::Locked,
                Code::LockElsewhere,
                Code::TakenInGate,
                Code::UnmergedWork,
                Code::OldCopy,
                Code::NotProtected,
                Code::LocksChanged,
                Code::LockRefused,
                Code::LocksUnavailable,
                Code::OutcomeUnknown,
                Code::Io,
                Code::Internal,
            ])
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Code::Git(kind) => kind.as_str(),
            Code::Usage => "usage",
            Code::Busy => "busy",
            Code::NoCommits => "no_commits",
            Code::NoRemote => "no_remote",
            Code::LeftOverStaged => "left_over_staged",
            Code::AlreadyExists => "already_exists",
            Code::RemoteTimeout => "remote_timeout",
            Code::OneVersion => "one_version",
            Code::NoProject => "no_project",
            Code::DiffInPath => "diff_in_path",
            Code::EngineNotFound => "engine_not_found",
            Code::EngineNotTrusted => "engine_not_trusted",
            Code::EditorNotStarted => "editor_not_started",
            Code::NotLinked => "not_linked",
            Code::SignInNeeded => "sign_in_needed",
            Code::Locked => "locked",
            Code::LockElsewhere => "lock_elsewhere",
            Code::TakenInGate => "taken_in_gate",
            Code::UnmergedWork => "unmerged_work",
            Code::OldCopy => "old_copy",
            Code::NotProtected => "not_protected",
            Code::LocksChanged => "locks_changed",
            Code::LockRefused => "lock_refused",
            Code::LocksUnavailable => "locks_unavailable",
            Code::OutcomeUnknown => "outcome_unknown",
            Code::Io => "io",
            Code::Internal => "internal",
        }
    }

    /// Only the lock commands report it, which `describe` leaves out as long as
    /// they work for nobody.
    pub fn is_hidden(self) -> bool {
        matches!(
            self,
            Code::NotLinked
                | Code::SignInNeeded
                | Code::Locked
                | Code::LockElsewhere
                | Code::TakenInGate
                | Code::UnmergedWork
                | Code::OldCopy
                | Code::NotProtected
                | Code::LocksChanged
                | Code::LockRefused
                | Code::LocksUnavailable
                | Code::OutcomeUnknown
        )
    }

    pub fn exit(self) -> u8 {
        use GitErrorKind::*;
        match self {
            Code::Usage | Code::Git(InvalidInput | InvalidRefName) => USAGE,
            Code::Busy
            | Code::LeftOverStaged
            | Code::AlreadyExists
            | Code::Locked
            | Code::LockElsewhere
            | Code::TakenInGate
            | Code::UnmergedWork
            | Code::OldCopy
            | Code::Git(
                DirtyWorktree
                | WouldOverwrite
                | UntrackedDiscard
                | Conflicts
                | BranchInUse
                | BranchCaseMismatch
                | PartlyUpdated
                | UnreferencedCommits
                | NestedRepository
                | LfsNotSetUp
                | NotFullyMerged
                | Diverged
                | RejectedNonFastForward
                | AttributesOverridden,
            ) => REFUSED,
            Code::RemoteTimeout
            | Code::LocksUnavailable
            | Code::OutcomeUnknown
            | Code::Git(RemoteUnavailable | LfsDownload) => NETWORK,
            _ => FAILED,
        }
    }

    /// What to do about it.
    pub fn hint(self) -> &'static str {
        use GitErrorKind::*;
        match self {
            Code::Usage => "Run `barrage describe` for every command and argument.",
            Code::Busy => "Wait for the other operation to finish, then run the command again.",
            Code::NoCommits => {
                "Run `barrage pull` if the remote has commits already. Commit something first only if it has none."
            }
            Code::NoRemote => "Add a remote named origin to the repository.",
            Code::LeftOverStaged => {
                "Take each of `files` out with `barrage unstage <file>`, then commit your own work. Only a person may decide to commit them, with --with-left-over."
            }
            Code::AlreadyExists => {
                "Barrage never replaces a file. Read the one that is there and add only the lines that are missing."
            }
            Code::RemoteTimeout => "The remote did not finish in time. Try again later.",
            Code::OneVersion => {
                "A file that is new, deleted or empty on one side has nothing to be compared with. `barrage status` or `barrage show <id>` says how it changed."
            }
            Code::NoProject => {
                "The asset has to lie below a folder with a .uproject file. With --json the two versions are written without one."
            }
            Code::DiffInPath => {
                "Unreal misreads a folder with `-diff` in its name. A person renames it, or compares in another clone. With --json the two versions are written anyway."
            }
            Code::EngineNotFound => {
                "A person installs that version from the Epic Games Launcher. An engine folder that was added in the settings of Barrage Gate is not known here. With --json the two versions are written without an engine."
            }
            Code::EngineNotTrusted => {
                "Only the repository names this engine, so it was not started. A person who trusts it opens the project with it once, which registers it on this computer."
            }
            Code::EditorNotStarted => {
                "The message says why. A person checks that the project opens in Unreal Editor."
            }
            Code::NotLinked => {
                "This repository has no lock service. Work as usual, and agree with the others who changes which file."
            }
            Code::SignInNeeded => {
                "A person signs in once in Barrage Gate. `barrage` never asks for a sign-in."
            }
            Code::Locked => {
                "Do not change these files. Ask the person who holds them, or work on others. `barrage locks` lists every lock."
            }
            Code::LockElsewhere => {
                "The work may be on that computer only. Give the lock back there, or run `barrage lock` here to move it here, once the work is pushed."
            }
            Code::TakenInGate => {
                "A person may be working under this lock. Ask them first, then add --taken-in-gate."
            }
            Code::UnmergedWork => {
                "The next person would start from the version without your changes. Get them merged first. Only a person may decide to give the lock back earlier, with --before-merge."
            }
            Code::OldCopy => {
                "Run `barrage pull` first, on another branch bring it up to date with the default branch, then lock again. Work on an old copy could not be merged."
            }
            Code::NotProtected => {
                "Leave these files out: anybody may change them. `barrage rules` lists what is protected."
            }
            Code::LocksChanged => {
                "Somebody took or gave back one of these locks meanwhile. Look at `barrage locks`, then decide again."
            }
            Code::LockRefused => {
                "The message says why. The same command again gives the same answer."
            }
            Code::LocksUnavailable => {
                "Nothing was changed. Try again later, and do not change protected files until then."
            }
            Code::OutcomeUnknown => {
                "Run the same command again: that is safe, and settles it. Do not change the files before."
            }
            Code::Io => "Check that the file exists and can be read or written.",
            Code::Internal => "This is a bug in barrage. Check `barrage status` before you go on.",
            Code::Git(kind) => match kind {
                Cancelled => {
                    "It was stopped before it finished. Run `barrage status` to see where things stand, then run it again if it is still wanted."
                }
                Timeout => "git did not finish in time. Run `barrage status`, then try again.",
                Interrupted => {
                    "The operation stopped half way. Run `barrage status` to see where things stand. If git reports an `index.lock` and no git program is running, a person has to remove it."
                }
                Process => {
                    "git refused, and its message says why. Change what it names; the same command again gives the same answer."
                }
                GitMissing => "Install Git 2.45 or newer and make sure `git` is on the PATH.",
                GitTooOld => "Update Git.",
                NotARepository => "Use --repo with a folder inside a Git working tree.",
                UnsupportedRepository => {
                    "Barrage cannot be used with this repository. Use Git itself."
                }
                NestedRepository => {
                    "Stage the other files by name. A person decides about the folder: list it in .gitignore, add it as a submodule, or remove its own `.git`."
                }
                LfsNotSetUp => {
                    "Install Git LFS if it is missing, run `git lfs install --local` in the repository, then run the same command again. Never work around it: the files would stay in the history for everyone, or never reach the others."
                }
                LfsNotOnServer => {
                    "Nobody sent this version, or the server dropped it. Ask the person who made the commit to push it again with `git lfs push --all origin`."
                }
                LfsDownload => "Check the network, then run the same command again.",
                TempWrite => {
                    "Check the free space on the drive of the repository, and whether its `.git` folder can be written."
                }
                DirtyWorktree => {
                    "Look at each changed file. Commit only what is your own work; ask a person about the rest."
                }
                WouldOverwrite => {
                    "Files here would be lost, also ignored ones. Move them away, or commit them if they are your own work. Never commit files that a pull left behind when it stopped half way."
                }
                BranchCaseMismatch => {
                    "Use the exact name. `barrage branches` and `barrage branches --remote` list them. For a new branch, choose a name that differs in more than case."
                }
                FilesInUse => {
                    "Do not commit these files. Ask the person to close the program that has them open. Then put each of `files` in order by its `state`: for `previous`, `incoming` and `missing`, first run `barrage unstage <file>` if `staged` is true, then `git restore -- <file>`, or delete the file if `isNew` is true; leave `inUse` alone; `unknown` may be somebody's work, so a person has to look at it first. Then run the same command again."
                }
                PartlyUpdated => {
                    "Do not commit these files: that would undo or repeat somebody's work. Put each of `files` in order by its `state`: for `previous`, `incoming` and `missing`, first run `barrage unstage <file>` if `staged` is true, then `git restore -- <file>`, or delete the file if `isNew` is true; `unknown` may be somebody's work, so a person has to look at it first. Then run the same command again. `barrage status` lists what is left under `unfinished`."
                }
                DetachedHead => "No branch is checked out. Switch to one, or name a branch.",
                UnreferencedCommits => {
                    "Keep them first: `barrage branch create <name>` makes a branch at this commit. Then switch."
                }
                NoUpstream => "Run `barrage push --set-upstream` first.",
                UntrackedDiscard => "Untracked files are never deleted.",
                Conflicts => {
                    "Two people changed the same file. A person decides which version stays: `barrage resolve <path> --use mine` or `--use theirs` takes one whole. A file put right by hand is staged by name. In `barrage combine` it is `--mine <path>` or `--theirs <path>`."
                }
                NothingToCommit => "Stage something first with `barrage stage`.",
                IdentityUnknown => "Set `user.name` and `user.email` in the Git configuration.",
                IndexLocked => {
                    "Another Git program is using this repository. Wait and try again. If none is running, a person has to remove the `index.lock` it left behind."
                }
                RefLocked => {
                    "Another Git program is using this repository. Wait and try again. If none is running, a person has to remove the file that the message names."
                }
                PathNotFound => {
                    "Paths start at the root of the repository. Copy them from `barrage status`."
                }
                CommitNotFound => {
                    "Use an id from `barrage log`, whole or its first characters, or the name of a branch."
                }
                DiffChanged => "The file changed meanwhile. Read its changes again.",
                PathTooLong => {
                    "A person decides whether this repository may have long paths: `git config core.longpaths true`. Then run the same command again."
                }
                InvalidRefName => "Check the name. `barrage branches` lists the ones that exist.",
                InvalidInput => {
                    "The message says what does not fit. Paths start at the root of the repository, use `/` and never `..`."
                }
                BranchNotFound => {
                    "`barrage branches` and `barrage branches --remote` list the ones that exist."
                }
                BranchExists => "Choose another name, or switch to the existing branch.",
                BranchInUse => {
                    "The branch is checked out, here or in another worktree. Switch away from it first."
                }
                NotFullyMerged => "Merge the branch first. Barrage never deletes unmerged work.",
                Diverged => {
                    "`barrage pull` only fast-forwards. `barrage combine` shows what joining both sides would do. Show that to a person, who decides."
                }
                RejectedNonFastForward => {
                    "The remote has newer commits. Run `barrage pull` first. Barrage never forces a push."
                }
                RemoteRejected => {
                    "The server refused, probably by a branch policy. Push another branch and open a pull request."
                }
                AuthenticationFailed => {
                    "Sign in once with Git itself, outside barrage. It never asks for credentials."
                }
                RemoteUnavailable => "Check the network and the address of origin, then try again.",
                BrokenHead => "The repository is damaged. A person has to look at it.",
                NoDefaultBranch => {
                    "Run `git remote set-head origin --auto` once, so that the protection rules can be read."
                }
                AttributesOverridden => {
                    "A local `info/attributes` file could hide protection. A person has to remove its rules."
                }
                AttributesUnreadable => {
                    "The local `info/attributes` file cannot be read, so protection is unknown."
                }
                Parse => {
                    "git answered in a way barrage does not understand, and nothing was assumed. Run `barrage doctor` to see which Git is used."
                }
                Gix => {
                    "The data of the repository could not be read. Run `barrage doctor`. If it finds nothing, a person runs `git fsck`."
                }
            },
        }
    }
}

/// A failed command.
#[derive(Debug)]
pub struct Failure {
    pub code: Code,
    pub message: String,
    /// All the files it is about. The message names only some.
    pub files: Vec<AffectedFile>,
}

impl Failure {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            files: Vec::new(),
        }
    }

    /// For commands that talk to the remote: running out of time there is a
    /// network problem, also when it stopped a pull half way.
    pub fn from_network(e: GitError) -> Self {
        use barrage_process::ProcessError::Timeout;
        match &e {
            GitError::Process(Timeout { .. })
            | GitError::Interrupted {
                source: Timeout { .. },
                ..
            } => Self::new(Code::RemoteTimeout, e.user_message()),
            _ => e.into(),
        }
    }

    /// For a push: when it was stopped, the server may have taken it before.
    pub fn from_push(e: GitError) -> Self {
        let mut failure = Self::from_network(e);
        if matches!(
            failure.code,
            Code::RemoteTimeout | Code::Git(GitErrorKind::Cancelled)
        ) {
            failure.message = format!(
                "The push was stopped before the server answered, and the server may have it already. Run `barrage fetch` to see. ({})",
                failure.message
            );
        }
        failure
    }
}

impl From<GitError> for Failure {
    fn from(e: GitError) -> Self {
        Self {
            files: e.files().to_vec(),
            ..Self::new(Code::Git(e.kind()), e.user_message())
        }
    }
}

impl From<CompareError> for Failure {
    fn from(e: CompareError) -> Self {
        let code = match e {
            // It may have been downloading.
            CompareError::Git(e) => return Self::from_network(e),
            CompareError::NotAnAsset => Code::Usage,
            CompareError::OneVersion => Code::OneVersion,
            CompareError::NoProject => Code::NoProject,
            CompareError::DiffInPath { .. } => Code::DiffInPath,
            CompareError::EngineNotFound { .. } | CompareError::NotAnEngine => Code::EngineNotFound,
            CompareError::EngineNotTrusted { .. } => Code::EngineNotTrusted,
            CompareError::NotStarted(_) => Code::EditorNotStarted,
        };
        Self::new(code, e.to_string())
    }
}

impl From<OperationError> for Failure {
    fn from(e: OperationError) -> Self {
        let code = match e {
            OperationError::Busy(_) => Code::Busy,
            OperationError::Io { .. } => Code::Io,
        };
        Self::new(code, e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use barrage_process::ProcessError;

    use super::*;

    #[test]
    fn running_out_of_time_with_the_remote_is_a_network_problem() {
        let timeout = || ProcessError::Timeout {
            after: Duration::from_secs(1),
        };
        let half_way = GitError::Interrupted {
            operation: "pull",
            index_lock_left: false,
            source: timeout(),
        };
        for e in [GitError::Process(timeout()), half_way] {
            let code = Failure::from_network(e).code;
            assert_eq!((code.as_str(), code.exit()), ("remote_timeout", NETWORK));
        }
        let cancelled = GitError::Process(ProcessError::Cancelled);
        assert_eq!(Failure::from_network(cancelled).code.as_str(), "cancelled");
        // The same timeout in a local command says nothing about the remote.
        let local = Failure::from(GitError::Process(timeout()));
        assert_eq!(local.code.as_str(), "timeout");
    }

    #[test]
    fn a_stopped_push_may_have_arrived() {
        let may_be_there = |e: GitError| {
            let failure = Failure::from_push(e);
            (
                failure.code.as_str(),
                failure.message.contains("may have it already"),
            )
        };
        let after = Duration::from_secs(1);
        let timeout = GitError::Process(ProcessError::Timeout { after });
        assert_eq!(may_be_there(timeout), ("remote_timeout", true));
        let cancelled = GitError::Process(ProcessError::Cancelled);
        assert_eq!(may_be_there(cancelled), ("cancelled", true));
        // The server answered this one.
        let refused = GitError::Process(ProcessError::Failed {
            what: "git push".to_owned(),
            code: 1,
            stderr: " ! [rejected] main -> main (fetch first)".to_owned(),
        });
        assert_eq!(may_be_there(refused), ("rejected_non_fast_forward", false));
    }

    #[test]
    fn codes_are_unique_and_exit_as_described() {
        let mut names = std::collections::HashSet::new();
        for code in Code::all() {
            assert!(names.insert(code.as_str()), "{code:?}");
            assert!(!code.hint().is_empty());
            assert!(EXIT_CODES[1..].iter().any(|(n, _)| *n == code.exit()));
        }
    }
}
