#[path = "codex_local_policy_support.rs"]
mod support;

use serde_json::{Value, json};
use std::fs;
use support::*;

#[test]
fn adoption_keeps_all_modes_exact_names_empty_tables_and_both_transports_local() {
    for transport in [
        "command = \"pol-mcp\"\n",
        "url = \"https://example.test/mcp\"\n",
    ] {
        for default in [
            None,
            Some("auto"),
            Some("prompt"),
            Some("writes"),
            Some("approve"),
        ] {
            let env = setup();
            let policy = default
                .map(|mode| format!("default_tools_approval_mode = \"{mode}\"\n"))
                .unwrap_or_default();
            let source = format!(
                "model = \"keep\"\n\n[mcp_servers.pol]\n{transport}{policy}\n[mcp_servers.pol.tools.auto]\napproval_mode = \"auto\"\n\n[mcp_servers.pol.tools.prompt]\napproval_mode = \"prompt\"\n\n[mcp_servers.pol.tools.writes]\napproval_mode = \"writes\"\n\n[mcp_servers.pol.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n[mcp_servers.pol.tools.empty]\n\n[mcp_servers.unmanaged]\ncommand = \"keep\"\n"
            );
            fs::write(env.codex_config(), &source).unwrap();
            let claude = fs::read(env.claude_config()).unwrap();
            let preview = ok(&env, &["adopt", "codex:user:pol", "--local-policy"]);
            let server = &preview["data"]["servers"][0];
            assert_eq!(
                server["definition"]["policy_ownership"], "local",
                "{preview:#}"
            );
            assert_eq!(server["definition"]["approval_policy"], Value::Null);
            assert_eq!(server["entries"][0]["changed"], json!([]));
            let observation = &server["entries"][0]["before"]["local_policy"];
            assert_observation(observation, default.unwrap_or("auto"), default.is_none());
            let empty = observation["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["tool"] == "empty")
                .unwrap();
            assert_eq!(empty["explicit_mode"], Value::Null);
            assert_eq!(empty["layer_mode"], default.unwrap_or("auto"));
            assert_eq!(
                empty["inherited_from"],
                if default.is_some() {
                    "server-default"
                } else {
                    "codex-default"
                }
            );
            assert_eq!(
                server["entries"][0]["before"]["local_policy"],
                server["entries"][0]["after"]["local_policy"]
            );

            let applied = adopt(&env, "pol", true);
            assert_eq!(
                applied["data"]["written"]["selections"],
                json!(["pol"]),
                "{applied:#}"
            );
            assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), source);
            let desired = toml(&definition(&env, "pol"));
            assert_eq!(
                desired["harness"]["codex"],
                json!({"approval_policy": "local"})
            );
            let managed = record(&env, "pol");
            assert_local(&managed);
            assert!(!state(&env).contains("default_tools_approval_mode"));
            assert!(!state(&env).contains("approval_mode"));
            assert_eq!(
                entry(&sync_codex(&env, &[]), "pol")["operation"],
                "unchanged"
            );
            assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), source);
            assert_eq!(fs::read(env.claude_config()).unwrap(), claude);
        }
    }
}

fn assert_observation(observation: &Value, default: &str, inherited: bool) {
    assert_eq!(observation["scope"], "user", "{observation:#}");
    assert_eq!(observation["machine_local"], true);
    assert_eq!(observation["globally_effective"], false);
    assert_eq!(observation["applied_to_claude"], false);
    assert_eq!(observation["validated"], true);
    assert_eq!(observation["layer_default"], default);
    assert_eq!(observation["default_inherited"], inherited);
}

#[test]
fn policy_add_change_and_removal_survive_connection_updates_and_second_sync() {
    let policies = [
        "default_tools_approval_mode = \"writes\"\n\n[mcp_servers.pol.tools.\"a.b\"]\napproval_mode = \"prompt\"\n\n[mcp_servers.pol.tools.added]\napproval_mode = \"approve\"\n\n[mcp_servers.pol.tools.inherited]\n",
        "default_tools_approval_mode = \"prompt\"\n\n[mcp_servers.pol.tools.\"a.b\"]\n\n[mcp_servers.pol.tools.inherited]\n",
        "[mcp_servers.pol.tools]\n",
        "",
    ];
    for policy in policies {
        let env = setup();
        adopt(&env, "pol", true);
        let adopted = record(&env, "pol");
        fs::write(
            env.codex_config(),
            format!("[mcp_servers.pol]\ncommand = \"pol-mcp\"\nargs = [\"--stdio\"]\n{policy}"),
        )
        .unwrap();
        let edited = native(&env, "pol");
        let observed = sync_codex(&env, &[]);
        assert_eq!(
            entry(&observed, "pol")["operation"],
            "unchanged",
            "{observed:#}"
        );
        assert_eq!(
            record(&env, "pol"),
            adopted,
            "policy-only sync must not promote connection state"
        );
        update_connection(&env, "pol");
        let before = snapshot(env.root());
        let dry = ok(&env, &["--dry-run", "sync", "--harness", "codex"]);
        assert_eq!(entry(&dry, "pol")["operation"], "update");
        assert_eq!(snapshot(env.root()), before);
        let synced = sync_codex(&env, &[]);
        assert_eq!(entry(&synced, "pol")["operation"], "update");
        assert_eq!(
            entry(&synced, "pol")["approval_policy_changes"],
            Value::Null
        );
        let mut expected = edited;
        expected["command"] = json!("pol-mcp-v2");
        assert_eq!(native(&env, "pol"), expected, "{policy}");
        assert_local(&record(&env, "pol"));
        let written = fs::read(env.codex_config()).unwrap();
        assert_eq!(
            entry(&sync_codex(&env, &[]), "pol")["operation"],
            "unchanged"
        );
        assert_eq!(fs::read(env.codex_config()).unwrap(), written);
    }
}

#[test]
fn http_connection_updates_preserve_native_policy_and_empty_inheriting_tools() {
    let env = setup();
    fs::write(env.codex_config(), "[mcp_servers.pol]\nurl = \"https://example.test/v1/mcp\"\ndefault_tools_approval_mode = \"prompt\"\n\n[mcp_servers.pol.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n[mcp_servers.pol.tools.inherited]\n").unwrap();
    adopt(&env, "pol", true);
    let edited = fs::read_to_string(env.codex_config())
        .unwrap()
        .replace("approval_mode = \"approve\"", "approval_mode = \"writes\"");
    fs::write(env.codex_config(), edited).unwrap();
    let mut expected = native(&env, "pol");
    expected["url"] = json!("https://example.test/v2/mcp");
    env.write_local(
        "pol",
        &definition(&env, "pol").replace("/v1/mcp", "/v2/mcp"),
    );
    assert_eq!(entry(&sync_codex(&env, &[]), "pol")["operation"], "update");
    assert_eq!(native(&env, "pol"), expected);
    assert_eq!(
        entry(&sync_codex(&env, &[]), "pol")["operation"],
        "unchanged"
    );
}

#[test]
fn mixed_connection_and_policy_drift_requires_takeover_without_policy_loss() {
    let env = setup();
    adopt(&env, "pol", true);
    update_connection(&env, "pol");
    let edited = NATIVE
        .replace("pol-mcp", "outside-mcp")
        .replace("\"approve\"", "\"writes\"");
    fs::write(env.codex_config(), &edited).unwrap();
    let before = record(&env, "pol");
    let (code, value, _) = env.json(&["sync", "--harness", "codex"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(entry(&value, "pol")["operation"], "drift");
    assert!(
        entry(&value, "pol")["notice"]
            .as_str()
            .unwrap()
            .contains("connection")
    );
    assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), edited);
    assert_eq!(record(&env, "pol"), before);
    let applied = ok(&env, &["sync", "--harness", "codex", "--take-over", "pol"]);
    assert_eq!(entry(&applied, "pol")["operation"], "update");
    assert_eq!(native(&env, "pol")["command"], "pol-mcp-v2");
    assert_eq!(
        native(&env, "pol")["tools"]["a.b"]["approval_mode"],
        "writes"
    );
    assert_eq!(
        entry(&sync_codex(&env, &[]), "pol")["operation"],
        "unchanged"
    );
}

#[test]
fn adoption_preview_binds_policy_values_absence_and_empty_tool_tables() {
    for changed in [
        NATIVE.replace("\"approve\"", "\"auto\""),
        NATIVE.replace("default_tools_approval_mode = \"prompt\"\n", ""),
        NATIVE.replace("[mcp_servers.pol.tools.inherited]\n", ""),
        format!("{NATIVE}\n[mcp_servers.pol.tools.added]\n"),
        NATIVE.replace("pol-mcp", "changedalo-mcp"),
    ] {
        let env = setup();
        let before = snapshot(env.root());
        let preview = ok(&env, &["adopt", "codex:user:pol", "--local-policy"]);
        assert_eq!(snapshot(env.root()), before);
        let expected = format!(
            "--expect=codex:user:pol={}",
            preview["data"]["servers"][0]["entries"][0]["display_hash"]
                .as_str()
                .unwrap()
        );
        fs::write(env.codex_config(), &changed).unwrap();
        let before = snapshot(env.root());
        let (code, value, _) = env.json(&[
            "adopt",
            "codex:user:pol",
            "--local-policy",
            "--apply",
            &expected,
        ]);
        assert_eq!(code, 3, "{value:#}");
        assert_eq!(value["error"]["code"], "adopt-entry-changed");
        assert_eq!(snapshot(env.root()), before);
    }
}

#[test]
fn adoption_dry_run_and_retry_preserve_the_local_option() {
    let env = setup();
    let before = snapshot(env.root());
    let preview = ok(
        &env,
        &[
            "--dry-run",
            "adopt",
            "codex:user:pol",
            "--local-policy",
            "--apply",
        ],
    );
    assert_eq!(preview["data"]["apply"], false);
    assert_eq!(
        preview["data"]["servers"][0]["definition"]["policy_ownership"],
        "local"
    );
    assert_eq!(snapshot(env.root()), before);
    let (code, text, _) = env.text(&["adopt", "codex:user:pol", "--local-policy"]);
    assert_eq!(code, 0, "{text}");
    for disclosure in ["machine-local", "user", "Claude Code"] {
        assert!(text.contains(disclosure), "missing {disclosure}: {text}");
    }
    let (code, missing, _) = env.json(&["adopt", "codex:user:pol", "--local-policy", "--apply"]);
    assert_ne!(code, 0, "{missing:#}");
    let (code, partial, _) = env.json(&[
        "adopt",
        "codex:user:pol",
        "codex:user:missing",
        "--local-policy",
    ]);
    assert_eq!(code, 1, "{partial:#}");
    assert_eq!(
        partial["data"]["retry"]["entries"],
        json!(["codex:user:pol"])
    );
    assert!(
        partial["data"]["retry"]["argv"]
            .as_array()
            .unwrap()
            .contains(&json!("--local-policy")),
        "{partial:#}"
    );
    assert_eq!(snapshot(env.root()), before);
}

#[test]
fn local_project_adoption_refuses_restrictive_and_permissive_policy_without_promotion() {
    for mode in ["prompt", "approve"] {
        for promote in [false, true] {
            let env = setup();
            fs::create_dir_all(env.work().join(".git")).unwrap();
            fs::create_dir_all(env.work().join(".codex")).unwrap();
            fs::write(env.work().join(".codex/config.toml"), format!("[mcp_servers.proj]\ncommand = \"proj-mcp\"\ndefault_tools_approval_mode = \"{mode}\"\n\n[mcp_servers.proj.tools.web]\napproval_mode = \"{mode}\"\n")).unwrap();
            fs::write(
                env.codex_config(),
                format!(
                    "[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
                    env.work().display()
                ),
            )
            .unwrap();
            let before = snapshot(env.root());
            let mut args = vec!["adopt", "codex:project:proj", "--local-policy"];
            if promote {
                args.push("--to-user-scope");
            }
            let (code, value, _) = env.json(&args);
            assert_eq!(code, 1, "{value:#}");
            let refusal = value["data"]["servers"][0]["refusals"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| {
                    r["reason"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("local-policy-user-scope-only")
                })
                .unwrap_or_else(|| panic!("{value:#}"));
            assert_eq!(refusal["entry"], "codex:project:proj");
            assert_eq!(refusal["field"], "harness.codex.approval_policy");
            args.push("--apply");
            assert_ne!(env.json(&args).0, 0);
            assert_eq!(snapshot(env.root()), before);
        }
    }
}

#[test]
fn invalid_nested_policy_is_refused_redacted_and_never_excluded_from_sync_drift() {
    for policy in [
        "default_tools_approval_mode = \"ghp_CANARY012345678901234567890123456789\"\n",
        "tools = \"CANARY\"\n",
        "[mcp_servers.pol.tools.web]\napproval_mode = \"prompt\"\noutput_token_limit = \"CANARY\"\n",
        "[mcp_servers.pol.tools.web]\napproval_mode = \"prompt\"\ncredentials = { token = \"CANARY\" }\n",
        "[mcp_servers.pol.tools.\"CANARY tool\"]\napproval_mode = \"approve\"\n",
        "[mcp_servers.pol.tools.web]\napproval_mode = 123\n",
    ] {
        for owned in [false, true] {
            let env = setup();
            if owned {
                adopt(&env, "pol", true);
                update_connection(&env, "pol");
            }
            fs::write(
                env.codex_config(),
                format!("[mcp_servers.pol]\ncommand = \"pol-mcp\"\nargs = [\"--stdio\"]\n{policy}"),
            )
            .unwrap();
            let before = snapshot(env.root());
            for args in [
                &["inventory"][..],
                &["adopt", "codex:user:pol", "--local-policy"],
                &["sync", "--harness", "codex", "--take-over", "pol"],
            ] {
                if !owned && args[0] == "sync" {
                    continue;
                }
                let (code, value, stderr) = env.json(args);
                assert!(
                    !format!("{value}{stderr}").contains("CANARY"),
                    "{args:?}: {value:#}"
                );
                if args[0] == "adopt" || args[0] == "sync" {
                    assert_ne!(code, 0, "{value:#}");
                }
                if args[0] == "sync" {
                    assert_eq!(entry(&value, "pol")["operation"], "blocked");
                }
                let (_, text, stderr) = env.text(args);
                assert!(
                    !format!("{text}{stderr}").contains("CANARY"),
                    "{args:?}: {text}"
                );
            }
            assert_eq!(snapshot(env.root()), before);
        }
    }
}

#[test]
fn inventory_status_and_sync_observe_user_layer_inheritance_without_global_claims() {
    let env = setup();
    adopt(&env, "pol", true);
    for command in ["inventory", "status", "sync"] {
        let value = ok(&env, &[command, "--harness", "codex"]);
        let item = if command == "inventory" {
            &value["data"]["harnesses"][0]["scopes"][0]["entries"][0]["view"]
        } else {
            entry(&value, "pol")
        };
        assert_eq!(item["policy_ownership"], "local", "{value:#}");
        assert_observation(&item["local_policy"], "prompt", false);
        let inherited = item["local_policy"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["tool"] == "inherited")
            .unwrap();
        assert_eq!(inherited["explicit_mode"], Value::Null);
        assert_eq!(inherited["layer_mode"], "prompt");
        assert_eq!(inherited["inherited_from"], "server-default");
        let (code, text, _) = env.text(&[command, "--harness", "codex"]);
        assert_eq!(code, 0, "{text}");
        for disclosure in [
            "local",
            "machine-local",
            "not globally effective",
            "project",
            "Claude Code",
        ] {
            assert!(
                text.contains(disclosure),
                "{command} missing {disclosure}: {text}"
            );
        }
    }
}
