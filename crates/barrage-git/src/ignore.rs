//! Ignore rules: which one hides a file, what a new one would hide, and taking
//! ignored files out of Git without touching them on the disk.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    io::Write,
    path::{Path, PathBuf},
};

use barrage_core::RepoPath;
use barrage_process::run;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError,
    cli::{nul_separated, refuse_conflicts},
};

/// The last rule that says something about a path. It wins over the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreRule {
    /// The file with the rule: relative to the root with `/`, or absolute for
    /// the person's own list outside the repository.
    pub source: String,
    pub line: u32,
    pub pattern: String,
}

impl IgnoreRule {
    /// `false` for a `!` rule, which keeps the file visible.
    pub fn ignores(&self) -> bool {
        !self.pattern.starts_with('!')
    }
}

/// What the rules say about one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreReason {
    pub rule: Option<IgnoreRule>,
    /// Git holds the file already. Rules do nothing for it then.
    pub tracked: bool,
}

/// What a rule would meet, before it is written anywhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulePreview {
    /// Files that Git does not hold. They would be hidden.
    pub hidden: Vec<String>,
    /// Files that Git holds. The rule changes nothing for them.
    pub tracked: Vec<String>,
}

impl GitCli {
    /// The list of ignore rules that stays on this computer.
    pub fn own_ignore_file(&self) -> PathBuf {
        self.common_dir().join("info").join("exclude")
    }

    /// Which rule decides about `path`. Read-only.
    pub async fn why_ignored(
        &self,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<IgnoreReason, GitError> {
        // Without `--no-index` git says nothing about a tracked file.
        let out = run(
            self.command()
                .args(["--no-optional-locks", "check-ignore", "--no-index"])
                .args(["--verbose", "--non-matching", "-z", "--stdin"])
                .stdin(nul_separated(std::slice::from_ref(path))),
            cancel,
        )
        .await?;
        // Exit 1 means "no rule".
        if out.code != 0 && out.code != 1 {
            return Err(out.ensure_success("git check-ignore").unwrap_err().into());
        }
        Ok(IgnoreReason {
            rule: parse_rule(&out.stdout)?,
            tracked: self.is_tracked(path, cancel).await?,
        })
    }

    /// The files that `rule` alone would match, as a line of the `.gitignore`
    /// in the root. Files that another rule hides already count as well.
    /// Read-only.
    pub async fn try_rule(
        &self,
        rule: &str,
        cancel: &CancellationToken,
    ) -> Result<RulePreview, GitError> {
        if rule.trim().is_empty() || rule.contains(['\n', '\r', '\0']) {
            return Err(GitError::InvalidInput("a rule is one line".into()));
        }
        if rule.starts_with('#') {
            return Err(GitError::InvalidInput(
                "a line with # in front is a comment, not a rule".into(),
            ));
        }
        if rule.starts_with('!') {
            return Err(GitError::InvalidInput(
                "a rule with ! in front hides nothing by itself".into(),
            ));
        }
        let rule = OsString::from(format!("--exclude={rule}"));
        Ok(RulePreview {
            hidden: self.matched(&["--others".as_ref(), &rule], cancel).await?,
            tracked: self.matched(&["--cached".as_ref(), &rule], cancel).await?,
        })
    }

    /// Like [`GitCli::try_rule`] for the whole text of a `.gitignore` in the
    /// root, with its comments and `!` rules.
    pub async fn try_rules(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> Result<RulePreview, GitError> {
        // Beside the repository's own files, so that nothing sees it appear.
        let written = tempfile::NamedTempFile::new().and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            Ok(file.into_temp_path())
        });
        let file = written
            .map_err(|e| GitError::InvalidInput(format!("the rules cannot be tried: {e}")))?;
        let mut from = OsString::from("--exclude-from=");
        from.push(&file);
        Ok(RulePreview {
            hidden: self.matched(&["--others".as_ref(), &from], cancel).await?,
            tracked: self.matched(&["--cached".as_ref(), &from], cancel).await?,
        })
    }

    /// Folders without a file in them, which Git does not keep: only the
    /// innermost ones, and none that a rule hides. Read-only.
    pub async fn empty_folders(&self, cancel: &CancellationToken) -> Result<Vec<String>, GitError> {
        // A folder that git does not know stands for all that is in it.
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "ls-files", "--others", "-z"])
                    .args(["--directory", "--exclude-standard"]),
                "git ls-files",
                cancel,
            )
            .await?;
        let unknown: Vec<String> = out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| s.ends_with(b"/"))
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect();
        let root = self.root().to_owned();
        let empty = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            for folder in &unknown {
                find_empty(&root, folder.trim_end_matches('/'), &mut found);
            }
            found
        })
        .await
        .map_err(|e| GitError::InvalidInput(format!("the folders cannot be read: {e}")))?;
        let mut kept = Vec::new();
        for folder in empty {
            // Asked about the file that would keep it.
            let Ok(file) = RepoPath::parse(&format!("{folder}/{KEEP}")) else {
                continue;
            };
            let reason = self.why_ignored(&file, cancel).await?;
            if !reason.rule.is_some_and(|rule| rule.ignores()) {
                kept.push(folder);
            }
        }
        Ok(kept)
    }

    /// What the rules hide on this computer. Read-only.
    pub async fn ignored_files(&self, cancel: &CancellationToken) -> Result<Ignored, GitError> {
        let files = self.all_ignored(cancel).await?;
        if files.is_empty() {
            return Ok(Ignored::default());
        }
        let whole = [
            "--others",
            "--exclude-standard",
            "--directory",
            "--no-empty-directory",
        ];
        let folders = self.matched(&whole.map(OsStr::new), cancel).await?;
        Ok(gather(&files, folders))
    }

    /// Every file that a rule hides, also those in a hidden folder.
    pub(crate) async fn all_ignored(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        self.matched(&["--others", "--exclude-standard"].map(OsStr::new), cancel)
            .await
    }

    /// Files that Git holds although a rule ignores them. Read-only.
    pub async fn tracked_but_ignored(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        self.matched(
            &["--cached".as_ref(), "--exclude-standard".as_ref()],
            cancel,
        )
        .await
    }

    async fn matched(
        &self,
        which: &[&OsStr],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "ls-files", "--ignored", "-z"])
                    .args(which),
                "git ls-files",
                cancel,
            )
            .await?;
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect())
    }

    /// Takes files out of Git and leaves them on the disk. It is staged, not
    /// committed: [`GitCli::unstage`] takes it back. The commit removes the
    /// files from everybody else's folder with their next pull, so a person
    /// has to have read that first.
    ///
    /// Only files that a rule ignores: any other would show up as new at once.
    pub async fn stop_tracking(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.interruptible("stop tracking", self.stop_tracking_impl(paths, cancel))
            .await
    }

    async fn stop_tracking_impl(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }
        let ignored = self.tracked_but_ignored(cancel).await?;
        // By their exact text: git takes the names literally.
        if let Some(other) = paths
            .iter()
            .find(|p| !ignored.iter().any(|i| i == p.as_str()))
        {
            return Err(GitError::InvalidInput(format!(
                "`{}` is not a file that Git holds and a rule ignores",
                other.as_str()
            )));
        }
        let changes = self.status(cancel).await?;
        refuse_conflicts(
            changes.iter().filter(|c| paths.contains(&c.path)),
            "this would end a conflict without resolving it",
        )?;
        // Without `--force` git refuses a file whose staged content is nowhere
        // else.
        self.run_with_paths(&["rm", "--cached", "--quiet"], paths, cancel)
            .await
    }
}

/// More rows than a person reads; the numbers beside them are always whole.
const MOST_ROWS: usize = 500;

/// A folder that is ignored as a whole, with `/` at its end, or one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IgnoredRow {
    pub path: String,
    /// One of its files. A folder can be hidden by rules for what is in it, so
    /// only a file says which rule it is.
    pub example: String,
    pub files: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ignored {
    /// Sorted by path, at most [`MOST_ROWS`].
    pub rows: Vec<IgnoredRow>,
    pub row_count: usize,
    pub files: usize,
    /// Assets of Unreal in a `Content` folder: almost always a mistake.
    pub assets: usize,
}

fn gather(files: &[String], folders: Vec<String>) -> Ignored {
    let folders: BTreeSet<String> = folders.into_iter().filter(|f| f.ends_with('/')).collect();
    let mut rows: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
    for file in files {
        let folder = file
            .match_indices('/')
            .map(|(at, _)| &file[..=at])
            .find(|folder| folders.contains(*folder));
        rows.entry(folder.unwrap_or(file)).or_insert((0, file)).0 += 1;
    }
    Ignored {
        row_count: rows.len(),
        files: files.len(),
        assets: files.iter().filter(|f| is_content_asset(f)).count(),
        rows: rows
            .into_iter()
            .take(MOST_ROWS)
            .map(|(path, (files, example))| IgnoredRow {
                path: path.to_owned(),
                example: example.to_owned(),
                files,
            })
            .collect(),
    }
}

pub(crate) fn is_content_asset(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (lower.ends_with(".uasset") || lower.ends_with(".umap"))
        && (lower.starts_with("content/") || lower.contains("/content/"))
}

/// The empty file that keeps a folder in Git.
pub const KEEP: &str = ".gitkeep";
/// More than a person would go through one by one.
const MOST_EMPTY: usize = 200;

/// Adds the innermost folders below `folder` that hold nothing at all.
fn find_empty(root: &Path, folder: &str, found: &mut Vec<String>) {
    if found.len() >= MOST_EMPTY {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root.join(folder)) else {
        return;
    };
    let entries: Vec<_> = entries.flatten().collect();
    if entries.is_empty() {
        found.push(folder.to_owned());
        return;
    }
    // Another repository keeps its own folders.
    if entries.iter().any(|e| e.file_name() == ".git") {
        return;
    }
    for entry in entries {
        // Not through a link, which can lead out of the repository.
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && let Some(name) = entry.file_name().to_str()
        {
            find_empty(root, &format!("{folder}/{name}"), found);
        }
    }
}

/// `source NUL line NUL pattern NUL path NUL`; the first three are empty when
/// no rule matches.
fn parse_rule(out: &[u8]) -> Result<Option<IgnoreRule>, GitError> {
    let text = String::from_utf8_lossy(out);
    let mut fields = text.split('\0');
    let (Some(source), Some(line), Some(pattern), Some(_)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(GitError::Parse(
            "git check-ignore: a field is missing".into(),
        ));
    };
    if pattern.is_empty() {
        return Ok(None);
    }
    Ok(Some(IgnoreRule {
        source: source.to_owned(),
        line: line
            .parse()
            .map_err(|_| GitError::Parse(format!("git check-ignore: line `{line}`")))?,
        pattern: pattern.to_owned(),
    }))
}
