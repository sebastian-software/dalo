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

#[test]
fn contract_values_should_be_snake_case() {
    let mut values: Vec<&str> = Vec::new();
    for list in CONTRACT["allowed_values"].as_object().unwrap().values() {
        values.extend(list.as_array().unwrap().iter().map(|v| v.as_str().unwrap()));
    }
    values.extend(
        CONTRACT["audit_rules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap()),
    );
    values.extend(
        CONTRACT["error_exits"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str),
    );
    assert!(values.len() > 100, "{values:?}");
    let offending: Vec<&str> = values
        .into_iter()
        .filter(|value| !common::is_snake_case(value))
        .collect();
    assert!(offending.is_empty(), "not snake_case: {offending:?}");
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

/// Runs a command with `--json`, expects exit 0 and checks the report
/// against the contract example `name`.
fn success(env: &TestEnv, args: &[&str], name: &str) -> Value {
    let (code, value, stderr) = env.json(args);
    assert_eq!(code, 0, "{args:?}: {stderr}");
    check_success(&value, name);
    value
}

/// The documented fields of a report: everything but the `schema_version`
/// and `problems` every report carries.
fn fields(value: &Value) -> Value {
    let mut fields = value.clone();
    let object = fields.as_object_mut().expect("a report is an object");
    object.remove("schema_version");
    object.remove("problems");
    fields
}

/// Checks the keys every report carries (example `report`) and the shape of
/// its problems; an `error` problem adds its snake_case `reason`.
fn check_report(value: &Value) {
    let mut shared = serde_json::Map::new();
    for key in ["schema_version", "problems"] {
        shared.insert(key.to_owned(), value[key].clone());
    }
    assert_shape(example("report"), &Value::Object(shared), "report");
    assert_eq!(value["schema_version"], 1);
    let problem = example("problem");
    let codes = allowed("resolve.problem_code");
    for item in value["problems"].as_array().expect("problems is an array") {
        assert_in(&codes, &item["code"], "problem code");
        let mut item = item.clone();
        if item["code"] == "error" {
            let reason = item.as_object_mut().unwrap().remove("reason").unwrap();
            assert!(common::is_snake_case(reason.as_str().unwrap()), "{reason}");
        }
        assert_shape(problem, &item, "problem");
        let object = item.as_object().unwrap();
        assert_eq!(object.len(), problem.as_object().unwrap().len());
    }
}

/// The `error` problem of a partial report.
fn error_problem(value: &Value) -> &Value {
    value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["code"] == "error")
        .unwrap_or_else(|| panic!("no error problem: {value:#}"))
}

fn check_success(value: &Value, name: &str) {
    check_report(value);
    assert!(
        value["problems"]
            .as_array()
            .unwrap()
            .iter()
            .all(|problem| problem["code"] != "error"),
        "{value:#}"
    );
    assert_shape(example(name), &fields(value), name);
}

#[test]
fn every_command_should_match_the_contract() {
    let env = TestEnv::new();
    success(&env, &["--dry-run", "init"], "init");
    success(&env, &["init"], "init");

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

    let value = success(
        &env,
        &[
            "source",
            "add",
            team.to_str().unwrap(),
            "--id",
            "team",
            "--priority",
            "10",
        ],
        "source add",
    );
    assert_shape(example("source"), &value["source"], "source");

    success(&env, &["source", "list"], "source list");

    for args in [
        vec!["select", "github"],
        vec!["select", "linear", "--harness", "claude"],
        vec!["select", "broken"],
        vec!["select", "ghost"],
    ] {
        success(&env, &args, "select");
    }

    let value = success(&env, &["resolve"], "resolve");
    let problem_codes: BTreeSet<&str> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["code"].as_str().unwrap())
        .collect();
    let documented_codes: BTreeSet<&str> = [
        "invalid_definition",
        "invalid_winner",
        "not_offered",
        "source_unavailable",
        "shadowed",
        "notice",
    ]
    .into();
    assert!(problem_codes.is_subset(&documented_codes));
    let problem_contract = allowed("resolve.problem_code");
    for code in documented_codes {
        assert!(problem_contract.contains(&code));
    }
    let linear = value["servers"]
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

    success(&env, &["unselect", "ghost"], "unselect");

    success(&env, &["source", "remove", "team"], "source remove");
}

#[test]
fn failures_should_use_the_error_envelope() {
    let env = TestEnv::new();
    // `env.json` checks that stdout is empty and stderr holds exactly the
    // error document.
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 1);
    assert_shape(example("error"), &value, "error");
    let error = value["error"].as_object().unwrap();
    assert_eq!(
        error.keys().collect::<Vec<_>>(),
        ["code", "message", "reason"],
        "error object keys"
    );
    assert_eq!(value["error"]["code"], "expected_failure");
    assert_eq!(common::error_code(&value), "store_not_initialized");
    check_error_exit("store_not_initialized", code);
}

#[test]
fn dry_should_run_documents_match_the_contract() {
    let env = TestEnv::new();
    let team = env.source_dir("team");
    env.write_local("github", &stdio("github", "npx"));
    success(&env, &["--dry-run", "init"], "init");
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
        assert_eq!(value["dry_run"], true);
        check_success(&value, name);
        let (code, value, _) = env.json(args);
        assert_eq!(code, 0, "{args:?}");
        assert_eq!(value["dry_run"], false);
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
        success(&env, &args, name);
    }
}

#[test]
fn source_unavailable_problem_and_hold_should_match_the_contract() {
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
    let value = success(&env, &["resolve"], "resolve");
    let codes: Vec<&str> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"source_unavailable"), "{codes:?}");
    success(&env, &["source", "list"], "source list");
}

#[test]
fn every_exit_class_should_use_the_documented_error_envelope() {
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
    let (code, value, _) = common::checked_json(&["resolve"], output);
    seen.push((code, value));
    let (code, value, _) = env.json(&["unselect", "x"]);
    seen.push((code, value));
    let expected = [
        (1, "expected_failure", "schema_unsupported"),
        (1, "expected_failure", "config_corrupt"),
        (4, "environment_problem", "home_unset"),
        (1, "expected_failure", "config_corrupt"),
    ];
    for ((code, value), (exit, class, error)) in seen.iter().zip(expected) {
        assert_eq!(*code, exit);
        assert_shape(example("error"), value, "error");
        assert_eq!(value["error"]["code"], class);
        assert_eq!(common::error_code(value), error);
        check_error_exit(error, exit);
    }
}

/// Checks a `sync` run that exits non-zero: stdout still holds the
/// documented report, which names the aggregate error in an `error`
/// problem (`env.json` checks the error document on stderr).
fn check_sync_failure(value: &Value, exit: i32, code: i32, error: &str) {
    assert_eq!(code, exit);
    check_report(value);
    assert_eq!(error_problem(value)["reason"], error);
    assert_shape(example("sync"), &fields(value), "sync");
    check_error_exit(error, exit);
}

/// Without `tool_policy`, every sync entry carries `permission_rule_changes`
/// and `widening`, both `null`: the only change to the output.
fn assert_rule_fields_null(value: &Value) {
    let mut seen = 0;
    for harness in value["harnesses"].as_array().unwrap() {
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
fn sync_and_unmanage_should_document_match_the_contract() {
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
    let value = success(&env, &["sync"], "sync");
    assert_eq!(value["harnesses"][0]["status"], "not_present");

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
        let value = success(&env, &args, "sync");
        let entries = &value["harnesses"][0]["entries"];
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
    check_sync_failure(&value, 1, code, "sync_blocked");
    assert_eq!(value["harnesses"][0]["entries"][0]["operation"], "drift");
    // The drift is not policy-only: the generic notice, and no policy change
    // (the policies are equal).
    assert_eq!(
        value["harnesses"][0]["entries"][0]["approval_policy_changes"],
        Value::Null
    );

    // Exit 1: an invalid harness file, with data.
    fs::write(env.codex_config(), "[[").unwrap();
    let (code, value, _) = env.json(&["sync"]);
    check_sync_failure(&value, 1, code, "harness_config_invalid");
    assert_eq!(value["harnesses"][0]["status"], "failed");
    assert_eq!(
        value["harnesses"][0]["error"]["reason"],
        "harness_config_invalid"
    );
    fs::write(env.codex_config(), text).unwrap();

    for args in [
        vec!["--dry-run", "unmanage", "github"],
        vec!["unmanage", "github"],
    ] {
        success(&env, &args, "unmanage");
    }
    let value = success(&env, &["unmanage", "linear"], "unmanage");
    assert_eq!(value["selection"], Value::Null);
    assert_eq!(value["selection_removed"], true);

    // Global errors carry no data.
    let (code, value, _) = env.json(&["sync", "--take-over", "nobody"]);
    assert_eq!(code, 1);
    assert_eq!(common::error_code(&value), "unknown_take_over");
    let (code, value, _) = env.json(&["unmanage", "github"]);
    assert_eq!(code, 1);
    assert_eq!(common::error_code(&value), "not_managed");
}

#[test]
fn claude_sync_and_unmanage_should_document_match_the_contract() {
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
        let value = success(&env, &args, "sync");
        let harnesses = value["harnesses"].as_array().unwrap();
        assert_eq!(harnesses.len(), 1);
        assert_eq!(harnesses[0]["harness"], "claude");
        assert_rule_fields_null(&value);
    }

    // Exit 4: a failed CLI call, with the per-entry error.
    env.write_local("github", &stdio("github", "/usr/bin/github-v2"));
    env.claude_mode(&["fail add-json github"]);
    let (code, value, _) = env.json(&["sync", "--harness", "claude"]);
    check_sync_failure(&value, 4, code, "harness_cli_failed");
    let entry = &value["harnesses"][0]["entries"][0];
    assert_eq!(entry["outcome"], "lost");
    assert_eq!(entry["error"]["reason"], "harness_cli_failed");
    assert!(entry["error"]["message"].is_string());

    // Exit 3: the entry does not read back as written.
    env.claude_mode(&["alter add-json github"]);
    let (code, value, _) = env.json(&["sync", "--harness", "claude"]);
    check_sync_failure(&value, 3, code, "harness_verify_failed");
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
        "harness_cli_not_found",
    );

    for args in [
        vec!["--dry-run", "unmanage", "linear", "--harness", "claude"],
        vec!["unmanage", "linear", "--harness", "claude"],
    ] {
        let value = success(&env, &args, "unmanage");
        assert_eq!(value["harnesses"], serde_json::json!(["claude"]));
    }
}

/// A Claude Code sync with a `tool_policy`: `permission_rule_changes` has
/// the documented shape and values, and a refused settings file is carried
/// by the entry (`claude-settings-refused`, operation and outcome
/// `blocked`, exit 3).
#[test]
fn claude_tool_policy_sync_should_match_the_contract() {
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
        value["harnesses"][0]["entries"]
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
        let value = success(&env, &args, "sync");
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
    check_sync_failure(&value, 3, code, "claude_settings_refused");
    let entry = changes_of(&value, "gh");
    assert_eq!(entry["operation"], "blocked");
    assert_eq!(entry["outcome"], "blocked");
    assert_eq!(entry["error"]["reason"], "claude_settings_refused");
    let hint = entry["error"]["message"].as_str().unwrap();
    assert!(
        hint.contains("settings.json") && hint.contains("invalid_json"),
        "{hint}"
    );
    let changes = &entry["permission_rule_changes"];
    assert_shape(example(rules), changes, "permission_rule_changes");
    assert_eq!(changes["refused"], "invalid_json");
    for rule in changes["rules"].as_array().unwrap() {
        assert_eq!(rule["outcome"], "blocked");
    }
    // The entry without a policy proceeds.
    assert_eq!(changes_of(&value, "plain")["outcome"], "unchanged");

    // `unmanage` names the rules it leaves behind, without reading or
    // writing the (still refused) settings file.
    let value = success(&env, &["unmanage", "gh"], "unmanage");
    let left = value["rules_left_behind"].as_array().unwrap();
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
    assert_eq!(value["rules_left_behind"], Value::Null);
}

/// The tool-policy fields of `approve`: `dropped_hashes` (with
/// `lost_deny`), `new_allows` and `permission_rule_conflicts`, against the
/// documented shapes and value lists.
#[test]
fn tool_policy_approval_should_document_match_the_contract() {
    let env = TestEnv::new().with_git();
    let team = env.team("personal");
    let web = |policy: &str| {
        format!(
            "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"web-mcp@1.0.0\"]\n{policy}"
        )
    };
    team.write(
        "servers/web.toml",
        web("[tool_policy.tools]\nread = \"ask\"\n"),
    );
    team.commit("first");
    env.json(&["select", "web"]);
    let approve = |env: &TestEnv| {
        let (code, preview, _) = env.json(&["--dry-run", "approve", "web"]);
        assert_eq!(code, 0, "{preview}");
        let hash = preview["definition_hash"].as_str().unwrap().to_owned();
        let (code, value, _) = env.json(&["approve", "web", "--expect", &hash]);
        assert_eq!(code, 0, "{value}");
        (hash, value)
    };
    let (first, value) = approve(&env);
    assert_eq!(value["new_allows"], json!([]));

    // `read` becomes `allow`, `wipe` is denied, and the policy is limited to
    // Claude Code, where a manual `deny` contradicts the `allow`.
    team.write(
        "servers/web.toml",
        web("[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\nread = \"allow\"\nwipe = \"deny\"\n"),
    );
    team.commit("second");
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
        let pointer = format!("/{view}");
        let removed = value
            .pointer_mut(&pointer)
            .and_then(Value::as_object_mut)
            .and_then(|view| view.remove("tool_policy"));
        assert!(removed.is_some_and(|policy| policy.is_object()), "{value}");
        value
    };
    let (_, value) = approve(&env);
    let mut data = value.clone();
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
        json!([{ "kind": "contradicting", "source": "user_settings", "array": "deny", "rule": "mcp__web__read" }])
    );
    let stripped = data;
    check_success(&without_view_policy(&stripped, "view"), "approve");
    // The earlier hash lacks the new `deny`: `lost_deny`, a documented
    // reason.
    let dropped = &value["dropped_hashes"];
    assert_eq!(
        dropped,
        &json!([{ "definition_hash": first, "reason": "lost_deny" }])
    );
    let reasons = allowed("approval.dropped_hash_reason");
    for item in dropped.as_array().unwrap() {
        assert_in(&reasons, &item["reason"], "dropped_hashes[].reason");
    }
}

/// The inventory of the fixture after a sync, a take-over and a hand edit,
/// so managed, drifted, unmanaged and local entries are all checked.
#[test]
fn inventory_should_match_the_contract() {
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
    let policies: Vec<&Value> = value["harnesses"]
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
    for harness in value["harnesses"].as_array().unwrap() {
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
    for group in value["same_name"].as_array().unwrap() {
        assert_in(&verdicts, &group["verdict"], "verdict");
    }
}

/// Checks a run that exits non-zero and still prints its documented report
/// (`adopt`, `uninstall`, `doctor`), with the error as an `error` problem.
fn check_failure_with_data(value: &Value, name: &str, error: &str) {
    check_report(value);
    assert_eq!(error_problem(value)["reason"], error, "{value:#}");
    assert_shape(example(name), &fields(value), name);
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
fn adopt_should_match_the_contract() {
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
    assert!(value.as_object().unwrap().contains_key("retry"));
    assert!(value["retry"].is_null());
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
    check_failure_with_data(&refused, "adopt", "adopt_refused");
    let verdicts = allowed("adopt.verdict");
    let scopes = allowed("adopt.scope");
    let writes = allowed("adopt.write");
    let kinds = allowed("adopt.replacement_kind");
    let normalizations = allowed("adopt.normalization_kind");
    let statuses = allowed("adopt.variable_status");
    let refusal_reasons = allowed("adopt.refusal_reason");
    for document in [&value, &refused] {
        for server in document["servers"].as_array().unwrap() {
            assert_in_or_null(&verdicts, &server["verdict"], "verdict");
            for entry in server["entries"].as_array().unwrap() {
                assert_in(&scopes, &entry["scope"], "scope");
                assert_in_or_null(&writes, &entry["write"], "write");
            }
            for replaced in server["replaced"].as_array().unwrap() {
                assert_in(&kinds, &replaced["kind"], "kind");
            }
            for normalization in server["normalizations"].as_array().unwrap() {
                assert_in(&normalizations, &normalization["kind"], "normalization");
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
fn adoption_retry_should_have_the_documented_populated_and_null_shapes() {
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
    check_failure_with_data(&value, "adopt", "adopt_refused");
    let retry = &value["retry"];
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
    assert_eq!(value["written"], Value::Null);
    let (_, value, _) = env.json(&["adopt", "claude:user:tasks"]);
    assert!(value.as_object().unwrap().contains_key("retry"));
    assert!(value["retry"].is_null());
}

#[test]
fn status_should_match_the_contract() {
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
    for harness in value["harnesses"].as_array().unwrap() {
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

/// `permission_rules` of `status` and the `permission_rules` check of
/// `doctor`, from owned rule records whose `deny` is missing from the user
/// settings file.
#[test]
fn permission_rules_should_match_the_contract() {
    let env = TestEnv::new();
    env.init();
    env.write_local("one", &stdio("one", "x"));
    env.cmd().args(["select", "one"]).assert().success();
    let settings = env.claude_dir().join("settings.json");
    let record = |array: &str, rule: &str| {
        format!(
            "\n[[records]]\nkind = \"permission_rule\"\ntarget = \"default-claude\"\nharness = \"claude\"\n\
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
    assert_eq!(states, ["ok", "missing", "cannot_verify"]);
    let arrays = allowed("status.array");
    let value = success(&env, &["status"], name);
    let mut seen = 0;
    for harness in value["harnesses"].as_array().unwrap() {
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
    let value = success(&env, &["doctor"], "doctor");
    let checks = allowed("doctor.check");
    assert!(checks.contains(&"permission_rules"));
    let found: Vec<&Value> = value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "permission_rules")
        .collect();
    assert_eq!(found.len(), 1, "{value:#}");
    assert_eq!(found[0]["severity"], "warn");
    // In the documented order: after `name_length`, before `credential_names`.
    let order: Vec<&str> = value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|check| check["check"].as_str().unwrap())
        .collect();
    let position = |id: &str| order.iter().position(|check| *check == id).unwrap();
    assert!(position("name_length") < position("permission_rules"));
    assert!(position("permission_rules") < position("credential_names"));
    // `approvals` precedes `harness_version`.
    assert!(position("approvals") < position("harness_version"));
}

#[test]
fn doctor_should_match_the_contract() {
    let checks = allowed("doctor.check");
    let severities = allowed("doctor.severity");
    let check_all = |value: &Value| {
        for check in value["checks"].as_array().unwrap() {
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
    check_failure_with_data(&value, "doctor", "doctor_failed");
    check_all(&value);
}

#[test]
fn next_should_match_the_contract() {
    let name = "next";
    let actions = allowed("next.action");
    assert_eq!(actions.len(), 15, "{actions:?}");
    let check = |env: &TestEnv, expected: &str| {
        let value = success(env, &["next"], name);
        assert_in(&actions, &value["action"], "action");
        assert_eq!(value["action"], expected, "{value:#}");
    };
    let env = TestEnv::new();
    check(&env, "init");
    env.init();
    check(&env, "add_source");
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
    check(&env, "check_name");
}

#[test]
fn uninstall_should_match_the_contract() {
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
        for harness in value["harnesses"].as_array().unwrap() {
            assert_in(&statuses, &harness["status"], "status");
            for entry in harness["entries"].as_array().unwrap() {
                assert_in(&actions, &entry["action"], "action");
                assert_in(&outcomes, &entry["outcome"], "outcome");
            }
        }
        for blocked in value["purge"]["blocked"].as_array().unwrap() {
            assert_in(&blocked_reasons, &blocked["reason"], "blocked");
        }
        if value["sync"].is_object() {
            assert_shape(example("sync"), &value["sync"], "sync");
        }
    };
    let value = success(&env, &["uninstall", "--purge"], "uninstall");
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
    check_failure_with_data(&value, "uninstall", "uninstall_incomplete");
    check_all(&value);
    assert!(value["sync"].is_object());
}

/// An inherited Dalo team source in `source list` and `source refresh`, and
/// the directory form of `source refresh`.
#[test]
fn inherited_source_should_document_match_the_contract() {
    let env = TestEnv::new().with_git();
    let team = env.team("personal");
    team.write("servers/github.toml", stdio("github", "npx"));
    let commit = team.commit("first");
    // An inherited source carries the extra `provenance` key in `source
    // list` too; its shape is the source of the `source refresh` example.
    let (code, value, err) = env.json(&["source", "list"]);
    assert_eq!(code, 0, "{value:#} {err}");
    check_report(&value);
    let sources = value["sources"].as_array().unwrap();
    for source in sources {
        let documented = if source.get("provenance").is_some() {
            &example("source refresh")["source"]
        } else {
            &example("source list")["sources"][0]
        };
        assert_shape(documented, source, "source list.sources[]");
    }
    let inherited = sources
        .iter()
        .find(|source| source["id"] == team.id.as_str())
        .unwrap_or_else(|| panic!("{value:#}"));
    assert_eq!(inherited["kind"], "git");
    assert_eq!(inherited["url"], team.url.as_str());
    assert_eq!(inherited["commit"], commit.as_str());
    assert_shape(
        &example("source refresh")["provenance"],
        &inherited["provenance"],
        "provenance",
    );
    for (args, dry_run) in [
        (
            vec!["--dry-run", "source", "refresh", team.id.as_str()],
            true,
        ),
        (vec!["source", "refresh", team.id.as_str()], false),
    ] {
        let value = success(&env, &args, "source refresh");
        assert_eq!(value["dry_run"], dry_run);
        assert_eq!(value["source"]["commit"], commit.as_str());
        assert_eq!(value["provenance"]["commit"], commit.as_str());
        assert_eq!(value["provenance"], value["source"]["provenance"]);
    }
    // An invalid definition does not stop the refresh; it is listed.
    team.write("servers/broken.toml", "name = ");
    let broken = team.commit("broken");
    for dry_run in [true, false] {
        let mut args = vec!["source", "refresh", team.id.as_str()];
        if dry_run {
            args.insert(0, "--dry-run");
        }
        let (code, value, err) = env.json(&args);
        assert_eq!(code, 0, "{value:#} {err}");
        check_success(&value, "source refresh");
        assert_eq!(
            value["invalid_definitions"],
            serde_json::json!([{"file": "servers/broken.toml", "rule": "toml_syntax"}]),
            "{value:#}"
        );
        assert!(err.is_empty(), "{err}");
        assert!(
            value["problems"]
                .to_string()
                .contains("1 invalid definition"),
            "{value:#}"
        );
        assert_eq!(value["source"]["commit"], broken.as_str());
    }
    let (code, value, err) = env.json(&["source", "refresh", "local"]);
    assert_eq!(code, 0, "{value:#} {err}");
    check_success(&value, "source refresh (directory)");
    assert!(err.is_empty(), "{err}");
    assert!(
        value["problems"].to_string().contains("nothing to refresh"),
        "{value:#}"
    );
    // An inherited source is removed through Dalo, not `dalo mcp`.
    let (code, value, _) = env.json(&["source", "remove", team.id.as_str()]);
    assert_eq!(code, 1, "{value:#}");
    assert_shape(example("error"), &value, "error");
    assert_eq!(common::error_code(&value), "source_id_reserved");
}

/// Checks a run that failed with `code` but prints its report (a blocked
/// approval), and the report's shape.
fn check_with_error(value: &Value, name: &str, code: &str) {
    check_report(value);
    assert_eq!(error_problem(value)["reason"], code);
    assert_shape(example(name), &fields(value), name);
}

#[test]
fn approval_should_document_match_the_contract() {
    let env = TestEnv::new().with_git();
    let team = env.team("personal");
    team.write(
        "servers/github.toml",
        "name = \"github\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"gh-mcp@1.0.0\"]\n",
    );
    team.write("servers/fetch.toml", stdio("fetch", "uvx"));
    team.write("servers/broken.toml", "name = ");
    team.commit("first");
    success(&env, &["select", "github"], "select");
    let value = success(&env, &["resolve"], "resolve");
    assert_eq!(value["servers"][0]["reason"], "pending_approval");

    let value = success(&env, &["--dry-run", "approve", "github"], "approve");
    let hash = value["definition_hash"].as_str().unwrap().to_owned();
    success(&env, &["approve", "github", "--expect", &hash], "approve");
    let (code, value, _) = env.json(&["--dry-run", "approve", "broken"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve", "approval_blocked");
    assert!(value["problem"].is_object());
    let (code, value, _) = env.json(&["--dry-run", "approve", "fetch"]);
    assert_eq!(code, 1);
    check_with_error(&value, "approve", "approval_blocked");
    let fetch = value["definition_hash"].as_str().unwrap().to_owned();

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
        success(&env, &args, "accept-risk");
    }
    for args in [
        vec!["--dry-run", "select", "--all-from", team.id.as_str()],
        vec!["select", "--all-from", team.id.as_str()],
    ] {
        success(&env, &args, "select --all-from");
    }
    team.write("servers/github.toml", stdio("github", "npx"));
    team.write("servers/linear.toml", stdio("linear", "npx"));
    team.remove("servers/broken.toml");
    team.commit("second");
    success(&env, &["resolve"], "resolve");
    for args in [
        vec!["--dry-run", "revoke", "fetch"],
        vec!["revoke", "fetch"],
    ] {
        success(&env, &args, "revoke");
    }
    success(&env, &["resolve"], "resolve");
    for (args, code) in [
        (vec!["approve", "github"], "expect_required"),
        (
            vec![
                "accept-risk",
                "fetch",
                "--reason",
                "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            ],
            "reason_invalid",
        ),
        (
            vec!["approve", "nobody", "--expect", "x"],
            "approval_not_needed",
        ),
    ] {
        let (_, value, _) = env.json(&args);
        assert_shape(example("error"), &value, "error");
        assert_eq!(common::error_code(&value), code);
    }
    // A removed team source leaves orphaned approvals: a documented problem
    // in `resolve` and an `approvals` warning in `doctor`.
    env.dalo()
        .args(["source", "remove", "personal"])
        .assert()
        .success();
    let value = success(&env, &["resolve"], "resolve");
    let orphaned: Vec<&Value> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "orphaned_approval")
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
        assert_eq!(problem["source"], team.id.as_str());
    }
    let value = success(&env, &["doctor"], "doctor");
    let approvals: Vec<&Value> = value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "approvals")
        .collect();
    assert!(
        approvals
            .iter()
            .all(|check| check["code"] == "orphaned_approval"),
        "{approvals:?}"
    );
    assert_eq!(approvals.len(), 2, "{approvals:?}");
}

/// The approval documents with a Codex tool approval policy: the policy in
/// the approval view, and hashes dropped by the rollback guard.
#[test]
fn approval_policy_should_document_match_the_contract() {
    let env = TestEnv::new().with_git();
    let team = env.team("personal");
    let web = |tools: &str| {
        format!(
            "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"web-mcp@1.0.0\"]\n\
             [harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n{tools}"
        )
    };
    let tool = |name: &str| format!("[harness.codex.tools.{name}]\napproval_mode = \"approve\"\n");
    team.write(
        "servers/web.toml",
        web(&format!("{}{}", tool("search"), tool("web_fetch"))),
    );
    team.commit("first");
    let value = success(&env, &["--dry-run", "approve", "web"], "approve");
    assert!(value["view"]["approval_policy"].is_object());
    let hash = value["definition_hash"].as_str().unwrap().to_owned();
    success(&env, &["approve", "web", "--expect", &hash], "approve");

    team.write("servers/web.toml", web(&tool("web_fetch")));
    team.commit("narrow");
    let value = success(&env, &["--dry-run", "approve", "web"], "approve");
    assert!(value["view"]["approval_policy"].is_object());
    assert!(value["dropped_hashes"][0].is_object());
    let hash = value["definition_hash"].as_str().unwrap().to_owned();
    let value = success(&env, &["approve", "web", "--expect", &hash], "approve");
    assert_eq!(value["dropped_hashes"][0]["reason"], "broader_approve");
}
