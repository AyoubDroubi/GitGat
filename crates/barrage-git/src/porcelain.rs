//! Parser for `git status --porcelain=v2 -z`.

use barrage_core::{ChangeKind, FileChange, RepoPath};

use crate::GitError;

fn parse_err(msg: impl Into<String>) -> GitError {
    GitError::Parse(msg.into())
}

fn side(code: char, from: Option<&RepoPath>) -> Result<Option<ChangeKind>, GitError> {
    let need_from = |kind: &str| {
        from.cloned()
            .ok_or_else(|| parse_err(format!("{kind} entry without original path")))
    };
    Ok(match code {
        '.' => None,
        'M' => Some(ChangeKind::Modified),
        'A' => Some(ChangeKind::Added),
        'D' => Some(ChangeKind::Deleted),
        'T' => Some(ChangeKind::TypeChanged),
        'R' => Some(ChangeKind::Renamed {
            from: need_from("rename")?,
        }),
        'C' => Some(ChangeKind::Copied {
            from: need_from("copy")?,
        }),
        other => return Err(parse_err(format!("unknown status code `{other}`"))),
    })
}

/// A blob id, or `None` for git's all-zero "no such blob".
fn blob(oid: &str) -> Option<String> {
    (!oid.bytes().all(|b| b == b'0')).then(|| oid.to_owned())
}

fn repo_path(raw: &str) -> Result<RepoPath, GitError> {
    RepoPath::parse(raw).map_err(|e| parse_err(format!("invalid path `{raw}`: {e}")))
}

fn xy(field: &str) -> Result<(char, char), GitError> {
    let mut chars = field.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(x), Some(y), None) => Ok((x, y)),
        _ => Err(parse_err(format!("bad XY field `{field}`"))),
    }
}

fn utf8(raw: &[u8]) -> Result<&str, GitError> {
    std::str::from_utf8(raw).map_err(|_| parse_err("path is not valid UTF-8"))
}

/// A complete status answer.
#[derive(Debug)]
pub(crate) struct Status {
    pub(crate) changes: Vec<FileChange>,
    /// Untracked folders that are repositories of their own (`? folder/`).
    pub(crate) nested: Vec<RepoPath>,
}

/// Parses the stdout of `git status --porcelain=v2 --branch -z`. git prints
/// the branch header even when nothing changed, so an answer without it was
/// lost, and is not a clean tree.
pub(crate) fn parse_status(bytes: &[u8]) -> Result<Status, GitError> {
    if !bytes.starts_with(b"# branch.oid ") {
        return Err(parse_err("status without its header (incomplete output)"));
    }
    let nested = bytes
        .split(|b| *b == 0)
        .filter_map(|r| r.strip_prefix(b"? ")?.strip_suffix(b"/"))
        .map(|p| repo_path(utf8(p)?))
        .collect::<Result<_, _>>()?;
    Ok(Status {
        changes: parse_porcelain_v2_z(bytes)?,
        nested,
    })
}

/// Parses the complete stdout of `git status --porcelain=v2 -z`.
///
/// Every record must be NUL-terminated and carry all required fields;
/// anything else (including output cut short) is a [`GitError::Parse`].
pub fn parse_porcelain_v2_z(bytes: &[u8]) -> Result<Vec<FileChange>, GitError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let Some((&0, body)) = bytes.split_last() else {
        return Err(parse_err(
            "output is not NUL-terminated (incomplete record)",
        ));
    };
    let mut records = body.split(|b| *b == 0);
    let mut out = Vec::new();
    while let Some(raw) = records.next() {
        let rec = utf8(raw)?;
        match rec.chars().next() {
            Some('1') => {
                let f: Vec<&str> = rec.splitn(9, ' ').collect();
                if f.len() != 9 {
                    return Err(parse_err(format!("short ordinary record `{rec}`")));
                }
                let (x, y) = xy(f[1])?;
                out.push(FileChange {
                    path: repo_path(f[8])?,
                    staged: side(x, None)?,
                    unstaged: side(y, None)?,
                    conflicted: false,
                    head_oid: blob(f[6]),
                    index_oid: Some(f[7].to_owned()),
                });
            }
            Some('2') => {
                let f: Vec<&str> = rec.splitn(10, ' ').collect();
                if f.len() != 10 {
                    return Err(parse_err(format!("short rename record `{rec}`")));
                }
                let orig = records
                    .next()
                    .ok_or_else(|| parse_err("rename record missing original path"))?;
                let from = repo_path(utf8(orig)?)?;
                let (x, y) = xy(f[1])?;
                out.push(FileChange {
                    path: repo_path(f[9])?,
                    staged: side(x, Some(&from))?,
                    unstaged: side(y, Some(&from))?,
                    conflicted: false,
                    head_oid: blob(f[6]),
                    index_oid: Some(f[7].to_owned()),
                });
            }
            Some('u') => {
                let f: Vec<&str> = rec.splitn(11, ' ').collect();
                if f.len() != 11 {
                    return Err(parse_err(format!("short unmerged record `{rec}`")));
                }
                xy(f[1])?;
                out.push(FileChange {
                    path: repo_path(f[10])?,
                    staged: None,
                    unstaged: None,
                    conflicted: true,
                    head_oid: None,
                    index_oid: None,
                });
            }
            Some('?') => {
                let path = rec
                    .strip_prefix("? ")
                    .ok_or_else(|| parse_err("malformed untracked record"))?;
                out.push(FileChange {
                    path: repo_path(path)?,
                    staged: None,
                    unstaged: Some(ChangeKind::Untracked),
                    conflicted: false,
                    head_oid: None,
                    index_oid: None,
                });
            }
            // Ignored entries and header lines are not part of the model.
            Some('!' | '#') => {}
            _ => return Err(parse_err(format!("unknown record `{rec}`"))),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "1a2b3c4d5e6f1a2b3c4d5e6f1a2b3c4d5e6f1a2b";

    fn one(bytes: &[u8]) -> FileChange {
        let mut v = parse_porcelain_v2_z(bytes).unwrap();
        assert_eq!(v.len(), 1);
        v.remove(0)
    }

    fn ordinary(xy: &str, path: &str) -> Vec<u8> {
        format!("1 {xy} N... 100644 100644 100644 {H} {H} {path}\0").into_bytes()
    }

    #[test]
    fn ordinary_unstaged_modification() {
        let c = one(&ordinary(".M", "README.md"));
        assert_eq!(c.path.as_str(), "README.md");
        assert_eq!(c.staged, None);
        assert_eq!(c.unstaged, Some(ChangeKind::Modified));
        assert!(!c.conflicted);
    }

    #[test]
    fn ordinary_and_rename_records_carry_the_index_oid() {
        const I: &str = "0123456789abcdef0123456789abcdef01234567";
        let c = one(format!("1 .M N... 100644 100644 100644 {H} {I} a.txt\0").as_bytes());
        assert_eq!(c.index_oid.as_deref(), Some(I));
        let bytes = format!("2 R. N... 100644 100644 100644 {H} {I} R100 new.txt\0old.txt\0");
        assert_eq!(one(bytes.as_bytes()).index_oid.as_deref(), Some(I));
    }

    #[test]
    fn ordinary_and_rename_records_carry_the_head_oid_unless_new() {
        const I: &str = "0123456789abcdef0123456789abcdef01234567";
        let c = one(format!("1 .M N... 100644 100644 100644 {H} {I} a.txt\0").as_bytes());
        assert_eq!(c.head_oid.as_deref(), Some(H));
        let bytes = format!("2 R. N... 100644 100644 100644 {H} {I} R100 new.txt\0old.txt\0");
        assert_eq!(one(bytes.as_bytes()).head_oid.as_deref(), Some(H));
        // A file new in the index has no HEAD blob (git prints zeros).
        let zero = "0".repeat(40);
        let added = one(format!("1 A. N... 000000 100644 100644 {zero} {I} n.txt\0").as_bytes());
        assert_eq!(added.head_oid, None);
        assert_eq!(one(b"? u.txt\0").head_oid, None);
    }

    #[test]
    fn untracked_and_unmerged_have_no_index_oid() {
        assert_eq!(one(b"? a.txt\0").index_oid, None);
        let bytes = format!("u UU N... 100644 100644 100644 100644 {H} {H} {H} c.txt\0");
        assert_eq!(one(bytes.as_bytes()).index_oid, None);
    }

    #[test]
    fn staged_add() {
        let c = one(&ordinary("A.", "src/new file.rs"));
        assert_eq!(c.path.as_str(), "src/new file.rs");
        assert_eq!(c.staged, Some(ChangeKind::Added));
        assert_eq!(c.unstaged, None);
    }

    #[test]
    fn rename_reads_original_path_from_next_record() {
        let bytes = format!("2 R. N... 100644 100644 100644 {H} {H} R100 new name.txt\0old.txt\0");
        let c = one(bytes.as_bytes());
        assert_eq!(c.path.as_str(), "new name.txt");
        match c.staged {
            Some(ChangeKind::Renamed { from }) => assert_eq!(from.as_str(), "old.txt"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(c.unstaged, None);
    }

    #[test]
    fn unmerged_is_conflicted() {
        let bytes = format!("u UU N... 100644 100644 100644 100644 {H} {H} {H} conflict.txt\0");
        let c = one(bytes.as_bytes());
        assert_eq!(c.path.as_str(), "conflict.txt");
        assert!(c.conflicted);
        assert_eq!((c.staged, c.unstaged), (None, None));
    }

    #[test]
    fn untracked_arabic_path_with_quotes_and_leading_dash() {
        let c = one("? Content/مستوى 1/-Hero \"v2\".uasset\0".as_bytes());
        assert_eq!(c.path.as_str(), "Content/مستوى 1/-Hero \"v2\".uasset");
        assert_eq!(c.unstaged, Some(ChangeKind::Untracked));
        assert_eq!(c.staged, None);
    }

    #[test]
    fn path_with_newline() {
        let c = one(&ordinary(".M", "a\nb.txt"));
        assert_eq!(c.path.as_str(), "a\nb.txt");
    }

    #[test]
    fn several_records_in_order() {
        let mut bytes = ordinary(".M", "a.txt");
        bytes.extend_from_slice(b"? b.txt\0");
        let v = parse_porcelain_v2_z(&bytes).unwrap();
        let names: Vec<_> = v.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
    }

    #[test]
    fn empty_output_is_empty_status() {
        assert!(parse_porcelain_v2_z(b"").unwrap().is_empty());
    }

    #[test]
    fn a_status_without_its_header_is_not_a_clean_tree() {
        for bytes in [
            &b""[..],
            b"? a.txt\0",
            b"# branch.oi",
            b"# branch.head main\0",
        ] {
            assert!(
                matches!(parse_status(bytes), Err(GitError::Parse(_))),
                "{bytes:?}"
            );
        }
        let clean = parse_status(b"# branch.oid (initial)\0# branch.head main\0").unwrap();
        assert!(clean.changes.is_empty() && clean.nested.is_empty());
        let found = parse_status(b"# branch.oid (initial)\0# branch.head main\0? a\0? n/\0");
        let found = found.unwrap();
        assert_eq!(found.changes.len(), 2);
        assert_eq!(found.nested[0].as_str(), "n");
    }

    #[test]
    fn rejects_incomplete_output() {
        // Missing trailing NUL.
        assert!(matches!(
            parse_porcelain_v2_z(b"? a.txt"),
            Err(GitError::Parse(_))
        ));
        // Rename without its original path record.
        let bytes = format!("2 R. N... 100644 100644 100644 {H} {H} R100 new.txt\0");
        assert!(matches!(
            parse_porcelain_v2_z(bytes.as_bytes()),
            Err(GitError::Parse(_))
        ));
        // Truncated ordinary record (missing fields).
        assert!(matches!(
            parse_porcelain_v2_z(b"1 .M N... 100644\0"),
            Err(GitError::Parse(_))
        ));
        // Unknown record type.
        assert!(matches!(
            parse_porcelain_v2_z(b"x what\0"),
            Err(GitError::Parse(_))
        ));
    }
}
