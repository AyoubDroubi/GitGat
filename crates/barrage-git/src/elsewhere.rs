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

/// Each path of `git log`, with the first commit that names it.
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
            && seen.insert(path.to_owned())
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
            for file in parse(&self.log_of(&tips, &[SINCE], cancel).await?, false) {
                found.entry(file.path.clone()).or_insert(file);
            }
        }
        let mut found: Vec<Elsewhere> = found.into_values().collect();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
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
