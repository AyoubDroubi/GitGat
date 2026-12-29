//! Staged files that look as if they hold a password. Only a hint for a person:
//! it stops nothing, it misses some, and it never repeats what it found.

use std::path::Path;

use barrage_process::{CommandSpec, Output};
use tokio_util::sync::CancellationToken;

use crate::{BlobRead, GitCli, GitError, read_blobs, tree::read_records};

/// Larger files are not read: keys and settings are small.
const MAX_BYTES: u64 = 512 * 1024;

/// Why a file is suspected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    /// Its name is one that is used for passwords or keys.
    Name,
    PrivateKey,
    /// The key of a known service, such as GitHub.
    Token,
    /// A password in a connection string or an address.
    Password,
}

impl Secret {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::PrivateKey => "privateKey",
            Self::Token => "token",
            Self::Password => "password",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suspect {
    pub path: String,
    pub secret: Secret,
    /// Where it is, from 1. `None` for a name.
    pub line: Option<usize>,
}

/// A staged file: its content in the last commit, if any, and the staged one.
pub(crate) struct Staged {
    pub path: String,
    pub old: Option<String>,
    pub new: String,
}

impl GitCli {
    /// Staged files that look as if they hold a password, one entry for each.
    /// What the last commit has already is not new and not named. Read-only.
    pub async fn staged_secrets(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<Suspect>, GitError> {
        let out = self.run_ok(self.staged_blobs(), "git diff", cancel).await?;
        let staged = parse_raw(&out)?;
        let (root, cancel) = (self.root().to_path_buf(), cancel.clone());
        tokio::task::spawn_blocking(move || suspects(&root, staged, &cancel))
            .await
            .map_err(|e| GitError::Gix(format!("the staged files could not be read: {e}")))?
    }

    /// New and modified staged files, for [`parse_raw`].
    pub(crate) fn staged_blobs(&self) -> CommandSpec {
        self.command()
            .args(["--no-optional-locks", "diff", "--cached", "--raw", "-z"])
            .args(["--no-abbrev", "--no-renames", "--no-ext-diff"])
            .args(["--diff-filter=AM", "--ignore-submodules=all"])
    }
}

/// `:oldmode newmode oldid newid status NUL path NUL`. A list that broke off is an
/// error: the files that are missing in it would count as looked at.
pub(crate) fn parse_raw(out: &Output) -> Result<Vec<Staged>, GitError> {
    let mut fields = read_records(out, "git diff")?;
    let mut staged = Vec::new();
    while let Some(head) = fields.next() {
        let head = String::from_utf8_lossy(head);
        let parts: Vec<&str> = head.split(' ').collect();
        let (&[_, _, old, new, _], Some(path)) = (parts.as_slice(), fields.next()) else {
            return Err(GitError::Parse(format!("unexpected `{head}`")));
        };
        staged.push(Staged {
            path: String::from_utf8_lossy(path).into_owned(),
            old: (!old.bytes().all(|b| b == b'0')).then(|| old.to_owned()),
            new: new.to_owned(),
        });
    }
    Ok(staged)
}

fn suspects(
    root: &Path,
    staged: Vec<Staged>,
    cancel: &CancellationToken,
) -> Result<Vec<Suspect>, GitError> {
    let ids: Vec<String> = staged.iter().map(|s| s.new.clone()).collect();
    let mut found = Vec::new();
    for (file, blob) in staged
        .into_iter()
        .zip(read_blobs(root, &ids, MAX_BYTES, cancel)?)
    {
        // Somebody decided about the name when the file was new.
        if file.old.is_none() && is_secret_name(&file.path) {
            found.push(Suspect {
                path: file.path,
                secret: Secret::Name,
                line: None,
            });
            continue;
        }
        let BlobRead::Small(new) = blob else { continue };
        let mut hits = in_text(&new);
        if hits.is_empty() {
            continue;
        }
        if let Some(old) = file.old
            && let Some(BlobRead::Small(old)) = read_blobs(root, &[old], MAX_BYTES, cancel)?.pop()
        {
            let old: std::collections::HashSet<&[u8]> = lines(&old).collect();
            hits.retain(|(_, _, line)| !old.contains(line));
        }
        if let Some((line, secret, _)) = hits.first() {
            found.push(Suspect {
                path: file.path,
                secret: *secret,
                line: Some(*line),
            });
        }
    }
    Ok(found)
}

fn is_secret_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if let Some(rest) = name.strip_prefix(".env") {
        let harmless = ["example", "sample", "template", "dist", "defaults"];
        return rest.is_empty()
            || rest.starts_with('.') && !rest.split('.').any(|part| harmless.contains(&part));
    }
    let names = [
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "id_ed25519",
        ".git-credentials",
        ".netrc",
        "_netrc",
        "secrets.json",
        "credentials.json",
    ];
    let ends = [".pfx", ".p12", ".jks", ".keystore", ".ppk", ".kdbx"];
    names.contains(&name.as_str()) || ends.iter().any(|end| name.ends_with(end))
}

pub(crate) fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|b| *b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

/// The suspicious lines of a text: number, reason and the line itself.
fn in_text(text: &[u8]) -> Vec<(usize, Secret, &[u8])> {
    if text.contains(&0) {
        return Vec::new();
    }
    lines(text)
        .enumerate()
        .filter_map(|(n, line)| Some((n + 1, in_line(&String::from_utf8_lossy(line))?, line)))
        .collect()
}

fn in_line(line: &str) -> Option<Secret> {
    if let Some((_, rest)) = line.split_once("-----BEGIN ")
        && rest.contains("PRIVATE KEY-----")
    {
        return Some(Secret::PrivateKey);
    }
    if has_token(line) {
        return Some(Secret::Token);
    }
    (has_connection_password(line) || has_address_password(line)).then_some(Secret::Password)
}

/// Starts of keys that services hand out, and how much follows at least.
const TOKENS: [(&str, usize); 14] = [
    ("ghp_", 36),
    ("gho_", 36),
    ("ghs_", 36),
    ("ghu_", 36),
    ("ghr_", 36),
    ("github_pat_", 50),
    ("glpat-", 20),
    ("AKIA", 16),
    ("AIza", 35),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("sk_live_", 20),
    ("sk-ant-", 40),
    ("npm_", 36),
];

/// Whether `name` begins as such a key does, whatever its length.
pub(crate) fn begins_like_a_token(name: &str) -> bool {
    TOKENS.iter().any(|(start, _)| name.starts_with(start))
}

fn has_token(line: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    TOKENS.iter().any(|(start, least)| {
        line.match_indices(start).any(|(at, _)| {
            let rest = &line[at + start.len()..];
            let length = rest.find(|c| !part(c)).unwrap_or(rest.len());
            !line[..at].ends_with(part) && length >= *least
        })
    })
}

/// `Server=...;Password=...`, and the key of an Azure storage account.
fn has_connection_password(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let value = |key: &str| {
        let (_, rest) = lower.split_once(key)?;
        rest.split([';', '"', '\'']).next().map(str::trim)
    };
    if value("accountkey=").is_some_and(|key| key.len() >= 40) {
        return true;
    }
    let is_connection = ["server=", "data source=", "host="]
        .iter()
        .any(|key| lower.contains(key));
    is_connection
        && lower.contains(';')
        && ["password=", "pwd="]
            .iter()
            .any(|key| value(key).is_some_and(is_real))
}

/// `scheme://name:password@host`
fn has_address_password(line: &str) -> bool {
    line.split("://").skip(1).any(|rest| {
        let host = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '<' | '>'))
            .map_or(rest, |end| &rest[..end]);
        host.rsplit_once('@')
            .and_then(|(user, _)| user.split_once(':'))
            .is_some_and(|(_, password)| is_real(&password.to_ascii_lowercase()))
    })
}

/// Not a gap that somebody fills in later. `value` is lower case.
fn is_real(value: &str) -> bool {
    let gaps = [
        "your", "xxx", "***", "...", "changeme", "password", "secret", "example",
    ];
    !value.is_empty()
        && !value.starts_with(['$', '{', '<', '%', '#', '['])
        && !gaps.iter().any(|gap| value.starts_with(gap))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_staged_list_that_broke_off_is_never_taken_for_whole() {
        let id = "1".repeat(40);
        let record = format!(":000000 100644 {} {id} A\0a.ini\0", "0".repeat(40));
        let out = |read_failed| Output {
            code: 0,
            stdout: record.clone().into_bytes(),
            stderr: String::new(),
            truncated: read_failed,
            read_failed,
        };
        assert_eq!(parse_raw(&out(false)).unwrap()[0].path, "a.ini");
        // The break falls right after a whole record.
        assert!(parse_raw(&out(true)).is_err());
    }

    #[test]
    fn names_of_password_files_are_known_and_examples_are_not() {
        for name in [".env", "web/.env.production", "deploy/id_rsa", "Sign.PFX"] {
            assert!(is_secret_name(name), "{name}");
        }
        for name in [
            ".env.example",
            ".environment",
            "id_rsa.pub",
            "Content/Key.uasset",
        ] {
            assert!(!is_secret_name(name), "{name}");
        }
    }

    // Put together here, so that no scanner takes this file for a leak.
    #[test]
    fn keys_and_passwords_are_seen_in_a_line() {
        let long = "a1B2".repeat(15);
        for (line, secret) in [
            (
                format!("-----BEGIN RSA {}", "PRIVATE KEY-----"),
                Secret::PrivateKey,
            ),
            (format!("token: gh{}{long}", "p_"), Secret::Token),
            (
                format!("key = \"AK{}{}\"", "IA", "A1B2".repeat(4)),
                Secret::Token,
            ),
            (
                format!("Server=db;User Id=sa;Pass{}", "word=Tr0ub4dor;"),
                Secret::Password,
            ),
            (
                format!("postgres://app:{}@db/game", "Tr0ub4dor"),
                Secret::Password,
            ),
            (
                format!("Name=x;Account{}{long}==", "Key="),
                Secret::Password,
            ),
        ] {
            assert_eq!(in_line(&line), Some(secret), "{line}");
        }
    }

    #[test]
    fn ordinary_lines_and_gaps_to_fill_in_are_quiet() {
        for line in [
            "-----BEGIN PUBLIC KEY-----",
            "ghp_short",
            "Server=db;Password=${DB_PASSWORD};",
            "Server=db;Password=;",
            "https://user:<password>@host",
            "https://example.com:8080/a@b",
            "password=hunter2",
            "ssh://git@github.com/a/b",
        ] {
            assert_eq!(in_line(line), None, "{line}");
        }
        assert!(in_text(b"\0-----BEGIN PRIVATE KEY-----").is_empty());
    }
}
