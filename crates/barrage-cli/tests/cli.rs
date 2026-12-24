//! Runs the real `barrage` binary against temporary repositories.

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::{
    io::{Read as _, Write as _},
    net::TcpListener,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

use barrage_git::OperationSlot;
use serde_json::Value;
use support::TestRepo;

const RULES: &[u8] = b"*.uasset lockable\n";

fn command(repo: &TestRepo, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_barrage"));
    c.args(args)
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .env("HOME", repo.home())
        .env("USERPROFILE", repo.home())
        .env("XDG_CONFIG_HOME", repo.home())
        .env_remove("GIT_SSH")
        .env_remove("GIT_SSH_COMMAND")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

/// Runs to the end while stdin stays open and silent: a program that reads it
/// would never finish.
fn finish(mut c: Command) -> Output {
    let mut child = c.spawn().unwrap();
    let _stdin = child.stdin.take();
    child.wait_with_output().unwrap()
}

/// Runs with `--json`, checks the envelope and returns (exit code, document).
fn run(repo: &TestRepo, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["--json"];
    all.extend(args);
    document(&finish(command(repo, &all)))
}

/// The one JSON document on stdout, checked against the exit code.
fn document(out: &Output) -> (i32, Value) {
    let code = out.status.code().unwrap();
    // `from_slice` refuses anything after the first document.
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "not one JSON document ({e}): {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    assert_eq!(doc["ok"], Value::Bool(code == 0), "{doc}");
    if code == 0 {
        assert!(doc.get("data").is_some() && doc.get("error").is_none());
    } else {
        for key in ["code", "message", "hint"] {
            assert!(doc["error"][key].as_str().is_some_and(|s| !s.is_empty()));
        }
    }
    (code, doc)
}

fn ok(repo: &TestRepo, args: &[&str]) -> Value {
    let (code, mut doc) = run(repo, args);
    assert_eq!(code, 0, "{args:?}: {doc}");
    doc["data"].take()
}

/// Expects a failure with this exit code and error code; returns the message.
fn fails(repo: &TestRepo, args: &[&str], exit: i32, code: &str) -> String {
    let (actual, doc) = run(repo, args);
    assert_eq!(
        (actual, doc["error"]["code"].as_str()),
        (exit, Some(code)),
        "{args:?}: {doc}"
    );
    doc["error"]["message"].as_str().unwrap().to_owned()
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

fn with_rules() -> TestRepo {
    let repo = TestRepo::new();
    repo.write(".gitattributes", RULES);
    repo.write("Content/Hero.uasset", b"hero");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "rules"]);
    repo.git(&["push", "origin", "main"]);
    repo
}

// ---- the everyday path --------------------------------------------------

#[test]
fn status_stage_commit_and_log_keep_unusual_names() {
    let repo = with_rules();
    let name = "Content/مستوى 1/بطل v2 'x'.uasset";
    repo.write(name, b"one");
    repo.write("-dash file.txt", b"two");

    let s = ok(&repo, &["status"]);
    assert_eq!((&s["branch"], &s["total"]), (&"main".into(), &2.into()));
    assert_eq!(s["upstream"], "origin/main");
    let file = s["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == name)
        .unwrap();
    assert_eq!(
        (&file["unstaged"], &file["lockable"]),
        (&"?".into(), &true.into())
    );

    let staged = ok(&repo, &["stage", name, "--", "-dash file.txt"]);
    assert_eq!(strings(&staged["paths"]), [name, "-dash file.txt"]);
    ok(&repo, &["unstage", "--", "-dash file.txt"]);

    let c = ok(&repo, &["commit", "-m", "أضف البطل"]);
    assert_eq!(c["files"].as_array().unwrap().len(), 1);
    assert_eq!(c["files"][0]["path"], name);

    let l = ok(&repo, &["log", "--limit", "1"]);
    assert_eq!(l["commits"][0]["id"], c["id"]);
    assert_eq!(l["commits"][0]["summary"], "أضف البطل");
    assert_eq!(l["truncated"], true);
}

#[test]
fn commit_messages_arrive_unchanged() {
    let repo = TestRepo::new();
    let messages = [
        "Title\n\n- first\n- second \"quoted\" $HOME %PATH%\n# not a comment",
        "- starts with a dash",
        "--json",
    ];
    for (i, message) in messages.iter().enumerate() {
        repo.write("f.txt", i.to_string().as_bytes());
        ok(&repo, &["stage", "f.txt"]);
        ok(&repo, &["commit", "-m", message]);
        assert_eq!(repo.git(&["log", "-1", "--format=%B"]).trim_end(), *message);
    }
    repo.write("f.txt", b"file");
    ok(&repo, &["stage", "--all"]);
    repo.write("message.txt", "من ملف\n\nbody\n".as_bytes());
    ok(&repo, &["commit", "--message-file", "message.txt"]);
    assert_eq!(
        repo.git(&["log", "-1", "--format=%B"]).trim_end(),
        "من ملف\n\nbody"
    );

    fails(&repo, &["commit", "-m", " \n"], 2, "invalid_input");
    fails(&repo, &["commit", "-m", "x"], 1, "nothing_to_commit");
    fails(&repo, &["commit", "--message-file", "absent"], 1, "io");
    fails(&repo, &["commit"], 2, "usage");
}

#[test]
fn diff_reports_text_sizes_and_unknown_paths() {
    let repo = with_rules();
    repo.write("README.md", b"# test\ncaf\xe9\n");
    let d = ok(&repo, &["diff", "README.md"]);
    assert_eq!(d["kind"]["type"], "text");
    let lines = d["kind"]["hunks"][0]["lines"].as_array().unwrap();
    assert_eq!(lines[1]["text"], "caf\u{fffd}");
    // Another case is the same file, not a new one.
    assert_eq!(ok(&repo, &["diff", "readme.MD"]), d);

    let cut = ok(&repo, &["diff", "README.md", "--limit", "1"]);
    assert_eq!(cut["kind"]["truncated"], true);
    let same = ok(&repo, &["diff", "content/hero.uasset"]);
    assert_eq!(same["kind"]["hunks"].as_array().unwrap().len(), 0);
    fails(&repo, &["diff", "nope.txt"], 1, "path_not_found");
    fails(
        &repo,
        &["diff", "nope.txt", "--staged"],
        1,
        "path_not_found",
    );
    fails(&repo, &["diff", "Content"], 2, "invalid_input");
    fails(&repo, &["diff", "../x"], 2, "invalid_input");
}

#[test]
fn assets_are_filtered_and_say_when_they_were_cut() {
    let repo = with_rules();
    repo.write("Content/BP_New.uasset", b"12345");
    let a = ok(&repo, &["assets"]);
    assert_eq!((&a["total"], &a["truncated"]), (&2.into(), &false.into()));
    assert_eq!(a["counts"]["blueprint"], 1);
    let new = &a["assets"][0];
    assert_eq!(
        (&new["path"], &new["kind"], &new["size"], &new["isNew"]),
        (
            &"Content/BP_New.uasset".into(),
            &"blueprint".into(),
            &5.into(),
            &true.into()
        )
    );
    let cut = ok(&repo, &["assets", "--limit", "1"]);
    assert_eq!(
        (&cut["total"], &cut["truncated"]),
        (&2.into(), &true.into())
    );
    assert_eq!(cut["assets"].as_array().unwrap().len(), 1);
    assert_eq!(ok(&repo, &["assets", "--kind", "blueprint"])["total"], 1);
    assert_eq!(ok(&repo, &["assets", "--search", "HERO"])["total"], 1);
    fails(&repo, &["assets", "--kind", "hero"], 2, "usage");
    assert_eq!(strings(&ok(&repo, &["rules"])["patterns"]), ["*.uasset"]);
}

/// A name git holds and Barrage cannot use must not hide the other files.
#[test]
fn assets_report_the_names_that_cannot_be_used() {
    let repo = with_rules();
    let mut child = Command::new("git")
        .args(["fast-import", "--quiet", "--done"])
        .current_dir(repo.work.path())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            b"commit refs/heads/odd\ncommitter T <t@example.invalid> 1700000000 +0000\n\
              data 1\nx\nfrom refs/heads/main^0\n\
              M 100644 inline \"Content/caf\\351.uasset\"\ndata 1\nx\ndone\n",
        )
        .unwrap();
    assert!(child.wait().unwrap().success());
    repo.git(&["update-ref", "refs/remotes/origin/main", "refs/heads/odd"]);

    let a = ok(&repo, &["assets", "--kind", "level"]);
    assert_eq!((&a["total"], &a["unlistedTotal"]), (&0.into(), &1.into()));
    assert_eq!(a["unlisted"][0]["name"], r"Content/caf\xE9.uasset");
    assert_eq!(a["unlisted"][0]["isNew"], false);
    assert_eq!(ok(&repo, &["assets"])["total"], 1);

    let text = finish(command(&repo, &["assets"]));
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        text.contains("warning: 1 file name(s) cannot be used"),
        "{text}"
    );
    assert!(text.contains(r"Content/caf\xE9.uasset"), "{text}");
}

#[test]
fn unreadable_rules_are_never_reported_as_unprotected() {
    let repo = with_rules();
    repo.write("Content/Hero.uasset", b"changed");
    repo.write(".git/info/attributes", b"*.uasset -lockable\n");
    fails(&repo, &["assets"], 3, "attributes_overridden");
    fails(&repo, &["rules"], 3, "attributes_overridden");
    let s = ok(&repo, &["status"]);
    assert_eq!(s["lockability"]["state"], "unavailable");
    assert_eq!(s["lockability"]["code"], "attributes_overridden");
    assert_eq!(s["files"][0]["lockable"], Value::Null);
}

// ---- safety rules -------------------------------------------------------

#[test]
fn a_dirty_tree_blocks_switching() {
    let repo = TestRepo::new();
    ok(&repo, &["branch", "create", "feature"]);
    repo.write("README.md", b"changed\n");
    fails(&repo, &["switch", "feature"], 3, "dirty_worktree");
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
    assert_eq!(
        std::fs::read(repo.work.path().join("README.md")).unwrap(),
        b"changed\n"
    );
    repo.git(&["checkout", "--", "README.md"]);
    assert_eq!(ok(&repo, &["switch", "feature"])["branch"], "feature");
    assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "feature");
    fails(&repo, &["switch", "absent"], 1, "branch_not_found");
    fails(&repo, &["switch", "--", "--force"], 2, "invalid_ref_name");
}

#[test]
fn another_spelling_of_a_branch_is_refused() {
    let repo = TestRepo::new();
    for args in [
        &["switch", "MAIN"][..],
        &["branch", "delete", "MAIN"],
        &["branch", "create", "Main"],
        &["push", "MAIN"],
    ] {
        fails(&repo, args, 3, "branch_case_mismatch");
    }
}

#[test]
fn branches_are_only_deleted_when_merged() {
    let repo = TestRepo::new();
    ok(&repo, &["branch", "create", "merged"]);
    fails(&repo, &["branch", "create", "merged"], 1, "branch_exists");
    repo.git(&["checkout", "-q", "-b", "wip"]);
    repo.commit_at("unmerged", 1_700_000_000);
    fails(&repo, &["branch", "delete", "wip"], 3, "branch_in_use");
    repo.git(&["checkout", "-q", "main"]);
    let message = fails(&repo, &["branch", "delete", "wip"], 3, "not_fully_merged");
    assert!(!message.contains("-D"));
    ok(&repo, &["branch", "delete", "merged"]);

    let b = ok(&repo, &["branches"]);
    let names: Vec<_> = b["branches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["main", "wip"]);
    let r = ok(&repo, &["branches", "--remote"]);
    assert_eq!(r["branches"][0]["name"], "origin/main");
}

#[test]
fn pull_only_fast_forwards_and_push_never_forces() {
    let repo = TestRepo::new();
    let other = repo.clone_second();
    other.write("theirs.txt", b"1");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-m", "theirs"]);
    other.git(&["push", "origin", "main"]);

    ok(&repo, &["fetch"]);
    assert_eq!(ok(&repo, &["status"])["behind"], 1);
    let p = ok(&repo, &["pull"]);
    assert_eq!(p["updated"], true);
    assert_eq!(ok(&repo, &["pull"])["updated"], false);

    other.write("theirs.txt", b"2");
    other.git(&["commit", "-am", "theirs 2"]);
    other.git(&["push", "origin", "main"]);
    let mine = repo.commit_at("mine", 1_700_000_000);
    fails(&repo, &["push"], 3, "rejected_non_fast_forward");
    // Even a configuration that asks for a rebase does not get one.
    repo.git(&["config", "pull.rebase", "true"]);
    fails(&repo, &["pull"], 3, "diverged");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), mine);

    fails(&repo, &["push", "--force"], 2, "usage");
    repo.git(&["checkout", "-q", "-b", "feature"]);
    fails(&repo, &["pull"], 1, "no_upstream");
    assert_eq!(ok(&repo, &["push", "-u"])["upstreamSet"], true);
    assert_eq!(ok(&repo, &["status"])["upstream"], "origin/feature");
    fails(&repo, &["push", "absent"], 1, "branch_not_found");
    repo.git(&["checkout", "-q", "--detach"]);
    fails(&repo, &["push"], 1, "detached_head");
    assert_eq!(ok(&repo, &["status"])["detached"], true);
}

#[test]
fn staging_everything_does_not_declare_conflicts_resolved() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "a"]);
    repo.write("README.md", b"a\n");
    repo.git(&["commit", "-qam", "a"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", b"b\n");
    repo.git(&["commit", "-qam", "b"]);
    // `merge` exits 1 on a conflict, which the helper would refuse.
    let merge = Command::new("git")
        .args(["merge", "a"])
        .current_dir(repo.work.path())
        .output()
        .unwrap();
    assert!(!merge.status.success());
    fails(&repo, &["stage", "--all"], 3, "conflicts");
    fails(&repo, &["commit", "-m", "x"], 3, "conflicts");
    fails(&repo, &["switch", "a"], 3, "dirty_worktree");
    repo.write("README.md", b"b\na\n");
    ok(&repo, &["stage", "README.md"]);
    ok(&repo, &["commit", "-m", "merge"]);
}

#[test]
fn unstaging_a_rename_takes_back_both_halves() {
    let repo = TestRepo::new();
    repo.git(&["mv", "README.md", "READ.md"]);
    let u = ok(&repo, &["unstage", "READ.md"]);
    assert_eq!(strings(&u["paths"]), ["README.md", "READ.md"]);
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    fails(&repo, &["unstage", "absent"], 1, "path_not_found");
    fails(&repo, &["stage", "absent"], 1, "path_not_found");
}

#[test]
fn one_operation_at_a_time_across_processes() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"a");
    let git = tokio::runtime::Runtime::new().unwrap().block_on(repo.cli());

    let worktree = git.begin_operation(OperationSlot::Worktree).unwrap();
    for args in [
        &["stage", "--all"][..],
        &["unstage", "--all"],
        &["commit", "-m", "x"],
        &["switch", "main"],
        &["branch", "create", "x"],
        &["branch", "delete", "x"],
        &["pull"],
    ] {
        fails(&repo, args, 3, "busy");
    }
    ok(&repo, &["status"]);
    ok(&repo, &["fetch"]);
    drop(worktree);

    let network = git.begin_operation(OperationSlot::Network).unwrap();
    for args in [&["fetch"][..], &["pull"], &["push"]] {
        fails(&repo, args, 3, "busy");
    }
    ok(&repo, &["stage", "a.txt"]);
    drop(network);

    // Another git program at work.
    repo.write(".git/index.lock", b"");
    fails(&repo, &["unstage", "a.txt"], 1, "index_locked");
    ok(&repo, &["status"]);
}

#[test]
fn reading_leaves_no_trace_and_writing_turns_off_lfs_read_only_flags() {
    let repo = with_rules();
    let config = || std::fs::read(repo.work.path().join(".git/config")).unwrap();
    let before = config();
    for args in [
        &["status"][..],
        &["assets"],
        &["rules"],
        &["log"],
        &["branches"],
    ] {
        ok(&repo, args);
    }
    assert_eq!(config(), before);
    assert!(!repo.work.path().join(".git/barrage-worktree.lock").exists());
    ok(&repo, &["switch", "main"]);
    let value = repo.git(&["config", "--local", "lfs.setlockablereadonly"]);
    assert_eq!(value.trim(), "false");
}

// ---- network ------------------------------------------------------------

#[test]
fn a_token_in_the_remote_url_never_appears() {
    let repo = TestRepo::new();
    // Port 1 on this machine: refused at once.
    let urls = [
        "http://user:s3cr3t@127.0.0.1:1/r.git?sig=s1gnature",
        "http://user:s3cr3t@t0ken@127.0.0.1:1/r.git",
    ];
    for (json, url) in [(true, urls[0]), (false, urls[0]), (true, urls[1])] {
        repo.git(&["remote", "set-url", "origin", url]);
        for args in [&["fetch"][..], &["pull"], &["push"], &["doctor"]] {
            let mut all = args.to_vec();
            if json {
                all.push("--json");
            }
            let out = finish(command(&repo, &all));
            let text = [&out.stdout[..], &out.stderr[..]].concat();
            let text = String::from_utf8_lossy(&text);
            for secret in ["s3cr3t", "t0ken", "s1gnature"] {
                assert!(!text.contains(secret), "{args:?}: {text}");
            }
            let expected = if args == ["doctor"] { 0 } else { 4 };
            assert_eq!(out.status.code(), Some(expected), "{args:?}: {text}");
        }
    }
    fails(&repo, &["fetch"], 4, "remote_unavailable");
    let mistyped = "https://user:s3cr3t@example.invalid/";
    let message = fails(&repo, &["status", mistyped], 2, "usage");
    assert!(!message.contains("s3cr3t"), "{message}");
    let message = fails(
        &repo,
        &["--repo", mistyped, "status"],
        1,
        "not_a_repository",
    );
    assert!(!message.contains("s3cr3t"), "{message}");
}

#[test]
fn a_server_that_wants_a_password_is_an_error_not_a_prompt() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let repo = TestRepo::new();
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        &format!("http://127.0.0.1:{port}/r.git"),
    ]);
    let started = Instant::now();
    fails(&repo, &["fetch"], 1, "authentication_failed");
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// ssh asks the console itself, whatever git was told, so it is told too.
#[test]
fn ssh_runs_in_batch_mode() {
    let repo = TestRepo::new();
    let ssh = repo.home().join("ssh");
    let log = repo.home().join("ssh.log");
    let slashes = |p: &Path| p.to_str().unwrap().replace('\\', "/");
    std::fs::write(
        &ssh,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 255\n", slashes(&log)),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    repo.git(&[
        "config",
        "core.sshCommand",
        &format!("'{}' -v", slashes(&ssh)),
    ]);
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        "ssh://git@example.invalid/r.git",
    ]);
    fails(&repo, &["fetch"], 4, "remote_unavailable");
    let arguments = std::fs::read_to_string(&log).unwrap();
    assert!(arguments.starts_with("-oBatchMode=yes -v"), "{arguments}");
}

#[test]
fn no_remote_and_no_commits_have_their_own_codes() {
    let repo = TestRepo::new();
    repo.git(&["remote", "remove", "origin"]);
    for args in [&["fetch"][..], &["pull"], &["push"]] {
        fails(&repo, args, 1, "no_remote");
    }
    fails(&repo, &["assets"], 1, "no_default_branch");
    let d = ok(&repo, &["doctor"]);
    assert_eq!(d["healthy"], false);

    repo.git(&["checkout", "-q", "--orphan", "empty"]);
    let s = ok(&repo, &["status"]);
    assert_eq!(
        (&s["branch"], &s["detached"]),
        (&Value::Null, &false.into())
    );
    assert_eq!(ok(&repo, &["log"])["commits"], Value::Array(Vec::new()));
}

// ---- the output contract ------------------------------------------------

#[test]
fn wrong_usage_is_one_document_and_exit_two() {
    let repo = TestRepo::new();
    for args in [
        &["nonsense"][..],
        &[],
        &["branch"],
        &["stage"],
        &["stage", "--all", "a.txt"],
        &["log", "--limit", "-1"],
        &["--json", "status"],
        &["lock", "a.uasset"],
        &["discard", "a.uasset"],
    ] {
        fails(&repo, args, 2, "usage");
    }
    let out = finish(command(&repo, &["nonsense"]));
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("error[usage]: "));
    for args in [&["--help"][..], &["--version"], &["branch", "--help"]] {
        assert!(ok(&repo, args)["text"].is_string());
    }
}

#[test]
fn folders_that_are_not_repositories() {
    let repo = TestRepo::new();
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().to_str().unwrap();
    fails(&repo, &["--repo", path, "status"], 1, "not_a_repository");
    fails(
        &repo,
        &["--repo", "no such folder", "status"],
        1,
        "not_a_repository",
    );
    let d = ok(&repo, &["--repo", path, "doctor"]);
    assert_eq!(d["healthy"], false);
    // A subfolder and a relative path both find the repository.
    repo.write("sub dir/x.txt", b"x");
    let s = ok(&repo, &["--repo", "sub dir", "status"]);
    assert_eq!(s["files"][0]["path"], "sub dir/x.txt");
}

#[cfg(debug_assertions)]
#[test]
fn a_panic_is_still_one_document() {
    let repo = TestRepo::new();
    let mut c = command(&repo, &["status", "--json"]);
    c.env("BARRAGE_TEST_PANIC", "1");
    let out = finish(c);
    let (code, doc) = document(&out);
    assert_eq!((code, &doc["error"]["code"]), (1, &"internal".into()));
    assert!(String::from_utf8_lossy(&out.stderr).contains("requested by a test"));
}

#[test]
fn a_reader_that_goes_away_is_not_a_failure() {
    let repo = TestRepo::new();
    for args in [
        &["describe", "--json"][..],
        &["describe"],
        &["status", "--json"],
    ] {
        let mut child = command(&repo, args).spawn().unwrap();
        drop(child.stdout.take());
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(0), "{stderr}");
        assert_eq!(stderr, "");
    }
}

/// git's file-watching daemon outlives the command. Neither the program nor a
/// caller reading its output to the end may wait for it.
#[test]
fn a_file_watching_daemon_does_not_hold_the_output_open() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.fsmonitor", "true"]);
    let started = Instant::now();
    ok(&repo, &["status"]);
    ok(&repo, &["status"]);
    let took = started.elapsed();
    let daemon = |action| {
        Command::new("git")
            .args(["fsmonitor--daemon", action])
            .current_dir(repo.work.path())
            .output()
            .unwrap()
            .status
            .success()
    };
    // Not every platform has one; on Windows the test must not pass without it.
    assert!(daemon("status") || !cfg!(windows));
    daemon("stop");
    assert!(took < Duration::from_secs(60), "{took:?}");
}

#[test]
fn describe_lists_what_exists_and_nothing_else() {
    let repo = TestRepo::new();
    let d = ok(&repo, &["describe"]);
    let commands = d["commands"].as_array().unwrap();
    for c in commands {
        let name = c["name"].as_str().unwrap();
        let mut args: Vec<&str> = name.split(' ').collect();
        assert!(
            !["discard", "lock", "unlock", "locks"].contains(&args[0]),
            "{name}"
        );
        args.push("--help");
        let help = ok(&repo, &args)["text"].as_str().unwrap().to_owned();
        for a in c["arguments"].as_array().unwrap() {
            let shown = a["long"].as_str().unwrap_or(a["name"].as_str().unwrap());
            assert!(!shown.contains("force"));
            assert!(
                help.to_lowercase().contains(&shown.to_lowercase()),
                "{name} {shown}: {help}"
            );
        }
    }
    let commit = commands.iter().find(|c| c["name"] == "commit").unwrap();
    assert_eq!(strings(&commit["oneOf"][0]), ["message", "message_file"]);
    assert!(
        d["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "dirty_worktree" && e["exit"] == 3)
    );
    // Without --json the same data, without the envelope.
    let plain = finish(command(&repo, &["describe"]));
    assert_eq!(serde_json::from_slice::<Value>(&plain.stdout).unwrap(), d);
}

// ---- being killed -------------------------------------------------------

/// Installs a `pre-commit` hook. Forward slashes also on Windows: it is `sh`.
fn pre_commit(repo: &TestRepo, script: &str) {
    let hook = repo.work.path().join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "{path:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whoever starts `barrage` may kill it on a timeout. Its lock goes with it,
/// so its git must go too: otherwise the commit is made later, with whatever
/// others staged in the meantime.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn killing_barrage_stops_the_git_it_started() {
    let repo = TestRepo::new();
    let before = repo.git(&["rev-parse", "HEAD"]);
    pre_commit(&repo, "echo > .git/started; sleep 3");
    repo.write("a.txt", b"mine");
    ok(&repo, &["stage", "a.txt"]);
    let mut child = command(&repo, &["commit", "-m", "x"]).spawn().unwrap();
    wait_for(&repo.work.path().join(".git/started"));
    child.kill().unwrap();
    child.wait().unwrap();
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
}

#[test]
fn commands_that_write_leave_the_file_watching_daemon_running() {
    let daemon = |repo: &TestRepo, action| {
        Command::new("git")
            .args(["fsmonitor--daemon", action])
            .current_dir(repo.work.path())
            .output()
            .unwrap()
            .status
            .success()
    };
    let pulls = TestRepo::new();
    let second = pulls.clone_second();
    second.write("new.txt", b"1");
    second.git(&["add", "-A"]);
    second.git(&["commit", "-m", "new"]);
    second.git(&["push"]);
    let stages = TestRepo::new();
    stages.write("a.txt", b"1");
    for (repo, args) in [(&stages, &["stage", "a.txt"][..]), (&pulls, &["pull"])] {
        repo.git(&["config", "core.fsmonitor", "true"]);
        let (code, doc) = run(repo, args);
        let running = daemon(repo, "status");
        daemon(repo, "stop");
        assert_eq!(code, 0, "{doc}");
        // Not every platform has one.
        assert!(running || !cfg!(windows), "{args:?}");
    }
}

// ---- detached HEAD ------------------------------------------------------

#[test]
fn a_commit_without_a_branch_says_so_and_cannot_be_left_behind() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"1");
    ok(&repo, &["stage", "a.txt"]);
    assert_eq!(ok(&repo, &["commit", "-m", "on main"])["detached"], false);
    repo.git(&["switch", "--detach"]);
    repo.write("a.txt", b"2");
    ok(&repo, &["stage", "a.txt"]);
    let c = ok(&repo, &["commit", "-m", "nowhere"]);
    assert_eq!(c["detached"], true);
    let message = fails(&repo, &["switch", "main"], 3, "unreferenced_commits");
    assert!(message.contains(c["id"].as_str().unwrap()), "{message}");
    ok(&repo, &["branch", "create", "kept"]);
    ok(&repo, &["switch", "main"]);
}

// ---- smaller promises ---------------------------------------------------

#[test]
fn a_byte_order_mark_does_not_reach_the_message() {
    let repo = TestRepo::new();
    repo.write("a.txt", b"1");
    ok(&repo, &["stage", "a.txt"]);
    // What `Set-Content -Encoding utf8` writes in PowerShell 5.1.
    repo.write("m.txt", "\u{feff}عنوان\r\n".as_bytes());
    ok(&repo, &["commit", "--message-file", "m.txt"]);
    let subject = repo.git(&["log", "-1", "--format=%s"]);
    assert_eq!(subject.trim_end(), "عنوان");
}

#[test]
fn stage_reports_what_it_staged() {
    let repo = TestRepo::new();
    fails(&repo, &["stage", ".git/config"], 2, "invalid_input");
    let none = ok(&repo, &["stage", "README.md"]);
    assert!(strings(&none["paths"]).is_empty());
    repo.write("d/a.txt", b"1");
    repo.write("d/b.txt", b"1");
    let both = ok(&repo, &["stage", "d"]);
    assert_eq!(strings(&both["paths"]), ["d/a.txt", "d/b.txt"]);
    std::fs::create_dir(repo.work.path().join("nested")).unwrap();
    repo.git(&["init", "nested"]);
    fails(&repo, &["stage", "--all"], 3, "nested_repository");
}

#[test]
fn a_merge_that_changes_no_file_can_be_committed() {
    let repo = TestRepo::new();
    repo.git(&["switch", "-c", "side"]);
    repo.commit_at("side", 1_700_000_000);
    repo.git(&["switch", "main"]);
    repo.git(&["merge", "--no-commit", "--no-ff", "-s", "ours", "side"]);
    ok(&repo, &["commit", "-m", "merge side"]);
    let parents = repo.git(&["log", "-1", "--format=%P"]);
    assert_eq!(parents.split_whitespace().count(), 2);
    fails(&repo, &["commit", "-m", "again"], 1, "nothing_to_commit");
}

/// Sends a real Ctrl+C. On Windows it goes to a whole console, so PowerShell
/// starts `barrage` in one of its own.
#[cfg(windows)]
fn run_and_interrupt(repo: &TestRepo, args: &str, started: &Path) -> Output {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -Namespace W -Name K -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(System.IntPtr h, bool add);
[DllImport("kernel32.dll")] public static extern bool GenerateConsoleCtrlEvent(uint ev, uint group);
'@
# A parent may have turned Ctrl+C off, which is inherited.
[void][W.K]::SetConsoleCtrlHandler([IntPtr]::Zero, $false)
$i = New-Object Diagnostics.ProcessStartInfo $env:T_EXE, $env:T_ARGS
$i.UseShellExecute = $false
$i.RedirectStandardOutput = $true
$p = [Diagnostics.Process]::Start($i)
$text = $p.StandardOutput.ReadToEndAsync()
[void][W.K]::SetConsoleCtrlHandler([IntPtr]::Zero, $true)
while (-not (Test-Path $env:T_STARTED)) { Start-Sleep -Milliseconds 20 }
[void][W.K]::GenerateConsoleCtrlEvent(0, 0)
$p.WaitForExit()
[Console]::Out.Write($text.Result)
exit $p.ExitCode
"#;
    use std::os::windows::process::CommandExt as _;
    /// Gives it a console without a window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let like = command(repo, &[]);
    let mut c = Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .current_dir(repo.work.path())
        .envs(like.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .env("T_EXE", env!("CARGO_BIN_EXE_barrage"))
        .env("T_ARGS", args)
        .env("T_STARTED", started)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null());
    c.output().unwrap()
}

#[cfg(unix)]
fn run_and_interrupt(repo: &TestRepo, args: &str, started: &Path) -> Output {
    let args: Vec<&str> = args.split(' ').collect();
    let child = command(repo, &args).spawn().unwrap();
    wait_for(started);
    let id = child.id().to_string();
    Command::new("kill").args(["-INT", &id]).status().unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn ctrl_c_stops_git_and_still_answers() {
    let repo = TestRepo::new();
    let before = repo.git(&["rev-parse", "HEAD"]);
    pre_commit(&repo, "echo > .git/started; sleep 8");
    repo.write("a.txt", b"1");
    ok(&repo, &["stage", "a.txt"]);
    let start = Instant::now();
    let started = repo.work.path().join(".git/started");
    let out = run_and_interrupt(&repo, "--json commit -m x", &started);
    let (code, doc) = document(&out);
    assert_eq!(
        (code, doc["error"]["code"].as_str()),
        (1, Some("interrupted")),
        "{doc}"
    );
    std::thread::sleep(Duration::from_secs(9).saturating_sub(start.elapsed()));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
}

#[test]
fn doctor_warns_that_azure_serves_no_lfs_over_ssh() {
    let repo = with_rules();
    let bare = repo.remote.path().to_str().unwrap().replace('\\', "/");
    // `ssh` is only a name here: this one answers as the server would.
    let ssh = repo.home().join("ssh");
    std::fs::write(&ssh, format!("#!/bin/sh\nexec git-upload-pack '{bare}'\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let ssh = ssh.to_str().unwrap().replace('\\', "/");
    repo.git(&["config", "core.sshCommand", &format!("\"{ssh}\"")]);
    repo.git(&[
        "remote",
        "set-url",
        "origin",
        "git@ssh.dev.azure.com:v3/org/project/repo",
    ]);
    let d = ok(&repo, &["doctor"]);
    let remote = d["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "remote")
        .unwrap();
    assert_eq!(remote["state"], "warning", "{remote}");
    assert!(remote["hint"].as_str().unwrap().contains("HTTPS"));
}

// ---- what outlives barrage, and what it leaves ----------------------------

/// gpg-agent, or a hook that starts something: it belongs to the person.
#[test]
fn a_program_a_hook_left_running_survives() {
    let repo = TestRepo::new();
    pre_commit(
        &repo,
        "(sleep 4; echo > .git/background-done) </dev/null >/dev/null 2>&1 &",
    );
    repo.write("a.txt", b"1");
    ok(&repo, &["stage", "a.txt"]);
    ok(&repo, &["commit", "-m", "x"]);
    let done = repo.work.path().join(".git/background-done");
    assert!(!done.exists(), "barrage waited for it");
    wait_for(&done);
}

/// `side` holds two files whose filter runs `smudge` on checkout.
fn with_filter(smudge: &str) -> TestRepo {
    let repo = TestRepo::new();
    repo.write("a.txt", b"main\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "a"]);
    repo.git(&["switch", "-c", "side"]);
    repo.write(".gitattributes", b"*.bin filter=f\n");
    repo.write("a.txt", b"side\n");
    for n in 0..12 {
        repo.write(&format!("d/{n:02}.txt"), b"side\n");
    }
    repo.write("e.bin", b"big\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "side"]);
    repo.git(&["switch", "main"]);
    repo.git(&["config", "filter.f.smudge", smudge]);
    repo.git(&["config", "filter.f.required", "true"]);
    repo
}

#[test]
fn every_file_left_over_is_in_the_answer() {
    let repo = with_filter("false");
    let (exit, doc) = run(&repo, &["switch", "side"]);
    assert_eq!((exit, &doc["error"]["code"]), (3, &"partly_updated".into()));
    let files = doc["error"]["files"].as_array().unwrap();
    // The message names ten.
    assert!(files.len() >= 14, "{doc}");
    let of = |path: &str| files.iter().find(|f| f["path"] == path).unwrap();
    assert_eq!(of("a.txt")["state"], "incoming");
    assert_eq!(of("a.txt")["isNew"], false);
    assert_eq!(of("d/11.txt")["isNew"], true);

    // `status` tells an agent that did not see that answer.
    let s = ok(&repo, &["status"]);
    assert_eq!(s["unfinished"]["operation"], "switch");
    assert_eq!(
        s["unfinished"]["files"].as_array().unwrap().len(),
        files.len()
    );
    let text = finish(command(&repo, &["status"]));
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(text.contains("not your changes"), "{text}");

    repo.git(&["restore", "."]);
    repo.git(&["clean", "-fdq"]);
    assert!(ok(&repo, &["status"])["unfinished"].is_null());
    // An error without files has no list.
    let (_, doc) = run(&repo, &["switch", "absent"]);
    assert!(doc["error"].get("files").is_none());
}

/// Killed in the middle there is nobody to write down what was left.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_switch_that_was_killed_is_recognised_afterwards() {
    let repo = with_filter("sh -c 'echo > .git/started; sleep 20; cat'");
    let mut child = command(&repo, &["switch", "side"]).spawn().unwrap();
    wait_for(&repo.work.path().join(".git/started"));
    child.kill().unwrap();
    child.wait().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    let _ = std::fs::remove_file(repo.work.path().join(".git/index.lock"));
    repo.write("own.txt", b"mine");
    let (_, doc) = run(&repo, &["switch", "side"]);
    assert_eq!(doc["error"]["code"], "partly_updated", "{doc}");
    let files = doc["error"]["files"].as_array().unwrap();
    assert!(files.iter().any(|f| f["path"] == "a.txt"), "{doc}");
    assert!(!files.iter().any(|f| f["path"] == "own.txt"), "{doc}");

    repo.git(&["restore", "."]);
    repo.git(&["clean", "-fdq", "-e", "own.txt"]);
    repo.git(&["config", "filter.f.smudge", "cat"]);
    repo.write("a.txt", b"my own work\n");
    fails(&repo, &["switch", "side"], 3, "dirty_worktree");
    let record = repo.work.path().join(".git/barrage-unfinished");
    assert!(
        !record.exists(),
        "nothing is left, so nothing is remembered"
    );
}

/// Advice an agent follows to the letter must not make it commit the work of
/// somebody else, or a file that git could not replace.
#[test]
fn advice_never_makes_somebody_commit_what_is_not_theirs() {
    let d = ok(&with_rules(), &["describe"]);
    let hint = |code: &str| {
        let errors = d["errors"].as_array().unwrap();
        let e = errors.iter().find(|e| e["code"] == code).unwrap();
        e["hint"].as_str().unwrap().to_owned()
    };
    for code in ["files_in_use", "partly_updated"] {
        let hint = hint(code);
        assert!(hint.starts_with("Do not commit these files"), "{hint}");
        assert!(hint.contains("git restore"), "{hint}");
        assert!(hint.contains("`unknown`"), "{hint}");
    }
    let hint = hint("dirty_worktree");
    assert!(hint.contains("only what is your own work"), "{hint}");
}

/// The rules for addresses cannot see that this is a password; that it is the
/// address of origin can.
#[test]
fn a_password_that_looks_like_a_port_is_masked_too() {
    let repo = with_rules();
    // git takes what is before the slash for the server.
    for (url, json) in [
        ("http://localhost:1/s3cret@127.0.0.1:1/r.git", false),
        ("http://127.0.0.1/s3cret@127.0.0.1:1/r.git", true),
    ] {
        repo.git(&["remote", "set-url", "origin", url]);
        for command_name in ["fetch", "push", "doctor"] {
            let mut args = vec![command_name];
            args.extend(json.then_some("--json"));
            let out = finish(command(&repo, &args));
            for stream in [out.stdout, out.stderr] {
                let text = String::from_utf8_lossy(&stream).into_owned();
                assert!(!text.contains("s3cret"), "{args:?}: {text}");
            }
        }
    }
}

#[test]
fn inherited_git_variables_do_not_change_what_is_read() {
    let repo = with_rules();
    let other = TestRepo::new();
    let objects = other.work.path().join(".git/objects");
    for (key, value) in [
        ("GIT_NAMESPACE", "elsewhere"),
        ("GIT_ATTR_SOURCE", "HEAD~1"),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            objects.to_str().unwrap(),
        ),
        ("GIT_REPLACE_REF_BASE", "refs/heads"),
    ] {
        for args in [&["log"][..], &["status"], &["branches"], &["assets"]] {
            let mut json = vec!["--json"];
            json.extend(args);
            let mut with = command(&repo, &json);
            with.env(key, value);
            assert_eq!(
                document(&finish(with)),
                document(&finish(command(&repo, &json))),
                "{key} {args:?}"
            );
        }
    }
}

#[test]
fn unstaging_all_of_a_case_only_rename_keeps_the_files() {
    let repo = TestRepo::new();
    repo.write("maps/a.umap", b"a");
    repo.write("maps/b.umap", b"b");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "maps"]);
    repo.git(&["mv", "maps", "t"]);
    repo.git(&["mv", "t", "Maps"]);
    ok(&repo, &["unstage", "--all"]);
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    repo.write("other.txt", b"1");
    ok(&repo, &["stage", "other.txt"]);
    ok(&repo, &["commit", "-m", "other"]);
    let files = repo.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(
        files.contains("maps/a.umap") && files.contains("maps/b.umap"),
        "{files}"
    );
}
