//! What sync, `sync --dry-run`, the approval preview and adoption report
//! about a neutral `tool_policy` (d-mcp ADR 0009, phase 4 of #28): conflicting
//! manual rules in the user and the trusted project settings, shadowing,
//! widening, the `note` gaps of an excluded client and of a dotted `deny`
//! / `ask`, the refusal of a settings file two Claude Code targets share,
//! the `tool_policy` views, and the dry-run preview of both harnesses.
//!
//! Foreign elements of every settings file are `CANARY` values and must
//! never reach the output or the store.

use super::common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{TestEnv, snapshot, stdio};
use serde_json::{Value, json};

/// `read` allowed, `write` asked, `delete` denied.
const TOOLS: &str = "read = \"allow\"\nwrite = \"ask\"\ndelete = \"deny\"\n";

fn setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    // Codex is present.
    fs::write(env.codex_config(), "").unwrap();
    env
}

fn definition(name: &str, policy: &str) -> String {
    format!("{}{policy}", stdio(name, "/usr/local/bin/gh-mcp"))
}

fn tools(name: &str, tools: &str) -> String {
    definition(name, &format!("[tool_policy.tools]\n{tools}"))
}

fn ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, err) = env.json(args);
    assert_eq!(code, 0, "{args:?}: {value:#}\n{err}");
    value
}

fn settings(env: &TestEnv) -> PathBuf {
    env.claude_dir().join("settings.json")
}

fn write_json(path: &Path, value: &Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

fn state(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("state.toml")).unwrap_or_default()
}

/// `dalo mcp --json sync <args>`, checked for leaked canaries.
fn sync(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["sync"];
    all.extend_from_slice(args);
    let (code, value, stderr) = env.json(&all);
    let text = format!("{value}{stderr}{}", state(env));
    assert!(!text.contains("CANARY"), "a canary leaked: {text}");
    (code, value)
}

fn harness<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == name)
        .unwrap_or_else(|| panic!("no {name} harness in {value:#}"))
}

fn entry<'a>(value: &'a Value, harness_name: &str, name: &str) -> &'a Value {
    harness(value, harness_name)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry `{name}` in {value:#}"))
}

fn notices(value: &Value, harness_name: &str) -> Vec<String> {
    harness(value, harness_name)["notices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|notice| notice.as_str().unwrap().to_owned())
        .collect()
}

fn gap_fields(entry: &Value) -> Vec<(String, String)> {
    entry["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gap| {
            (
                gap["field"].as_str().unwrap().to_owned(),
                gap["severity"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Marks the working directory's project trusted in Claude Code's
/// configuration file, with a canary in a foreign key.
fn trust(env: &TestEnv, trusted: bool) {
    let mut config: Value = fs::read_to_string(env.claude_config())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({}));
    config["projects"] = json!({
        env.work().to_string_lossy(): { "hasTrustDialogAccepted": trusted, "env": { "T": "CANARY_TRUST" } }
    });
    write_json(&env.claude_config(), &config);
}

#[test]
fn conflicts_in_user_and_project_settings_are_reported_and_never_block() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    ok(&env, &["select", "gh", "--harness", "claude"]);
    write_json(
        &settings(&env),
        &json!({
            "env": { "TOKEN": "CANARY_ENV" },
            "permissions": {
                // `delete` is denied by the policy: contradicting.
                "allow": ["mcp__gh__delete", "mcp__gh__*", "mcp__gh__other", "Bash(CANARY_RULE)"],
                "deny": ["mcp__gh", "mcp__gh__pattern*", "mcp__other__CANARY"]
            }
        }),
    );
    let project = env.work().join(".claude");
    write_json(
        &project.join("settings.json"),
        &json!({
            "env": { "X": "CANARY_PROJECT" },
            "permissions": {
                "ask": ["mcp__gh__write", "mcp__gh__CANARY_TOOL"],
                "allow": ["mcp__gh__write", "CANARY_ALLOW"]
            }
        }),
    );
    write_json(
        &project.join("settings.local.json"),
        &json!({ "permissions": { "deny": ["mcp__gh__*"], "ask": [7, {"CANARY": 1}] } }),
    );
    // Untrusted: the project settings are not read.
    trust(&env, false);
    let (code, value) = sync(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    let changes = &entry(&value, "claude", "gh")["permission_rule_changes"];
    assert_eq!(
        changes["conflicts"],
        json!([
            { "kind": "server-wide", "source": "user-settings", "array": "allow", "rule": "mcp__gh__*" },
            { "kind": "contradicting", "source": "user-settings", "array": "allow", "rule": "mcp__gh__delete" },
            { "kind": "server-wide", "source": "user-settings", "array": "deny", "rule": "mcp__gh" }
        ]),
        "{value:#}"
    );
    // `mcp__gh__other` and `mcp__gh__pattern*`; never their text.
    assert_eq!(changes["other_rules"], 2, "{value:#}");

    trust(&env, true);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let gh = entry(&value, "claude", "gh");
    assert_eq!(gh["operation"], "add");
    assert_eq!(gh["outcome"], "applied");
    let changes = &gh["permission_rule_changes"];
    assert_eq!(
        changes["conflicts"],
        json!([
            { "kind": "server-wide", "source": "user-settings", "array": "allow", "rule": "mcp__gh__*" },
            { "kind": "contradicting", "source": "user-settings", "array": "allow", "rule": "mcp__gh__delete" },
            { "kind": "server-wide", "source": "user-settings", "array": "deny", "rule": "mcp__gh" },
            { "kind": "contradicting", "source": "project-settings", "array": "allow", "rule": "mcp__gh__write" },
            { "kind": "same-rule", "source": "project-settings", "array": "ask", "rule": "mcp__gh__write" },
            { "kind": "server-wide", "source": "project-settings", "array": "deny", "rule": "mcp__gh__*" }
        ]),
        "{value:#}"
    );
    // Plus `mcp__gh__CANARY_TOOL` of the project settings.
    assert_eq!(changes["other_rules"], 3, "{value:#}");
    // The rules were still written.
    let written: Value =
        serde_json::from_str(&fs::read_to_string(settings(&env)).unwrap()).unwrap();
    assert!(
        written["permissions"]["deny"]
            .as_array()
            .unwrap()
            .contains(&json!("mcp__gh__delete"))
    );
    assert!(
        notices(&value, "claude")
            .iter()
            .any(|notice| notice.starts_with("managed and enterprise settings and the project settings of other repositories are not inspected"))
    );

    // Text: one line per conflict and the count.
    let (code, text, err) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 0, "{text}{err}");
    assert!(
        !text.contains("CANARY") && !err.contains("CANARY"),
        "{text}{err}"
    );
    assert!(
        text.contains("permission rule conflict (same-rule, project-settings): ask mcp__gh__write"),
        "{text}"
    );
    assert!(
        text.contains("permission rules: 3 other rule(s) for this server not shown"),
        "{text}"
    );

    // A project settings file that cannot be read is named, not inspected.
    fs::write(project.join("settings.json"), "{ CANARY").unwrap();
    let (code, value) = sync(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        notices(&value, "claude")
            .iter()
            .any(|notice| notice.contains("settings.json cannot be read")),
        "{value:#}"
    );
}

#[test]
fn shadowing_is_a_notice_and_the_opted_in_entry_is_still_written() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    ok(&env, &["select", "gh", "--harness", "claude"]);
    write_json(
        &env.claude_config(),
        &json!({ "projects": { "/elsewhere/repo": { "mcpServers": { "gh": { "command": "CANARY" } } } } }),
    );
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        notices(&value, "claude").contains(
            &"`gh` is shadowed by a local-scope entry in the project /elsewhere/repo; the harness uses that entry there"
                .to_owned()
        ),
        "{value:#}"
    );
    let gh = entry(&value, "claude", "gh");
    assert_eq!(gh["outcome"], "applied");
    // Shadowing is not a rule conflict.
    assert_eq!(gh["permission_rule_changes"]["conflicts"], json!([]));
}

#[test]
fn a_client_excluded_by_limit_to_gets_note_gaps_and_its_entry_is_written() {
    let env = setup();
    let policy = |limit: &str| {
        definition(
            "gh",
            &format!("[tool_policy]\nlimit_to = [\"{limit}\"]\n[tool_policy.tools]\n{TOOLS}"),
        )
    };
    env.write_local("gh", &policy("claude"));
    ok(&env, &["select", "gh"]);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let codex = entry(&value, "codex", "gh");
    assert_eq!(codex["outcome"], "applied", "{value:#}");
    assert_eq!(
        gap_fields(codex),
        [
            ("tool_policy.tools.delete".to_owned(), "note".to_owned()),
            ("tool_policy.tools.read".to_owned(), "note".to_owned()),
            ("tool_policy.tools.write".to_owned(), "note".to_owned()),
        ]
    );
    assert!(
        codex["gaps"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("the `deny` rule is not applied in Codex")
    );
    assert_eq!(codex["approval_policy_changes"], Value::Null, "{value:#}");
    assert!(
        !fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("disabled_tools")
    );

    env.write_local("gh", &policy("codex"));
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let claude = entry(&value, "claude", "gh");
    // Only the hash changed; the entry stays written.
    assert_eq!(claude["outcome"], "recorded", "{value:#}");
    assert!(
        fs::read_to_string(env.claude_config())
            .unwrap()
            .contains("gh-mcp")
    );
    assert!(
        gap_fields(claude)
            .iter()
            .all(|(field, severity)| field.starts_with("tool_policy.tools.") && severity == "note"),
        "{value:#}"
    );
    assert_eq!(gap_fields(claude).len(), 3);
    // The Claude Code rules of the earlier policy are removed; none remain.
    let written: Value =
        serde_json::from_str(&fs::read_to_string(settings(&env)).unwrap_or_else(|_| "{}".into()))
            .unwrap();
    assert!(!written.to_string().contains("mcp__gh__"), "{written:#}");
    assert!(
        fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("disabled_tools = [\"delete\"]")
    );
}

#[test]
fn a_dotted_deny_or_ask_is_a_note_gap_in_sync_and_dry_run() {
    let env = setup();
    env.write_local(
        "gh",
        &tools(
            "gh",
            "\"get.user\" = \"deny\"\n\"set.user\" = \"ask\"\nread_x = \"allow\"\n",
        ),
    );
    ok(&env, &["select", "gh", "--harness", "claude"]);
    for args in [&["--dry-run"][..], &[][..]] {
        let (code, value) = sync(&env, args);
        assert_eq!(code, 0, "{value:#}");
        let gh = entry(&value, "claude", "gh");
        assert_eq!(
            gap_fields(gh),
            [
                (
                    "tool_policy.tools.\"get.user\"".to_owned(),
                    "note".to_owned()
                ),
                (
                    "tool_policy.tools.\"set.user\"".to_owned(),
                    "note".to_owned()
                ),
            ],
            "{value:#}"
        );
        assert_eq!(
            gh["gaps"][0]["reason"],
            "Claude Code normalizes the tool name `get.user` to `get_user`: the `deny` rule `mcp__gh__get_user` also matches a tool named `get_user`"
        );
    }
}

/// The policy reaches a harness for the first time through `select`, with
/// the hash unchanged: widening, in the dry run and the sync, once.
#[test]
fn select_adding_a_harness_with_an_unchanged_hash_is_widening() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    ok(&env, &["select", "gh", "--harness", "codex"]);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    // The first application anywhere is not widening.
    assert_eq!(entry(&value, "codex", "gh")["widening"], Value::Null);

    ok(&env, &["select", "gh"]);
    let widening = json!({ "harness": "claude", "target": "default-claude" });
    let (_, preview) = sync(&env, &["--dry-run"]);
    assert_eq!(
        entry(&preview, "claude", "gh")["widening"],
        widening,
        "{preview:#}"
    );
    assert_eq!(entry(&preview, "codex", "gh")["widening"], Value::Null);
    let (code, text, _) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 0);
    assert!(
        text.contains("widening: tool_policy reaches target default-claude (claude) for the first time, without a new approval"),
        "{text}"
    );
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "claude", "gh")["widening"], widening);
    // The pair holds records now.
    let (_, again) = sync(&env, &[]);
    assert_eq!(entry(&again, "claude", "gh")["widening"], Value::Null);
}

/// After a hash change the first application is not widening, even where
/// the policy reaches a harness for the first time.
#[test]
fn the_first_sync_after_a_hash_change_is_not_widening() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    ok(&env, &["select", "gh", "--harness", "codex"]);
    sync(&env, &[]);
    env.write_local("gh", &tools("gh", "read = \"allow\"\nwrite = \"deny\"\n"));
    ok(&env, &["select", "gh"]);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value, "claude", "gh")["widening"], Value::Null);
    assert_eq!(entry(&value, "codex", "gh")["widening"], Value::Null);
    assert_eq!(entry(&value, "codex", "gh")["operation"], "update");
}

fn add_target(env: &TestEnv, id: &str, root: &Path) {
    fs::create_dir_all(root).unwrap();
    env.cmd()
        .args(["target", "add", id, "--harness", "claude", "--config-dir"])
        .arg(root)
        .assert()
        .success();
}

/// A new Claude Code target receives the policy without a hash change:
/// widening on that target.
#[test]
fn a_new_claude_target_is_widening() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    ok(&env, &["select", "gh", "--harness", "claude"]);
    let (_, value) = sync(&env, &[]);
    assert_eq!(entry(&value, "claude", "gh")["widening"], Value::Null);
    let root = env.root().join("work-claude");
    add_target(&env, "work", &root);
    ok(&env, &["select", "gh", "--target", "work"]);
    let (code, value, err) = env.json(&["sync", "--target", "work"]);
    assert_eq!(code, 0, "{value:#}\n{err}");
    let data = &value["data"]["targets"][0]["data"];
    let gh = data["harnesses"][0]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "gh")
        .unwrap();
    assert_eq!(
        gh["widening"],
        json!({ "harness": "claude", "target": "work" }),
        "{value:#}"
    );
    assert!(root.join("settings.json").exists());
}

/// Two Claude Code targets whose user settings files resolve (one hop) to
/// one file: a target that receives rule records is refused before any
/// write; a target without a policy is not affected.
#[test]
fn a_settings_file_shared_by_two_claude_targets_is_refused() {
    let env = setup();
    env.write_local("gh", &tools("gh", TOOLS));
    env.write_local("plain", &stdio("plain", "/usr/local/bin/plain"));
    let root = env.root().join("work-claude");
    add_target(&env, "work", &root);
    // `work`'s settings file links to the default target's.
    write_json(&settings(&env), &json!({ "env": { "T": "CANARY" } }));
    #[cfg(unix)]
    std::os::unix::fs::symlink(settings(&env), root.join("settings.json")).unwrap();
    ok(&env, &["select", "plain", "--target", "work"]);
    ok(&env, &["select", "plain", "--target", "default-claude"]);
    // Not opted in: both targets sync.
    ok(&env, &["sync", "--target", "work"]);
    ok(&env, &["sync", "--target", "default-claude"]);

    ok(&env, &["select", "gh", "--target", "work"]);
    let before = snapshot(env.root());
    let (code, value, err) = env.json(&["sync", "--target", "work"]);
    assert_eq!(code, 3, "{value:#}\n{err}");
    assert_eq!(
        value["data"]["targets"][0]["error"]["code"], "target-invalid",
        "{value:#}"
    );
    assert!(
        value.to_string().contains("target-destination-collision"),
        "{value:#}"
    );
    assert!(!value.to_string().contains("CANARY"));
    // Nothing was written: no entry, no rule, no record.
    let fake_log = env.root().join("fake-claude.log");
    let changed: Vec<_> = snapshot(env.root())
        .into_iter()
        .filter(|item| item.0 != fake_log && !before.contains(item))
        .collect();
    assert!(changed.is_empty(), "{changed:?}");
    // The default target receives no rule records: unaffected.
    ok(&env, &["sync", "--target", "default-claude"]);
}

/// The plan's example: `sync --dry-run` previews the Codex keys
/// (`disabled_tools` included) and the Claude Code rules, and writes
/// nothing.
#[test]
fn a_dry_run_previews_both_harnesses_without_writing() {
    let env = setup();
    env.write_local(
        "github",
        &definition(
            "github",
            "[tool_policy]\nlimit_to = [\"codex\", \"claude\"]\n[tool_policy.tools]\n\
             read_file = \"allow\"\nwrite_file = \"ask\"\ndelete_repo = \"deny\"\n",
        ),
    );
    ok(&env, &["select", "github"]);
    // The example validates.
    let resolved = ok(&env, &["resolve"]);
    assert_eq!(
        resolved["data"]["servers"][0]["status"], "resolved",
        "{resolved:#}"
    );
    let before = snapshot(env.root());
    let (code, value) = sync(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(before, snapshot(env.root()), "the dry run wrote something");
    assert_eq!(value["data"]["dry_run"], true);

    let codex = entry(&value, "codex", "github");
    assert_eq!(
        (&codex["operation"], &codex["outcome"]),
        (&json!("add"), &json!("planned"))
    );
    let policy = &codex["approval_policy_changes"];
    assert_eq!(policy["kind"], "add", "{value:#}");
    assert_eq!(
        policy["after"],
        json!({
            "default_mode": null,
            "tools": [
                { "tool": "read_file", "mode": "approve" },
                { "tool": "write_file", "mode": "prompt" }
            ],
            "hidden": [],
            "disabled_tools": ["delete_repo"]
        }),
        "{value:#}"
    );
    assert_eq!(
        policy["deny_changes"],
        json!([{ "tool": "delete_repo", "before": false, "after": true }])
    );
    assert_eq!(codex["permission_rule_changes"], Value::Null);
    assert_eq!(codex["widening"], Value::Null);

    let claude = entry(&value, "claude", "github");
    assert_eq!(
        (&claude["operation"], &claude["outcome"]),
        (&json!("add"), &json!("planned"))
    );
    assert_eq!(
        claude["permission_rule_changes"],
        json!({
            "settings": settings(&env).to_string_lossy(),
            "rules": [
                { "array": "allow", "rule": "mcp__github__read_file", "change": "add",
                  "phase": "loosening", "outcome": "planned" },
                { "array": "ask", "rule": "mcp__github__write_file", "change": "add",
                  "phase": "tightening", "outcome": "planned" },
                { "array": "deny", "rule": "mcp__github__delete_repo", "change": "add",
                  "phase": "tightening", "outcome": "planned" }
            ],
            "conflicts": [],
            "other_rules": 0,
            "refused": null
        }),
        "{value:#}"
    );
    assert_eq!(claude["widening"], Value::Null);
    assert_eq!(claude["approval_policy_changes"], Value::Null);
    let restart = "restart running Claude Code sessions: a running session may not enforce tightened permission rules and can drop them when it rewrites settings.json";
    assert!(notices(&value, "claude").contains(&restart.to_owned()));

    // Text: the Codex keys and the Claude Code rules.
    let (code, text, _) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 0, "{text}");
    for line in [
        "approval policy (add): disabled_tools: delete_repo: absent -> listed",
        "approval policy (add): tools.read_file.approval_mode: inherited -> approve",
        "permission rule: add deny mcp__github__delete_repo (planned)",
        "permission rule: add allow mcp__github__read_file (planned)",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert_eq!(
        before,
        snapshot(env.root()),
        "the text dry run wrote something"
    );
}

/// `adopt` never turns native Claude Code rules or a Codex approval policy
/// into `tool_policy`.
#[test]
fn adopt_never_imports_native_rules_or_a_codex_policy_into_tool_policy() {
    let env = setup();
    write_json(
        &env.claude_config(),
        &json!({ "mcpServers": { "gh": { "command": "/usr/local/bin/gh-mcp" } } }),
    );
    write_json(
        &settings(&env),
        &json!({ "permissions": { "allow": ["mcp__gh__read"], "deny": ["mcp__gh__delete"], "ask": ["mcp__gh__*"] } }),
    );
    fs::write(
        env.codex_config(),
        "[mcp_servers.gh]\ncommand = \"/usr/local/bin/gh-mcp\"\n\
         [mcp_servers.gh.tools.read]\napproval_mode = \"approve\"\n",
    )
    .unwrap();
    let (code, preview, err) = env.json(&["adopt", "claude:user:gh", "codex:user:gh"]);
    assert_eq!(code, 0, "{preview:#}\n{err}");
    assert!(
        !preview.to_string().contains("\"tool_policy\""),
        "{preview:#}"
    );
    let expects: Vec<String> = preview["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|server| server["entries"].as_array().unwrap())
        .flat_map(|entry| {
            [
                "--expect".to_owned(),
                format!(
                    "{}={}",
                    entry["entry"].as_str().unwrap(),
                    entry["display_hash"].as_str().unwrap()
                ),
            ]
        })
        .collect();
    let mut args = vec!["adopt", "claude:user:gh", "codex:user:gh", "--apply"];
    args.extend(expects.iter().map(String::as_str));
    let (code, applied, err) = env.json(&args);
    assert_eq!(code, 0, "{applied:#}\n{err}");
    let written = fs::read_to_string(env.default_store().join("local/servers/gh.toml")).unwrap();
    assert!(!written.contains("tool_policy"), "{written}");
    // The native Codex policy stays a native override.
    assert!(written.contains("approval_mode"), "{written}");
    // No rule records: the manual rules stay unmanaged.
    assert!(!state(&env).contains("permission-rule"), "{}", state(&env));
}

/// The approval preview of a Git-source definition shows its `tool_policy`
/// with the rendering per client, the dotted `deny` note and the
/// conflicting manual rules; a definition without `tool_policy` shows none
/// of it.
#[test]
fn the_approval_preview_shows_the_policy_its_notes_and_conflicts() {
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("team");
    remote.write(
        "servers/gh.toml",
        tools("gh", "\"get.user\" = \"deny\"\nread = \"allow\"\n"),
    );
    remote.write("servers/plain.toml", stdio("plain", "/usr/local/bin/plain"));
    remote.commit("first");
    ok(&env, &["source", "add-git", &remote.url(), "--id", "team"]);
    write_json(
        &settings(&env),
        &json!({
            "env": { "T": "CANARY" },
            "permissions": { "deny": ["mcp__gh__read", "mcp__gh__CANARY"], "allow": ["mcp__gh"] }
        }),
    );
    let (code, value, err) = env.json(&["approve", "gh", "--dry-run"]);
    assert_eq!(code, 0, "{value:#}\n{err}");
    assert!(!value.to_string().contains("CANARY"), "{value:#}");
    let view = &value["data"]["view"]["tool_policy"];
    assert_eq!(
        view["claude"],
        json!({ "allow": ["mcp__gh__read"], "ask": [], "deny": ["mcp__gh__get_user"] }),
        "{value:#}"
    );
    assert_eq!(
        view["codex"],
        json!({ "tools": [{ "tool": "read", "approval_mode": "approve" }], "disabled_tools": ["get.user"] })
    );
    assert_eq!(view["notes"][0]["harness"], "claude");
    assert_eq!(view["notes"][0]["field"], "tool_policy.tools.\"get.user\"");
    assert_eq!(
        value["data"]["permission_rule_conflicts"],
        json!({
            "settings": settings(&env).to_string_lossy(),
            "conflicts": [
                { "kind": "server-wide", "source": "user-settings", "array": "allow", "rule": "mcp__gh" },
                { "kind": "contradicting", "source": "user-settings", "array": "deny", "rule": "mcp__gh__read" }
            ],
            "other_rules": 1,
            "refused": null
        }),
        "{value:#}"
    );
    let (code, text, err) = env.text(&["approve", "gh", "--dry-run"]);
    assert_eq!(code, 0, "{text}{err}");
    assert!(!text.contains("CANARY"), "{text}");
    for line in [
        "tool_policy=get.user:deny,read:allow",
        "claude=allow:mcp__gh__read,deny:mcp__gh__get_user",
        "note (claude): tool_policy.tools.\"get.user\": Claude Code normalizes the tool name `get.user` to `get_user`",
        "permission rule conflict (contradicting, user-settings): deny mcp__gh__read",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }

    let (code, value, err) = env.json(&["approve", "plain", "--dry-run"]);
    assert_eq!(code, 0, "{value:#}\n{err}");
    assert!(
        value["data"]["view"].get("tool_policy").is_none(),
        "{value:#}"
    );
    assert!(value["data"].get("permission_rule_conflicts").is_none());
}
