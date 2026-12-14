//! Target selection is resolved before dispatch; no process-global environment
//! is changed. Each command uses a scoped persistence view and adapter context.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use clap::Subcommand;
use serde_json::json;

use super::{Cli, Command, Ui};
use crate::mcp::config::Harness;
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::login::{Action, LoginOptions, login};
use crate::mcp::output::Report;
use crate::mcp::store::{self, Environment, StorePaths};
use crate::mcp::target::{self, Registry, Target, TargetState};

/// An adoption reference may bind its origin explicitly as
/// `<target>@<harness>:<scope>:<name>`.
#[derive(Debug, Clone)]
pub struct TargetEntryRef {
    /// Optional explicit root identity.
    pub target: Option<String>,
    /// Existing harness-native reference.
    pub entry: crate::mcp::adopt::EntryRef,
}

impl std::str::FromStr for TargetEntryRef {
    type Err = String;
    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let (target, entry) = match text.split_once('@') {
            Some((target, entry)) if is_valid_name(target) => (Some(target.to_owned()), entry),
            Some(_) => return Err("invalid target ID in adoption reference".to_owned()),
            None => (None, text),
        };
        Ok(Self {
            target,
            entry: entry.parse()?,
        })
    }
}

/// Target-bound approval evidence uses the same qualified origin spelling.
#[derive(Debug, Clone)]
pub struct TargetExpect {
    target: Option<String>,
    /// Existing content expectation, checked in the selected context.
    pub expect: crate::mcp::adopt::Expect,
}

#[derive(Debug, Clone)]
pub struct TargetPlace {
    target: Option<String>,
    pub place: crate::mcp::adopt::Place,
}

impl std::str::FromStr for TargetPlace {
    type Err = String;
    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let (target, place) = match text.split_once('@') {
            Some((target, place)) if is_valid_name(target) => (Some(target.to_owned()), place),
            Some(_) => return Err("invalid target ID in preferred origin".to_owned()),
            None => (None, text),
        };
        Ok(Self {
            target,
            place: place.parse()?,
        })
    }
}

pub(super) fn adoption_options(
    command: &Command,
    dry_run: bool,
) -> crate::mcp::adopt::AdoptOptions<'static> {
    let Command::Adopt {
        local_policy,
        entries,
        apply,
        expect,
        keep_literal,
        vars,
        to_user_scope,
        from,
        prefer_oauth,
        oauth_supported,
        accept_relogin,
        client_secret_env,
        allow_env_mismatch,
        allow_missing_env,
        allow_insecure_http,
    } = command
    else {
        unreachable!("adoption options require the adopt command")
    };
    crate::mcp::adopt::AdoptOptions {
        local_policy: *local_policy,
        entries: entries.iter().map(|entry| entry.entry.clone()).collect(),
        apply: *apply,
        dry_run,
        keep_literal: keep_literal.iter().cloned().collect(),
        vars: vars.clone(),
        to_user_scope: *to_user_scope,
        from: from.as_ref().map(|origin| origin.place),
        prefer_oauth: *prefer_oauth,
        oauth_supported: *oauth_supported,
        accept_relogin: *accept_relogin,
        client_secret_env: client_secret_env.clone(),
        expect: expect.iter().map(|expect| expect.expect.clone()).collect(),
        allow_env_mismatch: *allow_env_mismatch,
        allow_missing_env: *allow_missing_env,
        allow_insecure_http: *allow_insecure_http,
        var: None,
    }
}

impl std::str::FromStr for TargetExpect {
    type Err = String;
    fn from_str(text: &str) -> std::result::Result<Self, String> {
        let (reference, hash) = text
            .split_once('=')
            .ok_or_else(|| "expected entry=display_hash".to_owned())?;
        let origin: TargetEntryRef = reference.parse()?;
        Ok(Self {
            target: origin.target,
            expect: format!("{}={hash}", origin.entry).parse()?,
        })
    }
}

/// Registry commands never copy credentials, sessions or unmanaged settings.
#[derive(Debug, Subcommand)]
pub enum TargetCommand {
    /// Register an empty target; does not create its configuration directory.
    Add {
        /// Stable target ID, using the neutral name rules.
        id: String,
        /// Immutable harness type.
        #[arg(long, value_enum)]
        harness: Harness,
        /// Nonempty configuration root, resolved once to an absolute path.
        #[arg(long)]
        config_dir: PathBuf,
    },
    /// List named and environment-based compatibility targets.
    List,
    /// Inspect one target, its location, selections and ownership count.
    Show {
        /// Target ID.
        id: String,
    },
    /// Change a named target's root; old entries are left intact. A later
    /// sync needs --relocate while old ownership still exists.
    SetPath {
        /// Target ID.
        id: String,
        /// New configuration root.
        #[arg(long)]
        config_dir: PathBuf,
        /// Explicitly acknowledge relocation; required for a path change.
        #[arg(long, required = true)]
        relocate: bool,
    },
    /// Remove an empty named target. Never deletes its profile directory.
    Remove {
        /// Target ID; first uninstall or unmanage entries and clear selections.
        id: String,
    },
}

fn invalid(refusal: TargetError) -> Error {
    Error::Target(refusal)
}

fn info(
    target: &Target,
    paths: &StorePaths,
    registry: &Registry,
    env: &Environment,
) -> Result<serde_json::Value> {
    let view = registry.view(Some(&target.id))?;
    let state = TargetState::load(paths, registry)?.view(Some(&target.id));
    // `records` counts the entry records; the permission-rule records a
    // target holds (Claude Code only) are counted apart.
    let records = state.records.len();
    let rule_records = state.rules.len();
    let file = target.file(env)?;
    Ok(
        json!({"target":target.id,"harness":target.harness,"root_mode":if target.config_dir.is_some(){"fixed"}else{"environment"},
        "config_dir":target.config_dir,"file":file,"selections":view.selections.iter().map(|s| &s.server).collect::<Vec<_>>(),"records":records,"rule_records":rule_records}),
    )
}

fn root(path: &std::path::Path, env: &Environment) -> Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(invalid(TargetError::PathInvalid));
    }
    let absolute = env.absolute(path)?;
    if absolute.to_str().is_none()
        || absolute
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(invalid(TargetError::PathInvalid));
    }
    match fs::metadata(&absolute) {
        Ok(metadata) if !metadata.is_dir() => return Err(invalid(TargetError::PathInvalid)),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(invalid(TargetError::PathUnavailable));
        }
        _ => {}
    }
    Ok(absolute)
}

fn registry_command(
    command: &TargetCommand,
    cli: &Cli,
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let mutating = !matches!(command, TargetCommand::List | TargetCommand::Show { .. });
    let _lock = if mutating && !cli.dry_run {
        Some(paths.acquire_lock()?)
    } else {
        None
    };
    let mut registry = Registry::load(paths)?;
    let state = TargetState::load(paths, &registry)?;
    let (action, affected_id) = match command {
        TargetCommand::Add { id, .. } => ("add", Some(id.as_str())),
        TargetCommand::SetPath { id, .. } => ("set_path", Some(id.as_str())),
        TargetCommand::Remove { id } => ("remove", Some(id.as_str())),
        TargetCommand::Show { id } => ("show", Some(id.as_str())),
        TargetCommand::List => ("list", None),
    };
    if mutating && let Some(id) = affected_id {
        let mut scoped = paths.clone();
        scoped.release_targets = vec![id.to_owned()];
        crate::mcp::sync::release::guard(&scoped, &BTreeSet::new(), &BTreeSet::new())?;
    }
    let previous = affected_id
        .and_then(|id| registry.targets.get(id))
        .map(|target| info(target, paths, &registry, env))
        .transpose()?;
    match command {
        TargetCommand::Add {
            id,
            harness,
            config_dir,
        } => {
            if !is_valid_name(id) {
                return Err(invalid(TargetError::IdInvalid));
            }
            if registry.targets.contains_key(id) {
                return Err(invalid(TargetError::IdDuplicate));
            }
            registry.targets.insert(
                id.clone(),
                Target {
                    id: id.clone(),
                    harness: *harness,
                    config_dir: Some(root(config_dir, env)?),
                },
            );
        }
        TargetCommand::SetPath { id, config_dir, .. } => {
            let target = registry
                .targets
                .get_mut(id)
                .ok_or_else(|| invalid(TargetError::Unknown))?;
            if target.config_dir.is_none() {
                return Err(invalid(TargetError::Reserved));
            }
            target.config_dir = Some(root(config_dir, env)?);
        }
        TargetCommand::Remove { id } => {
            let target = registry
                .targets
                .get(id)
                .ok_or_else(|| invalid(TargetError::Unknown))?;
            if target.config_dir.is_none() {
                return Err(invalid(TargetError::Reserved));
            }
            if !registry.view(Some(id))?.selections.is_empty() || !state.view(Some(id)).is_empty() {
                return Err(invalid(TargetError::NotEmpty));
            }
            registry.targets.remove(id);
        }
        TargetCommand::Show { id } => {
            if !registry.targets.contains_key(id) {
                return Err(invalid(TargetError::Unknown));
            }
        }
        TargetCommand::List => {}
    }
    if mutating {
        target::preflight_registry(paths, &registry, &state, env)?;
    }
    let selected: Vec<_> = match command {
        TargetCommand::Show { id } => vec![registry.targets.get(id).expect("validated target")],
        _ => registry.targets.values().collect(),
    };
    let mut values = Vec::new();
    let mut text = String::new();
    for target in selected {
        let value = info(target, paths, &registry, env)?;
        text.push_str(&format!(
            "{} ({}) {}\n",
            target.id,
            target.harness.as_str(),
            target.file(env)?.display()
        ));
        values.push(value);
    }
    let affected = affected_id
        .and_then(|id| registry.targets.get(id))
        .map(|target| info(target, paths, &registry, env))
        .transpose()?
        .or_else(|| previous.clone());
    if let TargetCommand::Remove { id } = command {
        let previous = previous.as_ref().expect("removed target was validated");
        text.push_str(&format!(
            "{}remove {} ({}) {}\n",
            if cli.dry_run { "Would " } else { "Did " },
            id,
            previous["harness"].as_str().unwrap_or(""),
            previous["file"].as_str().unwrap_or("")
        ));
    }
    if mutating && !cli.dry_run {
        // Atomic files, deliberately not a multi-file transaction. Mixed readers
        // validate and finish either interrupted representation conversion.
        for (path, text) in [
            (&paths.config, registry.render()),
            (&paths.state, state.render()),
        ] {
            if let Some(warning) = store::write_atomic(path, text.as_bytes())? {
                ui.warn(&warning.to_string());
            }
        }
    }
    Ok((
        Report::new(
            json!({"targets":values,"action":action,"affected_target":affected,"previous_target":previous,"dry_run":cli.dry_run}),
            text,
        ),
        None,
    ))
}

/// `login` works on one target and reports it directly. It gets the lock of
/// the Dalo store to release it before it waits.
fn login_command(
    cli: &Cli,
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
    parent_lock: Option<fs::File>,
) -> Result<(Report, Option<Error>)> {
    let Command::Login {
        server,
        harness,
        callback_stdin,
        check,
        cancel,
    } = &cli.command
    else {
        unreachable!("only the login command gets here")
    };
    paths.require_initialized()?;
    let id = match cli.targets.as_slice() {
        _ if cli.all_targets => return Err(invalid(TargetError::LoginTargetInvalid)),
        [] => target::default_id(*harness),
        [id] => id,
        _ => return Err(invalid(TargetError::LoginTargetInvalid)),
    };
    let registry = Registry::load(paths)?;
    let target = registry
        .targets
        .get(id)
        .ok_or_else(|| invalid(TargetError::Unknown))?;
    if target.harness != *harness {
        return Err(invalid(TargetError::FilterIncompatible));
    }
    let action = match (callback_stdin, check, cancel) {
        (true, _, _) => Action::Complete,
        (_, true, _) => Action::Check,
        (_, _, true) => Action::Cancel,
        _ => Action::Start,
    };
    if action == Action::Check && cli.dry_run {
        ui.warn("--dry-run has no effect on read-only commands");
    }
    let options = LoginOptions {
        server,
        action,
        dry_run: cli.dry_run,
    };
    super::with_warnings(ui, |warnings| {
        login(paths, env, target, options, parent_lock, warnings)
    })
}

fn harness_filter(command: &Command) -> BTreeSet<Harness> {
    match command {
        Command::Select { harnesses, .. } => harnesses.iter().copied().collect(),
        Command::Inventory { harnesses }
        | Command::Sync { harnesses, .. }
        | Command::Status { harnesses, .. }
        | Command::Unmanage { harnesses, .. } => harnesses.iter().copied().collect(),
        _ => BTreeSet::new(),
    }
}

pub(super) fn dispatch(
    cli: &Cli,
    env: &Environment,
    ui: &mut Ui<'_>,
) -> Result<(Report, Option<Error>)> {
    let mut paths = StorePaths::new(env.store_root(cli.store.as_deref())?);
    paths.target_environment = Some(env.clone());
    // `assistant install` and `uninstall` take the exclusive core lock of the
    // parent store themselves; a shared handle of this process would conflict
    // with it.
    let parent_lock = if super::assistant::takes_core_lock(&cli.command, cli.dry_run) {
        None
    } else {
        crate::mcp::source::inherited::parent_lock(&paths)?
    };
    // Unsupported persisted schemas must fail before even a store lock is
    // created. The
    // read-only doctor reports a broken config or state itself, with file and
    // position, so it skips this gate; a target filter still loads the
    // registry below.
    if !matches!(
        cli.command,
        Command::Assistant { .. } | Command::Doctor { .. }
    ) {
        if paths.is_initialized() {
            let registry = Registry::load(&paths)?;
            TargetState::load(&paths, &registry)?;
        } else if paths.state.exists() {
            let registry = Registry::parse("schema_version = 2\n")?;
            TargetState::load(&paths, &registry)?;
        }
    }
    if let Command::Target { command } = &cli.command {
        if !cli.targets.is_empty() || cli.all_targets {
            return Err(invalid(TargetError::FilterInvalid));
        }
        return registry_command(command, cli, &paths, env, ui);
    }
    if let Command::Login { .. } = &cli.command {
        return login_command(cli, &paths, env, ui, parent_lock);
    }
    // `--target` names the targets to bind, not a scoped store view.
    if matches!(cli.command, Command::Bind { .. } | Command::Unbind { .. }) {
        return super::binding::run(cli, env, ui, &paths);
    }
    let explicit = !cli.targets.is_empty() || cli.all_targets;
    if !explicit {
        if let Command::Adopt {
            entries,
            expect,
            from,
            ..
        } = &cli.command
            && (entries.iter().any(|e| e.target.is_some())
                || expect.iter().any(|e| e.target.is_some())
                || from.as_ref().is_some_and(|origin| origin.target.is_some()))
        {
            return Err(invalid(TargetError::AdoptionFilterRequired));
        }
        // The purge guards run inside `uninstall`, under the store lock.
        return super::dispatch_one(cli, env, ui, paths);
    }
    let supported = matches!(
        cli.command,
        Command::Select { .. }
            | Command::Unselect { .. }
            | Command::Resolve
            | Command::Inventory { .. }
            | Command::Adopt { .. }
            | Command::Sync { .. }
            | Command::Status { .. }
            | Command::Doctor { .. }
            | Command::Next
            | Command::Unmanage { .. }
            | Command::Uninstall { .. }
    );
    if !supported {
        return Err(invalid(TargetError::FilterInvalid));
    }
    if matches!(cli.command, Command::Uninstall { purge: true, .. }) {
        return Err(invalid(TargetError::FilteredPurge));
    }
    let registry = Registry::load(&paths)?;
    TargetState::load(&paths, &registry)?;
    let filter = harness_filter(&cli.command);
    let ids: BTreeSet<String> = if cli.all_targets {
        registry.targets.keys().cloned().collect()
    } else {
        cli.targets.iter().cloned().collect()
    };
    let mut targets = Vec::new();
    for id in ids {
        let target = registry
            .targets
            .get(&id)
            .ok_or_else(|| invalid(TargetError::Unknown))?;
        if !filter.is_empty() && !filter.contains(&target.harness) {
            if cli.all_targets {
                continue;
            }
            return Err(invalid(TargetError::FilterIncompatible));
        }
        targets.push(target.clone());
    }
    if targets.is_empty() {
        return Err(invalid(TargetError::FilterEmpty));
    }
    if matches!(cli.command, Command::Unmanage { .. })
        && targets.iter().all(|t| t.config_dir.is_none())
    {
        paths.release_targets = targets.iter().map(|t| t.id.clone()).collect();
        let (report, error) = super::dispatch_one(cli, env, ui, paths)?;
        let values = targets.iter().map(|target| {
            let location = target.file(env).ok();
            json!({"target":target.id,"harness":target.harness,"file":location,"data":report.data,"error":error.as_ref().map(Error::to_json)})
        }).collect::<Vec<_>>();
        return Ok((
            Report {
                data: json!({"targets":values}),
                text: report.text,
                problems: report.problems,
            },
            error,
        ));
    }
    if let Command::Adopt {
        entries,
        expect,
        from,
        ..
    } = &cli.command
    {
        let resolve = |id: Option<&str>, harness: Harness| -> Result<usize> {
            let matching: Vec<usize> = targets
                .iter()
                .enumerate()
                .filter(|(_, target)| {
                    target.harness == harness && id.is_none_or(|id| target.id == id)
                })
                .map(|(index, _)| index)
                .collect();
            match matching.as_slice() {
                [index] => Ok(*index),
                _ => Err(invalid(TargetError::AdoptionAmbiguous)),
            }
        };
        let mut bindings: Vec<_> = targets
            .iter()
            .map(|target| crate::mcp::adopt::TargetAdoption {
                target: target.clone(),
                entries: Vec::new(),
                expect: Vec::new(),
            })
            .collect();
        for entry in entries {
            let index = resolve(entry.target.as_deref(), entry.entry.place.harness)?;
            bindings[index].entries.push(entry.entry.clone());
        }
        for expect in expect {
            let index = resolve(expect.target.as_deref(), expect.expect.entry.place.harness)?;
            if !bindings[index].entries.contains(&expect.expect.entry) {
                return Err(invalid(TargetError::AdoptionOriginMismatch));
            }
            bindings[index].expect.push(expect.expect.clone());
        }
        let preferred_target = from
            .as_ref()
            .map(|from| {
                let index = resolve(from.target.as_deref(), from.place.harness)?;
                if !bindings[index]
                    .entries
                    .iter()
                    .any(|entry| entry.place == from.place)
                {
                    return Err(invalid(TargetError::AdoptionOriginMismatch));
                }
                Ok(targets[index].id.as_str())
            })
            .transpose()?;
        let options = adoption_options(&cli.command, cli.dry_run);
        let mut warnings = Vec::new();
        let result = crate::mcp::adopt::adopt_targets(
            &paths,
            env,
            &options,
            &bindings,
            preferred_target,
            &mut warnings,
        );
        for warning in warnings {
            ui.warn(&warning);
        }
        return result;
    }
    let request_targets: Vec<String> = targets.iter().map(|t| t.id.clone()).collect();
    let mut values = Vec::new();
    let mut text = String::new();
    let mut problems = Vec::new();
    let mut aggregate: Option<Error> = None;
    for target in targets {
        let scoped_env = target.environment(env);
        let mut scoped = paths.clone();
        scoped.target = Some(target.clone());
        if matches!(cli.command, Command::Unmanage { .. }) {
            scoped.release_targets = request_targets.clone();
        }
        let result = super::dispatch_one(cli, &scoped_env, ui, scoped);
        let (mut report, error) = match result {
            Ok(result) => result,
            Err(error) => (Report::new(json!({}), String::new()), Some(error)),
        };
        let stop = error.as_ref().is_some_and(|error| match error {
            Error::Io { path, .. } => path.starts_with(&paths.root),
            Error::ConfigCorrupt { .. }
            | Error::StateCorrupt { .. }
            | Error::SchemaUnsupported { .. } => true,
            Error::Target(
                TargetError::StoreCorrupt
                | TargetError::SchemaUnsupported
                | TargetError::ReferenceUnknown
                | TargetError::HarnessMismatch,
            ) => true,
            _ => false,
        });
        let location = target.file(env).ok();
        for problem in &mut report.problems {
            problem.target = Some(target.id.clone());
            problem.harness = Some(target.harness);
            problem.location = location.clone();
        }
        if matches!(cli.command, Command::Next)
            && let Some(command) = report.data["command"].as_str()
        {
            let targeted = [
                " sync",
                " adopt",
                " inventory",
                " status",
                " doctor",
                " unmanage",
                " uninstall",
                " select",
                " unselect",
                " resolve",
            ]
            .iter()
            .any(|verb| command.contains(verb));
            if targeted {
                let updated = format!("{command} --target {}", target.id);
                report.text = report.text.replace(command, &updated);
                report.data["command"] = json!(updated);
            }
        }
        report.data["target"] = json!(target.id);
        report.data["harness"] = json!(target.harness);
        report.data["file"] = json!(location);
        text.push_str(&format!(
            "{} ({}) {}\n{}",
            target.id,
            target.harness.as_str(),
            location
                .as_deref()
                .unwrap_or_else(|| std::path::Path::new("<unavailable>"))
                .display(),
            report.text
        ));
        if !text.ends_with('\n') {
            text.push('\n');
        }
        if let Some(error) = &error {
            text.push_str(&format!("{}: {}\n", target.id, error.message()));
            if aggregate.as_ref().is_none_or(|old| {
                crate::mcp::sync::rank(error.exit_code()) > crate::mcp::sync::rank(old.exit_code())
            }) {
                aggregate = Some(error.clone());
            }
        }
        values.push(json!({"target":target.id,"harness":target.harness,"file":location,"data":report.data,"error":error.as_ref().map(Error::to_json)}));
        problems.extend(report.problems);
        // A corrupt shared store or persistence failure forbids further mutation.
        if stop {
            break;
        }
    }
    Ok((
        Report {
            data: json!({"targets":values}),
            text,
            problems,
        },
        aggregate,
    ))
}
