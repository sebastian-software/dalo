#![allow(dead_code)]

use crate::common;

pub(crate) use common::TestEnv;
pub use common::{definition, ok, snapshot, state, sync_codex};
use serde_json::Value;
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

pub fn toml(text: &str) -> Value {
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    common::toml_to_json(doc.as_item())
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
    common::harness_entry(value, "codex", name)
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
