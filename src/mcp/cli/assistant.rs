//! `assistant install`, `assistant status` and `assistant uninstall`. The
//! `dalo-mcp` skill lives in the Dalo store's local source
//! (`local/skills/dalo-mcp`), written by Dalo's bundle installer with its
//! receipt and recovery rules, and `dalo sync` links it into every target.

use serde_json::json;

use crate::assistant::{AssistantInstallAction, MCP_SLOT, install_mcp, uninstall_mcp};
use crate::mcp::error::{Error, Result};
use crate::mcp::output::{Report, display};
use crate::mcp::store::StorePaths;

use super::AssistantSubcommand;

/// Runs an assistant command against the Dalo store that holds the MCP
/// store.
pub(super) fn run(
    paths: &StorePaths,
    command: AssistantSubcommand,
    dry_run: bool,
) -> Result<(Report, Option<Error>)> {
    let parent = crate::store::StorePaths::new(
        paths
            .root
            .parent()
            .expect("the MCP store lies inside the Dalo store")
            .to_path_buf(),
    );
    let blocked = |error: crate::error::DaloError| Error::AssistantBlocked {
        reason: error.to_string(),
    };
    if !parent.config_file.exists() {
        return Err(Error::AssistantBlocked {
            reason: format!(
                "the Dalo store {} is not initialized; run `dalo init` first",
                display(&parent.root)
            ),
        });
    }
    let (name, dry_run) = match command {
        AssistantSubcommand::Install => ("install", dry_run),
        AssistantSubcommand::Status => ("status", true),
        AssistantSubcommand::Uninstall => ("uninstall", dry_run),
    };
    let (state, installed, action) = if command == AssistantSubcommand::Uninstall {
        let installed = uninstall_mcp(&parent, dry_run).map_err(blocked)?;
        let state = if installed.is_some() {
            "installed"
        } else {
            "missing"
        };
        let action = if installed.is_some() {
            "remove"
        } else {
            "none"
        };
        (state, installed, action)
    } else {
        let report = install_mcp(&parent, dry_run).map_err(blocked)?;
        let (state, action) = match report.action {
            AssistantInstallAction::Install => ("missing", "install"),
            AssistantInstallAction::Update => ("update-available", "update"),
            AssistantInstallAction::Existing => ("current", "none"),
        };
        let action = if command == AssistantSubcommand::Status {
            "none"
        } else {
            action
        };
        (state, report.previous_version, action)
    };
    let skill_path = display(&parent.local_skills_dir.join(MCP_SLOT));
    let next = match (command, action, dry_run) {
        (AssistantSubcommand::Status, ..) => {
            matches!(state, "missing" | "update-available").then_some("dalo mcp assistant install")
        }
        (_, "none", _) => None,
        (AssistantSubcommand::Install, _, true) => Some("dalo mcp assistant install"),
        (_, _, true) => Some("dalo mcp assistant uninstall"),
        (_, _, false) => Some("dalo --dry-run sync"),
    };
    let data = json!({
        "command": name,
        "dry_run": dry_run,
        "path": skill_path,
        "version": env!("CARGO_PKG_VERSION"),
        "state": state,
        "installed_version": installed,
        "action": action,
        "next_command": next,
    });
    let mut text = format!("dalo-mcp skill: {state} at {skill_path}");
    if let Some(installed) = &installed {
        text.push_str(&format!(" (Dalo {installed})"));
    }
    if action != "none" {
        let done = match action {
            "install" => "installed",
            "update" => "updated",
            _ => "removed",
        };
        text.push_str(&if dry_run {
            format!("\nwould {action}")
        } else {
            format!("\n{done}")
        });
    }
    if let Some(next) = &next {
        text.push_str(&format!("\nnext: {next}"));
    }
    Ok((Report::new(data, text), None))
}
