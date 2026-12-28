//! Repository files: `.gitignore` and the other standard files, and what the
//! ignore rules do. Nothing here commits; only [`stop_tracking`] stages.

use std::path::PathBuf;

use barrage_core::{ChangeKind, RepoPath};
use barrage_git::{
    FreshCopy, Ignored,
    OperationSlot::Worktree,
    RuleCheck, Unprotected, Warning, protection_rules,
    standard::{
        self, AddedRules, FileState, IgnoreKind, IgnoreWhat, Licence, Repair, RuleLines,
        StandardFile, UnrealChoice, WriteError,
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    api::{
        changes::{journal, parse_paths},
        repo::join_error,
    },
    error::ApiError,
    state::{AppState, OpenRepo},
};

/// How many paths of a preview cross to the UI. The rules of an Unreal project
/// can meet a hundred thousand files, and the preview runs while typing.
const PREVIEW_PATHS: usize = 100;

/// The names of the files between the app and its UI.
const IDS: [(StandardFile, &str); 11] = [
    (StandardFile::GitIgnore, "gitignore"),
    (StandardFile::GitAttributes, "gitattributes"),
    (StandardFile::EditorConfig, "editorconfig"),
    (StandardFile::Readme, "readme"),
    (StandardFile::License, "license"),
    (StandardFile::Contributing, "contributing"),
    (StandardFile::CodeOwners, "codeowners"),
    (StandardFile::GitModules, "gitmodules"),
    (StandardFile::LfsConfig, "lfsconfig"),
    (StandardFile::Mailmap, "mailmap"),
    (StandardFile::BlameIgnoreRevs, "blameIgnoreRevs"),
];

fn file_of(id: &str) -> Result<StandardFile, ApiError> {
    IDS.iter()
        .find(|(_, known)| *known == id)
        .map(|(file, _)| *file)
        .ok_or_else(|| ApiError::invalid_input(format!("`{id}` is not a file that Gate creates")))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFileView {
    pub id: &'static str,
    /// The name that is created.
    pub name: &'static str,
    /// `missing`, `found`, `utf16`, `wrongName` or `notAFile`.
    pub state: &'static str,
    /// How it is called on the disk.
    pub found_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoFilesView {
    pub files: Vec<RepoFileView>,
    /// Folders with an Unreal project; `""` is the root.
    pub projects: Vec<String>,
    /// In Git although a rule ignores them.
    pub tracked_ignored: Vec<String>,
    /// What the repository looks like: the kind to suggest first.
    pub kind: &'static str,
    /// Usual rules for this kind that the `.gitignore` does not have.
    pub missing_rules: Vec<String>,
    /// Usual rules that are not offered because of a line with `!`.
    pub left_out_rules: Vec<LeftOutRule>,
    /// Rules that hide files only on this computer.
    pub own_rules: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LeftOutRule {
    pub rule: String,
    /// The line of the `.gitignore` that keeps what the rule would hide.
    pub keeps: String,
}

/// A staged file that looks as if it holds a password. Never says which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuspectView {
    pub path: String,
    /// `name`, `privateKey`, `token` or `password`.
    pub secret: &'static str,
    pub line: Option<usize>,
}

/// What the person chose for a new file. Only `.gitignore` looks at it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestOptions {
    pub kind: Kind,
    pub plugin_programs: bool,
    pub baked_lighting: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Unreal,
    Dotnet,
    Node,
    Rust,
    Unity,
    Empty,
}

impl From<Kind> for IgnoreKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Unreal => Self::Unreal,
            Kind::Dotnet => Self::DotNet,
            Kind::Node => Self::Node,
            Kind::Rust => Self::Rust,
            Kind::Unity => Self::Unity,
            Kind::Empty => Self::Empty,
        }
    }
}

/// The first paths and how many there are in all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Met {
    pub total: usize,
    pub paths: Vec<String>,
}

impl From<Vec<String>> for Met {
    fn from(mut paths: Vec<String>) -> Self {
        let total = paths.len();
        paths.truncate(PREVIEW_PATHS);
        Self { total, paths }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewView {
    /// Not in Git: they would be hidden.
    pub hidden: Met,
    /// In Git: the rules do nothing for them.
    pub tracked: Met,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuleView {
    pub source: String,
    pub line: u32,
    pub pattern: String,
    pub ignores: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReasonView {
    pub rule: Option<RuleView>,
    pub tracked: bool,
}

fn unreadable(e: &std::io::Error) -> ApiError {
    ApiError::new("io", format!("The repository could not be read: {e}"))
}

fn not_written(name: &str, e: &WriteError) -> ApiError {
    let (kind, message) = match e {
        WriteError::Exists => (
            "file_exists",
            format!("{name} is there already. Gate did not change it."),
        ),
        WriteError::Changed => (
            "file_changed",
            format!("{name} was changed in the meantime, so Gate left it as it is."),
        ),
        WriteError::Utf16 | WriteError::NotText | WriteError::NotAFile => {
            ("invalid_input", format!("{name}: {e}"))
        }
        WriteError::Io(e) => ("io", format!("{name} could not be written: {e}")),
    };
    ApiError::new(kind, message)
}

/// Which standard files the repository has. Read-only.
pub async fn list(state: &AppState, repo: u64) -> Result<RepoFilesView, ApiError> {
    let repo = state.repo(repo).await?;
    let root = repo.root.clone();
    let own = repo.git.own_ignore_file();
    let (states, projects, kind, (missing_rules, left_out_rules), own_rules) =
        tokio::task::spawn_blocking(move || {
            let states = standard::standard_files(&root)?;
            let kind = IgnoreKind::guess(&root)?;
            let missing = compare_rules(&root, &states, kind)?;
            let projects = standard::unreal_projects(&root)?;
            // A list that cannot be read must not take the others away.
            let own_rules = standard::rules_in(&own).unwrap_or_default();
            Ok::<_, std::io::Error>((states, projects, kind, missing, own_rules))
        })
        .await
        .map_err(join_error)?
        .map_err(|e| unreadable(&e))?;
    let files = states
        .into_iter()
        .filter_map(|(file, state)| {
            let id = IDS.iter().find(|(known, _)| *known == file)?.1;
            let (state, found_name) = match state {
                FileState::Missing => ("missing", None),
                FileState::Found { name } => ("found", Some(name)),
                FileState::Utf16 { name } => ("utf16", Some(name)),
                FileState::WrongName { name } => ("wrongName", Some(name)),
                FileState::NotAFile { name } => ("notAFile", Some(name)),
            };
            Some(RepoFileView {
                id,
                name: file.name(),
                state,
                found_name,
            })
        })
        .collect();
    Ok(RepoFilesView {
        files,
        projects,
        tracked_ignored: repo.git.tracked_but_ignored(&repo.cancel).await?,
        kind: kind.as_str(),
        missing_rules,
        left_out_rules,
        own_rules,
    })
}

/// The usual rules that an existing `.gitignore` lacks, and those left out.
fn compare_rules(
    root: &std::path::Path,
    states: &[(StandardFile, FileState)],
    kind: IgnoreKind,
) -> std::io::Result<(Vec<String>, Vec<LeftOutRule>)> {
    let file = StandardFile::GitIgnore;
    let is_found = states
        .iter()
        .any(|(f, state)| *f == file && matches!(state, FileState::Found { .. }));
    if !is_found {
        return Ok((Vec::new(), Vec::new()));
    }
    let usual = standard::suggestion(root, file, kind, UnrealChoice::default())?;
    let rules: Vec<String> = usual
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    let there = std::fs::read(root.join(file.name()))?;
    let left_out = standard::left_out_rules(&there, &rules)
        .into_iter()
        .map(|(rule, keeps)| LeftOutRule { rule, keeps })
        .collect();
    Ok((standard::missing_rules(&there, &rules), left_out))
}

/// The text of a licence that the person chose.
pub fn licence(id: &str, year: u16, holder: &str) -> Result<String, ApiError> {
    let licence = match id {
        "mit" => Licence::Mit,
        "apache2" => Licence::Apache2,
        "gpl3" => Licence::Gpl3,
        _ => {
            let message = format!("`{id}` is not a licence that Gate knows");
            return Err(ApiError::invalid_input(message));
        }
    };
    if licence == Licence::Mit && (holder.trim().is_empty() || holder.contains(['\n', '\r'])) {
        return Err(ApiError::invalid_input(
            "say who owns the work, on one line",
        ));
    }
    Ok(standard::licence_text(licence, year, holder))
}

/// Adds lines to the end of the `.gitignore`. Returns what was added, for
/// [`undo_add_rules`]. Stages nothing.
pub async fn add_rules(
    state: &AppState,
    repo: u64,
    rules: Vec<String>,
) -> Result<String, ApiError> {
    if rules
        .iter()
        .any(|rule| rule.trim().is_empty() || rule.contains(['\n', '\r', '\0']))
    {
        return Err(ApiError::invalid_input("a rule is one line"));
    }
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::add_rules(&root, &rules))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(".gitignore", &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "add_rules", ".gitignore".into(), outcome).await;
    result
}

/// Takes [`add_rules`] back, only while the file still ends with `added`.
pub async fn undo_add_rules(state: &AppState, repo: u64, added: String) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::undo_add_rules(&root, &added))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(".gitignore", &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    journal(state, &repo, "undo_add_rules", ".gitignore".into(), outcome).await;
    result
}

/// The types of files that no rule protects. Read-only.
pub async fn unprotected(state: &AppState, repo: u64) -> Result<Vec<Unprotected>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.unprotected(&repo.cancel).await?)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProtectedView {
    /// These two go back to [`undo_protect`].
    pub added: String,
    pub created: bool,
}

/// Writes the rules for these types to the end of the `.gitattributes`, and
/// makes the file when there is none. Stages nothing.
pub async fn protect(
    state: &AppState,
    repo: u64,
    endings: Vec<String>,
) -> Result<ProtectedView, ApiError> {
    let rules = protection_rules(&endings)
        .filter(|rules| !rules.is_empty())
        .ok_or_else(|| ApiError::invalid_input("there is no rule for this type of file"))?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let name = StandardFile::GitAttributes.name();
    let file = repo.root.join(name);
    let result = tokio::task::spawn_blocking(move || standard::ignore_in(&file, &rules))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(name, &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "protect", name.into(), outcome).await;
    result.map(|added| ProtectedView {
        added: added.text,
        created: added.created,
    })
}

/// Takes [`protect`] back, only while the file still ends with `added`.
pub async fn undo_protect(
    state: &AppState,
    repo: u64,
    added: String,
    created: bool,
) -> Result<(), ApiError> {
    if added.is_empty() {
        return Err(ApiError::invalid_input("nothing was added"));
    }
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let name = StandardFile::GitAttributes.name();
    let file = repo.root.join(name);
    let added = AddedRules {
        text: added,
        created,
    };
    let result = tokio::task::spawn_blocking(move || standard::undo_ignore_in(&file, &added))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(name, &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    journal(state, &repo, "undo_protect", name.into(), outcome).await;
    result
}

/// Which files the menu of a new file ignores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IgnoreTarget {
    File,
    /// All with the same ending.
    Kind,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredView {
    pub rules: Vec<String>,
    /// These two go back to [`undo_ignore`].
    pub added: String,
    pub created: bool,
    /// The rule that still shows one of the files, a `!` line in most cases.
    pub shown_by: Option<RuleView>,
}

fn rules_file(repo: &OpenRepo, only_here: bool) -> PathBuf {
    if only_here {
        repo.git.own_ignore_file()
    } else {
        repo.root.join(StandardFile::GitIgnore.name())
    }
}

/// Ignores new files: in the `.gitignore`, or with `only_here` in the list that
/// stays on this computer. Stages nothing.
pub async fn ignore(
    state: &AppState,
    repo: u64,
    paths: &[String],
    target: IgnoreTarget,
    only_here: bool,
) -> Result<IgnoredView, ApiError> {
    let paths = parse_paths(paths)?;
    let what = match target {
        IgnoreTarget::File => IgnoreWhat::File,
        IgnoreTarget::Kind => IgnoreWhat::Kind,
        IgnoreTarget::Folder => IgnoreWhat::Folder,
    };
    let rules = standard::rules_for(what, &paths)
        .filter(|rules| !rules.is_empty())
        .ok_or_else(|| ApiError::invalid_input("there is no such rule for this file"))?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    // A rule does nothing for a file that Git holds.
    let before = repo.git.status(&repo.cancel).await?;
    let is_new = |path: &RepoPath| {
        before
            .iter()
            .any(|c| c.path == *path && c.unstaged == Some(ChangeKind::Untracked))
    };
    if let Some(path) = paths.iter().find(|path| !is_new(path)) {
        let message = format!("only a new file can be ignored, and `{path}` is not one");
        return Err(ApiError::invalid_input(message));
    }
    let (file, wanted) = (rules_file(&repo, only_here), rules.clone());
    let result = tokio::task::spawn_blocking(move || standard::ignore_in(&file, &wanted))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(rules_name(only_here), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(
        state,
        &repo,
        "ignore",
        rules_name(only_here).into(),
        outcome,
    )
    .await;
    let added = result?;
    // Git's own answer. The rules are written: a failure here must not hide that.
    let now = repo.git.status(&repo.cancel).await.unwrap_or_default();
    let still = paths
        .iter()
        .find(|path| now.iter().any(|c| c.path == **path));
    let shown_by = match still {
        Some(path) => repo.git.why_ignored(path, &repo.cancel).await.ok(),
        None => None,
    };
    Ok(IgnoredView {
        rules,
        added: added.text,
        created: added.created,
        shown_by: shown_by.and_then(|reason| reason.rule).map(Into::into),
    })
}

/// Takes the new files of `folders` out of the commit and ignores the folders in
/// the `.gitignore`. The files stay. [`undo_ignore`] takes the rules back.
pub async fn ignore_folders(
    state: &AppState,
    repo: u64,
    folders: &[String],
) -> Result<IgnoredView, ApiError> {
    if folders.iter().any(|f| !f.ends_with('/')) {
        return Err(ApiError::invalid_input("a folder ends with `/`"));
    }
    // The rule of a folder is made from a file in it.
    let inside: Vec<String> = folders.iter().map(|f| format!("{f}file")).collect();
    let rules = standard::rules_for(IgnoreWhat::Folder, &parse_paths(&inside)?)
        .filter(|rules| !rules.is_empty())
        .ok_or_else(|| ApiError::invalid_input("there is no folder to ignore"))?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let staged: Vec<RepoPath> = repo
        .git
        .status(&repo.cancel)
        .await?
        .into_iter()
        .filter(|c| c.staged == Some(ChangeKind::Added))
        .map(|c| c.path)
        .filter(|path| folders.iter().any(|f| path.as_str().starts_with(f)))
        .collect();
    // The rule first: when it cannot be written, the commit stays as it is.
    let (file, wanted) = (rules_file(&repo, false), rules.clone());
    let result = tokio::task::spawn_blocking(move || standard::ignore_in(&file, &wanted))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(rules_name(false), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "ignore", rules_name(false).into(), outcome).await;
    let added = result?;
    if !staged.is_empty()
        && let Err(e) = repo.git.unstage(&staged, &repo.cancel).await
    {
        let (file, text) = (rules_file(&repo, false), added.text);
        // Its own failure leaves a rule that does nothing to a staged file.
        let _ = tokio::task::spawn_blocking(move || {
            standard::undo_ignore_in(
                &file,
                &AddedRules {
                    text,
                    created: added.created,
                },
            )
        })
        .await;
        return Err(e.into());
    }
    Ok(IgnoredView {
        rules,
        added: added.text,
        created: added.created,
        shown_by: None,
    })
}

fn rules_name(only_here: bool) -> &'static str {
    if only_here {
        ".git/info/exclude"
    } else {
        ".gitignore"
    }
}

/// Takes [`ignore`] back, only while the file still ends with `added`.
pub async fn undo_ignore(
    state: &AppState,
    repo: u64,
    added: String,
    created: bool,
    only_here: bool,
) -> Result<(), ApiError> {
    if added.is_empty() {
        return Err(ApiError::invalid_input("nothing was added"));
    }
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let file = rules_file(&repo, only_here);
    let added = AddedRules {
        text: added,
        created,
    };
    let result = tokio::task::spawn_blocking(move || standard::undo_ignore_in(&file, &added))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(rules_name(only_here), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    journal(
        state,
        &repo,
        "undo_ignore",
        rules_name(only_here).into(),
        outcome,
    )
    .await;
    result
}

/// Whether the last action can still be taken back: the file says what was
/// written (with `added`: ends with it), and that is not committed. Read-only.
pub async fn can_undo(
    state: &AppState,
    repo: u64,
    id: &str,
    text: &str,
    added: bool,
) -> Result<bool, ApiError> {
    let file = file_of(id)?;
    let repo = state.repo(repo).await?;
    let (root, text) = (repo.root.clone(), text.to_owned());
    let holds = tokio::task::spawn_blocking(move || standard::can_undo(&root, file, &text, added))
        .await
        .map_err(join_error)?;
    if !holds {
        return Ok(false);
    }
    let changes = repo.git.status(&repo.cancel).await?;
    Ok(changes.iter().any(|c| c.path.as_str() == file.name()))
}

/// Staged files that look as if they hold a password. A hint, never a refusal.
pub async fn staged_secrets(state: &AppState, repo: u64) -> Result<Vec<SuspectView>, ApiError> {
    let repo = state.repo(repo).await?;
    let found = repo.git.staged_secrets(&repo.cancel).await?;
    Ok(found
        .into_iter()
        .map(|s| SuspectView {
            path: s.path,
            secret: s.secret.as_str(),
            line: s.line,
        })
        .collect())
}

/// What the person will regret about the staged files. A hint, never a refusal.
pub async fn staged_warnings(state: &AppState, repo: u64) -> Result<Vec<Warning>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.staged_warnings(&repo.cancel).await?)
}

/// The text for a new file, for the person to read first. Writes nothing.
pub async fn suggest(
    state: &AppState,
    repo: u64,
    id: &str,
    options: SuggestOptions,
) -> Result<String, ApiError> {
    let file = file_of(id)?;
    let root = state.repo(repo).await?.root;
    let choice = UnrealChoice {
        plugin_programs: options.plugin_programs,
        baked_lighting: options.baked_lighting,
    };
    tokio::task::spawn_blocking(move || {
        standard::suggestion(&root, file, options.kind.into(), choice)
    })
    .await
    .map_err(join_error)?
    .map_err(|e| unreadable(&e))?
    .ok_or_else(|| {
        ApiError::invalid_input(format!("Gate has no text to suggest for {}", file.name()))
    })
}

/// Writes a new file. Refuses when there is one. Stages nothing.
pub async fn create(state: &AppState, repo: u64, id: &str, text: String) -> Result<(), ApiError> {
    let file = file_of(id)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::create(&root, file, &text))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(file.name(), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "create_file", file.name().into(), outcome).await;
    result.map(|_| ())
}

/// Makes a file readable for Git: a wrong name, or UTF-16. Commits nothing.
pub async fn repair(state: &AppState, repo: u64, id: &str) -> Result<Repair, ApiError> {
    let file = file_of(id)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::repair(&root, file))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(file.name(), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "repair_file", file.name().into(), outcome).await;
    result
}

/// Takes [`repair`] back.
pub async fn undo_repair(
    state: &AppState,
    repo: u64,
    id: &str,
    done: Repair,
) -> Result<(), ApiError> {
    let file = file_of(id)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::undo_repair(&root, file, &done))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(file.name(), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    journal(
        state,
        &repo,
        "undo_repair_file",
        file.name().into(),
        outcome,
    )
    .await;
    result
}

/// How many new files the usual rules would hide, when an Unreal project has no
/// `.gitignore` at all. `None` when there is nothing to say. Read-only.
pub async fn missing_ignore(state: &AppState, repo: u64) -> Result<Option<usize>, ApiError> {
    let repo = state.repo(repo).await?;
    let root = repo.root.clone();
    let rules = tokio::task::spawn_blocking(move || {
        let is_missing = standard::standard_files(&root)?
            .contains(&(StandardFile::GitIgnore, FileState::Missing));
        if !is_missing {
            return Ok(Vec::new());
        }
        let projects = standard::unreal_projects(&root)?;
        Ok(standard::unreal_rules(&projects, UnrealChoice::default()))
    })
    .await
    .map_err(join_error)?
    .map_err(|e: std::io::Error| unreadable(&e))?;
    if rules.is_empty() {
        return Ok(None);
    }
    let met = repo.git.try_rules(&rules.join("\n"), &repo.cancel).await?;
    Ok((!met.hidden.is_empty()).then_some(met.hidden.len()))
}

/// Folders that a teammate does not get, because Git keeps no empty ones.
pub async fn empty_folders(state: &AppState, repo: u64) -> Result<Vec<String>, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.empty_folders(&repo.cancel).await?)
}

/// Puts an empty `.gitkeep` into folders. Returns those that got one, for
/// [`undo_keep_folders`]. Stages nothing.
pub async fn keep_folders(
    state: &AppState,
    repo: u64,
    folders: &[String],
) -> Result<Vec<String>, ApiError> {
    let files = keep_files(folders)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let empty = repo.git.empty_folders(&repo.cancel).await?;
    let root = repo.root.clone();
    let wanted: Vec<(String, RepoPath)> = folders.iter().cloned().zip(files).collect();
    let made = tokio::task::spawn_blocking(move || {
        // One that is no longer empty needs no such file.
        wanted
            .into_iter()
            .filter(|(folder, file)| {
                empty.contains(folder)
                    && std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(root.join(file.as_str()))
                        .is_ok()
            })
            .map(|(folder, _)| folder)
            .collect::<Vec<_>>()
    })
    .await
    .map_err(join_error)?;
    let outcome = format!("{} of {}", made.len(), folders.len());
    journal(
        state,
        &repo,
        "keep_folders",
        barrage_git::KEEP.into(),
        outcome,
    )
    .await;
    Ok(made)
}

/// Takes [`keep_folders`] back. A file that got content meanwhile stays.
pub async fn undo_keep_folders(
    state: &AppState,
    repo: u64,
    folders: &[String],
) -> Result<(), ApiError> {
    let files = keep_files(folders)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let stays = tokio::task::spawn_blocking(move || {
        // Every other one goes, also when one stays.
        let mut stay = files.into_iter().filter(|file| {
            let path = root.join(file.as_str());
            let is_ours = std::fs::symlink_metadata(&path)
                .is_ok_and(|meta| meta.is_file() && meta.len() == 0);
            !is_ours || std::fs::remove_file(&path).is_err()
        });
        let first = stay.next();
        stay.for_each(drop);
        first
    })
    .await
    .map_err(join_error)?;
    let outcome = if stays.is_none() {
        "ok"
    } else {
        "file_changed"
    };
    journal(
        state,
        &repo,
        "undo_keep_folders",
        barrage_git::KEEP.into(),
        outcome.into(),
    )
    .await;
    match stays {
        Some(file) => Err(not_written(file.as_str(), &standard::WriteError::Changed)),
        None => Ok(()),
    }
}

fn keep_files(folders: &[String]) -> Result<Vec<RepoPath>, ApiError> {
    if folders.is_empty() {
        return Err(ApiError::invalid_input("no folder was chosen"));
    }
    let files: Vec<String> = folders
        .iter()
        .map(|folder| format!("{folder}/{}", barrage_git::KEEP))
        .collect();
    parse_paths(&files)
}

/// Removes the file that [`create`] wrote, only while it still says `text`.
pub async fn undo(state: &AppState, repo: u64, id: &str, text: String) -> Result<(), ApiError> {
    let file = file_of(id)?;
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::undo_create(&root, file, &text))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(file.name(), &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    journal(
        state,
        &repo,
        "undo_create_file",
        file.name().into(),
        outcome,
    )
    .await;
    result
}

/// What the rules in `text` would meet as the `.gitignore`. Writes nothing.
pub async fn preview(state: &AppState, repo: u64, text: &str) -> Result<PreviewView, ApiError> {
    let repo = state.repo(repo).await?;
    let met = repo.git.try_rules(text, &repo.cancel).await?;
    Ok(PreviewView {
        hidden: met.hidden.into(),
        tracked: met.tracked.into(),
    })
}

impl From<barrage_git::IgnoreRule> for RuleView {
    fn from(rule: barrage_git::IgnoreRule) -> Self {
        RuleView {
            ignores: rule.ignores(),
            source: rule.source,
            line: rule.line,
            pattern: rule.pattern,
        }
    }
}

/// What the rules hide on this computer. Read-only.
pub async fn ignored(state: &AppState, repo: u64) -> Result<Ignored, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.ignored_files(&repo.cancel).await?)
}

/// Which lines of the `.gitignore` do not do what they seem to. Read-only.
pub async fn check_rules(state: &AppState, repo: u64) -> Result<RuleCheck, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.check_rules(&repo.cancel).await?)
}

/// Paths that begin with `typed`, for a field that asks for one. Read-only.
pub async fn paths_like(
    state: &AppState,
    repo: u64,
    typed: String,
) -> Result<Vec<String>, ApiError> {
    let root = state.repo(repo).await?.root.clone();
    tokio::task::spawn_blocking(move || standard::paths_like(&root, &typed))
        .await
        .map_err(join_error)?
        .map_err(|e| unreadable(&e))
}

/// Ignored files that the project may need. Read-only.
pub async fn fresh_copy(state: &AppState, repo: u64) -> Result<FreshCopy, ApiError> {
    let repo = state.repo(repo).await?;
    Ok(repo.git.fresh_copy(&repo.cancel).await?)
}

/// The rules of the repository in `other` that are not here. Read-only.
pub async fn rules_to_copy(
    state: &AppState,
    repo: u64,
    other: String,
) -> Result<RuleLines, ApiError> {
    let root = state.repo(repo).await?.root.clone();
    tokio::task::spawn_blocking(move || standard::rules_to_copy(&root, other.as_ref()))
        .await
        .map_err(join_error)?
        .map_err(|e| unreadable(&e))
}

/// What [`copy_rules`] wrote into the two files, for [`undo_copy_rules`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopiedRules {
    pub ignore: AddedRules,
    pub attributes: AddedRules,
}

/// Adds lines to the end of the `.gitignore` and the `.gitattributes`: to
/// both, or to none when one of them cannot be written. Stages nothing.
pub async fn copy_rules(
    state: &AppState,
    repo: u64,
    ignore: Vec<String>,
    attributes: Vec<String>,
) -> Result<CopiedRules, ApiError> {
    let bad = |line: &String| line.trim().is_empty() || line.contains(['\n', '\r', '\0']);
    if ignore.iter().chain(&attributes).any(bad) {
        return Err(ApiError::invalid_input("a rule is one line"));
    }
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let [one, two] = both_files(&repo);
    let result = tokio::task::spawn_blocking(move || {
        let ignore =
            standard::ignore_in(&one, &ignore).map_err(|e| not_written(".gitignore", &e))?;
        match standard::ignore_in(&two, &attributes) {
            Ok(attributes) => Ok(CopiedRules { ignore, attributes }),
            Err(e) => {
                if !ignore.text.is_empty() {
                    standard::undo_ignore_in(&one, &ignore)
                        .map_err(|e| not_written(".gitignore", &e))?;
                }
                Err(not_written(".gitattributes", &e))
            }
        }
    })
    .await
    .map_err(join_error)?;
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "copy_rules", "rules".into(), outcome).await;
    result
}

fn both_files(repo: &OpenRepo) -> [PathBuf; 2] {
    [StandardFile::GitIgnore, StandardFile::GitAttributes].map(|f| repo.root.join(f.name()))
}

/// Takes [`copy_rules`] back, only while both files still end with it.
pub async fn undo_copy_rules(
    state: &AppState,
    repo: u64,
    copied: CopiedRules,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let [one, two] = both_files(&repo);
    let result = tokio::task::spawn_blocking(move || {
        let parts = [
            (&one, &copied.ignore, ".gitignore"),
            (&two, &copied.attributes, ".gitattributes"),
        ];
        let wrote = || parts.iter().filter(|(_, added, _)| !added.text.is_empty());
        for (file, added, name) in wrote() {
            let now = std::fs::read(file).map_err(|e| not_written(name, &e.into()))?;
            if !now.ends_with(added.text.as_bytes()) {
                return Err(not_written(name, &WriteError::Changed));
            }
        }
        for (file, added, name) in wrote() {
            standard::undo_ignore_in(file, added).map_err(|e| not_written(name, &e))?;
        }
        Ok(())
    })
    .await
    .map_err(join_error)?;
    let outcome = result
        .as_ref()
        .map_or_else(|e: &ApiError| e.kind.clone(), |()| "ok".into());
    journal(state, &repo, "undo_copy_rules", "rules".into(), outcome).await;
    result
}

/// Both texts go back to [`undo_remove_rule`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemovedRuleView {
    pub before: String,
    pub after: String,
}

/// Takes one line out of the `.gitignore`, only while it still says `rule`.
pub async fn remove_rule(
    state: &AppState,
    repo: u64,
    line: usize,
    rule: String,
) -> Result<RemovedRuleView, ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let result = tokio::task::spawn_blocking(move || standard::remove_rule(&root, line, &rule))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(".gitignore", &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |_| "ok".into());
    journal(state, &repo, "remove_rule", ".gitignore".into(), outcome).await;
    result.map(|removed| RemovedRuleView {
        before: removed.before,
        after: removed.after,
    })
}

/// Takes [`remove_rule`] back, only while nobody wrote since.
pub async fn undo_remove_rule(
    state: &AppState,
    repo: u64,
    before: String,
    after: String,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "repository_file").await?;
    let root = repo.root.clone();
    let removed = standard::RemovedRule { before, after };
    let result = tokio::task::spawn_blocking(move || standard::undo_remove_rule(&root, &removed))
        .await
        .map_err(join_error)?
        .map_err(|e| not_written(".gitignore", &e));
    let outcome = result
        .as_ref()
        .map_or_else(|e| e.kind.clone(), |()| "ok".into());
    let name = ".gitignore".to_owned();
    journal(state, &repo, "undo_remove_rule", name, outcome).await;
    result
}

/// Which rule decides about a file or folder. Read-only.
pub async fn why(state: &AppState, repo: u64, path: &str) -> Result<ReasonView, ApiError> {
    let repo = state.repo(repo).await?;
    let path = RepoPath::parse(path)?;
    let reason = repo.git.why_ignored(&path, &repo.cancel).await?;
    Ok(ReasonView {
        rule: reason.rule.map(Into::into),
        tracked: reason.tracked,
    })
}

/// Stages the removal of files that a rule ignores. They stay on the disk.
pub async fn stop_tracking(
    state: &AppState,
    repo: u64,
    paths: Vec<String>,
) -> Result<(), ApiError> {
    let (repo, _busy) = state.operate(repo, Worktree, "index").await?;
    let paths = paths
        .iter()
        .map(|p| RepoPath::parse(p))
        .collect::<Result<Vec<_>, _>>()?;
    let result = repo.git.stop_tracking(&paths, &repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => e.kind().as_str().to_owned(),
    };
    let detail = format!("{} file(s)", paths.len());
    journal(state, &repo, "stop_tracking", detail, outcome).await;
    Ok(result?)
}
