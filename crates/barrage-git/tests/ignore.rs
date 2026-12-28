//! Ignore rules, against real git: git's own answer is the only right one.

mod support;

use barrage_core::RepoPath;
use barrage_git::{
    GitCli, GitError, IgnoreReason,
    standard::{
        IgnoreKind, StandardFile, UnrealChoice, add_rules, left_out_rules, missing_rules,
        suggestion, unreal_projects, unreal_rules,
    },
};
use support::TestRepo;
use tokio_util::sync::CancellationToken;

fn path(raw: &str) -> RepoPath {
    RepoPath::parse(raw).unwrap()
}

async fn why(cli: &GitCli, raw: &str) -> IgnoreReason {
    cli.why_ignored(&path(raw), &CancellationToken::new())
        .await
        .unwrap()
}

fn code<T: std::fmt::Debug>(result: Result<T, GitError>) -> &'static str {
    result.unwrap_err().kind().as_str()
}

/// `old.log` is in Git, and a later rule ignores it.
async fn with_ignored_file() -> (TestRepo, GitCli) {
    let repo = TestRepo::new();
    repo.write("old.log", b"old\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "a log"]);
    repo.write(".gitignore", b"*.log\n!keep.log\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "rules"]);
    repo.git(&["push"]);
    let cli = repo.cli().await;
    (repo, cli)
}

#[tokio::test]
async fn the_rule_that_decides_is_named_with_its_file_and_line() {
    let (repo, cli) = with_ignored_file().await;
    repo.write("Sub/.gitignore", b"# own\n/cache/\n");
    repo.write("Sub/cache/x", b"x");
    repo.write("new.log", b"x");
    let new = why(&cli, "new.log").await;
    let rule = new.rule.unwrap();
    assert_eq!((rule.source.as_str(), rule.line), (".gitignore", 1));
    assert!(rule.ignores() && !new.tracked);
    let nested = why(&cli, "Sub/cache/x").await.rule.unwrap();
    assert_eq!(
        (nested.source.as_str(), nested.line, nested.pattern.as_str()),
        ("Sub/.gitignore", 2, "/cache/")
    );
}

#[tokio::test]
async fn a_rule_that_keeps_a_file_is_not_taken_for_one_that_hides_it() {
    let (_repo, cli) = with_ignored_file().await;
    let rule = why(&cli, "keep.log").await.rule.unwrap();
    assert_eq!(rule.pattern, "!keep.log");
    assert!(!rule.ignores());
    assert_eq!(why(&cli, "README.md").await.rule, None);
}

#[tokio::test]
async fn a_tracked_file_is_said_to_be_tracked_although_a_rule_matches() {
    let (_repo, cli) = with_ignored_file().await;
    let old = why(&cli, "old.log").await;
    assert!(old.tracked && old.rule.unwrap().ignores());
}

#[tokio::test]
async fn trying_a_rule_shows_what_it_hides_and_writes_nothing() {
    let (repo, cli) = with_ignored_file().await;
    repo.write("Saved/a", b"x");
    repo.write("Content/Saved/b", b"x");
    let before = repo.git(&["status", "--porcelain", "--untracked-files=all"]);
    let cancel = CancellationToken::new();
    let anchored = cli.try_rule("/Saved/", &cancel).await.unwrap();
    assert_eq!(anchored.hidden, ["Saved/a"]);
    let bare = cli.try_rule("Saved/", &cancel).await.unwrap();
    assert_eq!(bare.hidden, ["Content/Saved/b", "Saved/a"]);
    let held = cli.try_rule("*.md", &cancel).await.unwrap();
    assert!(held.hidden.is_empty());
    assert_eq!(held.tracked, ["README.md"]);
    assert_eq!(
        repo.git(&["status", "--porcelain", "--untracked-files=all"]),
        before
    );
}

#[tokio::test]
async fn trying_a_whole_text_reads_it_like_a_gitignore() {
    let (repo, cli) = with_ignored_file().await;
    repo.write("a.tmp", b"x");
    repo.write("مهم.tmp", b"x");
    let text = "# note\r\n*.tmp\r\n!مهم.tmp\r\n*.md\r\n";
    let met = cli
        .try_rules(text, &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(met.hidden, ["a.tmp"]);
    assert_eq!(met.tracked, ["README.md"]);
}

#[tokio::test]
async fn a_line_that_hides_nothing_by_itself_is_not_tried() {
    let (_repo, cli) = with_ignored_file().await;
    for rule in ["", "  ", "# note", "!keep.log", "a\nb"] {
        let tried = cli.try_rule(rule, &CancellationToken::new()).await;
        assert_eq!(code(tried), "invalid_input", "{rule:?}");
    }
}

#[tokio::test]
async fn the_unreal_rules_hide_what_unreal_makes_and_nothing_of_a_person() {
    let repo = TestRepo::new();
    let made = [
        "My Game/Saved/Logs/a.log",
        "My Game/Intermediate/b",
        "My Game/Binaries/Win64/c.dll",
        "My Game/Plugins/Tool/Intermediate/d",
        "My Game/DerivedDataCache/e",
        "My Game/Game.sln",
    ];
    let own = [
        "My Game/Game.uproject",
        "My Game/Content/Saved/Slot.uasset",
        "My Game/Content/Map_BuiltData.uasset",
        "My Game/Plugins/Tool/Binaries/Win64/Tool.dll",
        "Saved/notes.txt",
    ];
    for file in made.iter().chain(&own) {
        repo.write(file, b"x");
    }
    let root = repo.work.path();
    let rules = unreal_rules(&unreal_projects(root).unwrap(), UnrealChoice::default());
    repo.write(".gitignore", (rules.join("\n") + "\n").as_bytes());
    let cli = repo.cli().await;
    for file in made {
        assert!(why(&cli, file).await.rule.is_some(), "{file} is not hidden");
    }
    for file in own {
        assert_eq!(why(&cli, file).await.rule, None, "{file}");
    }
}

#[tokio::test]
async fn stop_tracking_keeps_the_file_here_and_unstage_takes_it_back() {
    let (repo, cli) = with_ignored_file().await;
    let cancel = CancellationToken::new();
    assert_eq!(cli.tracked_but_ignored(&cancel).await.unwrap(), ["old.log"]);
    let paths = [path("old.log")];
    cli.stop_tracking(&paths, &cancel).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "D  old.log\n");
    assert_eq!(
        std::fs::read(repo.work.path().join("old.log")).unwrap(),
        b"old\n"
    );
    cli.unstage(&paths, &cancel).await.unwrap();
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    assert_eq!(repo.git(&["ls-files", "old.log"]), "old.log\n");
}

/// What the person is told before it: a fact of git, not of this code.
#[tokio::test]
async fn a_pull_of_the_commit_removes_the_file_from_another_folder() {
    let (repo, cli) = with_ignored_file().await;
    let other = repo.clone_second();
    assert!(other.work.path().join("old.log").exists());
    cli.stop_tracking(&[path("old.log")], &CancellationToken::new())
        .await
        .unwrap();
    repo.git(&["commit", "-m", "stop tracking"]);
    repo.git(&["push"]);
    other.git(&["pull"]);
    assert!(!other.work.path().join("old.log").exists());
    assert!(repo.work.path().join("old.log").exists());
}

#[tokio::test]
async fn stop_tracking_refuses_a_file_that_no_rule_ignores() {
    let (repo, cli) = with_ignored_file().await;
    let paths = [path("old.log"), path("README.md")];
    let refused = cli.stop_tracking(&paths, &CancellationToken::new()).await;
    assert_eq!(code(refused), "invalid_input");
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

#[tokio::test]
async fn stop_tracking_does_not_lose_a_version_that_is_only_staged() {
    let (repo, cli) = with_ignored_file().await;
    repo.write("old.log", b"only staged\n");
    repo.git(&["add", "-f", "old.log"]);
    repo.write("old.log", b"newer on the disk\n");
    let refused = cli
        .stop_tracking(&[path("old.log")], &CancellationToken::new())
        .await;
    assert!(refused.is_err());
    assert_eq!(repo.git(&["show", ":old.log"]), "only staged\n");
}

#[tokio::test]
async fn stop_tracking_does_not_end_a_conflict() {
    let (repo, cli) = with_ignored_file().await;
    repo.git(&["checkout", "-b", "side"]);
    repo.write("old.log", b"side\n");
    repo.git(&["commit", "-am", "side"]);
    repo.git(&["checkout", "main"]);
    repo.write("old.log", b"main\n");
    repo.git(&["commit", "-am", "main"]);
    let merge = std::process::Command::new("git")
        .args(["merge", "side"])
        .current_dir(repo.work.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.home().join("gitconfig"))
        .output()
        .unwrap();
    assert!(!merge.status.success());
    let refused = cli
        .stop_tracking(&[path("old.log")], &CancellationToken::new())
        .await;
    assert_eq!(code(refused), "conflicts");
    assert!(
        repo.git(&["status", "--porcelain"])
            .starts_with("UU old.log")
    );
}

/// The usual rules of a Node project, as Gate writes them.
fn node_rules(repo: &TestRepo) -> (String, Vec<String>) {
    let text = suggestion(
        repo.work.path(),
        StandardFile::GitIgnore,
        IgnoreKind::Node,
        UnrealChoice::default(),
    )
    .unwrap()
    .unwrap();
    let rules = text
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    (text, rules)
}

#[test]
fn nothing_is_missing_right_after_gate_wrote_the_file() {
    let repo = TestRepo::new();
    let (text, rules) = node_rules(&repo);
    assert!(rules.contains(&"!.env.example".to_owned()));
    assert_eq!(missing_rules(text.as_bytes(), &rules), Vec::<String>::new());
}

/// The last line that fits wins in git, so a rule at the end can hide again
/// what a person took out.
#[tokio::test]
async fn added_rules_never_hide_what_the_person_keeps() {
    let repo = TestRepo::new();
    let (_, rules) = node_rules(&repo);
    let cli = repo.cli().await;
    // `.env.*` is needed after `.env` alone, and then the example once more.
    let pair: &[&str] = &[".env.*", "!.env.example"];
    for (own, offered) in [
        (".env*\n!.env.example\n", &[] as &[&str]),
        (".env\n!.env.example\n", pair),
        ("!.env.example\n.env\n", pair),
    ] {
        repo.write(".gitignore", own.as_bytes());
        let missing = missing_rules(own.as_bytes(), &rules);
        let about_env: Vec<&String> = missing.iter().filter(|r| r.contains(".env")).collect();
        assert_eq!(about_env, offered, "{own}");
        let added = add_rules(repo.work.path(), &missing).unwrap();
        assert_eq!(added.lines().count(), missing.len(), "{own}");
        let kept = why(&cli, ".env.example").await;
        assert!(kept.rule.is_none_or(|rule| !rule.ignores()), "{own}");
        for secret in [".env", ".env.local", ".env.production"] {
            let hidden = why(&cli, secret).await.rule;
            assert!(hidden.is_some_and(|rule| rule.ignores()), "{own} {secret}");
        }
        let now = std::fs::read(repo.work.path().join(".gitignore")).unwrap();
        assert_eq!(missing_rules(&now, &rules), Vec::<String>::new(), "{own}");
        // The same once more adds nothing.
        assert_eq!(add_rules(repo.work.path(), &missing).unwrap(), "", "{own}");
    }
}

#[test]
fn a_rule_that_would_undo_a_line_with_an_exclamation_mark_is_not_offered() {
    let offered =
        |before: &str, rule: &str| !missing_rules(before.as_bytes(), &[rule.to_owned()]).is_empty();
    for (own, rule) in [
        ("!/Game/Saved/", "/Game/Saved/"),
        ("!/Game/Saved/Keep/*.txt", "/Game/Saved/"),
        ("!Binaries/", "/Game/Binaries/"),
        ("!/Plugins/Door/Intermediate/", "/Plugins/**/Intermediate/"),
        ("!Tools.sln", "/*.sln"),
    ] {
        assert!(!offered(own, rule), "{own} and {rule}");
        assert_eq!(
            left_out_rules(own.as_bytes(), &[rule.to_owned()]),
            [(rule.to_owned(), own.to_owned())]
        );
    }
    for (own, rule) in [
        ("!/Game/Content/", "/Game/Saved/"),
        ("!keep.txt", "/Game/Saved/"),
        (".envelope*", ".env"),
        ("Game/Sav*/Old", "/Game/Saved/"),
        ("!.env", "!.env.example"),
    ] {
        assert!(offered(own, rule), "{own} and {rule}");
        assert!(left_out_rules(own.as_bytes(), &[rule.to_owned()]).is_empty());
    }
    // A rule that is there already is not left out.
    let own = "/Game/Saved/\n!/Game/Saved/Keep/\n";
    let rules = ["/Game/Saved/".to_owned()];
    assert!(left_out_rules(own.as_bytes(), &rules).is_empty());
}

#[tokio::test]
async fn finds_the_folders_that_git_does_not_keep() {
    let repo = TestRepo::new();
    let cli = repo.cli().await;
    let make = |folder: &str| std::fs::create_dir_all(repo.work.path().join(folder)).unwrap();
    repo.write("Content/a.txt", b"a\n");
    repo.write(".gitignore", b"Saved/\n");
    repo.git(&["add", "-A"]);
    repo.git(&["commit", "-m", "content"]);
    make("Content/Audio/Voice");
    make("Content/Boss");
    make("Saved/Logs");
    repo.write("New/file.txt", b"n\n");
    make("New/Empty");
    make("New/Saved");
    let mut found = cli.empty_folders(&CancellationToken::new()).await.unwrap();
    found.sort();
    assert_eq!(found, ["Content/Audio/Voice", "Content/Boss", "New/Empty"]);
}

#[tokio::test]
async fn ignored_files_are_counted_by_folder_and_assets_stand_out() {
    let repo = TestRepo::new();
    let (cli, cancel) = (repo.cli().await, CancellationToken::new());
    assert_eq!(cli.ignored_files(&cancel).await.unwrap().files, 0);

    repo.write(".gitignore", b"Saved/\n*.log\n");
    repo.write("Saved/a.sav", b"1");
    repo.write("Saved/Logs/b.log", b"1");
    repo.write("Docs/مذكرة.log", b"1");
    repo.write("Docs/kept.md", b"1");
    repo.write("Content/Saved/BP_Door.uasset", b"1");
    let found = cli.ignored_files(&cancel).await.unwrap();
    let rows: Vec<(&str, usize)> = found
        .rows
        .iter()
        .map(|r| (r.path.as_str(), r.files))
        .collect();
    assert_eq!(
        (found.files, found.row_count, found.assets),
        (4, 3, 1),
        "{rows:?}"
    );
    assert!(rows.contains(&("Saved/", 2)), "{rows:?}");
    assert!(rows.contains(&("Docs/مذكرة.log", 1)), "{rows:?}");
    // The folder with only ignored files can be named itself or by its parent.
    assert!(
        rows.iter()
            .any(|(p, n)| p.starts_with("Content/") && *n == 1),
        "{rows:?}"
    );
}
