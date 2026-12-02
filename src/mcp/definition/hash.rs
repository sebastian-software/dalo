//! Canonical JSON and the two definition hashes.
//!
//! The canonical JSON is the model after defaults with sorted keys and no
//! whitespace, written by the shared [`crate::mcp::canonical`] writer.
//! Integers and floats stay distinct; floats use `serde_json`'s shortest
//! round-trip form, and NaN or infinity never reach this module because the
//! walker rejects them.
//!
//! `tool_policy` enters the full form only (`definition_hash`), as
//! `{"limit_to": [...], "tools": {"<tool>": "allow"}}` with `limit_to`
//! sorted and left out when absent, and the tools sorted by name. A
//! definition without it has the same canonical JSON, and so the same
//! hashes, as before the section existed.

use serde_json::{Map, Value, json};

use crate::mcp::canonical::{tagged_sha256, write_canonical};

use super::{Auth, Definition, EnvValue, ToolPolicy, Transport};

/// Domain tag of `definition_hash`.
pub const DEFINITION_DOMAIN_TAG: &str = "d-mcp-definition-v1";
/// Domain tag of `core_hash`.
pub const CORE_DOMAIN_TAG: &str = "d-mcp-core-v1";

/// Returns the canonical JSON of a definition. With `full = false`,
/// `description`, the override tables and `tool_policy` are left out (the
/// `core_hash` input).
#[must_use]
pub fn canonical_json(definition: &Definition, full: bool) -> String {
    let mut object = Map::new();
    object.insert("name".to_owned(), Value::String(definition.name.clone()));
    match &definition.transport {
        Transport::Stdio { command, args, env } => {
            object.insert(
                "transport".to_owned(),
                json!({ "type": "stdio", "command": command, "args": args }),
            );
            let env: Map<String, Value> = env
                .iter()
                .map(|(name, value)| {
                    let value = match value {
                        EnvValue::Forward => json!({ "forward": true }),
                        EnvValue::Literal(literal) => json!({ "value": literal }),
                    };
                    (name.clone(), value)
                })
                .collect();
            object.insert("env".to_owned(), Value::Object(env));
        }
        Transport::Http {
            url,
            auth,
            allow_insecure_http,
        } => {
            let mut transport = json!({ "type": "http", "url": url });
            if *allow_insecure_http {
                transport["allow_insecure_http"] = json!(true);
            }
            object.insert("transport".to_owned(), transport);
            object.insert("auth".to_owned(), auth_value(auth));
        }
    }
    if full {
        if let Some(description) = &definition.description {
            object.insert("description".to_owned(), Value::String(description.clone()));
        }
        if !definition.overrides.is_empty() {
            let harness: Map<String, Value> = definition
                .overrides
                .iter()
                .map(|(harness, table)| (harness.clone(), Value::Object(table.clone())))
                .collect();
            object.insert("harness".to_owned(), Value::Object(harness));
        }
        if let Some(policy) = &definition.tool_policy {
            object.insert("tool_policy".to_owned(), tool_policy_value(policy));
        }
    }
    let mut out = String::new();
    write_canonical(&Value::Object(object), &mut out);
    out
}

fn tool_policy_value(policy: &ToolPolicy) -> Value {
    let mut object = Map::new();
    if let Some(harnesses) = &policy.limit_to {
        let mut names: Vec<&str> = harnesses.iter().map(|harness| harness.as_str()).collect();
        names.sort_unstable();
        object.insert("limit_to".to_owned(), json!(names));
    }
    let tools: Map<String, Value> = policy
        .tools
        .iter()
        .map(|(tool, permission)| (tool.clone(), json!(permission.as_str())))
        .collect();
    object.insert("tools".to_owned(), Value::Object(tools));
    Value::Object(object)
}

fn auth_value(auth: &Auth) -> Value {
    match auth {
        Auth::OAuth {
            client_id,
            scopes,
            client_secret_env,
        } => {
            let mut object = Map::new();
            object.insert("type".to_owned(), json!("oauth"));
            object.insert("scopes".to_owned(), json!(scopes));
            if let Some(client_id) = client_id {
                object.insert("client_id".to_owned(), json!(client_id));
            }
            if let Some(variable) = client_secret_env {
                object.insert("client_secret_env".to_owned(), json!(variable));
            }
            Value::Object(object)
        }
        Auth::BearerEnv {
            var,
            oauth_supported,
        } => json!({ "type": "bearer_env", "var": var, "oauth_supported": oauth_supported }),
        Auth::HeaderEnv { header, var } => {
            json!({ "type": "header_env", "header": header, "var": var })
        }
        Auth::None => json!({ "type": "none" }),
    }
}

pub(super) fn definition_hash(definition: &Definition) -> String {
    tagged_sha256(DEFINITION_DOMAIN_TAG, &canonical_json(definition, true))
}

pub(super) fn core_hash(definition: &Definition) -> String {
    tagged_sha256(CORE_DOMAIN_TAG, &canonical_json(definition, false))
}

#[cfg(test)]
mod tests {
    use super::super::parse_definition;
    use super::*;

    const GITHUB: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/mcp/fixtures/definitions/valid/github.toml"
    ));

    #[test]
    fn canonical_json_of_the_normative_example() {
        let definition = parse_definition(GITHUB, "github").unwrap();
        assert_eq!(
            canonical_json(&definition, true),
            concat!(
                r#"{"description":"GitHub tools","env":{"GITHUB_TOKEN":{"forward":true},"#,
                r#""LOG_LEVEL":{"value":"info"}},"harness":{"codex":{"cwd":"/srv/github"}},"#,
                r#""name":"github","transport":{"args":["-y","@modelcontextprotocol/server-github@1.2.3"],"#,
                r#""command":"npx","type":"stdio"}}"#
            )
        );
        assert_eq!(
            canonical_json(&definition, false),
            concat!(
                r#"{"env":{"GITHUB_TOKEN":{"forward":true},"LOG_LEVEL":{"value":"info"}},"#,
                r#""name":"github","transport":{"args":["-y","@modelcontextprotocol/server-github@1.2.3"],"#,
                r#""command":"npx","type":"stdio"}}"#
            )
        );
        let hash = definition.definition_hash();
        assert_eq!(hash.len(), 64);
        assert!(
            hash.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(hash, definition.core_hash());
    }

    #[test]
    fn hashes_of_definitions_without_a_policy_are_pinned() {
        let definition = parse_definition(GITHUB, "github").unwrap();
        // Both values were produced before approval policies existed
        // (commit 3f19df1): a definition without a policy must keep them, or
        // every stored approval of such a definition would go stale.
        assert_eq!(
            definition.definition_hash(),
            "07863e5f81f2457ba61cd63945951f36f35bf1244c99d08ce51592ede8fb6577"
        );
        assert_eq!(
            definition.core_hash(),
            "7a5ad073ea814ecd2148c855a96a631934dc1837de8af498e11347727874d11a"
        );
    }

    #[test]
    fn tool_policy_enters_the_definition_hash_only() {
        let base = "name = \"github\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n";
        let plain = parse_definition(base, "github").unwrap();
        let with_policy = |section: &str| {
            crate::mcp::definition::parse_definition(&format!("{base}{section}"), "github").unwrap()
        };
        let policy = with_policy(
            "[tool_policy]\nlimit_to = [\"codex\", \"claude\"]\n\
             [tool_policy.tools]\nwrite = \"ask\"\nread = \"allow\"\n",
        );
        assert_ne!(policy.definition_hash(), plain.definition_hash());
        assert_eq!(policy.core_hash(), plain.core_hash());
        assert!(!canonical_json(&plain, true).contains("tool_policy"));
        assert!(
            canonical_json(&policy, true).ends_with(concat!(
                r#""tool_policy":{"limit_to":["claude","codex"],"#,
                r#""tools":{"read":"allow","write":"ask"}},"transport":{"args":[],"#,
                r#""command":"npx","type":"stdio"}}"#
            )),
            "{}",
            canonical_json(&policy, true)
        );
        assert!(!canonical_json(&policy, false).contains("tool_policy"));
        // Order in the file does not matter; values and `limit_to` do.
        let reordered = with_policy(
            "[tool_policy]\nlimit_to = [\"claude\", \"codex\"]\n\
             [tool_policy.tools]\nread = \"allow\"\nwrite = \"ask\"\n",
        );
        assert_eq!(reordered.definition_hash(), policy.definition_hash());
        let unlimited = with_policy("[tool_policy.tools]\nread = \"allow\"\nwrite = \"ask\"\n");
        assert_ne!(unlimited.definition_hash(), policy.definition_hash());
        let changed = with_policy("[tool_policy.tools]\nread = \"deny\"\nwrite = \"ask\"\n");
        assert_ne!(changed.definition_hash(), unlimited.definition_hash());
        assert_eq!(changed.core_hash(), plain.core_hash());
    }

    #[test]
    fn integers_and_floats_stay_distinct() {
        let base =
            "name = \"a\"\n[transport]\ntype = \"stdio\"\ncommand = \"x\"\n[harness.claude]\n";
        let int = parse_definition(&format!("{base}n = 1\n"), "a").unwrap();
        let float = parse_definition(&format!("{base}n = 1.0\n"), "a").unwrap();
        assert_ne!(int.definition_hash(), float.definition_hash());
        assert_eq!(int.core_hash(), float.core_hash());
        assert!(canonical_json(&float, true).contains(r#""n":1.0"#));
    }
}
