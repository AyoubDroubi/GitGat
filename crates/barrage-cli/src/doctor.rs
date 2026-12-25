//! `barrage doctor`: is everything here that Barrage needs?

use std::path::Path;

use barrage_core::parse_remote;
use barrage_git::GitCli;
use barrage_process::{CommandSpec, redact, run};
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::{
    codes::Failure,
    commands::open_folder,
    output::{Reply, clean, reply},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum State {
    Ok,
    /// Works, but not as well as it could.
    Warning,
    Failed,
    /// Could not be looked at, because an earlier check failed or because
    /// there is nothing to check yet.
    Skipped,
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    state: State,
    message: String,
    hint: Option<&'static str>,
}

#[derive(Serialize)]
struct Report {
    /// No check failed.
    healthy: bool,
    checks: Vec<Check>,
}

fn check(name: &'static str, state: State, message: impl Into<String>) -> Check {
    Check {
        name,
        state,
        message: redact(&message.into()),
        hint: None,
    }
}

fn failed(name: &'static str, e: impl Into<Failure>) -> Check {
    let failure = e.into();
    Check {
        hint: Some(failure.code.hint()),
        ..check(name, State::Failed, failure.message)
    }
}

fn guard() -> Check {
    if barrage_process::has_guard(crate::GUARD) {
        return check("guard", State::Ok, "git ends when barrage is killed");
    }
    Check {
        hint: Some("Keep `barrage.exe` and `barrage-guard.exe` in the same folder."),
        ..check(
            "guard",
            State::Warning,
            "`barrage-guard.exe` is missing: programs that git leaves running, such as gpg-agent, end with each barrage command",
        )
    }
}

/// Never fails itself: what is wrong is the answer.
pub async fn doctor(dir: &Path, cancel: &CancellationToken) -> Box<dyn Reply> {
    let mut checks = vec![
        tool("git", &["--version"], "Install Git 2.45 or newer.", cancel).await,
        lfs(dir, cancel).await,
    ];
    match open_folder(dir, cancel).await {
        Ok(git) => {
            checks.push(check(
                "repository",
                State::Ok,
                git.root().display().to_string(),
            ));
            checks.push(remote(&git, cancel).await);
            checks.push(rules(&git, cancel).await);
        }
        Err(e) => {
            checks.push(failed("repository", e));
            for name in ["remote", "rules"] {
                checks.push(check(name, State::Skipped, "no repository to look at"));
            }
        }
    }
    checks.push(guard());
    checks.push(check(
        "keeper",
        State::Skipped,
        "this version cannot be linked to Barrage Keeper yet, so locks are not checked",
    ));
    reply(
        Report {
            healthy: checks.iter().all(|c| c.state != State::Failed),
            checks,
        },
        |r| {
            let mut out = Vec::new();
            for c in &r.checks {
                let state = match c.state {
                    State::Ok => "ok",
                    State::Warning => "warning",
                    State::Failed => "FAILED",
                    State::Skipped => "skipped",
                };
                out.push(format!("{:<8} {}: {}", state, c.name, clean(&c.message)));
                if let Some(hint) = c.hint {
                    out.push(format!("         {hint}"));
                }
            }
            out.join("\n")
        },
    )
}

/// Git LFS works only through its filter in the git config. Without it git
/// stores the files themselves, and says nothing.
async fn lfs(dir: &Path, cancel: &CancellationToken) -> Check {
    const NAME: &str = "git-lfs";
    const HINT: &str = "Install Git LFS and run `git lfs install` once.";
    let installed = tool(NAME, &["lfs", "version"], HINT, cancel).await;
    if installed.state != State::Ok {
        return installed;
    }
    // A repository can have it in a config of its own.
    let dir = if dir.is_dir() {
        dir.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let spec = CommandSpec::new("git", dir).args(["config", "--get", "filter.lfs.clean"]);
    match run(spec, cancel).await {
        Ok(out) if !out.stdout.trim_ascii().is_empty() => installed,
        Ok(_) => Check {
            hint: Some(HINT),
            ..check(
                NAME,
                State::Failed,
                "Git LFS is installed but not set up: git would store large files themselves instead of handing them to LFS",
            )
        },
        Err(e) => Check {
            hint: Some(HINT),
            ..check(NAME, State::Failed, e.to_string())
        },
    }
}

/// First line of `git <args>`, run outside any repository.
async fn tool(
    name: &'static str,
    args: &[&str],
    hint: &'static str,
    cancel: &CancellationToken,
) -> Check {
    let spec = CommandSpec::new("git", std::env::temp_dir()).args(args);
    let message = match run(spec, cancel).await.and_then(|o| o.ensure_success(name)) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            return check(name, State::Ok, text.lines().next().unwrap_or_default());
        }
        Err(e) => e.to_string(),
    };
    Check {
        hint: Some(hint),
        ..check(name, State::Failed, message)
    }
}

async fn remote(git: &GitCli, cancel: &CancellationToken) -> Check {
    const NAME: &str = "remote";
    let url = match git.origin_url(cancel).await {
        Ok(Some(url)) => url,
        Ok(None) => {
            return Check {
                hint: Some("Add a remote named origin."),
                ..check(NAME, State::Failed, "there is no remote named origin")
            };
        }
        Err(e) => return failed(NAME, e),
    };
    // A query can carry a token, which the redaction does not know.
    let shown = url.split(['?', '#']).next().unwrap_or_default();
    let git = match git.clone().without_ssh_prompts(cancel).await {
        Ok(git) => git,
        Err(e) => return failed(NAME, e),
    };
    if let Err(e) = git.check_remote(cancel).await {
        return failed(NAME, Failure::from_network(e));
    }
    if !parse_remote(&url).lfs_capable_transport(&url) {
        return Check {
            hint: Some("Azure DevOps serves LFS files over HTTPS only. Use the HTTPS address."),
            ..check(
                NAME,
                State::Warning,
                format!("{shown} answers, but LFS files cannot be transferred over SSH"),
            )
        };
    }
    check(NAME, State::Ok, format!("{shown} answers"))
}

async fn rules(git: &GitCli, cancel: &CancellationToken) -> Check {
    const NAME: &str = "rules";
    match barrage_lfs::lock_rules(git, cancel).await {
        Ok(r) if r.patterns.is_empty() && r.nested.is_empty() => Check {
            hint: Some(
                "Add lines such as `*.uasset filter=lfs diff=lfs merge=lfs -text lockable` to .gitattributes on the default branch.",
            ),
            ..check(
                NAME,
                State::Warning,
                format!("{} protects nothing", r.source),
            )
        },
        Ok(r) => check(
            NAME,
            State::Ok,
            format!("{} protects {} pattern(s)", r.source, r.patterns.len()),
        ),
        Err(e) => failed(NAME, e),
    }
}
