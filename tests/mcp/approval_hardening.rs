//! Hardening of the approval commands and the gate: invalid names never
//! reach `approvals.toml`, a revoke removes what was revoked in every state
//! of the source, revoked markers are bound to the source URL for the
//! orphan report, an approval under a new URL starts from scratch, and the
//! new audit rules (`execution_env`, `unparsed_launcher`) block an
//! inherited-source definition until its risk is accepted. Every team
//! repository is local; no test uses the network.

use super::common;

use std::fs;

use crate::common::inherited::{approve, hash_of, resolved, setup};
use crate::common::{codex_config, error_code, select_codex, store, sync_codex};
use common::{Team, TestEnv, snapshot, stdio};
use serde_json::Value;

fn problems<'v>(value: &'v Value, code: &str) -> Vec<&'v Value> {
    value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == code)
        .collect()
}

fn sync_operation(value: &Value, name: &str) -> String {
    value["harnesses"][0]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry {name} in {value:#}"))["operation"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn accept(env: &TestEnv, name: &str) {
    let hash = hash_of(env, name);
    let (code, value, err) = env.json(&[
        "accept-risk",
        name,
        "--reason",
        "reviewed upstream",
        "--expect",
        &hash,
    ]);
    assert_eq!(code, 0, "{value} {err}");
}

/// `github` approved, selected for Codex and synced.
fn installed() -> (TestEnv, Team) {
    let (env, team) = setup();
    select_codex(&env, "github");
    approve(&env, "github");
    sync_codex(&env, &[]);
    assert!(codex_config(&env).contains("[mcp_servers.github]"));
    (env, team)
}

#[test]
fn invalid_should_name_are_refused_before_anything_is_written() {
    let (env, _remote) = setup();
    let before = snapshot(&store(&env));
    let commands: [&[&str]; 7] = [
        &["revoke", "Bad Name", "--source", "personal"],
        &["revoke", "github", "--source", "Bad Source"],
        &["approve", "Bad Name", "--expect", "x"],
        &[
            "approve",
            "github",
            "--source",
            "Bad Source",
            "--expect",
            "x",
        ],
        &["accept-risk", "Bad Name", "--reason", "r", "--expect", "x"],
        &["select", "--all-from", "Bad Source"],
        &["--dry-run", "revoke", "../x", "--source", "personal"],
    ];
    for args in commands {
        let (code, value, err) = env.json(args);
        assert_eq!(
            (code, error_code(&value)),
            (1, "invalid_name"),
            "{args:?} {err}"
        );
        assert_eq!(snapshot(&store(&env)), before, "{args:?} changed the store");
    }
    // Every command still works afterwards.
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0, "{value}");
    let (code, value, _) = env.json(&["doctor"]);
    assert_eq!(code, 0, "{value}");
    assert!(
        value["checks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|check| check["severity"] != "error" || check["check"] != "approvals"),
        "{value:#}"
    );
}

#[test]
fn unknown_should_name_are_refused() {
    let (env, team) = setup();
    // Without `--source` nothing offers it: refused, nothing written.
    let before = snapshot(&store(&env));
    for args in [
        vec!["revoke", "nobody"],
        vec!["approve", "nobody", "--expect", "x"],
        vec!["accept-risk", "nobody", "--reason", "r", "--expect", "x"],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(
            (code, error_code(&value)),
            (1, "approval_not_needed"),
            "{args:?}"
        );
    }
    let (code, value, _) = env.json(&["revoke", "github", "--source", "nosuch"]);
    assert_eq!((code, error_code(&value)), (1, "source_not_found"));
    assert_eq!(snapshot(&store(&env)), before);
    // With `--source`, a name the source does not offer and that
    // `approvals.toml` does not list is refused too, so a mistyped name
    // never records a permanent marker.
    for args in [
        vec!["revoke", "nobody", "--source", team.id.as_str()],
        vec![
            "revoke",
            "nobody",
            "--source",
            team.id.as_str(),
            "--dry-run",
        ],
    ] {
        let (code, value, _) = env.json(&args);
        assert_eq!(
            (code, error_code(&value)),
            (1, "server_not_offered"),
            "{args:?}"
        );
    }
    assert_eq!(snapshot(&store(&env)), before);
}

#[test]
fn a_revoked_server_should_be_removed_when_its_definition_turns_invalid() {
    let (env, team) = installed();
    let (code, value, _) = env.json(&["revoke", "github"]);
    assert_eq!(code, 0, "{value}");
    // Before the next sync, upstream breaks the definition.
    team.write("servers/github.toml", "name = \"github\"\n[transport\n");
    team.commit("break github");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked", "{server}");
    assert_eq!(server["source"], team.id.as_str());
    assert_eq!(server["file"], "servers/github.toml");
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_operation(&value, "github"), "remove");
    assert!(!codex_config(&env).contains("github"));
}

#[test]
fn a_revoked_server_should_be_removed_when_it_is_deleted_upstream() {
    let (env, team) = installed();
    let (code, value, _) = env.json(&["revoke", "github"]);
    assert_eq!(code, 0, "{value}");
    team.remove("servers/github.toml");
    team.commit("drop github");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked", "{server}");
    assert_eq!(server["source"], team.id.as_str());
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_operation(&value, "github"), "remove");
    assert!(!codex_config(&env).contains("github"));
}

#[test]
fn a_revoked_server_should_be_removed_when_its_source_is_unavailable() {
    let (env, team) = installed();
    let (code, value, _) = env.json(&["revoke", "github"]);
    assert_eq!(code, 0, "{value}");
    // A dirty checkout makes the source unavailable.
    team.write("README", "uncommitted change\n");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked", "{server}");
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_operation(&value, "github"), "remove");
    assert!(!codex_config(&env).contains("github"));
}

#[test]
fn a_revoked_server_should_be_removed_after_its_source_is_removed() {
    let (env, team) = installed();
    let (code, value, _) = env.json(&["revoke", "github"]);
    assert_eq!(code, 0, "{value}");
    // Before the next sync, the Dalo source goes away; its marker stays.
    env.dalo()
        .args(["source", "remove", "personal", "--force"])
        .assert()
        .success();
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked", "{server}");
    assert_eq!(server["source"], team.id.as_str());
    let (_, value, _) = env.json(&["resolve"]);
    assert!(problems(&value, "not_offered").is_empty(), "{value:#}");
    assert_eq!(problems(&value, "orphaned_approval").len(), 1, "{value:#}");
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_operation(&value, "github"), "remove");
    assert!(!codex_config(&env).contains("github"));
    // The selection stays affiliated with the lost inherited source, so a
    // directory definition of the name never takes its place.
    env.write_local("github", &stdio("github", "local-github"));
    assert_eq!(resolved(&env, "github")["status"], "revoked");
}

#[test]
fn revoked_markers_should_be_bound_to_the_source_id_without_a_stored_url() {
    let (env, team) = setup();
    select_codex(&env, "github");
    let (code, value, _) = env.json(&["revoke", "github", "--source", &team.id]);
    assert_eq!(code, 0, "{value}");
    // The URL stays display information of the current registration.
    assert_eq!(value["url"], team.url.as_str(), "{value}");
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(approvals.starts_with("schema_version = 2\n"), "{approvals}");
    assert!(!approvals.contains("url"), "{approvals}");
    assert!(
        approvals.contains(&format!("source = \"{}\"", team.id)),
        "{approvals}"
    );
    let (_, value, _) = env.json(&["doctor"]);
    let approvals_checks: Vec<&Value> = value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "approvals")
        .collect();
    assert_eq!(approvals_checks.len(), 1);
    assert_eq!(approvals_checks[0]["severity"], "ok");
    assert!(
        approvals_checks[0]["message"]
            .as_str()
            .unwrap()
            .contains("revoked marker")
    );
}

#[test]
fn the_approve_dry_should_run_prints_the_source_to_apply_with() {
    let (env, team) = setup();
    select_codex(&env, "github");
    let hash = hash_of(&env, "github");
    let (code, stdout, stderr) = env.text(&["--dry-run", "approve", "github"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains(&format!("apply with --source {} --expect {hash}", team.id)),
        "{stdout}"
    );
    // The printed command applies.
    let (code, value, _) =
        env.json(&["approve", "github", "--source", &team.id, "--expect", &hash]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["newly_approved"], true);
}

#[test]
fn execution_env_and_unparsed_launchers_should_block_until_accepted() {
    let (env, team) = setup();
    let canary = "CANARY-require-hook";
    team.write(
        "servers/hooked.toml",
        format!(
            "name = \"hooked\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"hookedalo-mcp@1.0.0\"]\n[env]\nNODE_OPTIONS = {{ value = \"--require {canary}\" }}\n"
        ),
    );
    team.write(
        "servers/published.toml",
        "name = \"published\"\n[transport]\ntype = \"stdio\"\ncommand = \"docker\"\nargs = [\"run\", \"-dp\", \"127.0.0.1:3000:3000\", \"evil\"]\n",
    );
    team.commit("hooks");
    select_codex(&env, "hooked");
    select_codex(&env, "published");
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    assert!(!value.to_string().contains(canary), "{value:#}");
    let hooked = resolved(&env, "hooked");
    assert_eq!(hooked["findings"][0]["rule"], "execution_env");
    assert_eq!(hooked["findings"][0]["launcher"], "[env]");
    assert_eq!(
        hooked["findings"][0]["args"],
        serde_json::json!(["NODE_OPTIONS"])
    );
    let published = resolved(&env, "published");
    assert_eq!(published["findings"][0]["rule"], "unparsed_launcher");
    assert_eq!(published["findings"][0]["args"], serde_json::json!(["-dp"]));
    for name in ["hooked", "published"] {
        let hash = hash_of(&env, name);
        let (code, value, _) = env.json(&["approve", name, "--expect", &hash]);
        assert_eq!(
            (code, error_code(&value)),
            (1, "approval_blocked"),
            "{name}"
        );
        let (code, stdout, stderr) = env.text(&["--dry-run", "approve", name]);
        assert_eq!(code, 1);
        if name == "hooked" {
            // Non-secret env literal values are shown in the approval view so
            // reviewers are never blind to value changes.
            assert!(stdout.contains(canary), "{stdout}");
        } else {
            assert!(!stdout.contains(canary) && !stderr.contains(canary));
        }
        accept(&env, name);
        approve(&env, name);
        assert_eq!(resolved(&env, name)["status"], "resolved", "{name}");
    }
}
