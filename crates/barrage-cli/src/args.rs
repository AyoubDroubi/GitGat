//! The command definitions. `barrage describe` is generated from these, so
//! what is not here does not exist and what is here is documented.

use std::path::PathBuf;

use barrage_core::AssetKind;
use barrage_git::standard::{IgnoreKind, StandardFile};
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
        /// Show what this commit changed in the file, not the working tree
        #[arg(long, value_name = "COMMIT", conflicts_with = "staged")]
        commit: Option<String>,
        #[command(flatten)]
        list: Limit<5000>,
    },
    /// Compare two versions of an Unreal asset in Unreal Editor, or write both to files with --json
    ///
    /// Unreal Editor opens the project itself and runs its code: use it only for a project that you trust. What is saved there changes the project.
    Compare {
        /// Path of a .uasset from the root of the repository, as `status` prints it
        path: String,
        /// Compare the last commit with the staged version instead of the file in the folder
        #[arg(long)]
        staged: bool,
        /// Compare what this commit changed, not the file in the folder
        #[arg(long, value_name = "COMMIT", conflicts_with = "staged")]
        commit: Option<String>,
    },
    /// List the locked files and who holds them
    #[command(hide = true)]
    Locks {
        /// Only your own, also those taken on another computer
        #[arg(long)]
        mine: bool,
        /// Only below this folder
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
        #[command(flatten)]
        list: Limit<1000>,
    },
    /// Lock files, so that nobody else changes them meanwhile. All of them or none
    #[command(hide = true)]
    Lock {
        /// Paths from the root of the repository
        #[arg(required = true)]
        paths: Vec<String>,
        /// What you are doing with them, for the others
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
    },
    /// Give back locks that were taken in this folder. All of them or none
    #[command(hide = true)]
    Unlock {
        /// Paths from the root of the repository
        #[arg(required = true)]
        paths: Vec<String>,
        /// Also those that were taken in the window of Barrage Gate
        #[arg(long)]
        taken_in_gate: bool,
        /// Although your changes are not on the default branch yet
        #[arg(long)]
        before_merge: bool,
    },
    /// List commits of the current branch, newest first
    Log {
        /// Leave out this many of the newest commits
        #[arg(long, default_value_t = 0, value_name = "N")]
        skip: usize,
        /// Give the whole message of each commit, not only its first line
        #[arg(long)]
        body: bool,
        /// Only commits with each of these words in message or author, ignoring case
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        /// Only commits that changed this file, also under its earlier names
        #[arg(long, value_name = "PATH", conflicts_with = "search")]
        path: Option<String>,
        #[command(flatten)]
        list: Limit<50>,
    },
    /// Show one commit: its whole message and the files it changed
    Show {
        /// Id from `log`, whole or its first characters, or the name of a branch
        #[arg(default_value = "HEAD")]
        commit: String,
        #[command(flatten)]
        list: Limit<1000>,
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
    /// Look at the standard files of the repository, such as `.gitignore`, or create one
    #[command(subcommand)]
    Files(FilesCommand),
    /// Tell which rule hides a file or folder
    Why {
        /// Path from the root of the repository
        path: String,
    },
    /// Show what a line of the `.gitignore` would hide, without writing it
    TryRule {
        /// The line, such as `/Saved/` or `*.log`
        #[arg(allow_hyphen_values = true)]
        rule: String,
        #[command(flatten)]
        list: Limit<1000>,
    },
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
    /// Take back the last commit, while no server has it. Its files stay staged
    UndoCommit,
    /// Undo an older commit with a new one. The old one stays, nothing is pushed
    Revert {
        /// Id from `log`, whole or its first characters
        commit: String,
    },
    /// Solve a conflict in one file with one of the two versions, whole
    Resolve {
        /// Path from the root of the repository, as `status` prints it
        path: String,
        /// Which version stays. A person decides that
        #[arg(long = "use", value_name = "SIDE", value_parser = ["mine", "theirs"])]
        side: String,
    },
    /// Switch to another branch. Refused while tracked files have changes
    Switch {
        /// Branch name; one that exists only on origin is created and tracked
        branch: String,
    },
    /// Create or delete a branch
    #[command(subcommand)]
    Branch(BranchCommand),
    /// List tags, the newest first
    Tags {
        #[command(flatten)]
        list: Limit<100>,
    },
    /// Make, send or delete a tag
    #[command(subcommand)]
    Tag(TagCommand),
    /// Download new commits from origin without changing any file
    Fetch,
    /// Update the current branch from its upstream, fast-forward only
    Pull,
    /// Join your commits and the new ones of the server in one commit. Shows what it would do; only --write does it
    Combine {
        /// Bring in this other branch instead, such as `main` or `origin/main`
        #[arg(long, value_name = "BRANCH")]
        from: Option<String>,
        /// Changed on both sides: your version of this file stays, whole. A person decides that
        #[arg(long, value_name = "PATH")]
        mine: Vec<String>,
        /// Changed on both sides: the other version of this file stays, whole. A person decides that
        #[arg(long, value_name = "PATH")]
        theirs: Vec<String>,
        /// Do it. Takes the id that the preview names, so that nothing newer comes in unseen
        #[arg(long, value_name = "ID")]
        write: Option<String>,
    },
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

#[derive(Debug, Subcommand)]
pub enum TagCommand {
    /// Make a tag here, on this computer only. Never replaces one
    Create {
        /// Name of the new tag
        name: String,
        /// The commit it stands at: an id from `log`, or a branch
        #[arg(long, default_value = "HEAD", value_name = "COMMIT")]
        at: String,
        /// With a message, Git also keeps who made the tag and when
        #[arg(long, short = 'm', allow_hyphen_values = true, value_name = "TEXT")]
        message: Option<String>,
    },
    /// Send a tag to origin. Refused while its commit is not there
    Push {
        /// Name of the tag
        name: String,
    },
    /// Delete a tag that origin does not have. Its commit stays
    Delete {
        /// Name of the tag
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum FilesCommand {
    /// List the standard files with their state, and the files in Git although a rule ignores them
    List {
        #[command(flatten)]
        list: Limit<1000>,
    },
    /// Show the text for a new file. Only --write writes it. Never replaces one
    Create {
        /// Which file
        #[arg(value_parser = file_parser())]
        file: StandardFile,
        /// What the `.gitignore` is for (default: what the repository looks like)
        #[arg(long, value_parser = ignore_kind_parser())]
        kind: Option<IgnoreKind>,
        /// Unreal: also ignore the built programs of plugins. Everybody needs Visual Studio then
        #[arg(long)]
        ignore_plugin_programs: bool,
        /// Unreal: also ignore baked lighting. Everybody builds it again then
        #[arg(long)]
        ignore_baked_lighting: bool,
        /// Write the file. It is not staged and not committed
        #[arg(long)]
        write: bool,
        #[command(flatten)]
        list: Limit<100>,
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

/// The files that Barrage has a text for. A licence is a person's decision.
const CREATED: [StandardFile; 6] = [
    StandardFile::GitIgnore,
    StandardFile::GitAttributes,
    StandardFile::EditorConfig,
    StandardFile::Readme,
    StandardFile::Contributing,
    StandardFile::CodeOwners,
];

fn file_parser() -> impl TypedValueParser<Value = StandardFile> {
    PossibleValuesParser::new(CREATED.map(StandardFile::name)).try_map(|name| {
        CREATED
            .into_iter()
            .find(|f| f.name() == name)
            .ok_or("unknown file")
    })
}

fn ignore_kind_parser() -> impl TypedValueParser<Value = IgnoreKind> {
    PossibleValuesParser::new(IgnoreKind::ALL.map(IgnoreKind::as_str)).try_map(|name| {
        IgnoreKind::ALL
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
            "status" | "assets" | "diff" | "log" | "show" | "branches" | "tags" | "rules"
            | "describe" | "files list" | "why" | "try-rule" => Access::ReadOnly,
            "stage" | "unstage" | "commit" | "undo-commit" | "revert" | "resolve" | "switch"
            | "branch create" | "branch delete" | "tag create" | "files create" | "skill" => {
                Access::Local
            }
            "compare" | "locks" | "lock" | "unlock" | "fetch" | "pull" | "combine" | "push"
            | "tag push" | "tag delete" | "doctor" => Access::Network,
            _ => return None,
        })
    }
}
