//! `dalo mcp assistant`: deliver the bundled agent skill to the harnesses'
//! skill folders when Dalo does not, check it, and remove it.
//!
//! The skill ships inside the binary ([`bundle`]). `assistant install`
//! writes it only where no dalo mcp skill exists or where dalo-mcp's own,
//! unmodified folder is outdated, and never while a `dalo` binary is on
//! `PATH` ([`dalo`]); `assistant uninstall` removes only own, unmodified
//! folders; `assistant status` reports per folder:
//!
//! | State | Meaning |
//! |---|---|
//! | `missing` | No folder exists; install writes it |
//! | `update-available` | dalo-mcp's own, unmodified folder from another version; install replaces it |
//! | `current` | dalo-mcp's own, unmodified folder of this version |
//! | `modified` | dalo-mcp's folder, changed afterwards (a file differs, is missing or was added); never overwritten or removed |
//! | `foreign` | Something dalo mcp did not write, a symlink, or a symlinked `skills` parent; never touched |
//! | `superseded` | Dalo delivers the skill there (a Dalo link); dalo mcp does nothing |
//! | `dalo-present` | A `missing`, `update-available` or `current` folder while Dalo is installed: dalo mcp writes nothing and prints the Dalo commands |
//! | `dalo-unknown` | The same while `dalo --version` fails: dalo mcp writes nothing (fail closed) |
//! | `target-unknown` | `CLAUDE_CONFIG_DIR` is set but empty, or relative, so the Claude Code folder is unknown |
//!
//! It also reports the leftovers of an interrupted write next to each
//! folder ([`leftover`]); `install` (without Dalo) and `uninstall` remove
//! those that are provably dalo-mcp's own and not recent (another run may
//! still be writing a recent one).
//!
//! The module depends only on the store's [`Environment`], the process
//! runner and the embedded files. It never reads or writes MCP harness
//! configuration or the store.

pub mod bundle;
pub mod dalo;
pub mod deliver;
pub mod leftover;
pub mod receipt;
pub mod render;
pub mod target;

use std::io;
use std::path::PathBuf;

use crate::mcp::error::{EXIT_ENVIRONMENT, EXIT_UNSAFE, Error, Result};
use crate::mcp::process::ProcessRunner;
use crate::mcp::store::Environment;

use bundle::FILES;
use dalo::Dalo;
use deliver::{Seam, Step};
use target::{Folder, TargetHarness, Unknown};

/// The assistant subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistantCommand {
    /// Write or update the skill folders.
    Install,
    /// Report the skill folders (read-only).
    Status,
    /// Remove own, unmodified skill folders.
    Uninstall,
}

impl AssistantCommand {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AssistantCommand::Install => "install",
            AssistantCommand::Status => "status",
            AssistantCommand::Uninstall => "uninstall",
        }
    }
}

/// The options of an assistant command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssistantOptions {
    /// The subcommand.
    pub command: AssistantCommand,
    /// Plan only; write nothing.
    pub dry_run: bool,
}

/// The state of a skill folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No folder exists.
    Missing,
    /// dalo-mcp's own, unmodified folder of another version.
    UpdateAvailable,
    /// dalo-mcp's own, unmodified folder of this version.
    Current,
    /// dalo-mcp's folder, changed afterwards.
    Modified,
    /// Not dalo-mcp's.
    Foreign,
    /// Dalo delivers the skill there.
    Superseded,
    /// Dalo is installed; dalo mcp writes nothing.
    DaloPresent,
    /// `dalo --version` failed; dalo mcp writes nothing.
    DaloUnknown,
    /// The folder cannot be known.
    TargetUnknown,
}

impl State {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            State::Missing => "missing",
            State::UpdateAvailable => "update-available",
            State::Current => "current",
            State::Modified => "modified",
            State::Foreign => "foreign",
            State::Superseded => "superseded",
            State::DaloPresent => "dalo-present",
            State::DaloUnknown => "dalo-unknown",
            State::TargetUnknown => "target-unknown",
        }
    }
}

/// What the command does with a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Write a new folder.
    Install,
    /// Replace dalo-mcp's own, unmodified folder.
    Update,
    /// Remove dalo-mcp's own, unmodified folder.
    Remove,
    /// Nothing to do.
    None,
    /// Refused; the target's error says why.
    Refuse,
}

impl Action {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Install => "install",
            Action::Update => "update",
            Action::Remove => "remove",
            Action::None => "none",
            Action::Refuse => "refuse",
        }
    }

    fn writes(self) -> bool {
        matches!(self, Action::Install | Action::Update | Action::Remove)
    }
}

/// What happened to a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A preview (`status`, `--dry-run`): it would happen.
    Planned,
    /// It happened.
    Applied,
    /// It failed; the folder is as it was.
    Failed,
}

impl Outcome {
    /// The stable string form.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Planned => "planned",
            Outcome::Applied => "applied",
            Outcome::Failed => "failed",
        }
    }
}

/// One write target in the report.
#[derive(Debug, Clone)]
pub struct TargetReport {
    /// The harness.
    pub harness: TargetHarness,
    /// The folder; `None` when it is unknown.
    pub path: Option<PathBuf>,
    /// The state before the command.
    pub state: State,
    /// Why the folder is `foreign` or `modified`.
    pub reason: Option<&'static str>,
    /// Whether the folder carries a dalo mcp receipt (`update-available`,
    /// `current`, `modified`, and `dalo-*` over one of the first two).
    pub own: bool,
    /// The dalo mcp version of an own, unmodified folder.
    pub installed_version: Option<String>,
    /// What the command does.
    pub action: Action,
    /// What happened, for a write; `None` otherwise.
    pub outcome: Option<Outcome>,
    /// Why the action is `refuse`, or why the write failed.
    pub error: Option<Error>,
    folder: Folder,
}

/// One probed folder in the report.
#[derive(Debug, Clone)]
pub struct ProbeReport {
    /// The harness that reads it.
    pub harness: TargetHarness,
    /// The folder.
    pub path: PathBuf,
    /// Its state (no Dalo override).
    pub state: State,
    /// Why it is `foreign` or `modified`.
    pub reason: Option<&'static str>,
}

/// A leftover of an interrupted write, next to a write target.
#[derive(Debug, Clone)]
pub struct LeftoverReport {
    /// The harness whose `skills` folder holds it.
    pub harness: TargetHarness,
    /// The directory.
    pub path: PathBuf,
    /// Whether it provably holds only dalo-mcp's files.
    pub own: bool,
    /// Whether it was modified so recently that another dalo mcp run may still
    /// be writing it; such a leftover is never touched.
    pub in_progress: bool,
    /// What the command does: `remove` or `none`.
    pub action: Action,
    /// What happened to a removal; `None` otherwise.
    pub outcome: Option<Outcome>,
    /// Why the removal failed.
    pub error: Option<Error>,
}

/// The result of an assistant command.
#[derive(Debug, Clone)]
pub struct Assistant {
    /// The subcommand.
    pub command: AssistantCommand,
    /// Whether nothing was written (`status`, or `--dry-run`).
    pub dry_run: bool,
    /// What dalo mcp knows about Dalo.
    pub dalo: Dalo,
    /// The write targets.
    pub targets: Vec<TargetReport>,
    /// The probed folders.
    pub probes: Vec<ProbeReport>,
    /// The leftovers of interrupted writes next to the write targets.
    pub leftovers: Vec<LeftoverReport>,
    /// The commands that make Dalo deliver the skill (with Dalo present and
    /// a folder that Dalo does not deliver yet).
    pub dalo_commands: Vec<String>,
    /// Notices for the user.
    pub notices: Vec<String>,
}

/// Runs an assistant command and returns its report and the aggregate
/// error (`None` for `status`).
///
/// # Errors
///
/// Global errors only: [`Error::HomeUnset`] and the path errors of the
/// environment. Per-folder refusals and failures are in the report.
pub fn assistant(
    env: &Environment,
    options: &AssistantOptions,
    runner: &ProcessRunner,
) -> Result<(Assistant, Option<Error>)> {
    assistant_with(env, options, runner, &mut |_| Ok(()))
}

/// [`assistant`] with a test seam that runs at every write step; an error
/// from it aborts that folder's write.
///
/// # Errors
///
/// See [`assistant`].
pub fn assistant_with(
    env: &Environment,
    options: &AssistantOptions,
    _runner: &ProcessRunner,
    seam: Seam<'_>,
) -> Result<(Assistant, Option<Error>)> {
    let targets = target::targets(env)?;
    let probe_paths = target::probes(env)?;
    // This separately owned bundle is delivered by Dalo itself.
    let dalo = Dalo::Bundled;
    let probes: Vec<ProbeReport> = probe_paths
        .into_iter()
        .map(|probe| {
            let folder = target::classify_probe(&probe.path);
            let (state, reason, _, _) = folder_state(&folder);
            ProbeReport {
                harness: probe.harness,
                path: probe.path,
                state,
                reason,
            }
        })
        .collect();
    let mut notices = Vec::new();
    let mut reports: Vec<TargetReport> = targets
        .into_iter()
        .map(|target| plan(target, options.command, &dalo, &probes, &mut notices))
        .collect();
    let dry_run = options.dry_run || options.command == AssistantCommand::Status;
    // Before the writes, so that what this run leaves is reported next time.
    let leftovers = clean_leftovers(&reports, options.command, &dalo, dry_run, &mut notices);
    for report in &mut reports {
        if !report.action.writes() {
            continue;
        }
        if dry_run {
            report.outcome = Some(Outcome::Planned);
            continue;
        }
        let Some(path) = &report.path else { continue };
        let result = match report.action {
            Action::Remove => deliver::remove(path, &report.folder, seam),
            _ => deliver::install(path, &report.folder, FILES, seam),
        };
        match result {
            Ok(()) => report.outcome = Some(Outcome::Applied),
            Err(error) => {
                report.outcome = Some(Outcome::Failed);
                report.error = Some(error);
            }
        }
    }
    // Dalo is asked to deliver only where it does not yet: some folder is
    // `dalo-present`.
    let awaiting_dalo = reports
        .iter()
        .any(|report| report.state == State::DaloPresent);
    notices.extend(general_notices(
        &reports,
        &dalo,
        awaiting_dalo,
        options.command,
    ));
    let dalo_commands = if awaiting_dalo {
        dalo::commands(claude_link(env, &reports, &mut notices).as_deref())
    } else {
        Vec::new()
    };
    let error = match options.command {
        AssistantCommand::Status => None,
        AssistantCommand::Install | AssistantCommand::Uninstall => aggregate(
            reports
                .iter()
                .filter_map(|report| report.error.as_ref())
                .chain(leftovers.iter().filter_map(|left| left.error.as_ref())),
        ),
    };
    Ok((
        Assistant {
            command: options.command,
            dry_run,
            dalo,
            targets: reports,
            probes,
            leftovers,
            dalo_commands,
            notices,
        },
        error,
    ))
}

/// The plain state of a folder: state, reason, whether it is own, and the
/// version of an own, unmodified folder.
fn folder_state(folder: &Folder) -> (State, Option<&'static str>, bool, Option<String>) {
    match folder {
        Folder::Missing => (State::Missing, None, false, None),
        Folder::Own(receipt) => {
            let state = if receipt.matches_bundle(FILES) {
                State::Current
            } else {
                State::UpdateAvailable
            };
            (state, None, true, Some(receipt.dalo_version.clone()))
        }
        Folder::Modified(reason) => (State::Modified, Some(reason.as_str()), true, None),
        Folder::Foreign(reason) => (State::Foreign, Some(reason.as_str()), false, None),
        Folder::DaloLink => (State::Superseded, None, false, None),
    }
}

/// Plans one target.
fn plan(
    target: target::Target,
    command: AssistantCommand,
    dalo: &Dalo,
    probes: &[ProbeReport],
    notices: &mut Vec<String>,
) -> TargetReport {
    let Some(path) = target.path else {
        notices.push(match target.unknown {
            Some(Unknown::Relative) => "CLAUDE_CONFIG_DIR is a relative path (dalo mcp does not \
                 expand a leading ~ here), which Claude Code resolves against its own working \
                 directory, so its skills folder is unknown; dalo mcp does nothing for Claude Code \
                 (set it to an absolute path or unset it)"
                .to_owned(),
            Some(Unknown::Empty) | None => "CLAUDE_CONFIG_DIR is set but empty, so Claude Code \
                 reads skills/ relative to its working directory; dalo mcp does nothing for Claude \
                 Code (unset it or set it to an absolute path)"
                .to_owned(),
        });
        return TargetReport {
            harness: target.harness,
            path: None,
            state: State::TargetUnknown,
            reason: None,
            own: false,
            installed_version: None,
            action: if command == AssistantCommand::Status {
                Action::None
            } else {
                Action::Refuse
            },
            outcome: None,
            error: Some(Error::ClaudeTargetUnknown),
            folder: Folder::Missing,
        };
    };
    let folder = target::classify_target(&path);
    let (plain, reason, own, installed_version) = folder_state(&folder);
    let state = match (plain, dalo) {
        (State::Missing | State::UpdateAvailable | State::Current, Dalo::Present(_)) => {
            State::DaloPresent
        }
        (State::Missing | State::UpdateAvailable | State::Current, Dalo::Unknown) => {
            State::DaloUnknown
        }
        (plain, _) => plain,
    };
    let refuse = |error: Error| (Action::Refuse, Some(error));
    let (mut action, mut error) = match (command, plain) {
        (AssistantCommand::Uninstall, State::Current | State::UpdateAvailable) => {
            (Action::Remove, None)
        }
        (AssistantCommand::Uninstall, State::Modified) => {
            refuse(Error::AssistantTargetModified { path: path.clone() })
        }
        (AssistantCommand::Uninstall, _) => (Action::None, None),
        (_, State::Foreign) => refuse(Error::AssistantTargetForeign { path: path.clone() }),
        (_, State::Modified) => refuse(Error::AssistantTargetModified { path: path.clone() }),
        (_, State::Superseded) => (Action::None, None),
        _ if *dalo == Dalo::Unknown => refuse(Error::DaloUnknown),
        _ if matches!(dalo, Dalo::Present(_)) => refuse(Error::DaloPresent),
        (_, State::Missing) => (Action::Install, None),
        (_, State::UpdateAvailable) => (Action::Update, None),
        _ => (Action::None, None),
    };
    // Codex lists a copy in a probed folder next to the target, so a probe
    // that holds anything blocks an install or update there.
    let probe = probes.iter().find(|probe| probe.state != State::Missing);
    if let Some(probe) = probe
        && target.harness == TargetHarness::Codex
        && matches!(action, Action::Install | Action::Update)
    {
        if probe.state == State::Superseded {
            notices.push(format!(
                "Dalo delivers the skill to Codex at {}; dalo mcp does not install a second copy",
                probe.path.display()
            ));
            (action, error) = (Action::None, None);
        } else {
            notices.push(format!(
                "Codex also reads {}, which holds a dalo mcp skill dalo mcp did not write ({}); \
                 Codex would list both copies, so dalo mcp does not install one at {}",
                probe.path.display(),
                probe.state.as_str(),
                path.display()
            ));
            (action, error) = refuse(Error::AssistantTargetForeign {
                path: probe.path.clone(),
            });
        }
    }
    if command == AssistantCommand::Status && action == Action::Refuse {
        // `status` reports why an install would refuse, but refuses nothing.
        action = Action::None;
    }
    TargetReport {
        harness: target.harness,
        path: Some(path),
        state,
        reason,
        own,
        installed_version,
        action,
        outcome: None,
        error,
        folder,
    }
}

/// The `dalo target link claude` folder: the Claude Code `skills` folder
/// when `CLAUDE_CONFIG_DIR` points to it (Dalo's own Claude Code target is
/// `~/.claude/skills`) and Dalo can deliver there but does not yet. A
/// `foreign` or `modified` folder blocks Dalo's link, so the command is left
/// out and a notice says why.
fn claude_link(
    env: &Environment,
    reports: &[TargetReport],
    notices: &mut Vec<String>,
) -> Option<PathBuf> {
    let set = env
        .claude_config_dir
        .as_ref()
        .is_some_and(|dir| !dir.is_empty());
    let claude = reports
        .iter()
        .find(|report| report.harness == TargetHarness::Claude)?;
    let path = claude.path.as_deref()?;
    if !set {
        return None;
    }
    match claude.state {
        State::Superseded => None,
        State::Foreign | State::Modified => {
            notices.push(format!(
                "{} is {}, and Dalo does not link over a real folder, so the \
                 `dalo target link claude` command is left out; review it and remove it by hand, \
                 then run `dalo mcp assistant status` again",
                path.display(),
                claude.state.as_str()
            ));
            None
        }
        _ => Some(path.parent()?.to_path_buf()),
    }
}

/// Finds the leftovers next to the write targets and removes the own ones
/// that are not in progress where the command may write: `uninstall`
/// always, `install` only without Dalo (`status` shows what `install` would
/// do).
fn clean_leftovers(
    reports: &[TargetReport],
    command: AssistantCommand,
    dalo: &Dalo,
    dry_run: bool,
    notices: &mut Vec<String>,
) -> Vec<LeftoverReport> {
    let mut seen: Vec<&std::path::Path> = Vec::new();
    let mut leftovers = Vec::new();
    for report in reports {
        let Some(skills) = report.path.as_deref().and_then(std::path::Path::parent) else {
            continue;
        };
        if seen.contains(&skills) {
            continue;
        }
        seen.push(skills);
        for found in leftover::find(skills, FILES) {
            let removes = found.own
                && !found.in_progress
                && (command == AssistantCommand::Uninstall
                    || matches!(dalo, Dalo::Bundled | Dalo::Absent));
            let mut left = LeftoverReport {
                harness: report.harness,
                path: found.path,
                own: found.own,
                in_progress: found.in_progress,
                action: if removes {
                    Action::Remove
                } else {
                    Action::None
                },
                outcome: None,
                error: None,
            };
            if found.in_progress {
                notices.push(format!(
                    "{} was changed in the last {} minutes, so another dalo mcp run may still be \
                     writing it; dalo mcp leaves it (run the command again later)",
                    left.path.display(),
                    leftover::IN_PROGRESS.as_secs() / 60
                ));
            } else if !found.own {
                notices.push(format!(
                    "{} was left by an interrupted dalo mcp write, but holds something else now; \
                     dalo mcp leaves it (review it and remove it by hand)",
                    left.path.display()
                ));
            } else if removes && dry_run {
                left.outcome = Some(Outcome::Planned);
            } else if removes {
                match leftover::remove(&left.path, FILES) {
                    Ok(()) => left.outcome = Some(Outcome::Applied),
                    Err(error) => {
                        left.outcome = Some(Outcome::Failed);
                        left.error = Some(Error::io("remove", &left.path, &error));
                    }
                }
            }
            leftovers.push(left);
        }
    }
    leftovers
}

/// The notices about Dalo and the ordering of a switch to Dalo.
fn general_notices(
    reports: &[TargetReport],
    dalo: &Dalo,
    awaiting_dalo: bool,
    command: AssistantCommand,
) -> Vec<String> {
    let mut notices = Vec::new();
    match dalo {
        Dalo::Present(_) if !awaiting_dalo => {}
        Dalo::Present(version) => notices.push(format!(
            "Dalo {version} is on PATH, so dalo mcp writes no skill folder; let Dalo deliver the \
             skill with the commands listed (`dalo source add` shows Dalo's audit of the source; \
             review it before `dalo sync`)"
        )),
        Dalo::Unknown => notices.push(
            "`dalo` is on PATH, but `dalo --version` failed or printed no version, so dalo mcp \
             writes no skill folder"
                .to_owned(),
        ),
        Dalo::Bundled | Dalo::Absent => {}
    }
    let superseded = reports
        .iter()
        .any(|report| report.state == State::Superseded);
    let own_left = reports.iter().any(|report| {
        report.own
            && report.state != State::Modified
            && !(command == AssistantCommand::Uninstall && report.action == Action::Remove)
    });
    if own_left && (superseded || matches!(dalo, Dalo::Present(_) | Dalo::Unknown)) {
        notices.push(
            "run `dalo mcp assistant uninstall` before `dalo sync`: Dalo does not replace a real \
             folder at its link target (it reports it as blocked and still exits 0)"
                .to_owned(),
        );
    }
    if superseded || matches!(dalo, Dalo::Present(_) | Dalo::Unknown) {
        for report in reports
            .iter()
            .filter(|report| report.state == State::Modified)
        {
            if let Some(path) = &report.path {
                notices.push(format!(
                    "{} is dalo-mcp's folder, changed after dalo mcp wrote it, so `dalo mcp assistant \
                     uninstall` leaves it, and Dalo cannot link over it either; review it and \
                     remove it by hand before `dalo sync`",
                    path.display()
                ));
            }
        }
    }
    for report in reports {
        if let (Some(path), State::Superseded) = (&report.path, report.state) {
            notices.push(format!(
                "Dalo delivers the skill at {}; dalo mcp leaves it to Dalo",
                path.display()
            ));
        }
    }
    notices
}

/// The aggregate error: the first error with the highest precedence (exit
/// 3, then 4, then 1).
fn aggregate<'a>(errors: impl Iterator<Item = &'a Error>) -> Option<Error> {
    let rank = |error: &Error| match error.exit_code() {
        EXIT_UNSAFE => 3,
        EXIT_ENVIRONMENT => 2,
        _ => 1,
    };
    let mut best: Option<&Error> = None;
    for error in errors {
        if best.is_none_or(|best| rank(error) > rank(best)) {
            best = Some(error);
        }
    }
    best.cloned()
}

/// A seam that fails at the given step, for tests of interrupted writes.
pub fn fail_at(step: Step) -> impl FnMut(&Step) -> io::Result<()> {
    move |current| {
        if *current == step {
            Err(io::Error::other("interrupted by the test seam"))
        } else {
            Ok(())
        }
    }
}
