//! Whole-tree and whole-worktree listings, one git process each.

use barrage_core::RepoPath;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, attrs::require_oid};

/// A file (or symlink) of a tree; submodules are not files and are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeFile {
    pub path: RepoPath,
    /// Blob id.
    pub oid: String,
}

/// A listing, and the file names in it that cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing<T> {
    pub files: Vec<T>,
    /// Names [`RepoPath`] cannot represent (not UTF-8, a backslash, a
    /// drive-like start), as text to show. Such a file is neither skipped
    /// silently nor listed under another name.
    pub unusable: Vec<String>,
}

impl<T> Listing<T> {
    fn collect(found: impl Iterator<Item = Result<T, String>>) -> Self {
        let mut list = Self {
            files: Vec::new(),
            unusable: Vec::new(),
        };
        for item in found {
            match item {
                Ok(file) => list.files.push(file),
                Err(name) => list.unusable.push(name),
            }
        }
        list
    }
}

/// NUL-terminated records of a listing. A cut-off capture is an error: the
/// caller would otherwise take a shorter list for the whole one.
pub(crate) fn records<'a>(
    stdout: &'a [u8],
    truncated: bool,
    what: &str,
) -> Result<impl Iterator<Item = &'a [u8]>, GitError> {
    let body = match stdout.split_last() {
        None => &[][..],
        Some((0, body)) => body,
        Some(_) => return Err(GitError::Parse(format!("truncated {what} output"))),
    };
    if truncated {
        return Err(GitError::Parse(format!("truncated {what} output")));
    }
    Ok(body.split(|b| *b == 0).filter(|r| !r.is_empty()))
}

/// [`records`] of a command that may leave a daemon behind, which holds the pipe
/// and makes a whole answer look cut. A read that failed is an error all the same.
pub(crate) fn read_records<'a>(
    out: &'a barrage_process::Output,
    what: &str,
) -> Result<impl Iterator<Item = &'a [u8]>, GitError> {
    records(&out.stdout, out.read_failed, what)
}

/// The names of a `-z` listing. A list that breaks off is an error: what is
/// missing in it would count as deleted, or as free of conflicts.
pub(crate) fn names_in(
    out: &barrage_process::Output,
    what: &str,
) -> Result<std::collections::BTreeSet<String>, GitError> {
    let names = records(&out.stdout, out.truncated, what)?;
    Ok(names
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect())
}

/// The path exactly as git names it. For one that is not UTF-8, or that
/// `RepoPath` would rewrite (a backslash in the name) or refuse, the name to
/// show: rewriting it would name another file.
fn exact_path(raw: &[u8]) -> Result<RepoPath, String> {
    std::str::from_utf8(raw)
        .ok()
        .and_then(|text| RepoPath::parse(text).ok().filter(|p| p.as_str() == text))
        .ok_or_else(|| shown_name(raw))
}

/// `raw` as text that keeps different names different: bytes that are not
/// UTF-8 and control characters are written as escapes.
fn shown_name(raw: &[u8]) -> String {
    let mut out = String::new();
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_control() {
                out.extend(c.escape_default());
            } else {
                out.push(c);
            }
        }
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02X}"));
        }
    }
    out
}

/// `<mode> <type> <oid>\t<path>`; `None` for a submodule, the inner error is
/// the name of a file that cannot be used.
fn tree_record(record: &[u8]) -> Result<Option<Result<TreeFile, String>>, GitError> {
    let bad = || {
        GitError::Parse(format!(
            "malformed ls-tree record `{}`",
            String::from_utf8_lossy(record).escape_debug()
        ))
    };
    let tab = record.iter().position(|b| *b == b'\t').ok_or_else(bad)?;
    let head = std::str::from_utf8(&record[..tab]).map_err(|_| bad())?;
    let mut fields = head.split(' ');
    let (Some(_mode), Some(kind), Some(oid), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(bad());
    };
    match kind {
        "blob" => Ok(Some(exact_path(&record[tab + 1..]).map(|path| TreeFile {
            path,
            oid: oid.to_owned(),
        }))),
        "commit" => Ok(None),
        _ => Err(bad()),
    }
}

impl GitCli {
    /// Every file of the tree `tree_oid`, in git's order. Read-only.
    pub async fn tree_files(
        &self,
        tree_oid: &str,
        cancel: &CancellationToken,
    ) -> Result<Listing<TreeFile>, GitError> {
        require_oid(tree_oid)?;
        let spec = self
            .command()
            .args(["ls-tree", "-r", "-z", "--full-tree", tree_oid])
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git ls-tree", cancel).await?;
        let mut files = Vec::new();
        for record in records(&out.stdout, out.truncated, "ls-tree")? {
            files.extend(tree_record(record)?);
        }
        Ok(Listing::collect(files.into_iter()))
    }

    /// Every path git knows in the working tree: the index plus untracked
    /// files that are not ignored. May repeat a path (conflicts) and may name
    /// files that are gone from disk, or submodules. Read-only.
    pub async fn worktree_files(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Listing<RepoPath>, GitError> {
        let spec = self
            .command()
            .args(["--no-optional-locks", "ls-files", "-z"])
            .args(["--cached", "--others", "--exclude-standard"])
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git ls-files", cancel).await?;
        Ok(Listing::collect(
            records(&out.stdout, out.truncated, "ls-files")?
                // `name/` is another repository inside this one.
                .filter(|r| !r.ends_with(b"/"))
                .map(exact_path),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OID: &str = "1a2b3c4d5e6f1a2b3c4d5e6f1a2b3c4d5e6f1a2b";

    #[test]
    fn cut_off_listings_are_errors_even_on_a_record_boundary() {
        assert_eq!(records(b"a\0b\0", false, "x").unwrap().count(), 2);
        assert_eq!(records(b"", false, "x").unwrap().count(), 0);
        assert!(records(b"a\0b", false, "x").is_err());
        assert!(records(b"a\0b\0", true, "x").is_err());
        assert!(records(b"", true, "x").is_err());
    }

    #[test]
    fn a_read_that_failed_is_an_error_and_a_pipe_that_stayed_open_is_not() {
        let out = |stdout: &[u8], read_failed| barrage_process::Output {
            code: 0,
            stdout: stdout.to_vec(),
            stderr: String::new(),
            truncated: true,
            read_failed,
        };
        assert_eq!(read_records(&out(b"a\0", false), "x").unwrap().count(), 1);
        assert!(read_records(&out(b"a\0", true), "x").is_err());
        assert!(read_records(&out(b"a\0b", false), "x").is_err());
    }

    #[test]
    fn records_keep_unusual_names_and_drop_submodules() {
        let name = "Content/مستوى 1/-Hero \"v2\"\ttab.uasset";
        let file = tree_record(format!("100644 blob {OID}\t{name}").as_bytes())
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!((file.path.as_str(), file.oid.as_str()), (name, OID));
        let sub = format!("160000 commit {OID}\tPlugins/Sub");
        assert_eq!(tree_record(sub.as_bytes()).unwrap(), None);
        assert!(tree_record(b"100644 blob").is_err());
    }

    #[test]
    fn names_that_cannot_be_represented_are_reported_not_dropped() {
        let raw: [&[u8]; 6] = [
            b"caf\xe9.uasset",
            b"caf\xe8.uasset",
            b"a\\b.uasset",
            b"C:x.uasset",
            b"a\x1b\\b",
            b"a/b.uasset",
        ];
        let list = Listing::collect(raw.into_iter().map(exact_path));
        assert_eq!(list.files, [RepoPath::parse("a/b.uasset").unwrap()]);
        assert_eq!(
            list.unusable,
            [
                r"caf\xE9.uasset",
                r"caf\xE8.uasset",
                r"a\b.uasset",
                "C:x.uasset",
                r"a\u{1b}\b"
            ]
        );
    }
}
