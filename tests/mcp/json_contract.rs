//! Checks real CLI JSON against the MCP contract fixture.
//!
//! Objects must have exactly the expected keys. Each array item is compared
//! against the first fixture item. A null on either side matches any type,
//! and an empty expected object is a placeholder.

use super::common;

use std::collections::BTreeSet;
use std::fs;
use std::sync::LazyLock;

use common::{TestEnv, stdio};
use serde_json::{Value, json};

static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("fixtures/json-contract.json"))
        .expect("valid MCP JSON contract fixture")
});

fn example(name: &str) -> &Value {
    CONTRACT["examples"]
        .get(name)
        .unwrap_or_else(|| panic!("missing contract example for `{name}`"))
}

fn allowed(name: &str) -> Vec<&'static str> {
    CONTRACT["allowed_values"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing contract values for `{name}`"))
        .iter()
        .map(|value| value.as_str().expect("contract value is a string"))
        .collect()
}

fn check_error_exit(error: &str, exit: i32) {
    assert_eq!(CONTRACT["error_exits"][error], exit, "exit for `{error}`");
}

fn assert_shape(documented: &Value, actual: &Value, path: &str) {
    match (documented, actual) {
        (Value::Null, _) | (_, Value::Null) => {}
        // An empty documented object (the envelope's `data`) is a placeholder.
        (Value::Object(doc), Value::Object(_)) if doc.is_empty() => {}
        (Value::Object(doc), Value::Object(act)) => {
            let doc_keys: BTreeSet<&String> = doc.keys().collect();
            let act_keys: BTreeSet<&String> = act.keys().collect();
            assert_eq!(doc_keys, act_keys, "keys differ at `{path}`");
            for (key, value) in doc {
                assert_shape(value, &act[key], &format!("{path}.{key}"));
            }
        }
        (Value::Array(doc), Value::Array(act)) => {
            if let Some(first) = doc.first() {
                for (index, item) in act.iter().enumerate() {
                    assert_shape(first, item, &format!("{path}[{index}]"));
                }
            }
        }
        (Value::String(_), Value::String(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Number(_), Value::Number(_)) => {}
        _ => panic!("type differs at `{path}`: documented {documented}, actual {actual}"),
    }
}

/// Checks the envelope and the `data` shape of a successful run.
fn check_success(value: &Value, name: &str) {
    assert_shape(example("envelope"), value, "envelope");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], true);
    assert_eq!(value["error"], Value::Null);
    assert_shape(example(name), &value["data"], name);
    if let Some(problems) = value["problems"].as_array() {
        let problem = example("problem");
        for item in problems {
            assert_shape(problem, item, "problem");
            let object = item.as_object().unwrap();
            assert_eq!(object.len(), problem.as_object().unwrap().len());
        }
    }
}

#[test]
fn every_command_matches_the_contract() {
    let env = TestEnv::new();
    let (code, value, _) = env.json(&["--dry-run", "init"]);
    assert_eq!(code, 0);
    check_success(&value, "init");
    let (code, value, _) = env.json(&["init"]);
    assert_eq!(code, 0);
    check_success(&value, "init");

    let team = env.source_dir("team");
    fs::write(
        team.join("servers/github.toml"),
        include_str!("fixtures/definitions/valid/github.toml"),
    )
    .unwrap();
    fs::write(team.join("servers/broken.toml"), "name = ").unwrap();
    env.write_local("github", &stdio("github", "npx"));
    env.write_local(
        "linear",
        include_str!("fixtures/definitions/valid/linear.toml"),
    );
    fs::write(env.default_store().join("local/servers/notes.txt"), "x").unwrap();

    let (code, value, _) = env.json(&[
        "source",
        "add",
        team.to_str().unwrap(),
        "--id",
        "team",
        "--priority",
        "10",
    ]);
    assert_eq!(code, 0);
    check_success(&value, "source add");
    assert_shape(example("source"), &value["data"]["source"], "source");

    let (code, value, _) = env.json(&["source", "list"]);
    assert_eq!(code, 0);
    check_success(&value, "source list");

    for args in [
        vec!["select", "github"],
        vec!["select", "linear", "--harness", "claude"],
        vec!["select", "broken"],
        vec!["select", "ghost"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0);
        check_success(&value, "select");
    }

    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    let problem_codes: BTreeSet<&str> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["code"].as_str().unwrap())
        .collect();
    let documented_codes: BTreeSet<&str> = [
        "invalid-definition",
        "invalid-winner",
        "not-offered",
        "source-unavailable",
        "shadowed",
        "notice",
    ]
    .into();
    assert!(problem_codes.is_subset(&documented_codes));
    let problem_contract = allowed("resolve.problem_code");
    for code in documented_codes {
        assert!(problem_contract.contains(&code));
    }
    let linear = value["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "linear")
        .unwrap();
    assert_eq!(linear["auth"], "oauth");
    assert_eq!(
        linear["forwarded_env"],
        serde_json::json!(["LINEAR_CLIENT_SECRET"])
    );
    // The limited view never shows literals, args or override contents.
    let text = value.to_string();
    for hidden in [
        "info",
        "server-github",
        "/srv/github",
        "dalo-mcp-linear",
        "read\"",
    ] {
        assert!(!text.contains(hidden), "resolve output shows `{hidden}`");
    }

    let (code, value, _) = env.json(&["unselect", "ghost"]);
    assert_eq!(code, 0);
    check_success(&value, "unselect");

    let (code, value, _) = env.json(&["source", "remove", "team"]);
    assert_eq!(code, 0);
    check_success(&value, "source remove");
}

#[test]
fn failures_use_the_error_envelope() {
    let env = TestEnv::new();
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 1);
    assert_shape(example("envelope"), &value, "envelope");
    assert_eq!(value["ok"], false);
    assert_eq!(value["data"], Value::Null);
    assert_eq!(value["problems"], serde_json::json!([]));
    let error = value["error"].as_object().unwrap();
    assert_eq!(
        error.keys().collect::<Vec<_>>(),
        ["code", "hint"],
        "error object keys"
    );
    assert_eq!(value["error"]["code"], "store-not-initialized");
    check_error_exit("store-not-initialized", code);
}

#[test]
fn dry_run_documents_match_the_contract() {
    let env = TestEnv::new();
    let team = env.source_dir("team");
    env.write_local("github", &stdio("github", "npx"));
    let (code, value, _) = env.json(&["--dry-run", "init"]);
    assert_eq!(code, 0);
    check_success(&value, "init");
    env.init();
    let team_arg = team.to_str().unwrap();
    let steps: Vec<(Vec<&str>, &str)> = vec![
        (
            vec!["source", "add", team_arg, "--id", "team", "--priority", "4"],
            "source add",
        ),
        (vec!["select", "github"], "select"),
    ];
    for (args, name) in &steps {
        let mut dry = vec!["--dry-run"];
        dry.extend(args.iter().copied());
        let (code, value, _) = env.json(&dry);
        assert_eq!(code, 0, "{dry:?}");
        assert_eq!(value["data"]["dry_run"], true);
        check_success(&value, name);
        let (code, value, _) = env.json(args);
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(value["data"]["dry_run"], false);
        check_success(&value, name);
    }
    for (args, name) in [
        (vec!["--dry-run", "unselect", "github"], "unselect"),
        (
            vec!["--dry-run", "source", "remove", "team"],
            "source remove",
        ),
        (vec!["--dry-run", "resolve"], "resolve"),
        (vec!["--dry-run", "source", "list"], "source list"),
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}");
        check_success(&value, name);
    }
}

#[test]
fn source_unavailable_problem_and_hold_match_the_contract() {
    let env = TestEnv::new();
    env.init();
    let team = env.source_dir("team");
    env.json(&[
        "source",
        "add",
        team.to_str().unwrap(),
        "--id",
        "team",
        "--priority",
        "2",
    ]);
    env.json(&["select", "github"]);
    fs::remove_dir_all(team.join("servers")).unwrap();
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    let codes: Vec<&str> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"source-unavailable"), "{codes:?}");
    let (code, value, _) = env.json(&["source", "list"]);
    assert_eq!(code, 0);
    check_success(&value, "source list");
}

#[test]
fn every_exit_class_uses_the_documented_error_envelope() {
    let env = TestEnv::new();
    env.init();
    let config = env.default_store().join("config.toml");
    fs::write(&config, "schema_version = 9\n").unwrap();
    let mut seen = Vec::new();
    let (code, value, _) = env.json(&["resolve"]);
    seen.push((code, value));
    fs::write(&config, "[[").unwrap();
    let (code, value, _) = env.json(&["select", "x"]);
    seen.push((code, value));
    let output = env
        .cmd()
        .env_remove("HOME")
        .args(["--json", "resolve"])
        .output()
        .unwrap();
    seen.push((
        output.status.code().unwrap(),
        serde_json::from_slice(&output.stdout).unwrap(),
    ));
    let (code, value, _) = env.json(&["unselect", "x"]);
    seen.push((code, value));
    let expected = [
        (3, "schema-unsupported"),
        (3, "target-invalid"),
        (4, "home-unset"),
        (3, "target-invalid"),
    ];
    for ((code, value), (exit, error)) in seen.iter().zip(expected) {
        assert_eq!(*code, exit);
        assert_shape(example("envelope"), value, "envelope");
        assert_eq!(value["ok"], false);
        assert_eq!(value["data"], Value::Null);
        assert_eq!(value["error"]["code"], error);
        check_error_exit(error, exit);
    }
}

/// Checks the envelope of a `sync` run that exits non-zero: `data` is still
/// the documented document, with `ok: false` and the aggregate error.
fn check_sync_failure(value: &Value, exit: i32, code: i32, error: &str) {
    assert_eq!(code, exit);
    assert_shape(example("envelope"), value, "envelope");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], error);
    assert_shape(example("sync"), &value["data"], "sync");
    check_error_exit(error, exit);
}

/// Without `tool_policy`, every sync entry carries `permission_rule_changes`
/// and `widening`, both `null` (ADR 0009: the only change to the output).
fn assert_rule_fields_null(value: &Value) {
    let mut seen = 0;
    for harness in value["data"]["harnesses"].as_array().unwrap() {
        for entry in harness["entries"].as_array().unwrap() {
            let entry = entry.as_object().unwrap();
            for key in ["permission_rule_changes", "widening"] {
                assert_eq!(entry.get(key), Some(&Value::Null), "{key}: {value:#}");
            }
            seen += 1;
        }
    }
    assert!(seen > 0, "{value:#}");
}

#[test]
fn sync_and_unmanage_documents_match_the_contract() {
    let env = TestEnv::new().without_codex();
    env.init();
    // Codex not present. `github` carries a Codex approval policy, so the
    // Codex entries report `approval_policy_changes`.
    let github = format!(
        "{}[harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n\n\
         [harness.codex.tools.web_fetch]\napproval_mode = \"approve\"\n",
        stdio("github", "npx")
    );
    env.write_local("github", &github);
    env.json(&["select", "github"]);
    let (code, value, _) = env.json(&["sync"]);
    assert_eq!(code, 0);
    check_success(&value, "sync");
    assert_eq!(value["data"]["harnesses"][0]["status"], "not-present");

    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();
    env.write_local(
        "linear",
        include_str!("fixtures/definitions/valid/linear.toml"),
    );
    env.json(&["select", "linear", "--harness", "codex"]);
    for (args, kind) in [
        (vec!["--dry-run", "sync"], json!("add")),
        (vec!["sync"], json!("add")),
        (vec!["sync"], Value::Null),
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}");
        check_success(&value, "sync");
        let entries = &value["data"]["harnesses"][0]["entries"];
        assert_eq!(entries[0]["approval_policy_changes"]["kind"], kind);
        let gaps = &entries[1]["gaps"];
        assert_eq!(gaps[0]["field"], "auth.client_secret_env");
        assert_rule_fields_null(&value);
    }

    // Exit 1: drift, with data.
    let text = fs::read_to_string(env.codex_config()).unwrap();
    fs::write(
        env.codex_config(),
        text.replace("command = \"npx\"", "command = \"npx\"\nargs = [\"x\"]"),
    )
    .unwrap();
    let (code, value, _) = env.json(&["sync"]);
    check_sync_failure(&value, 1, code, "sync-blocked");
    assert_eq!(
        value["data"]["harnesses"][0]["entries"][0]["operation"],
        "drift"
    );
    // The drift is not policy-only: the generic notice, and no policy change
    // (the policies are equal).
    assert_eq!(
        value["data"]["harnesses"][0]["entries"][0]["approval_policy_changes"],
        Value::Null
    );

    // Exit 3: an invalid harness file, with data.
    fs::write(env.codex_config(), "[[").unwrap();
    let (code, value, _) = env.json(&["sync"]);
    check_sync_failure(&value, 3, code, "harness-config-invalid");
    assert_eq!(value["data"]["harnesses"][0]["status"], "failed");
    assert_eq!(
        value["data"]["harnesses"][0]["error"]["code"],
        "harness-config-invalid"
    );
    fs::write(env.codex_config(), text).unwrap();

    for args in [
        vec!["--dry-run", "unmanage", "github"],
        vec!["unmanage", "github"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}");
        check_success(&value, "unmanage");
    }
    let (code, value, _) = env.json(&["unmanage", "linear"]);
    assert_eq!(code, 0);
    check_success(&value, "unmanage");
    assert_eq!(value["data"]["selection"], Value::Null);
    assert_eq!(value["data"]["selection_removed"], true);

    // Global errors carry no data.
    let (code, value, _) = env.json(&["sync", "--take-over", "nobody"]);
    assert_eq!(code, 1);
    assert_eq!(value["data"], Value::Null);
    assert_eq!(value["error"]["code"], "unknown-take-over");
    let (code, value, _) = env.json(&["unmanage", "github"]);
    assert_eq!(code, 1);
    assert_eq!(value["data"], Value::Null);
    assert_eq!(value["error"]["code"], "not-managed");
}

#[test]
fn claude_sync_and_unmanage_documents_match_the_contract() {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    env.write_local("github", &stdio("github", "/usr/bin/github"));
    env.write_local(
        "linear",
        include_str!("fixtures/definitions/valid/linear.toml"),
    );
    env.json(&["select", "github", "--harness", "claude"]);
    env.json(&["select", "linear", "--harness", "claude"]);
    for args in [
        vec!["--dry-run", "sync", "--harness", "claude"],
        vec!["sync", "--harness", "claude"],
        vec!["sync", "--harness", "claude"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}: {value:#}");
        check_success(&value, "sync");
        let harnesses = value["data"]["harnesses"].as_array().unwrap();
        assert_eq!(harnesses.len(), 1);
        assert_eq!(harnesses[0]["harness"], "claude");
        assert_rule_fields_null(&value);
    }

    // Exit 1: a failed CLI call, with the per-entry error.
    env.write_local("github", &stdio("github", "/usr/bin/github-v2"));
    env.claude_mode(&["fail add-json github"]);
    let (code, value, _) = env.json(&["sync", "--harness", "claude"]);
    check_sync_failure(&value, 1, code, "harness-cli-failed");
    let entry = &value["data"]["harnesses"][0]["entries"][0];
    assert_eq!(entry["outcome"], "lost");
    assert_eq!(entry["error"]["code"], "harness-cli-failed");
    assert!(entry["error"]["hint"].is_string());

    // Exit 3: the entry does not read back as written.
    env.claude_mode(&["alter add-json github"]);
    let (code, value, _) = env.json(&["sync", "--harness", "claude"]);
    check_sync_failure(&value, 3, code, "harness-verify-failed");
    env.claude_mode(&[]);

    // Exit 4: the CLI is missing while there are operations.
    let without = env.root().join("empty-bin");
    let output = env
        .cmd()
        .env("PATH", &without)
        .args([
            "--json",
            "unmanage",
            "github",
            "--harness",
            "claude",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    env.write_local("tools", &stdio("tools", "/usr/bin/tools"));
    env.json(&["select", "tools", "--harness", "claude"]);
    let output = env
        .cmd()
        .env("PATH", &without)
        .args(["--json", "sync", "--harness", "claude"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    check_sync_failure(
        &value,
        4,
        output.status.code().unwrap(),
        "harness-cli-not-found",
    );

    for args in [
        vec!["--dry-run", "unmanage", "linear", "--harness", "claude"],
        vec!["unmanage", "linear", "--harness", "claude"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}");
        check_success(&value, "unmanage");
        assert_eq!(value["data"]["harnesses"], serde_json::json!(["claude"]));
    }
}

/// A Claude Code sync with a `tool_policy`: `permission_rule_changes` has
/// the documented shape and values, and a refused settings file is carried
/// by the entry (`claude-settings-refused`, operation and outcome
/// `blocked`, exit 3).
#[test]
fn claude_tool_policy_sync_matches_the_contract() {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    env.write_local(
        "gh",
        &format!(
            "{}[tool_policy.tools]\nread = \"allow\"\nwrite = \"ask\"\ndelete = \"deny\"\n",
            stdio("gh", "/usr/bin/gh")
        ),
    );
    env.write_local("plain", &stdio("plain", "/usr/bin/plain"));
    env.json(&["select", "gh", "--harness", "claude"]);
    env.json(&["select", "plain", "--harness", "claude"]);
    let rules = "permission_rule_changes";
    let changes_of = |value: &Value, name: &str| {
        value["data"]["harnesses"][0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    for args in [
        vec!["--dry-run", "sync", "--harness", "claude"],
        vec!["sync", "--harness", "claude"],
        vec!["sync", "--harness", "claude"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{args:?}: {value:#}");
        check_success(&value, "sync");
        let entry = changes_of(&value, "gh");
        let changes = &entry["permission_rule_changes"];
        assert_shape(example(rules), changes, "permission_rule_changes");
        for rule in changes["rules"].as_array().unwrap() {
            assert_in(
                &allowed("permission_rules.rule_change"),
                &rule["change"],
                "change",
            );
            assert_in_or_null(
                &allowed("permission_rules.rule_phase"),
                &rule["phase"],
                "phase",
            );
            assert_in(
                &allowed("permission_rules.rule_outcome"),
                &rule["outcome"],
                "outcome",
            );
        }
        assert_eq!(entry["widening"], Value::Null);
        assert_eq!(
            changes_of(&value, "plain")["permission_rule_changes"],
            Value::Null
        );
    }

    // Exit 3: the settings file is refused; the carrier is the entry.
    fs::write(env.claude_dir().join("settings.json"), "{ not json").unwrap();
    env.write_local(
        "gh",
        &format!(
            "{}[tool_policy.tools]\nread = \"deny\"\n",
            stdio("gh", "/usr/bin/gh")
        ),
    );
    let (code, value, _) = env.json(&["sync", "--harness", "claude"]);
    check_sync_failure(&value, 3, code, "claude-settings-refused");
    let entry = changes_of(&value, "gh");
    assert_eq!(entry["operation"], "blocked");
    assert_eq!(entry["outcome"], "blocked");
    assert_eq!(entry["error"]["code"], "claude-settings-refused");
    let hint = entry["error"]["hint"].as_str().unwrap();
    assert!(
        hint.contains("settings.json") && hint.contains("invalid-json"),
        "{hint}"
    );
    let changes = &entry["permission_rule_changes"];
    assert_shape(example(rules), changes, "permission_rule_changes");
    assert_eq!(changes["refused"], "invalid-json");
    for rule in changes["rules"].as_array().unwrap() {
        assert_eq!(rule["outcome"], "blocked");
    }
    // The entry without a policy proceeds.
    assert_eq!(changes_of(&value, "plain")["outcome"], "unchanged");

    // `unmanage` names the rules it leaves behind, without reading or
    // writing the (still refused) settings file.
    let (code, value, _) = env.json(&["unmanage", "gh"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "unmanage");
    let left = value["data"]["rules_left_behind"].as_array().unwrap();
    assert_eq!(left.len(), 3, "{value:#}");
    let arrays = allowed("permission_rules.rule_array");
    for item in left {
        assert_in(&arrays, &item["array"], "rules_left_behind[].array");
    }
    for (item, (array, rule)) in left.iter().zip([
        ("allow", "mcp__gh__read"),
        ("ask", "mcp__gh__write"),
        ("deny", "mcp__gh__delete"),
    ]) {
        assert_eq!(item["array"], array);
        assert_eq!(item["rule"], rule);
        assert!(
            item["settings"]
                .as_str()
                .unwrap()
                .ends_with("settings.json")
        );
    }
    let (code, value, _) = env.json(&["unmanage", "plain"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["data"]["rules_left_behind"], Value::Null);
}

/// The tool-policy fields of the approval flow: `tool_policy_changes` of
/// `source refresh`, and `dropped_hashes` (with `lost-deny`), `new_allows`
/// and `permission_rule_conflicts` of `approve`, against the documented
/// shapes and value lists.
#[test]
fn tool_policy_approval_documents_match_the_contract() {
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("personal");
    let web = |policy: &str| {
        format!(
            "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"web-mcp@1.0.0\"]\n{policy}"
        )
    };
    remote.write(
        "servers/web.toml",
        web("[tool_policy.tools]\nread = \"ask\"\n"),
    );
    remote.commit("first");
    let url = remote.url();
    let (code, value, _) = env.json(&["source", "add-git", url.as_str(), "--id", "personal"]);
    assert_eq!(code, 0, "{value}");
    env.json(&["select", "web"]);
    let approve = |env: &TestEnv| {
        let (code, preview, _) = env.json(&["--dry-run", "approve", "web"]);
        assert_eq!(code, 0, "{preview}");
        let hash = preview["data"]["definition_hash"]
            .as_str()
            .unwrap()
            .to_owned();
        let (code, value, _) = env.json(&["approve", "web", "--expect", &hash]);
        assert_eq!(code, 0, "{value}");
        (hash, value)
    };
    let (first, value) = approve(&env);
    assert_eq!(value["data"]["new_allows"], json!([]));

    // `read` becomes `allow`, `wipe` is denied, and the policy is limited to
    // Claude Code, where a manual `deny` contradicts the `allow`.
    remote.write(
        "servers/web.toml",
        web("[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nread = \"allow\"\nwipe = \"deny\"\n"),
    );
    remote.commit("second");
    fs::create_dir_all(env.claude_dir()).unwrap();
    fs::write(
        env.claude_dir().join("settings.json"),
        json!({ "permissions": { "deny": ["mcp__web__read"] } }).to_string(),
    )
    .unwrap();
    // The approval view shows `tool_policy` (see "Approval view"); the
    // documented examples are without it.
    let without_view_policy = |value: &Value, view: &str| {
        let mut value = value.clone();
        let pointer = format!("/data/{view}");
        let removed = value
            .pointer_mut(&pointer)
            .and_then(Value::as_object_mut)
            .and_then(|view| view.remove("tool_policy"));
        assert!(removed.is_some_and(|policy| policy.is_object()), "{value}");
        value
    };
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    check_success(
        &without_view_policy(&value, "changes/0/view"),
        "source refresh",
    );
    let refresh = "source refresh";
    let changes = &value["data"]["changes"][0]["tool_policy_changes"];
    assert_shape(
        &example(refresh)["changes"][0]["tool_policy_changes"],
        changes,
        "tool_policy_changes",
    );
    let permissions = allowed("source refresh.tool_permission");
    for tool in changes["tools"].as_array().unwrap() {
        assert_in_or_null(&permissions, &tool["before"], "before");
        assert_in_or_null(&permissions, &tool["after"], "after");
    }
    assert_eq!(
        changes["limit_to"],
        json!({ "before": null, "after": ["claude"] })
    );

    let (_, value) = approve(&env);
    let mut data = value["data"].clone();
    // The keys a `tool_policy` adds to the documented `approve` document.
    let new_allows = data.as_object_mut().unwrap().remove("new_allows").unwrap();
    assert_eq!(new_allows, json!(["read"]));
    let conflicts = data
        .as_object_mut()
        .unwrap()
        .remove("permission_rule_conflicts")
        .unwrap();
    let mut documented_conflicts = example("permission_rule_changes").clone();
    documented_conflicts
        .as_object_mut()
        .unwrap()
        .remove("rules");
    assert_shape(
        &documented_conflicts,
        &conflicts,
        "permission_rule_conflicts",
    );
    assert_eq!(
        conflicts["conflicts"],
        json!([{ "kind": "contradicting", "source": "user-settings", "array": "deny", "rule": "mcp__web__read" }])
    );
    let mut stripped = value.clone();
    stripped["data"] = data;
    check_success(&without_view_policy(&stripped, "view"), "approve");
    // The earlier hash lacks the new `deny`: `lost-deny`, a documented
    // reason.
    let dropped = &value["data"]["dropped_hashes"];
    assert_eq!(
        dropped,
        &json!([{ "definition_hash": first, "reason": "lost-deny" }])
    );
    let reasons = allowed("approval.dropped_hash_reason");
    for item in dropped.as_array().unwrap() {
        assert_in(&reasons, &item["reason"], "dropped_hashes[].reason");
    }
}

/// The inventory of the fixture after a sync, a take-over and a hand edit,
/// so managed, drifted, unmanaged and local entries are all checked.
#[test]
fn inventory_matches_the_contract() {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    let setup = env.install_real_setup();
    for args in [
        &["select", "fetch"][..],
        &["select", "time", "--harness", "codex"],
        &["sync", "--take-over", "time"],
    ] {
        let (code, value, _) = env.json_in(&setup.cwd, args);
        assert_eq!(code, 0, "{args:?}: {value:#}");
    }
    let config = fs::read_to_string(env.codex_config()).unwrap();
    fs::write(
        env.codex_config(),
        config.replace(
            "args = [\"mcp-server-fetch\"]",
            "args = [\"mcp-server-fetch\", \"--edited\"]",
        ),
    )
    .unwrap();
    // An entry with an approval policy, so a view carries the object.
    let config = fs::read_to_string(env.codex_config()).unwrap();
    fs::write(
        env.codex_config(),
        format!(
            "{config}\n[mcp_servers.policy-entry]\ncommand = \"policy-mcp\"\n\
             default_tools_approval_mode = \"prompt\"\n\n\
             [mcp_servers.policy-entry.tools.web_fetch]\napproval_mode = \"approve\"\n"
        ),
    )
    .unwrap();
    let (code, value, _) = env.json_in(&setup.cwd, &["inventory"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "inventory");
    let policies: Vec<&Value> = value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|harness| harness["scopes"].as_array().unwrap())
        .flat_map(|scope| scope["entries"].as_array().unwrap())
        .map(|entry| &entry["view"]["approval_policy"])
        .filter(|policy| !policy.is_null())
        .collect();
    assert_eq!(
        policies,
        [
            &json!({"default_mode": "prompt", "tools": [{"tool": "web_fetch", "mode": "approve"}], "hidden": []})
        ]
    );
    let classes = allowed("inventory.class");
    let scopes = allowed("inventory.scope");
    let trusts = allowed("inventory.trust");
    let approvals = allowed("inventory.approval");
    let verdicts = allowed("inventory.verdict");
    let kinds = allowed("adopt.replacement_kind");
    let gap_reasons = allowed("inventory.gap_reason");
    let mut seen = BTreeSet::new();
    for harness in value["data"]["harnesses"].as_array().unwrap() {
        for scope in harness["scopes"].as_array().unwrap() {
            assert_in(&scopes, &scope["scope"], "scope");
            assert_in_or_null(&trusts, &scope["trust"], "trust");
            for entry in scope["entries"].as_array().unwrap() {
                assert_in(&classes, &entry["class"], "class");
                assert_in_or_null(&approvals, &entry["approval"], "approval");
                for replaced in entry["import"]["replaced"].as_array().into_iter().flatten() {
                    assert_in(&kinds, &replaced["kind"], "kind");
                }
                for gap in entry["import"]["gaps"].as_array().into_iter().flatten() {
                    assert_in(&gap_reasons, &gap["reason"], "gap reason");
                }
                seen.insert(entry["class"].as_str().unwrap().to_owned());
            }
        }
    }
    for class in ["managed", "drifted", "unmanaged", "local"] {
        assert!(seen.contains(class), "{class} not seen: {seen:?}");
    }
    for group in value["data"]["same_name"].as_array().unwrap() {
        assert_in(&verdicts, &group["verdict"], "verdict");
    }
}

/// Checks the envelope of a run that exits non-zero and still carries its
/// documented `data` (`adopt`, `uninstall`, `doctor`).
fn check_failure_with_data(value: &Value, name: &str, error: &str) {
    assert_shape(example("envelope"), value, "envelope");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], error, "{value:#}");
    assert_shape(example(name), &value["data"], name);
}

fn assert_in(allowed: &[&str], value: &Value, what: &str) {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("{what} is not a string: {value}"));
    assert!(allowed.contains(&text), "{what}: unexpected `{text}`");
}

fn assert_in_or_null(allowed: &[&str], value: &Value, what: &str) {
    if !value.is_null() {
        assert_in(allowed, value, what);
    }
}

#[test]
fn adopt_matches_the_contract() {
    let env = TestEnv::new();
    let (claude, codex) = (env.fake_claude_dir(), env.fake_codex_dir());
    let env = env.with_path(&[claude, codex]);
    let setup = env.install_real_setup();
    let vars = [("TASKS_TOKEN", "CANARY_ENV")];
    let mut cmd = env.cmd_in(&setup.cwd);
    for (name, value) in vars {
        cmd.env(name, value);
    }
    let output = cmd
        .args(["--json", "adopt", "claude:user:tasks", "codex:user:tasks"])
        .output()
        .unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{value:#}");
    check_success(&value, "adopt");
    assert!(value["data"].as_object().unwrap().contains_key("retry"));
    assert!(value["data"]["retry"].is_null());
    // Refusals exit 1 and still carry the document.
    let (code, refused, _) = env.json_in(
        &setup.cwd,
        &[
            "adopt",
            "claude:user:github",
            "codex:user:github",
            "claude:local:notes",
        ],
    );
    assert_eq!(code, 1);
    check_failure_with_data(&refused, "adopt", "adopt-refused");
    let verdicts = allowed("adopt.verdict");
    let scopes = allowed("adopt.scope");
    let writes = allowed("adopt.write");
    let kinds = allowed("adopt.replacement_kind");
    let normalizations = allowed("adopt.normalization_kind");
    let statuses = allowed("adopt.variable_status");
    let refusal_reasons = allowed("adopt.refusal_reason");
    for document in [&value, &refused] {
        for server in document["data"]["servers"].as_array().unwrap() {
            assert_in_or_null(&verdicts, &server["verdict"], "verdict");
            for entry in server["entries"].as_array().unwrap() {
                assert_in(&scopes, &entry["scope"], "scope");
                assert_in_or_null(&writes, &entry["write"], "write");
            }
            for replaced in server["replaced"].as_array().unwrap() {
                assert_in(&kinds, &replaced["kind"], "kind");
            }
            for normalization in server["normalizations"].as_array().unwrap() {
                assert_in(
                    &normalizations,
                    &normalization["kind"],
                    "normalization",
                );
            }
            for variable in server["variables"].as_array().unwrap() {
                assert_in(&statuses, &variable["status"], "variable");
            }
            for refusal in server["refusals"].as_array().unwrap() {
                assert_in(&refusal_reasons, &refusal["reason"], "refusal reason");
            }
        }
    }
}

#[test]
fn adoption_retry_has_the_documented_populated_and_null_shapes() {
    let env = TestEnv::new();
    env.init();
    fs::write(
        env.claude_config(),
        json!({"mcpServers": {"tasks": {"command": "x", "unsupported": true}}}).to_string(),
    )
    .unwrap();
    fs::write(env.codex_config(), "[mcp_servers.tasks]\ncommand = 'x'\n").unwrap();
    let (code, value, _) = env.json(&["adopt", "claude:user:tasks", "codex:user:tasks"]);
    assert_eq!(code, 1, "{value:#}");
    check_failure_with_data(&value, "adopt", "adopt-refused");
    let retry = &value["data"]["retry"];
    assert_shape(example("adopt retry"), retry, "data.retry");
    assert_eq!(retry["entries"], json!(["codex:user:tasks"]));
    assert_eq!(
        retry["argv"],
        json!([
            "dalo",
            "--store",
            env.default_store().parent().unwrap(),
            "mcp",
            "adopt",
            "codex:user:tasks"
        ])
    );
    assert_eq!(value["data"]["written"], Value::Null);
    let (_, value, _) = env.json(&["adopt", "claude:user:tasks"]);
    assert!(value["data"].as_object().unwrap().contains_key("retry"));
    assert!(value["data"]["retry"].is_null());
}

#[test]
fn status_matches_the_contract() {
    let env = TestEnv::new();
    let setup = env.install_real_setup();
    for args in [
        &["select", "fetch"][..],
        &["select", "ghost", "--harness", "codex"],
        &["select", "broken"],
    ] {
        let (code, value, _) = env.json_in(&setup.cwd, args);
        assert_eq!(code, 0, "{value:#}");
    }
    env.json_in(&setup.cwd, &["sync"]);
    let (code, value, _) = env.json_in(&setup.cwd, &["status", "--auth"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "status");
    // The operations of sync, and `unchanged`.
    let operations = allowed("status.operation");
    let statuses = allowed("status.status");
    let desired = allowed("status.desired");
    let reasons = allowed("status.reason");
    let recorded = allowed("status.recorded");
    let actual = allowed("status.actual");
    let logins = allowed("status.login");
    let mut seen = BTreeSet::new();
    for harness in value["data"]["harnesses"].as_array().unwrap() {
        assert_in(&statuses, &harness["status"], "status");
        for entry in harness["entries"].as_array().unwrap() {
            assert_in(&desired, &entry["desired"], "desired");
            assert_in_or_null(&reasons, &entry["reason"], "reason");
            assert_in(&recorded, &entry["recorded"], "recorded");
            assert_in(&actual, &entry["actual"], "actual");
            assert_in_or_null(&operations, &entry["operation"], "operation");
            assert_in(&logins, &entry["login"], "login");
            seen.insert(entry["desired"].as_str().unwrap().to_owned());
        }
    }
    assert!(
        seen.contains("resolved") && seen.contains("held"),
        "{seen:?}"
    );
}

/// `permission_rules` of `status` and the `permission-rules` check of
/// `doctor`, from owned rule records whose `deny` is missing from the user
/// settings file.
#[test]
fn permission_rules_match_the_contract() {
    let env = TestEnv::new();
    env.init();
    env.write_local("one", &stdio("one", "x"));
    env.cmd().args(["select", "one"]).assert().success();
    let settings = env.claude_dir().join("settings.json");
    let record = |array: &str, rule: &str| {
        format!(
            "\n[[records]]\nkind = \"permission-rule\"\ntarget = \"default-claude\"\nharness = \"claude\"\n\
             settings = \"{}\"\narray = \"{array}\"\nrule = \"{rule}\"\n\
             status = \"owned\"\ntime = 7\nversion = \"0.1.0\"\n",
            settings.display()
        )
    };
    fs::write(
        env.default_store().join("state.toml"),
        format!(
            "schema_version = 2\n{}{}",
            record("ask", "mcp__one__write"),
            record("deny", "mcp__one__delete")
        ),
    )
    .unwrap();
    fs::write(&settings, r#"{"permissions":{"ask":["mcp__one__write"]}}"#).unwrap();
    let name = "status";
    let states = allowed("status.state");
    assert_eq!(states, ["ok", "missing", "cannot-verify"]);
    let arrays = allowed("status.array");
    let (code, value, _) = env.json(&["status"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, name);
    let mut seen = 0;
    for harness in value["data"]["harnesses"].as_array().unwrap() {
        for entry in harness["entries"].as_array().unwrap() {
            let rules = &entry["permission_rules"];
            if harness["harness"] != "claude" {
                assert_eq!(rules, &Value::Null, "{entry:#}");
                continue;
            }
            let keys: BTreeSet<&str> = rules
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, BTreeSet::from(["state", "missing", "reason"]));
            assert_in(&states, &rules["state"], "permission_rules.state");
            assert_eq!(rules["state"], "missing");
            assert_eq!(rules["reason"], Value::Null);
            for missing in rules["missing"].as_array().unwrap() {
                let keys: BTreeSet<&str> = missing
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect();
                assert_eq!(keys, BTreeSet::from(["array", "rule"]));
                assert_in(&arrays, &missing["array"], "array");
            }
            assert_eq!(
                rules["missing"],
                json!([{ "array": "deny", "rule": "mcp__one__delete" }])
            );
            seen += 1;
        }
    }
    assert_eq!(seen, 1, "{value:#}");
    let (code, value, _) = env.json(&["doctor"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "doctor");
    let checks = allowed("doctor.check");
    assert!(checks.contains(&"permission-rules"));
    let found: Vec<&Value> = value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "permission-rules")
        .collect();
    assert_eq!(found.len(), 1, "{value:#}");
    assert_eq!(found[0]["severity"], "warn");
    // In the documented order: after `name-length`, before `credential-names`.
    let order: Vec<&str> = value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| check["check"].as_str().unwrap())
        .collect();
    let position = |id: &str| order.iter().position(|check| *check == id).unwrap();
    assert!(position("name-length") < position("permission-rules"));
    assert!(position("permission-rules") < position("credential-names"));
    // The leftover check follows `approvals` and precedes `harness-version`.
    assert!(position("approvals") < position("source-leftover"));
    assert!(position("source-leftover") < position("harness-version"));
}

#[test]
fn doctor_matches_the_contract() {
    let checks = allowed("doctor.check");
    let severities = allowed("doctor.severity");
    let check_all = |value: &Value| {
        for check in value["data"]["checks"].as_array().unwrap() {
            assert_in(&checks, &check["check"], "check");
            assert_in(&severities, &check["severity"], "severity");
            assert_in_or_null(&["claude", "codex"], &check["harness"], "harness");
        }
    };
    let env = TestEnv::new();
    let setup = env.install_real_setup();
    let (code, value, _) = env.json_in(&setup.cwd, &["doctor", "--auth"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "doctor");
    check_all(&value);
    // An error check exits 1 with the document.
    let env = TestEnv::new();
    let (code, value, _) = env.json(&["doctor"]);
    assert_eq!(code, 1);
    check_failure_with_data(&value, "doctor", "doctor-failed");
    check_all(&value);
}

/// A cleanup-only `source remove` (the id is no longer registered, its pin
/// and checkout remain) has its own document.
#[test]
fn source_remove_leftover_cleanup_matches_the_contract() {
    let name = "source remove (leftover cleanup)";
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("personal");
    remote.write("servers/github.toml", stdio("github", "npx"));
    remote.commit("first");
    let (code, value, _) = env.json(&["source", "add-git", remote.url().as_str()]);
    assert_eq!(code, 0, "{value}");
    // The configuration entry is gone, the pin and the checkout remain.
    let config = env.default_store().join("config.toml");
    fs::write(&config, "schema_version = 2\n").unwrap();
    for (args, dry_run) in [
        (vec!["--dry-run", "source", "remove", "personal"], true),
        (vec!["source", "remove", "personal"], false),
    ] {
        let (code, value, err) = env.json(&args);
        assert_eq!(code, 0, "{args:?}: {value:#} {err}");
        check_success(&value, name);
        assert_eq!(value["data"]["source"], Value::Null, "{value:#}");
        assert_eq!(value["data"]["dry_run"], dry_run);
        assert_eq!(value["data"]["cleanup"]["id"], "personal");
        assert_eq!(value["data"]["cleanup"]["pin"], true);
        assert_eq!(value["data"]["cleanup"]["checkout"], true);
        assert_eq!(value["data"]["no_longer_offered"], json!([]));
    }
}

#[test]
fn next_matches_the_contract() {
    let name = "next";
    let actions = allowed("next.action");
    assert_eq!(actions.len(), 14, "{actions:?}");
    let check = |env: &TestEnv, expected: &str| {
        let (code, value, _) = env.json(&["next"]);
        assert_eq!(code, 0, "{value:#}");
        check_success(&value, name);
        assert_in(&actions, &value["data"]["action"], "action");
        assert_eq!(value["data"]["action"], expected, "{value:#}");
    };
    let env = TestEnv::new();
    check(&env, "init");
    env.init();
    check(&env, "add-source");
    let team = env.source_dir("team");
    fs::write(team.join("servers/github.toml"), stdio("github", "npx")).unwrap();
    env.json(&[
        "source",
        "add",
        team.to_str().unwrap(),
        "--id",
        "team",
        "--priority",
        "10",
    ]);
    check(&env, "select");
    fs::write(env.codex_config(), "").unwrap();
    env.json(&["select", "github"]);
    check(&env, "sync");
    env.json(&["select", "githb"]);
    check(&env, "check-name");
}

#[test]
fn uninstall_matches_the_contract() {
    let env = TestEnv::new();
    env.init();
    fs::write(env.codex_config(), "").unwrap();
    env.write_local("github", &stdio("github", "npx"));
    env.write_local("wiki", &stdio("wiki", "w"));
    env.json(&["select", "github", "--harness", "codex"]);
    env.json(&["select", "wiki", "--harness", "codex"]);
    env.json(&["sync"]);
    let statuses = allowed("uninstall.status");
    let actions = allowed("uninstall.action");
    let outcomes = allowed("uninstall.outcome");
    let blocked_reasons = allowed("uninstall.reason");
    let check_all = |value: &Value| {
        for harness in value["data"]["harnesses"].as_array().unwrap() {
            assert_in(&statuses, &harness["status"], "status");
            for entry in harness["entries"].as_array().unwrap() {
                assert_in(&actions, &entry["action"], "action");
                assert_in(&outcomes, &entry["outcome"], "outcome");
            }
        }
        for blocked in value["data"]["purge"]["blocked"].as_array().unwrap() {
            assert_in(&blocked_reasons, &blocked["reason"], "blocked");
        }
        if value["data"]["sync"].is_object() {
            assert_shape(example("sync"), &value["data"]["sync"], "sync");
        }
    };
    let (code, value, _) = env.json(&["uninstall", "--purge"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "uninstall");
    check_all(&value);
    // A drifted entry is left: exit 1 with the document and the sync of
    // the removal.
    let text = fs::read_to_string(env.codex_config()).unwrap();
    fs::write(
        env.codex_config(),
        text.replace("command = \"w\"", "command = \"x\""),
    )
    .unwrap();
    let (code, value, _) = env.json(&["uninstall", "--apply"]);
    assert_eq!(code, 1, "{value:#}");
    check_failure_with_data(&value, "uninstall", "uninstall-incomplete");
    check_all(&value);
    assert!(value["data"]["sync"].is_object());
}

#[test]
fn git_source_documents_match_the_contract() {
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("personal");
    remote.write("servers/github.toml", stdio("github", "npx"));
    remote.commit("first");
    let url = remote.url();
    for args in [
        vec!["--dry-run", "source", "add-git", url.as_str(), "--trusted"],
        vec!["source", "add-git", url.as_str(), "--trusted"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{value}");
        check_success(&value, "source add-git");
        assert_shape(example("source"), &value["data"]["source"], "source");
    }
    let (code, value, _) = env.json(&["source", "list"]);
    assert_eq!(code, 0);
    check_success(&value, "source list");
    assert_eq!(value["data"]["sources"][0]["kind"], "git");
    let (code, value, _) = env.json(&["source", "remove", "personal"]);
    assert_eq!(code, 0);
    check_success(&value, "source remove");
    let (code, value, _) = env.json(&["source", "add-git", "https://u:p@github.com/x.git"]);
    assert_eq!(code, 1);
    assert_shape(example("envelope"), &value, "envelope");
    assert_eq!(value["error"]["code"], "source-url-invalid");
}

/// Checks the envelope of a run that failed with `code` but carries `data`
/// (a blocked approval), and the `data` shape.
fn check_with_error(value: &Value, name: &str, code: &str) {
    assert_shape(example("envelope"), value, "envelope");
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], code);
    assert_shape(example(name), &value["data"], name);
}

#[test]
fn approval_documents_match_the_contract() {
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("personal");
    remote.write(
        "servers/github.toml",
        "name = \"github\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"gh-mcp@1.0.0\"]\n",
    );
    remote.write("servers/fetch.toml", stdio("fetch", "uvx"));
    remote.write("servers/broken.toml", "name = ");
    remote.commit("first");
    let url = remote.url();
    let (code, _, _) = env.json(&["source", "add-git", url.as_str(), "--id", "personal"]);
    assert_eq!(code, 0);
    let (code, value, _) = env.json(&["select", "github"]);
    assert_eq!(code, 0);
    check_success(&value, "select");
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    assert_eq!(value["data"]["servers"][0]["reason"], "pending-approval");

    let (code, value, _) = env.json(&["--dry-run", "approve", "github"]);
    assert_eq!(code, 0);
    check_success(&value, "approve");
    let hash = value["data"]["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, value, _) = env.json(&["approve", "github", "--expect", &hash]);
    assert_eq!(code, 0);
    check_success(&value, "approve");
    let (code, value, _) = env.json(&["--dry-run", "approve", "broken"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve", "approval-blocked");
    assert!(value["data"]["problem"].is_object());
    let (code, value, _) = env.json(&["--dry-run", "approve", "fetch"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve", "approval-blocked");
    let fetch = value["data"]["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();

    for args in [
        vec!["--dry-run", "accept-risk", "fetch", "--reason", "ours"],
        vec![
            "accept-risk",
            "fetch",
            "--reason",
            "ours",
            "--expect",
            &fetch,
        ],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{value}");
        check_success(&value, "accept-risk");
    }
    for args in [
        vec!["--dry-run", "source", "trust", "personal", "--on"],
        vec!["source", "trust", "personal", "--on"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0);
        check_success(&value, "source trust");
    }
    let (code, value, _) = env.json(&["--dry-run", "approve", "--all-from", "personal"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve --all-from", "approval-blocked");
    let pin = remote.head();
    let (code, value, _) = env.json(&["approve", "--all-from", "personal", "--expect", &pin]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve --all-from", "approval-blocked");
    for args in [
        vec!["--dry-run", "select", "--all-from", "personal"],
        vec!["select", "--all-from", "personal"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0);
        check_success(&value, "select --all-from");
    }
    remote.write("servers/github.toml", stdio("github", "npx"));
    remote.write("servers/linear.toml", stdio("linear", "npx"));
    remote.remove("servers/broken.toml");
    remote.commit("second");
    for args in [
        vec!["--dry-run", "source", "refresh", "personal"],
        vec!["source", "refresh", "personal"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{value}");
        check_success(&value, "source refresh");
        assert_shape(example("source"), &value["data"]["source"], "source");
        assert_eq!(value["data"]["changes"].as_array().unwrap().len(), 3);
    }
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    for args in [
        vec!["--dry-run", "revoke", "fetch"],
        vec!["revoke", "fetch"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0);
        check_success(&value, "revoke");
    }
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    for (args, code) in [
        (vec!["approve", "github"], "expect-required"),
        (
            vec![
                "accept-risk",
                "fetch",
                "--reason",
                "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            ],
            "reason-invalid",
        ),
        (
            vec!["approve", "nobody", "--expect", "x"],
            "approval-not-needed",
        ),
    ] {
        let (_, value, _) = env.json(&args);
        assert_shape(example("envelope"), &value, "envelope");
        assert_eq!(value["error"]["code"], code);
    }
    // A removed Git source leaves orphaned approvals: a documented problem
    // in `resolve` and an `approvals` warning in `doctor`.
    let (code, value, _) = env.json(&["source", "remove", "personal"]);
    assert_eq!(code, 0);
    check_success(&value, "source remove");
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    check_success(&value, "resolve");
    let orphaned: Vec<&Value> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "orphaned-approval")
        .collect();
    // `revoke fetch` dropped its approval and risk, but its revoked marker
    // is orphaned too (and still blocks); `github`'s approval stays.
    assert_eq!(orphaned.len(), 2, "{value:#}");
    assert_eq!(orphaned[0]["server"], "fetch");
    assert!(
        orphaned[0]["message"]
            .as_str()
            .unwrap()
            .contains("revoked marker")
    );
    assert_eq!(orphaned[1]["server"], "github");
    for problem in orphaned {
        assert_eq!(problem["source"], "personal");
    }
    let (code, value, _) = env.json(&["doctor"]);
    assert_eq!(code, 0, "{value:#}");
    check_success(&value, "doctor");
    let approvals: Vec<&Value> = value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "approvals")
        .collect();
    assert!(
        approvals
            .iter()
            .all(|check| check["code"] == "orphaned-approval"),
        "{approvals:?}"
    );
    assert_eq!(approvals.len(), 2, "{approvals:?}");
}

/// The approval documents with a Codex tool approval policy: the policy on
/// every `approve --all-from` item, the refresh policy diff, and hashes
/// dropped by the rollback guard.
#[test]
fn approval_policy_documents_match_the_contract() {
    let env = TestEnv::new().with_git();
    env.init();
    let remote = env.remote("personal");
    let web = |tools: &str| {
        format!(
            "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"web-mcp@1.0.0\"]\n\
             [harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n{tools}"
        )
    };
    let tool = |name: &str| format!("[harness.codex.tools.{name}]\napproval_mode = \"approve\"\n");
    remote.write(
        "servers/web.toml",
        web(&format!("{}{}", tool("search"), tool("web_fetch"))),
    );
    remote.write(
        "servers/fetch.toml",
        format!(
            "{}[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n",
            stdio("fetch", "uvx")
        ),
    );
    remote.commit("first");
    let url = remote.url();
    let (code, _, _) = env.json(&[
        "source",
        "add-git",
        url.as_str(),
        "--id",
        "personal",
        "--trusted",
    ]);
    assert_eq!(code, 0);
    let pin = remote.head();
    let (code, value, _) = env.json(&["approve", "--all-from", "personal", "--expect", &pin]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve --all-from", "approval-blocked");
    assert!(value["data"]["approved"][0]["approval_policy"].is_object());
    assert!(value["data"]["blocked"][0]["approval_policy"].is_object());

    remote.write("servers/web.toml", web(&tool("web_fetch")));
    remote.commit("narrow");
    for args in [
        vec!["--dry-run", "source", "refresh", "personal"],
        vec!["source", "refresh", "personal"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(code, 0, "{value}");
        check_success(&value, "source refresh");
        let change = &value["data"]["changes"][0];
        assert_eq!(change["server"], "web");
        assert!(change["approval_policy_changes"].is_object(), "{change}");
        assert!(change["approval_policy_changes"]["changes"][0].is_object());
    }
    let (code, value, _) = env.json(&["--dry-run", "approve", "--all-from", "personal"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve --all-from", "approval-blocked");
    assert!(value["data"]["approved"][0]["dropped_hashes"][0].is_object());
    let (code, value, _) = env.json(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0);
    check_success(&value, "approve");
    assert!(value["data"]["view"]["approval_policy"].is_object());
    assert!(value["data"]["dropped_hashes"][0].is_object());
    let hash = value["data"]["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, value, _) = env.json(&["approve", "web", "--expect", &hash]);
    assert_eq!(code, 0);
    check_success(&value, "approve");
    assert_eq!(
        value["data"]["dropped_hashes"][0]["reason"],
        "broader-approve"
    );
}
