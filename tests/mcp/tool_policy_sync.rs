//! CLI regression coverage for Dalo MCP.
//! Internal hook tests and obsolete V1 compatibility are outside this CLI suite.

use crate::common::claude::{
    TOOLS, claude, definition, entry, notice, opted_in, row, rules, select, servers, setup,
};
use crate::common::{TestEnv, stdio};
use crate::common::{settings, state, sync_json};
use serde_json::{Value, json};
use std::fs;
const READ: &str = "mcp__gh__read";

const WRITE: &str = "mcp__gh__write";

const DELETE: &str = "mcp__gh__delete";

const RESTART: &str = "restart running Claude Code sessions";

const LIMITATION: &str = "managed and enterprise settings";

const WITH_LIST: &str = "read = \"allow\"\nwrite = \"ask\"\ndelete = \"deny\"\nlist = \"allow\"\n";

fn unselect(env: &TestEnv, name: &str) {
    env.cmd().args(["unselect", name]).assert().success();
}

fn settings_text(env: &TestEnv) -> Option<String> {
    fs::read_to_string(settings(env)).ok()
}

fn write_settings(env: &TestEnv, value: &Value) {
    fs::write(settings(env), serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn settings_json(env: &TestEnv) -> Value {
    serde_json::from_str(&settings_text(env).expect("settings.json")).unwrap()
}

/// The string elements of `permissions.<array>`.
fn array(env: &TestEnv, array: &str) -> Vec<String> {
    settings_text(env)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["permissions"][array].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn has(env: &TestEnv, name: &str, rule: &str) -> bool {
    array(env, name).iter().any(|item| item == rule)
}

fn notices(value: &Value) -> Vec<String> {
    claude(value)["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| notice.as_str().unwrap().to_owned())
        .collect()
}

/// The write-order invariants on disk: no owned `allow` without the entry,
/// no entry without its `deny` / `ask`.
fn assert_invariants(env: &TestEnv, context: &str) {
    let entry = servers(env).contains_key("gh");
    if !entry {
        assert!(!has(env, "allow", READ), "allow without entry: {context}");
    }
    if entry && state(env).contains("name = \"gh\"") {
        assert!(has(env, "deny", DELETE), "entry without deny: {context}");
        assert!(has(env, "ask", WRITE), "entry without ask: {context}");
    }
}

/// After a clean sync: the entry and all three rules, every record owned.
fn assert_converged(env: &TestEnv) {
    let (code, value) = sync_json(env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(servers(env).contains_key("gh"));
    assert_eq!(array(env, "allow"), [READ]);
    assert_eq!(array(env, "ask"), [WRITE]);
    assert_eq!(array(env, "deny"), [DELETE]);
    let state = state(env);
    assert!(!state.contains("status = \"pending\""), "{state}");
    assert_eq!(state.matches("kind = \"permission_rule\"").count(), 3);
}

#[test]
fn add_writes_every_rule_and_owns_it_and_a_repeated_sync_should_be_a_no_op() {
    let env = opted_in();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "add");
    assert_eq!(entry(&value, "gh")["outcome"], "applied");
    let changes = &entry(&value, "gh")["permission_rule_changes"];
    assert_eq!(changes["settings"], json!(settings(&env).to_string_lossy()));
    assert_eq!(changes["conflicts"], json!([]));
    assert_eq!(changes["other_rules"], 0);
    assert_eq!(changes["refused"], Value::Null);
    assert_eq!(
        changes["rules"],
        json!([
            { "array": "allow", "rule": READ, "change": "add", "phase": "loosening", "outcome": "applied" },
            { "array": "ask", "rule": WRITE, "change": "add", "phase": "tightening", "outcome": "applied" },
            { "array": "deny", "rule": DELETE, "change": "add", "phase": "tightening", "outcome": "applied" },
        ])
    );
    assert_eq!(entry(&value, "gh")["widening"], Value::Null);
    let harness_notices = notices(&value);
    assert_eq!(
        harness_notices
            .iter()
            .filter(|n| n.starts_with(RESTART))
            .count(),
        1
    );
    assert_eq!(
        harness_notices
            .iter()
            .filter(|n| n.starts_with(LIMITATION))
            .count(),
        1
    );
    assert_eq!(
        settings_json(&env),
        json!({ "permissions": { "allow": [READ], "ask": [WRITE], "deny": [DELETE] } })
    );
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(settings(&env)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let state_text = state(&env);
    assert_eq!(state_text.matches("kind = \"permission_rule\"").count(), 3);
    assert_eq!(state_text.matches("status = \"owned\"").count(), 4);
    assert_eq!(state_text.matches("inserted_array = true").count(), 3);

    // Repeated sync: no write at all.
    let before = (state(&env), settings_text(&env));
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "keep" && outcome == "unchanged")
    );
    assert!(notices(&value).is_empty(), "{value:#}");
    assert_eq!((state(&env), settings_text(&env)), before);
}

#[test]
fn a_setup_without_a_policy_reads_and_should_write_no_settings() {
    let env = setup();
    env.write_local("plain", &stdio("plain", "/usr/local/bin/plain"));
    select(&env, "plain");
    // Even a refused settings file does not matter without a policy.
    fs::write(settings(&env), "{ CANARY not json").unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        entry(&value, "plain")["permission_rule_changes"],
        Value::Null
    );
    assert_eq!(entry(&value, "plain")["widening"], Value::Null);
    assert!(notices(&value).is_empty(), "{value:#}");
    assert!(!state(&env).contains("permission_rule"));
    assert_eq!(settings_text(&env).unwrap(), "{ CANARY not json");
}

#[test]
fn foreign_bytes_should_stay_byte_identical() {
    let env = opted_in();
    let original = "{\n  \"CANARY_KEY\" :   \"CANARY_VALUE\",\n  \"permissions\": {\n    \"allow\": [ \"CANARY_ALLOW\" ],\n    \"defaultMode\": \"CANARY_MODE\"\n  },\n  \"tail\": [1,2,  3]\n}\n";
    fs::write(settings(&env), original).unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let text = settings_text(&env).unwrap();
    assert!(
        text.starts_with("{\n  \"CANARY_KEY\" :   \"CANARY_VALUE\",\n  \"permissions\": {\n"),
        "{text}"
    );
    assert!(text.ends_with("\n  \"tail\": [1,2,  3]\n}\n"), "{text}");
    assert!(text.contains("\"defaultMode\": \"CANARY_MODE\""));
    assert_eq!(array(&env, "allow"), ["CANARY_ALLOW", READ]);
    // The pre-existing allow array was not inserted by dalo-mcp.
    assert_eq!(state(&env).matches("inserted_array = true").count(), 2);
    // Dropping the policy removes only the owned rules; the pre-existing
    // array stays, the inserted ones go.
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let text = settings_text(&env).unwrap();
    assert!(
        text.starts_with("{\n  \"CANARY_KEY\" :   \"CANARY_VALUE\",\n  \"permissions\": {\n"),
        "{text}"
    );
    assert!(text.ends_with("\n  \"tail\": [1,2,  3]\n}\n"), "{text}");
    assert_eq!(
        settings_json(&env),
        serde_json::from_str::<Value>(original).unwrap()
    );
}

#[test]
fn update_should_move_adds_and_remove_rules_with_an_inherited_notice() {
    let env = opted_in();
    sync_json(&env, &[]);
    // `read` moves to deny, `write` leaves the policy, `list` is new; the
    // command changes too, so the entry is updated.
    env.write_local(
        "gh",
        &definition(
            "gh",
            "read = \"deny\"\ndelete = \"deny\"\nlist = \"allow\"\n",
        )
        .replace("gh-mcp", "gh-mcp2"),
    );
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "update");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", "mcp__gh__list", "add", "applied"),
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "remove", "applied"),
            row("deny", DELETE, "keep", "unchanged"),
            row("deny", READ, "add", "applied"),
        ]
    );
    assert!(notice(&value, "gh").contains("fall back to Claude Code's own prompting"));
    assert_eq!(array(&env, "allow"), ["mcp__gh__list"]);
    // The ask array dalo-mcp inserted is removed once empty.
    assert!(settings_json(&env)["permissions"].get("ask").is_none());
    assert_eq!(array(&env, "deny"), [DELETE, READ]);
}

#[test]
fn dropping_the_policy_should_remove_owned_rules_and_inserted_arrays() {
    let env = opted_in();
    sync_json(&env, &[]);
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "remove", "applied"),
            row("deny", DELETE, "remove", "applied"),
        ]
    );
    // The file and the `permissions` object stay.
    assert_eq!(settings_json(&env), json!({ "permissions": {} }));
    assert!(!state(&env).contains("permission_rule"));
    // Without records and without a policy the field is null again.
    let (_, value) = sync_json(&env, &[]);
    assert_eq!(entry(&value, "gh")["permission_rule_changes"], Value::Null);
}

#[test]
fn vanished_entry_should_be_re_added_and_its_rules_kept() {
    let env = opted_in_synced();
    let mut config: Value =
        serde_json::from_str(&fs::read_to_string(env.claude_config()).unwrap()).unwrap();
    config["mcpServers"].as_object_mut().unwrap().remove("gh");
    fs::write(env.claude_config(), config.to_string()).unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "vanished");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, _)| change == "keep")
    );
    assert!(servers(&env).contains_key("gh"));
}

fn opted_in_synced() -> TestEnv {
    let env = opted_in();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    env
}

#[test]
fn remove_should_take_the_allow_first_and_the_deny_after_the_entry() {
    let env = opted_in_synced();
    unselect(&env, "gh");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "remove");
    assert_eq!(
        entry(&value, "gh")["permission_rule_changes"]["rules"],
        json!([
            { "array": "allow", "rule": READ, "change": "remove", "phase": "tightening", "outcome": "applied" },
            { "array": "ask", "rule": WRITE, "change": "remove", "phase": "loosening", "outcome": "applied" },
            { "array": "deny", "rule": DELETE, "change": "remove", "phase": "loosening", "outcome": "applied" },
        ])
    );
    assert!(!servers(&env).contains_key("gh"));
    assert_eq!(settings_json(&env), json!({ "permissions": {} }));
    assert!(!state(&env).contains("permission_rule"));
}

#[test]
fn orphaned_rules_should_be_removed_without_a_cli_call() {
    let env = opted_in_synced();
    unselect(&env, "gh");
    let mut config: Value =
        serde_json::from_str(&fs::read_to_string(env.claude_config()).unwrap()).unwrap();
    config["mcpServers"].as_object_mut().unwrap().remove("gh");
    fs::write(env.claude_config(), config.to_string()).unwrap();
    let calls = env.claude_calls().len();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "orphaned");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "remove" && outcome == "applied")
    );
    let removes = env.claude_calls()[calls..]
        .iter()
        .filter(|call| call["args"][1] == "remove")
        .count();
    assert_eq!(removes, 0);
    assert!(!state(&env).contains("permission_rule"));
}

#[test]
fn a_lost_update_should_remove_the_allow_and_recover_as_vanished() {
    let env = opted_in_synced();
    env.write_local("gh", &definition("gh", TOOLS).replace("gh-mcp", "gh-mcp2"));
    env.claude_mode(&["fail add-json gh"]);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 4, "{value:#}");
    assert_eq!(entry(&value, "gh")["outcome"], "lost");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "keep", "unchanged"),
            row("deny", DELETE, "keep", "unchanged"),
        ]
    );
    assert!(!servers(&env).contains_key("gh"));
    assert!(!has(&env, "allow", READ));
    assert!(has(&env, "deny", DELETE) && has(&env, "ask", WRITE));
    // The next sync re-adds the entry, then the allow.
    env.claude_mode(&[]);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "vanished");
    assert_eq!(rules(&value, "gh")[0], row("allow", READ, "add", "applied"));
    assert_converged(&env);
}

#[test]
fn collisions_should_wait_for_take_over() {
    let env = opted_in();
    // A manual entry with the same name and other content.
    fs::write(
        env.claude_config(),
        json!({ "mcpServers": { "gh": { "command": "/opt/other", "args": [] } } }).to_string(),
    )
    .unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "collision");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "add" && outcome == "waiting")
    );
    assert!(settings_text(&env).is_none());
    assert!(!notices(&value).iter().any(|n| n.starts_with(RESTART)));
    let (code, value) = sync_json(&env, &["--harness", "claude", "--take-over", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "add" && outcome == "applied")
    );
    assert_converged(&env);
}

#[test]
fn identical_collisions_should_wait_for_take_over() {
    let env = opted_in();
    // What dalo-mcp would write, written by hand.
    fs::write(
        env.claude_config(),
        json!({ "mcpServers": { "gh": { "command": "/usr/local/bin/gh-mcp", "args": [], "env": {} } } }).to_string(),
    )
    .unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "identical_collision");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, _, outcome)| outcome == "waiting")
    );
    assert!(settings_text(&env).is_none());
    let (code, value) = sync_json(&env, &["--take-over", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert_converged(&env);
}

/// Removes `rule` from `array` of the settings file by hand.
fn remove_by_hand(env: &TestEnv, name: &str, rule: &str) {
    let mut value = settings_json(env);
    value["permissions"][name]
        .as_array_mut()
        .unwrap()
        .retain(|item| item != rule);
    write_settings(env, &value);
}

/// Frozen and waiting states: a lost deny is re-added at the recorded path,
/// a new allow and a removal are not written.
fn assert_frozen(value: &Value, env: &TestEnv, outcome: &str) {
    assert_eq!(
        rules(value, "gh"),
        [
            row("allow", "mcp__gh__list", "add", outcome),
            row("allow", READ, "keep", "unchanged"),
            row("ask", WRITE, "keep", "unchanged"),
            row("deny", DELETE, "re_add", "applied"),
        ],
        "{value:#}"
    );
    assert!(has(env, "deny", DELETE));
    assert!(!has(env, "allow", "mcp__gh__list"));
    assert!(notice(value, "gh").contains("dalo mcp unmanage gh --provider claude"));
    assert!(notices(value).iter().any(|n| n.starts_with(RESTART)));
}

#[test]
fn drift_should_freeze_the_rules_but_re_adds_a_lost_deny() {
    let env = opted_in_synced();
    let mut config: Value =
        serde_json::from_str(&fs::read_to_string(env.claude_config()).unwrap()).unwrap();
    config["mcpServers"]["gh"]["args"] = json!(["--changed"]);
    fs::write(env.claude_config(), config.to_string()).unwrap();
    env.write_local("gh", &definition("gh", WITH_LIST));
    remove_by_hand(&env, "deny", DELETE);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "drift");
    assert_frozen(&value, &env, "frozen");
}

#[test]
fn held_should_freeze_the_rules_but_re_adds_a_lost_deny() {
    let env = setup();
    let team = env.source_dir("team");
    fs::write(team.join("servers/gh.toml"), definition("gh", TOOLS)).unwrap();
    env.cmd()
        .args(["source", "add"])
        .arg(&team)
        .args(["--id", "team", "--priority", "5"])
        .assert()
        .success();
    select(&env, "gh");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    fs::write(team.join("servers/gh.toml"), definition("gh", WITH_LIST)).unwrap();
    env.cmd()
        .args(["source", "remove", "team"])
        .assert()
        .success();
    remove_by_hand(&env, "deny", DELETE);
    remove_by_hand(&env, "ask", WRITE);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "held");
    // The policy of a held server is unknown: owned rules stay as recorded.
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "keep", "unchanged"),
            row("ask", WRITE, "re_add", "applied"),
            row("deny", DELETE, "re_add", "applied"),
        ]
    );
    assert!(has(&env, "deny", DELETE) && has(&env, "ask", WRITE));
    assert!(servers(&env).contains_key("gh"));
}

#[test]
fn blocked_owned_entries_drop_unwanted_should_allow_and_re_add_a_lost_deny() {
    let env = opted_in_synced();
    // The policy is dropped, and a Codex tool filter blocks the entry.
    env.write_local(
        "gh",
        &format!(
            "{}[harness.codex]\nenabled_tools = [\"read\"]\n",
            stdio("gh", "/usr/local/bin/gh-mcp2")
        ),
    );
    remove_by_hand(&env, "deny", DELETE);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "blocked");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "remove", "waiting"),
            row("deny", DELETE, "re_add", "applied"),
        ]
    );
    // An allow the dropped policy no longer grants never outlives it, even
    // while the entry waits; the tightening ask and deny stay until then.
    assert!(!has(&env, "allow", READ));
    assert!(has(&env, "ask", WRITE) && has(&env, "deny", DELETE));
}

#[test]
fn doctor_should_promise_the_re_add_that_sync_delivers() {
    let env = opted_in_synced();
    remove_by_hand(&env, "deny", DELETE);
    let checks = |env: &TestEnv| -> Vec<Value> {
        let (code, value, _) = env.json(&["doctor"]);
        assert_eq!(code, 0, "{value:#}");
        value["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|check| check["check"] == "permission_rules")
            .cloned()
            .collect()
    };
    let before = checks(&env);
    assert_eq!(before.len(), 1, "{before:#?}");
    assert_eq!(before[0]["severity"], "warn");
    assert!(
        before[0]["hint"]
            .as_str()
            .unwrap()
            .starts_with("the next `dalo mcp sync` re-adds a missing owned `deny` or `ask` rule"),
        "{before:#?}"
    );
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh").contains(&row("deny", DELETE, "re_add", "applied")),
        "{value:#}"
    );
    let after = checks(&env);
    assert_eq!(after.len(), 1, "{after:#?}");
    assert_eq!(after[0]["severity"], "ok");
}

#[test]
fn a_removed_or_moved_deny_or_should_ask_is_re_added_with_an_unmanage_hint() {
    let env = opted_in_synced();
    remove_by_hand(&env, "ask", WRITE);
    // The deny is moved to allow by hand: it counts as removed.
    remove_by_hand(&env, "deny", DELETE);
    let mut value = settings_json(&env);
    value["permissions"]["allow"]
        .as_array_mut()
        .unwrap()
        .push(json!(DELETE));
    write_settings(&env, &value);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "keep", "unchanged"),
            row("ask", WRITE, "re_add", "applied"),
            row("deny", DELETE, "re_add", "applied"),
        ]
    );
    assert!(notice(&value, "gh").contains("run `dalo mcp unmanage gh --provider claude`"));
    assert!(notices(&value).iter().any(|n| n.starts_with(RESTART)));
    assert!(has(&env, "deny", DELETE) && has(&env, "ask", WRITE));
    // The manual allow element stays.
    assert!(has(&env, "allow", DELETE));
}

#[test]
fn a_removed_should_allow_is_per_rule_drift_restored_only_by_take_over() {
    let env = opted_in_synced();
    remove_by_hand(&env, "allow", READ);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_eq!(
        rules(&value, "gh")[0],
        row("allow", READ, "re_add", "drift")
    );
    assert!(notice(&value, "gh").contains("dalo mcp sync --provider claude --take-over gh"));
    assert!(!has(&env, "allow", READ));
    // Still drift on the next run; the record stays owned.
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(
        rules(&value, "gh")[0],
        row("allow", READ, "re_add", "drift")
    );
    let (code, value) = sync_json(&env, &["--harness", "claude", "--take-over", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        rules(&value, "gh")[0],
        row("allow", READ, "re_add", "applied")
    );
    assert!(has(&env, "allow", READ));
}

#[test]
fn a_hand_made_duplicate_should_be_no_drift() {
    let env = opted_in_synced();
    let mut value = settings_json(&env);
    value["permissions"]["deny"] = json!([DELETE, DELETE]);
    write_settings(&env, &value);
    let before = (state(&env), settings_text(&env));
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, _)| change == "keep")
    );
    assert_eq!((state(&env), settings_text(&env)), before);
    // Removing the policy removes one occurrence: dalo-mcp owns exactly one.
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    sync_json(&env, &[]);
    assert_eq!(array(&env, "deny"), [DELETE]);
}

#[test]
fn an_identical_manual_rule_should_be_a_collision_adopted_by_take_over() {
    let env = opted_in();
    write_settings(
        &env,
        &json!({ "permissions": { "allow": [READ], "deny": [DELETE] } }),
    );
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "add");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "add", "collision"),
            row("ask", WRITE, "add", "applied"),
            row("deny", DELETE, "add", "collision"),
        ]
    );
    assert!(notice(&value, "gh").contains("an identical permission rule exists"));
    let state_text = state(&env);
    assert_eq!(state_text.matches("kind = \"permission_rule\"").count(), 1);
    let before = settings_text(&env);
    let (code, value) = sync_json(&env, &["--harness", "claude", "--take-over", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        entry(&value, "gh")["permission_rule_changes"]["rules"],
        json!([
            { "array": "allow", "rule": READ, "change": "take_over", "phase": null, "outcome": "recorded" },
            { "array": "ask", "rule": WRITE, "change": "keep", "phase": null, "outcome": "unchanged" },
            { "array": "deny", "rule": DELETE, "change": "take_over", "phase": null, "outcome": "recorded" },
        ])
    );
    // Adopted without a write; no pending record was left.
    assert_eq!(settings_text(&env), before);
    let state_text = state(&env);
    assert_eq!(state_text.matches("kind = \"permission_rule\"").count(), 3);
    assert!(!state_text.contains("pending"));
    // The adopted manual arrays were not inserted by dalo-mcp.
    assert_eq!(state_text.matches("inserted_array = true").count(), 1);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, _)| change == "keep")
    );
}

#[test]
fn a_running_session_that_should_drop_rules_gets_its_deny_back_and_drift_for_its_allow() {
    let env = opted_in_synced();
    // A running Claude Code session rewrites settings.json from its stale
    // copy: the owned allow and deny of `gh` are gone.
    write_settings(
        &env,
        &json!({ "CANARY_SESSION": true, "permissions": { "ask": [WRITE] } }),
    );
    let records = state(&env);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_eq!(entry(&value, "gh")["outcome"], "unchanged");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "re_add", "drift"),
            row("ask", WRITE, "keep", "unchanged"),
            row("deny", DELETE, "re_add", "applied"),
        ]
    );
    assert!(notices(&value).iter().any(|n| n.starts_with(RESTART)));
    assert!(has(&env, "deny", DELETE) && !has(&env, "allow", READ));
    // The entry record is untouched.
    let entry_part = |text: &str| text.split("kind = ").next().unwrap().to_owned();
    assert_eq!(entry_part(&state(&env)), entry_part(&records));
}

#[test]
fn dry_should_run_plans_rule_changes_and_writes_nothing() {
    let env = opted_in();
    let before = state(&env);
    let (code, value) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "add" && outcome == "planned")
    );
    assert!(notices(&value).iter().any(|n| n.starts_with(RESTART)));
    assert!(notices(&value).iter().any(|n| n.starts_with(LIMITATION)));
    assert!(settings_text(&env).is_none());
    assert_eq!(state(&env), before);
    // A removal is planned too, and still nothing is written.
    sync_json(&env, &[]);
    unselect(&env, "gh");
    let before = (state(&env), settings_text(&env));
    let (code, value) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "remove" && outcome == "planned")
    );
    assert_eq!((state(&env), settings_text(&env)), before);
}

#[test]
fn a_refused_settings_file_should_block_only_opted_in_entries() {
    let env = opted_in();
    env.write_local("plain", &stdio("plain", "/usr/local/bin/plain"));
    select(&env, "plain");
    fs::write(settings(&env), "{ \"CANARY\": [ }").unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 3, "{value:#}");
    let gh = entry(&value, "gh");
    assert_eq!(gh["operation"], "blocked");
    assert_eq!(gh["outcome"], "blocked");
    assert_eq!(gh["error"]["reason"], "claude_settings_refused");
    let hint = gh["error"]["message"].as_str().unwrap();
    assert!(hint.contains(&*settings(&env).to_string_lossy()) && hint.contains("invalid_json"));
    assert_eq!(gh["permission_rule_changes"]["refused"], "invalid_json");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, _, outcome)| outcome == "blocked")
    );
    assert_eq!(claude(&value)["error"]["reason"], "claude_settings_refused");
    // The other entry proceeds; the blocked one is not written.
    assert_eq!(entry(&value, "plain")["outcome"], "applied");
    assert!(servers(&env).contains_key("plain") && !servers(&env).contains_key("gh"));
    assert_eq!(settings_text(&env).unwrap(), "{ \"CANARY\": [ }");
}

#[test]
fn a_refused_file_should_keep_the_entry_of_a_removed_opted_in_server() {
    let env = opted_in_synced();
    unselect(&env, "gh");
    fs::write(settings(&env), "[\"CANARY\"]").unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "blocked");
    assert_eq!(
        entry(&value, "gh")["permission_rule_changes"]["refused"],
        "not_an_object"
    );
    // The entry and every record stay.
    assert!(servers(&env).contains_key("gh"));
    assert!(state(&env).contains("name = \"gh\""));
    assert_eq!(state(&env).matches("kind = \"permission_rule\"").count(), 3);
}

#[test]
fn a_failed_cli_add_should_keep_the_deny_and_skip_the_allow() {
    let env = opted_in();
    env.claude_mode(&["fail add-json gh"]);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 4, "{value:#}");
    assert_eq!(entry(&value, "gh")["outcome"], "failed");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "add", "skipped"),
            row("ask", WRITE, "add", "applied"),
            row("deny", DELETE, "add", "applied"),
        ]
    );
    assert!(!has(&env, "allow", READ));
    assert_invariants(&env, "cli add");
    env.claude_mode(&[]);
    assert_converged(&env);
}

#[test]
fn a_failed_cli_remove_should_keep_the_entry_its_deny_and_retry() {
    let env = opted_in_synced();
    unselect(&env, "gh");
    env.claude_mode(&["fail remove gh"]);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 4, "{value:#}");
    assert_eq!(entry(&value, "gh")["error"]["reason"], "harness_cli_failed");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "remove", "skipped"),
            row("deny", DELETE, "remove", "skipped"),
        ]
    );
    assert!(servers(&env).contains_key("gh"));
    assert!(!has(&env, "allow", READ) && has(&env, "deny", DELETE));
    assert_invariants(&env, "cli remove");
    env.claude_mode(&[]);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(!servers(&env).contains_key("gh"));
    assert!(!state(&env).contains("permission_rule"));
}

#[test]
fn a_refused_file_should_keep_the_entry_after_source_remove() {
    let env = setup();
    let team = env.source_dir("team");
    fs::write(team.join("servers/gh.toml"), definition("gh", TOOLS)).unwrap();
    env.cmd()
        .args(["source", "add"])
        .arg(&team)
        .args(["--id", "team", "--priority", "5"])
        .assert()
        .success();
    select(&env, "gh");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    env.cmd()
        .args(["source", "remove", "team"])
        .assert()
        .success();
    fs::write(settings(&env), "{\"permissions\": {\"deny\": {}}}").unwrap();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "blocked");
    assert_eq!(
        entry(&value, "gh")["error"]["reason"],
        "claude_settings_refused"
    );
    assert_eq!(
        entry(&value, "gh")["permission_rule_changes"]["refused"],
        "rule_list_not_an_array"
    );
    assert!(servers(&env).contains_key("gh"));
    assert_eq!(state(&env).matches("kind = \"permission_rule\"").count(), 3);
}

/// The definition hash `resolve` shows for a server.
fn definition_hash(env: &TestEnv, name: &str) -> String {
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0, "{value}");
    value["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == name)
        .unwrap()["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn hold_pending_approval_should_keep_the_rules_as_last_approved() {
    let env = TestEnv::new().with_git();
    let claude_bin = env.fake_claude_dir();
    let git_bin = env.git_bin();
    let env = env.with_path(&[git_bin, claude_bin]);
    env.init();
    let team = env.team("personal");
    team.write("servers/gh.toml", definition("gh", TOOLS));
    team.commit("first");
    select(&env, "gh");
    let hash = definition_hash(&env, "gh");
    let (code, value, _) = env.json(&["approve", "gh", "--expect", &hash]);
    assert_eq!(code, 0, "{value}");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(has(&env, "deny", DELETE));
    // Upstream allows everything now; the new hash waits for approval.
    team.write(
        "servers/gh.toml",
        definition(
            "gh",
            "read = \"allow\"\nwrite = \"allow\"\ndelete = \"allow\"\n",
        ),
    );
    team.commit("allow all");
    remove_by_hand(&env, "deny", DELETE);
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "held");
    assert_eq!(entry(&value, "gh")["reason"], "pending_approval");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "keep", "unchanged"),
            row("ask", WRITE, "keep", "unchanged"),
            row("deny", DELETE, "re_add", "applied"),
        ]
    );
    assert_eq!(array(&env, "allow"), [READ]);
    assert_eq!(array(&env, "ask"), [WRITE]);
    assert_eq!(array(&env, "deny"), [DELETE]);
}
