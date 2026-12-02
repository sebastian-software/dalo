//! CLI coverage ported from the upstream target registry suite.

use std::{fs, path::PathBuf};

use crate::common::{TestEnv, snapshot};
use serde_json::Value;

const SERVER: &str =
    "name = \"one\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\nargs = [\"server.js\"]\n";

fn add(env: &TestEnv, id: &str, harness: &str) -> PathBuf {
    let root = env.root().join(id);
    fs::create_dir_all(&root).unwrap();
    // A Codex file establishes presence without putting a real CLI on PATH.
    if harness == "codex" {
        fs::write(root.join("config.toml"), "").unwrap();
    }
    env.cmd()
        .args(["target", "add", id, "--harness", harness, "--config-dir"])
        .arg(&root)
        .assert()
        .success();
    root
}

fn setup() -> TestEnv {
    let env = TestEnv::new();
    env.init();
    env.write_local("one", SERVER);
    env
}

fn json_ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, err) = env.json(args);
    assert_eq!(code, 0, "{value:#}\n{err}");
    value
}

#[test]
fn registry_previews_and_invalid_selectors_are_non_mutating() {
    let env = setup();
    let before = snapshot(env.root());
    env.cmd()
        .args([
            "target",
            "add",
            "work",
            "--harness",
            "codex",
            "--config-dir",
            "new-root",
            "--dry-run",
        ])
        .assert()
        .success();
    assert_eq!(before, snapshot(env.root()));
    for args in [
        vec!["sync", "--target", "unknown"],
        vec![
            "target",
            "add",
            "default-codex",
            "--harness",
            "codex",
            "--config-dir",
            "x",
        ],
    ] {
        env.cmd().args(args).assert().code(3);
        assert_eq!(before, snapshot(env.root()));
    }
    add(&env, "work", "codex");
    let before = snapshot(env.root());
    for args in [
        vec!["select", "one", "--target", "work", "--harness", "claude"],
        vec!["source", "list", "--target", "work"],
        vec!["uninstall", "--target", "work", "--purge", "--apply"],
    ] {
        env.cmd().args(args).assert().code(3);
        assert_eq!(before, snapshot(env.root()));
    }
    json_ok(&env, &["target", "list"]);
    let value = json_ok(&env, &["target", "show", "work"]);
    assert_eq!(value["data"]["targets"][0]["target"], "work");
}
