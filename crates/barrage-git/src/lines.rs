//! Single lines of a diff: staged, unstaged or discarded.
//!
//! The new content is put together here, byte for byte, and not with a patch:
//! `git apply` has its own ideas about line ends.

use std::{collections::HashSet, io::Write as _, path::Path};

use barrage_core::{ChangeKind, RepoPath};
use tokio_util::sync::CancellationToken;

use crate::{
    DiffKind, DiffLine, Discarded, GitCli, GitError, GitErrorKind, LineKind, discarded::move_back,
    parse_unified,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineAction {
    /// From the folder into the index.
    Stage,
    /// Out of the index again.
    Unstage,
    /// Out of the folder. What the file held before is kept.
    Discard,
}

fn changed() -> GitError {
    GitError::specific(
        GitErrorKind::DiffChanged,
        "the file changed in the meantime, look at it again".to_owned(),
    )
}

/// A new file in place of the old one, never written into it: what a discard
/// keeps can be a second name of the old file, and would change with it.
fn replace(file: &Path, content: &[u8]) -> std::io::Result<()> {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(".barrage-new");
    let beside = file.with_file_name(name);
    let mut new = std::fs::File::create_new(&beside)?;
    let done = new.write_all(content);
    drop(new);
    let done = done.and_then(|()| move_back(&beside, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

fn whole_only(path: &RepoPath) -> GitError {
    GitError::InvalidInput(format!(
        "`{path}` has no lines to choose from, only the whole file can go"
    ))
}

/// A line of the diff with its bytes, line end included.
struct Raw<'a> {
    line: DiffLine,
    bytes: &'a [u8],
}

/// The lines of each block, with the place of its first line in the old and in
/// the new file.
fn raw_blocks<'a>(
    path: &RepoPath,
    diff: &'a [u8],
) -> Result<Vec<(usize, usize, Vec<Raw<'a>>)>, GitError> {
    let DiffKind::Text { hunks, .. } = parse_unified(path, diff, usize::MAX)?.kind else {
        return Err(whole_only(path));
    };
    let mut bytes = diff
        .split_inclusive(|b| *b == b'\n')
        .skip_while(|line| !line.starts_with(b"@@"));
    let mut blocks = Vec::new();
    for hunk in hunks {
        bytes.next(); // `@@ … @@`
        let mut lines: Vec<Raw<'a>> = Vec::new();
        for line in hunk.lines {
            let raw = bytes.next().ok_or_else(changed)?;
            if line.kind == LineKind::NoNewline {
                if let Some(last) = lines.last_mut() {
                    last.bytes = last.bytes.strip_suffix(b"\n").unwrap_or(last.bytes);
                }
                continue;
            }
            let bytes = raw.get(1..).unwrap_or_default();
            lines.push(Raw { line, bytes });
        }
        let at = |start: u32| usize::try_from(start.saturating_sub(1)).unwrap_or(usize::MAX);
        blocks.push((at(hunk.old_start), at(hunk.new_start), lines));
    }
    Ok(blocks)
}

fn without_end(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// `base` with the `chosen` lines of `diff` done. `base` is the old side of the
/// diff, or with `back` the new one, where the lines are taken back.
fn rebuild(
    path: &RepoPath,
    base: &[u8],
    diff: &[u8],
    chosen: &[DiffLine],
    back: bool,
) -> Result<Vec<u8>, GitError> {
    let blocks = raw_blocks(path, diff)?;
    let (here, coming) = if back {
        (LineKind::Added, LineKind::Deleted)
    } else {
        (LineKind::Deleted, LineKind::Added)
    };
    let wanted: HashSet<&DiffLine> = chosen.iter().collect();
    let found = blocks
        .iter()
        .flat_map(|(_, _, lines)| lines)
        .filter(|raw| raw.line.kind != LineKind::Context && wanted.contains(&raw.line))
        .count();
    if wanted.is_empty() || found != wanted.len() {
        return Err(changed());
    }

    let base: Vec<&[u8]> = base.split_inclusive(|b| *b == b'\n').collect();
    // First compare, and learn whether the folder has `\r\n` where git has `\n`.
    let mut converted = false;
    for (old, new, lines) in &blocks {
        let start = if back { *new } else { *old };
        let there = lines.iter().filter(|raw| raw.line.kind != coming);
        for (at, raw) in (start..).zip(there) {
            let there = base.get(at).ok_or_else(changed)?;
            if without_end(there) != without_end(raw.bytes) {
                return Err(changed());
            }
            converted |= there.ends_with(b"\r\n")
                && raw.bytes.ends_with(b"\n")
                && !raw.bytes.ends_with(b"\r\n");
        }
    }
    let end: &[u8] = if converted { b"\r\n" } else { b"\n" };

    let mut out: Vec<u8> = Vec::new();
    let mut push = |line: &[u8]| {
        // Something follows a last line that had no end.
        if !out.is_empty() && !out.ends_with(b"\n") {
            out.extend_from_slice(end);
        }
        out.extend_from_slice(line);
    };
    let mut at = 0;
    for (old, new, lines) in &blocks {
        let start = if back { *new } else { *old };
        for line in base.get(at..start).ok_or_else(changed)? {
            push(line);
        }
        at = start;
        for raw in lines {
            let is_wanted = wanted.contains(&raw.line);
            if raw.line.kind == coming {
                if is_wanted {
                    match raw.bytes.strip_suffix(b"\n") {
                        Some(text) if converted => push(&[text, end].concat()),
                        _ => push(raw.bytes),
                    }
                }
                continue;
            }
            if raw.line.kind != here || !is_wanted {
                push(base[at]);
            }
            at += 1;
        }
    }
    for line in base.get(at..).ok_or_else(changed)? {
        push(line);
    }
    Ok(out)
}

impl GitCli {
    /// Does `action` with the `chosen` lines, as [`GitCli::diff_file`] showed
    /// them. Changes nothing when one of them is not there any more. Only for
    /// a text file that both sides have.
    pub async fn change_lines(
        &self,
        path: &RepoPath,
        action: LineAction,
        chosen: &[DiffLine],
        cancel: &CancellationToken,
    ) -> (Result<(), GitError>, Option<Discarded>) {
        let (content, mode) = match self.with_lines(path, action, chosen, cancel).await {
            Ok(new) => new,
            Err(e) => return (Err(e), None),
        };
        if action == LineAction::Discard {
            let file = self.root().join(path.as_str());
            let write = async move {
                tokio::task::spawn_blocking(move || replace(&file, &content))
                    .await
                    .map_err(|e| GitError::Parse(format!("writing the file failed: {e}")))?
                    .map_err(|e| {
                        GitError::specific(
                            GitErrorKind::FilesInUse,
                            format!("the file could not be written: {e}"),
                        )
                    })
            };
            return self.keeping(std::slice::from_ref(path), write).await;
        }
        (
            self.write_to_index(path, content, &mode, cancel).await,
            None,
        )
    }

    async fn with_lines(
        &self,
        path: &RepoPath,
        action: LineAction,
        chosen: &[DiffLine],
        cancel: &CancellationToken,
    ) -> Result<(Vec<u8>, String), GitError> {
        let status = self.status(cancel).await?;
        let change = status
            .iter()
            .find(|c| c.path == *path)
            .ok_or_else(changed)?;
        let side = match action {
            LineAction::Unstage => &change.staged,
            LineAction::Stage | LineAction::Discard => &change.unstaged,
        };
        let side = side.as_ref().ok_or_else(changed)?;
        if change.conflicted || *side != ChangeKind::Modified {
            return Err(whole_only(path));
        }
        let listed = self
            .run_ok(
                self.command()
                    .args(["--no-optional-locks", "--literal-pathspecs"])
                    .args(["ls-files", "-s", "-z", "--", path.as_str()]),
                "git ls-files",
                cancel,
            )
            .await?;
        let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
        let mut parts = listed.split([' ', '\t']);
        let (Some(mode), Some(id)) = (parts.next(), parts.next()) else {
            return Err(changed());
        };
        // Not a link, and not a repository of its own.
        if !mode.starts_with("100") {
            return Err(whole_only(path));
        }
        let diff = self
            .raw_diff(path, action == LineAction::Unstage, false, cancel)
            .await?;
        let base = if action == LineAction::Discard {
            std::fs::read(self.root().join(path.as_str())).map_err(|_| changed())?
        } else {
            let blob = self
                .run_ok(
                    self.command().args(["cat-file", "blob", id]),
                    "git cat-file",
                    cancel,
                )
                .await?;
            if blob.truncated {
                return Err(whole_only(path));
            }
            blob.stdout
        };
        let back = action != LineAction::Stage;
        Ok((rebuild(path, &base, &diff, chosen, back)?, mode.to_owned()))
    }

    async fn write_to_index(
        &self,
        path: &RepoPath,
        content: Vec<u8>,
        mode: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        // `--stdin` without a path: no filter changes the bytes again.
        let made = self
            .run_ok(
                self.writing_command()
                    .args(["hash-object", "-w", "--stdin"])
                    .stdin(content),
                "git hash-object",
                cancel,
            )
            .await?;
        let id = String::from_utf8_lossy(&made.stdout).trim().to_owned();
        self.run_ok(
            self.writing_command()
                .args(["update-index", "-z", "--index-info"])
                .stdin(format!("{mode} {id} 0\t{path}\0").into_bytes()),
            "git update-index",
            cancel,
        )
        .await?;
        Ok(())
    }
}
