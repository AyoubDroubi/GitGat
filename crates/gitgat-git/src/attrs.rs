//! Narrow git plumbing used by `gitgat-lfs` to resolve `.gitattributes`
//! from a fixed tree, independent of the working tree and local overrides.

use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError};

/// `true` for a 40- (sha1) or 64-digit (sha256) hex object id.
fn is_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn require_oid(s: &str) -> Result<(), GitError> {
    if is_oid(s) {
        Ok(())
    } else {
        Err(GitError::InvalidRefName(s.to_owned()))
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

/// Byte-level allowlist check of `$GIT_DIR/info/attributes`: every
/// non-blank, non-comment line must be `pattern attr...` with only
/// [`HARMLESS_ATTRS`] (optionally `-`/`!` prefixed or `=value`d).
fn info_attributes_are_harmless(bytes: &[u8]) -> bool {
    const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    for line in bytes.split(|b| *b == 10) {
        let line = line.trim_ascii();
        if line.is_empty() || line[0] == b'#' {
            continue;
        }
        if line.starts_with(b"[attr]") {
            return false;
        }
        // Skip the pattern (possibly a quoted one containing spaces).
        let rest = if line[0] == b'"' {
            let mut i = 1;
            while i < line.len() && line[i] != b'"' {
                i += if line[i] == 92u8 { 2 } else { 1 };
            }
            line.get(i + 1..).unwrap_or(&[])
        } else {
            let end = line
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(line.len());
            &line[end..]
        };
        for token in rest
            .split(u8::is_ascii_whitespace)
            .filter(|t| !t.is_empty())
        {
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

impl GitCli {
    /// Absolute path of a file inside the git dir (`rev-parse --git-path`),
    /// e.g. `info/attributes`. The file need not exist.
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

    /// Sets a key in this repository's local config only.
    pub async fn set_local_config(
        &self,
        key: &str,
        value: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        if key.is_empty() || key.starts_with('-') {
            return Err(GitError::InvalidRefName(key.to_owned()));
        }
        self.run_ok(
            self.command().args(["config", "--local", "--", key, value]),
            "git config",
            cancel,
        )
        .await?;
        Ok(())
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
    pub async fn list_tree_dirs(
        &self,
        tree_oid: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        require_oid(tree_oid)?;
        let out = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-d", "--name-only", "-z", tree_oid]),
                "git ls-tree",
                cancel,
            )
            .await?;
        if !out.stdout.is_empty() && !out.stdout.ends_with(&[0]) {
            return Err(GitError::Parse("truncated ls-tree output".to_owned()));
        }
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect())
    }

    /// Value of attribute `attr` for each of `paths` in `tree_oid`'s
    /// `.gitattributes` files, in input order (`set`, `unset`, `unspecified`
    /// or a string value). Matching is case-insensitive. One process.
    pub async fn check_attr_in_tree(
        &self,
        tree_oid: &str,
        attr: &str,
        paths: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, GitError> {
        require_oid(tree_oid)?;
        if attr.is_empty() || !attr.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(GitError::Parse(format!("invalid attribute name `{attr}`")));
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
                if !info_attributes_are_harmless(&bytes) {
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
            .stdin(stdin);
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
