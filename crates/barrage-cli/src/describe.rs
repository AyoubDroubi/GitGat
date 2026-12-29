//! `barrage describe`: the command definitions as data.

use clap::{Arg, ArgAction, Command, CommandFactory};
use serde::Serialize;

use crate::{
    args::{Access, Cli},
    codes::{Code, EXIT_CODES, Failure},
    output::{Reply, ascii_json, reply},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Description {
    name: String,
    version: String,
    about: String,
    output: Output,
    exit_codes: Vec<ExitCode>,
    /// Accepted by every command.
    global_arguments: Vec<Argument>,
    commands: Vec<CommandInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    errors: Vec<ErrorInfo>,
}

#[derive(Serialize)]
struct Output {
    success: &'static str,
    failure: &'static str,
    note: &'static str,
}

#[derive(Serialize)]
struct ExitCode {
    code: u8,
    meaning: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommandInfo {
    name: String,
    about: String,
    access: Option<Access>,
    /// Exactly one argument of each of these sets must be given.
    one_of: Vec<Vec<String>>,
    arguments: Vec<Argument>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Argument {
    name: String,
    /// `--limit`; `null` for a positional argument.
    long: Option<String>,
    short: Option<String>,
    /// `false` for a switch.
    takes_value: bool,
    required: bool,
    /// Several values may follow.
    multiple: bool,
    default: Option<String>,
    /// The only values allowed, when there is such a list.
    values: Vec<String>,
    help: String,
}

#[derive(Serialize)]
struct ErrorInfo {
    code: &'static str,
    exit: u8,
    hint: &'static str,
}

fn argument(arg: &Arg) -> Argument {
    let takes_value = arg.get_action().takes_values();
    let text = |values: Vec<String>| (!values.is_empty()).then(|| values.join(" "));
    Argument {
        name: arg.get_id().to_string(),
        long: arg.get_long().map(|l| format!("--{l}")),
        short: arg.get_short().map(|s| format!("-{s}")),
        takes_value,
        required: arg.is_required_set(),
        multiple: matches!(arg.get_action(), ArgAction::Append),
        default: takes_value
            .then(|| {
                text(
                    arg.get_default_values()
                        .iter()
                        .map(|v| v.to_string_lossy().into_owned())
                        .collect(),
                )
            })
            .flatten(),
        values: if takes_value {
            arg.get_possible_values()
                .iter()
                .map(|v| v.get_name().to_owned())
                .collect()
        } else {
            Vec::new()
        },
        help: arg.get_help().map(|h| h.to_string()).unwrap_or_default(),
    }
}

/// Every command that can be run; one that only groups others is not listed.
fn collect(command: &Command, prefix: &str, out: &mut Vec<CommandInfo>) {
    // What is not ready is hidden, and works for nobody yet.
    let shown = command.get_subcommands().filter(|sub| !sub.is_hide_set());
    for sub in shown {
        let name = format!("{prefix}{}", sub.get_name());
        if sub.has_subcommands() {
            collect(sub, &format!("{name} "), out);
        } else {
            out.push(CommandInfo {
                access: Access::of(&name),
                about: sub.get_about().map(|a| a.to_string()).unwrap_or_default(),
                one_of: sub
                    .get_groups()
                    .filter(|g| g.is_required_set())
                    .map(|g| g.get_args().map(|id| id.to_string()).collect())
                    .collect(),
                arguments: sub.get_arguments().map(argument).collect(),
                name,
            });
        }
    }
}

fn description() -> Description {
    let root = Cli::command();
    let mut commands = Vec::new();
    collect(&root, "", &mut commands);
    Description {
        name: root.get_name().to_owned(),
        version: root.get_version().unwrap_or_default().to_owned(),
        about: root.get_about().map(|a| a.to_string()).unwrap_or_default(),
        output: Output {
            success: r#"{"ok":true,"data":...}"#,
            failure: r#"{"ok":false,"error":{"code":"...","message":"...","hint":"..."}}"#,
            note: "With --json, stdout holds exactly one of these documents. An error about certain files also has `files`: a list of {path, state, isNew, staged}, where state is previous, incoming, missing, unknown, inUse or named.",
        },
        exit_codes: EXIT_CODES
            .iter()
            .map(|(code, meaning)| ExitCode {
                code: *code,
                meaning,
            })
            .collect(),
        global_arguments: root.get_arguments().map(argument).collect(),
        commands,
        errors: Code::all()
            .filter(|c| !c.is_hidden())
            .map(|c| ErrorInfo {
                code: c.as_str(),
                exit: c.exit(),
                hint: c.hint(),
            })
            .collect(),
    }
}

/// JSON with and without `--json`; the flag only adds the envelope. Everything,
/// or only the command with this name, or the ones it groups.
pub fn describe(command: &[String]) -> Result<Box<dyn Reply>, Failure> {
    let mut description = description();
    if !command.is_empty() {
        let name = command.join(" ");
        let group = format!("{name} ");
        description
            .commands
            .retain(|c| c.name == name || c.name.starts_with(&group));
        if description.commands.is_empty() {
            let message = format!("there is no command `{name}`");
            return Err(Failure::new(Code::Usage, message));
        }
        description.errors.clear();
    }
    Ok(reply(description, |d| {
        ascii_json(d)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_definitions_are_valid_and_fully_described() {
        Cli::command().debug_assert();
        let d = description();
        for c in &d.commands {
            assert!(c.access.is_some(), "`{}` has no access level", c.name);
            assert!(!c.about.is_empty(), "`{}` has no description", c.name);
            for a in &c.arguments {
                assert!(!a.help.is_empty(), "`{}` {} has no help", c.name, a.name);
            }
        }
        let names: Vec<&str> = d.commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "status",
                "assets",
                "diff",
                "compare",
                "log",
                "show",
                "branches",
                "rules",
                "files list",
                "files create",
                "why",
                "try-rule",
                "stage",
                "unstage",
                "commit",
                "undo-commit",
                "revert",
                "resolve",
                "switch",
                "branch create",
                "branch delete",
                "tags",
                "tag create",
                "tag push",
                "tag delete",
                "fetch",
                "pull",
                "combine",
                "push",
                "doctor",
                "describe",
                "skill",
            ]
        );
    }
}
