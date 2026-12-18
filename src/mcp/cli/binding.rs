//! `bind` and `unbind`: machine-local credential bindings (ADR 0015).
//!
//! `bind` connects a selected, approved HTTP server to a header helper the
//! user owns, per target; `unbind` removes that. Both write only
//! `bindings.toml`, under the store lock and only without `--dry-run`; they
//! never sync. Their previews are the one place besides adoption that shows
//! a helper's `command` and `args`, which can hold secret-manager
//! references.
//!
//! `bind --from-harness` takes each target's helper from its existing
//! same-name entry: the user scope, else a Claude Code local-scope entry
//! (its helper is the one local-scope value Dalo reads), never a project's
//! `.mcp.json`. A target without a usable helper is listed as
//! `binding_no_native_helper` and nothing is written for it.

use std::path::Path;

use serde_json::{Value, json};

use super::{Cli, Command, Ui};
use crate::mcp::adapter::{self, Adapter, DiscoveredScope, NativeHelper, Scope};
use crate::mcp::approval;
use crate::mcp::binding::{self, Binding, HELPER_TIME_LIMIT_SECONDS, HeaderHelper, origin_of};
use crate::mcp::config::Harness;
use crate::mcp::definition::{Auth, Definition, Transport, is_non_loopback_http, is_valid_name};
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::hashkey;
use crate::mcp::next::Recovery;
use crate::mcp::output::Report;
use crate::mcp::resolver::{HoldReason, Status};
use crate::mcp::source::{inherited, load_resolution};
use crate::mcp::state::{Record, RecordKey, State};
use crate::mcp::store::{Environment, StoreLock, StorePaths};
use crate::mcp::suggest::suggest;
use crate::mcp::target::{Registry, Target, TargetState};

#[cfg(test)]
mod tests;

/// The help examples of `bind`.
pub(super) const BIND_EXAMPLES: &str = "Examples:\n  \
    dalo mcp bind stellara --headers-helper ~/.local/bin/stellara-headers --dry-run\n  \
    dalo mcp bind stellara --from-harness --dry-run\n  \
    dalo mcp bind stellara --headers-helper ~/.local/bin/mcp-headers --arg stellara\n  \
    dalo mcp bind stellara --headers-helper ~/bin/claude-headers --target default-claude\n  \
    dalo mcp sync --take-over stellara --target default-claude";

/// The help examples of `unbind`.
pub(super) const UNBIND_EXAMPLES: &str = "Examples:\n  \
    dalo mcp unbind stellara --dry-run\n  \
    dalo mcp unbind stellara --target default-codex";

/// What the next sync does with a bound target's entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// The entry is managed and unchanged, or absent: a plain sync writes it.
    Sync,
    /// The entry is an unmanaged same-name collision or a drifted managed
    /// entry: only `sync --take-over` replaces it.
    TakeOver,
}

impl Next {
    fn as_str(self) -> &'static str {
        match self {
            Next::Sync => "sync",
            Next::TakeOver => "take_over",
        }
    }
}

/// Where the helper of one target comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapturedFrom {
    /// The user-scope entry.
    User,
    /// A Claude Code local-scope entry.
    Local,
}

impl CapturedFrom {
    fn as_str(self) -> &'static str {
        match self {
            CapturedFrom::User => "user",
            CapturedFrom::Local => "local",
        }
    }
}

/// A helper captured from a target's existing entry.
struct Captured {
    helper: HeaderHelper,
    from: CapturedFrom,
    /// The projects whose local-scope entry keeps shadowing the user entry.
    shadowing: Vec<std::path::PathBuf>,
}

/// The preview of one target of `bind`.
struct TargetPlan {
    target: Target,
    helper: HeaderHelper,
    captured_from: Option<CapturedFrom>,
    key: &'static str,
    origin: String,
    insecure: bool,
    replaces: Option<String>,
    current_helper: Option<Value>,
    dropped_timeout: Option<&'static str>,
    next: Next,
    previous: Option<Binding>,
}

/// Runs `bind` or `unbind`. `--target` names the targets to bind; without
/// it, every target that selects the server (`bind`) or has a binding of it
/// (`unbind`).
pub(super) fn run(
    cli: &Cli,
    env: &Environment,
    ui: &mut Ui<'_>,
    paths: &StorePaths,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let report = match &cli.command {
        Command::Bind {
            server,
            headers_helper,
            args,
            ..
        } => bind(cli, env, ui, paths, server, headers_helper.as_deref(), args)?,
        Command::Unbind { server } => unbind(cli, env, ui, paths, server)?,
        _ => unreachable!("only bind and unbind get here"),
    };
    Ok((report, None))
}

/// Takes the store lock unless dry run, and creates a missing display-hash
/// key under it, as every mutating command does.
fn lock(paths: &StorePaths, ui: &mut Ui<'_>, dry_run: bool) -> Result<Option<StoreLock>> {
    if dry_run {
        return Ok(None);
    }
    let lock = paths.acquire_lock()?;
    if let Some(warning) = hashkey::ensure_under_lock(paths, &lock)? {
        ui.warn(&warning.to_string());
    }
    Ok(Some(lock))
}

fn check_name(server: &str) -> Result<()> {
    if is_valid_name(server) {
        Ok(())
    } else {
        Err(Error::InvalidName {
            what: "server name",
        })
    }
}

fn unsupported(server: &str, why: impl Into<String>) -> Error {
    Error::BindingUnsupported {
        server: server.to_owned(),
        why: why.into(),
    }
}

/// The targets to bind, each with whether it was named explicitly.
fn chosen_targets(cli: &Cli, registry: &Registry, server: &str) -> Result<Vec<(Target, bool)>> {
    let selecting = registry.targets_selecting(server);
    if cli.targets.is_empty() {
        if selecting.is_empty() {
            let selected: std::collections::BTreeSet<String> = registry
                .targets
                .keys()
                .filter_map(|id| registry.view(Some(id)).ok())
                .flat_map(|config| config.selections)
                .map(|selection| selection.server)
                .collect();
            return Err(Error::NotSelected {
                server: server.to_owned(),
                suggestions: suggest(server, selected),
            });
        }
        return Ok(selecting
            .into_iter()
            .map(|target| (target.clone(), false))
            .collect());
    }
    let mut chosen = Vec::new();
    for id in &cli.targets {
        let target = registry
            .targets
            .get(id)
            .ok_or(Error::Target(TargetError::Unknown))?;
        if !selecting.iter().any(|selected| selected.id == *id) {
            return Err(Error::NotSelected {
                server: server.to_owned(),
                suggestions: Vec::new(),
            });
        }
        if !chosen
            .iter()
            .any(|(known, _): &(Target, bool)| known.id == *id)
        {
            chosen.push((target.clone(), true));
        }
    }
    Ok(chosen)
}

/// The resolved, approved definition of a server in a target's view.
fn resolved_definition(
    paths: &StorePaths,
    registry: &Registry,
    approvals: &approval::Approvals,
    target: &Target,
    server: &str,
) -> Result<Definition> {
    let mut config = registry.view(Some(&target.id))?;
    inherited::extend(paths, &mut config)?;
    let resolution = load_resolution(paths, &config, approvals);
    let resolved = resolution
        .servers
        .into_iter()
        .find(|resolved| resolved.name == server && resolved.harnesses.contains(target.harness))
        .ok_or_else(|| Error::NotSelected {
            server: server.to_owned(),
            suggestions: Vec::new(),
        })?;
    match (resolved.status, resolved.definition) {
        (Status::Resolved, Some(definition)) => Ok(definition),
        (Status::Hold, _) => {
            let why = match resolved.reason {
                Some(HoldReason::PendingApproval) => format!(
                    "its definition is held (pending_approval); approve it first with `dalo mcp approve {server} --dry-run`"
                ),
                Some(HoldReason::RiskNotAccepted) => format!(
                    "its definition is held (risk_not_accepted); `dalo mcp approve {server} --dry-run` shows the findings"
                ),
                Some(HoldReason::SourceUnavailable) => {
                    "its definition is held (source_unavailable)".to_owned()
                }
                Some(HoldReason::InvalidWinner) | None => {
                    "its definition is held (invalid_winner)".to_owned()
                }
            };
            Err(unsupported(server, why))
        }
        (Status::Revoked, _) => Err(unsupported(server, "its approval is revoked")),
        (Status::NotOffered, _) => Err(unsupported(server, "no source offers it")),
        (Status::Resolved, None) => Err(unsupported(server, "its definition is invalid")),
    }
}

/// The environment-based auth a bound entry no longer renders, as the
/// harness spells it; `None` for `auth = none`.
fn replaced_auth(harness: Harness, auth: &Auth) -> Option<String> {
    match (harness, auth) {
        (Harness::Claude, Auth::BearerEnv { var, .. }) => {
            Some(format!("headers.Authorization = \"Bearer ${{{var}}}\""))
        }
        (Harness::Claude, Auth::HeaderEnv { header, var }) => {
            Some(format!("headers.{header} = \"${{{var}}}\""))
        }
        (_, Auth::BearerEnv { var, .. }) => Some(format!("bearer_token_env_var = \"{var}\"")),
        (_, Auth::HeaderEnv { header, var }) => {
            Some(format!("env_http_headers.{header} = \"{var}\""))
        }
        _ => None,
    }
}

/// The native timeout key a take-over drops: the current entry sets it by
/// hand and the definition does not.
fn dropped_timeout(
    harness: Harness,
    current: &Value,
    definition: &Definition,
) -> Option<&'static str> {
    let key = match harness {
        Harness::Codex => "startup_timeout_sec",
        Harness::Claude => "timeout",
        Harness::Antigravity => return None,
    };
    let defined = definition
        .overrides
        .get(harness.as_str())
        .is_some_and(|table| table.contains_key(key));
    (current.get(key).is_some() && !defined).then_some(key)
}

/// The native helper of the current entry: its `command` and `args` when it
/// splits into one absolute command with literal arguments; otherwise only
/// that one is present and unusable. A value that does not split is never
/// shown: it can hold an inline secret, and the redaction contract
/// ([`crate::mcp::redact`]) lets a preview show only a parsed helper.
fn current_helper(harness: Harness, current: &Value) -> Option<Value> {
    let keys: &[&str] = match harness {
        Harness::Claude => &["headersHelper", "headers_helper"],
        Harness::Codex => &["http_headers_helper"],
        Harness::Antigravity => &[],
    };
    let value = keys.iter().find_map(|key| current.get(*key))?;
    Some(
        match value.as_str().and_then(HeaderHelper::from_shell_command) {
            Some(helper) => helper_json(&helper),
            None => json!({ "present": true, "usable": false }),
        },
    )
}

fn helper_json(helper: &HeaderHelper) -> Value {
    json!({ "command": helper.command, "args": helper.args })
}

/// Reads the target's user-scope entry: its raw value, and what the next
/// sync does with it.
fn current_entry(
    adapter: &dyn Adapter,
    target: &Target,
    env: &Environment,
    store_root: &Path,
    state: &State,
    server: &str,
) -> (Option<Value>, Next) {
    let scoped = target.environment(env);
    let Some(read) = adapter
        .discover(&scoped, store_root)
        .into_iter()
        .find(|read| read.scope == DiscoveredScope::User)
    else {
        return (None, Next::Sync);
    };
    let raw = read
        .entries
        .get(server)
        .and_then(|entry| entry.raw.as_ref())
        .map(|raw| raw.value().clone());
    let actual = read
        .read
        .as_ref()
        .and_then(|harness| harness.entries.get(server));
    let record = state.records.get(&RecordKey {
        harness: target.harness,
        scope: Scope::User,
        name: server.to_owned(),
    });
    let next = match (record.and_then(Record::hashes), actual) {
        (None, Some(_)) => Next::TakeOver,
        (Some(hashes), Some(actual)) => {
            let local = record.is_some_and(|record| {
                record.meta.policy_ownership == adapter::codex::ownership::PolicyOwnership::Local
            });
            let hash = if local {
                raw.as_ref()
                    .and_then(adapter::codex::ownership::connection_hash)
            } else {
                Some(actual.hash.clone())
            };
            if hash.as_deref() == Some(hashes.readback.as_str()) {
                Next::Sync
            } else {
                Next::TakeOver
            }
        }
        _ => Next::Sync,
    };
    (raw, next)
}

/// Why a target's helper cannot be captured, for `binding_no_native_helper`.
fn capture(
    adapter: &dyn Adapter,
    target: &Target,
    env: &Environment,
    store_root: &Path,
    server: &str,
) -> std::result::Result<Captured, &'static str> {
    let scoped = target.environment(env);
    // The store root as the repository root: no project scope is read.
    let reads = adapter.discover(&scoped, store_root);
    let keys = adapter.native_helper_keys();
    let user = reads
        .iter()
        .find(|read| read.scope == DiscoveredScope::User)
        .and_then(|read| read.entries.get(server));
    match user.map(|entry| adapter::native_helper(keys, entry)) {
        Some(NativeHelper::Captured(helper)) => {
            return Ok(Captured {
                helper,
                from: CapturedFrom::User,
                shadowing: Vec::new(),
            });
        }
        Some(NativeHelper::Unusable) => {
            return Err(
                "its helper is not one absolute command with literal arguments; bind it explicitly",
            );
        }
        Some(NativeHelper::Absent) | None => {}
    }
    let mut found: Vec<(std::path::PathBuf, NativeHelper)> = reads
        .iter()
        .filter_map(|read| match &read.scope {
            DiscoveredScope::Local { project } => {
                let entry = read.entries.get(server)?;
                entry
                    .local_helper
                    .is_some()
                    .then(|| (project.clone(), adapter::native_helper(keys, entry)))
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let helpers: Vec<&HeaderHelper> = found
        .iter()
        .filter_map(|(_, helper)| match helper {
            NativeHelper::Captured(helper) => Some(helper),
            _ => None,
        })
        .collect();
    match helpers.split_first() {
        // Every project's helper must be usable and the same one.
        Some((first, rest))
            if helpers.len() == found.len() && rest.iter().all(|other| other == first) =>
        {
            Ok(Captured {
                helper: (*first).clone(),
                from: CapturedFrom::Local,
                shadowing: found.into_iter().map(|(project, _)| project).collect(),
            })
        }
        Some(_) => Err(
            "the local-scope entries of several projects have different or unusable helpers; bind it explicitly",
        ),
        None if !found.is_empty() => Err(
            "its local-scope helper is not one absolute command with literal arguments; bind it explicitly",
        ),
        None if user.is_some() => Err("its entry has no header helper"),
        None => Err("it has no same-name entry"),
    }
}

/// The commands of `bind` and `unbind`: the user's store flag, and the
/// targets named in the words, since one command can name several.
fn recovery(cli: &Cli, env: &Environment) -> Recovery {
    Recovery::new(cli.store.as_deref().and_then(Path::parent), env, None)
}

/// A command for the text output: as it is when it prints on one line.
fn printable(command: Option<&str>) -> &str {
    command
        .and_then(crate::term::printable_command)
        .unwrap_or(crate::term::UNPRINTABLE_COMMAND)
}

/// The sync command that applies a binding change to the targets; `None`
/// when the store path cannot be carried. `explicit` tells whether the
/// user named the targets.
fn sync_hint(
    recovery: &Recovery,
    server: &str,
    targets: &[&Target],
    take_over: bool,
    explicit: bool,
) -> Option<String> {
    let mut words = if take_over {
        format!("sync --take-over {server}")
    } else {
        "sync".to_owned()
    };
    // A named target is synced only when it is named; then every target is.
    // Targets the user named stay named, default ones included, and a
    // take-over always names its targets: without them it would also take
    // over the entries of the targets this command did not change.
    if take_over || explicit || targets.iter().any(|target| target.config_dir.is_some()) {
        for target in targets {
            words.push_str(&format!(
                " --target {}",
                crate::error::shell_quote_argument(&target.id)
            ));
        }
    }
    recovery.command(&words)
}

/// The helper `--headers-helper` and `--arg` give, checked.
fn given_helper(
    env: &Environment,
    helper_path: &Path,
    args: &[String],
    warnings: &mut Vec<String>,
) -> Result<HeaderHelper> {
    // A quoted `~` the shell did not expand; a relative path stays refused.
    let helper_path = if helper_path.starts_with("~") {
        env.absolute(helper_path)?
    } else {
        helper_path.to_path_buf()
    };
    let command = helper_path.to_str().ok_or(Error::BindingCommandInvalid {
        why: "the path is not valid UTF-8",
    })?;
    warnings.extend(binding::check_command(command)?);
    binding::check_args(args)?;
    Ok(HeaderHelper {
        command: command.to_owned(),
        args: args.to_vec(),
    })
}

/// A target `bind` leaves out, with why and the command that binds it.
fn skip(target: &Target, reason: &str, why: String, command: Option<String>) -> Value {
    json!({
        "target": target.id,
        "harness": target.harness,
        "reason": reason,
        "why": why,
        "command": command,
    })
}

fn bind(
    cli: &Cli,
    env: &Environment,
    ui: &mut Ui<'_>,
    paths: &StorePaths,
    server: &str,
    helper_path: Option<&Path>,
    args: &[String],
) -> Result<Report> {
    check_name(server)?;
    let mut warnings = Vec::new();
    let given = helper_path
        .map(|path| given_helper(env, path, args, &mut warnings))
        .transpose()?;
    let dry_run = cli.dry_run;
    let lock = lock(paths, ui, dry_run)?;
    let registry = Registry::load(paths)?;
    let full = TargetState::load(paths, &registry)?;
    let approvals = approval::load(paths)?;
    let mut bindings = binding::load(paths)?;
    let mut planned: Vec<TargetPlan> = Vec::new();
    let mut skipped: Vec<Value> = Vec::new();
    let mut notices: Vec<String> = Vec::new();
    // The error when no target can be bound: the first skip for a captured
    // helper that cannot run (`binding_command_invalid`), the more specific
    // one, else the first for a missing helper (`binding_no_native_helper`).
    let mut cannot_run: Option<Error> = None;
    let mut no_helper: Option<Error> = None;
    for (target, explicit) in chosen_targets(cli, &registry, server)? {
        let adapter = adapter::adapter_for(target.harness).expect("registered harness");
        let definition = resolved_definition(paths, &registry, &approvals, &target, server)?;
        let (url, auth) = match &definition.transport {
            Transport::Stdio { .. } => {
                return Err(unsupported(
                    server,
                    "it is a stdio server; a header helper applies to HTTP servers only",
                ));
            }
            Transport::Http {
                auth: Auth::OAuth { .. },
                ..
            } => {
                return Err(Error::BindingAuthConflict {
                    server: server.to_owned(),
                });
            }
            Transport::Http { url, auth, .. } => (url, auth),
        };
        let Some(key) = adapter.headers_helper_key() else {
            let why = format!(
                "{} has no header helper setting (target `{}`)",
                target.harness.as_str(),
                target.id
            );
            if explicit {
                return Err(unsupported(server, why));
            }
            skipped.push(skip(&target, binding::UNSUPPORTED, why, None));
            continue;
        };
        let origin = origin_of(url)
            .ok_or_else(|| unsupported(server, "its URL has no http or https origin"))?;
        let (helper, captured_from) = match &given {
            Some(helper) => (helper.clone(), None),
            None => {
                let manual = recovery(cli, env).command(&format!(
                    "bind {server} --headers-helper <path> --target {}",
                    target.id
                ));
                let captured = match capture(adapter, &target, env, &paths.root, server) {
                    Ok(captured) => captured,
                    Err(why) => {
                        no_helper.get_or_insert_with(|| Error::BindingNoNativeHelper {
                            server: server.to_owned(),
                            target: target.id.clone(),
                        });
                        skipped.push(skip(
                            &target,
                            "binding_no_native_helper",
                            why.to_owned(),
                            manual,
                        ));
                        continue;
                    }
                };
                match binding::check_command(&captured.helper.command) {
                    Ok(found) => warnings.extend(found),
                    Err(Error::BindingCommandInvalid { why }) => {
                        cannot_run.get_or_insert(Error::BindingCommandInvalid { why });
                        skipped.push(skip(
                            &target,
                            "binding_command_invalid",
                            format!("its helper cannot run: {why}"),
                            manual,
                        ));
                        continue;
                    }
                    Err(error) => return Err(error),
                }
                for project in &captured.shadowing {
                    notices.push(format!(
                        "`{server}` is shadowed by a local-scope entry in the project {}; the harness uses that entry there; remove it from that project so the bound user-scope entry applies",
                        project.display()
                    ));
                }
                (captured.helper, Some(captured.from))
            }
        };
        let state = full.view(Some(&target.id));
        let (raw, next) = current_entry(adapter, &target, env, &paths.root, &state, server);
        planned.push(TargetPlan {
            helper,
            captured_from,
            key,
            origin,
            insecure: is_non_loopback_http(url),
            replaces: replaced_auth(target.harness, auth),
            current_helper: raw
                .as_ref()
                .and_then(|raw| current_helper(target.harness, raw)),
            dropped_timeout: raw
                .as_ref()
                .and_then(|raw| dropped_timeout(target.harness, raw, &definition)),
            next,
            previous: None,
            target,
        });
    }
    if planned.is_empty() {
        if let Some(refusal) = cannot_run.or(no_helper) {
            return Err(refusal);
        }
        return Err(unsupported(
            server,
            "none of the targets that select it has a header helper setting",
        ));
    }
    let now = crate::mcp::state::now();
    for plan in &mut planned {
        plan.previous = bindings.bind(server, &plan.target.id, &plan.helper, &plan.origin, now);
    }
    if planned.iter().any(|plan| plan.insecure) {
        warnings.push(format!(
            "`{server}` uses plain http to a non-loopback host; the helper's headers are sent unencrypted"
        ));
    }
    if let Some(lock) = &lock
        && let Some(warning) = binding::save(paths, lock, &bindings)?
    {
        ui.warn(&warning.to_string());
    }
    for warning in &warnings {
        ui.warn(warning);
    }
    let targets: Vec<&Target> = planned.iter().map(|plan| &plan.target).collect();
    let take_over = planned.iter().any(|plan| plan.next == Next::TakeOver);
    let hint = sync_hint(
        &recovery(cli, env),
        server,
        &targets,
        take_over,
        !cli.targets.is_empty(),
    );
    Ok(Report::new(
        json!({
            "action": "bind",
            "server": server,
            "dry_run": dry_run,
            "from_harness": given.is_none(),
            "credential_binding": {
                "kind": "headers_helper",
                "command": given.as_ref().map(|helper| &helper.command),
                "args": given.as_ref().map(|helper| &helper.args),
            },
            "targets": planned.iter().map(|plan| json!({
                "target": plan.target.id,
                "harness": plan.target.harness,
                "origin": plan.origin,
                "native_key": plan.key,
                "command": plan.helper.command,
                "args": plan.helper.args,
                "value": plan.helper.shell_command(),
                "captured_from": plan.captured_from.map(CapturedFrom::as_str),
                "replaces": plan.replaces,
                "previous": plan.previous.as_ref().map(|previous| json!({
                    "command": previous.helper.command,
                    "args": previous.helper.args,
                    "origin": previous.origin,
                })),
                "current_helper": plan.current_helper,
                "dropped_timeout": plan.dropped_timeout,
                "next": plan.next.as_str(),
            })).collect::<Vec<_>>(),
            "skipped": skipped,
            "notices": notices,
            "helper_time_limit_seconds": HELPER_TIME_LIMIT_SECONDS,
            // A string as in 2.1.0: empty when no command can carry the
            // store path, which `command_available` tells.
            "command": hint.clone().unwrap_or_default(),
            "command_available": hint.is_some(),
        }),
        bind_text(
            server,
            dry_run,
            &planned,
            &skipped,
            &notices,
            hint.as_deref(),
        ),
    ))
}

fn bind_text(
    server: &str,
    dry_run: bool,
    planned: &[TargetPlan],
    skipped: &[Value],
    notices: &[String],
    hint: Option<&str>,
) -> String {
    let mut text = format!(
        "{} `{server}` to a header helper on this machine:",
        if dry_run {
            "Dry run: would bind"
        } else {
            "Bound"
        }
    );
    for plan in planned {
        text.push_str(&format!(
            "\n  {} ({}): {} = {}\n    origin: {}",
            plan.target.id,
            plan.target.harness.as_str(),
            plan.key,
            plan.helper.shell_command(),
            plan.origin
        ));
        if let Some(from) = plan.captured_from {
            text.push_str(&format!(
                "\n    captured from the {}-scope entry",
                from.as_str()
            ));
        }
        if let Some(replaces) = &plan.replaces {
            text.push_str(&format!("\n    replaces: {replaces}"));
        }
        if let Some(previous) = &plan.previous {
            text.push_str(&format!(
                "\n    previously: {}",
                previous.helper.shell_command()
            ));
        }
        if let Some(current) = &plan.current_helper {
            let shown = match current.get("command").and_then(Value::as_str) {
                Some(_) => current.to_string(),
                None => "present, not one absolute command with literal arguments (not shown)"
                    .to_owned(),
            };
            text.push_str(&format!("\n    current entry's helper: {shown}"));
        }
        if let Some(key) = plan.dropped_timeout {
            text.push_str(&format!(
                "\n    the current entry's hand-set `{key}` is dropped by the take-over; the definition does not set it"
            ));
        }
    }
    for skip in skipped {
        text.push_str(&format!(
            "\n  skipped {} ({}): {}: {}",
            skip["target"].as_str().unwrap_or_default(),
            skip["harness"].as_str().unwrap_or_default(),
            skip["reason"].as_str().unwrap_or_default(),
            skip["why"].as_str().unwrap_or_default()
        ));
        if let Some(command) = skip["command"].as_str() {
            text.push_str(&format!("\n    bind it with: {}", printable(Some(command))));
        }
    }
    for notice in notices {
        text.push_str(&format!("\nnotice: {notice}"));
    }
    text.push_str(&format!(
        "\nClaude Code and Codex give the helper a fixed {HELPER_TIME_LIMIT_SECONDS} s per connection; a slow helper fails (Claude Code connects without the headers, Codex skips the server), so use a caching helper.\nNext: {}",
        printable(hint)
    ));
    text
}

fn unbind(
    cli: &Cli,
    env: &Environment,
    ui: &mut Ui<'_>,
    paths: &StorePaths,
    server: &str,
) -> Result<Report> {
    check_name(server)?;
    let dry_run = cli.dry_run;
    let lock = lock(paths, ui, dry_run)?;
    let registry = Registry::load(paths)?;
    let mut bindings = binding::load(paths)?;
    let ids: Vec<String> = if cli.targets.is_empty() {
        bindings
            .iter()
            .filter(|binding| binding.server == server)
            .flat_map(|binding| binding.targets.iter().cloned())
            .collect()
    } else {
        for id in &cli.targets {
            if !registry.targets.contains_key(id) && bindings.get(server, id).is_none() {
                return Err(Error::Target(TargetError::Unknown));
            }
        }
        // A target named twice is removed once, not also listed as unbound.
        cli.targets
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<String>>()
            .into_iter()
            .collect()
    };
    let mut removed = Vec::new();
    let mut not_bound = Vec::new();
    for id in ids {
        match bindings.unbind(server, &id) {
            Some(binding) => removed.push((id, binding)),
            None => not_bound.push(id),
        }
    }
    if let (Some(lock), false) = (&lock, removed.is_empty())
        && let Some(warning) = binding::save(paths, lock, &bindings)?
    {
        ui.warn(&warning.to_string());
    }
    let harness = |id: &str| registry.targets.get(id).map(|target| target.harness);
    let synced: Vec<&Target> = removed
        .iter()
        .filter_map(|(id, _)| registry.targets.get(id))
        .collect();
    let hint = (!synced.is_empty())
        .then(|| {
            sync_hint(
                &recovery(cli, env),
                server,
                &synced,
                false,
                !cli.targets.is_empty(),
            )
        })
        .flatten();
    let mut text = if removed.is_empty() {
        format!("`{server}` has no credential binding to remove.")
    } else {
        format!(
            "{} the credential binding of `{server}`:",
            if dry_run {
                "Dry run: would remove"
            } else {
                "Removed"
            }
        )
    };
    for (id, binding) in &removed {
        text.push_str(&format!(
            "\n  {id} ({}): {}\n    origin: {}",
            harness(id).map_or("unregistered target", Harness::as_str),
            binding.helper.shell_command(),
            binding.origin
        ));
    }
    for id in &not_bound {
        text.push_str(&format!("\n  {id}: not bound"));
    }
    if let Some(hint) = &hint {
        text.push_str(&format!(
            "\nThe next sync renders the definition's environment-based auth again.\nNext: {}",
            printable(Some(hint))
        ));
    }
    Ok(Report::new(
        json!({
            "action": "unbind",
            "server": server,
            "dry_run": dry_run,
            "removed": removed.iter().map(|(id, binding)| json!({
                "target": id,
                "harness": harness(id),
                "command": binding.helper.command,
                "args": binding.helper.args,
                "origin": binding.origin,
            })).collect::<Vec<_>>(),
            "not_bound": not_bound,
            "command": hint,
        }),
        text,
    ))
}
