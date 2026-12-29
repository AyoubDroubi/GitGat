//! Programs of the person's own, started from Barrage Gate and then left alone:
//! the file manager and a terminal. Unlike [`crate::run`] nothing is captured,
//! nothing is waited for, and closing Barrage Gate does not close them.
//!
//! No shell is involved, and each program is started by its full path: a file
//! of the same name in a repository is never run.

use std::{ffi::OsString, io, path::Path, process::Child};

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

/// Starts `program` with `args` in `folder`. It does not hold the output of
/// this program open: whoever reads that would wait until it is closed.
pub fn start_alone(program: &Path, args: &[OsString], folder: &Path) -> io::Result<()> {
    system::start_alone(program, args, folder)
}

/// As [`start_alone`], for a program with a window: it may be waited for, and
/// goes on when this one ends. Only where nobody reads the output of this
/// program, which the other one may hold open.
pub fn start_and_follow(program: &Path, args: &[OsString], folder: &Path) -> io::Result<Child> {
    system::start_and_follow(program, args, folder)
}

#[cfg(windows)]
mod system {
    use std::{
        env,
        ffi::OsString,
        io,
        os::windows::process::CommandExt,
        path::{Path, PathBuf},
        process::{Child, Command, Stdio},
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

    /// One command line. No path can hold a quote, and a backslash at the end
    /// would take the closing one away.
    pub(super) fn one_line(args: &[OsString]) -> io::Result<OsString> {
        let mut line = OsString::new();
        for arg in args {
            let text = arg.to_string_lossy();
            if text.contains('"') || text.ends_with('\\') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("a program cannot be given `{text}`"),
                ));
            }
            if !line.is_empty() {
                line.push(" ");
            }
            line.push("\"");
            line.push(arg);
            line.push("\"");
        }
        Ok(line)
    }

    /// A program that is started directly inherits every handle, also the
    /// output of this one, and Rust has no stable way to leave that out.
    /// `Start-Process` asks the system instead, which passes none on. The names
    /// travel as variables, so nothing in them is ever read as a command.
    const START: &str = "try { Start-Process -FilePath $env:BARRAGE_PROGRAM -ArgumentList $env:BARRAGE_ARGUMENTS -WorkingDirectory ([Management.Automation.WildcardPattern]::Escape($env:BARRAGE_FOLDER)) -ErrorAction Stop } catch { [Console]::Out.Write($_.Exception.Message); exit 1 }";

    pub(super) fn start_alone(program: &Path, args: &[OsString], folder: &Path) -> io::Result<()> {
        let shell = r"System32\WindowsPowerShell\v1.0\powershell.exe";
        let mut command = Command::new(folder_from("SystemRoot")?.join(shell));
        command
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                START,
            ])
            .env("BARRAGE_PROGRAM", program)
            .env("BARRAGE_ARGUMENTS", one_line(args)?)
            .env("BARRAGE_FOLDER", folder)
            .stdin(Stdio::null())
            .creation_flags(crate::CREATE_NO_WINDOW);
        scrub(&mut command);
        let out = command.output()?;
        if out.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        Err(io::Error::other(why))
    }

    /// What git was told is not for other programs.
    fn scrub(command: &mut Command) {
        for (key, _) in env::vars_os() {
            if crate::is_scrubbed(&key) {
                command.env_remove(&key);
            }
        }
    }

    pub(super) fn start_and_follow(
        program: &Path,
        args: &[OsString],
        folder: &Path,
    ) -> io::Result<Child> {
        let mut command = Command::new(program);
        command
            .raw_arg(one_line(args)?)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        scrub(&mut command);
        command.spawn()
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
    use std::{ffi::OsString, io, path::Path, process::Child};

    fn unsupported<T>() -> io::Result<T> {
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

    pub(super) fn start_alone(_: &Path, _: &[OsString], _: &Path) -> io::Result<()> {
        unsupported()
    }

    pub(super) fn start_and_follow(_: &Path, _: &[OsString], _: &Path) -> io::Result<Child> {
        unsupported()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::path::Path;

    use super::system::{explorer_argument, one_line};

    #[test]
    fn arguments_stay_apart_whatever_is_in_them() {
        let line = |args: &[&str]| one_line(&args.iter().map(Into::into).collect::<Vec<_>>());
        assert_eq!(
            line(&[r"E:\My Game\A.uproject", "-diff"]).unwrap(),
            r#""E:\My Game\A.uproject" "-diff""#
        );
        assert!(line(&["a\" b"]).is_err() && line(&[r"E:\"]).is_err());
    }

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
