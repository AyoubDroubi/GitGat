//! Finding commits by their words, and those that changed one file.

use std::path::Path;

use barrage_core::RepoPath;
use barrage_process::ProcessError;
use gix::revision::walk::Sorting;
use tokio_util::sync::CancellationToken;

use crate::{
    CommitSummary, GitCli, GitError,
    history::{commit_summaries, gix_err, open, summary_of},
};

/// A part of the history that was searched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    /// Newest first.
    pub commits: Vec<CommitSummary>,
    /// How many commits this part had. The next one skips them too.
    pub looked: usize,
    /// There are no more after them.
    pub done: bool,
}

/// A commit that changed a file, and the name that the file had in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommit {
    pub commit: CommitSummary,
    pub path: String,
}

/// Small letters, and Arabic without its vowel marks and without the line that
/// only makes words longer.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{064B}'..='\u{0652}' | '\u{0670}' | '\u{0640}'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The commits that hold every word of `text` in message or author, among
/// `look` commits from `tips` after the first `skip`. Four or more hexadecimal
/// digits also mean the commit whose id starts like that.
pub fn search_history(
    root: &Path,
    tips: &[String],
    text: &str,
    skip: usize,
    look: usize,
    cancel: &CancellationToken,
) -> Result<Search, GitError> {
    let text = plain(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let id = match words[..] {
        [one] if one.len() >= 4 && one.bytes().all(|b| b.is_ascii_hexdigit()) => Some(one),
        _ => None,
    };
    let repo = open(root)?;
    let mut ids = Vec::new();
    for tip in tips {
        ids.push(gix::ObjectId::from_hex(tip.as_bytes()).map_err(gix_err)?);
    }
    ids.sort_unstable();
    ids.dedup();
    let mut found = Search {
        commits: Vec::new(),
        looked: 0,
        done: true,
    };
    if ids.is_empty() || words.is_empty() {
        return Ok(found);
    }
    let walk = repo
        .rev_walk(ids)
        .sorting(Sorting::TopoOrder)
        .all()
        .map_err(gix_err)?;
    for info in walk.skip(skip) {
        if cancel.is_cancelled() {
            return Err(ProcessError::Cancelled.into());
        }
        if found.looked == look {
            found.done = false;
            break;
        }
        let info = info.map_err(gix_err)?;
        found.looked += 1;
        let commit = info.object().map_err(gix_err)?;
        let hex = info.id.to_string();
        let author = commit.author().map_err(gix_err)?;
        let words_in = plain(&format!(
            "{}\n{} {}",
            String::from_utf8_lossy(commit.message_raw_sloppy()),
            author.name,
            author.email
        ));
        if id.is_some_and(|id| hex.starts_with(id)) || words.iter().all(|w| words_in.contains(w)) {
            found.commits.push(summary_of(&repo, &hex)?);
        }
    }
    Ok(found)
}

impl GitCli {
    /// The commits of the checked-out branch that changed `path`, newest first,
    /// also under the names it had before.
    pub async fn file_history(
        &self,
        path: &RepoPath,
        skip: usize,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<Vec<FileCommit>, GitError> {
        if self.commit_of("HEAD", cancel).await?.is_none() {
            return Ok(Vec::new());
        }
        // With `--follow` git counts `--skip` wrongly, so it is done here.
        let wanted = skip.saturating_add(limit);
        let out = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "--literal-pathspecs", "log"])
                    .args(["--follow", "--name-only", "-z", "--format=%x01%H"])
                    .arg(format!("--max-count={wanted}"))
                    .args(["--", path.as_str()])
                    .timeout(self.read_limit),
                "git log",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse("truncated git log output".to_owned()));
        }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        // `<01><id>\0\n<path>\0` for each; a merge has no path.
        let entries: Vec<(String, String)> = text
            .split('\u{1}')
            .filter(|entry| !entry.is_empty())
            .skip(skip)
            .map(|entry| {
                let mut parts = entry.split('\0').map(|p| p.trim_start_matches('\n'));
                let id = parts.next().unwrap_or_default().trim().to_owned();
                let name = parts.find(|p| !p.is_empty()).unwrap_or(path.as_str());
                (id, name.to_owned())
            })
            .collect();
        let ids: Vec<String> = entries.iter().map(|(id, _)| id.clone()).collect();
        let root = self.root().to_owned();
        let commits = tokio::task::spawn_blocking(move || commit_summaries(&root, &ids))
            .await
            .map_err(|e| GitError::Parse(format!("reading the commits failed: {e}")))??;
        Ok(commits
            .into_iter()
            .zip(entries)
            .map(|(commit, (_, path))| FileCommit { commit, path })
            .collect())
    }
}
