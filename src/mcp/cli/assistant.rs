//! `assistant install`, `assistant status` and `assistant uninstall`:
//! rendering of [`crate::mcp::assistant::assistant`].

use crate::mcp::assistant::{AssistantCommand, AssistantOptions, assistant, render};
use crate::mcp::error::{Error, Result};
use crate::mcp::output::Report;
use crate::mcp::process::ProcessRunner;
use crate::mcp::store::Environment;

use super::AssistantSubcommand;

impl From<AssistantSubcommand> for AssistantCommand {
    fn from(command: AssistantSubcommand) -> Self {
        match command {
            AssistantSubcommand::Install => AssistantCommand::Install,
            AssistantSubcommand::Status => AssistantCommand::Status,
            AssistantSubcommand::Uninstall => AssistantCommand::Uninstall,
        }
    }
}

/// Runs an assistant command and renders its report with its aggregate
/// error.
pub(super) fn run(
    env: &Environment,
    command: AssistantSubcommand,
    dry_run: bool,
) -> Result<(Report, Option<Error>)> {
    let options = AssistantOptions {
        command: command.into(),
        dry_run,
    };
    let (result, error) = assistant(env, &options, &ProcessRunner::default())?;
    Ok((
        Report::new(render::json(&result), render::text(&result)),
        error,
    ))
}
