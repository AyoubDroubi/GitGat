//! Normalised repository paths.
//!
//! `RepoPath` is the path type used as a lock key (case-insensitive) and for
//! display (original case kept). Equality, hashing and ordering use `key`.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

/// Why a raw string is not a valid repository-relative path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("path is empty")]
    Empty,
    #[error("path must be relative to the repository root")]
    Absolute,
    #[error("path must not contain `..` segments")]
    ParentTraversal,
    #[error("path must not contain NUL bytes")]
    Nul,
}

/// A normalised, repository-relative path: `/`-separated, no `.`/empty
/// segments. Compared case-insensitively; original case is kept for display.
#[derive(Clone, Debug)]
pub struct RepoPath {
    display: String,
    key: String,
}

impl RepoPath {
    pub fn parse(raw: &str) -> Result<Self, PathError> {
        if raw.contains('\0') {
            return Err(PathError::Nul);
        }
        let unified = raw.replace('\\', "/");
        let bytes = unified.as_bytes();
        let has_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        if unified.starts_with('/') || has_drive {
            return Err(PathError::Absolute);
        }
        let mut segments = Vec::new();
        for seg in unified.split('/') {
            match seg {
                "" | "." => {}
                ".." => return Err(PathError::ParentTraversal),
                s => segments.push(s),
            }
        }
        if segments.is_empty() {
            return Err(PathError::Empty);
        }
        let display = segments.join("/");
        let key = display.to_lowercase();
        Ok(Self { display, key })
    }

    /// Display form: `/`-separated, original case.
    pub fn as_str(&self) -> &str {
        &self.display
    }

    /// Lock-key form: the display form lower-cased with Unicode
    /// `str::to_lowercase`. This is not full case folding (e.g. `ß` is not
    /// folded to `ss`) and applies no NFC/NFD normalisation.
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl PartialEq for RepoPath {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for RepoPath {}

impl Hash for RepoPath {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl PartialOrd for RepoPath {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RepoPath {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key.cmp(&other.key)
    }
}

impl fmt::Display for RepoPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

/// Serialises as the display string (`/`-separated, original case).
impl serde::Serialize for RepoPath {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.display)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disp(raw: &str) -> String {
        RepoPath::parse(raw).unwrap().as_str().to_owned()
    }

    #[test]
    fn backslashes_become_slashes() {
        assert_eq!(disp("Content\\Maps\\L1.umap"), "Content/Maps/L1.umap");
    }

    #[test]
    fn dot_prefix_and_empty_segments_are_dropped() {
        assert_eq!(disp("./a//b"), "a/b");
        assert_eq!(disp("a/./b/"), "a/b");
    }

    #[test]
    fn equality_is_case_insensitive_and_case_is_kept() {
        let a = RepoPath::parse("Content/Hero.uasset").unwrap();
        let b = RepoPath::parse("content/hero.UASSET").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.key(), "content/hero.uasset");
        assert_eq!(b.key(), "content/hero.uasset");
        assert_eq!(a.as_str(), "Content/Hero.uasset");
        assert_eq!(b.as_str(), "content/hero.UASSET");
    }

    #[test]
    fn equal_paths_hash_equal() {
        use std::collections::HashSet;
        let mut set = HashSet::new();
        set.insert(RepoPath::parse("Content/Hero.uasset").unwrap());
        assert!(set.contains(&RepoPath::parse("content/HERO.uasset").unwrap()));
    }

    #[test]
    fn arabic_and_spaces_round_trip() {
        let raw = "Content/مستوى 1/Hero.uasset";
        assert_eq!(disp(raw), raw);
        assert_eq!(RepoPath::parse(raw).unwrap().to_string(), raw);
    }

    #[test]
    fn leading_dash_and_quotes_are_preserved() {
        let raw = "Content/مستوى 1/-Hero \"v2\".uasset";
        assert_eq!(disp(raw), raw);
    }

    #[test]
    fn rejects_invalid_paths() {
        assert_eq!(RepoPath::parse(""), Err(PathError::Empty));
        assert_eq!(RepoPath::parse("./"), Err(PathError::Empty));
        assert_eq!(RepoPath::parse("/etc/x"), Err(PathError::Absolute));
        assert_eq!(RepoPath::parse("C:/x"), Err(PathError::Absolute));
        assert_eq!(RepoPath::parse("C:\\x"), Err(PathError::Absolute));
        assert_eq!(
            RepoPath::parse("\\\\server\\share"),
            Err(PathError::Absolute)
        );
        assert_eq!(RepoPath::parse("a/../b"), Err(PathError::ParentTraversal));
        assert_eq!(RepoPath::parse("a\0b"), Err(PathError::Nul));
    }

    #[test]
    fn double_dot_inside_a_segment_is_allowed() {
        let p = RepoPath::parse("a..b").unwrap();
        assert_eq!(p.as_str(), "a..b");
    }

    #[test]
    fn drive_relative_paths_are_absolute() {
        assert_eq!(RepoPath::parse("C:foo"), Err(PathError::Absolute));
        assert_eq!(RepoPath::parse("C:"), Err(PathError::Absolute));
    }

    #[test]
    fn bare_parent_segments_are_rejected() {
        assert_eq!(RepoPath::parse(".."), Err(PathError::ParentTraversal));
        assert_eq!(RepoPath::parse("a/.."), Err(PathError::ParentTraversal));
    }
}
