//! One version of a picture, from the folder, git or Git LFS.

use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

use barrage_core::RepoPath;
use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{GitCli, GitError, GitErrorKind, cli::size_in_pointer, lfs::is_not_on_the_server};

/// A larger one is not shown.
const LARGEST: u64 = 20 * 1024 * 1024;

/// Which version of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PictureAt {
    Folder,
    Index,
    /// The whole id of a commit; `^` after it stands for the commit before.
    Commit(String),
}

impl PictureAt {
    /// `folder`, `index`, or a commit id with or without `^`.
    pub fn parse(text: &str) -> Result<Self, GitError> {
        let id = text.strip_suffix('^').unwrap_or(text);
        match text {
            "folder" => Ok(Self::Folder),
            "index" => Ok(Self::Index),
            "HEAD" => Ok(Self::Commit(text.to_owned())),
            _ if id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Ok(Self::Commit(text.to_owned()))
            }
            _ => Err(GitError::InvalidInput(format!("`{text}` is no version"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// This version has no such file.
    None,
    Here {
        /// Such as `image/png`.
        kind: &'static str,
        bytes: Vec<u8>,
    },
    /// Git LFS has not downloaded it to this computer.
    NotHere(u64),
    TooLarge(u64),
    /// Not a picture that the window can draw, whatever its name says.
    Other(u64),
}

/// By its first bytes. SVG is not among them: it is text, and may hold scripts.
fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'B', b'M', ..] => Some("image/bmp"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// The id of the file that a pointer stands for.
pub(crate) fn id_in_pointer(text: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(text).ok()?;
    let id = text.lines().find_map(|l| l.strip_prefix("oid sha256:"))?;
    (id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

fn shown(bytes: Vec<u8>) -> Picture {
    match kind_of(&bytes) {
        Some(kind) => Picture::Here { kind, bytes },
        None => Picture::Other(bytes.len() as u64),
    }
}

/// `None` if there is no such file. One that is there and cannot be read is an
/// error: nobody may be told that it was deleted.
async fn read(file: &Path) -> std::io::Result<Option<Picture>> {
    let meta = match tokio::fs::symlink_metadata(file).await {
        Ok(meta) => meta,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > LARGEST {
        return Ok(Some(Picture::TooLarge(meta.len())));
    }
    Ok(Some(shown(tokio::fs::read(file).await?)))
}

fn not_read(file: impl std::fmt::Display, e: &std::io::Error) -> GitError {
    GitError::InvalidInput(format!("`{file}` cannot be read: {e}"))
}

impl GitCli {
    /// Reads `path` as it is `at` that place. Downloads nothing.
    pub async fn picture(
        &self,
        path: &RepoPath,
        at: &PictureAt,
        cancel: &CancellationToken,
    ) -> Result<Picture, GitError> {
        if *at == PictureAt::Folder {
            let file = self.root().join(path.as_str());
            let picture = read(&file).await.map_err(|e| not_read(path, &e))?;
            if let Some(Picture::Other(size)) = picture
                && size < 1024
            {
                let text = tokio::fs::read(&file).await;
                return self
                    .behind(text.map_err(|e| not_read(path, &e))?, cancel)
                    .await;
            }
            return Ok(picture.unwrap_or(Picture::None));
        }
        let Some(object) = self.object_at(path, at, cancel).await? else {
            return Ok(Picture::None);
        };
        // The name leads to it, so it has to be there.
        let size = self.object_size(&object, cancel).await?.ok_or_else(|| {
            GitError::InvalidInput(format!("git cannot read `{path}` ({object})"))
        })?;
        if size > LARGEST {
            return Ok(Picture::TooLarge(size));
        }
        let blob = self.command().args(["cat-file", "blob", &object]);
        let out = self.run_ok(blob, "git cat-file", cancel).await?;
        if out.truncated {
            return Ok(Picture::TooLarge(size));
        }
        self.behind(out.stdout, cancel).await
    }

    /// The id of a version in git; `None` if it has no such file.
    async fn object_at(
        &self,
        path: &RepoPath,
        at: &PictureAt,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        if let PictureAt::Commit(name) = at {
            return self.object_in(name, path, cancel).await;
        }
        // In a conflict the index has no version of its own, but ours.
        for name in [format!(":{path}"), format!(":2:{path}")] {
            if let Some(id) = self.id_of(&name, cancel).await? {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// What `name` stands for; `None` if there is no such thing. That git can
    /// read it is not said.
    async fn id_of(
        &self,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let spec = self
            .command()
            .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(name);
        let out = run(spec, cancel).await?;
        // It says no with a 1 and without a word.
        if out.code == 1 {
            return Ok(None);
        }
        let out = out.ensure_success("git rev-parse")?;
        let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Ok(Some(id))
    }

    /// The id of `path` in a commit. One that git cannot read, or whose folders it
    /// cannot read, is an error.
    async fn object_in(
        &self,
        name: &str,
        path: &RepoPath,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        let Some(commit) = self.id_of(name, cancel).await? else {
            // Nothing is before the first commit, and no HEAD before there is
            // one. But git gives the same answer for the parent of a lost one.
            if let Some(child) = name.strip_suffix('^')
                && self.commit_of(child, cancel).await?.is_none()
            {
                return Err(GitError::InvalidInput(format!(
                    "git cannot read the commit `{child}`"
                )));
            }
            return Ok(None);
        };
        // Unlike `rev-parse` it fails when the commit or a folder is lost.
        let spec = self
            .command()
            .args(["ls-tree", "-z", "--full-tree", &commit, "--"])
            .arg(path.as_str());
        let out = self.run_ok(spec, "git ls-tree", cancel).await?;
        let text = String::from_utf8_lossy(&out.stdout);
        // `<mode> <type> <id>\t<path>`
        let about = text.split('\0').find_map(|entry| entry.split_once('\t'));
        let mut words = about.map_or("", |(about, _)| about).split(' ').skip(1);
        Ok(match (words.next(), words.next()) {
            (Some("blob"), Some(id)) => Some(id.to_owned()),
            _ => None,
        })
    }

    /// The picture that `bytes` are, or that they are a pointer to.
    async fn behind(
        &self,
        bytes: Vec<u8>,
        cancel: &CancellationToken,
    ) -> Result<Picture, GitError> {
        let (Some(size), Some(id)) = (size_in_pointer(&bytes), id_in_pointer(&bytes)) else {
            return Ok(shown(bytes));
        };
        if size > LARGEST {
            return Ok(Picture::TooLarge(size));
        }
        let file = self.lfs_folder(cancel).await?.join("objects");
        let file = file.join(&id[..2]).join(&id[2..4]).join(id);
        let picture = read(&file).await;
        let picture = picture.map_err(|e| not_read(file.display(), &e))?;
        Ok(picture.unwrap_or(Picture::NotHere(size)))
    }

    /// Where Git LFS keeps what it downloaded.
    pub(crate) async fn lfs_folder(&self, cancel: &CancellationToken) -> Result<PathBuf, GitError> {
        let spec = self
            .command()
            .args(["config", "--type=path", "--get", "lfs.storage"]);
        let out = run(spec, cancel).await?;
        let own = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        let own = if out.code == 0 && !own.is_empty() {
            own
        } else {
            "lfs".to_owned()
        };
        // One that is not a whole path counts from here.
        Ok(self.common_dir().join(own))
    }

    /// Downloads a version that is [`Picture::NotHere`]. Changes no file in the
    /// folder.
    pub async fn fetch_picture(
        &self,
        path: &RepoPath,
        at: &PictureAt,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        let pointer = if *at == PictureAt::Folder {
            let text = tokio::fs::read(self.root().join(path.as_str())).await;
            text.map_err(|e| not_read(path, &e))?
        } else {
            let object = self
                .object_at(path, at, cancel)
                .await?
                .ok_or_else(|| GitError::InvalidInput(format!("this version has no `{path}`")))?;
            let blob = self.command().args(["cat-file", "blob", &object]);
            self.run_ok(blob, "git cat-file", cancel).await?.stdout
        };
        if size_in_pointer(&pointer).is_none_or(|size| size > LARGEST) {
            return Err(GitError::InvalidInput(format!(
                "`{path}` is not waiting for a download"
            )));
        }
        // Also for a commit that is on no branch any more, which `fetch` cannot ask for.
        let spec = self.smudge(pointer.clone(), path.as_str(), cancel).await?;
        let out = run(spec, cancel).await?;
        if is_not_on_the_server(&out.stderr) {
            return Err(GitError::specific(
                GitErrorKind::LfsNotOnServer,
                "this version of the picture is not on the server of Git LFS",
            ));
        }
        out.ensure_success("git lfs fetch")?;
        if let Picture::NotHere(_) = self.behind(pointer, cancel).await? {
            return Err(GitError::specific(
                GitErrorKind::LfsDownload,
                "Git LFS did not bring this version of the picture, only its pointer",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_what_it_holds() {
        assert_eq!(kind_of(b"\x89PNG\r\n\x1a\n...."), Some("image/png"));
        assert_eq!(kind_of(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(kind_of(b"RIFF\0\0\0\0WAVEfmt "), None);
        assert_eq!(kind_of(b"<svg onload='x'>"), None);
    }

    #[test]
    fn a_version_is_a_place_or_a_whole_commit_id() {
        let id = "a".repeat(40);
        assert_eq!(PictureAt::parse("folder").unwrap(), PictureAt::Folder);
        for fine in ["HEAD", &id, &format!("{id}^")] {
            assert!(PictureAt::parse(fine).is_ok(), "{fine}");
        }
        for bad in ["", "main", "--all", "HEAD^", &format!("{id}^^"), "abc123"] {
            assert!(PictureAt::parse(bad).is_err(), "{bad}");
        }
    }
}
