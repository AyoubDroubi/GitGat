//! One Barrage operation at a time, across processes.
//!
//! The desktop app keeps its busy slots in memory, which another process
//! cannot see. These slots are operating-system file locks in the git
//! directory, so two `barrage` processes (and the app, once it takes them)
//! exclude each other. The system releases them when the process ends, however
//! it ends, so a crash never leaves a repository blocked. They are advisory:
//! git itself does not know them and still guards its index with `index.lock`.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io,
    path::PathBuf,
};

use crate::GitCli;

/// What an operation excludes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationSlot {
    /// Writes the index, the checked-out files or the branches. One per
    /// worktree.
    Worktree,
    /// Talks to the remote. One per repository, shared by linked worktrees.
    /// An operation that needs both takes this one first.
    Network,
}

/// Holds a slot until dropped.
#[derive(Debug)]
pub struct OperationGuard {
    _file: File,
}

#[derive(Debug, thiserror::Error)]
pub enum OperationError {
    #[error("{}", match .0 {
        OperationSlot::Worktree => "another Barrage operation is changing this working tree",
        OperationSlot::Network => "another Barrage sync is running in this repository",
    })]
    Busy(OperationSlot),
    #[error("cannot lock `{}`: {source}", .file.display())]
    Io { file: PathBuf, source: io::Error },
}

impl GitCli {
    /// Takes `slot`, or fails at once with [`OperationError::Busy`]. Never
    /// waits. The (empty) lock file stays behind; only the lock on it counts.
    pub fn begin_operation(&self, slot: OperationSlot) -> Result<OperationGuard, OperationError> {
        let file = match slot {
            OperationSlot::Worktree => self.git_dir().join("barrage-worktree.lock"),
            OperationSlot::Network => self.common_dir().join("barrage-network.lock"),
        };
        let io_error = |source| OperationError::Io {
            file: file.clone(),
            source,
        };
        let handle = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&file)
            .map_err(io_error)?;
        match handle.try_lock() {
            Ok(()) => Ok(OperationGuard { _file: handle }),
            Err(TryLockError::WouldBlock) => Err(OperationError::Busy(slot)),
            Err(TryLockError::Error(source)) => Err(io_error(source)),
        }
    }
}
