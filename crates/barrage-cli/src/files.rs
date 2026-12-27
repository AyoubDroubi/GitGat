//! The standard files of a repository and its ignore rules.

use std::fmt::Write as _;

use barrage_git::{
    IgnoreRule, RulePreview,
    standard::{self, FileState, IgnoreKind, StandardFile, UnrealChoice, WriteError},
};
use serde::Serialize;

use crate::{
    codes::{Code, Failure},
    commands::{Answer, Repo, blocking, cut_note, parse_path},
    output::{clean, reply},
};

/// The first paths of a list and how many there are in all.
#[derive(Serialize)]
struct Met {
    total: usize,
    paths: Vec<String>,
    truncated: bool,
}

impl Met {
    fn new(mut paths: Vec<String>, limit: usize) -> Self {
        let total = paths.len();
        paths.truncate(limit);
        Self {
            total,
            truncated: paths.len() < total,
            paths,
        }
    }

    /// The paths, one on each line, under `title`. Nothing when there are none.
    fn write(&self, title: &str, out: &mut String) {
        if self.total == 0 {
            return;
        }
        let _ = write!(out, "\n{title}: {}", self.total);
        for path in &self.paths {
            let _ = write!(out, "\n  {}", clean(path));
        }
        out.push_str(&cut_note(self.paths.len(), self.total));
    }
}

const HIDDEN: &str = "Files it hides";
const TRACKED: &str = "In Git already, so it does nothing for them";

#[derive(Serialize)]
struct Hides {
    /// Not in Git: they disappear from the list of changes.
    hidden: Met,
    /// In Git: a rule does nothing for them.
    tracked: Met,
}

impl Hides {
    fn new(met: RulePreview, limit: usize) -> Self {
        Self {
            hidden: Met::new(met.hidden, limit),
            tracked: Met::new(met.tracked, limit),
        }
    }

    fn write(&self, out: &mut String) {
        self.hidden.write(HIDDEN, out);
        self.tracked.write(TRACKED, out);
    }
}

fn unreadable(e: &std::io::Error) -> Failure {
    Failure::new(Code::Io, format!("the repository could not be read: {e}"))
}

// ---- files list ---------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Known {
    name: &'static str,
    /// `missing`, `found`, `utf16`, `wrongName` or `notAFile`.
    state: &'static str,
    /// How it is called on the disk.
    found_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Files {
    files: Vec<Known>,
    /// Folders with an Unreal project; `""` is the root.
    unreal_projects: Vec<String>,
    /// In Git although a rule ignores them.
    tracked_ignored: Met,
}

fn known(file: StandardFile, state: FileState) -> Known {
    let (state, found_name) = match state {
        FileState::Missing => ("missing", None),
        FileState::Found { name } => ("found", Some(name)),
        FileState::Utf16 { name } => ("utf16", Some(name)),
        FileState::WrongName { name } => ("wrongName", Some(name)),
        FileState::NotAFile { name } => ("notAFile", Some(name)),
    };
    Known {
        name: file.name(),
        state,
        found_name,
    }
}

pub async fn list(repo: &Repo<'_>, limit: usize) -> Answer {
    let root = repo.git.root().to_path_buf();
    let (states, unreal_projects) = blocking(move || {
        Ok((
            standard::standard_files(&root)?,
            standard::unreal_projects(&root)?,
        ))
    })
    .await?
    .map_err(|e| unreadable(&e))?;
    let tracked = repo.git.tracked_but_ignored(repo.cancel).await?;
    Ok(reply(
        Files {
            files: states.into_iter().map(|(f, s)| known(f, s)).collect(),
            unreal_projects,
            tracked_ignored: Met::new(tracked, limit),
        },
        |f| {
            let mut out = String::new();
            for file in &f.files {
                let name = clean(file.found_name.as_deref().unwrap_or(file.name));
                let word = match file.state {
                    "utf16" => "saved as UTF-16, which Git cannot read".to_owned(),
                    "wrongName" => format!("Git reads only {}", file.name),
                    "notAFile" => "a folder or a link, not a file".to_owned(),
                    state => state.to_owned(),
                };
                let _ = writeln!(out, "{name}: {word}");
            }
            let mut out = out.trim_end().to_owned();
            f.tracked_ignored
                .write("In Git although a rule ignores them", &mut out);
            out
        },
    ))
}

// ---- files create -------------------------------------------------------

#[derive(Serialize)]
struct Created {
    name: &'static str,
    /// What the text was made for. Only for the `.gitignore`.
    kind: Option<&'static str>,
    text: String,
    written: bool,
    /// What the rules meet. Only for the `.gitignore`.
    hides: Option<Hides>,
}

fn exists(name: &str) -> Failure {
    Failure::new(Code::AlreadyExists, format!("`{name}` is there already"))
}

pub async fn create(
    repo: &Repo<'_>,
    file: StandardFile,
    kind: Option<IgnoreKind>,
    choice: UnrealChoice,
    write: bool,
    limit: usize,
) -> Answer {
    let root = repo.git.root().to_path_buf();
    let is_ignore = file == StandardFile::GitIgnore;
    let (state, kind, text) = blocking(move || {
        let state = standard::standard_files(&root)?
            .into_iter()
            .find_map(|(f, state)| (f == file).then_some(state));
        let kind = match kind {
            Some(kind) => kind,
            None => IgnoreKind::guess(&root)?,
        };
        let text = standard::suggestion(&root, file, kind, choice)?;
        Ok((state, kind, text))
    })
    .await?
    .map_err(|e| unreadable(&e))?;
    if let Some(
        FileState::Found { name } | FileState::Utf16 { name } | FileState::NotAFile { name },
    ) = state
    {
        return Err(exists(&name));
    }
    let text = text.ok_or_else(|| {
        let message = format!("there is no text to suggest for {}", file.name());
        Failure::new(Code::Usage, message)
    })?;
    // Before writing: afterwards the rules would be in force already.
    let hides = if is_ignore {
        let met = repo.git.try_rules(&text, repo.cancel).await?;
        Some(Hides::new(met, limit))
    } else {
        None
    };
    if write {
        let (root, text) = (repo.git.root().to_path_buf(), text.clone());
        blocking(move || standard::create(&root, file, &text))
            .await?
            .map_err(|e| match e {
                WriteError::Exists => exists(file.name()),
                e => Failure::new(
                    Code::Io,
                    format!("{} could not be written: {e}", file.name()),
                ),
            })?;
    }
    Ok(reply(
        Created {
            name: file.name(),
            kind: is_ignore.then(|| kind.as_str()),
            text,
            written: write,
            hides,
        },
        |c| {
            let mut out = if c.written {
                format!("Wrote {}. It is not staged.", c.name)
            } else {
                format!("Nothing was written. With --write, {} would say:", c.name)
            };
            for line in c.text.lines() {
                let _ = write!(out, "\n  {}", clean(line));
            }
            if let Some(hides) = &c.hides {
                hides.write(&mut out);
            }
            out
        },
    ))
}

// ---- why and try-rule ---------------------------------------------------

#[derive(Serialize)]
struct Rule {
    /// The file that holds the rule.
    source: String,
    line: u32,
    pattern: String,
    /// False for a rule with `!`, which shows the file again.
    ignores: bool,
}

impl From<IgnoreRule> for Rule {
    fn from(rule: IgnoreRule) -> Self {
        Self {
            ignores: rule.ignores(),
            source: rule.source,
            line: rule.line,
            pattern: rule.pattern,
        }
    }
}

#[derive(Serialize)]
struct Why {
    path: String,
    /// Git holds the file, so no rule hides it.
    tracked: bool,
    /// The last rule that says something about it, or `null`.
    rule: Option<Rule>,
}

pub async fn why(repo: &Repo<'_>, path: &str) -> Answer {
    let path = parse_path(path)?;
    let reason = repo.git.why_ignored(&path, repo.cancel).await?;
    Ok(reply(
        Why {
            path: path.as_str().to_owned(),
            tracked: reason.tracked,
            rule: reason.rule.map(Rule::from),
        },
        |w| {
            let path = clean(&w.path);
            let Some(rule) = &w.rule else {
                return format!("No rule hides {path}");
            };
            let from = format!(
                "`{}` in {}, line {}",
                clean(&rule.pattern),
                clean(&rule.source),
                rule.line
            );
            match (rule.ignores, w.tracked) {
                (true, true) => format!("{path} is in Git already, so {from} does nothing for it"),
                (true, false) => format!("{path} is hidden by {from}"),
                (false, _) => format!("{path} is shown because of {from}"),
            }
        },
    ))
}

#[derive(Serialize)]
struct Tried {
    rule: String,
    #[serde(flatten)]
    hides: Hides,
}

pub async fn try_rule(repo: &Repo<'_>, rule: &str, limit: usize) -> Answer {
    let met = repo.git.try_rule(rule, repo.cancel).await?;
    Ok(reply(
        Tried {
            rule: rule.to_owned(),
            hides: Hides::new(met, limit),
        },
        |t| {
            let mut out = String::new();
            t.hides.write(&mut out);
            if out.is_empty() {
                format!("`{}` meets no file", clean(&t.rule))
            } else {
                out.trim_start().to_owned()
            }
        },
    ))
}
