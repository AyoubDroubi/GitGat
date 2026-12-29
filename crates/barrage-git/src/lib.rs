//! Git adapter: reads and writes repository state through the `git` CLI.
//!
//! Every invocation goes through `barrage-process`, so no shell is involved and
//! git can never block on a credential prompt.

mod aside;
mod attrs;
mod blobs;
mod branch_care;
mod cli;
mod clone;
mod combine;
mod commit;
mod commit_help;
mod compare;
mod config;
mod diff;
mod discarded;
mod elsewhere;
mod error;
mod get_back;
mod history;
mod ignore;
mod kind;
mod lfs;
mod lines;
mod merging;
mod names;
mod old_version;
mod operation;
mod outgoing;
mod picture;
mod porcelain;
mod protect;
mod pull_choice;
mod restaged;
mod rule_check;
mod search;
mod secrets;
mod selection;
pub mod standard;
mod start;
mod tags;
mod take_back;
mod tree;
mod unfinished;
mod update;
mod versions;
mod warnings;

pub use aside::{Aside, OpenWork};
pub use barrage_process::{OnProgress, Progress, Step};
pub use blobs::{BlobRead, read_blobs};
pub use branch_care::MergedBranch;
pub use cli::{Branch, GitCli, RefEntry};
pub use clone::{Lacks, NewClone};
pub use combine::{ChangedOnBoth, Combine};
pub use commit::{CommitFile, CommitFiles, MAX_COMMIT_FILES};
pub use commit_help::Identity;
pub use compare::{CompareTarget, Compared, Content};
pub use config::LocalSetting;
pub use diff::{DEFAULT_MAX_LINES, DiffKind, DiffLine, FileDiff, Hunk, LineKind, parse_unified};
pub use discarded::{Discarded, Kept};
pub use elsewhere::Elsewhere;
pub use error::GitError;
pub use get_back::KeptCommit;
pub use history::{
    CommitSummary, commit_body, commit_summaries, commit_summary, find_commit, head_oid, history,
    history_from,
};
pub use ignore::{IgnoreReason, IgnoreRule, Ignored, IgnoredRow, KEEP, RulePreview};
pub use kind::GitErrorKind;
pub use lfs::lfs_is_set_up;
pub use lines::LineAction;
pub use merging::{Merging, Running, Side, Version, Versions};
pub use operation::{OperationError, OperationGuard, OperationSlot};
pub use outgoing::Outgoing;
pub use picture::{Picture, PictureAt};
pub use porcelain::parse_porcelain_v2_z;
pub use protect::{Unprotected, protection_rules};
pub use restaged::Replaced;
pub use rule_check::{FreshCopy, HiddenAsset, RuleCheck, RuleFault};
pub use search::{FileCommit, Search, search_history};
pub use secrets::{Secret, Suspect};
pub use start::{Startable, start, startable};
pub use tags::Tag;
pub use take_back::{RevertPlan, Undone};
pub use tree::{Listing, TreeFile};
pub use unfinished::{AffectedFile, FileState, Unfinished};
pub use versions::BranchVersions;
pub use warnings::{Warning, half_levels};
