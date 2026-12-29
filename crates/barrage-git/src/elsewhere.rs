//! Files that somebody changed on a branch of the server, as of the last fetch.

use std::collections::{HashMap, HashSet};

use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, tree::names_in};

/// The latest change of a file that the checked-out commit does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    pub path: String,
    /// Without the name of the remote.
    pub branch: String,
    /// It is on the default branch, so it stays.
    pub is_default: bool,
    pub commit: String,
    pub author: String,
    /// In seconds since 1970.
    pub time: i64,
}

/// Branches that were changed last.
const BRANCHES: &str = "--count=200";
const COMMITS: &str = "--max-count=5000";
/// Work on another branch that is older is taken for abandoned.
const SINCE: &str = "--since=30.days";

/// Each path of `git log` once for a branch, with the first commit that names it.
fn parse(text: &[u8], is_default: bool) -> Vec<Elsewhere> {
    let mut found: Vec<Elsewhere> = Vec::new();
    let mut seen = HashSet::new();
    let mut commit = None;
    let mut parts = text.split(|b| *b == 0).map(String::from_utf8_lossy);
    while let Some(part) = parts.next() {
        if let Some(id) = part.trim_start_matches('\n').strip_prefix('\u{1}') {
            let mut next = || parts.next().unwrap_or_default().into_owned();
            let (author, time, name) = (next(), next(), next());
            let short = name.strip_prefix("refs/remotes/").unwrap_or(&name);
            commit = Some(Elsewhere {
                path: String::new(),
                branch: short.split_once('/').map_or(short, |(_, b)| b).to_owned(),
                is_default,
                commit: id.to_owned(),
                author,
                time: time.parse().unwrap_or(0),
            });
            continue;
        }
        let path = part.trim_start_matches('\n');
        if let Some(commit) = &commit
            && !path.is_empty()
            && seen.insert((path.to_owned(), commit.branch.clone()))
        {
            found.push(Elsewhere {
                path: path.to_owned(),
                ..commit.clone()
            });
        }
    }
    found
}

impl GitCli {
    /// Files that are newer on the default branch, or were changed on another
    /// branch of the server in the last 30 days. Asks no server. The branch
    /// that the checked-out one follows is left out: a pull brings that.
    pub async fn changed_elsewhere(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<Elsewhere>, GitError> {
        if self.commit_of("HEAD", cancel).await?.is_none() {
            return Ok(Vec::new());
        }
        let default = format!("refs/remotes/{}", self.default_branch(cancel).await?);
        let newer = self
            .log_of(&[default.clone(), "^HEAD".to_owned()], &[], cancel)
            .await?;
        let mut found: HashMap<String, Elsewhere> = HashMap::new();
        if !newer.is_empty() {
            // The same change may have come here in another commit.
            let spec = self.command().args([
                "--no-optional-locks",
                "diff",
                "--name-only",
                "--no-renames",
                "-z",
                "HEAD",
                &default,
                "--",
            ]);
            let out = self
                .run_ok(spec.timeout(self.read_limit), "git diff", cancel)
                .await?;
            let differs = names_in(&out, "git diff")?;
            for file in parse(&newer, true) {
                if differs.contains(&file.path) {
                    found.insert(file.path.clone(), file);
                }
            }
        }

        let format = "--format=%(refname)%09%(symref)";
        let spec = self.command().args([
            "--no-optional-locks",
            "for-each-ref",
            "--sort=-committerdate",
            BRANCHES,
            format,
            "refs/remotes",
        ]);
        let out = self.run_ok(spec, "git for-each-ref", cancel).await?;
        let own =
            self.command()
                .args(["for-each-ref", "--format=%(HEAD)%(upstream)", "refs/heads"]);
        let own = self.run_ok(own, "git for-each-ref", cancel).await?;
        let own = String::from_utf8_lossy(&own.stdout);
        let own = own.lines().find_map(|l| l.strip_prefix('*')).unwrap_or("");
        let mut tips: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(name, target)| target.is_empty() && *name != default && *name != own)
            .map(|(name, _)| name.to_owned())
            .collect();
        if !tips.is_empty() {
            tips.push("^HEAD".to_owned());
            tips.push(format!("^{default}"));
            if !own.is_empty() {
                tips.push(format!("^{own}"));
            }
            let others = parse(&self.log_of(&tips, &[SINCE], cancel).await?, false);
            for file in self.not_here(others, cancel).await? {
                found.entry(file.path.clone()).or_insert(file);
            }
        }
        let mut found: Vec<Elsewhere> = found.into_values().collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }

    /// Those whose content the checked-out commit does not hold. It has it, for
    /// example, after a squash merge, which leaves the old branch as it was.
    async fn not_here(
        &self,
        files: Vec<Elsewhere>,
        cancel: &CancellationToken,
    ) -> Result<Vec<Elsewhere>, GitError> {
        // Others cannot be asked for by name, and stay.
        let can_ask = |file: &Elsewhere| !file.path.contains(['\n', '\u{fffd}']);
        let names: String = files
            .iter()
            .filter(|file| can_ask(file))
            .map(|file| format!("{}:{path}\nHEAD:{path}\n", file.commit, path = file.path))
            .collect();
        if names.is_empty() {
            return Ok(files);
        }
        let spec = self
            .command()
            .args(["cat-file", "--batch-check=%(objectname)"])
            .stdin(names.into_bytes())
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git cat-file", cancel).await?;
        if out.truncated {
            return Err(GitError::Parse("truncated git cat-file output".to_owned()));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        // A file that is on neither side is the same there: deleted.
        let mut ids = text
            .lines()
            .map(|line| (!line.ends_with(" missing")).then_some(line));
        let mut left = Vec::new();
        for file in files {
            let is_same = can_ask(&file) && {
                let (Some(there), Some(here)) = (ids.next(), ids.next()) else {
                    return Err(GitError::Parse("git cat-file said too little".to_owned()));
                };
                there == here
            };
            if !is_same {
                left.push(file);
            }
        }
        Ok(left)
    }

    async fn log_of(
        &self,
        tips: &[String],
        more: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<u8>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "log", "--stdin", "-z"])
            .args(["--no-renames", "--name-only", COMMITS])
            .args(["--format=%x01%H%x00%an%x00%at%x00%S"])
            .args(more)
            .stdin((tips.join("\n") + "\n").into_bytes())
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git log", cancel).await?;
        if out.truncated {
            return Err(GitError::Parse("truncated git log output".to_owned()));
        }
        Ok(out.stdout)
    }
}
