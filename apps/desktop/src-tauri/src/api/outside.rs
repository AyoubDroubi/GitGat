//! From Barrage Gate to other programs: opening a file, showing it in Explorer,
//! and a terminal in the repository.
//!
//! What a repository holds is not trusted. A path is used only after its links
//! were resolved and it is still inside the repository, and only kinds of files
//! that are text or a picture are opened: Barrage Gate never runs a program.

use std::{
    io,
    path::{Path, PathBuf},
};

use barrage_core::RepoPath;
use barrage_process::apart;

use crate::{api::repo::join_error, error::ApiError, state::AppState};

/// Kinds that Windows shows in an editor or a viewer. Everything that is not
/// here stays closed, so a kind nobody thought of cannot run.
const OPENED: [&str; 58] = [
    "bmp",
    "c",
    "cc",
    "cfg",
    "conf",
    "cpp",
    "cs",
    "css",
    "csv",
    "cxx",
    "dds",
    "diff",
    "exr",
    "gif",
    "glsl",
    "go",
    "h",
    "hdr",
    "hlsl",
    "hpp",
    "hxx",
    "ico",
    "ini",
    "inl",
    "java",
    "jpeg",
    "jpg",
    "json",
    "jsonc",
    "jsonl",
    "kt",
    "less",
    "log",
    "lua",
    "markdown",
    "md",
    "patch",
    "png",
    "properties",
    "proto",
    "psd",
    "rs",
    "scss",
    "sql",
    "svelte",
    "swift",
    "tga",
    "tif",
    "tiff",
    "toml",
    "tsv",
    "txt",
    "usf",
    "ush",
    "vue",
    "webp",
    "yaml",
    "yml",
];

/// Text files whose whole name says what they are.
const OPENED_NAMES: [&str; 5] = [
    ".editorconfig",
    ".gitattributes",
    ".gitignore",
    "codeowners",
    "license",
];

fn gone() -> ApiError {
    ApiError::new("file_gone", "The file isn't there any more.")
}

fn outside() -> ApiError {
    ApiError::new(
        "outside_repository",
        "This path leads out of the repository, so Gate doesn't follow it.",
    )
}

fn failed(what: &str, error: &io::Error) -> ApiError {
    ApiError::new(
        "not_started",
        format!("{what} could not be started: {error}"),
    )
}

/// `path` with its links resolved, if that is still inside `root` and is not
/// part of Git's own folder.
fn resolved(root: &Path, path: &Path) -> Result<PathBuf, ApiError> {
    let real = |path: &Path| {
        dunce::canonicalize(path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => gone(),
            _ => ApiError::new("unreadable", format!("The file can't be read: {e}")),
        })
    };
    let root = real(root)?;
    let path = real(path)?;
    let Ok(inner) = path.strip_prefix(&root) else {
        return Err(outside());
    };
    let is_git = |part: &std::ffi::OsStr| part.eq_ignore_ascii_case(".git");
    if inner.iter().next().is_some_and(is_git) {
        return Err(outside());
    }
    Ok(path)
}

/// Whether Barrage Gate opens a file of this name. `programs` is `PATHEXT`: a
/// kind the person made runnable is a program here too.
fn is_opened(name: &str, programs: &str) -> bool {
    // `a.exe:b.txt` names a stream of a program, and Windows drops dots and
    // spaces at the end.
    if name.contains(':') || name.ends_with(['.', ' ']) {
        return false;
    }
    if OPENED_NAMES.iter().any(|n| n.eq_ignore_ascii_case(name)) {
        return true;
    }
    let Some((_, kind)) = name.rsplit_once('.') else {
        return false;
    };
    let runs = programs
        .split(';')
        .any(|p| p.trim().trim_start_matches('.').eq_ignore_ascii_case(kind));
    !runs && OPENED.iter().any(|k| k.eq_ignore_ascii_case(kind))
}

/// The file to open, or why it stays closed.
pub fn file_to_open(root: &Path, path: &str, programs: &str) -> Result<PathBuf, ApiError> {
    let file = resolved(root, &root.join(RepoPath::parse(path)?.as_str()))?;
    // The name of what a link leads to, not of the link.
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    if !file.is_file() || !is_opened(&name, programs) {
        return Err(ApiError::new(
            "not_opened",
            "Gate opens only text files and pictures. It doesn't run programs.",
        ));
    }
    Ok(file)
}

/// What Explorer shows for a path.
#[derive(Debug, PartialEq, Eq)]
pub enum Shown {
    /// Selected in its folder.
    Selected(PathBuf),
    /// It is gone: the nearest folder that is still there.
    Folder(PathBuf),
}

pub fn place_to_show(root: &Path, path: &str) -> Result<Shown, ApiError> {
    let wanted = root.join(RepoPath::parse(path)?.as_str());
    // The entry itself is shown, also when it is a link: only its folder has
    // to be inside.
    if wanted.symlink_metadata().is_ok()
        && let (Some(folder), Some(name)) = (wanted.parent(), wanted.file_name())
    {
        return Ok(Shown::Selected(resolved(root, folder)?.join(name)));
    }
    for folder in wanted.ancestors().skip(1) {
        match resolved(root, folder) {
            Ok(folder) => return Ok(Shown::Folder(folder)),
            Err(e) if e.kind == "file_gone" && folder != root => {}
            Err(e) => return Err(e),
        }
    }
    Err(gone())
}

/// Opens a file of the repository in the person's own program for it.
pub async fn open_file(state: &AppState, repo: u64, path: String) -> Result<(), ApiError> {
    let root = state.repo(repo).await?.root;
    tokio::task::spawn_blocking(move || {
        let programs = std::env::var("PATHEXT").unwrap_or_default();
        let file = file_to_open(&root, &path, &programs)?;
        apart::open_file(&file).map_err(|e| failed("The program", &e))
    })
    .await
    .map_err(join_error)?
}

/// Shows a path of the repository in Explorer, or the repository itself.
pub async fn show_in_explorer(
    state: &AppState,
    repo: u64,
    path: Option<String>,
) -> Result<(), ApiError> {
    let root = state.repo(repo).await?.root;
    tokio::task::spawn_blocking(move || {
        let shown = match path {
            Some(path) => place_to_show(&root, &path)?,
            None => Shown::Folder(resolved(&root, &root)?),
        };
        match shown {
            Shown::Selected(path) => apart::show_in_folder(&path),
            Shown::Folder(folder) => apart::open_folder(&folder),
        }
        .map_err(|e| failed("Explorer", &e))
    })
    .await
    .map_err(join_error)?
}

/// Opens a terminal in the repository.
pub async fn open_terminal(state: &AppState, repo: u64) -> Result<(), ApiError> {
    let root = state.repo(repo).await?.root;
    tokio::task::spawn_blocking(move || {
        apart::open_terminal(&resolved(&root, &root)?).map_err(|e| failed("The terminal", &e))
    })
    .await
    .map_err(join_error)?
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const PROGRAMS: &str = ".COM;.EXE;.BAT;.CMD;.PY";

    fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "Docs/read me, please.TXT",
            "Setup.exe",
            "run.py",
            "Hero.uasset",
            ".git/config.txt",
        ] {
            let file = dir.path().join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
        dir
    }

    fn kind<T: std::fmt::Debug>(result: Result<T, ApiError>) -> String {
        result.unwrap_err().kind
    }

    #[test]
    fn the_kinds_are_listed_once_and_none_of_them_runs() {
        assert!(OPENED.is_sorted_by(|a, b| a < b));
        let runs = "exe com bat cmd ps1 psm1 vbs vbe js jse wsf wsh hta msi msix scr pif cpl lnk url \
                    reg py jar inf chm msc html htm svg appref-ms application sln uproject";
        for kind in runs.split_whitespace() {
            assert!(!is_opened(&format!("a.{kind}"), ""), "{kind}");
        }
    }

    /// The window leaves Open out of the menu of any other kind.
    #[test]
    fn the_window_offers_the_same_kinds() {
        let ui = include_str!("../../../ui/src/lib/outside.ts");
        let list = ui.split('`').nth(3).unwrap();
        assert_eq!(list.split_whitespace().collect::<Vec<_>>(), OPENED);
        let names = ui.split('`').nth(5).unwrap();
        assert_eq!(names.split_whitespace().collect::<Vec<_>>(), OPENED_NAMES);
    }

    #[test]
    fn a_program_does_not_pass_as_a_text_file() {
        assert!(is_opened("notes.txt", PROGRAMS));
        assert!(is_opened("Shot.PNG", PROGRAMS));
        assert!(is_opened(".gitignore", PROGRAMS));
        assert!(is_opened("License", PROGRAMS));
        for name in [
            "a.txt.exe",
            "a.exe:b.txt",
            "a.txt.",
            "a.txt ",
            "a.exe .",
            "txt",
            "Makefile",
            "LICENSE.exe",
            "LICENSE:run",
            "a.gitignore",
            "",
        ] {
            assert!(!is_opened(name, PROGRAMS), "{name}");
        }
        // Made runnable on this computer.
        assert!(!is_opened("a.lua", ".EXE; .Lua"));
    }

    #[test]
    fn only_files_inside_the_repository_are_opened() {
        let dir = repository();
        let open = |path: &str| file_to_open(dir.path(), path, PROGRAMS);
        let file = open("Docs/read me, please.TXT").unwrap();
        assert!(file.ends_with(Path::new("Docs").join("read me, please.TXT")));
        assert!(!file.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(kind(open("Setup.exe")), "not_opened");
        assert_eq!(kind(open("run.py")), "not_opened");
        assert_eq!(kind(open("Docs")), "not_opened");
        assert_eq!(kind(open("Docs/gone.txt")), "file_gone");
        assert_eq!(kind(open("../a.txt")), "invalid_input");
        assert_eq!(kind(open("C:/a.txt")), "invalid_input");
        assert_eq!(kind(open(".git/config.txt")), "outside_repository");
    }

    #[test]
    fn a_missing_file_shows_the_nearest_folder() {
        let dir = repository();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let show = |path: &str| place_to_show(dir.path(), path);
        assert_eq!(
            show("Setup.exe"),
            Ok(Shown::Selected(root.join("Setup.exe")))
        );
        assert_eq!(
            show("Docs/gone/a.txt"),
            Ok(Shown::Folder(root.join("Docs")))
        );
        assert_eq!(show("gone/deep/a.txt"), Ok(Shown::Folder(root.clone())));
        assert_eq!(kind(show("../a.txt")), "invalid_input");
        assert_eq!(kind(show(".git/config.txt")), "outside_repository");
    }

    /// A junction needs no rights on Windows, a link there does.
    #[test]
    fn a_link_out_of_the_repository_is_not_followed() {
        let dir = repository();
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("secret.txt"), b"x").unwrap();
        let link = dir.path().join("Linked");
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(other.path())
            .output()
            .unwrap()
            .status
            .success();
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(other.path(), &link).is_ok();
        assert!(made);
        let open = file_to_open(dir.path(), "Linked/secret.txt", PROGRAMS);
        assert_eq!(kind(open), "outside_repository");
        let show = |path: &str| place_to_show(dir.path(), path);
        assert_eq!(kind(show("Linked/secret.txt")), "outside_repository");
        assert_eq!(kind(show("Linked/gone.txt")), "outside_repository");
        let root = dunce::canonicalize(dir.path()).unwrap();
        assert_eq!(show("Linked"), Ok(Shown::Selected(root.join("Linked"))));
    }
}
