//! The staged version that staging again replaces: it may exist nowhere else,
//! neither in a commit nor in the folder.
//!
//! Its content stays in the object database, unnamed, until git tidies up
//! (after two weeks by default). Only its entry in the index has to be known.

use std::collections::HashMap;

use barrage_core::RepoPath;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError};

/// So many paths fit into one command line, whatever their length.
const AT_ONCE: usize = 100;

/// One file of the index: `<mode> <blob id>`, as git writes it.
pub(crate) type Entries = HashMap<String, String>;

/// A staged version that was replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replaced {
    pub path: String,
    /// The entry that was replaced.
    pub before: String,
    /// What is staged now; `None` for a file that is staged as deleted.
    pub now: Option<String>,
}

fn parse(out: &[u8]) -> Entries {
    out.split(|b| *b == 0)
        .filter_map(|line| {
            let (entry, path) = std::str::from_utf8(line).ok()?.split_once('\t')?;
            // The stage: the sides of a conflict are no staged version.
            let entry = entry.strip_suffix(" 0")?;
            Some((path.to_owned(), entry.to_owned()))
        })
        .collect()
}

/// It comes back from the window, and goes to git.
fn is_entry(entry: &str) -> bool {
    entry.split_once(' ').is_some_and(|(mode, id)| {
        matches!(mode, "100644" | "100755" | "120000")
            && matches!(id.len(), 40 | 64)
            && id.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

impl GitCli {
    pub(crate) async fn index_entries(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<Entries, GitError> {
        let mut entries = Entries::new();
        for some in paths.chunks(AT_ONCE) {
            let out = self
                .run_ok(
                    self.command()
                        .args(["--no-optional-locks", "--literal-pathspecs"])
                        .args(["ls-files", "--stage", "-z", "--"])
                        .args(some.iter().map(RepoPath::as_str)),
                    "git ls-files",
                    cancel,
                )
                .await?;
            entries.extend(parse(&out.stdout));
        }
        Ok(entries)
    }

    /// [`GitCli::stage`] that also tells which staged versions it replaced:
    /// those of files that were changed again after they had been staged.
    pub async fn stage_again(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(Vec<RepoPath>, Vec<Replaced>), GitError> {
        let work = self.stage_impl(paths, cancel);
        let (staged, before) = self.interruptible("stage", work).await?;
        Ok((staged, self.replaced(before, cancel).await))
    }

    /// [`GitCli::unstage`] that also tells which staged versions are now
    /// neither staged nor in the folder: those of files changed again since.
    pub async fn unstage_again(
        &self,
        paths: &[RepoPath],
        cancel: &CancellationToken,
    ) -> Result<(Vec<RepoPath>, Vec<Replaced>), GitError> {
        let work = self.unstage_impl(paths, cancel);
        let (files, before) = self.interruptible("unstage", work).await?;
        Ok((files, self.replaced(before, cancel).await))
    }

    /// Which entries of `before` are other ones now. It is done: this must not
    /// say that it failed.
    async fn replaced(&self, before: Entries, cancel: &CancellationToken) -> Vec<Replaced> {
        let twice: Vec<RepoPath> = before
            .keys()
            .filter_map(|path| RepoPath::parse(path).ok())
            .collect();
        let after = self.index_entries(&twice, cancel).await;
        let mut replaced: Vec<Replaced> = after.map_or_else(
            |_| Vec::new(),
            |after| {
                before
                    .into_iter()
                    .filter(|(path, entry)| after.get(path) != Some(entry) && is_entry(entry))
                    .map(|(path, before)| Replaced {
                        now: after.get(&path).cloned(),
                        path,
                        before,
                    })
                    .collect()
            },
        );
        replaced.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        replaced
    }

    /// Stages the replaced versions again. The folder is left alone. Returns
    /// the files whose staged version is another one by now, or whose content
    /// git let go: those stay as they are.
    pub async fn undo_stage(
        &self,
        files: &[Replaced],
        cancel: &CancellationToken,
    ) -> Result<Vec<RepoPath>, GitError> {
        let mut paths = Vec::with_capacity(files.len());
        for file in files {
            let path = RepoPath::parse(&file.path)
                .ok()
                .filter(|_| is_entry(&file.before))
                .ok_or_else(|| GitError::InvalidInput("not a staged version".into()))?;
            paths.push(path);
        }
        let now = self.index_entries(&paths, cancel).await?;
        let (mut left, mut lines) = (Vec::new(), Vec::new());
        for (file, path) in files.iter().zip(paths) {
            let id = file.before.split_once(' ').map_or("", |(_, id)| id);
            if now.get(&file.path) != file.now.as_ref()
                || self.object_size(id, cancel).await?.is_none()
            {
                left.push(path);
                continue;
            }
            lines.extend_from_slice(file.before.as_bytes());
            lines.push(b'\t');
            lines.extend_from_slice(file.path.as_bytes());
            lines.push(0);
        }
        if !lines.is_empty() {
            let spec = self
                .writing_command()
                .args(["update-index", "-z", "--index-info"])
                .stdin(lines);
            self.interruptible("stage", self.run_ok(spec, "git update-index", cancel))
                .await?;
        }
        Ok(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_entries_are_taken() {
        let id = "a".repeat(40);
        assert!(is_entry(&format!("100644 {id}")));
        for bad in [
            format!("160000 {id}"),
            format!("100644 {id}\tother"),
            "100644 abc".to_owned(),
            id.clone(),
        ] {
            assert!(!is_entry(&bad), "{bad}");
        }
        let out = format!("100644 {id} 0\tä b\x00100644 {id} 2\tconflict\0");
        let entries = parse(out.as_bytes());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries["ä b"], format!("100644 {id}"));
    }
}
