//! Lines of a `.gitignore` that do not do what they seem to.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use barrage_process::run;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    GitCli, GitError,
    ignore::{IgnoredRow, is_content_asset},
    standard::StandardFile,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RuleFault {
    /// Another line says it already, and nothing between them changes that.
    Same {
        line: usize,
        rule: String,
        as_line: usize,
    },
    /// A later line says the opposite.
    Cancelled {
        line: usize,
        rule: String,
        by: usize,
        with: String,
    },
    /// Git does not look into an ignored folder, so nothing in it can be kept.
    FolderIgnored {
        line: usize,
        rule: String,
        folder: String,
    },
}

impl RuleFault {
    fn line(&self) -> usize {
        match self {
            Self::Same { line, .. }
            | Self::Cancelled { line, .. }
            | Self::FolderIgnored { line, .. } => *line,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleCheck {
    /// Lines that are rules, without comments and empty ones.
    pub rules: usize,
    pub faults: Vec<RuleFault>,
    /// They hide nothing now, which is no mistake.
    pub idle: Vec<String>,
}

/// The rules of a text with their line numbers, as git reads them.
fn rules_of(text: &str) -> Vec<(usize, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.split('\n')
        .enumerate()
        .map(|(i, line)| (i + 1, line.strip_suffix('\r').unwrap_or(line)))
        .map(|(no, line)| {
            // git drops spaces at the end, but not one with a backslash.
            let short = line.trim_end_matches(' ');
            let kept = short.ends_with('\\') && short.len() < line.len();
            (no, if kept { line } else { short })
        })
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .collect()
}

/// What the text alone shows.
fn faults_in(rules: &[(usize, &str)]) -> Vec<RuleFault> {
    let keeps = |rule: &str| rule.starts_with('!');
    let mut faults = Vec::new();
    for (at, &(line, rule)) in rules.iter().enumerate() {
        let opposite = rule
            .strip_prefix('!')
            .map_or_else(|| format!("!{rule}"), str::to_owned);
        if let Some(&(by, with)) = rules[at + 1..].iter().find(|(_, r)| *r == opposite) {
            faults.push(RuleFault::Cancelled {
                line,
                rule: rule.to_owned(),
                by,
                with: with.to_owned(),
            });
            continue;
        }
        let Some(before) = rules[..at].iter().rposition(|(_, r)| *r == rule) else {
            continue;
        };
        // A line of the other sort between them can make the second one needed.
        if rules[before + 1..at]
            .iter()
            .all(|(_, r)| keeps(r) == keeps(rule))
        {
            faults.push(RuleFault::Same {
                line,
                rule: rule.to_owned(),
                as_line: rules[before].0,
            });
        }
    }
    faults
}

/// The folders on the way to what a `!` line keeps, from the root on. Only for
/// a line that names one place, without wildcards.
fn folders_before(rule: &str) -> Vec<String> {
    let Some(kept) = rule.strip_prefix('!') else {
        return Vec::new();
    };
    let kept = kept.trim_end_matches('/');
    if !kept.contains('/') || kept.contains(['*', '?', '[', '\\']) {
        return Vec::new();
    }
    let kept = kept.trim_start_matches('/');
    kept.match_indices('/')
        .map(|(at, _)| kept[..at].to_owned())
        .collect()
}

/// The rule that hides a path.
struct Hiding {
    source: String,
    line: usize,
    pattern: String,
}

/// What this computer has and a fresh copy would not get.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FreshCopy {
    /// Ignored assets in a `Content` folder, at most [`MOST_ASSETS`].
    pub assets: Vec<HiddenAsset>,
    pub asset_count: usize,
    /// `Binaries` folders of plugins.
    pub plugins: Vec<IgnoredRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HiddenAsset {
    pub path: String,
    /// The file with the rule. A list outside the repository is not named by
    /// its path.
    pub source: String,
    pub line: usize,
}

const MOST_ASSETS: usize = 100;

/// The `Binaries` folder of a plugin that a file is in, with its `/`.
fn plugin_programs(path: &str) -> Option<&str> {
    let lower = path.to_ascii_lowercase();
    let plugins = if lower.starts_with("plugins/") {
        0
    } else {
        lower.find("/plugins/")? + 1
    };
    let end = lower[plugins..].find("/binaries/")? + plugins + "/binaries/".len();
    Some(&path[..end])
}

impl GitCli {
    /// Ignored files that the project may need. A list to read, not an error:
    /// a file can be ignored on purpose. Read-only.
    pub async fn fresh_copy(&self, cancel: &CancellationToken) -> Result<FreshCopy, GitError> {
        let files = self.all_ignored(cancel).await?;
        let mut plugins: BTreeMap<&str, (usize, &str)> = BTreeMap::new();
        for file in &files {
            if let Some(folder) = plugin_programs(file) {
                plugins.entry(folder).or_insert((0, file)).0 += 1;
            }
        }
        let assets: Vec<&String> = files.iter().filter(|f| is_content_asset(f)).collect();
        let shown = assets.iter().take(MOST_ASSETS).map(|f| (*f).clone());
        let rules = self.rules_for(shown.collect(), cancel).await?;
        let mut hidden: Vec<HiddenAsset> = rules
            .into_iter()
            .map(|(path, rule)| HiddenAsset {
                path,
                source: rule.source,
                line: rule.line,
            })
            .collect();
        hidden.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(FreshCopy {
            assets: hidden,
            asset_count: assets.len(),
            plugins: plugins
                .into_iter()
                .map(|(path, (files, example))| IgnoredRow {
                    path: path.to_owned(),
                    example: example.to_owned(),
                    files,
                })
                .collect(),
        })
    }

    /// Reads the `.gitignore` in the root and says which lines do not do what
    /// they seem to. Read-only.
    pub async fn check_rules(&self, cancel: &CancellationToken) -> Result<RuleCheck, GitError> {
        let name = StandardFile::GitIgnore.name();
        let bytes = match tokio::fs::read(self.root().join(name)).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RuleCheck::default()),
            Err(e) => {
                return Err(GitError::InvalidInput(format!(
                    "{name} cannot be read: {e}"
                )));
            }
        };
        let text = String::from_utf8_lossy(&bytes);
        let rules = rules_of(&text);
        let mut faults = faults_in(&rules);

        let mut asked: BTreeSet<String> = BTreeSet::new();
        for (_, rule) in &rules {
            for folder in folders_before(rule) {
                asked.insert(format!("{folder}/"));
                asked.insert(folder);
            }
        }
        let answers = self.rules_for(asked, cancel).await?;
        // With the slash git also names `a/*`, which hides what is in `a` and
        // not `a`; without it, `a/` is not named for a folder that is not there.
        let is_hidden = |folder: &str| {
            answers.contains_key(folder)
                || answers
                    .get(&format!("{folder}/"))
                    .is_some_and(|rule| rule.pattern.ends_with('/'))
        };
        for (line, rule) in &rules {
            if faults.iter().any(|f| f.line() == *line) {
                continue;
            }
            let folder = folders_before(rule).into_iter().find(|f| is_hidden(f));
            if let Some(folder) = folder {
                faults.push(RuleFault::FolderIgnored {
                    line: *line,
                    rule: (*rule).to_owned(),
                    folder,
                });
            }
        }
        faults.sort_by_key(RuleFault::line);

        let mut files: BTreeSet<String> = self.all_ignored(cancel).await?.into_iter().collect();
        files.extend(self.tracked_but_ignored(cancel).await?);
        let at_work: BTreeSet<usize> = self
            .rules_for(files, cancel)
            .await?
            .into_values()
            .filter(|rule| rule.source == name)
            .map(|rule| rule.line)
            .collect();
        let idle = rules
            .iter()
            .filter(|(line, rule)| {
                !rule.starts_with('!')
                    && !at_work.contains(line)
                    && !faults.iter().any(|f| f.line() == *line)
            })
            .map(|(_, rule)| (*rule).to_owned())
            .collect();
        Ok(RuleCheck {
            rules: rules.len(),
            faults,
            idle,
        })
    }

    /// The file and line of the rule that hides each path. One that no rule
    /// hides is left out. A folder ends with `/`, also when it is not there.
    async fn rules_for(
        &self,
        paths: BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<HashMap<String, Hiding>, GitError> {
        if paths.is_empty() {
            return Ok(HashMap::new());
        }
        let mut stdin = Vec::new();
        for path in &paths {
            stdin.extend_from_slice(path.as_bytes());
            stdin.push(0);
        }
        let spec = self
            .command()
            .args(["--no-optional-locks", "check-ignore", "--no-index"])
            .args(["--verbose", "-z", "--stdin"])
            .stdin(stdin);
        let out = run(spec, cancel).await?;
        // Exit 1 means "no rule".
        if out.code != 0 && out.code != 1 {
            return Err(out.ensure_success("git check-ignore").unwrap_err().into());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let fields: Vec<&str> = text.split_terminator('\0').collect();
        if !fields.len().is_multiple_of(4) {
            return Err(GitError::Parse("check-ignore broke off".into()));
        }
        Ok(fields
            .chunks(4)
            .filter(|f| !f[2].starts_with('!'))
            .filter_map(|f| {
                let rule = Hiding {
                    source: f[0].to_owned(),
                    line: f[1].parse().ok()?,
                    pattern: f[2].to_owned(),
                };
                Some((f[3].to_owned(), rule))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn faults(text: &str) -> Vec<RuleFault> {
        faults_in(&rules_of(text))
    }

    #[test]
    fn the_same_line_twice_counts_only_when_nothing_between_them_matters() {
        assert_eq!(
            faults("# a\r\n/Saved/\r\n*.log\r\n/Saved/  \r\n"),
            [RuleFault::Same {
                line: 4,
                rule: "/Saved/".into(),
                as_line: 2
            }]
        );
        assert_eq!(faults("*.log\n!keep.log\n*.log\n"), []);
    }

    #[test]
    fn a_line_that_a_later_one_undoes_is_named_with_it() {
        assert_eq!(
            faults("*.log\n*.tmp\n!*.log\n"),
            [RuleFault::Cancelled {
                line: 1,
                rule: "*.log".into(),
                by: 3,
                with: "!*.log".into()
            }]
        );
    }

    #[test]
    fn programs_of_a_plugin_are_known_by_their_folder() {
        let of = plugin_programs;
        assert_eq!(
            of("Plugins/W/Binaries/Win64/a.dll"),
            Some("Plugins/W/Binaries/")
        );
        assert_eq!(
            of("Game/Plugins/W/Binaries/a"),
            Some("Game/Plugins/W/Binaries/")
        );
        assert_eq!(of("Binaries/Win64/a.dll"), None);
        assert_eq!(of("Plugins/W/Source/a.cpp"), None);
    }

    #[test]
    fn only_a_line_for_one_place_has_folders_before_it() {
        assert_eq!(folders_before("!/a/b/c.txt"), ["a", "a/b"]);
        assert_eq!(folders_before("!a/b/"), ["a"]);
        for rule in ["!keep.txt", "!a/*/b", "a/b"] {
            assert!(folders_before(rule).is_empty(), "{rule}");
        }
    }
}
