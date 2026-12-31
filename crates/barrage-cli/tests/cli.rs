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
    let all: u64 = repo
        .git(&["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(l["total"], all);
    assert_eq!(ok(&repo, &["log", "--skip", "1"])["total"], all);
    assert_eq!(ok(&repo, &["log", "--skip", "99"])["total"], all);
}

/// A hint, no refusal: the commit is made, and nothing repeats the password.
#[test]
fn a_password_in_a_staged_file_is_named_but_not_shown() {
    let repo = TestRepo::new();
    repo.write(
        "settings.ini",
        b"# db\ndb = postgres://app:Tr0ub4dor@host/game\n",
    );
    repo.write("web/.env", b"A=1\n");
    repo.write("plain.txt", b"nothing here\n");
    let expected = serde_json::json!([
        { "path": "settings.ini", "secret": "password", "line": 2 },
        { "path": "web/.env", "secret": "name", "line": null },
    ]);

    let staged = ok(&repo, &["stage", "--all"]);
    assert_eq!(staged["suspects"], expected);
    let committed = ok(&repo, &["commit", "-m", "settings"]);
    assert_eq!(committed["suspects"], expected);
    assert_eq!(committed["files"].as_array().unwrap().len(), 3);
    assert!(!format!("{staged}{committed}").contains("Tr0ub4dor"));

    // What the last commit has already is not named again.
    repo.write("plain.txt", b"more\n");
    ok(&repo, &["stage", "plain.txt"]);
    let out = finish(command(&repo, &["commit", "-m", "more"]));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("password"));

    repo.write("token.txt", b"db = postgres://app:n3wOne@host/game\n");
    ok(&repo, &["stage", "token.txt"]);
    let out = finish(command(&repo, &["commit", "-m", "token"]));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(
        text.contains("token.txt seems to hold a password in line 1"),
        "{text}"
    );
    assert!(!text.contains("n3wOne"), "{text}");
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
fn a_commit_is_shown_with_its_message_and_its_files() {
    let repo = with_rules();
    repo.write("docs/خطة.md", b"one\n");
    repo.write("README.md", b"# other\n");
    ok(&repo, &["stage", "--all"]);
    let made = ok(
        &repo,
        &["commit", "-m", "Add the plan\n\nWhy: أحمد asked.\nMore."],
    );
    let id = made["id"].as_str().unwrap();

    let s = ok(&repo, &["show"]);
    assert_eq!(s["id"], id);
    assert_eq!(s["summary"], "Add the plan");
    assert_eq!(s["body"], "Why: أحمد asked.\nMore.");
    assert_eq!(s["truncated"], false);
    let files = s["files"].as_array().unwrap();
    let of = |path: &str| files.iter().find(|f| f["path"] == path).unwrap();
    assert_eq!(of("docs/خطة.md")["status"], "A");
    assert_eq!(of("README.md")["status"], "M");
    // By the first characters of its id, and by the name of its branch.
    assert_eq!(ok(&repo, &["show", &id[..8]]), s);
    assert_eq!(ok(&repo, &["show", "main"]), s);
    assert_ne!(ok(&repo, &["show", "HEAD~1"])["id"], id);
    let cut = ok(&repo, &["show", "--limit", "1"]);
    assert_eq!(cut["files"].as_array().unwrap().len(), 1);
    assert_eq!(cut["truncated"], true);

    // The working tree goes on, the commit stays what it was.
    repo.write("README.md", b"# third\n");
    let d = ok(&repo, &["diff", "readme.MD", "--commit", id]);
    let lines = d["kind"]["hunks"][0]["lines"].as_array().unwrap();
    assert!(lines.iter().any(|l| l["text"] == "# other"), "{d}");
    assert!(!d.to_string().contains("third"), "{d}");

    let log = ok(&repo, &["log", "--limit", "1"]);
    assert_eq!(log["commits"][0].get("body"), None);
    let log = ok(&repo, &["log", "--limit", "1", "--body"]);
    assert_eq!(log["commits"][0]["body"], s["body"]);

    for name in ["nope", "0000000", "--", ""] {
        fails(&repo, &["show", "--", name], 1, "commit_not_found");
    }
    fails(
        &repo,
        &["diff", "nope.txt", "--commit", "main"],
        1,
        "path_not_found",
    );
    fails(
        &repo,
        &["diff", "README.md", "--commit", "main", "--staged"],
        2,
        "usage",
    );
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

#[test]
fn assets_name_who_changed_them_on_another_branch() {
    let repo = with_rules();
    let path = ok(&repo, &["assets"])["assets"][0]["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let mate = repo.clone_second();
    mate.write(&path, b"by a teammate");
    mate.git(&["commit", "-q", "-am", "newer"]);
    mate.git(&["push", "-q", "origin", "HEAD:refs/heads/feature/archer"]);
    repo.git(&["fetch", "-q"]);
    let asset = &ok(&repo, &["assets"])["assets"][0];
    assert_eq!(asset["newerOn"], Value::Null);
    assert_eq!(asset["alsoChangedOn"]["branch"], "feature/archer");
    assert_eq!(asset["alsoChangedOn"]["author"], "Barrage Test B");

    mate.git(&["push", "-q", "origin", "HEAD:refs/heads/main"]);
    repo.git(&["fetch", "-q"]);
    let asset = &ok(&repo, &["assets"])["assets"][0];
    assert_eq!(asset["newerOn"]["branch"], "main");
    assert_eq!(asset["alsoChangedOn"], Value::Null);
}

#[test]
fn assets_are_listed_when_other_branches_cannot_be_read() {
    let repo = with_rules();
    assert_eq!(ok(&repo, &["assets"])["otherBranchesKnown"], true);
    let refs = repo.work.path().join(".git/refs/remotes/origin");
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::write(refs.join("broken"), "1".repeat(40) + "\n").unwrap();
    let answer = ok(&repo, &["assets"]);
    assert_eq!(answer["otherBranchesKnown"], false);
    assert_ne!(answer["total"], 0);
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
fn status_warns_about_what_is_staged() {
    let repo = with_rules();
    assert_eq!(ok(&repo, &["status"])["warnings"], serde_json::json!([]));
    repo.write("a.ini", b"<<<<<<< HEAD\na\n=======\nb\n>>>>>>> main\n");
    ok(&repo, &["stage", "a.ini"]);
    let expected = serde_json::json!([{ "kind": "conflictSigns", "path": "a.ini", "line": 1 }]);
    assert_eq!(ok(&repo, &["status"])["warnings"], expected);
}

#[test]
fn log_finds_words_and_the_commits_of_one_file() {
    let repo = with_rules();
    repo.write("Door.txt", b"1\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "feat: a Door for the hero"]);
    repo.git(&["mv", "Door.txt", "Gate.txt"]);
    repo.git(&["commit", "-qm", "rename it"]);
    let found = |args: &[&str]| -> Vec<String> {
        let l = ok(&repo, &[&["log"], args].concat());
        let commits = l["commits"].as_array().unwrap();
        let summary = |c: &Value| c["summary"].as_str().unwrap().to_owned();
        commits.iter().map(summary).collect()
    };
    assert_eq!(
        found(&["--search", "HERO door"]),
        ["feat: a Door for the hero"]
    );
    assert!(found(&["--search", "nothing like it"]).is_empty());
    let total = |args: &[&str]| ok(&repo, &[&["log"], args].concat())["total"].clone();
    assert_eq!(total(&["--search", "nothing like it"]), 0);
    assert_eq!(total(&["--path", "Gate.txt"]), 2);
    // One file is not read to its first commit only to count.
    assert_eq!(total(&["--path", "Gate.txt", "--limit", "1"]), Value::Null);
    assert_eq!(
        found(&["--path", "Gate.txt"]),
        ["rename it", "feat: a Door for the hero"]
    );
    assert_eq!(
        found(&["--path", "Gate.txt", "--limit", "1"]),
        ["rename it"]
    );
    fails(&repo, &["log", "--path", "a", "--search", "b"], 2, "usage");
}

#[test]
fn a_commit_is_taken_back_until_it_is_pushed_and_reverted_after_it() {
    let repo = with_rules();
    repo.write("a.txt", b"one\n");
    ok(&repo, &["stage", "a.txt"]);
    let first = ok(&repo, &["commit", "-m", "add a\n\nwhy"]);
    let back = ok(&repo, &["undo-commit"]);
    assert_eq!(back["id"], first["id"]);
    assert!(back["message"].as_str().unwrap().contains("why"));
    assert_eq!(ok(&repo, &["status"])["files"][0]["staged"], "A");
    let id = ok(&repo, &["commit", "-m", "add a"])["id"].clone();
    repo.git(&["push", "-q", "origin", "main"]);
    fails(&repo, &["undo-commit"], 2, "invalid_input");
    let undone = ok(&repo, &["revert", id.as_str().unwrap()]);
    assert_eq!(undone["reverts"], id);
    assert_eq!(strings(&undone["files"]), ["a.txt"]);
    assert!(!repo.work.path().join("a.txt").exists());
    assert_eq!(ok(&repo, &["status"])["total"], 0);
}

#[test]
fn a_conflict_is_solved_with_one_version() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "a"]);
    repo.write("README.md", b"a\n");
    repo.git(&["commit", "-qam", "a"]);
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", b"b\n");
    repo.git(&["commit", "-qam", "b"]);
    let merge = Command::new("git")
        .args(["merge", "a"])
        .current_dir(repo.work.path())
        .output()
        .unwrap();
    assert!(!merge.status.success());
    fails(&repo, &["resolve", "README.md"], 2, "usage");
    let solved = ok(&repo, &["resolve", "README.md", "--use", "theirs"]);
    assert_eq!(
        (&solved["used"], &solved["left"]),
        (&"theirs".into(), &0.into())
    );
    assert_eq!(
        std::fs::read(repo.work.path().join("README.md")).unwrap(),
        b"a\n"
    );
    ok(&repo, &["commit", "-m", "merge"]);
    fails(
        &repo,
        &["resolve", "README.md", "--use", "mine"],
        2,
        "invalid_input",
    );
}

/// Both sides have a new commit that changes README.md; the server's also adds a file.
fn both_changed() -> TestRepo {
    let repo = TestRepo::new();
    let other = repo.clone_second();
    other.write("README.md", b"theirs\n");
    other.write("new.txt", b"new\n");
    other.git(&["add", "-A"]);
    other.git(&["commit", "-qm", "from the server"]);
    other.git(&["push", "-q", "origin", "main"]);
    repo.write("README.md", b"mine\n");
    repo.git(&["commit", "-qam", "from here"]);
    ok(&repo, &["fetch"]);
    repo
}

#[test]
fn a_combine_is_shown_first_and_wants_a_version_for_each_file() {
    let repo = both_changed();
    let read = |name: &str| std::fs::read(repo.work.path().join(name)).unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]);
    let plan = ok(&repo, &["combine"]);
    assert_eq!(plan["commit"], Value::Null);
    assert_eq!(
        (&plan["oursCount"], &plan["theirsCount"]),
        (&1.into(), &1.into())
    );
    assert_eq!(plan["commits"][0]["summary"], "from the server");
    assert_eq!(plan["both"][0]["path"], "README.md");
    assert_eq!(plan["choosable"], true);
    let id = plan["theirs"].as_str().unwrap();

    fails(&repo, &["combine", "--write", id], 3, "conflicts");
    let absent = ["combine", "--mine", "new.txt"];
    fails(&repo, &absent, 2, "invalid_input");
    let twice = ["combine", "--mine", "README.md", "--theirs", "README.md"];
    fails(&repo, &twice, 2, "usage");
    let chosen = ok(&repo, &["combine", "--mine", "README.md"]);
    assert_eq!(strings(&chosen["files"]), ["new.txt"]);
    assert_eq!(chosen["both"].as_array().unwrap().len(), 0);
    // Not the commit that was shown, or too little of its id.
    for wrong in [head.trim(), &id[..3]] {
        let args = ["combine", "--mine", "README.md", "--write", wrong];
        fails(&repo, &args, 2, "invalid_input");
    }
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");

    let done = ok(
        &repo,
        &["combine", "--mine", "README.md", "--write", &id[..7]],
    );
    assert_eq!(done["commit"], repo.git(&["rev-parse", "HEAD"]).trim());
    assert_eq!(
        (read("README.md"), read("new.txt")),
        (b"mine\n".to_vec(), b"new\n".to_vec())
    );
    let parents = repo.git(&["log", "-1", "--format=%P"]);
    assert_eq!(parents.trim(), format!("{} {id}", head.trim()));
    // Nothing went to the server.
    assert_eq!(repo.git(&["rev-parse", "origin/main"]).trim(), id);
}

#[test]
fn a_combine_brings_in_another_branch() {
    let repo = TestRepo::new();
    repo.git(&["switch", "-q", "-c", "side"]);
    repo.write("side.txt", b"side\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-qm", "side"]);
    repo.git(&["switch", "-q", "main"]);
    repo.commit_at("mine", 1_700_000_000);
    let plan = ok(&repo, &["combine", "--from", "side"]);
    assert_eq!(
        (&plan["from"], &plan["files"][0]),
        (&"side".into(), &"side.txt".into())
    );
    let id = plan["theirs"].as_str().unwrap();
    ok(&repo, &["combine", "--from", "side", "--write", id]);
    assert!(repo.work.path().join("side.txt").exists());
    fails(&repo, &["combine", "--from", "side"], 2, "invalid_input");
}

#[test]
fn a_tag_is_made_listed_sent_and_deleted() {
    let repo = TestRepo::new();
    let old = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.commit_at("next", 1_700_000_000);
    ok(&repo, &["tag", "create", "v1", "--at", &old]);
    ok(&repo, &["tag", "create", "v2", "-m", "Second"]);
    let list = ok(&repo, &["tags"]);
    assert_eq!(
        (&list["total"], &list["truncated"]),
        (&2.into(), &false.into())
    );
    let v1 = list["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "v1");
    assert_eq!(v1.unwrap()["commit"], old);
    assert_eq!(ok(&repo, &["tags", "--limit", "1"])["truncated"], true);
    fails(&repo, &["tag", "create", "v1"], 2, "invalid_input");
    fails(&repo, &["tag", "push", "v2"], 2, "invalid_input");
    ok(&repo, &["tag", "push", "v1"]);
    fails(&repo, &["tag", "delete", "v1"], 2, "invalid_input");
    ok(&repo, &["tag", "delete", "v2"]);
    assert_eq!(ok(&repo, &["tags"])["total"], 1);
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
        &["show"],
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
    assert_eq!(ok(&repo, &["log"])["total"], 0);
    fails(&repo, &["show"], 1, "no_commits");
    fails(&repo, &["branch", "create", "other"], 1, "no_commits");
}

/// "Commit something first" would start a history that can never be pulled.
#[test]
fn a_clone_of_a_repository_that_was_empty_can_pull() {
    let repo = TestRepo::new();
    let tip = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
    repo.git(&["update-ref", "-d", "refs/heads/main"]);
    repo.git(&["rm", "-rq", "--cached", "."]);
    std::fs::remove_file(repo.work.path().join("README.md")).unwrap();
    let (_, doc) = run(&repo, &["push"]);
    assert_eq!(doc["error"]["code"], "no_commits");
    assert!(
        doc["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("barrage pull")
    );

    let pulled = ok(&repo, &["pull"]);
    assert_eq!(pulled["branch"], "main");
    assert_eq!(
        (&pulled["before"], &pulled["after"]),
        (&Value::Null, &tip.into())
    );
    assert!(repo.work.path().join("README.md").exists());
}

/// Without its filter git stores the asset itself, and says nothing.
#[test]
fn doctor_sees_that_git_lfs_was_never_set_up() {
    let repo = TestRepo::new();
    let lfs = || {
        let report = ok(&repo, &["doctor"]);
        let checks = report["checks"].as_array().unwrap().clone();
        checks.into_iter().find(|c| c["name"] == "git-lfs").unwrap()
    };
    let missing = lfs();
    assert_eq!(missing["state"], "failed", "{missing}");
    assert!(
        missing["hint"]
            .as_str()
            .unwrap()
            .contains("git lfs install")
    );
    repo.git(&["lfs", "install", "--skip-repo"]);
    assert_eq!(lfs()["state"], "ok");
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

// Unreal is not opened here, and the engines of this computer are not read:
// `barrage-unreal` tests that with engines of its own.
#[test]
fn compare_writes_both_versions_or_says_why_there_are_not_two() {
    let repo = with_rules();
    let hero = "Content/Hero.uasset";
    repo.write(hero, b"new hero");
    repo.write("notes.txt", b"text");
    let read = |file: &Value| std::fs::read(file.as_str().unwrap()).unwrap();
    // The way people type it.
    let files = ok(&repo, &["compare", "content/hero.uasset"]);
    assert_eq!(read(&files["before"]), b"hero");
    assert_eq!(read(&files["after"]), b"new hero");
    fails(&repo, &["compare", hero, "--staged"], 1, "one_version");
    repo.git(&["commit", "-qam", "second"]);
    let files = ok(&repo, &["compare", hero, "--commit", "HEAD"]);
    assert_eq!(read(&files["before"]), b"hero");
    assert_eq!(read(&files["after"]), b"new hero");
    let status = ok(&repo, &["status"]);
    assert_eq!(status["total"], 1, "{status}");

    fails(&repo, &["compare", "notes.txt"], 2, "usage");
    let other = ["compare", "Other.uasset", "--commit", "HEAD"];
    fails(&repo, &other, 1, "path_not_found");
    let both = ["compare", hero, "--staged", "--commit", "HEAD"];
    fails(&repo, &both, 2, "usage");
    // Without --json it is for Unreal, and there is no project.
    let out = finish(command(&repo, &["compare", hero]));
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(".uproject"), "{said}");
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

// ---- repository files ---------------------------------------------------

#[test]
fn a_new_gitignore_is_shown_first_and_written_only_with_write() {
    let repo = TestRepo::new();
    repo.write("Game/Game.uproject", b"{}");
    repo.write("Game/Saved/Log.txt", b"log");
    let file = repo.work.path().join(".gitignore");
    let found = |name: &str| {
        let list = ok(&repo, &["files", "list"]);
        assert_eq!(strings(&list["unrealProjects"]), ["Game"]);
        let files = list["files"].as_array().unwrap();
        files.iter().find(|f| f["name"] == name).unwrap()["state"].clone()
    };
    assert_eq!(found(".gitignore"), "missing");

    let shown = ok(&repo, &["files", "create", ".gitignore"]);
    assert_eq!(
        (&shown["kind"], &shown["written"]),
        (&"unreal".into(), &false.into())
    );
    assert_eq!(
        strings(&shown["hides"]["hidden"]["paths"]),
        ["Game/Saved/Log.txt"]
    );
    assert!(!file.exists());

    let written = ok(&repo, &["files", "create", ".gitignore", "--write"]);
    assert_eq!(written["text"], shown["text"]);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        shown["text"].as_str().unwrap()
    );
    assert_eq!(found(".gitignore"), "found");
    let status = ok(&repo, &["status"]);
    let of = |path: &str| {
        status["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path)
    };
    assert!(of(".gitignore").unwrap()["staged"].is_null());
    assert!(of("Game/Saved/Log.txt").is_none());

    // Neither shown nor written over one that is there.
    std::fs::write(&file, "mine\n").unwrap();
    for args in [
        &["files", "create", ".gitignore"][..],
        &["files", "create", ".gitignore", "--write"],
    ] {
        fails(&repo, args, 3, "already_exists");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine\n");
}

#[test]
fn a_licence_is_not_among_the_files_to_create() {
    let repo = TestRepo::new();
    fails(
        &repo,
        &["files", "create", "LICENSE", "--write"],
        2,
        "usage",
    );
    let shown = ok(&repo, &["files", "create", ".gitattributes"]);
    assert!(shown["kind"].is_null() && shown["hides"].is_null());
}

#[test]
fn rules_are_explained_and_tried_without_writing() {
    let repo = TestRepo::new();
    repo.write("kept.log", b"1");
    repo.git(&["add", "kept.log"]);
    repo.git(&["commit", "-m", "log"]);
    repo.write("new.log", b"2");

    let tried = ok(&repo, &["try-rule", "*.log"]);
    assert_eq!(strings(&tried["hidden"]["paths"]), ["new.log"]);
    assert_eq!(strings(&tried["tracked"]["paths"]), ["kept.log"]);
    assert_eq!(
        text(&repo, &["try-rule", "/nothing/"]).trim(),
        "`/nothing/` meets no file"
    );
    fails(&repo, &["try-rule", "!*.log"], 2, "invalid_input");
    assert!(ok(&repo, &["why", "new.log"])["rule"].is_null());

    repo.write(".gitignore", b"# logs\n*.log\n");
    let why = ok(&repo, &["why", "new.log"]);
    assert_eq!(why["tracked"], false);
    let rule = &why["rule"];
    assert_eq!(
        (&rule["source"], &rule["line"]),
        (&".gitignore".into(), &2.into())
    );
    assert_eq!(
        (&rule["pattern"], &rule["ignores"]),
        (&"*.log".into(), &true.into())
    );
    assert_eq!(ok(&repo, &["why", "kept.log"])["tracked"], true);
    let list = ok(&repo, &["files", "list"]);
    assert_eq!(strings(&list["trackedIgnored"]["paths"]), ["kept.log"]);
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

// ---- what a stopped switch or pull leaves, however it stopped -------------

/// A filter that takes long enough to stop git in the middle.
const SLOW: &str = "sh -c 'echo > .git/started; sleep 20; cat'";

/// Starts `args` in a [`with_filter`] repository and kills it half way.
fn killed_half_way(args: &[&str]) -> TestRepo {
    let repo = with_filter(SLOW);
    repo.git(&["push", "origin", "side:main"]);
    let mut child = command(&repo, args).spawn().unwrap();
    wait_for(&repo.work.path().join(".git/started"));
    child.kill().unwrap();
    child.wait().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    repo
}

fn unlock(repo: &TestRepo) {
    let _ = std::fs::remove_file(repo.work.path().join(".git/index.lock"));
}

fn file<'a>(files: &'a Value, path: &str) -> &'a Value {
    let found = files
        .as_array()
        .and_then(|l| l.iter().find(|f| f["path"] == path));
    found.unwrap_or_else(|| panic!("{path} is not in {files}"))
}

fn text(repo: &TestRepo, args: &[&str]) -> String {
    let out = finish(command(repo, args));
    String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned()
}

#[test]
fn a_half_written_file_is_never_taken_for_an_own_edit() {
    for args in [&["switch", "side"][..], &["pull"]] {
        let repo = killed_half_way(args);
        unlock(&repo);
        // What git leaves when it dies while it writes: a part.
        repo.write("a.txt", b"si");
        repo.write("d/03.txt", b"s");
        repo.write("own.txt", b"mine");
        let s = ok(&repo, &["status"]);
        let files = &s["unfinished"]["files"];
        assert_eq!(file(files, "a.txt")["state"], "unknown");
        assert_eq!(file(files, "d/03.txt")["state"], "unknown");
        assert_eq!(file(files, "d/03.txt")["isNew"], true);
        assert!(!files.to_string().contains("own.txt"));
        assert!(text(&repo, &["status"]).contains("a.txt (look at it first)"));
        let (_, doc) = run(&repo, args);
        assert_eq!(doc["error"]["code"], "partly_updated", "{doc}");
        assert_eq!(file(&doc["error"]["files"], "a.txt")["state"], "unknown");

        // Staged after all, it is still named, and once more on the commit.
        let staged = ok(&repo, &["stage", "--all"]);
        assert_eq!(file(&staged["leftOver"], "a.txt")["staged"], true);
        assert_eq!(file(&staged["leftOver"], "d/03.txt")["state"], "unknown");
        assert!(!staged["leftOver"].to_string().contains("own.txt"));
        let (exit, doc) = run(&repo, &["commit", "-m", "x"]);
        let error = &doc["error"];
        assert_eq!((exit, &error["code"]), (3, &"left_over_staged".into()));
        assert_eq!(file(&error["files"], "a.txt")["state"], "unknown");
        ok(&repo, &["commit", "-m", "x", "--with-left-over"]);
        assert!(ok(&repo, &["status"])["unfinished"].is_null());
    }
}

/// Staged, git takes the rest of a killed pull for its own result.
#[test]
fn a_pull_does_not_hide_that_the_one_before_was_killed() {
    let repo = killed_half_way(&["pull"]);
    unlock(&repo);
    // What git did not get to write is taken from the server's version.
    repo.git(&["config", "filter.f.smudge", "cat"]);
    repo.git(&["config", "filter.f.clean", "cat"]);
    repo.git(&["restore", "--source=side", "--", "."]);
    ok(&repo, &["stage", "--all"]);
    std::fs::remove_file(repo.work.path().join("d/03.txt")).unwrap();
    let (exit, doc) = run(&repo, &["pull"]);
    let error = &doc["error"];
    assert_eq!(
        (exit, &error["code"]),
        (3, &"partly_updated".into()),
        "{doc}"
    );
    assert_eq!(file(&error["files"], "d/03.txt")["state"], "missing");

    follow_the_advice(&repo, &error["files"]);
    ok(&repo, &["pull"]);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[test]
fn an_edit_made_after_the_stop_was_seen_is_the_persons_own() {
    let repo = killed_half_way(&["switch", "side"]);
    unlock(&repo);
    repo.write("a.txt", b"si");
    ok(&repo, &["status"]);
    repo.write("a.txt", b"my own edit\n");
    let s = ok(&repo, &["status"]);
    assert!(!s["unfinished"].to_string().contains("a.txt"), "{s}");
}

#[test]
fn the_lock_of_a_killed_pull_is_named_before_the_files_it_left() {
    let repo = killed_half_way(&["pull"]);
    assert!(repo.work.path().join(".git/index.lock").exists());
    // While it is there, none of the steps for the files works.
    fails(&repo, &["pull"], 1, "index_locked");
    unlock(&repo);
    fails(&repo, &["pull"], 3, "partly_updated");
}

#[test]
fn a_lock_a_killed_git_left_is_named() {
    let repo = killed_half_way(&["switch", "side"]);
    assert!(repo.work.path().join(".git/index.lock").exists());
    let s = ok(&repo, &["status"]);
    assert_eq!(s["unfinished"]["indexLockLeft"], true, "{s}");
    assert_eq!(
        file(&s["unfinished"]["files"], "a.txt")["state"],
        "incoming"
    );
    assert!(text(&repo, &["status"]).contains("index.lock"));
    // Commands that fail because of it do not make it forgotten. This switch
    // finds no tracked file changed, only half of a new one.
    repo.write("a.txt", b"main\n");
    repo.write("d/03.txt", b"s");
    fails(&repo, &["stage", "d/03.txt"], 1, "index_locked");
    fails(&repo, &["switch", "side"], 1, "index_locked");
    fails(&repo, &["pull"], 1, "index_locked");
    let s = ok(&repo, &["status"]);
    assert_eq!(s["unfinished"]["indexLockLeft"], true, "{s}");
    unlock(&repo);
    // Of all it left, only the half file is in the way.
    std::fs::remove_file(repo.work.path().join(".gitattributes")).unwrap();
    for entry in std::fs::read_dir(repo.work.path().join("d")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "03.txt" {
            std::fs::remove_file(entry.path()).unwrap();
        }
    }
    let s = ok(&repo, &["status"]);
    assert_eq!(s["unfinished"]["indexLockLeft"], false);
    assert_eq!(
        file(&s["unfinished"]["files"], "d/03.txt")["state"],
        "unknown"
    );
    // The switch names it, too, instead of advising to commit it.
    fails(&repo, &["switch", "side"], 3, "partly_updated");
}

/// Does for every file exactly what the advice says.
fn follow_the_advice(repo: &TestRepo, files: &Value) {
    for f in files.as_array().unwrap() {
        let path = f["path"].as_str().unwrap();
        if f["staged"] == true {
            ok(repo, &["unstage", path]);
        }
        if f["isNew"] == true {
            if f["state"] != "missing" {
                std::fs::remove_file(repo.work.path().join(path)).unwrap();
            }
        } else {
            repo.git(&["restore", "--", path]);
        }
    }
}

#[test]
fn the_advice_works_for_staged_leftovers() {
    let repo = with_filter("false");
    run(&repo, &["switch", "side"]);
    let staged = ok(&repo, &["stage", "a.txt", "d/00.txt"]);
    assert_eq!(file(&staged["leftOver"], "a.txt")["state"], "incoming");
    assert_eq!(file(&staged["leftOver"], "d/00.txt")["isNew"], true);
    assert!(text(&repo, &["stage", "d/01.txt"]).contains("not your change"));
    let shown = text(&repo, &["status"]);
    assert!(
        shown.contains("a.txt (unstage it, then restore it)"),
        "{shown}"
    );
    assert!(
        shown.contains("d/00.txt (unstage it, then delete it)"),
        "{shown}"
    );
    assert!(shown.contains("d/02.txt (delete it)"), "{shown}");
    let (_, doc) = run(&repo, &["switch", "side"]);
    let error = &doc["error"];
    assert!(error["hint"].as_str().unwrap().contains("barrage unstage"));
    follow_the_advice(&repo, &error["files"]);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    assert!(ok(&repo, &["status"])["unfinished"].is_null());
}

#[test]
fn a_staged_leftover_is_recognised_under_an_edit_on_the_disk() {
    let repo = with_filter("false");
    run(&repo, &["switch", "side"]);
    ok(&repo, &["stage", "a.txt"]);
    repo.write("a.txt", b"my own edit\n");
    let s = ok(&repo, &["status"]);
    let a = file(&s["unfinished"]["files"], "a.txt");
    assert_eq!(
        (&a["state"], &a["staged"]),
        (&"unknown".into(), &true.into())
    );
    let (_, doc) = run(&repo, &["commit", "-m", "x"]);
    assert_eq!(doc["error"]["code"], "left_over_staged", "{doc}");
    assert_eq!(doc["error"]["files"].as_array().unwrap().len(), 1);

    // The other way round, the commit takes only the person's own work.
    let repo = with_filter("false");
    run(&repo, &["switch", "side"]);
    repo.write("a.txt", b"my own edit\n");
    ok(&repo, &["stage", "a.txt"]);
    ok(&repo, &["commit", "-m", "x"]);
}

#[test]
fn plain_git_may_finish_the_job() {
    let repo = with_filter("false");
    run(&repo, &["switch", "side"]);
    repo.git(&["config", "filter.f.smudge", "cat"]);
    repo.git(&["config", "filter.f.clean", "cat"]);
    repo.git(&["clean", "-fdq"]);
    repo.git(&["switch", "-f", "side"]);
    assert!(ok(&repo, &["status"])["unfinished"].is_null());
    assert!(!repo.work.path().join(".git/barrage-unfinished").exists());
    // Going back to the old content is a decision now, not a leftover.
    repo.write("a.txt", b"main\n");
    assert!(ok(&repo, &["status"])["unfinished"].is_null());
}

#[test]
fn a_useless_record_does_no_harm() {
    let repo = with_filter("cat");
    let head = repo.git(&["rev-parse", "HEAD"]);
    let gone = "1".repeat(40);
    repo.write("a.txt", b"edit\n");
    for (from, to) in [
        (head.trim(), gone.as_str()),
        (&gone, head.trim()),
        ("--output=pwned", head.trim()),
        (head.trim(), "--output=pwned"),
        ("HEAD", "side"),
    ] {
        let record = format!("barrage unfinished 1\0switch\0{from}\0{to}");
        std::fs::write(repo.work.path().join(".git/barrage-unfinished"), record).unwrap();
        let s = ok(&repo, &["status"]);
        assert!(s["unfinished"].is_null(), "{from} {to}: {s}");
        assert!(!repo.work.path().join("pwned").exists());
        ok(&repo, &["stage", "a.txt"]);
        ok(&repo, &["unstage", "a.txt"]);
    }
    // Ids git has, but not of commits: that is said, and nothing fails.
    let blob = repo.git(&["rev-parse", "HEAD:a.txt"]);
    let record = format!("barrage unfinished 1\0switch\0{0}\0{0}", blob.trim());
    std::fs::write(repo.work.path().join(".git/barrage-unfinished"), record).unwrap();
    let s = ok(&repo, &["status"]);
    assert!(s["unfinished"].is_null() && s["unfinishedError"].is_string());
    ok(&repo, &["stage", "a.txt"]);
    // Whether the commit takes leftovers cannot be told, so it waits for a yes.
    fails(&repo, &["commit", "-m", "x"], 1, "process");
    ok(&repo, &["commit", "-m", "x", "--with-left-over"]);
}

#[test]
fn nobody_is_told_to_commit_or_stash_leftovers() {
    let repo = with_filter("false");
    repo.git(&["push", "origin", "side:main"]);
    run(&repo, &["pull"]);
    let (_, doc) = run(&repo, &["pull"]);
    assert_eq!(doc["error"]["code"], "partly_updated", "{doc}");
    let said = doc["error"]["message"].as_str().unwrap().to_lowercase();
    for wrong in ["stash", "commit your changes", "move or remove"] {
        assert!(!said.contains(wrong), "{said}");
    }
}

// ---- killing barrage in every way -----------------------------------------

/// A copy with a name of its own, so that it can be killed by name; with the
/// guard, as installed, or alone in its folder.
#[cfg(windows)]
struct Copied {
    dir: tempfile::TempDir,
    name: String,
}

#[cfg(windows)]
impl Copied {
    fn new(with_guard: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let unique = dir.path().file_name().unwrap().to_string_lossy();
        let name = format!("brg-{}.exe", unique.trim_start_matches('.'));
        let built = Path::new(env!("CARGO_BIN_EXE_barrage"));
        std::fs::copy(built, dir.path().join(&name)).unwrap();
        if with_guard {
            let guard = built.with_file_name("barrage-guard.exe");
            std::fs::copy(guard, dir.path().join("barrage-guard.exe")).unwrap();
        }
        Self { dir, name }
    }

    fn command(&self, repo: &TestRepo, args: &[&str]) -> Command {
        let like = command(repo, args);
        let mut c = Command::new(self.dir.path().join(&self.name));
        c.args(args)
            .current_dir(repo.work.path())
            .envs(like.get_envs().filter_map(|(k, v)| Some((k, v?))))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    /// Starts a commit whose hook runs for three seconds.
    fn commit(&self, repo: &TestRepo) -> std::process::Child {
        let started = repo.work.path().join(".git/started");
        let _ = std::fs::remove_file(&started);
        let child = self.command(repo, &["commit", "-m", "x"]).spawn().unwrap();
        wait_for(&started);
        child
    }
}

#[cfg(windows)]
impl Drop for Copied {
    fn drop(&mut self) {
        let _ = Command::new("taskkill")
            .args(["/F", "/IM", &self.name])
            .output();
    }
}

#[cfg(windows)]
fn with_slow_hook() -> TestRepo {
    let repo = TestRepo::new();
    pre_commit(&repo, "echo > .git/started; sleep 3");
    repo.write("a.txt", b"1");
    ok(&repo, &["stage", "a.txt"]);
    repo
}

#[cfg(windows)]
#[test]
fn killing_barrage_by_name_stops_git_every_time() {
    let repo = with_slow_hook();
    let before = repo.git(&["rev-parse", "HEAD"]);
    for with_guard in [false, true] {
        let copy = Copied::new(with_guard);
        for _ in 0..4 {
            let mut child = copy.commit(&repo);
            let killed = Command::new("taskkill")
                .args(["/F", "/IM", &copy.name])
                .output()
                .unwrap();
            assert!(killed.status.success());
            child.wait().unwrap();
            std::thread::sleep(Duration::from_secs(4));
            unlock(&repo);
            assert_eq!(repo.git(&["rev-parse", "HEAD"]), before, "{with_guard}");
        }
    }
}

#[cfg(windows)]
#[test]
fn killing_only_the_watcher_never_leaves_git_running_unwatched() {
    let repo = with_slow_hook();
    // Finding the watcher can take seconds, so the hook ends only when told to.
    pre_commit(
        &repo,
        "echo > .git/started; i=0; while [ ! -e .git/go ] && [ $i -lt 600 ]; do sleep 0.1; i=$((i+1)); done",
    );
    let before = repo.git(&["rev-parse", "HEAD"]);
    {
        let copy = Copied::new(true);
        let mut child = copy.commit(&repo);
        let script = format!(
            "Get-CimInstance Win32_Process -Filter 'ParentProcessId={}' | ? {{ $_.CommandLine -match 'barrage-supervise' }} | % {{ Stop-Process -Force -Id $_.ProcessId; $_.ProcessId }}",
            child.id()
        );
        let killed = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(!killed.stdout.is_empty(), "no watcher found");
        assert!(!child.wait().unwrap().success());
        // A git that is still running would commit now.
        repo.write(".git/go", b"");
        std::thread::sleep(Duration::from_secs(4));
        assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
    }
}

/// Without the guard git's file watcher ends with barrage. What must not happen
/// is that whoever reads the output waits for it.
#[cfg(windows)]
#[test]
fn a_barrage_without_its_guard_never_waits_for_a_background_program() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.fsmonitor", "true"]);
    // Far longer than the commands need on a slow disk, unless the test ends it.
    pre_commit(
        &repo,
        "(i=0; while [ ! -e .git/stop ] && [ $i -lt 600 ]; do sleep 1; i=$((i+1)); done) </dev/null >/dev/null 2>&1 &",
    );
    repo.write("a.txt", b"1");
    let copy = Copied::new(false);
    let start = Instant::now();
    for args in [&["stage", "a.txt"][..], &["commit", "-m", "x"], &["pull"]] {
        let mut c = copy.command(&repo, args);
        c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let out = finish(c);
        assert!(out.status.success(), "{args:?}");
    }
    let took = start.elapsed();
    repo.write(".git/stop", b"");
    assert!(took < Duration::from_secs(300), "it waited: {took:?}");
    let mut doctor = copy.command(&repo, &["doctor"]);
    doctor.stdout(Stdio::piped());
    let out = finish(doctor);
    assert!(String::from_utf8_lossy(&out.stdout).contains("barrage-guard"));
    repo.git(&["fsmonitor--daemon", "stop"]);
}
