//! Edge cases of Codex tool approval policies that the end-to-end suite in
//! `codex_approval_policy.rs` does not pin: a policy next to
//! `enabled_tools` / `disabled_tools`, an explicit server default of `auto`
//! against an absent one, invalid policies in a hand-written definition
//! (validation never echoes them), and the still-refused Codex keys.
//!
//! Every command runs in an isolated `TestEnv`, with the fake `claude` on
//! `PATH` and Codex present through its config file.

use super::common;

use std::fs;

use common::{TestEnv, contains_numeric_canary};
use serde_json::{Value, json};

fn setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    env
}

fn codex_entry(env: &TestEnv, name: &str) -> Value {
    let text = fs::read_to_string(env.codex_config()).unwrap();
    let document: toml_edit::DocumentMut = text.parse().unwrap();
    toml_to_json(document.as_item())["mcp_servers"][name].clone()
}

fn toml_to_json(item: &toml_edit::Item) -> Value {
    fn value(item: &toml_edit::Value) -> Value {
        match item {
            toml_edit::Value::String(text) => json!(text.value()),
            toml_edit::Value::Integer(number) => json!(number.value()),
            toml_edit::Value::Float(number) => json!(number.value()),
            toml_edit::Value::Boolean(flag) => json!(flag.value()),
            toml_edit::Value::Datetime(time) => json!(time.value().to_string()),
            toml_edit::Value::Array(items) => Value::Array(items.iter().map(value).collect()),
            toml_edit::Value::InlineTable(table) => Value::Object(
                table
                    .iter()
                    .map(|(key, inner)| (key.to_owned(), value(inner)))
                    .collect(),
            ),
        }
    }
    match item {
        toml_edit::Item::Value(inner) => value(inner),
        toml_edit::Item::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_owned(), toml_to_json(item)))
                .collect(),
        ),
        toml_edit::Item::ArrayOfTables(_) | toml_edit::Item::None => Value::Null,
    }
}

fn adopt_apply(env: &TestEnv, origin: &str) -> Value {
    let (code, preview, _) = env.json(&["adopt", origin]);
    assert_eq!(code, 0, "{preview:#}");
    let hash = preview["data"]["servers"][0]["entries"][0]["display_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, value, _) = env.json(&[
        "adopt",
        origin,
        "--apply",
        &format!("--expect={origin}={hash}"),
    ]);
    assert_eq!(code, 0, "{value:#}");
    value
}

fn operations(env: &TestEnv) -> Vec<(String, String)> {
    let (code, value, _) = env.json(&["sync"]);
    assert_eq!(code, 0, "{value:#}");
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|harness| harness["harness"] == "codex")
        .flat_map(|harness| harness["entries"].as_array().unwrap())
        .map(|entry| {
            (
                entry["name"].as_str().unwrap().to_owned(),
                entry["operation"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn definition(env: &TestEnv, name: &str) -> String {
    fs::read_to_string(
        env.default_store()
            .join(format!("local/servers/{name}.toml")),
    )
    .unwrap()
}

/// A policy for a tool that is disabled (or not enabled) is kept: the
/// policy and the tool filters are independent keys.
#[test]
fn a_policy_for_a_disabled_tool_is_kept_independently_of_the_tool_filters() {
    let env = setup();
    fs::write(
        env.codex_config(),
        "[mcp_servers.filtered]\ncommand = \"filteredalo-mcp\"\n\
         enabled_tools = [\"search\", \"web_fetch\"]\ndisabled_tools = [\"deploy\"]\n\
         default_tools_approval_mode = \"prompt\"\n\n\
         [mcp_servers.filtered.tools.deploy]\napproval_mode = \"approve\"\n\n\
         [mcp_servers.filtered.tools.never_enabled]\napproval_mode = \"writes\"\n",
    )
    .unwrap();
    let (code, inventory, _) = env.json(&["inventory"]);
    assert_eq!(code, 0, "{inventory:#}");
    let codex = inventory["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == "codex")
        .unwrap()["scopes"][0]["entries"][0]
        .clone();
    assert_eq!(codex["import"]["ok"], true, "{codex:#}");
    assert_eq!(
        codex["view"]["approval_policy"]["tools"],
        json!([
            {"tool": "deploy", "mode": "approve"},
            {"tool": "never_enabled", "mode": "writes"}
        ])
    );

    adopt_apply(&env, "codex:user:filtered");
    let stored = definition(&env, "filtered");
    for needle in [
        "disabled_tools = [\"deploy\"]",
        "enabled_tools = [\"search\", \"web_fetch\"]",
        "[harness.codex.tools.deploy]\napproval_mode = \"approve\"",
        "[harness.codex.tools.never_enabled]\napproval_mode = \"writes\"",
    ] {
        assert!(stored.contains(needle), "{needle}\n{stored}");
    }
    let entry = codex_entry(&env, "filtered");
    assert_eq!(entry["disabled_tools"], json!(["deploy"]));
    assert_eq!(entry["tools"]["deploy"]["approval_mode"], "approve");
    assert_eq!(
        operations(&env),
        [("filtered".to_owned(), "unchanged".to_owned())]
    );

    // Dropping the filter keeps the policy; dropping the policy keeps the
    // filter.
    let without_filter = stored.replace("disabled_tools = [\"deploy\"]\n", "");
    assert_ne!(without_filter, stored);
    env.write_local("filtered", &without_filter);
    assert_eq!(
        operations(&env),
        [("filtered".to_owned(), "update".to_owned())]
    );
    let entry = codex_entry(&env, "filtered");
    assert!(entry.get("disabled_tools").is_none(), "{entry:#}");
    assert_eq!(entry["tools"]["deploy"]["approval_mode"], "approve");

    let without_policy = stored.replace(
        "[harness.codex.tools.deploy]\napproval_mode = \"approve\"\n\n",
        "",
    );
    assert_ne!(without_policy, stored);
    env.write_local("filtered", &without_policy);
    assert_eq!(
        operations(&env),
        [("filtered".to_owned(), "update".to_owned())]
    );
    let entry = codex_entry(&env, "filtered");
    assert_eq!(entry["disabled_tools"], json!(["deploy"]));
    assert!(entry["tools"].get("deploy").is_none(), "{entry:#}");
    assert_eq!(entry["tools"]["never_enabled"]["approval_mode"], "writes");
}

/// An explicit server default of `auto` is not the same as none: it
/// survives adopt -> sync -> readback, differs from an absent default in the
/// preview, and removing it is an update that shows `auto -> unset`.
#[test]
fn explicit_auto_differs_from_an_absent_default_through_a_full_round_trip() {
    let env = setup();
    fs::write(
        env.codex_config(),
        "[mcp_servers.explicit]\nurl = \"https://explicit.example.test/mcp\"\n\
         default_tools_approval_mode = \"auto\"\n\n\
         [mcp_servers.absent]\nurl = \"https://absent.example.test/mcp\"\n\n\
         [mcp_servers.absent.tools.web]\napproval_mode = \"auto\"\n",
    )
    .unwrap();
    let (_, preview, _) = env.json(&["adopt", "codex:user:explicit"]);
    assert_eq!(
        preview["data"]["servers"][0]["definition"]["approval_policy"],
        json!({"default_mode": "auto", "tools": [], "hidden": []})
    );
    let (_, preview, _) = env.json(&["adopt", "codex:user:absent"]);
    assert_eq!(
        preview["data"]["servers"][0]["definition"]["approval_policy"],
        json!({"default_mode": null, "tools": [{"tool": "web", "mode": "auto"}], "hidden": []})
    );
    let (_, text, _) = env.text(&["adopt", "codex:user:explicit"]);
    assert!(
        text.contains("approval_policy=default_tools_approval_mode=auto"),
        "{text}"
    );

    adopt_apply(&env, "codex:user:explicit");
    adopt_apply(&env, "codex:user:absent");
    let explicit = definition(&env, "explicit");
    assert!(
        explicit.contains("default_tools_approval_mode = \"auto\""),
        "{explicit}"
    );
    assert!(!definition(&env, "absent").contains("default_tools_approval_mode"));
    assert_eq!(
        codex_entry(&env, "explicit")["default_tools_approval_mode"],
        "auto"
    );
    assert!(
        codex_entry(&env, "absent")
            .get("default_tools_approval_mode")
            .is_none()
    );
    assert!(
        operations(&env)
            .iter()
            .all(|(_, operation)| operation == "unchanged")
    );

    // Removing the explicit `auto` is a real change and the preview says so.
    env.write_local(
        "explicit",
        &explicit.replace("default_tools_approval_mode = \"auto\"\n", ""),
    );
    let (code, text, _) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("approval policy (update): default_tools_approval_mode: auto -> unset"),
        "{text}"
    );
    assert_eq!(
        operations(&env)
            .into_iter()
            .find(|(name, _)| name == "explicit")
            .unwrap()
            .1,
        "update"
    );
    assert!(
        codex_entry(&env, "explicit")
            .get("default_tools_approval_mode")
            .is_none()
    );
}

/// Invalid policies in a hand-written definition are refused before any
/// write and never echoed, whichever command reports them.
#[test]
fn invalid_definition_policies_are_refused_without_an_echo() {
    for (label, policy) in [
        (
            "secret-shaped mode",
            "default_tools_approval_mode = \"ghp_CANARYabcdefghijklmnopqrstuvwxyz0123\"\n",
        ),
        (
            "secret-shaped tool mode",
            "[harness.codex.tools.web]\napproval_mode = \"sk-CANARYabcdefghijklmnopqrstuvwxyz0123\"\n",
        ),
        (
            "secret-shaped tool name",
            "[harness.codex.tools.ghp_CANARYabcdefghijklmnopqrstuvwxyz0123]\napproval_mode = \"approve\"\n",
        ),
        (
            "unknown nested key",
            "[harness.codex.tools.web]\napproval_mode = \"auto\"\nCANARY_KEY = 1\n",
        ),
        (
            "output_token_limit",
            "[harness.codex.tools.web]\napproval_mode = \"auto\"\noutput_token_limit = 4711\n",
        ),
    ] {
        let env = setup();
        fs::write(env.codex_config(), "").unwrap();
        let body = if policy.starts_with("[harness.codex.tools") {
            policy.to_owned()
        } else {
            format!("[harness.codex]\n{policy}")
        };
        env.write_local(
            "bad",
            &format!(
                "name = \"bad\"\n[transport]\ntype = \"stdio\"\ncommand = \"badalo-mcp\"\n{body}"
            ),
        );
        env.cmd().args(["select", "bad"]).assert().success();
        // The refusal is real: the sync reports the invalid definition.
        let (_, value, _) = env.json(&["sync"]);
        assert!(
            value.to_string().contains("invalid-winner"),
            "{label}: {value:#}"
        );
        for json in [false, true] {
            for args in [
                &["sync"][..],
                &["sync", "--dry-run"],
                &["status"],
                &["status", "bad"],
                &["doctor"],
                &["inventory"],
            ] {
                let mut cmd = env.cmd();
                if json {
                    cmd.arg("--json");
                }
                let output = cmd.args(args).output().unwrap();
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                );
                assert!(
                    !text.contains("CANARY") && !contains_numeric_canary(&text, "4711"),
                    "{label} leaked from {args:?} json={json}:\n{text}"
                );
            }
        }
        // Nothing reached the Codex file.
        let config = fs::read_to_string(env.codex_config()).unwrap();
        assert!(!config.contains("badalo-mcp"), "{label}: {config}");
    }
}

/// `http_headers_helper` and `experimental_environment` stay refused, with
/// or without a policy next to them, and adoption writes nothing for them.
#[test]
fn helper_and_environment_stay_refused_next_to_a_policy() {
    let env = setup();
    let config = "[mcp_servers.helper]\nurl = \"https://helper.example.test/mcp\"\n\
                  http_headers_helper = \"/usr/local/bin/CANARY_HELPER\"\n\
                  default_tools_approval_mode = \"approve\"\n\n\
                  [mcp_servers.environment]\ncommand = \"env-mcp\"\n\
                  experimental_environment = \"remote\"\n\
                  tools.web.approval_mode = \"prompt\"\n";
    fs::write(env.codex_config(), config).unwrap();
    for (origin, field) in [
        ("codex:user:helper", "http_headers_helper"),
        ("codex:user:environment", "experimental_environment"),
    ] {
        let (code, value, stderr) = env.json(&["adopt", origin, "--apply"]);
        assert_ne!(code, 0, "{value:#}");
        let text = format!("{value}{stderr}");
        assert!(
            text.contains(field) && text.contains("excluded-key"),
            "{text}"
        );
        assert!(!text.contains("CANARY"), "{text}");
    }
    assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), config);
    assert!(
        !env.default_store()
            .join("local/servers/helper.toml")
            .exists()
    );
    assert!(
        !env.default_store()
            .join("local/servers/environment.toml")
            .exists()
    );
}
