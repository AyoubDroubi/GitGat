//! What teaches an AI agent to use `barrage`.

#[path = "../../barrage-git/tests/support/mod.rs"]
mod support;

use std::{path::Path, process::Command};

use serde_json::Value;
use support::TestRepo;

/// Runs `barrage --json` in `dir`, with Claude Code's settings in `config`.
fn barrage(dir: &Path, config: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_barrage"))
        .arg("--json")
        .args(args)
        .current_dir(dir)
        .env("CLAUDE_CONFIG_DIR", config)
        .output()
        .unwrap();
    let doc = serde_json::from_slice(&out.stdout).unwrap();
    (out.status.code().unwrap(), doc)
}

#[test]
fn the_skill_is_installed_and_removed_without_touching_anything_else() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("claude");
    let skills = config.join("skills");
    std::fs::create_dir_all(&skills).unwrap();
    std::fs::write(skills.join("other.md"), "other").unwrap();
    let file = skills.join("barrage-gate").join("SKILL.md");
    // No repository is needed.
    let skill = |args: &[&str]| {
        let args = [&["skill"], args].concat();
        let (exit, mut doc) = barrage(dir.path(), &config, &args);
        assert_eq!(exit, 0, "{doc}");
        doc["data"].take()
    };

    let shown = skill(&[]);
    assert_eq!(shown["installed"], false);
    assert!(!file.exists(), "showing it installs nothing");
    let text = shown["text"].as_str().unwrap();

    let installed = skill(&["--install"]);
    assert_eq!(installed["file"], file.to_str().unwrap());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    // A newer version replaces what an older one wrote.
    std::fs::write(&file, "old").unwrap();
    skill(&["--install"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    assert_eq!(skill(&[])["installed"], true);

    assert_eq!(skill(&["--remove"])["removed"], true);
    assert!(!file.parent().unwrap().exists());
    assert_eq!(skill(&["--remove"])["removed"], false);
    assert!(skills.join("other.md").exists());

    let (exit, _) = barrage(dir.path(), &config, &["skill", "--install", "--remove"]);
    assert_eq!(exit, 2);
}

/// A folder that holds more than the skill is somebody's.
#[test]
fn removing_the_skill_keeps_other_files_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    barrage(dir.path(), dir.path(), &["skill", "--install"]);
    let mine = dir.path().join("skills/barrage-gate/mine.md");
    std::fs::write(&mine, "mine").unwrap();
    let (exit, doc) = barrage(dir.path(), dir.path(), &["skill", "--remove"]);
    assert_eq!((exit, &doc["data"]["removed"]), (0, &true.into()));
    assert!(mine.exists());
}

/// A skill that names a command or an option that is gone teaches mistakes.
#[test]
fn the_skill_names_only_what_exists() {
    let dir = tempfile::tempdir().unwrap();
    let ask = |args: &[&str]| barrage(dir.path(), dir.path(), args).1["data"].take();
    let text = ask(&["skill"])["text"].as_str().unwrap().to_owned();
    let described = ask(&["describe"]);
    assert!(text.starts_with("---\nname: barrage-gate\ndescription: "));
    assert!(text.contains(described["version"].as_str().unwrap()));

    let commands = described["commands"].as_array().unwrap();
    let names: Vec<&str> = commands
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let used: Vec<&str> = text
        .split("barrage ")
        .skip(1)
        .map(|rest| rest.split(['\n', '`', '|']).next().unwrap().trim())
        .filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()))
        .collect();
    assert!(used.len() > 15, "{used:?}");
    for line in used {
        assert!(
            names
                .iter()
                .any(|name| line == *name || line.starts_with(&format!("{name} "))),
            "`barrage {line}`"
        );
    }
    let options = commands
        .iter()
        .flat_map(|c| c["arguments"].as_array().unwrap())
        .chain(described["globalArguments"].as_array().unwrap())
        .filter_map(|a| a["long"].as_str());
    let options: Vec<&str> = options.collect();
    for option in text
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|w| w.starts_with("--") && w.len() > 3)
    {
        assert!(options.contains(&option), "{option}");
    }
    let errors = described["errors"].as_array().unwrap();
    for named in text.split('`').skip(1).step_by(2) {
        if named.contains('_') {
            assert!(errors.iter().any(|e| e["code"] == named), "{named}");
        }
    }
}

/// The README and the skill are how a person or an agent learns that a command is there.
#[test]
fn the_readme_and_the_skill_name_every_command() {
    let dir = tempfile::tempdir().unwrap();
    let ask = |args: &[&str]| barrage(dir.path(), dir.path(), args).1["data"].take();
    let skill = ask(&["skill"])["text"].as_str().unwrap().to_owned();
    let readme = include_str!("../../../README.md");
    // The block that lists them: groups between bars, some with a note after them.
    let list = readme.split("\nbarrage status | ").nth(1).unwrap();
    let list = format!("status | {}", list.split("```").next().unwrap());
    let listed: Vec<&str> = list
        .split(['|', '\n'])
        .map(|part| part.trim().trim_start_matches("barrage "))
        .collect();
    for command in ask(&["describe"])["commands"].as_array().unwrap() {
        let name = command["name"].as_str().unwrap();
        // `branch create` stands there as `branch`.
        let first = name.split(' ').next().unwrap();
        assert!(
            listed.iter().any(|l| l.split(' ').next() == Some(first)),
            "README: {name}"
        );
        // The skill need not explain itself.
        if first != "skill" {
            assert!(skill.contains(&format!("barrage {name}")), "skill: {name}");
        }
    }
}

#[test]
fn describe_tells_about_one_command() {
    let dir = tempfile::tempdir().unwrap();
    let names = |args: &[&str]| {
        let (exit, doc) = barrage(dir.path(), dir.path(), args);
        assert_eq!(exit, 0, "{doc}");
        let commands = doc["data"]["commands"].as_array().unwrap().clone();
        let names = commands
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(names(&["describe", "commit"]), ["commit"]);
    assert_eq!(
        names(&["describe", "branch"]),
        ["branch create", "branch delete"]
    );
    assert_eq!(names(&["describe", "branch", "delete"]), ["branch delete"]);
    let (exit, doc) = barrage(dir.path(), dir.path(), &["describe", "lock"]);
    assert_eq!((exit, &doc["error"]["code"]), (2, &"usage".into()));
}

#[test]
fn log_gives_the_time_as_a_date_too() {
    let repo = TestRepo::new();
    let (_, doc) = barrage(repo.work.path(), repo.home(), &["log"]);
    let commit = &doc["data"]["commits"][0];
    let seconds = repo.git(&["log", "-1", "--format=%ct"]);
    assert_eq!(commit["time"].to_string(), seconds.trim());
    let date = commit["date"].as_str().unwrap();
    let date = chrono::DateTime::parse_from_rfc3339(date).unwrap();
    assert_eq!(date.timestamp().to_string(), seconds.trim());
}
