//! CLI regression coverage for Dalo MCP.
//! Internal hook tests and obsolete V1 compatibility are outside this CLI suite.

use crate::common::{TestEnv, snapshot};
use std::fs;
use std::path::Path;
fn rule_state(settings: &Path) -> String {
    format!(
        "schema_version = 2\n\n[[records]]\nkind = \"permission_rule\"\nharness = \"claude\"\n\
         settings = \"{}\"\narray = \"deny\"\nrule = \"mcp__one__delete_repo\"\n\
         status = \"owned\"\ninserted_array = true\ntime = 7\nversion = \"0.1.0\"\n\
         target = \"work\"\n",
        settings.display()
    )
}

/// Runs a refused command: an expected failure with the reason `expected`.
fn refused(env: &TestEnv, args: &[&str], expected: &str) {
    let (code, value, err) = env.json(args);
    assert_eq!(code, 1, "{value:#}\n{err}");
    assert_eq!(crate::common::error_code(&value), expected, "{value:#}");
}

#[test]
fn a_target_holding_only_rule_records_should_be_not_empty() {
    let env = TestEnv::new();
    env.init();
    let root = env.root().join("work-root");
    fs::create_dir_all(&root).unwrap();
    env.cmd()
        .args([
            "target",
            "add",
            "work",
            "--harness",
            "claude",
            "--config-dir",
        ])
        .arg(&root)
        .assert()
        .success();
    let state = env.default_store().join("state.toml");
    let text = rule_state(&root.join("settings.json"));
    fs::write(&state, &text).unwrap();

    // `records` counts entry records; the rule records are counted apart.
    let (code, value, err) = env.json(&["target", "show", "work"]);
    assert_eq!(code, 0, "{value:#}\n{err}");
    assert_eq!(value["targets"][0]["records"], 0, "{value:#}");
    assert_eq!(value["targets"][0]["rule_records"], 1, "{value:#}");

    let before = snapshot(env.root());
    refused(&env, &["target", "remove", "work"], "target_not_empty");
    refused(
        &env,
        &["uninstall", "--purge", "--apply"],
        "target_purge_blocked",
    );
    assert_eq!(before, snapshot(env.root()));

    // The path can still change; the records keep their recorded settings.
    let moved = env.root().join("moved");
    let output = env
        .cmd()
        .args([
            "--json",
            "target",
            "set-path",
            "work",
            "--relocate",
            "--config-dir",
        ])
        .arg(&moved)
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(report["action"], "set_path");
    assert_eq!(fs::read_to_string(&state).unwrap(), text);
    refused(&env, &["target", "remove", "work"], "target_not_empty");
}

#[test]
fn rule_records_in_a_default_target_should_block_the_purge_of_a_v2_store() {
    let env = TestEnv::new();
    env.init();
    // A fresh Dalo MCP store already uses target-aware v2 persistence.
    let root = env.root().join("work-root");
    fs::create_dir_all(&root).unwrap();
    env.cmd()
        .args([
            "target",
            "add",
            "work",
            "--harness",
            "claude",
            "--config-dir",
        ])
        .arg(&root)
        .assert()
        .success();
    let settings = env.claude_dir().join("settings.json");
    let state = env.default_store().join("state.toml");
    let text =
        rule_state(&settings).replace("target = \"work\"\n", "target = \"default-claude\"\n");
    assert!(text.contains("target = \"default-claude\""));
    fs::write(&state, &text).unwrap();

    let before = snapshot(env.root());
    refused(&env, &["uninstall", "--purge"], "target_purge_blocked");
    refused(
        &env,
        &["uninstall", "--purge", "--apply"],
        "target_purge_blocked",
    );
    assert_eq!(before, snapshot(env.root()));
    assert_eq!(fs::read_to_string(&state).unwrap(), text);

    // Without rule records the purge runs.
    env.cmd()
        .args(["target", "remove", "work"])
        .assert()
        .success();
    fs::write(&state, "schema_version = 2\n").unwrap();
    let (code, value, err) = env.json(&["uninstall", "--purge", "--apply"]);
    assert_eq!(code, 0, "{value:#}\n{err}");
    assert!(!env.default_store().exists());
}

#[test]
fn the_purge_guard_should_run_under_the_store_lock() {
    let env = TestEnv::new();
    env.init();
    let state = env.default_store().join("state.toml");
    let text = rule_state(&env.claude_dir().join("settings.json"))
        .replace("target = \"work\"", "target = \"default-claude\"");
    fs::write(&state, &text).unwrap();
    // Use the OS file-lock boundary, without the private MCP StoreLock API.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(env.default_store().join(".lock"))
        .unwrap();
    lock.lock().unwrap();
    let (code, value, err) = env.json(&["uninstall", "--purge", "--apply"]);
    assert_eq!(code, 3, "{value:#}\n{err}");
    assert_eq!(
        crate::common::error_code(&value),
        "store_locked",
        "{value:#}\n{err}"
    );
    assert_eq!(fs::read_to_string(&state).unwrap(), text);
    drop(lock);
    refused(
        &env,
        &["uninstall", "--purge", "--apply"],
        "target_purge_blocked",
    );
    assert_eq!(fs::read_to_string(&state).unwrap(), text);
}
