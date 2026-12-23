#![allow(dead_code)]
//! Hermetic temp-repo helper. Ignores the developer's system/global git
//! config (autocrlf, hooks, credential helpers, fsmonitor).

use std::{path::Path, process::Command};

use tempfile::TempDir;

pub struct TestRepo {
    pub remote: TempDir,
    pub work: TempDir,
    home: TempDir,
}

fn git_in(dir: &Path, home: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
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
        repo.git(&["config", "user.name", "GitGat Test"]);
        repo.git(&["config", "user.email", "test@example.invalid"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.write("README.md", b"# test\n");
        repo.git(&["add", "--", "README.md"]);
        repo.git(&["commit", "-m", "initial"]);
        repo.git(&["push", "-u", "origin", "main"]);
        repo.git(&["remote", "set-head", "origin", "--auto"]);
        repo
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

    /// Runs git in the work tree and returns stdout. Tests only.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_at(self.work.path(), args)
    }
}
