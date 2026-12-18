//! The checks of the approval store file and the inherited Dalo sources:
//! `approvals`, `git` and `pending_approval`. Like every
//! doctor check they run nothing: `git` is only looked up on `PATH`, and the
//! approval state comes from the shared resolution.

use crate::git::read_only::Git;
use crate::mcp::approval::{self, Approvals, OrphanKind};
use crate::mcp::config::{Config, SourceKind};
use crate::mcp::next::Recovery;
use crate::mcp::resolver::{HoldReason, Resolution, Status, orphan_message};
use crate::mcp::source::orphaned_approvals;
use crate::mcp::store::{Environment, StorePaths};

use super::{Check, CheckId};

pub(super) fn insecure_http_checks(resolution: &Resolution) -> Vec<Check> {
    resolution.servers.iter().filter_map(|server| {
        let findings = server.definition.as_ref().map(crate::mcp::audit::audit)
            .or_else(|| server.gated.as_ref().map(|gated| gated.findings.clone()))
            .unwrap_or_default();
        findings.iter().any(|finding| finding.rule == crate::mcp::audit::AuditRule::InsecureHttp).then(|| {
            Check::warn(CheckId::InsecureHttp, format!("`{}`: {}", server.name, crate::mcp::audit::INSECURE_HTTP_WARNING))
                .code("insecure_http")
                .server(&server.name)
                .hint("use HTTPS via a TLS reverse proxy; opting out does not remove a managed entry: unselect it and sync, or revoke its Git approval and sync")
        })
    }).collect()
}

/// The `approvals` check. Returns the loaded file, or `None` when it is
/// corrupt; the checks that need the store are then left out, as for a
/// corrupt `config.toml`. Orphaned approvals need `config`; without it only
/// the file is checked.
pub(super) fn file_checks(
    paths: &StorePaths,
    config: Option<&Config>,
    checks: &mut Vec<Check>,
) -> Option<Approvals> {
    match approval::load(paths) {
        Ok(approvals) => {
            let orphaned = config
                .map(|config| orphaned_approvals(config, &approvals))
                .unwrap_or_default();
            if config.is_none() {
                // Without `config.toml` the sources are unknown, so the
                // orphan check cannot run.
                checks.push(Check::ok(
                    CheckId::Approvals,
                    "approvals.toml is valid; whether its entries belong to registered inherited Dalo sources is not checked, because config.toml cannot be read",
                ));
            } else if orphaned.is_empty() {
                checks.push(Check::ok(
                    CheckId::Approvals,
                    "approvals.toml is valid; every approval, accepted risk and revoked marker belongs to a registered inherited Dalo source",
                ));
            }
            for orphan in orphaned {
                let hint = match orphan.kind {
                    OrphanKind::Approval => {
                        "it applies to nothing; re-adding the source with the same registration, URL and subpath makes it apply again, any other registration, URL or subpath never does; delete its entries from approvals.toml by hand to drop it"
                    }
                    OrphanKind::Revoked => {
                        "it still blocks the server from that source id (a revoke is never undone by re-adding the source), and while the id is not a registered inherited Dalo source it revokes the server when no source offers it; approve the server from the source to clear it, or delete the marker from approvals.toml by hand"
                    }
                };
                checks.push(
                    Check::warn(CheckId::Approvals, orphan_message(&orphan))
                        .code("orphaned_approval")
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
    }
}

/// The `git` check: `warn` when an inherited Dalo source is registered and
/// `git` is not on `PATH`. Nothing is run.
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
            "no inherited Dalo source is registered, so `git` is not needed",
        );
    }
    let ids = ids.join(", ");
    match Git::locate(env) {
        Ok(_) => Check::ok(
            CheckId::Git,
            format!("`git` is on PATH for the inherited Dalo sources {ids}"),
        ),
        Err(error) => {
            let mut check = Check::warn(
                CheckId::Git,
                format!("`git` is not on PATH, but the store has the inherited Dalo sources {ids}"),
            )
            .hint("inherited Dalo sources are read from their checkouts with `git` and stay unavailable without it, so install git or put it on PATH");
            check.code = Some(error.reason());
            check
        }
    }
}

/// The `pending_approval` check: one `warn` per selected server held for
/// approval (`pending_approval` or `risk_not_accepted`).
pub(super) fn pending_checks(resolution: &Resolution, recovery: &Recovery) -> Vec<Check> {
    // `approve` and `accept-risk` take no target.
    let recovery = recovery.untargeted();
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
                    format!("`{name}` is held: its definition in inherited Dalo source `{source}` is not approved"),
                )
                .hint(format!(
                    "review it with {}, then approve it with `--expect <definition_hash>`; until then sync keeps an existing entry unchanged",
                    recovery.hint(&format!("approve {name} --dry-run"))
                )),
                HoldReason::RiskNotAccepted => Check::warn(
                    CheckId::PendingApproval,
                    format!("`{name}` is held: the audit findings of its definition in inherited Dalo source `{source}` are not accepted"),
                )
                .hint(format!(
                    "review them with {}, then run it with `--expect <definition_hash>`; until then sync keeps an existing entry unchanged",
                    recovery.hint(&format!("accept-risk {name} --reason <text> --dry-run"))
                )),
                HoldReason::InvalidWinner
                | HoldReason::SourceUnavailable => return None,
            };
            Some(check.server(name))
        })
        .collect()
}
