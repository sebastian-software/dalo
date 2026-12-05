//! Manager-owned Codex policy ownership and validated connection projections.

use serde::Serialize;
use serde_json::Value;

use super::{canonical_entry, policy};
use crate::mcp::canonical::{tagged_sha256, write_canonical};
use crate::mcp::definition::Definition;

/// Definition metadata, never a native Codex setting.
pub const OWNERSHIP_KEY: &str = "approval_policy";
/// The persisted hash domain of harness-local approval ownership.
pub const CONNECTION_DOMAIN: &str = "codex-connection-v1";

/// Who owns a Codex entry's tool approval rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyOwnership {
    /// The definition owns approval rules, including their absence.
    #[default]
    Managed,
    /// Only the connection is managed; approval rules remain machine-local.
    Local,
}

impl PolicyOwnership {
    /// The stable ownership label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Managed => "managed",
            Self::Local => "local",
        }
    }

    /// The semantic domain of owned sent and read-back digests.
    pub fn hash_domain(self) -> &'static str {
        match self {
            Self::Managed => super::ENTRY_HASH_TAG,
            Self::Local => CONNECTION_DOMAIN,
        }
    }

    /// Reads ownership metadata; validation rejects unsupported values.
    pub fn of(definition: &Definition) -> Self {
        match definition
            .overrides
            .get("codex")
            .and_then(|table| table.get(OWNERSHIP_KEY))
            .and_then(Value::as_str)
        {
            Some("local") => Self::Local,
            _ => Self::Managed,
        }
    }
}

/// The local-policy write's scope, separate from native configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalPolicyWrite {
    /// Replace connection fields, preserving validated native approvals.
    Connection,
    /// Preserve the entire native entry and only set `enabled = false`.
    Disable,
}

/// Removes approval fields only after the shared native validator accepts them.
pub fn connection(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    if !policy::check_native(object).problems.is_empty() {
        return None;
    }
    let mut connection = object.clone();
    connection.remove(policy::DEFAULT_MODE_KEY);
    connection.remove(policy::TOOLS_KEY);
    Some(canonical_entry(&Value::Object(connection)))
}

/// A connection-only digest, never interchangeable with a complete native hash.
pub fn connection_hash(value: &Value) -> Option<String> {
    let mut text = String::new();
    write_canonical(&connection(value)?, &mut text);
    Some(tagged_sha256("dalo-mcp-codex-connection-v1", &text))
}

/// Copies the validated native policy without resolving inheritance or empty tables.
pub fn with_local_policy(mut connection: Value, native: &Value) -> Option<Value> {
    connection_hash(native)?;
    let object = connection.as_object_mut()?;
    for key in [policy::DEFAULT_MODE_KEY, policy::TOOLS_KEY] {
        if let Some(value) = native.get(key) {
            object.insert(key.to_owned(), value.clone());
        }
    }
    Some(connection)
}

pub fn observation_hash(value: &Value) -> Option<String> {
    let observed = with_local_policy(connection(value)?, value)?;
    let mut text = String::new();
    write_canonical(&observed, &mut text);
    Some(tagged_sha256("dalo-mcp-codex-observation-v1", &text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn connection_projection_should_remove_only_validated_approval_fields() {
        let native = json!({
            "command": "server",
            "oauth": {"client_secret": "secret"},
            "default_tools_approval_mode": "prompt",
            "tools": {"exact.name": {"approval_mode": "approve"}}
        });

        assert_eq!(connection(&native), Some(json!({"command": "server"})));
        assert!(
            connection(&json!({
                "command": "server",
                "default_tools_approval_mode": "unsupported"
            }))
            .is_none()
        );
        assert!(
            connection(&json!({
                "command": "server",
                "tools": {"exact.name": {"approval_mode": "prompt", "output_token_limit": 5}}
            }))
            .is_none()
        );
    }

    #[test]
    fn connection_hash_should_ignore_policy_but_observation_hash_keeps_absent_and_empty_tables_distinct()
     {
        let absent = json!({"command": "server"});
        let prompt = json!({
            "command": "server",
            "default_tools_approval_mode": "prompt"
        });
        let approve = json!({
            "command": "server",
            "default_tools_approval_mode": "approve"
        });
        let empty_tools = json!({"command": "server", "tools": {}});

        assert_eq!(connection_hash(&absent), connection_hash(&prompt));
        assert_eq!(connection_hash(&prompt), connection_hash(&approve));
        assert_ne!(observation_hash(&absent), observation_hash(&empty_tools));
        assert_ne!(observation_hash(&prompt), observation_hash(&approve));
        assert_eq!(
            connection_hash(&prompt).as_deref(),
            Some("07bcbe7b6124052d0a3e1068947d22c83b8708403ca198d557fea366c60d9c3f")
        );
        assert_eq!(
            observation_hash(&absent).as_deref(),
            Some("0a39e55bf9d3fb219eaf466b439e4edf0b4773c26250367023b8fe2b0261fd2c")
        );
        assert_eq!(
            observation_hash(&empty_tools).as_deref(),
            Some("47a480b77c77278df9d3995dd3a705c7a1748deeaeae164bb5a4d77f028b9faa")
        );
    }
}
