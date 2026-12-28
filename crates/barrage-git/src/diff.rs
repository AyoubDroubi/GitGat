//! Single-file diffs: `git diff` output parsed into hunks for the diff viewer.
//!
//! Line text is exactly what git prints minus the leading `+`/`-`/` ` marker
//! and the trailing `\n`. A trailing `\r` (CRLF files) is left in place; the UI
//! renders it invisibly.

use barrage_core::RepoPath;
use serde::{Deserialize, Serialize};

use crate::GitError;

/// Default cap on diff lines (across all hunks) returned to the UI.
pub const DEFAULT_MAX_LINES: usize = 5000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DiffKind {
    Text {
        hunks: Vec<Hunk>,
        /// `true` if `max_lines` was reached and more lines were dropped.
        truncated: bool,
    },
    /// `is_lfs`: a Git LFS pointer diff (sizes are the real asset sizes);
    /// `false` for git's own binary detection.
    Binary {
        old_size: Option<u64>,
        new_size: Option<u64>,
        is_lfs: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// The full `@@ -a,b +c,d @@ section` line.
    pub header: String,
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Context,
    Added,
    Deleted,
    /// The `\ No newline at end of file` marker; `text` is the whole line.
    NoNewline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: RepoPath,
    pub kind: DiffKind,
}

/// Parses `@@ -a[,b] +c[,d] @@ ...` into `(old_start, new_start)`.
fn parse_hunk_header(line: &str) -> Result<(u32, u32), GitError> {
    let bad = || GitError::Parse(format!("malformed hunk header `{line}`"));
    let rest = line.strip_prefix("@@ -").ok_or_else(bad)?;
    let (old, rest) = rest.split_once(" +").ok_or_else(bad)?;
    let (new, _) = rest.split_once(" @@").ok_or_else(bad)?;
    let start = |range: &str| -> Result<u32, GitError> {
        range
            .split(',')
            .next()
            .and_then(|n| n.parse().ok())
            .ok_or_else(bad)
    };
    Ok((start(old)?, start(new)?))
}

/// Parses the unified diff of ONE file. The caller's `path` is authoritative:
/// header paths (which git may C-quote) are ignored. At most `max_lines` diff
/// lines are kept across all hunks; dropping any sets `truncated`.
pub fn parse_unified(
    path: &RepoPath,
    bytes: &[u8],
    max_lines: usize,
) -> Result<FileDiff, GitError> {
    let text = String::from_utf8_lossy(bytes);
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut truncated = false;
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let mut kept = 0usize;
    let mut skipping = false;

    for line in text.split_inclusive('\n') {
        let line = line.strip_suffix('\n').unwrap_or(line);
        if hunks.is_empty() && !line.starts_with("@@") {
            // File header region (before the first hunk).
            if line.starts_with("Binary files ") && line.ends_with(" differ") {
                return Ok(FileDiff {
                    path: path.clone(),
                    kind: DiffKind::Binary {
                        old_size: None,
                        new_size: None,
                        is_lfs: false,
                    },
                });
            }
            continue;
        }
        if line.starts_with("@@") {
            let (old_start, new_start) = parse_hunk_header(line)?;
            old_no = old_start;
            new_no = new_start;
            if truncated {
                skipping = true;
            } else {
                hunks.push(Hunk {
                    header: line.to_owned(),
                    old_start,
                    new_start,
                    lines: Vec::new(),
                });
            }
            continue;
        }
        if skipping {
            continue;
        }
        let Some(hunk) = hunks.last_mut() else {
            continue;
        };
        let (kind, body) = match line.as_bytes().first() {
            Some(b' ') => (LineKind::Context, &line[1..]),
            Some(b'+') => (LineKind::Added, &line[1..]),
            Some(b'-') => (LineKind::Deleted, &line[1..]),
            Some(b'\\') => (LineKind::NoNewline, line),
            _ => {
                return Err(GitError::Parse(format!(
                    "unexpected line in hunk `{}`",
                    line.chars().take(40).collect::<String>()
                )));
            }
        };
        // The marker belongs to the line before it, so it never counts.
        if kind != LineKind::NoNewline {
            if kept == max_lines {
                truncated = true;
                skipping = true;
                continue;
            }
            kept += 1;
        } else if hunk.lines.is_empty() {
            continue;
        }
        let (o, n) = match kind {
            LineKind::Context => (Some(old_no), Some(new_no)),
            LineKind::Added => (None, Some(new_no)),
            LineKind::Deleted => (Some(old_no), None),
            LineKind::NoNewline => (None, None),
        };
        if o.is_some() {
            old_no += 1;
        }
        if n.is_some() {
            new_no += 1;
        }
        hunk.lines.push(DiffLine {
            kind,
            old_no: o,
            new_no: n,
            text: body.to_owned(),
        });
    }
    if let Some((old_size, new_size)) = lfs_pointer_sizes(&hunks) {
        return Ok(FileDiff {
            path: path.clone(),
            kind: DiffKind::Binary {
                old_size,
                new_size,
                is_lfs: true,
            },
        });
    }
    Ok(FileDiff {
        path: path.clone(),
        kind: DiffKind::Text { hunks, truncated },
    })
}

/// Global options for every `git diff` / `diff-tree -p` whose output
/// [`parse_unified`] reads, so user config cannot change the header prefixes.
pub(crate) const DIFF_CONFIG: [&str; 4] = [
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
];

/// Diff options pinning the header prefixes to `a/` and `b/`.
pub(crate) const DIFF_PREFIXES: [&str; 2] = ["--src-prefix=a/", "--dst-prefix=b/"];

const LFS_VERSION_LINE: &str = "version https://git-lfs.github.com/spec/v1";

/// An LFS-tracked file diffs as a 3-line text diff of the pointer (git has no
/// textconv for it), so recognise the pointer and report the real sizes.
fn lfs_pointer_sizes(hunks: &[Hunk]) -> Option<(Option<u64>, Option<u64>)> {
    let hunk = hunks
        .iter()
        .find(|h| h.lines.first().is_some_and(|l| l.text == LFS_VERSION_LINE))?;
    let (mut old, mut new) = (None, None);
    for line in &hunk.lines {
        let Some(size) = line
            .text
            .strip_prefix("size ")
            .and_then(|n| n.trim_end().parse::<u64>().ok())
        else {
            continue;
        };
        match line.kind {
            LineKind::Deleted => old = Some(size),
            LineKind::Added => new = Some(size),
            LineKind::Context => (old, new) = (Some(size), Some(size)),
            LineKind::NoNewline => {}
        }
    }
    (old.is_some() || new.is_some()).then_some((old, new))
}
