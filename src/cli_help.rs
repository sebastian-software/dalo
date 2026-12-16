//! Top-level CLI help layout and command grouping.
//!
//! `dalo -h` shows a short, task-oriented subset of everyday commands so first-time
//! and daily users can scan the screen in seconds. `dalo --help` renders the full
//! grouped command list covering every visible top-level command.

use std::collections::BTreeSet;

/// The `-h` epilogue.
pub(crate) const AFTER_SHORT_HELP: &str = "Run dalo --help for all commands.\n\nStart:    dalo                      creates ~/.dalo on first use and shows the next step\n          dalo target link <agent>  ->  dalo source add <id> <git-url>  ->  dalo sync\nSandbox:  export DALO_STORE=\"$(mktemp -d)/store\"; dalo init; dalo target link generic <path>\nMore:     dalo --help, dalo next, dalo doctor";

/// The `--help` epilogue.
///
/// It is a named constant so `target::link_hint_should_name_every_builtin`
/// can assert that its quickstart names every built-in target.
pub const AFTER_LONG_HELP: &str = "Mental model:\n  store   local database under ~/.dalo, or --store PATH\n  source  Git-backed skill collection, including the built-in local source\n  sync    refreshes clean tracking sources, resolves approved skills, and links them into targets\n\nQuickstart:\n  1. dalo   (creates the store on first use; run dalo init for a sandbox or a project)\n  2. dalo target link <codex|claude|cursor|openclaw|hermes|opencode|antigravity|generic> [path]\n  3. Choose a skill path:\n     team:     dalo source add <id> <git-url-or-path>\n     local:    create <store>/local/skills/<name>/SKILL.md\n     existing: dalo adopt <skill>\n  4. dalo sync\n\nSafe sandbox:\n  export DALO_STORE=\"$(mktemp -d)/store\"\n  dalo init\n  dalo target link generic \"$(mktemp -d)/skills\"";

/// Everyday commands shown by short help (`dalo -h`), grouped by task.
///
/// Niche and administrative commands stay invocable and appear in `dalo --help`
/// through [`COMMAND_GROUPS`].
pub(crate) const SHORT_COMMAND_GROUPS: &[(&str, &[&str])] = &[
    ("Get started", &["init", "target", "source"]),
    ("Everyday", &["status", "sync", "next", "doctor"]),
    (
        "Review and customize",
        &["approve", "audit", "adopt", "plugin", "instructions", "mcp"],
    ),
];

/// Top-level commands in the order `dalo --help` lists them, grouped by purpose.
///
/// Every visible command belongs to exactly one group. The unit test
/// `help_groups_should_place_every_visible_command_once` fails the build when a
/// new command is left out.
pub(crate) const COMMAND_GROUPS: &[(&str, &[&str])] = &[
    ("Everyday", &["status", "sync", "next", "doctor"]),
    (
        "Agent stack",
        &[
            "plugin",
            "instructions",
            "hook",
            "agent",
            "mcp",
            "plan",
            "tool",
            "binary",
        ],
    ),
    ("Trust", &["approve", "audit", "adopt", "resolve"]),
    (
        "Setup",
        &["init", "target", "source", "assistant", "migrate-v2"],
    ),
    (
        "Team and projects",
        &["team", "promote", "project", "install", "migrate"],
    ),
    (
        "Automation & settings",
        &["autosync", "completions", "telemetry"],
    ),
];

/// Attach short (`-h`) and full (`--help`) grouped command templates to the root command.
pub(crate) fn apply_help(mut command: clap::Command) -> clap::Command {
    let short_commands = short_commands_help(&command);
    let long_commands = grouped_commands_help(&command);
    command = command
        .before_help(short_commands)
        .before_long_help(long_commands)
        .help_template(help_template());
    command
}

/// Render the slim task-oriented command list for `dalo -h`.
pub(crate) fn short_commands_help(command: &clap::Command) -> String {
    render_command_groups(command, SHORT_COMMAND_GROUPS, false)
}

/// Render the full top-level command list from the live subcommands, grouped by `COMMAND_GROUPS`.
///
/// A visible command that no group names is listed under `Other`, so it stays
/// discoverable at runtime even before the unit test flags it.
pub(crate) fn grouped_commands_help(command: &clap::Command) -> String {
    render_command_groups(command, COMMAND_GROUPS, true)
}

fn render_command_groups(
    command: &clap::Command,
    groups: &[(&str, &[&str])],
    include_other: bool,
) -> String {
    let visible: Vec<(&str, String)> = command
        .get_subcommands()
        .filter(|subcommand| !subcommand.is_hide_set())
        .map(|subcommand| (subcommand.get_name(), one_line_about(subcommand)))
        .collect();
    let grouped_names: BTreeSet<&str> = groups
        .iter()
        .flat_map(|(_, names)| names.iter().copied())
        .collect();
    let width = visible
        .iter()
        .filter(|(name, _)| include_other || grouped_names.contains(name))
        .map(|(name, _)| name.len())
        .max()
        .unwrap_or(0);
    let line =
        |(name, about): &(&str, String)| format!("  {name:<width$}  {about}").trim_end().to_owned();

    let mut sections = Vec::new();
    let mut placed = Vec::new();
    for (heading, names) in groups {
        let entries: Vec<String> = names
            .iter()
            .filter_map(|wanted| visible.iter().find(|(name, _)| name == wanted))
            .map(|entry| {
                placed.push(entry.0);
                line(entry)
            })
            .collect();
        if !entries.is_empty() {
            sections.push(format!("{heading}:\n{}", entries.join("\n")));
        }
    }
    if include_other {
        let other: Vec<String> = visible
            .iter()
            .filter(|(name, _)| !placed.contains(name))
            .map(line)
            .collect();
        if !other.is_empty() {
            sections.push(format!("Other:\n{}", other.join("\n")));
        }
    }
    sections.join("\n\n")
}

/// The one-line description clap would show for a subcommand.
pub(crate) fn one_line_about(command: &clap::Command) -> String {
    command
        .get_about()
        .map(|about| {
            about
                .to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Help template that keeps clap's usage and option layout while substituting
/// `{before-help}` (short vs. long grouped commands) for clap's flat `Commands:` block.
fn help_template() -> &'static str {
    "{about-with-newline}\n{usage-heading} {usage}\n\n{before-help}\n\nOptions:\n{options}{after-help}"
}
