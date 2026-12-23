use std::path::PathBuf;

use barrage_core::RepoPath;
use barrage_process::ProcessError;

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error(transparent)]
    Process(#[from] ProcessError),
    #[error("`{}` is not a usable git repository: {detail}", .path.display())]
    NotARepository { path: PathBuf, detail: String },
    #[error("git {found} is too old; Barrage Gate requires git {required} or newer")]
    GitTooOld {
        found: String,
        required: &'static str,
    },
    #[error("the working tree has uncommitted changes to tracked files")]
    DirtyWorktree,
    #[error("refusing to discard {} untracked file(s)", .0.len())]
    UntrackedDiscard(Vec<RepoPath>),
    #[error("invalid ref name `{0}`")]
    InvalidRefName(String),
    #[error("no default branch could be determined; {hint}")]
    NoDefaultBranch { hint: &'static str },
    #[error("`{}` overrides lockable attributes and could hide protection", .file.display())]
    AttributesOverridden { file: PathBuf },
    #[error("cannot read `{}`: {source}", .file.display())]
    AttributesUnreadable {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("could not parse git output: {0}")]
    Parse(String),
    #[error("gix error: {0}")]
    Gix(String),
}
