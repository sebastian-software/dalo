//! The `credential_binding` checks of `bindings.toml` (ADR 0015): a helper
//! that cannot run or has unsafe permissions, a binding that is orphaned (an
//! unknown target, a target that no longer selects the server, a server no
//! source offers), and a binding that no longer fits its definition (an
//! origin change, OAuth, stdio). Like every doctor check they run nothing:
//! the helper is only inspected on disk, and messages never show its
//! `command` or `args`.

use crate::mcp::approval::Approvals;
use crate::mcp::binding::{self, Binding, Bindings};
use crate::mcp::resolver::Status;
use crate::mcp::source::{inherited, load_resolution};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::target::Registry;

use super::{Check, CheckId, Severity};
use crate::mcp::next::Recovery;

/// The code of an orphaned binding.
const ORPHANED: &str = "binding_orphaned";

fn unbind_hint(recovery: &Recovery, server: &str, target: &str) -> String {
    format!(
        "keep it for later, or remove it with {}; dalo mcp never removes a binding by itself",
        recovery.hint(&format!(
            "unbind {server} --target {}",
            crate::error::shell_quote_argument(target)
        ))
    )
}

/// The `--target` words of a `bind` that rebinds `binding` on the targets
/// in `scope` (all without one): those it serves that still exist and
/// select the server, so the command acts on the affected targets only and
/// runs as printed. `None` when no such target remains.
fn bind_targets(binding: &Binding, registry: &Registry, scope: Option<&str>) -> Option<String> {
    let selecting = registry.targets_selecting(&binding.server);
    let words: Vec<String> = binding
        .targets
        .iter()
        .filter(|id| scope.is_none_or(|scope| scope == id.as_str()))
        .filter(|id| selecting.iter().any(|target| target.id == **id))
        .map(|id| format!("--target {}", crate::error::shell_quote_argument(id)))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The checks of the helper itself: whether it can run, and its
/// permissions.
fn helper_checks(
    binding: &Binding,
    registry: &Registry,
    scope: Option<&str>,
    recovery: &Recovery,
    checks: &mut Vec<Check>,
) {
    let server = &binding.server;
    let targets = binding
        .targets
        .iter()
        .map(|target| format!("`{target}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let health = binding::inspect(&binding.helper.command);
    if let Some(problem) = health.problem {
        checks.push(
            Check::new(
                CheckId::CredentialBinding,
                Severity::Error,
                format!(
                    "`{server}`: the header helper of the credential binding for {targets} cannot run: {}; the harness then connects without its headers (Claude Code) or skips the server (Codex)",
                    problem.why()
                ),
            )
            .code(problem.as_str())
            .hint(match bind_targets(binding, registry, scope) {
                Some(targets) => format!(
                    "restore the helper, or bind an executable one with {}",
                    recovery.hint(&format!(
                        "bind {server} {} {targets} --dry-run",
                        binding::RebindHelper::explicit(&binding.helper).words()
                    ))
                ),
                None => "restore the helper".to_owned(),
            })
            .server(server),
        );
    }
    for risk in health.risks {
        checks.push(
            Check::warn(
                CheckId::CredentialBinding,
                format!("`{server}`: {}", risk.warning()),
            )
            .code(risk.as_str())
            .hint("remove the write permission of group and others from the helper and its directory (for example `chmod go-w`)")
            .server(server),
        );
    }
}

/// The checks of one target of a binding: orphaned, unsupported, or no
/// longer fitting the definition.
fn target_check(
    paths: &StorePaths,
    env: &Environment,
    registry: &Registry,
    approvals: &Approvals,
    binding: &Binding,
    id: &str,
    recovery: &Recovery,
) -> Option<Check> {
    let server = &binding.server;
    let warn = |message: String, code: &'static str| {
        Some(
            Check::warn(CheckId::CredentialBinding, message)
                .code(code)
                .hint(unbind_hint(recovery, server, id))
                .server(server),
        )
    };
    let Some(target) = registry.targets.get(id) else {
        return warn(
            format!("`{server}`: the credential binding names the unknown target `{id}`"),
            ORPHANED,
        );
    };
    let harness = target.harness;
    let adapter = crate::mcp::adapter::adapter_for(harness)?;
    if adapter.headers_helper_key().is_none() {
        return warn(
            format!(
                "`{server}`: the credential binding names the target `{id}`, and {} has no header helper setting",
                harness.as_str()
            ),
            binding::UNSUPPORTED,
        )
        .map(|check| check.harness(harness));
    }
    if !registry
        .targets_selecting(server)
        .iter()
        .any(|selecting| selecting.id == id)
    {
        return warn(
            format!(
                "`{server}`: the credential binding for `{id}` is orphaned: the target does not select the server"
            ),
            ORPHANED,
        )
        .map(|check| check.harness(harness));
    }
    let mut config = registry.view(Some(id)).ok()?;
    inherited::extend(paths, &mut config).ok()?;
    let resolution = load_resolution(paths, &config, approvals);
    let resolved = resolution
        .servers
        .iter()
        .find(|resolved| resolved.name == *server && resolved.harnesses.contains(harness));
    let definition = match resolved {
        None => None,
        Some(resolved) if resolved.status == Status::NotOffered => None,
        Some(resolved) if resolved.status == Status::Resolved => resolved.definition.as_ref(),
        // Held or revoked: nothing is rendered, so the binding has no
        // effect; the `pending_approval` check reports the hold.
        Some(_) => return None,
    };
    let Some(definition) = definition else {
        return warn(
            format!(
                "`{server}`: the credential binding for `{id}` is orphaned: no source offers the server"
            ),
            ORPHANED,
        )
        .map(|check| check.harness(harness));
    };
    let gap = binding::blocking_gap(definition, binding)?;
    let quoted = crate::error::shell_quote_argument(id);
    let code = binding::blocking_code(&gap).unwrap_or(binding::UNSUPPORTED);
    // `--from-harness` only re-confirms the stored helper while the held
    // entry carries exactly that one.
    let holds = binding::capture::holds_bound_helper(target, env, &paths.root, binding);
    Some(
        Check::warn(
            CheckId::CredentialBinding,
            format!(
                "`{server}` for `{id}`: sync blocks the entry: {}",
                gap.reason
            ),
        )
        .code(code)
        .hint(format!(
            "confirm the binding for the definition again with {}, or remove it with {}",
            binding::rebind_hint(
                server,
                id,
                binding::RebindHelper::for_binding(holds, binding),
                true,
                recovery,
            ),
            recovery.hint(&format!("unbind {server} --target {quoted}"))
        ))
        .harness(harness)
        .server(server),
    )
}

/// The `credential_binding` checks of the bindings in this store view:
/// every binding without a target filter, otherwise those of the target.
/// `None` when there is none (the check is left out); one `ok` when none
/// has a finding.
pub(super) fn checks(
    paths: &StorePaths,
    env: &Environment,
    bindings: &Bindings,
    approvals: &Approvals,
    recovery: &Recovery,
) -> Option<Vec<Check>> {
    // The binding commands name their target themselves.
    let recovery = &recovery.untargeted();
    let scope = paths.target.as_ref().map(|target| target.id.as_str());
    let relevant: Vec<&Binding> = bindings
        .iter()
        .filter(|binding| scope.is_none_or(|id| binding.targets.contains(id)))
        .collect();
    if relevant.is_empty() {
        return None;
    }
    let mut checks = Vec::new();
    match Registry::load(paths) {
        Ok(registry) => {
            for binding in &relevant {
                helper_checks(binding, &registry, scope, recovery, &mut checks);
                for id in &binding.targets {
                    if scope.is_some_and(|scope| scope != id) {
                        continue;
                    }
                    checks.extend(target_check(
                        paths, env, &registry, approvals, binding, id, recovery,
                    ));
                }
            }
        }
        Err(error) => checks.push(Check::error(CheckId::CredentialBinding, &error)),
    }
    if checks.is_empty() {
        checks.push(Check::ok(
            CheckId::CredentialBinding,
            format!(
                "{} credential binding{}: every helper is an executable file, every target selects its server, and every origin matches its definition",
                relevant.len(),
                if relevant.len() == 1 { "" } else { "s" }
            ),
        ));
    }
    Some(checks)
}
