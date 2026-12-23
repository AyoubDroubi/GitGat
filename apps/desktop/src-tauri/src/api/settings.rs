//! The Locks rules header and the Settings screen: lockable patterns of the
//! default branch, tool versions, large-repository settings and the small set
//! of application settings the UI may persist.

use std::path::PathBuf;

use barrage_process::{CommandSpec, run};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    api::{changes::journal, repo::join_error},
    error::{ApiError, git_error_kind},
    state::AppState,
};

/// Lockable patterns as the default branch defines them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockRules {
    /// Patterns of the root `.gitattributes` lines that set `lockable`, in
    /// file order, e.g. `*.uasset`.
    pub patterns: Vec<String>,
    /// The remote-tracking branch the rules were read from, e.g. `origin/main`.
    pub source: String,
}

/// Installed tool versions; `None` when the tool is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolVersions {
    /// `2.47.1.windows.1` from `git --version`.
    pub git: Option<String>,
    /// `3.5.1` from `git lfs version`.
    pub git_lfs: Option<String>,
}

/// Application settings the UI may read and write, with their allowed values.
/// Anything else is refused, so the settings table can never become a place
/// for tokens or arbitrary data.
const ALLOWED_SETTINGS: [(&str, &[&str]); 1] = [("theme", &["dark", "light"])];

fn allowed_values(key: &str) -> Result<&'static [&'static str], ApiError> {
    ALLOWED_SETTINGS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, values)| *values)
        .ok_or_else(|| ApiError::invalid_input(format!("unknown setting `{key}`")))
}

/// Value of an allowlisted setting, `None` when it was never set.
pub async fn get_setting(state: &AppState, key: &str) -> Result<Option<String>, ApiError> {
    let allowed = allowed_values(key)?;
    let store = state.store();
    let key = key.to_owned();
    let value = tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_setting(&key)
    })
    .await
    .map_err(join_error)??;
    // A value written by an older or newer build that is no longer allowed
    // reads as unset rather than reaching the UI.
    Ok(value.filter(|v| allowed.contains(&v.as_str())))
}

/// Stores an allowlisted setting; other keys or values are `invalid_input`.
pub async fn set_setting(state: &AppState, key: &str, value: &str) -> Result<(), ApiError> {
    if !allowed_values(key)?.contains(&value) {
        return Err(ApiError::invalid_input(format!(
            "`{value}` is not a valid value for `{key}`"
        )));
    }
    let store = state.store();
    let (key, value) = (key.to_owned(), value.to_owned());
    tokio::task::spawn_blocking(move || {
        store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_setting(&key, &value)
    })
    .await
    .map_err(join_error)??;
    Ok(())
}

/// Lockable patterns from the root `.gitattributes` of the default branch
/// tree (never the working tree). An empty list when that tree has no root
/// `.gitattributes`; `no_default_branch` when `origin/HEAD` is unknown.
pub async fn lock_rules(state: &AppState) -> Result<LockRules, ApiError> {
    let repo = state.current().await?;
    let source = repo.git.default_branch(&repo.cancel).await?;
    let tree = repo.git.default_branch_tree(&repo.cancel).await?;
    let patterns = match repo
        .git
        .tree_root_gitattributes(&tree, &repo.cancel)
        .await?
    {
        Some(bytes) => lockable_patterns(&bytes),
        None => Vec::new(),
    };
    Ok(LockRules { patterns, source })
}

/// Writes the large-repository settings (`feature.manyFiles`,
/// `core.fsmonitor`, `core.untrackedCache`, `index.version=4`) to the open
/// repository's local config only.
pub async fn apply_large_repo_settings(state: &AppState) -> Result<(), ApiError> {
    let repo = state.current().await?;
    let _busy = state.begin("large_repo_settings")?;
    let result = repo.git.apply_large_repo_settings(&repo.cancel).await;
    let outcome = match &result {
        Ok(()) => "ok".to_owned(),
        Err(e) => git_error_kind(e).to_owned(),
    };
    journal(state, &repo, "large_repo_settings", String::new(), outcome).await;
    Ok(result?)
}

/// `git --version` and `git lfs version`. A missing tool is `None`, never an
/// error: the Settings screen explains what it means.
pub async fn tool_versions(state: &AppState) -> Result<ToolVersions, ApiError> {
    let cancel = CancellationToken::new();
    let git = probe(state, &["--version"], &cancel)
        .await
        .as_deref()
        .and_then(parse_git_version);
    let git_lfs = match git {
        Some(_) => probe(state, &["lfs", "version"], &cancel)
            .await
            .as_deref()
            .and_then(parse_lfs_version),
        None => None,
    };
    Ok(ToolVersions { git, git_lfs })
}

/// Stdout of `git <args>` run outside any repository, or `None` if git could
/// not be started or failed.
async fn probe(state: &AppState, args: &[&str], cancel: &CancellationToken) -> Option<String> {
    let mut spec = CommandSpec::new(PathBuf::from("git"), std::env::temp_dir()).args(args);
    for (key, value) in state.git_env() {
        spec = spec.env(key, value);
    }
    let out = run(spec, cancel).await.ok()?;
    (out.code == 0).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git version 2.47.1.windows.1` → `2.47.1.windows.1`.
fn parse_git_version(text: &str) -> Option<String> {
    let version = text.trim().strip_prefix("git version ")?.trim();
    (!version.is_empty()).then(|| version.to_owned())
}

/// `git-lfs/3.5.1 (GitHub; windows amd64; go 1.22.2)` → `3.5.1`.
fn parse_lfs_version(text: &str) -> Option<String> {
    let rest = text.trim().strip_prefix("git-lfs/")?;
    let version = rest.split_whitespace().next()?;
    (!version.is_empty()).then(|| version.to_owned())
}

/// git's blank set for attribute files.
fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Splits `line` into its pattern and the rest. A pattern starting with `"`
/// is C-quoted (git ≥ 2.x); an unterminated quote is taken literally, as git
/// does.
fn split_pattern(line: &str) -> (String, &str) {
    if let Some(body) = line.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return (out, &body[i + 1..]),
                '\\' => match chars.next() {
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, other)) => out.push(other),
                    None => break,
                },
                other => out.push(other),
            }
        }
    }
    let end = line.find(is_blank).unwrap_or(line.len());
    (line[..end].to_owned(), &line[end..])
}

/// What the attribute tokens of one line do to `lockable`: `Some(true)` when
/// the last mention sets it (bare `lockable`, or a macro that does),
/// `Some(false)` when it unsets it or gives it a value (only "set" makes a
/// file lockable), `None` when the line does not mention it.
fn lockable_effect(tokens: &str, macros: &[(String, bool)]) -> Option<bool> {
    let mut effect = None;
    for token in tokens.split(is_blank).filter(|t| !t.is_empty()) {
        if token == "lockable" {
            effect = Some(true);
        } else if token == "-lockable" || token == "!lockable" || token.starts_with("lockable=") {
            effect = Some(false);
        } else if let Some((_, set)) = macros.iter().find(|(name, _)| name == token) {
            effect = Some(*set);
        }
    }
    effect
}

/// Patterns of a `.gitattributes` file whose lines leave `lockable` set, in
/// order of first appearance. A later line with the same pattern overrides an
/// earlier one; `[attr]` macro definitions are not patterns but are expanded
/// where they are used.
fn lockable_patterns(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut macros: Vec<(String, bool)> = Vec::new();
    let mut patterns: Vec<(String, bool)> = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_matches(is_blank);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("[attr]") {
            let (name, tokens) = split_pattern(rest);
            // A redefinition replaces the old meaning entirely: one that no
            // longer mentions `lockable` stops the macro from setting it.
            let effect = lockable_effect(tokens, &macros);
            macros.retain(|(n, _)| *n != name);
            if let Some(set) = effect {
                macros.push((name, set));
            }
            continue;
        }
        let (pattern, tokens) = split_pattern(line);
        let Some(set) = lockable_effect(tokens, &macros) else {
            continue;
        };
        match patterns.iter_mut().find(|(p, _)| *p == pattern) {
            Some(entry) => entry.1 = set,
            None => patterns.push((pattern, set)),
        }
    }
    patterns
        .into_iter()
        .filter(|(_, set)| *set)
        .map(|(p, _)| p)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_that_set_lockable_count() {
        let attrs = b"\xEF\xBB\xBF# assets\r\n\
            *.uasset filter=lfs diff=lfs merge=lfs -text lockable\r\n\
            \t*.umap   lockable  \r\n\
            *.png -lockable\n\
            *.wav !lockable\n\
            *.fbx lockable=true\n\
            *.ini text eol=lf\n\
            # *.blend lockable\n\
            \n";
        assert_eq!(lockable_patterns(attrs), ["*.uasset", "*.umap"]);
    }

    #[test]
    fn later_lines_override_and_the_last_token_wins() {
        let attrs = b"*.uasset lockable\n*.umap lockable -lockable\n*.uasset -lockable\n\
            *.psd -lockable lockable\n*.uasset lockable\n";
        assert_eq!(lockable_patterns(attrs), ["*.uasset", "*.psd"]);
    }

    #[test]
    fn quoted_patterns_and_macros() {
        let attrs = b"[attr]asset binary lockable\n[attr]plain -lockable\n\
            \"Content/My Maps/*.umap\" lockable\n*.uasset asset\n*.txt plain\n";
        assert_eq!(
            lockable_patterns(attrs),
            ["Content/My Maps/*.umap", "*.uasset"]
        );
    }

    #[test]
    fn a_macro_redefined_without_lockable_no_longer_sets_it() {
        let attrs = b"[attr]asset lockable\n[attr]asset binary\n*.uasset asset\n";
        assert!(lockable_patterns(attrs).is_empty());
        let attrs = b"[attr]asset binary\n[attr]asset lockable\n*.uasset asset\n";
        assert_eq!(lockable_patterns(attrs), ["*.uasset"]);
    }

    #[test]
    fn versions_are_parsed_from_tool_output() {
        assert_eq!(
            parse_git_version("git version 2.47.1.windows.1\n").as_deref(),
            Some("2.47.1.windows.1")
        );
        assert_eq!(parse_git_version("usage: git").as_deref(), None);
        assert_eq!(
            parse_lfs_version("git-lfs/3.5.1 (GitHub; windows amd64; go 1.22.2)\n").as_deref(),
            Some("3.5.1")
        );
        assert_eq!(
            parse_lfs_version("git: 'lfs' is not a git command").as_deref(),
            None
        );
    }
}
