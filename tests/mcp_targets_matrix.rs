//! Target, adoption and release regressions for Dalo MCP.
//! All behavior runs through the public CLI; persistence assertions use V2 TOML.
#[path = "mcp/common/mod.rs"]
mod common;

use common::targets::{add, setup};
use common::{TestEnv, ok as json_ok, snapshot};
use serde_json::Value;
use std::fs;

// Inspect the persisted contract without exposing the private MCP implementation.
fn document(env: &TestEnv, name: &str) -> toml::Value {
    let path = env.default_store().join(name);
    let text = fs::read_to_string(path).unwrap_or_else(|error| {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        "schema_version = 2\n".to_owned()
    });
    let doc: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(doc["schema_version"].as_integer(), Some(2));
    doc
}

fn state(env: &TestEnv, id: &str) -> Vec<toml::Value> {
    document(env, "state.toml")
        .get("records")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|record| record["target"].as_str() == Some(id))
        .cloned()
        .collect()
}

fn selections(env: &TestEnv, id: &str) -> Vec<String> {
    document(env, "config.toml")
        .get("selections")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|selection| {
            selection["targets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|target| target.as_str() == Some(id))
        })
        .map(|selection| selection["server"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn target_adoption_expectations_should_bind_the_resolved_project_file_and_layer() {
    let env = setup();
    let root = add(&env, "work", "codex");
    let repo_a = env.root().join("repo-a");
    let repo_b = env.root().join("repo-b");
    let nested = repo_a.join("nested");
    let native = "[mcp_servers.projected]\ncommand = \"node\"\nargs = [\"projected.js\"]\n";
    for repo in [&repo_a, &repo_b] {
        fs::create_dir_all(repo.join(".git")).unwrap();
    }
    for directory in [&repo_a, &repo_b, &nested] {
        fs::create_dir_all(directory.join(".codex")).unwrap();
        fs::write(directory.join(".codex/config.toml"), native).unwrap();
    }
    fs::write(
        root.join("config.toml"),
        format!(
            "[projects.\"{}\"]\ntrust_level = \"trusted\"\n[projects.\"{}\"]\ntrust_level = \"trusted\"\n",
            repo_a.display(),
            repo_b.display()
        ),
    )
    .unwrap();
    let args = [
        "adopt",
        "work@codex:project:projected",
        "--target",
        "work",
        "--to-user-scope",
    ];
    let (code, preview, err) = env.json_in(&repo_a, &args);
    assert_eq!(code, 0, "{preview:#}\n{err}");
    let applied_args = adoption_apply_args(&args, &preview);
    let reviewed_hash = &preview["targets"][0]["data"]["servers"][0]["entries"][0]["display_hash"];
    let before = snapshot(env.root());
    for directory in [&repo_b, &nested] {
        let (code, changed_preview, err) = env.json_in(directory, &args);
        assert_eq!(code, 0, "{changed_preview:#}\n{err}");
        let origin = &changed_preview["targets"][0]["data"]["servers"][0]["entries"][0];
        assert_eq!(
            origin["file"],
            directory.join(".codex/config.toml").to_str().unwrap()
        );
        assert_ne!(reviewed_hash, &origin["display_hash"]);
        env.cmd_in(directory).args(&applied_args).assert().code(3);
        assert_eq!(before, snapshot(env.root()));
    }
    env.cmd_in(&repo_a).args(applied_args).assert().success();
    assert_eq!(state(&env, "work").len(), 1);
}

#[test]
fn mcp_targets_should_select_sync_and_filter_four_roots_independently() {
    let env = setup();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    let mut roots = Vec::new();
    for (id, harness) in [
        ("claude-a", "claude"),
        ("claude-b", "claude"),
        ("codex-a", "codex"),
        ("codex-b", "codex"),
    ] {
        let root = add(&env, id, harness);
        fs::write(root.join("credential-canary"), "DALO_TEST_PRIVATE_SESSION").unwrap();
        assert!(state(&env, id).is_empty());
        let before = fs::read(env.default_store().join("config.toml")).unwrap();
        json_ok(&env, &["resolve", "--target", id]);
        assert_eq!(
            before,
            fs::read(env.default_store().join("config.toml")).unwrap()
        );
        env.cmd()
            .args(["select", "one", "--target", id])
            .assert()
            .success();
        roots.push((id, harness, root));
    }
    let preview = snapshot(env.root());
    json_ok(&env, &["sync", "--all-targets", "--dry-run"]);
    assert_eq!(snapshot(env.root()), preview);
    let result = json_ok(&env, &["sync", "--all-targets"]);
    assert_eq!(result["targets"].as_array().unwrap().len(), 6);
    for (id, harness, root) in &roots {
        let file = root.join(if *harness == "claude" {
            ".claude.json"
        } else {
            "config.toml"
        });
        assert!(fs::read_to_string(file).unwrap().contains("one"));
        assert_eq!(state(&env, id).len(), 1);
        assert_eq!(
            fs::read_to_string(root.join("credential-canary")).unwrap(),
            "DALO_TEST_PRIVATE_SESSION"
        );
    }
    let before = fs::read(env.default_store().join("state.toml")).unwrap();
    let result = json_ok(&env, &["sync", "--all-targets"]);
    assert!(!result.to_string().contains("DALO_TEST_PRIVATE_SESSION"));
    assert_eq!(
        before,
        fs::read(env.default_store().join("state.toml")).unwrap()
    );
    let b = state(&env, "codex-b");
    let file_b = fs::read(roots[3].2.join("config.toml")).unwrap();
    env.cmd()
        .args(["unselect", "one", "--target", "codex-a"])
        .assert()
        .success();
    json_ok(&env, &["sync", "--target", "codex-a"]);
    assert!(state(&env, "codex-a").is_empty());
    assert_eq!(b, state(&env, "codex-b"));
    assert_eq!(file_b, fs::read(roots[3].2.join("config.toml")).unwrap());
}

#[test]
fn source_registration_changes_should_preserve_target_pins() {
    let env = setup();
    let register = |name: &str, priority: &str| {
        let path = env.source_dir(name);
        fs::write(path.join("servers/one.toml"), common::targets::SERVER).unwrap();
        json_ok(
            &env,
            &[
                "source",
                "add",
                path.to_str().unwrap(),
                "--id",
                name,
                "--priority",
                priority,
            ],
        );
    };

    register("team-a", "10");
    register("team-b", "20");
    for (target, source) in [("default-claude", "team-a"), ("default-codex", "team-b")] {
        json_ok(
            &env,
            &["select", "one", "--source", source, "--target", target],
        );
    }
    let before = document(&env, "config.toml");
    let selections = &before["selections"];
    assert_eq!(selections.as_array().unwrap().len(), 2);

    register("extra", "30");
    let added = document(&env, "config.toml");
    assert_eq!(added["sources"].as_array().unwrap().len(), 3);
    assert_eq!(&added["selections"], selections);

    json_ok(&env, &["source", "remove", "extra"]);
    assert_eq!(document(&env, "config.toml"), before);
}

#[test]
fn default_sync_should_keep_each_targets_source_pin_when_saving_a_new_pin() {
    let env = setup().with_git();
    let claude_bin = env.fake_claude_dir();
    let git_bin = env.git_bin();
    let env = env.with_path(&[claude_bin, git_bin]);
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();

    let team_a = env.team("team-a");
    let team_b = env.team("team-b");
    // Selecting this server before it exists makes the sync persist a new
    // pin, forcing it to rewrite config.toml as well as both client files.
    json_ok(&env, &["select", "late"]);
    for (team, target, script) in [
        (&team_a, "default-claude", "claude-server.js"),
        (&team_b, "default-codex", "codex-server.js"),
    ] {
        team.write(
            "servers/shared.toml",
            format!("name = \"shared\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\nargs = [\"{script}\"]\n"),
        );
        team.commit("offer shared");
        json_ok(
            &env,
            &["select", "shared", "--source", &team.id, "--target", target],
        );
        let preview = json_ok(
            &env,
            &["approve", "shared", "--source", &team.id, "--dry-run"],
        );
        let hash = preview["definition_hash"].as_str().unwrap();
        json_ok(
            &env,
            &["approve", "shared", "--source", &team.id, "--expect", hash],
        );
    }
    team_b.write(
        "servers/late.toml",
        "name = \"late\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\n",
    );
    team_b.commit("offer late");

    let before = snapshot(env.root());
    let preview = json_ok(&env, &["sync", "--dry-run"]);
    assert!(preview["harnesses"].is_array(), "{preview:#}");
    assert_eq!(snapshot(env.root()), before);
    let applied = json_ok(&env, &["sync"]);
    assert!(applied["harnesses"].is_array(), "{applied:#}");

    let claude = fs::read_to_string(env.claude_config()).unwrap();
    let codex = fs::read_to_string(env.codex_config()).unwrap();
    assert!(claude.contains("claude-server.js"), "{claude}");
    assert!(!claude.contains("codex-server.js"), "{claude}");
    assert!(codex.contains("codex-server.js"), "{codex}");
    assert!(!codex.contains("claude-server.js"), "{codex}");

    let config = document(&env, "config.toml");
    let selected_source = |server: &str, target: &str| {
        config["selections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| {
                row["server"].as_str() == Some(server)
                    && row["targets"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|id| id.as_str() == Some(target))
            })
            .and_then(|row| row.get("source"))
            .and_then(toml::Value::as_str)
    };
    for (target, source) in [
        ("default-claude", &team_a.id),
        ("default-codex", &team_b.id),
    ] {
        assert_eq!(selected_source("shared", target), Some(source.as_str()));
        assert_eq!(selected_source("late", target), Some(team_b.id.as_str()));
        let records = state(&env, target);
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0]["source"].as_str(), Some(source.as_str()));
    }
}

#[test]
fn removal_should_require_releasing_records_and_selections_and_preserve_profile() {
    let env = setup();
    let root = add(&env, "work", "codex");
    fs::write(root.join("credentials"), "DALO_TEST_PRIVATE_SESSION").unwrap();
    env.cmd()
        .args(["select", "one", "--target", "work"])
        .assert()
        .success();
    json_ok(&env, &["sync", "--target", "work"]);
    env.cmd()
        .args(["target", "remove", "work"])
        .assert()
        .code(1);
    env.cmd()
        .args(["uninstall", "--purge", "--apply"])
        .assert()
        .code(1);
    let client = fs::read(root.join("config.toml")).unwrap();
    env.cmd()
        .args(["unmanage", "one", "--target", "work"])
        .assert()
        .success();
    assert_eq!(client, fs::read(root.join("config.toml")).unwrap());
    // Existing unmanage semantics release both ownership and selection.
    let before = snapshot(env.root());
    let preview = json_ok(&env, &["target", "remove", "work", "--dry-run"]);
    assert_eq!(preview["affected_target"]["target"], "work");
    assert_eq!(
        preview["affected_target"]["file"],
        root.join("config.toml").to_str().unwrap()
    );
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args(["target", "remove", "work"])
        .assert()
        .success();
    assert_eq!(client, fs::read(root.join("config.toml")).unwrap());
    assert_eq!(
        fs::read_to_string(root.join("credentials")).unwrap(),
        "DALO_TEST_PRIVATE_SESSION"
    );
}

#[test]
fn path_change_should_reserve_old_file_until_explicit_release() {
    let env = setup();
    let old = add(&env, "a", "codex");
    let new = env.root().join("new");
    fs::create_dir(&new).unwrap();
    fs::write(new.join("config.toml"), "").unwrap();
    env.cmd()
        .args(["select", "one", "--target", "a"])
        .assert()
        .success();
    json_ok(&env, &["sync", "--target", "a"]);
    let client = fs::read(old.join("config.toml")).unwrap();
    env.cmd()
        .args(["target", "set-path", "a", "--config-dir"])
        .arg(&new)
        .arg("--relocate")
        .assert()
        .success();
    let before = snapshot(env.root());
    env.cmd()
        .args(["target", "add", "b", "--harness", "codex", "--config-dir"])
        .arg(&old)
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args(["unmanage", "one", "--target", "a"])
        .assert()
        .success();
    env.cmd()
        .args(["target", "add", "b", "--harness", "codex", "--config-dir"])
        .arg(&old)
        .assert()
        .success();
    assert_eq!(client, fs::read(old.join("config.toml")).unwrap());
}

#[test]
fn invalid_peer_client_should_not_stop_healthy_target_and_named_env_is_pinned() {
    let env = setup();
    let a = add(&env, "a", "codex");
    let b = add(&env, "b", "codex");
    for id in ["a", "b"] {
        env.cmd()
            .args(["select", "one", "--target", id])
            .assert()
            .success();
    }
    fs::write(a.join("config.toml"), "not valid = [[").unwrap();
    let output = env
        .cmd()
        .env("CODEX_HOME", env.root().join("redirect"))
        .args(["sync", "--target", "a", "--target", "b", "--json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        fs::read_to_string(b.join("config.toml"))
            .unwrap()
            .contains("one")
    );
    assert!(!env.root().join("redirect").exists());
    assert!(state(&env, "a").is_empty());
    assert_eq!(state(&env, "b").len(), 1);
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["targets"][0]["target"], "a");
    assert!(!result["targets"][0]["error"].is_null());
}

#[test]
fn mcp_targets_matrix_should_cover_profile_probes_and_claude_writes_use_each_selected_root() {
    let env = setup();
    env.write_local(
        "one",
        "name = \"one\"\n[transport]\ntype = \"http\"\nurl = \"https://mcp.example.com/mcp\"\n",
    );
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let env = env.with_path(&[claude, codex]);
    let mut roots = Vec::new();
    for (id, h) in [
        ("ca", "claude"),
        ("cb", "claude"),
        ("xa", "codex"),
        ("xb", "codex"),
    ] {
        let root = add(&env, id, h);
        env.cmd()
            .args(["select", "one", "--target", id])
            .assert()
            .success();
        roots.push((id, h, root));
    }
    json_ok(&env, &["sync", "--all-targets"]);
    let (_, result, stderr) = env.json(&["status", "--all-targets", "--auth"]);
    assert!(!result.to_string().contains(common::CANARY));
    assert!(!stderr.contains(common::CANARY));
    let (_, result, stderr) = env.json(&["doctor", "--all-targets", "--auth"]);
    assert!(!result.to_string().contains(common::CANARY));
    assert!(!stderr.contains(common::CANARY));
    let calls = fs::read_to_string(env.root().join("fake-claude.log")).unwrap();
    for (_, h, root) in roots {
        if h == "claude" {
            let calls: Vec<Value> = calls
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .filter(|call: &Value| call["config_dir"] == root.to_str().unwrap())
                .collect();
            assert!(calls.iter().any(|call| {
                call["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a == "add-json")
            }));
            assert!(
                calls.iter().any(|call| call["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a == "get"))
            );
            assert!(
                calls
                    .iter()
                    .all(|call| call["cwd"] != env.root().join("work").to_str().unwrap())
            );
        } else {
            let log = fs::read_to_string(root.join("fake-codex.log")).unwrap();
            assert!(log.contains("called: mcp list --json"), "{log}");
            // The fake rejects every argument vector but the two dalo-mcp
            // may run.
            assert!(!log.contains("unexpected:"), "{log}");
        }
    }
}

#[test]
fn adoption_expectations_should_not_cross_targets_or_explicit_origins() {
    let env = setup();
    let a = add(&env, "a", "codex");
    let b = add(&env, "b", "codex");
    let native = "[mcp_servers.external]\ncommand = \"node\"\nargs = [\"external.js\"]\n";
    for root in [&a, &b] {
        fs::write(root.join("config.toml"), native).unwrap();
    }
    let preview_a = json_ok(&env, &["adopt", "a@codex:user:external", "--target", "a"]);
    let preview_b = json_ok(&env, &["adopt", "b@codex:user:external", "--target", "b"]);
    let hash_a = preview_a["targets"][0]["data"]["servers"][0]["entries"][0]["display_hash"]
        .as_str()
        .unwrap();
    let hash_b = preview_b["targets"][0]["data"]["servers"][0]["entries"][0]["display_hash"]
        .as_str()
        .unwrap();
    assert_ne!(hash_a, hash_b);
    let before = snapshot(env.root());
    env.cmd()
        .args([
            "adopt",
            "b@codex:user:external",
            "--target",
            "b",
            "--apply",
            "--expect",
        ])
        .arg(format!("b@codex:user:external={hash_a}"))
        .assert()
        .code(3);
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args([
            "adopt",
            "a@codex:user:external",
            "--target",
            "b",
            "--apply",
            "--expect",
        ])
        .arg(format!("a@codex:user:external={hash_a}"))
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args([
            "adopt",
            "codex:user:external",
            "--target",
            "a",
            "--target",
            "b",
        ])
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args([
            "adopt",
            "b@codex:user:external",
            "--target",
            "b",
            "--apply",
            "--expect",
        ])
        .arg(format!("b@codex:user:external={hash_b}"))
        .assert()
        .success();
    assert!(state(&env, "a").is_empty());
    assert_eq!(state(&env, "b").len(), 1);
    assert_eq!(fs::read_to_string(a.join("config.toml")).unwrap(), native);
}

fn adoption_apply_args(args: &[&str], preview: &Value) -> Vec<String> {
    let mut args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
    args.push("--apply".to_owned());
    for target in preview["targets"].as_array().unwrap() {
        for server in target["data"]["servers"].as_array().unwrap() {
            for entry in server["entries"].as_array().unwrap() {
                args.push("--expect".to_owned());
                args.push(format!(
                    "{}={}",
                    entry["entry"].as_str().unwrap(),
                    entry["display_hash"].as_str().unwrap()
                ));
            }
        }
    }
    args
}

#[test]
fn joint_adoption_should_share_one_definition_and_isolate_other_selections_and_record() {
    let env = setup();
    let root_a = add(&env, "a", "codex");
    let root_b = add(&env, "b", "codex");
    let other = add(&env, "other", "codex");
    json_ok(&env, &["select", "one", "--target", "other"]);
    json_ok(&env, &["sync", "--target", "other"]);
    let other_state = state(&env, "other");
    let other_file = fs::read(other.join("config.toml")).unwrap();
    for root in [&root_a, &root_b] {
        fs::write(
            root.join("config.toml"),
            "[mcp_servers.external]\ncommand = \"node\"\nargs = [\"external.js\"]\n",
        )
        .unwrap();
    }
    let args = [
        "adopt",
        "a@codex:user:external",
        "b@codex:user:external",
        "--target",
        "a",
        "--target",
        "b",
    ];
    let before = snapshot(env.root());
    let preview = json_ok(&env, &args);
    assert_eq!(before, snapshot(env.root()));
    let groups = preview["targets"].as_array().unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0]["data"]["servers"][0]["verdict"], "duplicate");
    let applied_args = adoption_apply_args(&args, &preview);
    let mut swapped = applied_args.clone();
    let first = swapped
        .iter()
        .position(|arg| arg.starts_with("a@codex:user:external="))
        .unwrap();
    let second = swapped
        .iter()
        .position(|arg| arg.starts_with("b@codex:user:external="))
        .unwrap();
    let hash_a = swapped[first].split_once('=').unwrap().1.to_owned();
    let hash_b = swapped[second].split_once('=').unwrap().1.to_owned();
    assert_ne!(hash_a, hash_b);
    swapped[first] = format!("a@codex:user:external={hash_b}");
    swapped[second] = format!("b@codex:user:external={hash_a}");
    env.cmd().args(&swapped).assert().code(3);
    assert_eq!(before, snapshot(env.root()));
    let mut missing = applied_args.clone();
    missing.truncate(missing.len() - 2);
    env.cmd().args(&missing).assert().code(1);
    assert_eq!(before, snapshot(env.root()));
    let mut dry_run = applied_args.clone();
    dry_run.push("--dry-run".to_owned());
    env.cmd().args(&dry_run).assert().success();
    assert_eq!(before, snapshot(env.root()));
    env.cmd().args(&applied_args).assert().success();
    assert!(
        env.default_store()
            .join("local/servers/external.toml")
            .is_file()
    );
    for id in ["a", "b"] {
        let records = state(&env, id);
        assert_eq!(records.len(), 1);
        assert!(
            records
                .iter()
                .all(|record| record.get("adopted_from").is_some())
        );
    }
    assert_eq!(other_state, state(&env, "other"));
    assert_eq!(other_file, fs::read(other.join("config.toml")).unwrap());
    assert_eq!(selections(&env, "other")[0], "one");
    assert_eq!(selections(&env, "a")[0], "external");
    assert_eq!(selections(&env, "b")[0], "external");
    let before = snapshot(env.root());
    json_ok(&env, &["sync", "--target", "a", "--target", "b"]);
    assert_eq!(before, snapshot(env.root()));
}

#[test]
fn joint_adoption_all_targets_should_handle_four_roots_and_leave_empty_targets_unselected() {
    let env = setup();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    for (id, harness) in [
        ("claude-a", "claude"),
        ("claude-b", "claude"),
        ("codex-a", "codex"),
        ("codex-b", "codex"),
    ] {
        let root = add(&env, id, harness);
        let (file, native) = if harness == "codex" {
            (
                "config.toml",
                "[mcp_servers.external]\ncommand = \"node\"\nargs = [\"external.js\"]\n",
            )
        } else {
            (
                ".claude.json",
                r#"{"mcpServers":{"external":{"command":"node","args":["external.js"]}}}"#,
            )
        };
        fs::write(root.join(file), native).unwrap();
    }
    let args = [
        "adopt",
        "claude-a@claude:user:external",
        "claude-b@claude:user:external",
        "codex-a@codex:user:external",
        "codex-b@codex:user:external",
        "--all-targets",
    ];
    let before = snapshot(env.root());
    let preview = json_ok(&env, &args);
    assert_eq!(before, snapshot(env.root()));
    assert_eq!(preview["targets"].as_array().unwrap().len(), 6);
    env.cmd()
        .args(adoption_apply_args(&args, &preview))
        .assert()
        .success();
    for id in ["claude-a", "claude-b", "codex-a", "codex-b"] {
        assert_eq!(state(&env, id).len(), 1);
    }
    for id in ["default-claude", "default-codex"] {
        assert!(selections(&env, id).is_empty());
        assert!(state(&env, id).is_empty());
    }
}

#[test]
fn joint_adoption_should_refuse_ambiguous_legacy_origins_expectations_and_preference() {
    let env = setup();
    for id in ["a", "b"] {
        let root = add(&env, id, "codex");
        fs::write(
            root.join("config.toml"),
            "[mcp_servers.external]\ncommand = \"node\"\n",
        )
        .unwrap();
    }
    let hash = "a".repeat(64);
    let expectation = format!("codex:user:external={hash}");
    let cases: &[&[&str]] = &[
        &[
            "adopt",
            "codex:user:external",
            "--target",
            "a",
            "--target",
            "b",
            "--apply",
        ],
        &[
            "adopt",
            "a@codex:user:external",
            "b@codex:user:external",
            "--all-targets",
            "--apply",
            "--expect",
            &expectation,
        ],
        &[
            "adopt",
            "a@codex:user:external",
            "b@codex:user:external",
            "--target",
            "a",
            "--target",
            "b",
            "--from",
            "codex:user",
            "--apply",
        ],
        &[
            "adopt",
            "a@codex:user:external",
            "--target",
            "a",
            "--from",
            "b@codex:user",
            "--apply",
        ],
        &[
            "adopt",
            "a@codex:user:external",
            "--from",
            "a@codex:user",
            "--apply",
        ],
    ];
    let before = snapshot(env.root());
    for args in cases {
        env.cmd().args(*args).assert().code(1);
        assert_eq!(before, snapshot(env.root()), "{args:?}");
    }
}

#[test]
fn joint_adoption_preference_should_be_target_bound_and_conflict_never_partially_write() {
    let env = setup();
    for (id, command) in [("a", "node"), ("b", "python")] {
        let root = add(&env, id, "codex");
        fs::write(
            root.join("config.toml"),
            format!("[mcp_servers.external]\ncommand = \"{command}\"\n"),
        )
        .unwrap();
    }
    let args = [
        "adopt",
        "a@codex:user:external",
        "b@codex:user:external",
        "--target",
        "a",
        "--target",
        "b",
    ];
    let before = snapshot(env.root());
    let (code, conflict, _) = env.json(&args);
    assert_eq!(code, 1, "{conflict:#}");
    assert!(conflict.to_string().contains("conflict"));
    env.cmd()
        .args(adoption_apply_args(&args, &conflict))
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    let preferred: Vec<_> = args.into_iter().chain(["--from", "b@codex:user"]).collect();
    let preview = json_ok(&env, &preferred);
    assert_eq!(
        preview["targets"][0]["data"]["servers"][0]["from"],
        "b@codex:user"
    );
    assert_eq!(before, snapshot(env.root()));
    env.cmd()
        .args(adoption_apply_args(&preferred, &preview))
        .assert()
        .success();
    for id in ["a", "b"] {
        let native = fs::read_to_string(env.root().join(id).join("config.toml")).unwrap();
        assert!(native.contains("python"), "{native}");
        assert!(!native.contains("node"), "{native}");
    }
    assert!(
        fs::read_to_string(env.default_store().join("local/servers/external.toml"))
            .unwrap()
            .contains("python")
    );
}

#[test]
fn joint_adoption_shared_local_definition_should_refuse_before_other_candidate_writes() {
    let env = setup();
    let root_a = add(&env, "a", "codex");
    let root_b = add(&env, "b", "codex");
    fs::write(
        root_a.join("config.toml"),
        "[mcp_servers.external]\ncommand = \"node\"\n",
    )
    .unwrap();
    fs::write(
        root_b.join("config.toml"),
        "[mcp_servers.one]\ncommand = \"node\"\n",
    )
    .unwrap();
    let args = [
        "adopt",
        "a@codex:user:external",
        "b@codex:user:one",
        "--target",
        "a",
        "--target",
        "b",
    ];
    let before = snapshot(env.root());
    let (code, preview, _) = env.json(&args);
    assert_eq!(code, 1, "{preview:#}");
    assert!(preview.to_string().contains("local_exists"));
    env.cmd()
        .args(adoption_apply_args(&args, &preview))
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    assert!(
        !env.default_store()
            .join("local/servers/external.toml")
            .exists()
    );
}

#[test]
fn joint_adoption_conflicting_same_harness_overrides_should_require_a_qualified_preference() {
    let env = setup();
    for (id, timeout) in [("a", 10), ("b", 20)] {
        let root = add(&env, id, "codex");
        fs::write(
            root.join("config.toml"),
            format!(
                "[mcp_servers.external]\ncommand = \"node\"\nstartup_timeout_sec = {timeout}\n"
            ),
        )
        .unwrap();
    }
    let args = [
        "adopt",
        "a@codex:user:external",
        "b@codex:user:external",
        "--target",
        "a",
        "--target",
        "b",
    ];
    let before = snapshot(env.root());
    let (code, preview, _) = env.json(&args);
    assert_eq!(code, 1, "{preview:#}");
    assert_eq!(
        preview["targets"][0]["data"]["servers"][0]["verdict"],
        "conflict"
    );
    env.cmd()
        .args(adoption_apply_args(&args, &preview))
        .assert()
        .code(1);
    assert_eq!(before, snapshot(env.root()));
    let preferred: Vec<_> = args.into_iter().chain(["--from", "a@codex:user"]).collect();
    let preview = json_ok(&env, &preferred);
    env.cmd()
        .args(adoption_apply_args(&preferred, &preview))
        .assert()
        .success();
    for id in ["a", "b"] {
        let config = fs::read_to_string(env.root().join(id).join("config.toml")).unwrap();
        let config = config.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            config["mcp_servers"]["external"]["startup_timeout_sec"].as_integer(),
            Some(10)
        );
    }
}

#[test]
fn joint_adoption_should_keep_target_specific_takeover_failure_and_healthy_progress() {
    let env = setup();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    let root_a = add(&env, "a", "claude");
    let root_b = add(&env, "b", "codex");
    fs::write(
        root_a.join(".claude.json"),
        r#"{"mcpServers":{"external":{"command":"node","env":{"SAMPLE_VALUE":"sample"}}}}"#,
    )
    .unwrap();
    fs::write(root_b.join("config.toml"), "[mcp_servers.external]\ncommand = \"node\"\n[mcp_servers.external.env]\nSAMPLE_VALUE = \"sample\"\n").unwrap();
    let args = [
        "adopt",
        "a@claude:user:external",
        "b@codex:user:external",
        "--target",
        "a",
        "--target",
        "b",
        "--allow-missing-env",
    ];
    let preview = json_ok(&env, &args);
    env.claude_mode(&["fail remove external"]);
    let args = adoption_apply_args(&args, &preview);
    let (code, result, _) = env.json(&args.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(code, 4, "{result:#}");
    let groups = &result["targets"];
    assert_eq!(groups[0]["error"]["reason"], "harness_cli_failed");
    assert_eq!(
        groups[0]["data"]["servers"][0]["entries"][0]["outcome"],
        "failed"
    );
    assert_eq!(groups[1]["error"], Value::Null);
    assert_eq!(
        groups[1]["data"]["servers"][0]["entries"][0]["outcome"],
        "applied"
    );
    assert_eq!(state(&env, "a").len(), 1);
    let b_state = state(&env, "b");
    assert_eq!(b_state.len(), 1);
    env.claude_mode(&[]);
    json_ok(&env, &["sync", "--target", "a"]);
    assert_eq!(b_state, state(&env, "b"));
    let config: Value =
        serde_json::from_str(&fs::read_to_string(root_a.join(".claude.json")).unwrap()).unwrap();
    assert_eq!(
        config["mcpServers"]["external"]["env"]["SAMPLE_VALUE"],
        "${SAMPLE_VALUE:-}"
    );
}

#[test]
fn compatibility_commands_should_leave_named_owned_and_pending_records_untouched() {
    let env = setup();
    let owned_root = add(&env, "default-a", "codex");
    let pending_root = add(&env, "default-b", "codex");
    for id in ["default-a", "default-b"] {
        json_ok(&env, &["select", "one", "--target", id]);
        json_ok(&env, &["sync", "--target", id]);
    }
    // Model an interrupted add after the native write and before promotion.
    // Retain the real hashes and metadata produced by sync.
    let mut journal = document(&env, "state.toml");
    let record = journal["records"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|record| record["target"].as_str() == Some("default-b"))
        .unwrap();
    record["status"] = "pending".into();
    record
        .as_table_mut()
        .unwrap()
        .insert("op".into(), "add".into());
    fs::write(
        env.default_store().join("state.toml"),
        toml::to_string(&journal).unwrap(),
    )
    .unwrap();
    let owned = state(&env, "default-a");
    let pending = state(&env, "default-b");
    assert_eq!(pending[0]["status"].as_str(), Some("pending"));
    let before = snapshot(env.root());
    let (code, report, _) = env.json(&["unmanage", "one"]);
    assert_eq!(code, 1, "{report:#}");
    assert_eq!(common::error_code(&report), "not_managed");
    json_ok(&env, &["sync"]);
    assert_eq!(before, snapshot(env.root()));
    for id in ["default-claude", "default-codex"] {
        assert!(state(&env, id).is_empty());
    }
    json_ok(&env, &["sync", "--target", "default-a"]);
    assert_eq!(pending, state(&env, "default-b"));
    json_ok(&env, &["sync", "--target", "default-b"]);
    assert_eq!(owned, state(&env, "default-a"));
    assert_eq!(
        state(&env, "default-b")[0]["status"].as_str(),
        Some("owned")
    );
    let native = fs::read(pending_root.join("config.toml")).unwrap();
    json_ok(&env, &["unmanage", "one", "--target", "default-b"]);
    assert!(state(&env, "default-b").is_empty());
    assert!(selections(&env, "default-b").is_empty());
    assert_eq!(native, fs::read(pending_root.join("config.toml")).unwrap());
    assert_eq!(owned, state(&env, "default-a"));
    assert!(owned_root.join("config.toml").is_file());
}

#[test]
fn unmanage_retry_should_keep_native_bytes_and_pending_target_interlocks() {
    // Persist the two interruption points of an interrupted unmanage:
    // ownership saved before config, and config saved before cleanup.
    for config_saved in [false, true] {
        let env = setup();
        let root = add(&env, "work", "codex");
        let peer = add(&env, "peer", "codex");
        for id in ["work", "peer"] {
            json_ok(&env, &["select", "one", "--target", id]);
            json_ok(&env, &["sync", "--target", id]);
        }
        let native = fs::read(root.join("config.toml")).unwrap();
        let peer_native = fs::read(peer.join("config.toml")).unwrap();
        let peer_state = state(&env, "peer");
        if config_saved {
            json_ok(&env, &["unselect", "one", "--target", "work"]);
        }
        let mut journal = document(&env, "state.toml");
        journal["records"]
            .as_array_mut()
            .unwrap()
            .retain(|record| record["target"].as_str() != Some("work"));
        let intent = serde_json::json!([{
            "server": "one", "scope": ["work"],
            "steps": [{"target": "work", "harnesses": ["codex"],
                "before": ["codex"], "after": null, "local_policy": false,
                "rules": [], "released": true, "completed": false}]
        }]);
        journal
            .as_table_mut()
            .unwrap()
            .insert("pending_releases".into(), intent.to_string().into());
        fs::write(
            env.default_store().join("state.toml"),
            toml::to_string(&journal).unwrap(),
        )
        .unwrap();
        assert!(state(&env, "work").is_empty());
        let before = snapshot(env.root());
        for args in [
            vec!["target", "remove", "work"],
            vec!["select", "one", "--target", "work"],
            vec!["unselect", "one", "--target", "work"],
            vec!["sync", "--target", "work", "--take-over", "one"],
        ] {
            let (code, report, _) = env.json(&args);
            assert_eq!(code, 3, "{args:?}: {report:#}");
            assert_eq!(common::error_code(&report), "release_conflict");
            assert_eq!(before, snapshot(env.root()));
        }
        json_ok(&env, &["sync", "--target", "peer"]);
        assert_eq!(peer_state, state(&env, "peer"));
        json_ok(&env, &["unmanage", "one", "--target", "work"]);
        assert!(state(&env, "work").is_empty());
        assert!(selections(&env, "work").is_empty());
        assert!(
            document(&env, "state.toml")
                .get("pending_releases")
                .is_none()
        );
        json_ok(&env, &["target", "remove", "work"]);
        assert_eq!(native, fs::read(root.join("config.toml")).unwrap());
        assert_eq!(peer_native, fs::read(peer.join("config.toml")).unwrap());
        assert_eq!(peer_state, state(&env, "peer"));
    }
}
