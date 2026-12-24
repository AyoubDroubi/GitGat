//! The `lockable` rules of the default branch, for display.

use barrage_core::RepoPath;
use barrage_git::{GitCli, GitError};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::lockable_paths;

/// Lockable patterns as the default branch defines them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockRules {
    /// The remote-tracking branch the rules were read from, e.g. `origin/main`.
    pub source: String,
    /// Patterns of the root `.gitattributes` lines that set `lockable`, in
    /// file order, e.g. `*.uasset`.
    pub patterns: Vec<String>,
    /// `.gitattributes` files in subfolders. They may add or remove rules and
    /// are not listed in `patterns`; [`crate::list_assets`] applies them.
    pub nested: Vec<String>,
}

/// Lockable patterns from the root `.gitattributes` of the default branch
/// tree, never the working tree. Fails like [`lockable_paths`] when a local
/// `info/attributes` could override them, so rules that do not hold are never
/// shown as if they did.
pub async fn lock_rules(git: &GitCli, cancel: &CancellationToken) -> Result<LockRules, GitError> {
    let source = git.default_branch(cancel).await?;
    let tree = git.default_branch_tree(cancel).await?;
    // The answer does not matter, only whether one can be given.
    let probe = RepoPath::parse("probe").map_err(|e| GitError::InvalidInput(e.to_string()))?;
    lockable_paths(git, &tree, &[probe], cancel).await?;
    let patterns = match git.tree_root_gitattributes(&tree, cancel).await? {
        Some(bytes) => lockable_patterns(&bytes),
        None => Vec::new(),
    };
    let files = git.tree_files(&tree, cancel).await?;
    let nested = files
        .files
        .iter()
        .map(|f| f.path.as_str())
        // A folder whose name cannot be used may hold rules as well.
        .chain(files.unusable.iter().map(String::as_str))
        .filter(|name| name.to_lowercase().ends_with("/.gitattributes"))
        .map(str::to_owned)
        .collect();
    Ok(LockRules {
        source,
        patterns,
        nested,
    })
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
}
