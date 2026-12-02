//! CLI coverage ported from the upstream uninstall suite.

use std::fs;

use crate::common::{TestEnv, snapshot, stdio};
use serde_json::{Value, json};

/// An initialized store with the fake `claude` and the fake `codex` on
/// `PATH` and an empty Codex file.
fn setup() -> TestEnv {
    let env = TestEnv::new();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let env = env.with_path(&[claude, codex]);
    env.init();
    fs::write(env.codex_config(), "").unwrap();
    env
}

fn run(env: &TestEnv, vars: &[(&str, &str)], args: &[&str]) -> (i32, Value, String) {
    let mut cmd = env.cmd();
    for (name, value) in vars {
        cmd.env(name, value);
    }
    let output = cmd.arg("--json").args(args).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let value: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("stdout is not JSON ({error}): {stdout}"));
    (
        output.status.code().unwrap(),
        value,
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, stderr) = run(env, &[], args);
    assert_eq!(code, 0, "{args:?}: {value:#}\n{stderr}");
    value
}

fn entry<'a>(value: &'a Value, harness: &str, name: &str) -> &'a Value {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["harness"] == harness)
        .and_then(|item| {
            item["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["name"] == name)
        })
        .unwrap_or_else(|| panic!("no {harness} entry {name}: {value:#}"))
}

fn claude_servers(env: &TestEnv) -> Value {
    let text = fs::read_to_string(env.claude_config()).unwrap_or_else(|_| "{}".to_owned());
    serde_json::from_str::<Value>(&text).unwrap()["mcpServers"].clone()
}

fn state(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("state.toml")).unwrap_or_default()
}

fn config(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("config.toml")).unwrap()
}

/// Snapshots of the harness files and the store.
fn everything(env: &TestEnv) -> Vec<(std::path::PathBuf, Option<Vec<u8>>)> {
    let mut all = snapshot(&env.default_store());
    all.extend(snapshot(env.claude_config().parent().unwrap()));
    all.extend(snapshot(&env.codex_home()));
    all.retain(|(path, _)| {
        // The fake's log records every call, the preview's too.
        !path.ends_with("fake-claude.log")
    });
    all
}

#[test]
fn owned_entries_are_removed_after_a_read_only_preview() {
    let env = setup();
    env.write_local("github", &stdio("github", "npx"));
    env.write_local("tools", &stdio("tools", "x"));
    ok(&env, &["select", "github", "--harness", "codex"]);
    ok(&env, &["select", "tools"]);
    ok(&env, &["sync"]);
    assert!(claude_servers(&env)["tools"].is_object());

    let before = everything(&env);
    let preview = ok(&env, &["uninstall"]);
    assert_eq!(preview["data"]["apply"], false);
    assert_eq!(preview["data"]["dry_run"], true);
    for (harness, name) in [("codex", "github"), ("codex", "tools"), ("claude", "tools")] {
        let item = entry(&preview, harness, name);
        assert_eq!(item["action"], "remove", "{item}");
        assert_eq!(item["outcome"], "planned");
    }
    let dry = ok(&env, &["--dry-run", "uninstall", "--apply"]);
    assert_eq!(dry["data"]["harnesses"], preview["data"]["harnesses"]);
    assert_eq!(dry["data"]["dry_run"], true);
    assert_eq!(everything(&env), before, "the preview wrote something");
    // Uninstall never runs `codex`.
    assert!(!env.codex_home().join("fake-codex.log").exists());

    let applied = ok(&env, &["uninstall", "--apply"]);
    assert_eq!(applied["data"]["dry_run"], false);
    for (harness, name) in [("codex", "github"), ("codex", "tools"), ("claude", "tools")] {
        assert_eq!(entry(&applied, harness, name)["outcome"], "applied");
    }
    let sync = &applied["data"]["sync"];
    assert_eq!(sync["harnesses"].as_array().unwrap().len(), 2, "{sync:#}");
    assert!(
        !fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("github")
    );
    assert_eq!(claude_servers(&env), json!({}));
    assert!(!state(&env).contains("[[records]]"), "{}", state(&env));
    assert!(!config(&env).contains("[[selections]]"), "{}", config(&env));
    // Nothing is left to uninstall.
    let again = ok(&env, &["uninstall", "--apply"]);
    assert!(
        again["data"]["harnesses"][0]["entries"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (code, out, _) = env.text(&["uninstall"]);
    assert_eq!(code, 0);
    assert!(out.contains("(no managed entries)"), "{out}");
    assert!(out.contains("Preview: nothing was written"), "{out}");
}

#[test]
fn adopted_and_taken_over_entries_stay_in_the_harness_unowned() {
    let env = setup();
    fs::write(
        env.claude_config(),
        json!({ "mcpServers": { "notes": { "command": "notes", "args": [], "env": { "NOTES_TOKEN": "lit" } } } })
            .to_string(),
    )
    .unwrap();
    fs::write(
        env.codex_config(),
        "[mcp_servers.time]\ncommand = \"time\"\n",
    )
    .unwrap();
    let vars = [("NOTES_TOKEN", "lit")];
    let (code, preview, _) = run(&env, &vars, &["adopt", "claude:user:notes"]);
    assert_eq!(code, 0, "{preview:#}");
    let hash = preview["data"]["servers"][0]["entries"][0]["display_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let expect = format!("--expect=claude:user:notes={hash}");
    let (code, value, _) = run(
        &env,
        &vars,
        &["adopt", "claude:user:notes", "--apply", &expect],
    );
    assert_eq!(code, 0, "{value:#}");
    env.write_local("time", &stdio("time", "time"));
    ok(&env, &["select", "time", "--harness", "codex"]);
    ok(&env, &["sync", "--take-over", "time"]);
    let adopted = claude_servers(&env)["notes"].clone();
    assert_eq!(adopted["env"]["NOTES_TOKEN"], "${NOTES_TOKEN:-}");

    let value = ok(&env, &["uninstall", "--apply"]);
    let notes = entry(&value, "claude", "notes");
    assert_eq!(notes["action"], "release");
    assert_eq!(notes["outcome"], "applied");
    assert_eq!(notes["adopted_from"], "claude:user");
    assert_eq!(
        notes["replaced_fields"],
        json!([{ "field": "env.NOTES_TOKEN", "var": "NOTES_TOKEN" }])
    );
    assert!(
        notes["notice"]
            .as_str()
            .unwrap()
            .contains("NOTES_TOKEN (env.NOTES_TOKEN)")
    );
    let time = entry(&value, "codex", "time");
    assert_eq!(time["action"], "release");
    // Nothing was written: both entries are still there, unowned.
    assert_eq!(claude_servers(&env)["notes"], adopted);
    assert!(
        fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("[mcp_servers.time]")
    );
    assert!(!state(&env).contains("[[records]]"));
    assert!(!config(&env).contains("[[selections]]"));
    // The definition stays in `local/` (only `--purge` deletes it).
    assert!(
        env.default_store()
            .join("local/servers/notes.toml")
            .exists()
    );
    assert!(!value["data"]["sync"].is_object());
}

#[test]
fn drifted_entries_are_left_with_exit_1_and_keep_their_records() {
    let env = setup();
    env.write_local("wiki", &stdio("wiki", "w"));
    env.write_local("github", &stdio("github", "npx"));
    ok(&env, &["select", "wiki", "--harness", "codex"]);
    ok(&env, &["select", "github", "--harness", "codex"]);
    ok(&env, &["sync"]);
    let text = fs::read_to_string(env.codex_config()).unwrap();
    fs::write(
        env.codex_config(),
        text.replace("command = \"w\"", "command = \"edited\""),
    )
    .unwrap();

    let (code, value, _) = run(&env, &[], &["uninstall", "--apply"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "uninstall-incomplete");
    let wiki = entry(&value, "codex", "wiki");
    assert_eq!(wiki["action"], "drifted");
    assert_eq!(wiki["outcome"], "left");
    assert!(
        wiki["notice"]
            .as_str()
            .unwrap()
            .contains("--take-over wiki")
    );
    assert_eq!(entry(&value, "codex", "github")["outcome"], "applied");
    let codex = fs::read_to_string(env.codex_config()).unwrap();
    assert!(codex.contains("command = \"edited\"") && !codex.contains("[mcp_servers.github]"));
    assert!(state(&env).contains("name = \"wiki\""));
    assert!(!state(&env).contains("name = \"github\""));
    // The drifted entry keeps its selection.
    assert!(config(&env).contains("server = \"wiki\""));
    assert!(!config(&env).contains("server = \"github\""));

    // `--purge` drops its record with the store; the entry is still left.
    let (code, value, _) = run(&env, &[], &["uninstall", "--apply", "--purge"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["data"]["purge"]["deleted"], true);
    assert!(!env.default_store().exists());
    assert!(
        fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("edited")
    );
}
