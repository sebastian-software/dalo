#![allow(dead_code)]

use crate::common;

pub(crate) use common::TestEnv;
pub use common::snapshot;
use serde_json::{Value, json};
use std::fs;

pub const NATIVE: &str = "[mcp_servers.pol]\ncommand = \"pol-mcp\"\nargs = [\"--stdio\"]\ndefault_tools_approval_mode = \"prompt\"\n\n[mcp_servers.pol.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n[mcp_servers.pol.tools.inherited]\n";

pub fn setup() -> TestEnv {
    let env = TestEnv::new();
    env.init();
    fs::write(env.codex_config(), NATIVE).unwrap();
    fs::write(
        env.claude_config(),
        "{\"mcpServers\":{\"independent\":{\"command\":\"keep\"}}}",
    )
    .unwrap();
    env
}

pub fn ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, stderr) = env.json(args);
    assert_eq!(code, 0, "{args:?}: {value:#}\n{stderr}");
    value
}

pub fn adopt(env: &TestEnv, name: &str, local: bool) -> Value {
    let origin = format!("codex:user:{name}");
    let mut args = vec!["adopt", origin.as_str()];
    if local {
        args.push("--local-policy");
    }
    let preview = ok(env, &args);
    let expected = format!(
        "--expect={origin}={}",
        preview["data"]["servers"][0]["entries"][0]["display_hash"]
            .as_str()
            .unwrap()
    );
    args.extend(["--apply", &expected]);
    ok(env, &args)
}

pub fn definition(env: &TestEnv, name: &str) -> String {
    fs::read_to_string(
        env.default_store()
            .join(format!("local/servers/{name}.toml")),
    )
    .unwrap()
}

pub fn state(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("state.toml")).unwrap_or_default()
}

pub fn toml(text: &str) -> Value {
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    item(doc.as_item())
}

fn item(input: &toml_edit::Item) -> Value {
    fn value(input: &toml_edit::Value) -> Value {
        match input {
            toml_edit::Value::String(v) => json!(v.value()),
            toml_edit::Value::Integer(v) => json!(v.value()),
            toml_edit::Value::Float(v) => json!(v.value()),
            toml_edit::Value::Boolean(v) => json!(v.value()),
            toml_edit::Value::Datetime(v) => json!(v.value().to_string()),
            toml_edit::Value::Array(v) => Value::Array(v.iter().map(value).collect()),
            toml_edit::Value::InlineTable(v) => {
                Value::Object(v.iter().map(|(k, v)| (k.to_owned(), value(v))).collect())
            }
        }
    }
    match input {
        toml_edit::Item::Value(v) => value(v),
        toml_edit::Item::Table(v) => {
            Value::Object(v.iter().map(|(k, v)| (k.to_owned(), item(v))).collect())
        }
        toml_edit::Item::ArrayOfTables(v) => Value::Array(
            v.iter()
                .map(|t| Value::Object(t.iter().map(|(k, v)| (k.to_owned(), item(v))).collect()))
                .collect(),
        ),
        toml_edit::Item::None => Value::Null,
    }
}

pub fn native(env: &TestEnv, name: &str) -> Value {
    toml(&fs::read_to_string(env.codex_config()).unwrap())["mcp_servers"][name].clone()
}

pub fn record(env: &TestEnv, name: &str) -> Value {
    toml(&state(env))["records"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["name"] == name && r["harness"] == "codex")
        .cloned()
        .unwrap_or(Value::Null)
}

pub fn entry<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["harness"] == "codex")
        .flat_map(|h| h["entries"].as_array().unwrap())
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no Codex entry {name}: {value:#}"))
}

pub fn sync(env: &TestEnv) -> Value {
    ok(env, &["sync", "--harness", "codex"])
}

pub fn update_connection(env: &TestEnv, name: &str) {
    let before = definition(env, name);
    let after = before.replace("pol-mcp", "pol-mcp-v2");
    assert_ne!(before, after);
    env.write_local(name, &after);
}

pub fn assert_local(record: &Value) {
    assert_eq!(record["codex_policy_ownership"], "local", "{record:#}");
    assert_eq!(record["hash_domain"], "codex-connection-v1", "{record:#}");
}
