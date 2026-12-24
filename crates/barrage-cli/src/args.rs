//! The command definitions. `barrage describe` is generated from these, so
//! what is not here does not exist and what is here is documented.

use std::path::PathBuf;

use barrage_core::AssetKind;
use clap::{
    Args, Parser, Subcommand,
    builder::{PossibleValuesParser, TypedValueParser},
};

#[derive(Debug, Parser)]
#[command(
    name = "barrage",
    version,
    about = "Barrage on the command line. Never prompts, never forces a push, never discards work."
)]
pub struct Cli {
    /// Print exactly one JSON document on stdout; everything else goes to stderr
    #[arg(long, global = true)]
    pub json: bool,
    /// Folder of the repository (default: the current folder)
    #[arg(long, global = true, value_name = "PATH")]
    pub repo: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show the branch and the changed files
    Status {
        #[command(flatten)]
        list: Limit<1000>,
    },
    /// List the protected files of the default branch and new ones in the working tree
    Assets {
        /// Only this kind
        #[arg(long, value_parser = kind_parser())]
        kind: Option<AssetKind>,
        /// Only paths that contain this text, ignoring case
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        #[command(flatten)]
        list: Limit<1000>,
    },
    /// Show the changes of one file
    Diff {
        /// Path from the root of the repository, as `status` prints it
        path: String,
        /// Compare the staged version with the last commit instead of the working tree with the index
        #[arg(long)]
        staged: bool,
        #[command(flatten)]
        list: Limit<5000>,
    },
    /// List commits of the current branch, newest first
    Log {
        /// Leave out this many of the newest commits
        #[arg(long, default_value_t = 0, value_name = "N")]
        skip: usize,
        #[command(flatten)]
        list: Limit<50>,
    },
    /// List local branches
    Branches {
        /// List the remote-tracking branches instead
        #[arg(long)]
        remote: bool,
        #[command(flatten)]
        list: Limit<1000>,
    },
    /// Show which patterns the default branch protects
    Rules,
    /// Add changes to the next commit
    Stage(Paths),
    /// Take changes out of the next commit; the files keep their contents
    Unstage(Paths),
    /// Commit what is staged. Needs --message or --message-file
    Commit {
        #[command(flatten)]
        message: Message,
        /// Commit files that a stopped switch or pull left, too. Refused without it
        #[arg(long)]
        with_left_over: bool,
    },
    /// Switch to another branch. Refused while tracked files have changes
    Switch {
        /// Branch name; one that exists only on origin is created and tracked
        branch: String,
    },
    /// Create or delete a branch
    #[command(subcommand)]
    Branch(BranchCommand),
    /// Download new commits from origin without changing any file
    Fetch,
    /// Update the current branch from its upstream, fast-forward only
    Pull,
    /// Send a branch to origin. Never forced
    Push {
        /// Branch to send (default: the current branch)
        branch: Option<String>,
        /// Make origin's branch the upstream of the local one
        #[arg(long, short = 'u')]
        set_upstream: bool,
    },
    /// Check git, git-lfs, the remote, the rules and Keeper
    Doctor,
    /// Print every command, argument and error code as JSON
    Describe {
        /// Only this command, without the error codes, such as `commit` or `branch create`
        command: Vec<String>,
    },
    /// Print what teaches Claude Code to use this command
    Skill {
        /// Put it where Claude Code finds it
        #[arg(long)]
        install: bool,
        /// Take it away again
        #[arg(long, conflicts_with = "install")]
        remove: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum BranchCommand {
    /// Create a branch without switching to it
    Create {
        /// Name of the new branch
        name: String,
        /// Where it starts: a branch, a tag or a commit
        #[arg(long, default_value = "HEAD", value_name = "START")]
        from: String,
    },
    /// Delete a branch that is fully merged. Never forced
    Delete {
        /// Name of the branch
        name: String,
    },
}

/// `--limit`, with a default per command.
#[derive(Debug, Args)]
pub struct Limit<const DEFAULT: usize> {
    /// Most entries (for `diff`, lines) to return; 0 means all. The answer says when it was cut
    #[arg(long, default_value_t = DEFAULT, value_name = "N")]
    pub limit: usize,
}

impl<const DEFAULT: usize> Limit<DEFAULT> {
    /// The limit as a count, with "all" as the largest one.
    pub fn count(&self) -> usize {
        if self.limit == 0 {
            usize::MAX
        } else {
            self.limit
        }
    }
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct Paths {
    /// Paths from the root of the repository, as `status` prints them. A folder means everything in it.
    pub paths: Vec<String>,
    /// Every changed file instead of a list
    #[arg(long)]
    pub all: bool,
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct Message {
    /// The message. May hold several lines and may start with a dash
    #[arg(long, short = 'm', allow_hyphen_values = true, value_name = "TEXT")]
    pub message: Option<String>,
    /// Read the message from this UTF-8 file
    #[arg(long, value_name = "FILE")]
    pub message_file: Option<PathBuf>,
}

fn kind_parser() -> impl TypedValueParser<Value = AssetKind> {
    PossibleValuesParser::new(AssetKind::ALL.map(AssetKind::as_str)).try_map(|name| {
        AssetKind::ALL
            .into_iter()
            .find(|k| k.as_str() == name)
            .ok_or("unknown kind")
    })
}

/// What a command may touch; decides which operation slots it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Access {
    ReadOnly,
    /// Changes this repository, or for `skill` Claude Code's folder. No network.
    Local,
    /// Talks to origin; may change this repository.
    Network,
}

impl Access {
    /// Of the command with this full name (`branch create`). `None` for a
    /// name that is not a command, which a test rules out for every real one.
    pub fn of(name: &str) -> Option<Access> {
        Some(match name {
            "status" | "assets" | "diff" | "log" | "branches" | "rules" | "describe" => {
                Access::ReadOnly
            }
            "stage" | "unstage" | "commit" | "switch" | "branch create" | "branch delete"
            | "skill" => Access::Local,
            "fetch" | "pull" | "push" | "doctor" => Access::Network,
            _ => return None,
        })
    }
}
