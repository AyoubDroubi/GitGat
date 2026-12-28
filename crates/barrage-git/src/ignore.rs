//! Ignore rules: which one hides a file, what a new one would hide, and taking
//! ignored files out of Git without touching them on the disk.

use std::{
    ffi::{OsStr, OsString},
    io::Write,
    path::PathBuf,
};

use barrage_core::RepoPath;
use barrage_process::run;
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
