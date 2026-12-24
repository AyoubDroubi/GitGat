//! `barrage skill`: teaches Claude Code to use this command.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    codes::{Code, Failure},
    output::{Reply, reply},
};

/// Names the version it was written for.
fn text() -> String {
    include_str!("skill.md").replace("{version}", env!("CARGO_PKG_VERSION"))
}

/// Where Claude Code looks for the user's own skills.
fn place() -> Result<PathBuf, Failure> {
    let config = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::home_dir()
            .ok_or_else(|| Failure::new(Code::Io, "cannot find your home folder"))?
            .join(".claude"),
    };
    Ok(config.join("skills").join("barrage-gate").join("SKILL.md"))
}

fn write(file: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, text)
}

/// Whether there was one.
fn delete(file: &Path) -> io::Result<bool> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    }
    // Fails if something else is in the folder, and then it stays.
    let _ = file.parent().map(std::fs::remove_dir);
    Ok(true)
}

#[derive(Serialize)]
struct Skill {
    installed: bool,
    file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    removed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

pub fn skill(install: bool, remove: bool) -> Result<Box<dyn Reply>, Failure> {
    let place = place()?;
    let file = place.display().to_string();
    let failed = |verb: &str, e: io::Error| {
        Failure::new(Code::Io, format!("cannot {verb} {}: {e}", place.display()))
    };
    let mut answer = Skill {
        installed: install,
        file,
        removed: None,
        text: None,
    };
    if install {
        write(&place, &text()).map_err(|e| failed("write", e))?;
    } else if remove {
        answer.removed = Some(delete(&place).map_err(|e| failed("remove", e))?);
    } else {
        answer.installed = place.exists();
        answer.text = Some(text());
    }
    Ok(reply(answer, |a| match (&a.text, a.removed) {
        (Some(text), _) => text.clone(),
        (None, None) => format!("Claude Code now knows barrage: {}", a.file),
        (None, Some(true)) => "Removed".to_owned(),
        (None, Some(false)) => "It was not installed".to_owned(),
    }))
}
