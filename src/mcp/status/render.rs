//! The JSON document and the text rendering of `status`. Entries carry
//! names, states, hashes (see [`crate::mcp::hashkey`]) and variable names only,
//! never a value. The text rendering escapes every value that can come
//! from a harness file or a source (see [`escape_field`]).

use serde_json::{Value, json};

use super::{EntryStatus, HarnessStatus, PermissionRules, Status};
use crate::mcp::error::Error;
use crate::mcp::output::{display, display_home_field, escape_field};

/// `null`, or `{ "state", "missing", "reason" }`: only owned rule strings
/// and a reason code, never anything else of the settings file.
fn permission_rules_json(rules: Option<&PermissionRules>) -> Value {
    let Some(rules) = rules else {
        return Value::Null;
    };
    let (missing, reason) = match rules {
        PermissionRules::Ok => (Vec::new(), None),
        PermissionRules::Missing(missing) => (
            missing
                .iter()
                .map(|rule| json!({ "array": rule.array, "rule": rule.rule }))
                .collect(),
            None,
        ),
        PermissionRules::CannotVerify(reason) => (Vec::new(), Some(*reason)),
    };
    json!({ "state": rules.as_str(), "missing": missing, "reason": reason })
}

fn entry_json(entry: &EntryStatus) -> Value {
    json!({
        "name": entry.name,
        "desired": entry.desired.as_str(),
        "reason": entry.reason.map(|reason| reason.as_str()),
        "source": entry.source,
        "recorded": entry.recorded.as_str(),
        "adopted_from": entry.adopted_from,
        "vanish_count": entry.vanish_count,
        "actual": entry.actual.as_str(),
        "hash": entry.hash,
        "display_hash": entry.display_hash,
        "operation": entry.operation.map(|operation| operation.as_str()),
        "missing_variables": entry.missing_variables,
        "login": entry.login.map(|login| login.as_str()),
        "policy_ownership": entry.policy_ownership,
        "hash_domain": entry.policy_ownership.map(|ownership| ownership.hash_domain()),
        "local_policy": entry.local_policy,
        "revocation_blocked": entry.revocation_blocked,
        "management_notices": entry.management_notices,
        "permission_rules": permission_rules_json(entry.permission_rules.as_ref()),
        "credential_binding": entry.credential_binding,
    })
}

fn harness_json(harness: &HarnessStatus) -> Value {
    json!({
        "harness": harness.harness.as_str(),
        "scope": harness.scope.as_str(),
        "file": harness.file.as_deref().map(display),
        "status": harness.state.as_str(),
        "error": harness.error.as_ref().map(Error::to_json),
        "notices": harness.notices,
        "entries": harness.entries.iter().map(entry_json).collect::<Vec<_>>(),
    })
}

/// The `data` document.
pub fn json(status: &Status) -> Value {
    json!({
        "store": display(&status.store),
        "initialized": status.initialized,
        "display_hashes": status.display_hashes,
        "auth": status.auth,
        "missing_variables": status.missing_variables,
        "notices": status.notices,
        "harnesses": status.harnesses.iter().map(harness_json).collect::<Vec<_>>(),
    })
}

/// Values joined with `, `, each escaped as a field.
fn escaped_list(values: &[String]) -> String {
    values
        .iter()
        .map(|value| escape_field(value))
        .collect::<Vec<_>>()
        .join(", ")
}

fn entry_line(entry: &EntryStatus) -> String {
    let mut line = format!(
        "  {}\tdesired={}",
        escape_field(&entry.name),
        entry.desired.as_str()
    );
    if let Some(reason) = entry.reason {
        line.push_str(&format!(" ({})", reason.as_str()));
    }
    line.push_str(&format!(
        "\trecorded={}\tactual={}",
        entry.recorded.as_str(),
        entry.actual.as_str()
    ));
    if let Some(operation) = entry.operation {
        line.push_str(&format!("\tnext sync: {}", operation.as_str()));
    }
    if let Some(hash) = &entry.hash {
        line.push_str(&format!("\thash={}", escape_field(hash)));
    }
    if let Some(hash) = &entry.display_hash {
        line.push_str(&format!("\tdisplay_hash={}", escape_field(hash)));
    }
    if let Some(origin) = &entry.adopted_from {
        line.push_str(&format!("\tadopted from {}", escape_field(origin)));
    }
    if entry.vanish_count > 0 {
        line.push_str(&format!("\tvanished {} times", entry.vanish_count));
    }
    if !entry.missing_variables.is_empty() {
        line.push_str(&format!(
            "\tmissing: {}",
            escaped_list(&entry.missing_variables)
        ));
    }
    if let Some(login) = entry.login {
        line.push_str(&format!("\tlogin={}", login.as_str()));
    }
    if let Some(ownership) = entry.policy_ownership {
        // `hash_domain` is an internal detail; JSON keeps it.
        line.push_str(&format!("\tapproval ownership={}", ownership.as_str()));
    }
    if let Some(local) = &entry.local_policy {
        line.push_str(&format!("\t{}", escape_field(&local.text())));
    }
    if entry.revocation_blocked {
        line.push_str("\trevocation_blocked: sync cannot reactivate; see the planned operation and notices for configuration disablement; no process or session termination is claimed");
    }
    if let Some(binding) = &entry.credential_binding {
        line.push_str(&format!("\t{}", escape_field(&binding.text())));
    }
    for notice in &entry.management_notices {
        line.push_str(&format!("\t{}", escape_field(notice)));
    }
    match &entry.permission_rules {
        Some(PermissionRules::Missing(missing)) => {
            let rules: Vec<String> = missing
                .iter()
                .map(|rule| format!("{} {}", rule.array, escape_field(&rule.rule)))
                .collect();
            line.push_str(&format!("\tpermission rules missing: {}", rules.join(", ")));
        }
        Some(PermissionRules::CannotVerify(reason)) => {
            line.push_str(&format!("\tpermission rules: cannot verify ({reason})"));
        }
        Some(PermissionRules::Ok) | None => {}
    }
    line
}

/// The text rendering.
pub fn text(status: &Status) -> String {
    let mut lines = Vec::new();
    for harness in &status.harnesses {
        let file = harness
            .file
            .as_deref()
            .map_or_else(|| "-".to_owned(), display_home_field);
        lines.push(format!(
            "{} ({}): {file}: {}",
            harness.harness.as_str(),
            harness.scope.as_str(),
            harness.state.as_str()
        ));
        if let Some(error) = &harness.error {
            lines.push(format!(
                "  error [{}]: {}",
                error.reason(),
                escape_field(&error.message())
            ));
        }
        lines.extend(
            harness
                .notices
                .iter()
                .map(|notice| format!("  notice: {}", escape_field(notice))),
        );
        if harness.entries.is_empty() {
            lines.push("  (no selected or managed servers)".to_owned());
        }
        lines.extend(harness.entries.iter().map(entry_line));
    }
    if !status.missing_variables.is_empty() {
        lines.push(format!(
            "Missing variables: {}",
            escaped_list(&status.missing_variables)
        ));
    }
    lines.extend(
        status
            .notices
            .iter()
            .map(|notice| format!("note: {}", escape_field(notice))),
    );
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::mcp::adapter::Scope;
    use crate::mcp::config::Harness;
    use crate::mcp::status::{
        ActualState, DesiredState, LocationState, MissingRule, RecordedState,
    };

    /// A value with a bidirectional override, a line separator, a narrow
    /// no-break space, a newline, a tag character and a zero-width
    /// non-joiner after letters, a decomposed `ü`, and a literal `\n`.
    const FORGED: &str = "a\u{202e}b\u{2028}c\u{202f}d\ne\u{e0041}f\u{200c}gu\u{308}\\n";
    const ESCAPED: &str = "a\\u{202e}b\\u{2028}c\\u{202f}d\\ne\\u{e0041}f\\u{200c}gu\u{308}\\n";

    fn entry() -> EntryStatus {
        EntryStatus {
            credential_binding: None,
            policy_ownership: None,
            local_policy: None,
            revocation_blocked: false,
            management_notices: vec![FORGED.to_owned()],
            name: FORGED.to_owned(),
            desired: DesiredState::Resolved,
            reason: None,
            source: None,
            recorded: RecordedState::Owned,
            adopted_from: Some(FORGED.to_owned()),
            vanish_count: 0,
            actual: ActualState::Present,
            hash: None,
            display_hash: None,
            operation: None,
            missing_variables: vec![FORGED.to_owned()],
            login: None,
            permission_rules: Some(PermissionRules::Missing(vec![MissingRule {
                array: "allow",
                rule: FORGED.to_owned(),
            }])),
        }
    }

    #[test]
    fn untrusted_values_should_not_forge_lines() {
        let status = Status {
            store: PathBuf::from("/s"),
            initialized: true,
            display_hashes: false,
            auth: false,
            harnesses: vec![HarnessStatus {
                harness: Harness::Claude,
                scope: Scope::User,
                file: Some(PathBuf::from(format!("/h/{FORGED}"))),
                state: LocationState::Read,
                error: None,
                notices: vec![format!("\u{308}{FORGED}")],
                entries: vec![entry()],
            }],
            missing_variables: vec![FORGED.to_owned()],
            notices: vec![FORGED.to_owned()],
        };
        let text = text(&status);
        assert_eq!(text.lines().count(), 5, "{text}");
        for (c, name) in [
            ('\u{202e}', "U+202E"),
            ('\u{2028}', "U+2028"),
            ('\u{202f}', "U+202F"),
            ('\u{e0041}', "U+E0041"),
            ('\u{200c}', "U+200C"),
        ] {
            assert!(!text.contains(c), "{name} in {text}");
        }
        assert_eq!(text.matches(ESCAPED).count(), 9, "{text}");
        // The file prints escaped; `display_home_field` may abbreviate its
        // `/h` prefix to `~/h` (with `HOME=/`), so only the escaped segment
        // is compared.
        let file_line = text.lines().next().unwrap();
        assert!(file_line.starts_with("claude (user): "), "{text}");
        assert!(
            file_line.ends_with(&format!("/h/{ESCAPED}: read")),
            "{text}"
        );
        assert!(
            text.contains(&format!("  notice: \\u{{308}}{ESCAPED}")),
            "{text}"
        );
        assert!(text.contains(&format!("\tpermission rules missing: allow {ESCAPED}")));
        // JSON keeps the values as they are.
        let document = json(&status);
        assert_eq!(document["harnesses"][0]["entries"][0]["name"], FORGED);
        assert_eq!(document["notices"][0], FORGED);
    }
}
