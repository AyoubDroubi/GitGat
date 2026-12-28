//! The standard files of a repository (`.gitignore` and the like): what state
//! they are in, what a new one would say, and writing them without ever
//! replacing something a person wrote.
//!
//! Only exact names in the root are written. Nothing here stages or commits.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use barrage_core::RepoPath;
use serde::{Deserialize, Serialize};

/// How deep below the root an Unreal project is looked for.
const PROJECT_DEPTH: usize = 2;
/// Folders that never hold the project itself.
const SKIPPED: [&str; 5] = [".git", "Saved", "Intermediate", "Binaries", "node_modules"];

/// A file that Gate knows, in the root of the repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandardFile {
    GitIgnore,
    GitAttributes,
    EditorConfig,
    Readme,
    License,
    Contributing,
    CodeOwners,
    GitModules,
    LfsConfig,
    Mailmap,
    BlameIgnoreRevs,
}

impl StandardFile {
    pub const ALL: [Self; 11] = [
        Self::GitIgnore,
        Self::GitAttributes,
        Self::EditorConfig,
        Self::Readme,
        Self::License,
        Self::Contributing,
        Self::CodeOwners,
        Self::GitModules,
        Self::LfsConfig,
        Self::Mailmap,
        Self::BlameIgnoreRevs,
    ];

    /// The name that is created.
    pub fn name(self) -> &'static str {
        match self {
            Self::GitIgnore => ".gitignore",
            Self::GitAttributes => ".gitattributes",
            Self::EditorConfig => ".editorconfig",
            Self::Readme => "README.md",
            Self::License => "LICENSE",
            Self::Contributing => "CONTRIBUTING.md",
            Self::CodeOwners => "CODEOWNERS",
            Self::GitModules => ".gitmodules",
            Self::LfsConfig => ".lfsconfig",
            Self::Mailmap => ".mailmap",
            Self::BlameIgnoreRevs => ".git-blame-ignore-revs",
        }
    }

    /// Whether `name` counts as this file. Git itself wants the exact name;
    /// people write a readme or a licence in several ways.
    fn is(self, name: &str) -> bool {
        let stem = |wanted: &[&str]| {
            let lower = name.to_ascii_lowercase();
            let stem = lower.split('.').next().unwrap_or_default();
            wanted.contains(&stem)
        };
        match self {
            Self::Readme => stem(&["readme"]),
            Self::License => stem(&["license", "licence", "copying"]),
            Self::Contributing => stem(&["contributing"]),
            _ => name == self.name(),
        }
    }

    /// A name that was meant to be this file, and that Git does not read.
    fn is_lookalike(self, name: &str) -> bool {
        matches!(self, Self::GitIgnore | Self::GitAttributes)
            && (name.eq_ignore_ascii_case(&format!("{}.txt", self.name()))
                || name.eq_ignore_ascii_case(&self.name()[1..]))
    }
}

/// What was found for one [`StandardFile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileState {
    Missing,
    /// `name` is how it is called on the disk.
    Found {
        name: String,
    },
    /// Git finds no rule in a UTF-16 file, and says nothing about it.
    Utf16 {
        name: String,
    },
    /// Only a file with a name that Git does not read.
    WrongName {
        name: String,
    },
    /// A folder or a link has the name. Gate leaves it alone.
    NotAFile {
        name: String,
    },
}

/// The state of every known file in `root`. Read-only.
pub fn standard_files(root: &Path) -> io::Result<Vec<(StandardFile, FileState)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if let Ok(name) = entry.file_name().into_string() {
            entries.push((name, entry.file_type()?));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    StandardFile::ALL
        .into_iter()
        .map(|file| {
            let state = if let Some((name, kind)) = entries.iter().find(|(name, _)| file.is(name)) {
                let name = name.clone();
                if !kind.is_file() {
                    FileState::NotAFile { name }
                } else if is_utf16(&first_bytes(&root.join(&name))?) {
                    FileState::Utf16 { name }
                } else {
                    FileState::Found { name }
                }
            } else if let Some((name, _)) = entries
                .iter()
                .find(|(name, kind)| kind.is_file() && file.is_lookalike(name))
            {
                FileState::WrongName { name: name.clone() }
            } else {
                FileState::Missing
            };
            Ok((file, state))
        })
        .collect()
}

fn first_bytes(path: &Path) -> io::Result<Vec<u8>> {
    use io::Read;
    let mut start = Vec::new();
    fs::File::open(path)?.take(2).read_to_end(&mut start)?;
    Ok(start)
}

fn is_utf16(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff])
}

/// The folders with a `.uproject`, relative to `root` with `/`, sorted. `""` is
/// the root itself.
pub fn unreal_projects(root: &Path) -> io::Result<Vec<String>> {
    projects(root, |files, _| {
        files.iter().any(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("uproject"))
        })
    })
}

/// The folders of Unity projects, like [`unreal_projects`].
pub fn unity_projects(root: &Path) -> io::Result<Vec<String>> {
    projects(root, |_, folders| {
        ["Assets", "ProjectSettings"]
            .iter()
            .all(|wanted| folders.iter().any(|name| name == wanted))
    })
}

/// The folders whose files and folders `is_project` accepts. It does not look
/// further inside a project.
fn projects(
    root: &Path,
    is_project: impl Fn(&[String], &[String]) -> bool,
) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    let mut open = vec![(String::new(), PROJECT_DEPTH)];
    while let Some((relative, depth)) = open.pop() {
        let (mut files, mut folders) = (Vec::new(), Vec::new());
        let entries = match fs::read_dir(root.join(&relative)) {
            Ok(entries) => entries,
            Err(e) if relative.is_empty() => return Err(e),
            // A folder that cannot be read holds no project that Gate can see.
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            if kind.is_file() {
                files.push(name);
            } else if kind.is_dir() {
                folders.push(name);
            }
        }
        if is_project(&files, &folders) {
            found.push(relative);
        } else if depth > 0 {
            for name in folders {
                if SKIPPED.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                    continue;
                }
                let next = if relative.is_empty() {
                    name
                } else {
                    format!("{relative}/{name}")
                };
                open.push((next, depth - 1));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// `path` as one literal piece of an ignore rule.
pub fn escaped(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if matches!(c, '\\' | '[' | ']' | '*' | '?' | '!' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    if out.ends_with(' ') {
        out.insert(out.len() - 1, '\\');
    }
    out
}

/// What the menu of a new file ignores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoreWhat {
    File,
    /// Every file with the same ending, in all folders.
    Kind,
    /// The folder that the file is in.
    Folder,
}

/// The rules that ignore `paths`, each once. `None` for a path without an
/// ending, or in the root, where there is no such rule.
pub fn rules_for(what: IgnoreWhat, paths: &[RepoPath]) -> Option<Vec<String>> {
    let mut rules: Vec<String> = Vec::new();
    for path in paths {
        let path = path.as_str();
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let rule = match what {
            IgnoreWhat::File => format!("/{}", escaped(path)),
            IgnoreWhat::Kind => {
                let (stem, ending) = name.rsplit_once('.')?;
                if stem.is_empty() || ending.is_empty() {
                    return None;
                }
                format!("*.{}", escaped(ending))
            }
            IgnoreWhat::Folder if folder.is_empty() => return None,
            IgnoreWhat::Folder => format!("/{}/", escaped(folder)),
        };
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    Some(rules)
}

/// What an Unreal project may leave out of Git on top of the usual.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnrealChoice {
    /// The built programs of plugins. Everybody needs Visual Studio then.
    pub plugin_programs: bool,
    /// Baked lighting. Everybody builds it again then.
    pub baked_lighting: bool,
}

/// The ignore rules for the Unreal projects in `folders` (see
/// [`unreal_projects`]). Every rule starts at the real folder: a bare `Saved/`
/// would also hide `Content/Saved`.
pub fn unreal_rules(folders: &[String], choice: UnrealChoice) -> Vec<String> {
    let mut rules = Vec::new();
    for folder in folders {
        let base = base_of(folder);
        for part in [
            "Saved/",
            "Intermediate/",
            "DerivedDataCache/",
            "Binaries/",
            "Plugins/**/Intermediate/",
            ".vs/",
            "*.sln",
        ] {
            rules.push(format!("{base}{part}"));
        }
        if choice.plugin_programs {
            rules.push(format!("{base}Plugins/**/Binaries/"));
        }
        if choice.baked_lighting {
            rules.push(format!("{base}Content/**/*_BuiltData.uasset"));
        }
    }
    rules
}

/// What kind of project the ignore rules are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoreKind {
    Unreal,
    DotNet,
    Node,
    Rust,
    Unity,
    Empty,
}

impl IgnoreKind {
    pub const ALL: [Self; 6] = [
        Self::Unreal,
        Self::DotNet,
        Self::Node,
        Self::Rust,
        Self::Unity,
        Self::Empty,
    ];

    /// The name in the command line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreal => "unreal",
            Self::DotNet => "dotnet",
            Self::Node => "node",
            Self::Rust => "rust",
            Self::Unity => "unity",
            Self::Empty => "empty",
        }
    }

    /// What the repository looks like. A game engine wins: its project may well
    /// have a `.sln` or a `package.json` beside it.
    pub fn guess(root: &Path) -> io::Result<Self> {
        if !unreal_projects(root)?.is_empty() {
            return Ok(Self::Unreal);
        }
        if !unity_projects(root)?.is_empty() {
            return Ok(Self::Unity);
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(root)? {
            names.push(entry?.file_name().to_string_lossy().to_ascii_lowercase());
        }
        let has = |name: &str| names.iter().any(|n| n == name);
        let ends = |end: &str| names.iter().any(|n| n.ends_with(end));
        Ok(if [".sln", ".slnx", ".csproj"].into_iter().any(ends) {
            Self::DotNet
        } else if has("cargo.toml") {
            Self::Rust
        } else if has("package.json") {
            Self::Node
        } else {
            Self::Empty
        })
    }
}

/// The text a new file starts with, for a person to read and change first.
/// `None` for a file that Gate has no words for: a licence is a decision, and
/// the rare ones are written by the tools that use them.
pub fn suggestion(
    root: &Path,
    file: StandardFile,
    kind: IgnoreKind,
    choice: UnrealChoice,
) -> io::Result<Option<String>> {
    let text = match file {
        StandardFile::GitIgnore => ignore_text(root, kind, choice)?,
        StandardFile::GitAttributes => {
            "# Git keeps text files with the same line ends for everybody\n\
             * text=auto\n"
                .to_owned()
        }
        StandardFile::EditorConfig => "root = true\n\n\
             [*]\n\
             charset = utf-8\n\
             insert_final_newline = true\n\
             trim_trailing_whitespace = true\n\n\
             # Two spaces at the end of a line mean something there\n\
             [*.md]\n\
             trim_trailing_whitespace = false\n"
            .to_owned(),
        StandardFile::Readme => {
            let name = root.file_name().unwrap_or_default().to_string_lossy();
            format!("# {name}\n\nWhat it is, and how to open it.\n")
        }
        StandardFile::Contributing => "# Contributing\n\n\
             1. Pull before you start.\n\
             2. Work on a branch of your own.\n\
             3. Say in the commit message what changed and why.\n"
            .to_owned(),
        // Only an example: a made-up name would ask a stranger for reviews.
        StandardFile::CodeOwners => "# A folder and who reviews changes in it, one on each line:\n\
             # /docs/ @name\n"
            .to_owned(),
        StandardFile::License
        | StandardFile::GitModules
        | StandardFile::LfsConfig
        | StandardFile::Mailmap
        | StandardFile::BlameIgnoreRevs => return Ok(None),
    };
    Ok(Some(text))
}

fn ignore_text(root: &Path, kind: IgnoreKind, choice: UnrealChoice) -> io::Result<String> {
    // Without a project yet, it will most likely be in the root.
    let or_root = |found: Vec<String>| {
        if found.is_empty() {
            vec![String::new()]
        } else {
            found
        }
    };
    let (why, rules) = match kind {
        IgnoreKind::Unreal => (
            "Unreal and Visual Studio make these again by themselves",
            unreal_rules(&or_root(unreal_projects(root)?), choice),
        ),
        IgnoreKind::Unity => (
            "Unity and Visual Studio make these again by themselves",
            or_root(unity_projects(root)?)
                .iter()
                .flat_map(|folder| {
                    let base = base_of(folder);
                    [
                        "Library/",
                        "Temp/",
                        "Obj/",
                        "Logs/",
                        "UserSettings/",
                        ".vs/",
                        "*.csproj",
                        "*.sln",
                    ]
                    .map(|part| format!("{base}{part}"))
                })
                .collect(),
        ),
        IgnoreKind::DotNet => (
            "Builds and Visual Studio make these again by themselves",
            ["bin/", "obj/", "TestResults/", ".vs/", "*.user"]
                .map(str::to_owned)
                .to_vec(),
        ),
        IgnoreKind::Node => (
            "npm and builds make these again; .env files often hold passwords",
            [
                "node_modules/",
                "/dist/",
                ".angular/",
                "/coverage/",
                "npm-debug.log*",
                ".env",
                ".env.*",
                "!.env.example",
            ]
            .map(str::to_owned)
            .to_vec(),
        ),
        IgnoreKind::Rust => (
            "Cargo makes this again by itself",
            vec!["target/".to_owned()],
        ),
        IgnoreKind::Empty => ("One rule on each line", Vec::new()),
    };
    let mut text = format!("# {why}\n");
    for rule in rules {
        text.push_str(&rule);
        text.push('\n');
    }
    Ok(text)
}

/// The start of a rule about something inside `folder` (`""` is the root).
fn base_of(folder: &str) -> String {
    if folder.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}/", escaped(folder))
    }
}

/// Why a file was left as it is.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("the file already exists")]
    Exists,
    #[error("the file changed in the meantime")]
    Changed,
    #[error("the file is saved as UTF-16, which Git cannot read")]
    Utf16,
    #[error("it holds signs that are not UTF-8, so Gate leaves it as it is")]
    NotText,
    #[error("it is a folder or a link, not a file")]
    NotAFile,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Writes a new file into the root. Never replaces one, not even one that
/// appeared a moment ago.
pub fn create(root: &Path, file: StandardFile, text: &str) -> Result<PathBuf, WriteError> {
    let path = root.join(file.name());
    create_at(&path, text.as_bytes())?;
    Ok(path)
}

fn create_at(path: &Path, text: &[u8]) -> Result<(), WriteError> {
    let mut new = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(new) => new,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(WriteError::Exists),
        Err(e) => return Err(e.into()),
    };
    if let Err(e) = new.write_all(text).and_then(|()| new.sync_all()) {
        drop(new);
        // It is the half of a file that this call made.
        let _ = fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

/// What [`repair`] did, for [`undo_repair`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Repair {
    /// It was called `from`.
    Renamed { from: String },
    /// It was UTF-16.
    Recoded { big_endian: bool },
}

/// Makes a file readable for Git: gives it its real name, or saves it again as
/// UTF-8. Never replaces another file.
pub fn repair(root: &Path, file: StandardFile) -> Result<Repair, WriteError> {
    let state = standard_files(root)?
        .into_iter()
        .find_map(|(f, state)| (f == file).then_some(state));
    match state {
        Some(FileState::WrongName { name }) => {
            move_file(&root.join(&name), &root.join(file.name()))?;
            Ok(Repair::Renamed { from: name })
        }
        Some(FileState::Utf16 { name }) => {
            let path = root.join(name);
            let before = read_plain(&path)?;
            let big_endian = before.starts_with(&[0xfe, 0xff]);
            let text = from_utf16(&before, big_endian).ok_or(WriteError::Utf16)?;
            replace_at(&path, &before, text.as_bytes())?;
            Ok(Repair::Recoded { big_endian })
        }
        _ => Err(WriteError::Changed),
    }
}

/// Takes [`repair`] back.
pub fn undo_repair(root: &Path, file: StandardFile, done: &Repair) -> Result<(), WriteError> {
    let path = root.join(file.name());
    match done {
        Repair::Renamed { from } if file.is_lookalike(from) => move_file(&path, &root.join(from)),
        Repair::Renamed { .. } => Err(WriteError::Changed),
        Repair::Recoded { big_endian } => {
            let now = read_plain(&path)?;
            let text = std::str::from_utf8(&now).map_err(|_| WriteError::Changed)?;
            replace_at(&path, &now, &to_utf16(text, *big_endian))
        }
    }
}

/// `fs::rename` would replace a file that is there already.
fn move_file(from: &Path, to: &Path) -> Result<(), WriteError> {
    let text = read_plain(from)?;
    create_at(to, &text)?;
    if read_plain(from).is_ok_and(|now| now == text) {
        fs::remove_file(from)?;
    }
    Ok(())
}

/// `None` when it is not whole.
fn from_utf16(bytes: &[u8], big_endian: bool) -> Option<String> {
    let (pairs, rest) = bytes.get(2..)?.as_chunks::<2>();
    let units = pairs.iter().map(|pair| {
        if big_endian {
            u16::from_be_bytes(*pair)
        } else {
            u16::from_le_bytes(*pair)
        }
    });
    rest.is_empty()
        .then(|| char::decode_utf16(units).collect::<Result<_, _>>().ok())
        .flatten()
}

fn to_utf16(text: &str, big_endian: bool) -> Vec<u8> {
    std::iter::once(0xfeff)
        .chain(text.encode_utf16())
        .flat_map(|unit| {
            if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            }
        })
        .collect()
}

/// Takes [`create`] back, only while the file still says what was written.
pub fn undo_create(root: &Path, file: StandardFile, text: &str) -> Result<(), WriteError> {
    let path = root.join(file.name());
    if read_plain(&path)? != text.as_bytes() {
        return Err(WriteError::Changed);
    }
    Ok(fs::remove_file(path)?)
}

/// Whether [`undo_create`] would still work, or with `added` [`undo_add_rules`].
pub fn can_undo(root: &Path, file: StandardFile, text: &str, added: bool) -> bool {
    read_plain(&root.join(file.name())).is_ok_and(|now| {
        if added {
            now.ends_with(text.as_bytes())
        } else {
            now == text.as_bytes()
        }
    })
}

/// `before` with `rules` at its end. What a person wrote stays byte for byte;
/// a rule that is already a line of its own is not added again, except one with
/// `!` that a later line undoes. `None` when nothing is missing.
pub fn with_rules(before: &[u8], rules: &[String]) -> Result<Option<Vec<u8>>, WriteError> {
    if is_utf16(before) {
        return Err(WriteError::Utf16);
    }
    let body = before.strip_prefix(b"\xef\xbb\xbf").unwrap_or(before);
    let text = String::from_utf8_lossy(body);
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let crlf = body.windows(2).filter(|w| w == b"\r\n").count();
    let all = body.iter().filter(|b| **b == b'\n').count();
    let end: &[u8] = if crlf * 2 > all { b"\r\n" } else { b"\n" };
    let mut after = before.to_vec();
    for rule in rules {
        if has_line(&lines, rule) {
            continue;
        }
        if !body.is_empty() && !after.ends_with(b"\n") {
            after.extend_from_slice(end);
        }
        after.extend_from_slice(rule.as_bytes());
        after.extend_from_slice(end);
        lines.push(rule);
    }
    Ok((after != before).then_some(after))
}

/// Whether `rule` is one of `lines`. In git the last line that fits wins, so one
/// with `!` counts only while no line after it hides the same again.
fn has_line(lines: &[&str], rule: &str) -> bool {
    let Some(at) = lines.iter().rposition(|line| *line == rule) else {
        return false;
    };
    rule.strip_prefix('!').is_none_or(|kept| {
        !lines[at + 1..]
            .iter()
            .any(|line| !line.is_empty() && !line.starts_with(['#', '!']) && hides(line, kept))
    })
}

/// Those of `rules` that the `.gitignore` in `before` does not have yet, also
/// not in another spelling: `Saved/` and `Saved/*` say enough about `/Saved/`.
/// A rule that would hide again what a line with `!` keeps is left out as well:
/// at the end of the file it would win. When `rules` have that line too, both
/// are missing, and the line with `!` comes after the rule once more.
/// Only a comparison of words. Git itself is asked before a rule is added.
pub fn missing_rules(before: &[u8], rules: &[String]) -> Vec<String> {
    compare_rules(before, rules).0
}

/// Those of `rules` that [`missing_rules`] leaves out because of a line with
/// `!`, each with that line.
pub fn left_out_rules(before: &[u8], rules: &[String]) -> Vec<(String, String)> {
    compare_rules(before, rules).1
}

/// The missing rules, and those left out with the line that is the reason.
fn compare_rules(before: &[u8], rules: &[String]) -> (Vec<String>, Vec<(String, String)>) {
    let bare = |rule: &str| {
        let rule = rule.trim_start_matches('/').replace("**", "*");
        let rule = rule.strip_prefix("*/").unwrap_or(&rule);
        let rule = rule.strip_suffix("/*").unwrap_or(rule);
        rule.trim_end_matches('/').to_owned()
    };
    // `.env*` says enough about `.env.local`.
    let covers = |line: &str, wanted: &str| {
        line == wanted
            || line.strip_suffix('*').is_some_and(|start| {
                !start.contains(['*', '?', '['])
                    && wanted
                        .strip_prefix(start)
                        .is_some_and(|rest| !rest.contains('/'))
            })
    };
    let text = String::from_utf8_lossy(before);
    let mut lines: Vec<&str> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let (kept, hidden): (Vec<&str>, Vec<&str>) =
        lines.iter().partition(|line| line.starts_with('!'));
    let there: Vec<(String, bool)> = hidden
        .into_iter()
        .map(|line| {
            // Without a slash before its end, a rule counts in every folder.
            let anywhere = line.starts_with("**/") || !line.trim_end_matches('/').contains('/');
            (bare(line), anywhere)
        })
        .collect();
    let is_there = |rule: &str| {
        let wanted = bare(rule);
        let last = wanted.rsplit('/').next().unwrap_or_default();
        there
            .iter()
            .any(|(line, anywhere)| covers(line, &wanted) || (*anywhere && covers(line, last)))
    };
    let (mut missing, mut left_out) = (Vec::new(), Vec::new());
    for (at, rule) in rules.iter().enumerate() {
        if rule.starts_with('!') {
            if has_line(&lines, rule) {
                continue;
            }
        } else if is_there(rule) {
            continue;
        } else if let Some(line) = kept
            .iter()
            .find(|line| hides(rule, &line[1..]) && !rules[at + 1..].iter().any(|r| r == *line))
        {
            left_out.push((rule.clone(), (*line).to_owned()));
            continue;
        }
        lines.push(rule);
        missing.push(rule.clone());
    }
    (missing, left_out)
}

/// Whether `rule` hides what the rule `kept` is about, or a folder it is in.
fn hides(rule: &str, kept: &str) -> bool {
    fn parts(rule: &str) -> (Vec<&str>, bool) {
        // Without a slash before its end, a rule counts in every folder.
        let anywhere = !rule.trim_end_matches('/').contains('/');
        (rule.trim_matches('/').split('/').collect(), anywhere)
    }
    fn fits(pattern: &[u8], name: &[u8]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some((b'*', rest)) => (0..=name.len()).any(|at| fits(rest, &name[at..])),
            Some((first, rest)) => name.split_first().is_some_and(|(letter, more)| {
                (*first == b'?' || first == letter) && fits(rest, more)
            }),
        }
    }
    fn reaches(rule: &[&str], path: &[&str]) -> bool {
        match rule.split_first() {
            None => true,
            Some((&"**", rest)) => (0..=path.len()).any(|at| reaches(rest, &path[at..])),
            Some((first, rest)) => path.split_first().is_some_and(|(name, more)| {
                fits(first.as_bytes(), name.as_bytes()) && reaches(rest, more)
            }),
        }
    }
    let (mut rule, rule_anywhere) = parts(rule);
    let (kept, kept_anywhere) = parts(kept);
    // Both about a name in any folder, or the rule about one of those folders.
    let last = [*rule.last().unwrap_or(&"")];
    if rule_anywhere {
        rule.insert(0, "**");
    }
    reaches(&rule, &kept) || (kept_anywhere && reaches(&last, &kept))
}

/// Adds `rules` to the end of the `.gitignore` (see [`with_rules`]). Returns
/// exactly what was added, for [`undo_add_rules`].
pub fn add_rules(root: &Path, rules: &[String]) -> Result<String, WriteError> {
    let file = StandardFile::GitIgnore;
    let before = read_plain(&root.join(file.name()))?;
    let Some(after) = with_rules(&before, rules)? else {
        return Ok(String::new());
    };
    replace(root, file, &before, &after)?;
    Ok(String::from_utf8_lossy(&after[before.len()..]).into_owned())
}

/// Takes [`add_rules`] back, only while the file still ends with `added`.
/// What was changed above it stays.
pub fn undo_add_rules(root: &Path, added: &str) -> Result<(), WriteError> {
    let file = StandardFile::GitIgnore;
    let now = read_plain(&root.join(file.name()))?;
    let before = now
        .strip_suffix(added.as_bytes())
        .ok_or(WriteError::Changed)?;
    replace(root, file, &now, before)
}

/// Most paths that [`paths_like`] gives.
const MOST_PATHS: usize = 20;

/// What stands in the folder of `typed` and begins with the rest of it, as
/// Windows compares names. Folders end in `/`. Reads that one folder only.
pub fn paths_like(root: &Path, typed: &str) -> io::Result<Vec<String>> {
    let typed = typed.replace('\\', "/");
    let (folder, start) = typed.rsplit_once('/').unwrap_or(("", &typed));
    let mut dir = root.to_path_buf();
    if !folder.is_empty() {
        // Nothing outside the repository, also not behind a link.
        let Ok(path) = RepoPath::parse(folder) else {
            return Ok(Vec::new());
        };
        for part in path.as_str().split('/') {
            dir.push(part);
            match fs::symlink_metadata(&dir) {
                Ok(found) if found.is_dir() => {}
                _ => return Ok(Vec::new()),
            }
        }
    }
    let start = start.to_lowercase();
    let mut found = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.to_lowercase().starts_with(&start) || (folder.is_empty() && name == ".git") {
            continue;
        }
        let end = if entry.file_type()?.is_dir() { "/" } else { "" };
        found.push(if folder.is_empty() {
            format!("{name}{end}")
        } else {
            format!("{folder}/{name}{end}")
        });
    }
    found.sort_by_key(|path| (!path.ends_with('/'), path.to_lowercase()));
    found.truncate(MOST_PATHS);
    Ok(found)
}

/// Lines of two rule files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RuleLines {
    pub ignore: Vec<String>,
    pub attributes: Vec<String>,
}

/// The rules that the files in `other` have and those in `root` do not.
pub fn rules_to_copy(root: &Path, other: &Path) -> io::Result<RuleLines> {
    let (ignore, attributes) = (
        StandardFile::GitIgnore.name(),
        StandardFile::GitAttributes.name(),
    );
    let here = match fs::read(root.join(ignore)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    // Spaces say nothing in a line of attributes.
    let plain = |line: &String| line.split_whitespace().collect::<Vec<_>>().join(" ");
    let known: Vec<String> = rules_in(&root.join(attributes))?
        .iter()
        .map(plain)
        .collect();
    let mut missing: Vec<String> = Vec::new();
    for line in rules_in(&other.join(attributes))?.iter().map(plain) {
        if !known.contains(&line) && !missing.contains(&line) {
            missing.push(line);
        }
    }
    Ok(RuleLines {
        ignore: missing_rules(&here, &rules_in(&other.join(ignore))?),
        attributes: missing,
    })
}

/// What [`remove_rule`] changed: the whole text before and after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedRule {
    pub before: String,
    pub after: String,
}

/// Takes line `line` out of the `.gitignore`, only while it still says `rule`.
pub fn remove_rule(root: &Path, line: usize, rule: &str) -> Result<RemovedRule, WriteError> {
    let file = StandardFile::GitIgnore;
    let bytes = read_plain(&root.join(file.name()))?;
    let before = String::from_utf8(bytes).map_err(|_| WriteError::NotText)?;
    let lines: Vec<&str> = before.split_inclusive('\n').collect();
    let at = line.checked_sub(1).filter(|at| *at < lines.len());
    let at = at.ok_or(WriteError::Changed)?;
    let said = lines[at].trim_start_matches('\u{feff}');
    if said.trim_end_matches(['\n', '\r', ' ']) != rule.trim_end_matches(' ') {
        return Err(WriteError::Changed);
    }
    let mark = &lines[at][..lines[at].len() - said.len()];
    let after = [&lines[..at], &[mark], &lines[at + 1..]].concat().concat();
    replace(root, file, before.as_bytes(), after.as_bytes())?;
    Ok(RemovedRule { before, after })
}

/// Puts the text from before [`remove_rule`] back, only while nobody wrote since.
pub fn undo_remove_rule(root: &Path, removed: &RemovedRule) -> Result<(), WriteError> {
    let (now, before) = (removed.after.as_bytes(), removed.before.as_bytes());
    replace(root, StandardFile::GitIgnore, now, before)
}

/// The rules in a file, without its comments. Empty when there is none.
pub fn rules_in(path: &Path) -> io::Result<Vec<String>> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect())
}

/// What [`ignore_in`] wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedRules {
    /// Exactly what is new at the end of the file. Empty when all was there.
    pub text: String,
    /// The file was not there before.
    pub created: bool,
}

/// Adds `rules` to the end of a file with ignore rules (see [`with_rules`]),
/// and makes the file when there is none.
pub fn ignore_in(path: &Path, rules: &[String]) -> Result<AddedRules, WriteError> {
    let created = match fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => return Err(e.into()),
    };
    let before = if created {
        Vec::new()
    } else {
        read_plain(path)?
    };
    let Some(after) = with_rules(&before, rules)? else {
        return Ok(AddedRules::default());
    };
    if created {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        create_at(path, &after)?;
    } else {
        replace_at(path, &before, &after)?;
    }
    Ok(AddedRules {
        text: String::from_utf8_lossy(&after[before.len()..]).into_owned(),
        created,
    })
}

/// Takes [`ignore_in`] back, only while the file still ends with it. A file
/// that it made goes again, unless somebody wrote more into it.
pub fn undo_ignore_in(path: &Path, added: &AddedRules) -> Result<(), WriteError> {
    let now = read_plain(path)?;
    let before = now
        .strip_suffix(added.text.as_bytes())
        .ok_or(WriteError::Changed)?;
    if added.created && before.is_empty() {
        return Ok(fs::remove_file(path)?);
    }
    replace_at(path, &now, before)
}

/// A licence that a person can choose. Gate recommends none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Licence {
    Mit,
    Apache2,
    Gpl3,
}

/// The text of a licence. Only MIT names its owner; the other two are used
/// word for word, and their own text says where a name goes.
pub fn licence_text(licence: Licence, year: u16, holder: &str) -> String {
    match licence {
        Licence::Mit => include_str!("licences/mit.txt")
            .replace("{year}", &year.to_string())
            .replace("{holder}", holder.trim()),
        Licence::Apache2 => include_str!("licences/apache-2.0.txt").to_owned(),
        Licence::Gpl3 => include_str!("licences/gpl-3.0.txt").to_owned(),
    }
}

/// Replaces the content of a file in the root, only while it still says
/// `before`. The new text is complete on the disk before it takes the place of
/// the old one.
pub fn replace(
    root: &Path,
    file: StandardFile,
    before: &[u8],
    after: &[u8],
) -> Result<(), WriteError> {
    replace_at(&root.join(file.name()), before, after)
}

fn replace_at(path: &Path, before: &[u8], after: &[u8]) -> Result<(), WriteError> {
    let mut new = tempfile::Builder::new()
        .prefix(".barrage-")
        .tempfile_in(path.parent().unwrap_or(Path::new("")))?;
    new.write_all(after)?;
    new.as_file().sync_all()?;
    if read_plain(path)? != before {
        return Err(WriteError::Changed);
    }
    new.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// The content of a real file. A link could lead out of the repository.
fn read_plain(path: &Path) -> Result<Vec<u8>, WriteError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(fs::read(path)?),
        Ok(_) => Err(WriteError::NotAFile),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(WriteError::Changed),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_git_cannot_read_is_repaired_and_taken_back() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let ignore = StandardFile::GitIgnore;
        fs::write(root.join(".gitignore.txt"), "Saved/\n").unwrap();
        let done = repair(root, ignore).unwrap();
        assert_eq!(fs::read(root.join(".gitignore")).unwrap(), b"Saved/\n");
        assert!(!root.join(".gitignore.txt").exists());
        assert!(repair(root, ignore).is_err(), "nothing is wrong any more");
        undo_repair(root, ignore, &done).unwrap();
        assert!(!root.join(".gitignore").exists());
        assert!(root.join(".gitignore.txt").exists());

        for big_endian in [false, true] {
            let before = to_utf16("# ملفات 🎮\r\nSaved/\r\n", big_endian);
            let path = root.join(".gitattributes");
            fs::write(&path, &before).unwrap();
            let file = StandardFile::GitAttributes;
            let done = repair(root, file).unwrap();
            assert_eq!(done, Repair::Recoded { big_endian });
            let now = fs::read_to_string(&path).unwrap();
            assert_eq!(now, "# ملفات 🎮\r\nSaved/\r\n");
            undo_repair(root, file, &done).unwrap();
            assert_eq!(fs::read(&path).unwrap(), before);
            // Half a letter: it stays as it is.
            fs::write(&path, &before[..before.len() - 1]).unwrap();
            assert!(repair(root, file).is_err());
            assert_eq!(fs::read(&path).unwrap(), before[..before.len() - 1]);
        }
        let other = Repair::Renamed {
            from: "../x".into(),
        };
        assert!(undo_repair(root, ignore, &other).is_err());
    }

    fn state(root: &Path, file: StandardFile) -> FileState {
        let all = standard_files(root).unwrap();
        all.into_iter().find(|(f, _)| *f == file).unwrap().1
    }

    fn rules(rules: &[&str]) -> Vec<String> {
        rules.iter().map(|r| (*r).to_owned()).collect()
    }

    fn added(before: &[u8], new: &[&str]) -> Vec<u8> {
        with_rules(before, &rules(new)).unwrap().unwrap()
    }

    #[test]
    fn an_empty_folder_misses_every_file() {
        let dir = tempfile::tempdir().unwrap();
        let all = standard_files(dir.path()).unwrap();
        assert_eq!(all.len(), StandardFile::ALL.len());
        assert!(all.iter().all(|(_, s)| *s == FileState::Missing));
    }

    #[test]
    fn a_readme_counts_however_it_is_written_but_gitignore_only_exactly() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("ReadMe.txt"), "x").unwrap();
        fs::write(dir.path().join(".gitignore.txt"), "x").unwrap();
        assert_eq!(
            state(dir.path(), StandardFile::Readme),
            FileState::Found {
                name: "ReadMe.txt".into()
            }
        );
        assert_eq!(
            state(dir.path(), StandardFile::GitIgnore),
            FileState::WrongName {
                name: ".gitignore.txt".into()
            }
        );
    }

    #[test]
    fn a_utf16_file_and_a_folder_are_named_as_what_they_are() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".gitignore"), b"\xff\xfeS\0").unwrap();
        fs::create_dir(dir.path().join("LICENSE")).unwrap();
        assert_eq!(
            state(dir.path(), StandardFile::GitIgnore),
            FileState::Utf16 {
                name: ".gitignore".into()
            }
        );
        assert_eq!(
            state(dir.path(), StandardFile::License),
            FileState::NotAFile {
                name: "LICENSE".into()
            }
        );
    }

    #[test]
    fn projects_are_found_in_the_root_and_two_folders_down() {
        let dir = tempfile::tempdir().unwrap();
        assert!(unreal_projects(dir.path()).unwrap().is_empty());
        for path in ["Games/لعبة", "Tools/a/b", "Saved/Old"] {
            fs::create_dir_all(dir.path().join(path)).unwrap();
            fs::write(dir.path().join(path).join("P.uproject"), "{}").unwrap();
        }
        // Three folders down is too deep, and Saved is never a project.
        assert_eq!(unreal_projects(dir.path()).unwrap(), ["Games/لعبة"]);
        fs::write(dir.path().join("Root.uproject"), "{}").unwrap();
        assert_eq!(unreal_projects(dir.path()).unwrap(), [""]);
    }

    #[test]
    fn unreal_rules_start_at_the_folder_of_the_project() {
        let usual = unreal_rules(&rules(&["Game [1]"]), UnrealChoice::default());
        assert_eq!(usual[0], r"/Game \[1\]/Saved/");
        assert!(usual.iter().all(|r| r.starts_with('/')));
        assert!(!usual.iter().any(|r| r.contains("Plugins/**/Binaries")));
        let all = UnrealChoice {
            plugin_programs: true,
            baked_lighting: true,
        };
        let more = unreal_rules(&rules(&[""]), all);
        assert_eq!(more[0], "/Saved/");
        assert!(more.contains(&"/Plugins/**/Binaries/".to_owned()));
        assert!(more.contains(&"/Content/**/*_BuiltData.uasset".to_owned()));
    }

    #[test]
    fn the_kind_is_what_the_repository_looks_like() {
        let dir = tempfile::tempdir().unwrap();
        let guess = || IgnoreKind::guess(dir.path()).unwrap();
        assert_eq!(guess(), IgnoreKind::Empty);
        for (file, kind) in [
            ("package.json", IgnoreKind::Node),
            ("Cargo.toml", IgnoreKind::Rust),
            ("Game.sln", IgnoreKind::DotNet),
            ("Game.uproject", IgnoreKind::Unreal),
        ] {
            fs::write(dir.path().join(file), "").unwrap();
            assert_eq!(guess(), kind, "{file}");
        }
    }

    #[test]
    fn a_unity_project_in_a_folder_gets_rules_that_start_there() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("Client/Assets/Library")).unwrap();
        fs::create_dir_all(dir.path().join("Client/ProjectSettings")).unwrap();
        assert_eq!(unity_projects(dir.path()).unwrap(), ["Client"]);
        let text = suggested(dir.path(), StandardFile::GitIgnore, IgnoreKind::Unity).unwrap();
        assert!(text.contains("\n/Client/Library/\n"));
    }

    fn suggested(root: &Path, file: StandardFile, kind: IgnoreKind) -> Option<String> {
        suggestion(root, file, kind, UnrealChoice::default()).unwrap()
    }

    #[test]
    fn every_suggestion_is_whole_lines_and_a_licence_is_never_suggested() {
        let dir = tempfile::tempdir().unwrap();
        for file in StandardFile::ALL {
            if let Some(text) = suggested(dir.path(), file, IgnoreKind::Empty) {
                assert!(text.ends_with('\n') && !text.contains('\r'), "{file:?}");
                assert!(text.lines().all(|l| !l.starts_with(' ')), "{file:?}");
            }
        }
        let licence = suggested(dir.path(), StandardFile::License, IgnoreKind::Empty);
        assert_eq!(licence, None);
    }

    #[test]
    fn a_name_is_escaped_so_that_it_means_itself() {
        assert_eq!(escaped("[old] #1!"), r"\[old\] \#1\!");
        assert_eq!(escaped("end "), "end\\ ");
        assert_eq!(escaped("مستوى"), "مستوى");
    }

    #[test]
    fn new_rules_go_to_the_end_with_the_line_ends_of_the_file() {
        assert_eq!(added(b"", &["/a/"]), b"/a/\n");
        assert_eq!(added(b"x", &["/a/"]), b"x\n/a/\n");
        assert_eq!(added(b"x\r\ny\r\n", &["/a/"]), b"x\r\ny\r\n/a/\r\n");
        assert_eq!(added(b"x\r\ny", &["/a/"]), b"x\r\ny\r\n/a/\r\n");
        // Mixed: the kind that most lines have, and no old line changes.
        assert_eq!(added(b"x\ny\nz\r\n", &["/a/"]), b"x\ny\nz\r\n/a/\n");
        assert_eq!(added(b"\xef\xbb\xbfx\n", &["/a/"]), b"\xef\xbb\xbfx\n/a/\n");
        // Only a byte order mark: no empty line first.
        assert_eq!(added(b"\xef\xbb\xbf", &["/a/"]), b"\xef\xbb\xbf/a/\n");
    }

    #[test]
    fn a_rule_that_is_there_is_not_added_again() {
        let there = with_rules(b"/a/\r\n/b/", &rules(&["/a/", "/b/"])).unwrap();
        assert_eq!(there, None);
        assert_eq!(added(b"#/a/\n", &["/a/", "/a/"]), b"#/a/\n/a/\n");
    }

    #[test]
    fn a_rule_in_another_spelling_is_not_missing() {
        let missing = |before: &str, rule: &str| {
            !missing_rules(before.as_bytes(), &rules(&[rule])).is_empty()
        };
        for there in [
            "/Game/Saved/",
            "Game/Saved",
            "Game/Saved/*",
            "Saved/",
            "**/Saved/\r",
        ] {
            assert!(!missing(there, "/Game/Saved/"), "{there}");
        }
        // Another folder, and only a comment.
        for other in ["/Saved/", "Saved/*", "# /Game/Saved/", ""] {
            assert!(missing(other, "/Game/Saved/"), "{other}");
        }
        assert!(!missing(
            "Plugins/*/Intermediate/*",
            "/Plugins/**/Intermediate/"
        ));
        assert!(!missing("\u{feff}*.sln", "/*.sln"));
    }

    #[test]
    fn added_rules_are_taken_back_without_what_a_person_wrote_since() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".gitignore");
        fs::write(&path, "mine").unwrap();
        let added = add_rules(dir.path(), &rules(&["/a/", "/b/"])).unwrap();
        assert_eq!(added, "\n/a/\n/b/\n");
        assert_eq!(fs::read(&path).unwrap(), b"mine\n/a/\n/b/\n");
        assert_eq!(add_rules(dir.path(), &rules(&["/a/"])).unwrap(), "");
        fs::write(&path, "first\nmine\n/a/\n/b/\n").unwrap();
        undo_add_rules(dir.path(), &added).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first\nmine");
        let refused = undo_add_rules(dir.path(), &added);
        assert!(matches!(refused, Err(WriteError::Changed)));
    }

    #[test]
    fn a_path_is_completed_from_its_folder_and_never_from_outside() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        fs::create_dir_all(root.join("Content/Maps")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("Content/main.umap"), "").unwrap();
        fs::write(dir.path().join("secret.txt"), "").unwrap();
        let like = |typed: &str| paths_like(&root, typed).unwrap();
        assert_eq!(like(""), ["Content/"]);
        assert_eq!(like("con"), ["Content/"]);
        assert_eq!(like("Content/ma"), ["Content/Maps/", "Content/main.umap"]);
        assert_eq!(like("Content\\Maps/x"), Vec::<String>::new());
        assert_eq!(like("../s"), Vec::<String>::new());
        assert_eq!(like("nothing/here"), Vec::<String>::new());
    }

    #[test]
    fn only_lines_that_are_not_here_are_offered_from_another_repository() {
        let (here, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let nothing = rules_to_copy(here.path(), other.path()).unwrap();
        assert_eq!(nothing, RuleLines::default());
        fs::write(here.path().join(".gitignore"), "/Saved/\n").unwrap();
        fs::write(here.path().join(".gitattributes"), "*.psd   filter=lfs\n").unwrap();
        fs::write(other.path().join(".gitignore"), "# x\nSaved/\n/.vs/\n").unwrap();
        fs::write(
            other.path().join(".gitattributes"),
            "*.psd filter=lfs\n*.umap filter=lfs\n",
        )
        .unwrap();
        let found = rules_to_copy(here.path(), other.path()).unwrap();
        assert_eq!(found.ignore, ["/.vs/"]);
        assert_eq!(found.attributes, ["*.umap filter=lfs"]);
    }

    #[test]
    fn a_line_is_taken_out_and_put_back_unless_the_file_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".gitignore");
        fs::write(&path, "/a/\r\n# مهم\r\n/a/  \r\n/b/").unwrap();
        let wrong = remove_rule(dir.path(), 2, "/a/");
        assert!(matches!(wrong, Err(WriteError::Changed)));
        let removed = remove_rule(dir.path(), 3, "/a/").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "/a/\r\n# مهم\r\n/b/");
        undo_remove_rule(dir.path(), &removed).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), removed.before);
        let refused = undo_remove_rule(dir.path(), &removed);
        assert!(matches!(refused, Err(WriteError::Changed)));
    }

    #[test]
    fn a_licence_is_whole_and_only_mit_names_the_owner() {
        let mit = licence_text(Licence::Mit, 2026, " Studio \n");
        assert!(mit.contains("\nCopyright (c) 2026 Studio\n"));
        assert!(!mit.contains('{') && mit.ends_with("SOFTWARE.\n"));
        let apache = licence_text(Licence::Apache2, 2026, "Studio");
        assert!(apache.contains("Version 2.0, January 2004"));
        assert!(apache.contains("END OF TERMS AND CONDITIONS"));
        let gpl = licence_text(Licence::Gpl3, 2026, "Studio");
        assert!(gpl.contains("Version 3, 29 June 2007"));
        for text in [mit, apache, gpl] {
            assert!(!text.contains('\r') && text.ends_with('\n'));
        }
    }

    #[test]
    fn a_utf16_file_is_not_added_to() {
        let refused = with_rules(b"\xff\xfeS\0", &rules(&["/a/"]));
        assert!(matches!(refused, Err(WriteError::Utf16)));
    }

    #[test]
    fn creating_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = StandardFile::GitIgnore;
        create(dir.path(), file, "/a/\n").unwrap();
        let again = create(dir.path(), file, "other");
        assert!(matches!(again, Err(WriteError::Exists)));
        assert_eq!(fs::read(dir.path().join(".gitignore")).unwrap(), b"/a/\n");
    }

    #[test]
    fn undo_removes_only_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let file = StandardFile::Readme;
        create(dir.path(), file, "# A\n").unwrap();
        fs::write(dir.path().join("README.md"), "# A\nmine\n").unwrap();
        let refused = undo_create(dir.path(), file, "# A\n");
        assert!(matches!(refused, Err(WriteError::Changed)));
        fs::write(dir.path().join("README.md"), "# A\n").unwrap();
        undo_create(dir.path(), file, "# A\n").unwrap();
        assert!(!dir.path().join("README.md").exists());
    }

    #[test]
    fn a_file_that_changed_after_the_preview_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let file = StandardFile::GitIgnore;
        let path = dir.path().join(".gitignore");
        fs::write(&path, "newer\n").unwrap();
        let refused = replace(dir.path(), file, b"older\n", b"older\n/a/\n");
        assert!(matches!(refused, Err(WriteError::Changed)));
        assert_eq!(fs::read(&path).unwrap(), b"newer\n");
        replace(dir.path(), file, b"newer\n", b"newer\n/a/\n").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"newer\n/a/\n");
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
