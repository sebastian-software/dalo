//! Helpers for the Claude Code sync and tool-policy tests.

use std::fs;

use serde_json::Value;

use super::{TestEnv, stdio};

/// The tool policy of `gh`: one `allow`, one `ask` and one `deny` rule.
pub const TOOLS: &str = "read = \"allow\"\nwrite = \"ask\"\ndelete = \"deny\"\n";

/// An initialized environment with the fake `claude` as the only program on
/// `PATH`.
pub fn setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    env
}

pub fn select(env: &TestEnv, name: &str) {
    env.cmd()
        .args(["select", name, "--harness", "claude"])
        .assert()
        .success();
}

pub fn entry<'a>(value: &'a Value, name: &str) -> &'a Value {
    claude(value)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry `{name}` in {value:#}"))
}

pub fn claude(value: &Value) -> &Value {
    let harnesses = value
        .get("data")
        .map_or(&value["harnesses"], |data| &data["harnesses"]);
    harnesses
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == "claude")
        .unwrap_or_else(|| panic!("no claude harness in {value:#}"))
}

/// `(array, rule, change, outcome)` of every rule of an entry.
pub fn rules(value: &Value, name: &str) -> Vec<(String, String, String, String)> {
    entry(value, name)["permission_rule_changes"]["rules"]
        .as_array()
        .unwrap_or_else(|| panic!("no rules for `{name}` in {value:#}"))
        .iter()
        .map(|rule| {
            let text = |key: &str| rule[key].as_str().unwrap_or("").to_owned();
            (text("array"), text("rule"), text("change"), text("outcome"))
        })
        .collect()
}

pub fn row(
    array: &str,
    rule: &str,
    change: &str,
    outcome: &str,
) -> (String, String, String, String) {
    (
        array.to_owned(),
        rule.to_owned(),
        change.to_owned(),
        outcome.to_owned(),
    )
}

pub fn servers(env: &TestEnv) -> serde_json::Map<String, Value> {
    fs::read_to_string(env.claude_config())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["mcpServers"].as_object().cloned())
        .unwrap_or_default()
}

pub fn definition(name: &str, tools: &str) -> String {
    format!(
        "{}[tool_policy.tools]\n{tools}",
        stdio(name, "/usr/local/bin/gh-mcp")
    )
}

/// An initialized store with `gh` (the policy [`TOOLS`]) selected for
/// Claude Code.
pub fn opted_in() -> TestEnv {
    let env = setup();
    env.write_local("gh", &definition("gh", TOOLS));
    select(&env, "gh");
    env
}

pub fn notice(value: &Value, name: &str) -> String {
    entry(value, name)["notice"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}
