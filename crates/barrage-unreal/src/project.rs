//! The `.uproject` above an asset, and the engine that it asks for.

use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::CompareError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub file: PathBuf,
    pub engine: EngineChoice,
}

/// `EngineAssociation` of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineChoice {
    /// Such as `5.7`.
    Version(String),
    /// The id of a build that is registered on the computer.
    Build(String),
    /// Counted from the folder of the project.
    Folder(PathBuf),
    /// The project lies inside its engine.
    InParents,
}

impl EngineChoice {
    fn parse(text: &str) -> Self {
        let text = text.trim();
        let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let is_build = text.len() == 38
            && text.starts_with('{')
            && text.ends_with('}')
            && text[1..37]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'-');
        if text.is_empty() {
            Self::InParents
        } else if text
            .split_once('.')
            .is_some_and(|(major, minor)| is_number(major) && is_number(minor))
        {
            Self::Version(text.to_owned())
        } else if is_build {
            Self::Build(text.to_owned())
        } else {
            Self::Folder(PathBuf::from(text))
        }
    }
}

/// Text as Unreal and its launcher write it: UTF-8, or UTF-16 with a mark.
pub(crate) fn read_text(file: &Path) -> io::Result<String> {
    let bytes = fs::read(file)?;
    let wide = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks().0.iter().map(|pair| unit(*pair)).collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(b"\xff\xfe") {
        return Ok(wide(rest, u16::from_le_bytes));
    }
    if let Some(rest) = bytes.strip_prefix(b"\xfe\xff") {
        return Ok(wide(rest, u16::from_be_bytes));
    }
    let rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(rest).into_owned())
}

/// `None` if there is no such file, or no JSON in it.
pub(crate) fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&read_text(file).ok()?).ok()
}

fn lower(name: Option<&OsStr>) -> String {
    name.unwrap_or_default().to_string_lossy().to_lowercase()
}

/// The project in `folder`: the one with the name of the folder, or else the
/// first by name.
fn project_in(folder: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| lower(path.extension()) == "uproject" && path.is_file())
        .collect();
    found.sort_by_key(|path| lower(path.file_name()));
    let name = lower(folder.file_name());
    let named = found.iter().position(|p| lower(p.file_stem()) == name);
    (!found.is_empty()).then(|| found.swap_remove(named.unwrap_or(0)))
}

/// Looks upwards from the asset `file`, also above the repository: that can be
/// only a plugin inside a project. The nearest project decides, also when it
/// cannot be read. `file` and its folder need not exist any more.
pub fn find_project(file: &Path) -> Result<Project, CompareError> {
    let found = file.ancestors().skip(1).find_map(project_in);
    let found = found.ok_or(CompareError::NoProject)?;
    let about = read_json(&found);
    let about = about
        .as_ref()
        .and_then(Value::as_object)
        .ok_or(CompareError::NoProject)?;
    let engine = about.get("EngineAssociation").and_then(Value::as_str);
    Ok(Project {
        engine: EngineChoice::parse(engine.unwrap_or_default()),
        file: found,
    })
}
