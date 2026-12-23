//! Git adapter: reads and writes repository state through the `git` CLI.
//!
//! Every invocation goes through `barrage-process`, so no shell is involved and
//! git can never block on a credential prompt.

mod attrs;
mod cli;
mod commit;
mod config;
mod diff;
mod error;
mod history;
mod porcelain;

pub use cli::{Branch, GitCli, RefEntry};
pub use commit::{CommitFile, CommitFiles, MAX_COMMIT_FILES};
pub use config::LocalSetting;
pub use diff::{DEFAULT_MAX_LINES, DiffKind, DiffLine, FileDiff, Hunk, LineKind, parse_unified};
pub use error::GitError;
pub use history::{
    CommitSummary, commit_summaries, commit_summary, head_oid, history, history_from,
};
pub use porcelain::parse_porcelain_v2_z;
