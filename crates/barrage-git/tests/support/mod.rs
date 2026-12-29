#![allow(dead_code)]
//! Hermetic temp-repo helper. Ignores the developer's system/global git
//! config (autocrlf, hooks, credential helpers, fsmonitor).

use std::{ffi::OsString, path::Path, process::Command};

use barrage_git::GitCli;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

/// The isolation `git_in_env` uses, applied to a `GitCli`, so a developer's
/// system/global config (`commit.gpgsign`, `core.hooksPath`, credential
/// helpers, fsmonitor) cannot affect the code under test.
pub fn hermetic(cli: GitCli, home: &Path) -> GitCli {
    hermetic_env(home)
        .iter()
        .fold(cli, |cli, (key, value)| cli.with_env(key, value))
}

/// The variables of [`hermetic`].
pub fn hermetic_env(home: &Path) -> Vec<(OsString, OsString)> {
    let home = home.as_os_str().to_owned();
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        (
            "GIT_CONFIG_GLOBAL".into(),
            Path::new(&home).join("gitconfig").into(),
        ),
        ("HOME".into(), home.clone()),
        ("USERPROFILE".into(), home.clone()),
        ("XDG_CONFIG_HOME".into(), home),
    ]
}

/// Opens `path` (no hermetic env is needed for `open`'s version and
/// top-level probes) and returns a hermetic `GitCli`.
pub async fn open_hermetic(path: &Path, home: &Path) -> GitCli {
    let cli = GitCli::open(path, &CancellationToken::new()).await.unwrap();
    hermetic(cli, home)
}

pub struct TestRepo {
    pub remote: TempDir,
    pub work: TempDir,
    home: TempDir,
}

fn git_in(dir: &Path, home: &Path, args: &[&str]) -> String {
    git_in_env(dir, home, args, &[])
}

fn git_in_env(dir: &Path, home: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = Command::new("git")
        .args(args)
        .envs(envs.iter().copied())
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

impl TestRepo {
    pub fn new() -> TestRepo {
        let remote = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let repo = TestRepo { remote, work, home };

        repo.git_at(repo.remote.path(), &["init", "--bare", "-b", "main", "."]);
        let remote_path = repo.remote.path().to_str().unwrap().to_owned();
        repo.git_at(repo.work.path(), &["clone", &remote_path, "."]);
        repo.git(&["checkout", "-B", "main"]);
        repo.git(&["config", "user.name", "Barrage Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.write("README.md", b"# test\n");
        repo.git(&["add", "--", "README.md"]);
        repo.git(&["commit", "-m", "initial"]);
        repo.git(&["push", "-u", "origin", "main"]);
        repo.git(&["remote", "set-head", "origin", "--auto"]);
        repo
    }

    /// The isolated git home (holds the hermetic global `gitconfig`).
    pub fn home(&self) -> &Path {
        self.home.path()
    }

    /// A hermetic `GitCli` on the work tree.
    pub async fn cli(&self) -> GitCli {
        open_hermetic(self.work.path(), self.home.path()).await
    }

    /// A hermetic `GitCli` on `path` (a subdirectory or a second clone).
    pub async fn cli_at(&self, path: &Path) -> GitCli {
        open_hermetic(path, self.home.path()).await
    }

    fn git_at(&self, dir: &Path, args: &[&str]) -> String {
        git_in(dir, self.home.path(), args)
    }

    /// Writes `contents` to `rel` (creating parent directories).
    pub fn write(&self, rel: &str, contents: &[u8]) {
        let path = self.work.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    /// Like `git`, with extra environment variables (e.g. commit dates).
    pub fn git_env(&self, args: &[&str], envs: &[(&str, &str)]) -> String {
        git_in_env(self.work.path(), self.home.path(), args, envs)
    }

    /// An empty commit with the given author and committer unix time.
    pub fn commit_at(&self, message: &str, time: i64) -> String {
        let date = format!("{time} +0000");
        self.git_env(
            &["commit", "--allow-empty", "-m", message],
            &[("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)],
        );
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Runs git in the work tree and returns stdout. Tests only.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_at(self.work.path(), args)
    }
}

/// A second clone of the bare remote of a `TestRepo`, with the same hermetic
/// env. Keep the originating `TestRepo` alive: the clone shares its git home.
pub struct SecondClone {
    pub work: TempDir,
    home: std::path::PathBuf,
}

impl SecondClone {
    pub fn write(&self, rel: &str, contents: &[u8]) {
        let path = self.work.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub fn git(&self, args: &[&str]) -> String {
        git_in(self.work.path(), &self.home, args)
    }
}

impl TestRepo {
    /// Clones the bare remote into a fresh directory (tracking `main`).
    pub fn clone_second(&self) -> SecondClone {
        let work = tempfile::tempdir().unwrap();
        let remote_path = self.remote.path().to_str().unwrap().to_owned();
        let home = self.home.path().to_path_buf();
        git_in(work.path(), &home, &["clone", &remote_path, "."]);
        git_in(
            work.path(),
            &home,
            &["config", "user.name", "Barrage Test B"],
        );
        git_in(
            work.path(),
            &home,
            &["config", "user.email", "b@example.invalid"],
        );
        git_in(work.path(), &home, &["config", "core.autocrlf", "false"]);
        SecondClone { work, home }
    }
}
