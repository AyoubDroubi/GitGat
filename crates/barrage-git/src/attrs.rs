//! Narrow git plumbing used by `barrage-lfs` to resolve `.gitattributes`
//! from a fixed tree, independent of the working tree and local overrides.

use std::path::PathBuf;

use barrage_process::{Output, run};
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, cli::LONG_OPERATION_TIMEOUT};

/// `true` for a 40- (sha1) or 64-digit (sha256) hex object id.
fn is_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn require_oid(s: &str) -> Result<(), GitError> {
    if is_oid(s) {
        Ok(())
    } else {
        Err(GitError::InvalidInput(format!(
            "`{s}` is not a tree object id"
        )))
    }
}

/// Attributes that cannot affect `lockable`. Anything else (including an
/// unknown name, which might be a macro defined in the tree that expands to
/// `-lockable`) makes `info/attributes` untrustworthy.
const HARMLESS_ATTRS: [&[u8]; 13] = [
    b"text",
    b"eol",
    b"crlf",
    b"diff",
    b"merge",
    b"filter",
    b"binary",
    b"whitespace",
    b"export-ignore",
    b"export-subst",
    b"delta",
    b"encoding",
    b"working-tree-encoding",
];

/// git's blank set for attribute files (not `trim_ascii`, which also strips
/// form feed and vertical tab).
fn is_blank(b: &u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn trim_blank(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s
        && is_blank(first)
    {
        s = rest;
    }
    while let [rest @ .., last] = s
        && is_blank(last)
    {
        s = rest;
    }
    s
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
    bytes.strip_prefix(BOM).unwrap_or(bytes)
}

/// Non-blank, non-comment lines of an attributes file.
fn active_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    strip_bom(bytes)
        .split(|b| *b == b'\n')
        .map(trim_blank)
        .filter(|l| !l.is_empty() && l[0] != b'#')
}

/// Length of a well-formed C-quoted string starting at `line[0] == '"'`
/// (including both quotes), or `None` when it is unterminated or has an
/// escape git would reject (git then re-parses the line unquoted).
fn quoted_len(line: &[u8]) -> Option<usize> {
    const BACKSLASH: u8 = 0x5c;
    let mut i = 1;
    while i < line.len() {
        match line[i] {
            b'"' => return Some(i + 1),
            BACKSLASH => {
                let next = *line.get(i + 1)?;
                if matches!(
                    next,
                    BACKSLASH | b'"' | b'a' | b'b' | b'f' | b'n' | b'r' | b't' | b'v'
                ) {
                    i += 2;
                } else if (b'0'..=b'3').contains(&next)
                    && line
                        .get(i + 2..i + 4)?
                        .iter()
                        .all(|d| (b'0'..=b'7').contains(d))
                {
                    i += 4;
                } else {
                    return None;
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Byte-level allowlist check of `$GIT_DIR/info/attributes`: every active
/// line must be `pattern attr...` with only [`HARMLESS_ATTRS`] (optionally
/// `-`/`!` prefixed or `=value`d).
fn info_attributes_are_harmless(bytes: &[u8]) -> bool {
    for line in active_lines(bytes) {
        if line.starts_with(b"[attr]") {
            return false;
        }
        // Skip the pattern (possibly a quoted one containing spaces).
        let rest = if line[0] == b'"' {
            match quoted_len(line) {
                Some(n) => &line[n..],
                None => return false,
            }
        } else {
            let end = line.iter().position(is_blank).unwrap_or(line.len());
            &line[end..]
        };
        for token in rest.split(is_blank).filter(|t| !t.is_empty()) {
            let token = token
                .strip_prefix(b"-")
                .or_else(|| token.strip_prefix(b"!"))
                .unwrap_or(token);
            let name = token.split(|b| *b == b'=').next().unwrap_or(token);
            if !HARMLESS_ATTRS.contains(&name) {
                return false;
            }
        }
    }
    true
}

/// `true` if a tree `.gitattributes` defines an `[attr]` macro named like an
/// allowlisted attribute (which would make "harmless" names unset `lockable`).
fn redefines_allowlisted_name(bytes: &[u8]) -> bool {
    active_lines(bytes).any(|line| {
        line.strip_prefix(b"[attr]").is_some_and(|rest| {
            let end = rest.iter().position(is_blank).unwrap_or(rest.len());
            HARMLESS_ATTRS.contains(&&rest[..end])
        })
    })
}

/// The directories `git ls-tree -z` listed.
fn parse_dirs(out: &Output) -> Result<Vec<String>, GitError> {
    // A directory missing here could hide a `.gitattributes`, so a capture
    // that merely might be short is refused even if it ends on a record.
    if out.truncated || (!out.stdout.is_empty() && !out.stdout.ends_with(&[0])) {
        return Err(GitError::Parse("truncated ls-tree output".to_owned()));
    }
    Ok(out
        .stdout
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}

impl GitCli {
    /// Absolute path of a file inside the git dir (`rev-parse --git-path`),
    /// e.g. `info/attributes`. The file need not exist.
    ///
    /// Internal to barrage-lfs; use `barrage_lfs::lockable_paths`.
    #[doc(hidden)]
    pub async fn git_path(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<PathBuf, GitError> {
        let out = self
            .run_ok(
                self.command().args(["rev-parse", "--git-path", name]),
                "git rev-parse --git-path",
                cancel,
            )
            .await?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.trim_end_matches(['\n', '\r']);
        if line.is_empty() {
            return Err(GitError::Parse("empty --git-path output".to_owned()));
        }
        Ok(self.root().join(line))
    }

    /// Contents of the root `.gitattributes` blob of a tree; `None` if the
    /// tree has none.
    ///
    /// Internal to barrage-lfs; use `barrage_lfs::lockable_paths`.
    #[doc(hidden)]
    pub async fn tree_root_gitattributes(
        &self,
        tree_oid: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<Vec<u8>>, GitError> {
        require_oid(tree_oid)?;
        let spec = format!("{tree_oid}:.gitattributes");
        let exists = run(
            self.command()
                .args(["rev-parse", "--verify", "-q", "--end-of-options"])
                .arg(&spec),
            cancel,
        )
        .await?;
        if exists.code == 1 {
            return Ok(None);
        }
        exists.ensure_success("git rev-parse")?;
        let out = self
            .run_ok(
                self.command().args(["cat-file", "blob"]).arg(&spec),
                "git cat-file",
                cancel,
            )
            .await?;
        if out.truncated {
            return Err(GitError::Parse(
                "root .gitattributes output was truncated".to_owned(),
            ));
        }
        Ok(Some(out.stdout))
    }

    /// Object id of the tree at the remote default branch
    /// (`refs/remotes/<default>^{tree}`). Uses the full ref so a local branch
    /// with the same short name cannot shadow it.
    pub async fn default_branch_tree(
        &self,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let branch = self.default_branch(cancel).await?;
        let spec = format!("refs/remotes/{branch}^{{tree}}");
        let out = self
            .run_ok(
                self.command()
                    .args(["rev-parse", "--verify", "--end-of-options"])
                    .arg(spec),
                "git rev-parse",
                cancel,
            )
            .await?;
        let oid = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !is_oid(&oid) {
            return Err(GitError::Parse(format!("unexpected tree id `{oid}`")));
        }
        Ok(oid)
    }

    /// Every directory path in the tree, `/`-separated, in tree spelling.
    ///
    /// Internal to barrage-lfs; use `barrage_lfs::lockable_paths`.
    #[doc(hidden)]
    pub async fn list_tree_dirs(
        &self,
        tree_oid: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        require_oid(tree_oid)?;
        let out = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-d", "--name-only", "-z", tree_oid])
                    .timeout(LONG_OPERATION_TIMEOUT),
                "git ls-tree",
                cancel,
            )
            .await?;
        parse_dirs(&out)
    }

    /// Value of attribute `attr` for each of `paths` in `tree_oid`'s
    /// `.gitattributes` files, in input order (`set`, `unset`, `unspecified`
    /// or a string value). Matching is case-insensitive. One process.
    ///
    /// Internal to barrage-lfs; use `barrage_lfs::lockable_paths`. Calling
    /// this directly skips its per-directory case canonicalisation, so a
    /// path spelled in a different case than the tree can fail open.
    #[doc(hidden)]
    pub async fn check_attr_in_tree(
        &self,
        tree_oid: &str,
        attr: &str,
        paths: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        require_oid(tree_oid)?;
        if attr.is_empty() || !attr.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(GitError::InvalidInput(format!(
                "invalid attribute name `{attr}`"
            )));
        }
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        // `$GIT_DIR/info/attributes` outranks every tree attribute and cannot
        // be disabled, so a local override means the answer cannot be trusted.
        let info = self.git_path("info/attributes", cancel).await?;
        // Fail closed: only "no such file" means "no overrides".
        match std::fs::read(&info) {
            Ok(bytes) => {
                let mut bad = !info_attributes_are_harmless(&bytes);
                // A trusted tree may redefine an allowlisted name as a macro
                // (`[attr]text -lockable`); then any active line is suspect.
                if !bad
                    && active_lines(&bytes).next().is_some()
                    && let Some(root) = self.tree_root_gitattributes(tree_oid, cancel).await?
                {
                    bad = redefines_allowlisted_name(&root);
                }
                if bad {
                    return Err(GitError::AttributesOverridden { file: info });
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(GitError::AttributesUnreadable { file: info, source });
            }
        }
        let mut stdin = Vec::new();
        for path in paths {
            stdin.extend_from_slice(path.as_bytes());
            stdin.push(0);
        }
        let spec = self
            .command()
            // System and `core.attributesFile` attributes would layer under
            // the tree's; neutralise them (an empty path reads nothing).
            .env("GIT_ATTR_NOSYSTEM", "1")
            .args(["-c", "core.ignorecase=true", "-c", "core.attributesFile="])
            .args(["check-attr", "--source"])
            .arg(tree_oid)
            .args(["-z", "--stdin"])
            .arg(attr)
            .stdin(stdin)
            // Hundreds of thousands of paths on a slow disk.
            .timeout(LONG_OPERATION_TIMEOUT);
        let out = self.run_ok(spec, "git check-attr", cancel).await?;

        // `truncated` may accompany complete data; the record count decides.
        let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
        let (records, tail) = fields.split_at(fields.len() - 1);
        if !tail[0].is_empty() || records.len() != paths.len() * 3 {
            return Err(GitError::Parse(format!(
                "check-attr returned {} field(s) for {} path(s)",
                records.len(),
                paths.len()
            )));
        }
        let mut values = Vec::with_capacity(paths.len());
        for (i, path) in paths.iter().enumerate() {
            let triple = &records[i * 3..i * 3 + 3];
            if triple[0] != path.as_bytes() || triple[1] != attr.as_bytes() {
                return Err(GitError::Parse(format!(
                    "check-attr record out of order for `{path}`"
                )));
            }
            values.push(String::from_utf8_lossy(triple[2]).into_owned());
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_list_that_may_be_short_is_refused() {
        let out = |stdout: &[u8], truncated| Output {
            code: 0,
            stdout: stdout.to_vec(),
            stderr: String::new(),
            truncated,
            read_failed: false,
        };
        assert_eq!(parse_dirs(&out(b"a\0b/c\0", false)).unwrap(), ["a", "b/c"]);
        assert!(parse_dirs(&out(b"", false)).unwrap().is_empty());
        for bad in [out(b"a\0", true), out(b"", true), out(b"a\0b", false)] {
            assert!(matches!(parse_dirs(&bad), Err(GitError::Parse(_))));
        }
    }
}
