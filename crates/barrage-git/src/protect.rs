//! Which types of files should be kept in Git LFS and be lockable, and are not.

use std::collections::BTreeMap;

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError};

/// Nobody can join two versions of these line by line. Text formats, such as
/// `.ini` or `.obj`, are left out on purpose.
const TYPES: [&str; 32] = [
    "uasset", "umap", "ubulk", "uexp", "fbx", "blend", "max", "mb", "ztl", "abc", "psd", "psb",
    "png", "tga", "jpg", "jpeg", "tif", "tiff", "exr", "hdr", "bmp", "dds", "wav", "mp3", "ogg",
    "flac", "mp4", "mov", "bk2", "ttf", "otf", "zip",
];

/// Files of one type that no rule sends to LFS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unprotected {
    /// With its dot, such as `.uasset`.
    pub ending: String,
    pub files: usize,
    pub bytes: u64,
    /// So many of `files` are in Git already, as they are.
    pub in_git: usize,
}

/// The lines that protect files with these endings. `None` for one that is not
/// among the types that Gate knows.
pub fn protection_rules(endings: &[String]) -> Option<Vec<String>> {
    let known = |ending: &&str| TYPES.contains(ending);
    endings
        .iter()
        .map(|ending| {
            let ending = ending.strip_prefix('.').filter(known)?;
            Some(format!(
                "*.{ending} filter=lfs diff=lfs merge=lfs -text lockable"
            ))
        })
        .collect()
}

fn type_of(path: &str) -> Option<&'static str> {
    let (_, ending) = path.rsplit('/').next()?.rsplit_once('.')?;
    TYPES.into_iter().find(|t| t.eq_ignore_ascii_case(ending))
}

impl GitCli {
    /// The types in this repository that no rule protects, the largest first.
    /// Ignored files do not count. The rules are those in the folder now, also
    /// when they are not committed yet. Read-only.
    pub async fn unprotected(
        &self,
        cancel: &CancellationToken,
    ) -> Result<Vec<Unprotected>, GitError> {
        let mut files: BTreeMap<String, bool> = BTreeMap::new();
        for (which, in_git) in [("--others", false), ("--cached", true)] {
            let spec = self
                .command()
                .args(["--no-optional-locks", "ls-files", "-z", which])
                .arg("--exclude-standard")
                .timeout(self.read_limit);
            let out = self.run_ok(spec, "git ls-files", cancel).await?;
            for path in crate::tree::names_in(&out, "ls-files")? {
                if type_of(&path).is_some() {
                    files.insert(path, in_git);
                }
            }
        }
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let mut stdin = Vec::new();
        for path in files.keys() {
            stdin.extend_from_slice(path.as_bytes());
            stdin.push(0);
        }
        let spec = self
            .command()
            .args(["check-attr", "-z", "--stdin", "filter"])
            .stdin(stdin)
            .timeout(self.read_limit);
        let out = self.run_ok(spec, "git check-attr", cancel).await?;
        let text = String::from_utf8_lossy(&out.stdout);
        let fields: Vec<&str> = text.split_terminator('\0').collect();
        if fields.len() != files.len() * 3 {
            return Err(GitError::Parse(format!(
                "check-attr returned {} field(s) for {} path(s)",
                fields.len(),
                files.len()
            )));
        }
        let open: Vec<(String, bool)> = files
            .into_iter()
            .zip(fields.chunks(3))
            .filter(|(_, answer)| answer[2] != "lfs")
            .map(|(file, _)| file)
            .collect();
        let root = self.root().to_owned();
        tokio::task::spawn_blocking(move || {
            let mut types: BTreeMap<&str, Unprotected> = BTreeMap::new();
            for (path, in_git) in open {
                let Some(ending) = type_of(&path) else {
                    continue;
                };
                let one = types.entry(ending).or_insert_with(|| Unprotected {
                    ending: format!(".{ending}"),
                    files: 0,
                    bytes: 0,
                    in_git: 0,
                });
                one.files += 1;
                one.in_git += usize::from(in_git);
                // One that was deleted here has no size.
                one.bytes += std::fs::metadata(root.join(&path)).map_or(0, |m| m.len());
            }
            let mut all: Vec<Unprotected> = types.into_values().collect();
            all.sort_by_key(|t| std::cmp::Reverse(t.bytes));
            all
        })
        .await
        .map_err(|e| GitError::Parse(format!("the sizes could not be read: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_types_get_a_rule() {
        let rules = |endings: &[&str]| {
            let endings: Vec<String> = endings.iter().map(|e| (*e).to_owned()).collect();
            protection_rules(&endings)
        };
        assert_eq!(
            rules(&[".umap"]).unwrap(),
            ["*.umap filter=lfs diff=lfs merge=lfs -text lockable"]
        );
        for bad in [".ini", "umap", ".umap x\n*", "."] {
            assert_eq!(rules(&[".umap", bad]), None, "{bad}");
        }
        assert_eq!(type_of("Content/A.UASSET"), Some("uasset"));
        assert_eq!(type_of("Content.umap/readme"), None);
    }
}
