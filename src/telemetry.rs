//! Native CLI integration for `app-tracking` optional usage reporting,
//! delegated `telemetry` subcommands, and internal background workers.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;

use app_tracking::Mode;
use app_tracking::cli::{
    CliClient, HostedCliConfig, TelemetryCommand, TelemetryCommandError, default_state_root,
    handle_internal_workers, is_ci_environment, offer_hosted_opt_in_reminder, run_telemetry,
};
use app_tracking::client::{Client, Error as ClientError};
use app_tracking::project::{Origin, RepositoryContext, git_origin_from_dir};
use app_tracking::telemetry::Policy;

use crate::cli::{AutosyncSubcommand, BinaryCli, Command, HookSubcommand};
use crate::update::{ci_update_checks_allowed, env_truthy, update_notice_cache_dir};
use crate::{DaloError, DaloResult};

const PURPOSE: &str =
    "Help Sebastian Software GmbH understand which Dalo commands and platforms to maintain.";

/// Build Dalo's hosted `app-tracking` CLI configuration.
pub(crate) fn config(interactive: bool) -> HostedCliConfig {
    let personal_disabled_in_ci = is_ci_environment() && personal_reporting_disabled();
    let mut cfg =
        HostedCliConfig::new("dalo", env!("CARGO_PKG_VERSION"), "dalo telemetry", PURPOSE)
            .with_distribution("github")
            .with_telemetry_env_var("DALO_TELEMETRY")
            .with_service_metrics_env_var("DALO_SERVICE_METRICS")
            .with_ci_state_dir_env_var("DALO_TELEMETRY_CI_STATE")
            .with_offline(env_truthy("DALO_OFFLINE"))
            .with_host_service_metrics_disabled(personal_disabled_in_ci)
            .with_interactive(interactive);
    if let Some(cache) = update_notice_cache_dir() {
        cfg = cfg.with_cache_root(cache);
    }
    cfg
}

/// Inspect personal saved `disabled` state with `ci: false` so a local
/// `dalo telemetry disable` also suppresses service statistics during CI runs.
fn personal_reporting_disabled() -> bool {
    let Some(root) = default_state_root("dalo") else {
        return false;
    };
    let origin = app_tracking::cli::hosted_reporting_origin();
    let policy = Policy {
        offline: true,
        ci: false,
        ..Policy::default()
    };
    Client::registered(origin, root, "dalo", env!("CARGO_PKG_VERSION"))
        .ok()
        .map(|client| client.with_policy(policy))
        .and_then(|client| client.status().ok())
        .is_some_and(|status| status.disabled)
}

/// Dispatch reserved SDK background workers (`--app-tracking-background-worker-v1`
/// and `--app-tracking-update-worker-v1`) before CLI parsing or command counting.
pub fn handle_workers(args: impl IntoIterator<Item = OsString>) -> Option<ExitCode> {
    let cfg = config(false);
    handle_internal_workers(
        args,
        || cfg.reporting_client(),
        || {
            if !ci_update_checks_allowed() {
                return Ok(());
            }
            let policy = cfg.service_statistics_policy();
            if !policy.service_statistics_allowed() {
                return Ok(());
            }
            let allow_pair = policy.repository_device_statistics_allowed();
            let updates = cfg.ci_update_client()?;
            updates.check_silently_with_repository_origin(Mode::Enabled, || {
                if !allow_pair {
                    return Origin::Unavailable;
                }
                version_request_origin(None)
            })
        },
    )
    .map(|result| {
        if result.is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    })
}

/// Count one native CLI invocation when already authorized, and hand off due
/// background work without blocking or altering command output or exit status.
pub fn record_invocation(binary: &BinaryCli) {
    if binary.cli.dry_run || (!binary.is_mcp() && binary.cli.json && binary.cli.command.is_none()) {
        return;
    }
    let Some(command) = category(binary) else {
        return;
    };
    let cfg = config(false);
    let Ok(client) = cfg.reporting_client() else {
        return;
    };
    let explicit_project = (!binary.is_mcp())
        .then(|| binary.cli.project.clone())
        .flatten();
    let discover_project = !binary.is_mcp() && binary.cli.discovers_project();
    let client = client.with_project_context(move || RepositoryContext {
        origin: project_origin_for(explicit_project, discover_project),
        package_json: None,
    });
    let mut lifecycle = CliClient::new(client);
    let _ = lifecycle.record_invocation(
        "cli.invocation",
        BTreeMap::from([("command".to_owned(), command.to_owned())]),
    );
    let _ = lifecycle.complete();
}

/// Offer the SDK's spaced optional usage-reporting reminder after an eligible
/// successful interactive command. Never prompts in CI, JSON, dry-run, offline,
/// or non-terminal runs.
pub(crate) fn offer_reminder_now() {
    if env_truthy("DALO_OFFLINE")
        || is_ci_environment()
        || !io::stdin().is_terminal()
        || !io::stdout().is_terminal()
        || !io::stderr().is_terminal()
    {
        return;
    }
    let cfg = config(true);
    let _ = offer_hosted_opt_in_reminder(&cfg);
}

/// Execute the delegated `dalo telemetry` subcommand tree.
pub(crate) fn run_settings(
    command: &TelemetryCommand,
    json: bool,
    dry_run: bool,
) -> DaloResult<()> {
    let cfg = config(!json);
    let output = run_telemetry(&cfg, command, json, dry_run).map_err(command_error)?;
    println!("{output}");
    Ok(())
}

/// Resolve the worktree-safe raw Git origin for a Dalo project directory.
pub(crate) fn project_origin_for(explicit: Option<PathBuf>, discover: bool) -> Origin {
    let project = explicit.or_else(|| {
        if !discover {
            return None;
        }
        crate::project::discover(&env::current_dir().ok()?)
            .ok()
            .flatten()
    });
    match project {
        Some(dir) => git_origin_from_dir(&dir),
        None => Origin::Absent,
    }
}

/// Resolve the worktree-safe raw Git origin for an update check, preferring an
/// explicit `--project` root and otherwise inspecting the current directory.
pub(crate) fn version_request_origin(explicit: Option<PathBuf>) -> Origin {
    match explicit.or_else(|| env::current_dir().ok()) {
        Some(dir) => git_origin_from_dir(&dir),
        None => Origin::Unavailable,
    }
}

fn category(binary: &BinaryCli) -> Option<&'static str> {
    if binary.is_mcp() {
        return Some("mcp");
    }
    Some(match binary.cli.command.as_ref() {
        Some(Command::Init) => "init",
        Some(Command::Install) => "install",
        Some(Command::Migrate(_)) => "migrate",
        Some(Command::Project(_)) => "project",
        Some(Command::Promote(_)) => "promote",
        Some(Command::Target(_)) => "target",
        Some(Command::Source(_)) => "source",
        Some(Command::Agent(_)) => "agent",
        Some(Command::Plugin(_)) => "plugin",
        Some(Command::Tool(_)) => "tool",
        Some(Command::Hook(command)) if matches!(command.command, HookSubcommand::Dispatch(_)) => {
            return None;
        }
        Some(Command::Hook(_)) => "hook",
        Some(Command::Binary(_)) => "binary",
        Some(Command::Plan(_)) => "plan",
        Some(Command::Team(_)) => "team",
        Some(Command::Status(_)) => "status",
        Some(Command::Next) => "next",
        Some(Command::Sync(_)) => "sync",
        Some(Command::Autosync(command)) if matches!(command.command, AutosyncSubcommand::Run) => {
            return None;
        }
        Some(Command::Autosync(_)) => "autosync",
        Some(Command::Adopt(_)) => "adopt",
        Some(Command::Resolve(_)) => "resolve",
        Some(Command::Doctor(_)) => "doctor",
        Some(Command::Audit(_)) => "audit",
        Some(Command::Approve(_)) => "approve",
        Some(Command::Instructions(_)) => "instructions",
        Some(
            Command::Telemetry(_)
            | Command::Assistant(_)
            | Command::Completions(_)
            | Command::Manpage,
        ) => {
            return None;
        }
        None => "other",
    })
}

pub(crate) fn allows_reminder(binary: &BinaryCli) -> bool {
    !binary.is_mcp()
        && !binary.cli.json
        && !binary.cli.dry_run
        && matches!(
            binary.cli.command,
            Some(
                Command::Status(_)
                    | Command::Sync(_)
                    | Command::Doctor(_)
                    | Command::Audit(_)
                    | Command::Plan(_)
                    | Command::Install
            )
        )
}

fn command_error(error: TelemetryCommandError) -> DaloError {
    match error {
        TelemetryCommandError::Usage(reason) => DaloError::InvalidArgument { reason },
        TelemetryCommandError::Offline => DaloError::InvalidArgument {
            reason: error.to_string(),
        },
        TelemetryCommandError::Client(client_error) => DaloError::StateError {
            reason: match client_error {
                ClientError::Busy => {
                    "usage reporting state is busy; retry this telemetry command".to_owned()
                }
                ClientError::PreviousIdentity => {
                    "finish deleting the previous reporting identity before enabling reporting"
                        .to_owned()
                }
                ClientError::AdditionalPermission => {
                    "enable optional usage reporting (`dalo telemetry enable`) before enabling this scope"
                        .to_owned()
                }
                _ => client_error.to_string(),
            },
        },
        TelemetryCommandError::Serialization => DaloError::StateError {
            reason: "could not render telemetry output".to_owned(),
        },
        other => DaloError::StateError {
            reason: other.to_string(),
        },
    }
}
