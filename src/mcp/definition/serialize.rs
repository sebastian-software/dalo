//! The definition serializer: a [`Definition`] as the text of
//! `servers/<name>.toml`, in the field order of the normative examples.
//!
//! Adoption writes imported definitions with it into the built-in
//! `local` source. The output parses back into an equal definition with
//! [`super::parse_definition`]; adoption checks that before it writes.
//! Defaults are written only where the model cannot omit them (`auth` of an
//! http server is always written, so the file states it).
//!
//! `harness.codex.tools` is written as one `[harness.codex.tools.<tool>]`
//! table per tool, sorted by name (a name with dots quoted), like the Codex
//! rendering of the same policy; every other override value stays inline.
//!
//! `tool_policy` comes last: `limit_to` (sorted) under `[tool_policy]`,
//! when present, and one `<tool> = "<permission>"` line per tool, sorted by
//! name, under `[tool_policy.tools]`.

use serde_json::Value;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, value};

use super::{Auth, Definition, EnvValue, ToolPolicy, Transport};

/// Converts an override value into a TOML value. Objects become inline
/// tables; JSON has no null in override tables.
fn toml_value(json: &Value) -> toml_edit::Value {
    match json {
        Value::String(text) => text.as_str().into(),
        Value::Bool(flag) => (*flag).into(),
        Value::Number(number) => match number.as_i64() {
            Some(integer) => integer.into(),
            None => number.as_f64().unwrap_or_default().into(),
        },
        Value::Array(items) => {
            let mut array = Array::new();
            for item in items {
                array.push(toml_value(item));
            }
            array.into()
        }
        Value::Object(object) => {
            let mut table = InlineTable::new();
            for (key, item) in object {
                table.insert(key, toml_value(item));
            }
            table.into()
        }
        Value::Null => "".into(),
    }
}

/// The override key of the Codex tool approval tables.
const TOOLS: &str = crate::mcp::adapter::codex::policy::TOOLS_KEY;

/// The implicit `harness.codex.tools` table: one standard table per tool,
/// sorted by name. A tool value that is not a table stays inline.
fn tool_tables(tools: &serde_json::Map<String, Value>) -> Table {
    let mut table = Table::new();
    table.set_implicit(true);
    let mut sorted: Vec<(&String, &Value)> = tools.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (tool, item) in sorted {
        table[tool.as_str()] = match item {
            Value::Object(fields) => {
                let mut sub = Table::new();
                for (field, inner) in fields {
                    sub[field.as_str()] = value(toml_value(inner));
                }
                Item::Table(sub)
            }
            other => value(toml_value(other)),
        };
    }
    table
}

fn strings(items: &[String]) -> Array {
    items.iter().map(String::as_str).collect()
}

fn auth_table(auth: &Auth) -> Table {
    let mut table = Table::new();
    table["type"] = value(auth.kind());
    match auth {
        Auth::OAuth {
            client_id,
            scopes,
            client_secret_env,
        } => {
            if let Some(client_id) = client_id {
                table["client_id"] = value(client_id.as_str());
            }
            if !scopes.is_empty() {
                table["scopes"] = value(strings(scopes));
            }
            if let Some(var) = client_secret_env {
                table["client_secret_env"] = value(var.as_str());
            }
        }
        Auth::BearerEnv {
            var,
            oauth_supported,
        } => {
            table["var"] = value(var.as_str());
            if *oauth_supported {
                table["oauth_supported"] = value(true);
            }
        }
        Auth::HeaderEnv { header, var } => {
            table["header"] = value(header.as_str());
            table["var"] = value(var.as_str());
        }
        Auth::None => {}
    }
    table
}

/// The TOML text of a definition.
pub fn to_toml(definition: &Definition) -> String {
    let mut document = DocumentMut::new();
    document["name"] = value(definition.name.as_str());
    if let Some(description) = &definition.description {
        document["description"] = value(description.as_str());
    }
    let mut transport = Table::new();
    let mut env_table = None;
    let mut auth = None;
    match &definition.transport {
        Transport::Stdio { command, args, env } => {
            transport["type"] = value("stdio");
            transport["command"] = value(command.as_str());
            if !args.is_empty() {
                transport["args"] = value(strings(args));
            }
            if !env.is_empty() {
                let mut table = Table::new();
                for (name, entry) in env {
                    let mut inline = InlineTable::new();
                    match entry {
                        EnvValue::Forward => inline.insert("forward", true.into()),
                        EnvValue::Literal(literal) => inline.insert("value", literal.into()),
                    };
                    table[name.as_str()] = value(inline);
                }
                env_table = Some(table);
            }
        }
        Transport::Http {
            url,
            auth: method,
            allow_insecure_http,
        } => {
            transport["type"] = value("http");
            if *allow_insecure_http {
                transport["allow_insecure_http"] = value(true);
            }
            transport["url"] = value(url.as_str());
            auth = Some(auth_table(method));
        }
    }
    document["transport"] = Item::Table(transport);
    if let Some(table) = env_table {
        document["env"] = Item::Table(table);
    }
    if let Some(table) = auth {
        document["auth"] = Item::Table(table);
    }
    if !definition.overrides.is_empty() {
        let mut harness = Table::new();
        harness.set_implicit(true);
        for (id, overrides) in &definition.overrides {
            let mut table = Table::new();
            for (key, item) in overrides {
                table[key.as_str()] = match (id.as_str(), key.as_str(), item) {
                    ("codex", TOOLS, Value::Object(tools)) => Item::Table(tool_tables(tools)),
                    _ => value(toml_value(item)),
                };
            }
            harness[id.as_str()] = Item::Table(table);
        }
        document["harness"] = Item::Table(harness);
    }
    if let Some(policy) = &definition.tool_policy {
        document["tool_policy"] = Item::Table(tool_policy_table(policy));
    }
    document.to_string()
}

/// The `[tool_policy]` table; implicit when it holds only `tools`.
fn tool_policy_table(policy: &ToolPolicy) -> Table {
    let mut table = Table::new();
    match &policy.limit_to {
        Some(harnesses) => {
            let mut names: Vec<&str> = harnesses.iter().map(|harness| harness.as_str()).collect();
            names.sort_unstable();
            table["limit_to"] = value(names.into_iter().collect::<Array>());
        }
        None => table.set_implicit(true),
    }
    let mut tools = Table::new();
    for (tool, permission) in &policy.tools {
        tools[tool.as_str()] = value(permission.as_str());
    }
    table["tools"] = Item::Table(tools);
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::definition::parse_definition;
    use std::collections::BTreeMap;

    fn round_trip(definition: &Definition) -> String {
        let text = to_toml(definition);
        assert_eq!(
            parse_definition(&text, &definition.name).as_ref(),
            Ok(definition),
            "{text}"
        );
        text
    }

    #[test]
    fn every_shape_should_parse_back_unchanged() {
        let mut env = BTreeMap::new();
        env.insert("A_TOKEN".to_owned(), EnvValue::Forward);
        env.insert(
            "MODE".to_owned(),
            EnvValue::Literal("fast \"x\"".to_owned()),
        );
        let mut codex = serde_json::Map::new();
        codex.insert("cwd".to_owned(), Value::String("/srv".to_owned()));
        codex.insert("enabled".to_owned(), Value::Bool(false));
        codex.insert("startup_timeout_sec".to_owned(), serde_json::json!(5.5));
        codex.insert("tool_timeout_sec".to_owned(), serde_json::json!(30));
        codex.insert("enabled_tools".to_owned(), serde_json::json!(["a", "b"]));
        let stdio = Definition {
            name: "gh".to_owned(),
            description: Some("GitHub".to_owned()),
            transport: Transport::Stdio {
                command: "npx".to_owned(),
                args: vec!["-y".to_owned(), "gh".to_owned()],
                env,
            },
            overrides: BTreeMap::from([("codex".to_owned(), codex)]),
            tool_policy: None,
        };
        let text = round_trip(&stdio);
        assert!(text.starts_with("name = \"gh\"\ndescription = \"GitHub\"\n\n[transport]\n"));
        assert!(text.contains("[harness.codex]\n"), "{text}");
        assert!(!text.contains("[harness]\n"), "{text}");
        let bare = Definition {
            name: "a".to_owned(),
            description: None,
            transport: Transport::Stdio {
                command: "/bin/a".to_owned(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            overrides: BTreeMap::new(),
            tool_policy: None,
        };
        round_trip(&bare);
        let auths = [
            Auth::OAuth {
                client_id: Some("cid".to_owned()),
                scopes: vec!["read".to_owned(), "write".to_owned()],
                client_secret_env: Some("CLIENT_SECRET".to_owned()),
            },
            Auth::OAuth {
                client_id: None,
                scopes: Vec::new(),
                client_secret_env: None,
            },
            Auth::BearerEnv {
                var: "TOKEN".to_owned(),
                oauth_supported: true,
            },
            Auth::BearerEnv {
                var: "TOKEN".to_owned(),
                oauth_supported: false,
            },
            Auth::HeaderEnv {
                header: "X-Api-Key".to_owned(),
                var: "KEY".to_owned(),
            },
            Auth::None,
        ];
        for auth in auths {
            let mut claude = serde_json::Map::new();
            claude.insert("timeout".to_owned(), serde_json::json!(30000));
            let http = Definition {
                name: "remote".to_owned(),
                description: None,
                transport: Transport::Http {
                    url: "https://mcp.example.test/mcp".to_owned(),
                    allow_insecure_http: false,
                    auth,
                },
                overrides: BTreeMap::from([("claude".to_owned(), claude)]),
                tool_policy: None,
            };
            round_trip(&http);
        }
        assert_eq!(toml_value(&Value::Null).as_str(), Some(""));
        let nested = toml_value(&serde_json::json!({"k": [1, true]}));
        assert!(nested.is_inline_table());
    }
    #[test]
    fn codex_tool_policies_should_be_header_tables() {
        let mut codex = serde_json::Map::new();
        codex.insert(
            "default_tools_approval_mode".to_owned(),
            serde_json::json!("prompt"),
        );
        codex.insert(
            "tools".to_owned(),
            serde_json::json!({
                "web_fetch": {"approval_mode": "approve"},
                "a.b": {"approval_mode": "auto"},
            }),
        );
        let definition = Definition {
            name: "pol".to_owned(),
            description: None,
            transport: Transport::Stdio {
                command: "npx".to_owned(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            overrides: BTreeMap::from([("codex".to_owned(), codex)]),
            tool_policy: None,
        };
        let text = round_trip(&definition);
        assert!(
            text.ends_with(
                "[harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n\n\
                 [harness.codex.tools.\"a.b\"]\napproval_mode = \"auto\"\n\n\
                 [harness.codex.tools.web_fetch]\napproval_mode = \"approve\"\n"
            ),
            "{text}"
        );
        // The tool tables keep the definition hash of the inline form.
        let inline = parse_definition(
            "name = \"pol\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n\
             [harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n\
             tools = { web_fetch = { approval_mode = \"approve\" }, \"a.b\" = { approval_mode = \"auto\" } }\n",
            "pol",
        )
        .unwrap();
        assert_eq!(inline, definition);
        // Other harnesses and other keys stay inline.
        let mut claude = serde_json::Map::new();
        claude.insert("tools".to_owned(), serde_json::json!({"a": {"b": 1}}));
        let other = Definition {
            overrides: BTreeMap::from([("claude".to_owned(), claude)]),
            ..definition
        };
        assert!(to_toml(&other).contains("tools = { a = { b = 1 } }"));
    }

    #[test]
    fn tool_policies_should_be_written_last_and_parse_back() {
        use crate::mcp::config::Harness;
        use crate::mcp::definition::Permission;
        let mut definition = Definition {
            name: "pol".to_owned(),
            description: None,
            transport: Transport::Stdio {
                command: "npx".to_owned(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
            overrides: BTreeMap::new(),
            tool_policy: Some(ToolPolicy {
                limit_to: Some([Harness::Codex, Harness::Claude].into()),
                tools: BTreeMap::from([
                    ("write".to_owned(), Permission::Ask),
                    ("get.user".to_owned(), Permission::Deny),
                    ("read".to_owned(), Permission::Allow),
                ]),
            }),
        };
        let text = to_toml(&definition);
        assert_eq!(parse_definition(&text, "pol").as_ref(), Ok(&definition));
        assert!(
            text.ends_with(
                "[tool_policy]\nlimit_to = [\"claude\", \"codex\"]\n\n\
                 [tool_policy.tools]\n\"get.user\" = \"deny\"\nread = \"allow\"\nwrite = \"ask\"\n"
            ),
            "{text}"
        );
        if let Some(policy) = &mut definition.tool_policy {
            policy.limit_to = None;
        }
        let text = to_toml(&definition);
        assert_eq!(parse_definition(&text, "pol").as_ref(), Ok(&definition));
        assert!(!text.contains("[tool_policy]\n"), "{text}");
        assert!(
            text.ends_with(
                "[tool_policy.tools]\n\"get.user\" = \"deny\"\nread = \"allow\"\nwrite = \"ask\"\n"
            ),
            "{text}"
        );
    }
}
