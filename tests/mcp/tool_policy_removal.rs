//! CLI regressions ported from d-mcp 46505921b084081699eb9aac07eee96a402fab0e.
//! Internal hook tests and obsolete V1 compatibility are outside this CLI suite.

use crate::common::{self, TestEnv, stdio};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
const READ: &str = "mcp__gh__read";

const WRITE: &str = "mcp__gh__write";

const DELETE: &str = "mcp__gh__delete";

const TOOLS: &str = "read = \"allow\"\nwrite = \"ask\"\ndelete = \"deny\"\n";

const INHERITED: &str = "removed permission rules fall back to Claude Code's own prompting";

const SEEDED: &str = r#"{
  "CANARY_KEY": "CANARY_VALUE",
  "permissions": { "allow": ["mcp__gh__read"], "ask": [] }
}
"#;

fn setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    env
}

fn definition(name: &str, tools: &str) -> String {
    format!(
        "{}[tool_policy.tools]\n{tools}",
        stdio(name, "/usr/local/bin/gh-mcp")
    )
}

fn select(env: &TestEnv, name: &str) {
    env.cmd()
        .args(["select", name, "--harness", "claude"])
        .assert()
        .success();
}

fn settings(env: &TestEnv) -> PathBuf {
    env.claude_dir().join("settings.json")
}

fn settings_text(env: &TestEnv) -> String {
    fs::read_to_string(settings(env)).expect("settings.json")
}

fn settings_json(env: &TestEnv) -> Value {
    serde_json::from_str(&settings_text(env)).unwrap()
}

fn state(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("state.toml")).unwrap_or_default()
}

fn rule_records(env: &TestEnv) -> usize {
    state(env).matches("kind = \"permission-rule\"").count()
}

fn servers(env: &TestEnv) -> serde_json::Map<String, Value> {
    fs::read_to_string(env.claude_config())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["mcpServers"].as_object().cloned())
        .unwrap_or_default()
}

/// Runs a command with `--json`; no canary of the settings file reaches
/// the output or the store.
fn run(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let (code, value, stderr) = env.json(args);
    let text = format!("{value}{stderr}{}", state(env));
    assert!(!text.contains("CANARY"), "a canary leaked: {text}");
    (code, value)
}

fn sync_json(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["sync"];
    all.extend_from_slice(args);
    run(env, &all)
}

/// The Claude Code harness of a sync document (`data` of the envelope, or
/// the `sync` document of `uninstall`).
fn claude(value: &Value) -> &Value {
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

fn entry<'a>(value: &'a Value, name: &str) -> &'a Value {
    claude(value)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry `{name}` in {value:#}"))
}

/// `(array, rule, change, outcome)` of every rule of an entry.
fn rules(value: &Value, name: &str) -> Vec<(String, String, String, String)> {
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

fn row(array: &str, rule: &str, change: &str, outcome: &str) -> (String, String, String, String) {
    (
        array.to_owned(),
        rule.to_owned(),
        change.to_owned(),
        outcome.to_owned(),
    )
}

fn notice(value: &Value, name: &str) -> String {
    entry(value, name)["notice"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Writes [`SEEDED`] and syncs: the `allow` is a rule-level collision (left
/// unowned), the `ask` goes into the pre-existing array and the `deny` into
/// an inserted one. Then the owned `deny` is duplicated by hand.
fn seed_and_sync(env: &TestEnv) {
    fs::create_dir_all(env.claude_dir()).unwrap();
    fs::write(settings(env), SEEDED).unwrap();
    let (code, value) = sync_json(env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "add", "collision"),
            row("ask", WRITE, "add", "applied"),
            row("deny", DELETE, "add", "applied"),
        ]
    );
    let mut value = settings_json(env);
    value["permissions"]["deny"]
        .as_array_mut()
        .unwrap()
        .push(json!(DELETE));
    fs::write(settings(env), value.to_string()).unwrap();
    assert_eq!(rule_records(env), 2);
}

/// The report of a path that removes every owned rule: both owned rules
/// removed, the inherited behavior stated.
fn assert_removed_report(value: &Value) {
    assert_eq!(
        rules(value, "gh"),
        [
            row("ask", WRITE, "remove", "applied"),
            row("deny", DELETE, "remove", "applied"),
        ],
        "{value:#}"
    );
    assert!(notice(value, "gh").contains(INHERITED), "{value:#}");
}

/// Only the owned rules are gone: the identical manual `allow` and the
/// hand-made duplicate stay, the pre-existing `ask` array stays although it
/// is empty now, and so do the `permissions` object and the foreign key.
fn assert_only_owned_removed(env: &TestEnv) {
    assert_eq!(
        settings_json(env),
        json!({
            "CANARY_KEY": "CANARY_VALUE",
            "permissions": { "allow": [READ], "ask": [], "deny": [DELETE] }
        })
    );
    assert_eq!(rule_records(env), 0, "{}", state(env));
}

fn opted_in() -> TestEnv {
    let env = setup();
    env.write_local("gh", &definition("gh", TOOLS));
    select(&env, "gh");
    env
}

#[test]
fn a_rule_removed_from_the_definition_keeps_the_manual_rules() {
    let env = opted_in();
    seed_and_sync(&env);
    env.write_local(
        "gh",
        &definition("gh", "read = \"allow\"\nwrite = \"ask\"\n"),
    );
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        rules(&value, "gh"),
        [
            row("allow", READ, "add", "collision"),
            row("ask", WRITE, "keep", "unchanged"),
            row("deny", DELETE, "remove", "applied"),
        ]
    );
    assert!(notice(&value, "gh").contains(INHERITED));
    // The hand-made duplicate stays, so the inserted array is not empty.
    assert_eq!(settings_json(&env)["permissions"]["deny"], json!([DELETE]));
    assert_eq!(settings_json(&env)["permissions"]["allow"], json!([READ]));
    assert_eq!(rule_records(&env), 1);
}

#[test]
fn a_dropped_policy_keeps_the_manual_rules() {
    let env = opted_in();
    seed_and_sync(&env);
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_removed_report(&value);
    assert_only_owned_removed(&env);
    assert!(servers(&env).contains_key("gh"));
}

#[test]
fn unselect_keeps_the_manual_rules() {
    let env = opted_in();
    seed_and_sync(&env);
    env.cmd().args(["unselect", "gh"]).assert().success();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "remove");
    assert_removed_report(&value);
    assert_only_owned_removed(&env);
    assert!(!servers(&env).contains_key("gh"));
}

#[test]
fn source_remove_falls_back_to_a_definition_without_a_policy() {
    let env = setup();
    // The local definition has no policy; the team source wins over it.
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    let team = env.source_dir("team");
    fs::write(team.join("servers/gh.toml"), definition("gh", TOOLS)).unwrap();
    env.cmd()
        .args(["source", "add"])
        .arg(&team)
        .args(["--id", "team", "--priority", "5"])
        .assert()
        .success();
    select(&env, "gh");
    seed_and_sync(&env);
    env.cmd()
        .args(["source", "remove", "team"])
        .assert()
        .success();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "unchanged");
    assert_removed_report(&value);
    assert_only_owned_removed(&env);
    assert!(servers(&env).contains_key("gh"));
}

#[test]
fn revoke_removes_the_entry_and_only_its_owned_rules() {
    let env = TestEnv::new().with_git();
    let claude_bin = env.fake_claude_dir();
    let git_bin = env.git_bin();
    let env = env.with_path(&[git_bin, claude_bin]);
    env.init();
    let remote = env.remote("personal");
    remote.write("servers/gh.toml", definition("gh", TOOLS));
    remote.commit("first");
    let (code, value, err) = env.json(&["source", "add-git", &remote.url(), "--id", "personal"]);
    assert_eq!(code, 0, "{value} {err}");
    select(&env, "gh");
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0, "{value}");
    let hash = value["data"]["servers"][0]["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, value, _) = env.json(&["approve", "gh", "--expect", &hash]);
    assert_eq!(code, 0, "{value}");
    seed_and_sync(&env);
    let (code, value, err) = env.json(&["revoke", "gh"]);
    assert_eq!(code, 0, "{value} {err}");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "remove");
    assert_removed_report(&value);
    assert_only_owned_removed(&env);
    assert!(!servers(&env).contains_key("gh"));
}

/// The uninstall entry of `name` in the Claude Code harness.
fn uninstall_entry<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|harness| harness["harness"] == "claude")
        .flat_map(|harness| harness["entries"].as_array().unwrap())
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no uninstall entry `{name}` in {value:#}"))
}

fn uninstall_notices(value: &Value) -> Vec<String> {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|harness| harness["harness"] == "claude")
        .flat_map(|harness| harness["notices"].as_array().unwrap())
        .map(|notice| notice.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn uninstall_removes_only_owned_rules_and_then_the_purge_runs() {
    let env = opted_in();
    seed_and_sync(&env);
    let before = settings_text(&env);
    // The preview states it and writes nothing.
    let (code, value) = run(&env, &["uninstall"]);
    assert_eq!(code, 0, "{value:#}");
    let gh = uninstall_entry(&value, "gh");
    assert_eq!(gh["action"], "remove");
    assert!(
        gh["notice"].as_str().unwrap().ends_with(&format!(
            "; its owned permission rules are removed ({INHERITED})"
        )),
        "{value:#}"
    );
    assert_eq!(settings_text(&env), before);
    assert_eq!(rule_records(&env), 2);

    let (code, value) = run(&env, &["uninstall", "--apply"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(uninstall_entry(&value, "gh")["outcome"], "applied");
    // The scoped sync removed the entry and its owned rules in the write
    // order, and reports each rule.
    let sync = &value["data"]["sync"];
    assert_eq!(entry(sync, "gh")["operation"], "remove");
    assert_removed_report(sync);
    assert_only_owned_removed(&env);
    assert!(!servers(&env).contains_key("gh"));

    // No rule record is left, so the purge runs.
    let (code, value) = run(&env, &["uninstall", "--purge", "--apply"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(!env.default_store().exists());
    // The manual rules outlive the store.
    assert_eq!(settings_json(&env)["permissions"]["allow"], json!([READ]));
}

#[test]
fn rules_recorded_at_another_settings_path_are_kept_and_said_so() {
    let env = opted_in();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    // The rule records point to another settings file (as after a moved
    // `CLAUDE_CONFIG_DIR`), which holds the owned rules.
    let other = env.root().join("other-claude");
    fs::create_dir_all(&other).unwrap();
    let elsewhere = other.join("settings.json");
    fs::write(&elsewhere, fs::read(settings(&env)).unwrap()).unwrap();
    let state_file = env.default_store().join("state.toml");
    let current = settings(&env).to_string_lossy().into_owned();
    let text = fs::read_to_string(&state_file).unwrap();
    assert!(text.contains(&current), "{text}");
    fs::write(
        &state_file,
        text.replace(&current, &elsewhere.to_string_lossy()),
    )
    .unwrap();
    let records = rule_records(&env);
    let kept = format!(
        "its owned permission rules recorded at {} are kept: they stay frozen at the recorded path and block `uninstall --purge` until `dalo mcp unmanage gh --harness claude` releases them",
        elsewhere.display()
    );
    let (code, value) = run(&env, &["uninstall"]);
    assert_eq!(code, 0, "{value:#}");
    let notice = uninstall_entry(&value, "gh")["notice"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(notice.ends_with(&format!("; {kept}")), "{notice}");
    assert!(!notice.contains("are removed"), "{notice}");

    let before = fs::read_to_string(&elsewhere).unwrap();
    let (code, value) = run(&env, &["uninstall", "--apply"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(!servers(&env).contains_key("gh"));
    // The rules stay where they are, recorded, and block the purge.
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), before);
    assert_eq!(rule_records(&env), records);
    let (code, value) = run(&env, &["uninstall"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        uninstall_notices(&value)
            .iter()
            .any(|notice| notice == &format!("`gh` (no entry record): {kept}")),
        "{value:#}"
    );
    let (code, value) = run(&env, &["uninstall", "--purge"]);
    assert_eq!(code, 3, "{value:#}");
    assert!(
        value.to_string().contains("target-purge-blocked"),
        "{value:#}"
    );
}

#[test]
fn a_refused_settings_file_keeps_the_entry_and_its_records_and_blocks_the_purge() {
    let env = opted_in();
    seed_and_sync(&env);
    fs::write(settings(&env), "[\"CANARY\"]").unwrap();
    let (code, value) = run(&env, &["uninstall", "--apply"]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(uninstall_entry(&value, "gh")["outcome"], "failed");
    let sync = &value["data"]["sync"];
    assert_eq!(entry(sync, "gh")["operation"], "blocked");
    assert_eq!(
        entry(sync, "gh")["error"]["code"],
        "claude-settings-refused"
    );
    assert!(servers(&env).contains_key("gh"));
    assert_eq!(rule_records(&env), 2);
    assert_eq!(settings_text(&env), "[\"CANARY\"]");

    // The remaining rule records block the purge before anything is
    // written.
    let store = common::snapshot(env.root());
    for args in [
        &["uninstall", "--purge"][..],
        &["uninstall", "--purge", "--apply"][..],
    ] {
        let (code, value) = run(&env, args);
        assert_eq!(code, 3, "{value:#}");
        assert_eq!(value["error"]["code"], "target-invalid", "{value:#}");
        assert!(
            value.to_string().contains("target-purge-blocked"),
            "{value:#}"
        );
        assert_eq!(store, common::snapshot(env.root()));
    }
}

#[test]
fn uninstall_removes_the_rules_of_a_released_entry_and_unmanage_names_them_first() {
    let env = setup();
    env.write_local("gh", &definition("gh", TOOLS));
    select(&env, "gh");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let written = settings_text(&env);

    // `unmanage` releases the entry and its rules without writing.
    let (code, value) = run(&env, &["unmanage", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    let file = settings(&env).to_string_lossy().into_owned();
    assert_eq!(
        value["data"]["rules_left_behind"],
        json!([
            { "settings": file, "array": "allow", "rule": READ },
            { "settings": file, "array": "ask", "rule": WRITE },
            { "settings": file, "array": "deny", "rule": DELETE },
        ])
    );
    assert_eq!(settings_text(&env), written);
    assert_eq!(rule_records(&env), 0);

    // Selected again, the entry and the rules are identical manual ones:
    // a take-over owns them without a write.
    select(&env, "gh");
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "gh")["operation"], "identical-collision");
    let (code, value) = sync_json(&env, &["--take-over", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "take-over" && outcome == "recorded"),
        "{value:#}"
    );
    assert_eq!(settings_text(&env), written);
    assert_eq!(rule_records(&env), 3);

    // d-mcp did not write the entry, so uninstall releases it; its owned
    // rules are removed all the same.
    let (code, value) = run(&env, &["uninstall", "--apply"]);
    assert_eq!(code, 0, "{value:#}");
    let gh = uninstall_entry(&value, "gh");
    assert_eq!(gh["action"], "release");
    assert!(
        gh["notice"]
            .as_str()
            .unwrap()
            .contains("; its owned permission rules are removed"),
        "{value:#}"
    );
    let sync = &value["data"]["sync"];
    assert_eq!(entry(sync, "gh")["operation"], "orphaned");
    assert_eq!(
        rules(sync, "gh"),
        [
            row("allow", READ, "remove", "applied"),
            row("ask", WRITE, "remove", "applied"),
            row("deny", DELETE, "remove", "applied"),
        ]
    );
    assert!(servers(&env).contains_key("gh"));
    // `unmanage` dropped the knowledge that d-mcp inserted the arrays, so
    // they count as pre-existing and stay, empty.
    assert_eq!(
        settings_json(&env),
        json!({ "permissions": { "allow": [], "ask": [], "deny": [] } })
    );
    assert_eq!(rule_records(&env), 0);
}

/// `gh` synced to both harnesses.
fn both_harnesses() -> TestEnv {
    let env = setup();
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();
    env.write_local("gh", &definition("gh", TOOLS));
    env.cmd().args(["select", "gh"]).assert().success();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        state(&env).contains("harness = \"codex\""),
        "{}",
        state(&env)
    );
    env
}

#[test]
fn unmanage_for_codex_leaves_the_claude_rules_alone() {
    let env = both_harnesses();
    let written = settings_text(&env);
    let (code, value) = run(&env, &["unmanage", "gh", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["data"]["harnesses"], json!(["codex"]));
    assert_eq!(value["data"]["rules_left_behind"], Value::Null);
    assert_eq!(rule_records(&env), 3);
    assert_eq!(settings_text(&env), written);
    // The Claude Code rules still follow their entry.
    let (code, value) = sync_json(&env, &["--harness", "claude"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        rules(&value, "gh")
            .iter()
            .all(|(_, _, change, outcome)| change == "keep" && outcome == "unchanged")
    );
}

#[test]
fn unmanage_for_claude_names_every_rule_left_behind_and_writes_nothing() {
    let env = both_harnesses();
    let written = settings_text(&env);
    let file = settings(&env).display().to_string();
    // A dry run lists the rules and keeps the records.
    let (code, text, _) = env.text(&["--dry-run", "unmanage", "gh", "--harness", "claude"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(&format!(
            "Would leave behind the permission rule `{DELETE}` (deny) in {file}: dalo mcp no longer owns it"
        )),
        "{text}"
    );
    assert_eq!(rule_records(&env), 3);

    let (code, text, _) = env.text(&["unmanage", "gh", "--harness", "claude"]);
    assert_eq!(code, 0, "{text}");
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("Left behind"))
        .collect();
    assert_eq!(
        lines,
        [READ, WRITE, DELETE]
            .iter()
            .zip(["allow", "ask", "deny"])
            .map(|(rule, array)| format!(
                "Left behind the permission rule `{rule}` ({array}) in {file}: dalo mcp no longer owns it"
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(rule_records(&env), 0);
    assert_eq!(settings_text(&env), written);
    // The Codex record stays.
    assert!(state(&env).contains("harness = \"codex\""));
}

#[test]
fn unmanage_releases_rule_records_without_an_entry_record() {
    let env = opted_in();
    let (code, value) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let written = settings_text(&env);
    // Leave only the rule records: drop the entry record by hand.
    let text = state(&env);
    let start = text.find("[[records]]").unwrap();
    let end = text
        .find("[[records]]\nkind = \"permission-rule\"")
        .unwrap();
    fs::write(
        env.default_store().join("state.toml"),
        format!("{}{}", &text[..start], &text[end..]),
    )
    .unwrap();
    assert!(!state(&env).contains("name = \"gh\""));
    let (code, value) = run(&env, &["unmanage", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["data"]["harnesses"], json!(["claude"]));
    assert_eq!(
        value["data"]["rules_left_behind"].as_array().unwrap().len(),
        3
    );
    assert_eq!(rule_records(&env), 0);
    assert_eq!(settings_text(&env), written);
    // Nothing is managed any more.
    let (code, value) = run(&env, &["unmanage", "gh"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["error"]["code"], "not-managed");
}
