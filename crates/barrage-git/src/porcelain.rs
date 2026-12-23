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
