//! Codex-local ownership guards and non-destructive security revocation.

use super::{Desired, Operation, PlannedEntry, RecordChange};
use crate::mcp::adapter::codex::ownership::{self, LocalPolicyWrite, PolicyOwnership};
use crate::mcp::adapter::{ActualEntry, Gap, GapSeverity, Rendered, WriteKind};
use crate::mcp::state::{Record, RecordMeta};

pub(super) fn blocked(name: &str, reason: &str) -> PlannedEntry {
    let mut entry = PlannedEntry::new(name, Operation::Blocked);
    entry.gaps.push(Gap {
        field: "harness.codex.approval_policy".to_owned(),
        severity: GapSeverity::Important,
        reason: reason.to_owned(),
        unless_present: None,
    });
    entry
}

pub(super) fn desired_ownership(desired: Option<&Desired>) -> Option<PolicyOwnership> {
    match desired {
        Some(Desired::Render { rendered, .. }) => Some(if rendered.local_policy.is_some() {
            PolicyOwnership::Local
        } else {
            PolicyOwnership::Managed
        }),
        _ => None,
    }
}

pub(super) fn guard(
    name: &str,
    desired: Option<&Desired>,
    record: Option<&Record>,
) -> Option<PlannedEntry> {
    let record = record?;
    if desired_ownership(desired).is_some_and(|ownership| ownership != record.meta.policy_ownership)
    {
        return Some(blocked(
            name,
            "policy-ownership-change: in-place changes are refused; explicitly unmanage, resolve existing definitions and source precedence, then preview and re-adopt with the intended ownership",
        ));
    }
    if record.meta.revocation_blocked && matches!(desired, Some(Desired::Render { .. })) {
        return Some(blocked(
            name,
            "revocation-blocked: security revocation blocks reactivation; sync and --take-over cannot reactivate this entry; explicitly unmanage and perform a fresh, source-aware adoption to authorize reactivation",
        ));
    }
    None
}

pub(super) fn project(actual: &ActualEntry) -> Option<ActualEntry> {
    let mut projected = actual.clone();
    projected.hash = ownership::connection_hash(actual.value.as_ref()?.value())?;
    Some(projected)
}

pub(super) fn invalid(name: &str, actual: Option<&ActualEntry>) -> PlannedEntry {
    let mut entry = blocked(
        name,
        "local-policy-invalid: native approval settings failed the shared Codex validator; no fields are excluded from drift and no native fields are written",
    );
    if let Some(object) = actual
        .and_then(|entry| entry.value.as_ref())
        .and_then(|raw| raw.value().as_object())
    {
        entry.gaps.extend(
            crate::mcp::adapter::codex::policy::check_native(object)
                .problems
                .iter()
                .map(|problem| Gap {
                    field: problem.field(""),
                    severity: GapSeverity::Important,
                    reason: format!("local-policy-invalid: {:?}", problem.kind),
                    unless_present: None,
                }),
        );
    }
    entry
}

pub(super) fn lifecycle(
    name: &str,
    desired: Option<&Desired>,
    record: Option<&Record>,
    actual: Option<&ActualEntry>,
    meta: &mut RecordMeta,
) -> Option<PlannedEntry> {
    if meta.policy_ownership != PolicyOwnership::Local {
        return None;
    }
    if !matches!(desired, Some(Desired::Revoked)) && !meta.revocation_blocked {
        if desired.is_none()
            && actual.is_some_and(|entry| {
                entry.value.as_ref().is_some_and(|raw| {
                    raw.value()
                        .get(crate::mcp::adapter::codex::policy::DEFAULT_MODE_KEY)
                        .is_some()
                        || raw
                            .value()
                            .get(crate::mcp::adapter::codex::policy::TOOLS_KEY)
                            .is_some()
                })
            })
        {
            return Some(blocked(
                name,
                "local-policy-removal-blocked: removal would discard harness-local approvals; the native entry and management record are unchanged; use `dalo mcp unmanage` to retain the complete configured server",
            ));
        }
        return None;
    }
    let record = record?;
    let hashes = record.hashes()?;
    let mut entry = PlannedEntry::new(name, Operation::Unchanged);
    entry.owned_hash = Some(hashes.readback.clone());
    entry.owned_written = hashes.written;
    if let Some(actual) = actual {
        if actual.hash != hashes.readback {
            return Some(blocked(
                name,
                "revocation-blocked: connection drift prevents configuration disablement; preview the connection and use an explicit --take-over before retrying; no running process or session has been terminated",
            ));
        }
        if !actual.supported_style {
            return Some(blocked(
                name,
                "revocation-blocked: unsupported entry style prevents configuration disablement; no running process or session has been terminated",
            ));
        }
        let mut connection = ownership::connection(actual.value.as_ref()?.value())?;
        let object = connection.as_object_mut()?;
        if object.get("enabled") != Some(&serde_json::Value::Bool(false)) {
            object.insert("enabled".to_owned(), serde_json::Value::Bool(false));
            let fields = object
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            let sent_hash = ownership::connection_hash(&connection)?;
            entry.operation = Operation::Update;
            entry.write = Some(WriteKind::Update);
            entry.rendered = Some(Rendered {
                local_policy: Some(LocalPolicyWrite::Disable),
                entry: fields,
                sent_hash,
                gaps: Vec::new(),
                secret_env: None,
                neutral_denies: Vec::new(),
            });
            entry.definition_hash = Some(hashes.definition_hash.clone());
        }
    }
    meta.revocation_blocked = true;
    if entry.write.is_none() {
        let mut changed = record.clone();
        changed.meta.clone_from(meta);
        if &changed != record {
            entry.record = RecordChange::Set(Box::new(changed));
        }
    }
    entry.gaps.push(Gap {
        field: "enabled".to_owned(),
        severity: GapSeverity::Note,
        reason: if entry.write.is_some() {
            "planned security revocation: disable the configured Codex entry (enabled=false) while preserving the complete connection and machine-local approvals; disablement requires a verified write; persist a reactivation block; this does not terminate running processes or sessions"
        } else {
            "security revocation: the configured entry is already disabled or absent; retain the persistent reactivation block and the complete native entry and local approvals; this does not terminate running processes or sessions"
        }.to_owned(),
        unless_present: None,
    });
    Some(entry)
}

#[cfg(test)]
mod tests;
