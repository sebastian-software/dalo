//! The checks of the Git sources and their store files: `lock`,
//! `approvals`, `source-leftover`, `git` and `pending-approval`. Like every
//! doctor check they run nothing: `git` is only looked up on `PATH`, and the
//! approval state comes from the shared resolution.

use std::collections::BTreeMap;
use std::fs;

use crate::mcp::approval::{self, OrphanKind};
use crate::mcp::config::{Config, LOCAL_SOURCE_ID, SourceKind};
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::Error;
use crate::mcp::git::Git;
use crate::mcp::lockfile::{self, LockFile};
use crate::mcp::resolver::{HoldReason, Resolution, Status, orphan_message};
use crate::mcp::source::git_source::{self, SourcesDir};
use crate::mcp::source::{ReadInputs, orphaned_approvals};
use crate::mcp::store::{Environment, StorePaths};

use super::{Check, CheckId};

pub(super) fn insecure_http_checks(resolution: &Resolution) -> Vec<Check> {
    resolution.servers.iter().filter_map(|server| {
        let findings = server.definition.as_ref().map(crate::mcp::audit::audit)
            .or_else(|| server.gated.as_ref().map(|gated| gated.findings.clone()))
            .unwrap_or_default();
        findings.iter().any(|finding| finding.rule == crate::mcp::audit::AuditRule::InsecureHttp).then(|| {
            Check::warn(CheckId::InsecureHttp, format!("`{}`: {}", server.name, crate::mcp::audit::INSECURE_HTTP_WARNING))
                .code("insecure-http")
                .server(&server.name)
                .hint("use HTTPS via a TLS reverse proxy; opting out does not remove a managed entry: unselect it and sync, or revoke its Git approval and sync")
        })
    }).collect()
}

/// The `lock` and `approvals` checks. Returns the loaded files, or `None`
/// when one of them is corrupt; the checks that need the store are then
/// left out, as for a corrupt `config.toml`. Orphaned approvals need
/// `config`; without it only the file is checked.
pub(super) fn file_checks(
    paths: &StorePaths,
    config: Option<&Config>,
    checks: &mut Vec<Check>,
) -> Option<ReadInputs> {
    let lock = match lockfile::load(paths) {
        Ok(lock) => {
            let pins = lock.pins().count();
            checks.push(Check::ok(
                CheckId::Lock,
                if pins == 0 {
                    "lock.toml holds no pin (no Git source is pinned)".to_owned()
                } else {
                    format!(
                        "lock.toml is valid ({pins} pin{})",
                        if pins == 1 { "" } else { "s" }
                    )
                },
            ));
            Some(lock)
        }
        Err(error) => {
            checks.push(Check::error(CheckId::Lock, &error).hint(
                "fix lock.toml by hand (dalo mcp never rewrites a corrupt file); the checks that need the store are skipped",
            ));
            None
        }
    };
    let approvals = match approval::load(paths) {
        Ok(approvals) => {
            let orphaned = config
                .map(|config| orphaned_approvals(config, &approvals))
                .unwrap_or_default();
            if config.is_none() {
                // Without `config.toml` the sources are unknown, so the
                // orphan check cannot run.
                checks.push(Check::ok(
                    CheckId::Approvals,
                    "approvals.toml is valid; whether its entries belong to registered Git sources is not checked, because config.toml cannot be read",
                ));
            } else if orphaned.is_empty() {
                checks.push(Check::ok(
                    CheckId::Approvals,
                    "approvals.toml is valid; every approval, accepted risk and revoked marker belongs to a registered Git source with its recorded URL",
                ));
            }
            for orphan in orphaned {
                let hint = match orphan.kind {
                    OrphanKind::Approval => {
                        "it applies to nothing; re-adding the source with the same URL makes it apply again, another URL never does; delete its entries from approvals.toml by hand to drop it"
                    }
                    OrphanKind::Revoked => {
                        "it still blocks the server from that source id, whatever its URL (a revoke is never undone by re-adding the source), and while the id is not a registered Git source it revokes the server when no source offers it; approve the server from the source to clear it, or delete the marker from approvals.toml by hand"
                    }
                };
                checks.push(
                    Check::warn(CheckId::Approvals, orphan_message(&orphan))
                        .code("orphaned-approval")
                        .hint(hint)
                        .server(&orphan.key.server),
                );
            }
            Some(approvals)
        }
        Err(error) => {
            checks.push(Check::error(CheckId::Approvals, &error).hint(
                "fix approvals.toml by hand (dalo mcp never rewrites a corrupt file); the checks that need the store are skipped",
            ));
            None
        }
    };
    Some(ReadInputs {
        lock: lock?,
        approvals: approvals?,
    })
}

/// The `source-leftover` check: one `warn` per id with leftover Git-source
/// state, a pin in `lock.toml` or a `sources/<id>` entry of any kind (a
/// plain file or a symlink included, which `source remove <id>` also
/// unlinks) whose name passes the name rule, while `config.toml` registers
/// no Git source with that id (a `source remove` that failed after
/// unregistering it). `local` and every entry failing the name rule (such
/// as `.tmp-*`) are ignored. A `sources` entry that is not a real
/// directory, or cannot be read, is one
/// `warn` with its error code, and nothing is scanned. Read-only; no
/// findings means no check (the caller adds the `ok`).
pub(super) fn leftover_checks(paths: &StorePaths, config: &Config, lock: &LockFile) -> Vec<Check> {
    let unreadable = |error: &Error, hint: &str| {
        vec![
            Check::warn(
                CheckId::SourceLeftover,
                format!("{error}; leftover state of removed Git sources is not checked"),
            )
            .code(error.code())
            .hint(hint),
        ]
    };
    let entries = match git_source::sources_dir_state(paths) {
        Ok(SourcesDir::Missing) => Vec::new(),
        Ok(SourcesDir::Present) => match fs::read_dir(&paths.sources)
            .and_then(|entries| entries.collect::<std::io::Result<Vec<_>>>())
        {
            Ok(entries) => entries,
            Err(error) => {
                let error = Error::io("read", &paths.sources, &error);
                return unreadable(&error, "make the directory readable for your user");
            }
        },
        Err(error) => {
            return unreadable(
                &error,
                "replace it with a real directory inside the store; dalo mcp never follows a symlink there",
            );
        }
    };
    // id -> (pin, checkout)
    let mut found: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for (id, _) in lock.pins() {
        found.entry(id.to_owned()).or_default().0 = true;
    }
    for entry in entries {
        if let Some(name) = entry.file_name().to_str()
            && is_valid_name(name)
        {
            found.entry(name.to_owned()).or_default().1 = true;
        }
    }
    found
        .into_iter()
        .filter(|(id, _)| id != LOCAL_SOURCE_ID)
        .filter_map(|(id, (pin, checkout))| {
            let registered = config.source(&id);
            if registered.is_some_and(|source| source.kind() == SourceKind::Git) {
                return None;
            }
            let what = match (pin, checkout) {
                (true, true) => format!("its pin in lock.toml and sources/{id} remain"),
                (true, false) => "its pin in lock.toml remains".to_owned(),
                _ => format!("sources/{id} remains"),
            };
            let check = if registered.is_some() {
                Check::warn(
                    CheckId::SourceLeftover,
                    format!("`{id}` is registered as a directory source, but state of a removed Git source `{id}` is left: {what}"),
                )
                .hint(format!(
                    "remove the directory source with `dalo mcp source remove {id}`, then run `dalo mcp source remove {id}` again to clean the Git leftover (to keep the directory source, register it again afterwards with `dalo mcp source add <path> --id {id} --priority <n>`), or replace it with `dalo mcp source add-git`"
                ))
            } else {
                Check::warn(
                    CheckId::SourceLeftover,
                    format!("Git source `{id}` is not registered, but {what} (a removal that did not finish)"),
                )
                .hint(format!("dalo mcp source remove {id}"))
            };
            Some(check.code("source-leftover"))
        })
        .collect()
}

/// The `git` check: `warn` when a Git source is registered and `git` is not
/// on `PATH`. Nothing is run.
pub(super) fn git_check(config: &Config, env: &Environment) -> Check {
    let ids: Vec<String> = config
        .sources
        .iter()
        .filter(|source| source.kind() == SourceKind::Git)
        .map(|source| format!("`{}`", source.id))
        .collect();
    if ids.is_empty() {
        return Check::ok(
            CheckId::Git,
            "no Git source is registered, so `git` is not needed",
        );
    }
    let ids = ids.join(", ");
    match Git::locate(env) {
        Ok(_) => Check::ok(
            CheckId::Git,
            format!("`git` is on PATH for the Git sources {ids}; read-only commands never run it"),
        ),
        Err(error) => {
            let mut check = Check::warn(
                CheckId::Git,
                format!("`git` is not on PATH, but the store has the Git sources {ids}"),
            )
            .hint("resolve, status, sync and the other read-only work run from the snapshots without it; `source add-git` and `source refresh` need it, so install git or put it on PATH");
            check.code = Some(error.code());
            check
        }
    }
}

/// The `pending-approval` check: one `warn` per selected server held for
/// approval (`pending-approval` or `risk-not-accepted`).
pub(super) fn pending_checks(resolution: &Resolution) -> Vec<Check> {
    resolution
        .servers
        .iter()
        .filter(|server| server.status == Status::Hold)
        .filter_map(|server| {
            let name = &server.name;
            let source = server.source.as_deref().unwrap_or_default();
            let check = match server.reason? {
                HoldReason::PendingApproval => Check::warn(
                    CheckId::PendingApproval,
                    format!("`{name}` is held: its definition in Git source `{source}` is not approved"),
                )
                .hint(format!(
                    "review it with `dalo mcp approve {name} --dry-run`, then approve it with `--expect <definition_hash>`; until then sync keeps an existing entry unchanged"
                )),
                HoldReason::RiskNotAccepted => Check::warn(
                    CheckId::PendingApproval,
                    format!("`{name}` is held: the audit findings of its definition in Git source `{source}` are not accepted"),
                )
                .hint(format!(
                    "review them with `dalo mcp accept-risk {name} --reason <text> --dry-run`, then run it with `--expect <definition_hash>`; until then sync keeps an existing entry unchanged"
                )),
                HoldReason::InvalidWinner | HoldReason::SourceUnavailable => return None,
            };
            Some(check.server(name))
        })
        .collect()
}
