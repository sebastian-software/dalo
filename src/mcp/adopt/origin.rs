//! One origin entry of an adoption: where it lives, its import, its lossless
//! round trip, and what adopting it does to the user-scope entry of its
//! harness.

use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;

use super::{Context, EntryRef, Refusal, ScopeKind};
use crate::mcp::adapter::{
    Adapter, DiscoveredScope, Gap, Imported, RawEntry, ScopeRead, adapter_for,
};
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::Error;
use crate::mcp::redact::{EntryView, safe_key};
use crate::mcp::state::ReplacedField;
use crate::mcp::suggest::suggest;

/// What adopting an entry writes to its harness's user scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    /// The rendering equals the entry: it is taken over without a write.
    None,
    /// The entry is rewritten in reference form.
    Update,
    /// A project-scope origin: a new user-scope entry is added.
    Add,
}

impl WriteMode {
    /// The stable string form.
    pub fn as_str(self) -> &'static str {
        match self {
            WriteMode::None => "none",
            WriteMode::Update => "update",
            WriteMode::Add => "add",
        }
    }
}

/// The credential binding adoption proposes for the captured header helper
/// of an origin (ADR 0015). Its `command` and `args` are shown only in the
/// adoption preview.
#[derive(Clone)]
pub struct ProposedBinding {
    /// The target it binds.
    pub target: String,
    /// The native helper key of the origin's harness.
    pub key: &'static str,
    /// The helper.
    pub helper: crate::mcp::binding::HeaderHelper,
    /// The origin of the definition's URL.
    pub origin: String,
}

/// The plan of one origin entry.
#[derive(Clone)]
pub struct OriginPlan {
    /// Explicit configuration-root identity, when target selectors are used.
    pub target: Option<String>,
    /// The entry as given on the command line.
    pub entry: EntryRef,
    /// The repository root of a project-scope origin.
    pub path: Option<PathBuf>,
    /// The file the origin lives in.
    pub file: Option<PathBuf>,
    /// The keyed display hash of the origin entry (with a store key).
    pub display_hash: Option<String>,
    /// What the adoption writes to the user scope.
    pub write: Option<WriteMode>,
    /// The redacted view of the origin entry.
    pub before: Option<EntryView>,
    /// The redacted view of the rendering that replaces (or joins) it.
    pub after: Option<EntryView>,
    /// The native fields that differ between the two, names only.
    pub changed: Vec<String>,
    /// The `note` gaps of the rendering.
    pub gaps: Vec<Gap>,
    /// The fields whose literals the adopted definition replaces here.
    pub replaced_fields: Vec<ReplacedField>,
    /// The outcome of the scoped sync, after an apply.
    pub outcome: Option<String>,
    /// The error of the scoped sync, after an apply: `code` and `hint`.
    pub error: Option<Value>,
    /// The credential binding proposed for the entry's header helper.
    pub binding: Option<ProposedBinding>,
    /// The plain entry hash; never output.
    pub(super) hash: Option<String>,
    /// The origin entry value; never output, only through `redact`.
    pub(super) raw: Option<RawEntry>,
    /// The import, when it succeeded and round-trips.
    pub(super) imported: Option<Imported>,
}

impl OriginPlan {
    fn new(entry: &EntryRef) -> Self {
        Self {
            target: None,
            entry: entry.clone(),
            path: None,
            file: None,
            display_hash: None,
            write: None,
            before: None,
            after: None,
            changed: Vec::new(),
            gaps: Vec::new(),
            replaced_fields: Vec::new(),
            outcome: None,
            error: None,
            binding: None,
            hash: None,
            raw: None,
            imported: None,
        }
    }

    /// `<harness>:<scope>:<name>`.
    pub fn label(&self) -> String {
        match &self.target {
            Some(target) => format!("{target}@{}", self.entry),
            None => self.entry.to_string(),
        }
    }

    /// The origin's adapter.
    pub(super) fn adapter(&self) -> &'static dyn Adapter {
        adapter_for(self.entry.place.harness)
            .unwrap_or_else(|| unreachable!("every harness on the command line has an adapter"))
    }
}

/// The scope read an entry reference points at: the user scope, or the
/// deepest project layer that holds the name (Codex merges its layers, the
/// deepest wins), else the deepest project layer.
fn locate<'r>(reads: &'r [ScopeRead], entry: &EntryRef) -> Option<&'r ScopeRead> {
    match entry.place.scope {
        ScopeKind::User => reads
            .iter()
            .find(|read| read.scope == DiscoveredScope::User),
        ScopeKind::Project => {
            let projects = || {
                reads
                    .iter()
                    .rev()
                    .filter(|read| matches!(read.scope, DiscoveredScope::Project { .. }))
            };
            projects()
                .find(|read| read.entries.contains_key(&entry.name))
                .or_else(|| projects().next())
        }
        ScopeKind::Local => None,
    }
}

/// Plans one origin: locates and imports it and checks the round trip.
/// Refusals go to `refusals`; a `not_found` refusal names the similar
/// entries of the same harness and scope.
pub(super) fn plan_origin(
    context: &Context<'_>,
    reads: &[ScopeRead],
    entry: &EntryRef,
    refusals: &mut Vec<Refusal>,
) -> OriginPlan {
    let start = refusals.len();
    let plan = locate_and_import(context, reads, entry, refusals);
    for refusal in &mut refusals[start..] {
        if refusal.reason == "not_found" {
            refusal.suggestions = similar_entries(reads, entry);
        }
    }
    plan
}

/// Up to three references to entries of the same harness and scope as
/// `entry` whose names are similar to its name, from the scope reads the
/// adoption already made. Only names that pass the name rule are named, so
/// an untrusted project entry name never reaches a suggestion.
fn similar_entries(reads: &[ScopeRead], entry: &EntryRef) -> Vec<String> {
    let names = reads
        .iter()
        .filter(|read| match entry.place.scope {
            ScopeKind::User => read.scope == DiscoveredScope::User,
            ScopeKind::Project => matches!(read.scope, DiscoveredScope::Project { .. }),
            ScopeKind::Local => false,
        })
        .flat_map(|read| read.entries.keys())
        .filter(|name| is_valid_name(name));
    suggest(&entry.name, names)
        .into_iter()
        .map(|name| {
            EntryRef {
                place: entry.place,
                name,
            }
            .to_string()
        })
        .collect()
}

fn locate_and_import(
    context: &Context<'_>,
    reads: &[ScopeRead],
    entry: &EntryRef,
    refusals: &mut Vec<Refusal>,
) -> OriginPlan {
    let mut plan = OriginPlan::new(entry);
    plan.target = context
        .paths
        .target
        .as_ref()
        .map(|target| target.id.clone());
    let label = Some(plan.label());
    if context.options.local_policy
        && entry.place.harness == crate::mcp::config::Harness::Codex
        && entry.place.scope != ScopeKind::User
    {
        refusals.push(Refusal::new(label, "harness.codex.approval_policy", "local_policy_user_scope_only: project-to-user adoption is refused before writes; project-local approvals are neither lost nor promoted; no managed_policy fallback"));
        return plan;
    }
    if entry.place.scope == ScopeKind::Local {
        // Local-scope values are never read: they stay harness-local.
        refusals.push(Refusal::new(label, "", "local_scope"));
        return plan;
    }
    let Some(read) = locate(reads, entry) else {
        refusals.push(Refusal::new(label, "", "not_found"));
        return plan;
    };
    plan.file = Some(read.file.clone());
    plan.path = read.scope.path().map(PathBuf::from);
    if entry.place.scope == ScopeKind::Project && !context.options.to_user_scope {
        refusals.push(Refusal::new(label.clone(), "", "project_origin"));
    }
    let adapter = plan.adapter();
    let mut imported = match adapter.import(read, &entry.name) {
        Ok(imported) => imported,
        Err(gaps) => {
            refusals.extend(
                gaps.into_iter()
                    .map(|gap| Refusal::new(label.clone(), gap.field, gap.reason.as_str())),
            );
            return plan;
        }
    };
    // The import succeeded, so the entry has a value and a hash.
    let Some(discovered) = read.entries.get(&entry.name) else {
        refusals.push(Refusal::new(label, "", "not_found"));
        return plan;
    };
    plan.hash.clone_from(&discovered.hash);
    if let Some((hash, key)) = discovered.hash.as_deref().zip(context.key.as_ref()) {
        plan.display_hash = Some(if plan.target.is_some() {
            match key.origin_hash(hash, &plan.label(), &read.file) {
                Ok(hash) => hash,
                Err(_) => {
                    refusals.push(Refusal::new(label, "", "origin_identity_unavailable"));
                    return plan;
                }
            }
        } else {
            key.display_hash(hash)
        });
    }
    let Some(raw) = discovered.raw.clone() else {
        refusals.push(Refusal::new(label, "", "not_an_object"));
        return plan;
    };
    if entry.place.scope == ScopeKind::Project {
        relative_paths(&raw, &label, refusals);
    }
    let local =
        context.options.local_policy && entry.place.harness == crate::mcp::config::Harness::Codex;
    if local {
        plan.hash = crate::mcp::adapter::codex::ownership::observation_hash(raw.value());
        plan.display_hash = plan
            .hash
            .as_deref()
            .and_then(|hash| context.key.as_ref().map(|key| key.display_hash(hash)));
        let overrides = imported
            .definition
            .overrides
            .entry("codex".to_owned())
            .or_default();
        overrides.remove(crate::mcp::adapter::codex::policy::DEFAULT_MODE_KEY);
        overrides.remove(crate::mcp::adapter::codex::policy::TOOLS_KEY);
        overrides.insert(
            crate::mcp::adapter::codex::ownership::OWNERSHIP_KEY.to_owned(),
            Value::String("local".to_owned()),
        );
        imported.normalizations.retain(|normalization| {
            normalization.kind != crate::mcp::adapter::NormalizationKind::ApprovalPolicyEmpty
        });
    }
    let normalized = adapter.normalized_entry(&raw, &imported);
    let normalized_hash = if local {
        crate::mcp::adapter::codex::ownership::connection_hash(&normalized)
    } else {
        Some(adapter.entry_hash(&normalized))
    };
    // A captured helper becomes a credential binding, so the entry must
    // round-trip through the bound rendering (ADR 0015).
    if normalized_hash.as_deref()
        != Some(
            adapter
                .render(&imported.definition, imported.helper.as_ref())
                .sent_hash
                .as_str(),
        )
    {
        refusals.push(Refusal::new(label, "", "round_trip"));
    } else {
        plan.imported = Some(imported);
    }
    plan.raw = Some(raw);
    plan
}

/// A project-scope entry moves to the user scope, where a relative path in
/// `args` would point elsewhere: such arguments are refused.
fn relative_paths(raw: &RawEntry, label: &Option<String>, refusals: &mut Vec<Refusal>) {
    let args = raw.value().get("args").and_then(Value::as_array);
    for (index, arg) in args.into_iter().flatten().enumerate() {
        if arg
            .as_str()
            .is_some_and(|arg| arg.starts_with("./") || arg.starts_with("../"))
        {
            refusals.push(Refusal::new(
                label.clone(),
                format!("args[{index}]"),
                "relative_path",
            ));
        }
    }
}

/// The fields of a Codex `tools` table that differ, through the shared tool
/// path helper: `tools.<tool>.approval_mode` for a changed, added or removed
/// mode (a return to inheritance included), `tools.<tool>.<leaf>` for the
/// other known leaf, `tools.<tool>` for anything else of the tool, and
/// `tools` for a tool whose name is not shown.
fn changed_tools(before: Option<&Value>, after: Option<&Value>, changed: &mut Vec<String>) {
    use crate::mcp::adapter::codex::policy::{MODE_KEY, OUTPUT_TOKEN_LIMIT_KEY, tool_field};
    let empty = serde_json::Map::new();
    let (Some(a), Some(b)) = (
        before.map_or(Some(&empty), Value::as_object),
        after.map_or(Some(&empty), Value::as_object),
    ) else {
        changed.push("tools".to_owned());
        return;
    };
    let mut fields = std::collections::BTreeSet::new();
    let tools: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for tool in tools
        .into_iter()
        .filter(|tool| a.get(*tool) != b.get(*tool))
    {
        let (old, new) = (a.get(tool), b.get(tool));
        let tables = (
            old.map_or(Some(&empty), Value::as_object),
            new.map_or(Some(&empty), Value::as_object),
        );
        let (Some(old), Some(new)) = tables else {
            fields.insert(tool_field("", tool, None));
            continue;
        };
        let leaves: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        for leaf in leaves
            .into_iter()
            .filter(|leaf| old.get(*leaf) != new.get(*leaf))
        {
            let known = [MODE_KEY, OUTPUT_TOKEN_LIMIT_KEY]
                .into_iter()
                .find(|known| leaf == known);
            fields.insert(tool_field("", tool, known));
        }
    }
    changed.extend(fields);
}

/// The native fields that differ between two canonical entry values: top
/// level keys, and the keys inside object values (Codex tool tables through
/// [`changed_tools`]). Names only.
pub(super) fn changed_fields(before: &Value, after: &Value) -> Vec<String> {
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return if before == after {
            Vec::new()
        } else {
            vec![String::new()]
        };
    };
    let keys: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut changed = Vec::new();
    for key in keys {
        let shown = safe_key(key);
        match (before.get(key), after.get(key)) {
            (Some(a), Some(b)) if a == b => {}
            (a, b) if key == crate::mcp::adapter::codex::policy::TOOLS_KEY => {
                changed_tools(a, b, &mut changed);
            }
            (Some(Value::Object(a)), Some(Value::Object(b))) => {
                let subs: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
                for sub in subs.into_iter().filter(|sub| a.get(*sub) != b.get(*sub)) {
                    changed.push(format!("{shown}.{}", safe_key(sub)));
                }
            }
            _ => changed.push(shown.into_owned()),
        }
    }
    changed
}

/// The error of a missing harness CLI that a write needs.
pub(super) fn cli_missing(harness: crate::mcp::config::Harness) -> Error {
    Error::HarnessCliNotFound {
        harness: harness.as_str(),
        program: crate::mcp::adapter::claude::PROGRAM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn origin_should_cover_changed_fields_name_keys_and_sub_keys() {
        let before = json!({"command": "x", "env": {"A": "1", "B": "2"}, "args": ["a"]});
        let after = json!({"command": "x", "env": {"A": "${A:-}", "B": "2"}, "type": "stdio"});
        assert_eq!(changed_fields(&before, &after), ["args", "env.A", "type"]);
        assert!(changed_fields(&json!(1), &json!(1)).is_empty());
        assert_eq!(changed_fields(&json!(1), &json!({})), [""]);
        assert_eq!(WriteMode::Add.as_str(), "add");
    }

    #[test]
    fn changed_tool_modes_should_use_the_tool_path_helper() {
        let before = json!({"command": "x", "default_tools_approval_mode": "prompt", "tools": {
            "a.b": {"approval_mode": "approve"},
            "keep": {"approval_mode": "writes"},
            "web": {"approval_mode": "auto", "CANARY_KEY": 1},
            "ghp_CANARYabcdefghijklmnopqrstuvwxyz0123": {"approval_mode": "approve"},
        }});
        let after = json!({"command": "x", "tools": {
            "keep": {"approval_mode": "writes"},
            "new": {"approval_mode": "prompt"},
            "web": {"approval_mode": "approve"},
        }});
        let changed = changed_fields(&before, &after);
        assert_eq!(
            changed,
            [
                "default_tools_approval_mode",
                "tools",
                "tools.\"a.b\".approval_mode",
                "tools.new.approval_mode",
                "tools.web",
                "tools.web.approval_mode",
            ]
        );
        assert_eq!(
            changed_fields(
                &json!({"tools": {"a": {"approval_mode": "auto"}}}),
                &json!({})
            ),
            ["tools.a.approval_mode"]
        );
    }
}
