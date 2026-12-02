//! The JSON document and the text rendering of the assistant commands.
//! They carry paths, states, versions and codes only, never file contents
//! or the output of `dalo`.

use std::path::Path;

use serde_json::{Value, json};

use super::bundle::{BUNDLE_VERSION, SKILL_NAME};
use super::dalo::Dalo;
use super::{Assistant, LeftoverReport, ProbeReport, State, TargetReport};

fn display(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn target_json(target: &TargetReport) -> Value {
    json!({
        "harness": target.harness.as_str(),
        "path": target.path.as_deref().map(display),
        "state": target.state.as_str(),
        "reason": target.reason,
        "own": target.own,
        "installed_version": target.installed_version,
        "action": target.action.as_str(),
        "outcome": target.outcome.map(|outcome| outcome.as_str()),
        "error": target.error.as_ref().map(|error| json!({
            "code": error.code(),
            "hint": error.hint(),
        })),
    })
}

fn probe_json(probe: &ProbeReport) -> Value {
    json!({
        "harness": probe.harness.as_str(),
        "path": display(&probe.path),
        "state": probe.state.as_str(),
        "reason": probe.reason,
    })
}

fn leftover_json(left: &LeftoverReport) -> Value {
    json!({
        "harness": left.harness.as_str(),
        "path": display(&left.path),
        "own": left.own,
        "in_progress": left.in_progress,
        "action": left.action.as_str(),
        "outcome": left.outcome.map(|outcome| outcome.as_str()),
        "error": left.error.as_ref().map(|error| json!({
            "code": error.code(),
            "hint": error.hint(),
        })),
    })
}

/// The `data` document.
#[must_use]
pub fn json(assistant: &Assistant) -> Value {
    json!({
        "command": assistant.command.as_str(),
        "version": BUNDLE_VERSION,
        "dry_run": assistant.dry_run,
        "dalo": {
            "state": assistant.dalo.as_str(),
            "version": assistant.dalo.version(),
        },
        "targets": assistant.targets.iter().map(target_json).collect::<Vec<_>>(),
        "probes": assistant.probes.iter().map(probe_json).collect::<Vec<_>>(),
        "leftovers": assistant.leftovers.iter().map(leftover_json).collect::<Vec<_>>(),
        "dalo_commands": assistant.dalo_commands,
        "notices": assistant.notices,
    })
}

/// The text rendering: one tab-separated line per target (harness, state,
/// action, outcome, path) with its error below, the probes that hold
/// something, the leftovers (`in-progress`, `own` or `changed`), the Dalo
/// commands and the notices.
#[must_use]
pub fn text(assistant: &Assistant) -> String {
    let mut lines = vec![match &assistant.dalo {
        Dalo::Bundled => format!("Skill {SKILL_NAME} {BUNDLE_VERSION} is bundled with Dalo"),
        Dalo::Present(version) => {
            format!("Skill {SKILL_NAME} {BUNDLE_VERSION}; Dalo {version} is installed")
        }
        Dalo::Unknown => format!(
            "Skill {SKILL_NAME} {BUNDLE_VERSION}; Dalo is on PATH but its version is unknown"
        ),
        Dalo::Absent => format!("Skill {SKILL_NAME} {BUNDLE_VERSION}; Dalo is not installed"),
    }];
    for target in &assistant.targets {
        let mut line = format!("{}\t{}", target.harness.as_str(), target.state.as_str());
        if let Some(reason) = target.reason {
            line.push_str(&format!(" ({reason})"));
        }
        line.push_str(&format!("\t{}", target.action.as_str()));
        if let Some(outcome) = target.outcome {
            line.push_str(&format!(" {}", outcome.as_str()));
        }
        line.push_str(&format!(
            "\t{}",
            target
                .path
                .as_deref()
                .map_or_else(|| "(unknown)".to_owned(), display)
        ));
        lines.push(line);
        if let Some(error) = &target.error {
            lines.push(format!("  {} [{}]", error.hint(), error.code()));
        }
    }
    for probe in assistant
        .probes
        .iter()
        .filter(|probe| probe.state != State::Missing)
    {
        let mut line = format!(
            "{} also reads\t{}",
            probe.harness.as_str(),
            probe.state.as_str()
        );
        if let Some(reason) = probe.reason {
            line.push_str(&format!(" ({reason})"));
        }
        line.push_str(&format!("\t{}", display(&probe.path)));
        lines.push(line);
    }
    for left in &assistant.leftovers {
        let mut line = format!(
            "{} leftover\t{}\t{}",
            left.harness.as_str(),
            match (left.in_progress, left.own) {
                (true, _) => "in-progress",
                (false, true) => "own",
                (false, false) => "changed",
            },
            left.action.as_str()
        );
        if let Some(outcome) = left.outcome {
            line.push_str(&format!(" {}", outcome.as_str()));
        }
        line.push_str(&format!("\t{}", display(&left.path)));
        lines.push(line);
        if let Some(error) = &left.error {
            lines.push(format!("  {} [{}]", error.hint(), error.code()));
        }
    }
    if !assistant.dalo_commands.is_empty() {
        lines.push("Deliver the skill with Dalo:".to_owned());
        for command in &assistant.dalo_commands {
            lines.push(format!("  {command}"));
        }
    }
    for notice in &assistant.notices {
        lines.push(format!("notice: {notice}"));
    }
    lines.join("\n")
}
