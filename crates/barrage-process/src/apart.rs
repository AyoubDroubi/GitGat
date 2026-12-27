//! Programs of the person's own, started from Barrage Gate and then left alone:
//! the file manager and a terminal. Unlike [`crate::run`] nothing is captured,
//! nothing is waited for, and closing Barrage Gate does not close them.
//!
//! No shell is involved, and each program is started by its full path: a file
//! of the same name in a repository is never run.

use std::{io, path::Path};

/// Opens `file` with the program the person chose for its kind. The caller
/// decides whether that is safe: a program would be run.
pub fn open_file(file: &Path) -> io::Result<()> {
    system::explorer("", file)
}

/// Shows `path` in the file manager, selected in its folder.
pub fn show_in_folder(path: &Path) -> io::Result<()> {
    system::explorer("/select,", path)
}

/// Opens `folder` in the file manager.
pub fn open_folder(folder: &Path) -> io::Result<()> {
    system::explorer("", folder)
}

/// Opens a terminal in `folder`: Windows Terminal, or else PowerShell.
pub fn open_terminal(folder: &Path) -> io::Result<()> {
    system::terminal(folder)
}

#[cfg(windows)]
mod system {
    use std::{
        env,
        ffi::OsString,
        io,
        os::windows::process::CommandExt,
        path::{Path, PathBuf},
        process::Command,
    };

    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    fn folder_from(variable: &str) -> io::Result<PathBuf> {
        env::var_os(variable)
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("{variable} is not set"))
            })
    }

    /// Explorer reads its command line itself: a comma separates, unless the
    /// path is in quotes, and the quotes go behind `/select,`. A Windows path
    /// cannot hold a quote, so it cannot end them early.
    pub(super) fn explorer_argument(option: &str, path: &Path) -> io::Result<OsString> {
        let text = path.as_os_str().to_string_lossy();
        if !path.is_absolute() || text.contains('"') || text.starts_with(r"\\?\") {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Explorer cannot take this path",
            ));
        }
        let mut argument = OsString::from(option);
        argument.push("\"");
        argument.push(path);
        argument.push("\"");
        Ok(argument)
    }

    pub(super) fn explorer(option: &str, path: &Path) -> io::Result<()> {
        let argument = explorer_argument(option, path)?;
        Command::new(folder_from("SystemRoot")?.join("explorer.exe"))
            .raw_arg(argument)
            .spawn()
            .map(drop)
    }

    pub(super) fn terminal(folder: &Path) -> io::Result<()> {
        // `;` separates commands for Windows Terminal, and a folder may hold
        // one: it is told "here" instead of the name.
        let terminal = folder_from("LOCALAPPDATA").and_then(|local| {
            Command::new(local.join(r"Microsoft\WindowsApps\wt.exe"))
                .args(["-d", "."])
                .current_dir(folder)
                .spawn()
        });
        if terminal.is_ok() {
            return Ok(());
        }
        let shell = r"System32\WindowsPowerShell\v1.0\powershell.exe";
        Command::new(folder_from("SystemRoot")?.join(shell))
            .arg("-NoLogo")
            .current_dir(folder)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map(drop)
    }
}

#[cfg(not(windows))]
mod system {
    use std::{io, path::Path};

    fn unsupported() -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only on Windows for now",
        ))
    }

    pub(super) fn explorer(_: &str, _: &Path) -> io::Result<()> {
        unsupported()
    }

    pub(super) fn terminal(_: &Path) -> io::Result<()> {
        unsupported()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::path::Path;

    use super::system::explorer_argument;

    #[test]
    fn a_path_reaches_explorer_as_one_quoted_piece() {
        let argument = |option, path| explorer_argument(option, Path::new(path)).unwrap();
        assert_eq!(argument("", r"E:\Game\a.txt"), r#""E:\Game\a.txt""#);
        assert_eq!(
            argument("/select,", r"E:\My Game\a,/root,b & c.txt"),
            r#"/select,"E:\My Game\a,/root,b & c.txt""#
        );
    }

    #[test]
    fn explorer_gets_no_path_it_would_read_otherwise() {
        for path in ["a.txt", r"..\a.txt", r"\\?\E:\a.txt", "E:\\a\" /root,b"] {
            assert!(explorer_argument("", Path::new(path)).is_err(), "{path}");
        }
    }
}
