//! Approval and audit: the resolve-time gate, `approve`, `accept-risk`,
//! `revoke`, `select --all-from`, and how `resolve`, `status`, `inventory`
//! and `sync` agree on held and revoked servers. Definitions come from an
//! inherited Dalo team source whose checkout is local; no test uses the
//! network.

use super::common;

use std::fs;

use crate::common::inherited::{approve, hash_of, pinned, resolved, setup, unpinned};
use crate::common::{codex_config, error_code, select_codex, store, sync_codex};
use common::{Team, TestEnv, snapshot, stdio};
use serde_json::Value;

fn server<'v>(value: &'v Value, name: &str) -> &'v Value {
    value["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == name)
        .unwrap_or_else(|| panic!("no server {name} in {value}"))
}

fn assert_audit(server: &Value, audited: bool, findings: Value) {
    assert_eq!(
        server.get("audited"),
        Some(&Value::Bool(audited)),
        "{server}"
    );
    assert!(findings.is_array());
    assert_eq!(server.get("findings"), Some(&findings), "{server}");
}

/// `(status, reason)` of a server in `resolve`.
fn state(env: &TestEnv, name: &str) -> (String, Value) {
    let server = resolved(env, name);
    (
        server["status"].as_str().unwrap().to_owned(),
        server["reason"].clone(),
    )
}

fn sync_entry<'v>(value: &'v Value, name: &str) -> &'v Value {
    value["harnesses"][0]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry {name} in {value:#}"))
}

/// Runs a command and asserts that the store stays byte-identical.
fn assert_store_unchanged(env: &TestEnv, args: &[&str], code: i32) -> Value {
    let before = snapshot(&store(env));
    let (actual, value, err) = env.json(args);
    assert_eq!(actual, code, "{args:?}: {value} {err}");
    assert_eq!(snapshot(&store(env)), before, "{args:?} changed the store");
    value
}

#[test]
fn inherited_entry_should_wait_for_approval_on_install_and_update() {
    let (env, team) = setup();
    select_codex(&env, "github");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "hold");
    assert_eq!(server["reason"], "pending_approval");
    assert_eq!(server["source"], team.id.as_str());
    assert_audit(&server, true, serde_json::json!([]));
    let hash = server["definition_hash"].as_str().unwrap().to_owned();
    // Nothing is planned or written for a pending server dalo mcp does not own.
    let value = sync_codex(&env, &[]);
    assert_eq!(value["harnesses"][0]["entries"], serde_json::json!([]));
    assert_eq!(codex_config(&env), "");

    // `--expect` is required, and must match.
    let (code, value, _) = env.json(&["approve", "github"]);
    assert_eq!((code, error_code(&value)), (1, "expect_required"));
    let (code, value, _) = env.json(&["approve", "github", "--expect", &"0".repeat(64)]);
    assert_eq!((code, error_code(&value)), (3, "approval_changed"));
    let preview = assert_store_unchanged(&env, &["--dry-run", "approve", "github"], 0);
    assert_eq!(preview["definition_hash"], hash.as_str());
    assert_eq!(preview["view"]["command"], "npx");
    assert_eq!(
        preview["view"]["args"],
        serde_json::json!(["-y", "github-mcp@1.0.0"])
    );
    assert_eq!(preview["newly_approved"], true);
    assert_eq!(preview["approved"], false);
    let (code, value, _) = env.json(&["approve", "github", "--expect", &hash]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["approved"], true);
    assert_eq!(state(&env, "github"), ("resolved".to_owned(), Value::Null));
    assert_audit(&resolved(&env, "github"), true, serde_json::json!([]));
    // Approving again is a no-op.
    let (code, value, _) = env.json(&["approve", "github", "--expect", &hash]);
    assert_eq!(code, 0);
    assert_eq!(value["newly_approved"], false);
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "github")["operation"], "add");
    let synced = codex_config(&env);
    assert!(synced.contains("github-mcp@1.0.0"), "{synced}");

    // Upstream changes: a new commit approves nothing.
    team.write("servers/github.toml", pinned("github", "1.1.0"));
    team.commit("bump");
    let preview = assert_store_unchanged(&env, &["--dry-run", "approve", "github"], 0);
    assert_eq!(
        preview["view"]["args"],
        serde_json::json!(["-y", "github-mcp@1.1.0"])
    );
    assert_eq!(
        state(&env, "github"),
        ("hold".to_owned(), "pending_approval".into())
    );
    let new_hash = hash_of(&env, "github");
    assert_ne!(new_hash, hash);
    // Sync holds the existing entry byte-identical until approval.
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "github")["operation"], "held");
    assert_eq!(sync_entry(&value, "github")["reason"], "pending_approval");
    assert_eq!(codex_config(&env), synced);
    // A commit between preview and approve: the old hash is stale.
    let (code, value, _) = env.json(&["approve", "github", "--expect", &hash]);
    assert_eq!((code, error_code(&value)), (3, "approval_changed"));
    approve(&env, "github");
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "github")["operation"], "update");
    assert!(codex_config(&env).contains("github-mcp@1.1.0"));

    assert_store_unchanged(&env, &["source", "list"], 0);
    let (code, value, err) = env.json(&["source", "list"]);
    assert_eq!(code, 0, "{value} {err}");
    let listed = value["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["id"] == team.id)
        .unwrap();
    assert_eq!(listed["commit"], team.head().as_str());
}

#[test]
fn revoke_should_remove_without_fall_through() {
    let (env, team) = setup();
    // A directory definition of the same name.
    env.write_local("github", &stdio("github", "local-github"));
    env.cmd()
        .args([
            "select",
            "github",
            "--harness",
            "codex",
            "--source",
            &team.id,
        ])
        .assert()
        .success();
    approve(&env, "github");
    sync_codex(&env, &[]);
    assert!(codex_config(&env).contains("[mcp_servers.github]"));

    let preview = assert_store_unchanged(&env, &["--dry-run", "revoke", "github"], 0);
    assert_eq!(preview["had_approval"], true);
    assert_eq!(preview["source"], team.id.as_str());
    let (code, value, _) = env.json(&["revoke", "github"]);
    assert_eq!(code, 0, "{value}");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked");
    assert_eq!(server["source"], team.id.as_str());
    assert_audit(&server, true, serde_json::json!([]));
    assert!(server["definition_hash"].is_string());
    let value = sync_codex(&env, &["--dry-run"]);
    assert_eq!(sync_entry(&value, "github")["operation"], "remove");
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "github")["operation"], "remove");
    let config = codex_config(&env);
    assert!(!config.contains("github"), "{config}");
    // The local definition does not take its place.
    let value = sync_codex(&env, &[]);
    assert!(
        value["harnesses"][0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["name"] != "github")
    );
    assert!(!codex_config(&env).contains("local-github"));
    // Revoking again changes nothing; a later approval clears the marker.
    let (code, value, _) = env.json(&["revoke", "github", "--source", &team.id]);
    assert_eq!(code, 0);
    assert_eq!(value["had_approval"], false);
    approve(&env, "github");
    assert_eq!(state(&env, "github"), ("resolved".to_owned(), Value::Null));
    sync_codex(&env, &[]);
    assert!(codex_config(&env).contains("github-mcp@1.0.0"));
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains("[[revoked]]"), "{approvals}");
}

#[test]
fn risk_acceptance_should_be_bound_to_the_findings() {
    let (env, _team) = setup();
    select_codex(&env, "fetch");
    let server = resolved(&env, "fetch");
    assert_eq!(server["reason"], "pending_approval");
    let findings = serde_json::json!([{
        "rule": "unpinned_python_package",
        "launcher": "uvx",
        "args": ["fetch-mcp"]
    }]);
    assert_audit(&server, true, findings.clone());
    assert_eq!(server["findings"][0]["rule"], "unpinned_python_package");
    assert_eq!(server["findings"][0]["launcher"], "uvx");
    assert_eq!(
        server["findings"][0]["args"],
        serde_json::json!(["fetch-mcp"])
    );
    let hash = server["definition_hash"].as_str().unwrap().to_owned();
    let (_, value, _) = env.json(&["resolve"]);
    assert!(
        value["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["code"] == "audit_finding" && problem["server"] == "fetch")
    );

    // Findings block the approval until they are accepted.
    let value = assert_store_unchanged(&env, &["approve", "fetch", "--expect", &hash], 1);
    assert_eq!(error_code(&value), "approval_blocked");
    assert_eq!(value["blocked"], "risk_not_accepted");
    let (code, value, _) = env.json(&["accept-risk", "fetch", "--reason", "upstream is ours"]);
    assert_eq!((code, error_code(&value)), (1, "expect_required"));
    let (code, value, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "upstream is ours",
        "--expect",
        &"1".repeat(64),
    ]);
    assert_eq!((code, error_code(&value)), (3, "approval_changed"));
    let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
    let long = "x".repeat(501);
    for reason in [secret, long.as_str(), "", "two\nlines"] {
        let (code, stdout, stderr) = env.text(&[
            "accept-risk",
            "fetch",
            "--reason",
            reason,
            "--expect",
            &hash,
        ]);
        assert_eq!(code, 1, "{stderr}");
        assert!(stderr.starts_with("error: "), "{stderr}");
        assert!(!stderr.contains("[reason_invalid]"), "{stderr}");
        if !reason.is_empty() {
            assert!(!stdout.contains(reason) && !stderr.contains(reason));
        }
    }
    assert_store_unchanged(
        &env,
        &[
            "--dry-run",
            "accept-risk",
            "fetch",
            "--reason",
            "upstream is ours",
        ],
        0,
    );
    let (code, value, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "upstream is ours",
        "--expect",
        &hash,
    ]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["approved"], false);
    // Acceptance does not approve.
    assert_eq!(
        state(&env, "fetch"),
        ("hold".to_owned(), "pending_approval".into())
    );
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(approvals.contains("reason = \"upstream is ours\""));
    approve(&env, "fetch");
    assert_eq!(state(&env, "fetch"), ("resolved".to_owned(), Value::Null));
    assert_audit(&resolved(&env, "fetch"), true, findings.clone());
    sync_codex(&env, &[]);
    let synced = codex_config(&env);
    assert!(synced.contains("[mcp_servers.fetch]"));

    // New audit rules change the findings hash: the acceptance stops
    // matching, and the entry is held unchanged.
    let path = store(&env).join("approvals.toml");
    let text = fs::read_to_string(&path).unwrap();
    let start = text.find("findings_hash = \"").unwrap() + "findings_hash = \"".len();
    let changed = format!(
        "{}{}{}",
        &text[..start],
        "e".repeat(64),
        &text[start + 64..]
    );
    fs::write(&path, changed).unwrap();
    assert_eq!(
        state(&env, "fetch"),
        ("hold".to_owned(), "risk_not_accepted".into())
    );
    assert_audit(&resolved(&env, "fetch"), true, findings.clone());
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "fetch")["reason"], "risk_not_accepted");
    assert_eq!(codex_config(&env), synced);
    // Re-accepting the current findings restores it.
    let (code, _, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "re-checked",
        "--expect",
        &hash,
    ]);
    assert_eq!(code, 0);
    assert_eq!(state(&env, "fetch"), ("resolved".to_owned(), Value::Null));
    // A server without findings has nothing to accept.
    let (code, value, _) = env.json(&["accept-risk", "github", "--reason", "x", "--expect", &hash]);
    assert_eq!((code, error_code(&value)), (1, "approval_not_needed"));
    env.cmd().args(["revoke", "fetch"]).assert().success();
    let server = resolved(&env, "fetch");
    assert_eq!(server["status"], "revoked");
    assert_audit(&server, true, findings);
}

#[test]
fn risk_accepted_under_a_kebab_rule_id_should_block_again_until_re_accepted() {
    let (env, _team) = setup();
    select_codex(&env, "fetch");
    let hash = hash_of(&env, "fetch");
    let (code, value, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "upstream is ours",
        "--expect",
        &hash,
    ]);
    assert_eq!(code, 0, "{value}");
    approve(&env, "fetch");
    assert_eq!(state(&env, "fetch"), ("resolved".to_owned(), Value::Null));

    sync_codex(&env, &[]);
    let original_config = codex_config(&env);
    assert!(original_config.contains("[mcp_servers.fetch]"));

    // The stored acceptance is bound to the snake_case rule ID.
    let path = store(&env).join("approvals.toml");
    let text = fs::read_to_string(&path).unwrap();
    let current = "ebc83eec9097df0e0d5444206006e6383bd85d4da80faf0418c691f8b3c81646";
    let legacy = "b0039fd480362fcfefa300b3df6a43a6a5c2602f432a505c76d5b23e8406a4cc";
    assert!(
        text.contains(&format!("findings_hash = \"{current}\"")),
        "{text}"
    );

    // An acceptance recorded by an earlier beta build under the kebab rule
    // ID no longer matches: the server is held again (fail closed).
    fs::write(&path, text.replace(current, legacy)).unwrap();
    assert_eq!(
        state(&env, "fetch"),
        ("hold".to_owned(), "risk_not_accepted".into())
    );
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "fetch")["reason"], "risk_not_accepted");
    assert_eq!(codex_config(&env), original_config);
    let (code, value, _) = env.json(&["next"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["action"], "accept_risk", "{value:#}");
    assert_eq!(value["server"], "fetch", "{value:#}");

    // Accepting the risk again restores the server.
    let (code, value, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "re-checked",
        "--expect",
        &hash,
    ]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(state(&env, "fetch"), ("resolved".to_owned(), Value::Null));
}

#[test]
fn select_all_from_should_select_every_offered_server() {
    let (env, team) = setup();
    team.write("servers/broken.toml", "name = ");
    team.commit("broken");
    // `select --all-from` selects every offered server not yet selected.
    select_codex(&env, "fetch");
    assert_store_unchanged(&env, &["--dry-run", "select", "--all-from", &team.id], 0);
    let (code, value, _) = env.json(&["select", "--all-from", &team.id]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["selected"], serde_json::json!(["broken", "github"]));
    assert_eq!(value["already_selected"], serde_json::json!(["fetch"]));
    let config = fs::read_to_string(store(&env).join("config.toml")).unwrap();
    // The existing codex-only selection is kept.
    assert!(config.contains("targets = [\"default-codex\"]"), "{config}");
    let (code, value, _) = env.json(&["select", "--all-from", &team.id]);
    assert_eq!(code, 0);
    assert_eq!(value["selected"], serde_json::json!([]));
    // Selecting approves nothing.
    assert_eq!(
        state(&env, "github"),
        ("hold".to_owned(), "pending_approval".into())
    );
    approve(&env, "github");
    assert_eq!(state(&env, "github"), ("resolved".to_owned(), Value::Null));
    let (code, value, _) = env.json(&["select", "--all-from", "nope"]);
    assert_eq!((code, error_code(&value)), (1, "source_not_found"));
}

#[test]
fn directory_sources_should_require_no_approval_and_findings_only_warn() {
    let env = TestEnv::new();
    env.init();
    env.write_local("local-fetch", &unpinned("local-fetch"));
    env.cmd().args(["select", "local-fetch"]).assert().success();
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    let server = server(&value, "local-fetch");
    assert_eq!(server["status"], "resolved");
    assert_audit(server, false, serde_json::json!([]));
    let problem = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["code"] == "audit_finding")
        .expect("an audit warning");
    assert_eq!(problem["source"], "local");
    assert!(
        problem["message"]
            .as_str()
            .unwrap()
            .contains("unpinned_python_package")
    );
    for args in [
        &["approve", "local-fetch", "--expect", "x"][..],
        &["approve", "local-fetch", "--source", "local"],
        &["revoke", "local-fetch"],
        &["accept-risk", "local-fetch", "--reason", "ok"],
        &["approve", "nobody", "--expect", "x"],
    ] {
        let (code, value, _) = env.json(args);
        assert_eq!(
            (code, error_code(&value)),
            (1, "approval_not_needed"),
            "{args:?}"
        );
    }
    let (code, value, _) = env.json(&["approve", "x", "--source", "nope", "--expect", "x"]);
    assert_eq!((code, error_code(&value)), (1, "source_not_found"));
}

#[test]
fn rollback_should_require_approval_but_formatting_changes_should_not() {
    let (env, team) = setup();
    select_codex(&env, "github");
    approve(&env, "github");
    let first = hash_of(&env, "github");
    // A formatting-only change keeps the hash.
    team.write(
        "servers/github.toml",
        format!("# comment\n\n{}", pinned("github", "1.0.0")),
    );
    team.commit("format");
    assert_eq!(hash_of(&env, "github"), first);
    assert_eq!(state(&env, "github"), ("resolved".to_owned(), Value::Null));
    // Version two, approved; then a rollback commit to version one.
    team.write("servers/github.toml", pinned("github", "2.0.0"));
    team.commit("two");
    let second = hash_of(&env, "github");
    let dropped = serde_json::json!([{"definition_hash": first, "reason": "superseded"}]);
    let preview = assert_store_unchanged(&env, &["--dry-run", "approve", "github"], 0);
    assert_eq!(preview["dropped_hashes"], dropped);
    let applied = approve_report(&env, "github");
    assert_eq!(applied["dropped_hashes"], dropped);
    sync_codex(&env, &[]);
    let client = codex_config(&env);
    assert!(client.contains("github-mcp@2.0.0"));

    team.write("servers/github.toml", pinned("github", "1.0.0"));
    team.commit("rollback");
    assert_eq!(
        state(&env, "github"),
        ("hold".to_owned(), "pending_approval".into())
    );
    assert_eq!(hash_of(&env, "github"), first);
    let held = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&held, "github")["reason"], "pending_approval");
    assert_eq!(codex_config(&env), client);
    let applied = approve_report(&env, "github");
    assert_eq!(
        applied["dropped_hashes"],
        serde_json::json!([
            {"definition_hash": second, "reason": "superseded"}
        ])
    );
    assert_eq!(state(&env, "github"), ("resolved".to_owned(), Value::Null));
}

#[test]
fn approval_audit_should_resolve_status_inventory_and_sync_agree() {
    let (env, team) = setup();
    team.write("servers/linear.toml", pinned("linear", "1.0.0"));
    team.write("servers/notion.toml", pinned("notion", "1.0.0"));
    team.commit("linear");
    for name in ["github", "fetch", "linear", "notion"] {
        select_codex(&env, name);
    }
    // All three approved and synced (`fetch` after accepting its risk).
    let fetch = hash_of(&env, "fetch");
    env.cmd()
        .args([
            "accept-risk",
            "fetch",
            "--reason",
            "ours",
            "--expect",
            &fetch,
        ])
        .assert()
        .success();
    for name in ["github", "fetch", "linear"] {
        approve(&env, name);
    }
    sync_codex(&env, &[]);
    // github: pending after an upstream change; fetch: risk not accepted;
    // linear: revoked.
    team.write("servers/github.toml", pinned("github", "3.0.0"));
    team.commit("bump");
    let path = store(&env).join("approvals.toml");
    let text = fs::read_to_string(&path).unwrap();
    let start = text.find("findings_hash = \"").unwrap() + "findings_hash = \"".len();
    fs::write(
        &path,
        format!(
            "{}{}{}",
            &text[..start],
            "e".repeat(64),
            &text[start + 64..]
        ),
    )
    .unwrap();
    env.cmd().args(["revoke", "linear"]).assert().success();
    // notion: selected and revoked before it was ever approved or synced,
    // so it has no record and no entry.
    env.cmd().args(["revoke", "notion"]).assert().success();

    let expected = [
        ("github", "hold", Some("pending_approval"), "held"),
        ("fetch", "hold", Some("risk_not_accepted"), "held"),
        ("linear", "revoked", None, "remove"),
    ];
    let (_, resolve, _) = env.json(&["resolve"]);
    let (code, status, _) = env.json(&["status"]);
    assert_eq!(code, 0);
    let (code, inventory, _) = env.json(&["inventory"]);
    assert_eq!(code, 0);
    let dry = sync_codex(&env, &["--dry-run"]);
    let status_entry = |name: &str| {
        status["harnesses"][0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    let inventory_entry = |name: &str| {
        inventory["harnesses"][0]["scopes"][0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    for (name, status_value, reason, operation) in expected {
        let resolved = server(&resolve, name);
        assert_eq!(resolved["status"], status_value, "{name}");
        assert_eq!(resolved["reason"].as_str(), reason, "{name}");
        assert!(resolved["definition_hash"].is_string(), "{name}");
        let entry = status_entry(name);
        let desired = if status_value == "hold" {
            "held"
        } else {
            "revoked"
        };
        assert_eq!(entry["desired"], desired, "{name}");
        assert_eq!(entry["reason"].as_str(), reason, "{name}");
        assert_eq!(entry["source"], team.id.as_str(), "{name}");
        assert_eq!(entry["operation"], operation, "{name}");
        let planned = sync_entry(&dry, name);
        assert_eq!(planned["operation"], operation, "{name}");
        assert_eq!(planned["reason"].as_str(), reason, "{name}");
        // The inventory classifies the owned, unchanged entries by content.
        assert_eq!(inventory_entry(name)["class"], "managed", "{name}");
    }
    // A selected, revoked server without a record is still listed by
    // status, with nothing for the next sync to do.
    assert_eq!(server(&resolve, "notion")["status"], "revoked");
    let notion = status_entry("notion");
    assert_eq!(notion["desired"], "revoked", "{notion}");
    assert_eq!(notion["recorded"], "none", "{notion}");
    assert_eq!(notion["source"], team.id.as_str(), "{notion}");
    assert_eq!(notion["operation"], Value::Null, "{notion}");
    assert!(
        dry["harnesses"][0]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["name"] != "notion"),
        "{dry}"
    );
}

#[test]
fn a_definition_removed_upstream_should_be_held_and_the_owned_entry_is_kept() {
    let (env, team) = setup();
    select_codex(&env, "github");
    approve(&env, "github");
    sync_codex(&env, &[]);
    let synced = codex_config(&env);
    assert!(synced.contains("[mcp_servers.github]"), "{synced}");

    team.remove("servers/github.toml");
    team.commit("drop github");

    // The selected source no longer offers it: held, and the owned entry
    // stays unchanged.
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "hold", "{server}");
    assert_eq!(server["reason"], "source_unavailable", "{server}");
    assert_eq!(server["source"], team.id.as_str());
    assert_audit(&server, false, serde_json::json!([]));
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "github")["operation"], "held");
    assert_eq!(sync_entry(&value, "github")["reason"], "source_unavailable");
    assert_eq!(codex_config(&env), synced);
}

#[test]
fn resolve_audit_should_be_absent_for_invalid_and_missing_revoked_git_winners() {
    let (env, team) = setup();
    select_codex(&env, "github");
    team.write("servers/github.toml", "name = \"github\"\n[transport\n");
    team.commit("invalidate github");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "hold");
    assert_eq!(server["reason"], "invalid_winner");
    assert_eq!(server["source"], team.id.as_str());
    assert_audit(&server, false, serde_json::json!([]));

    env.cmd()
        .args(["revoke", "github", "--source", &team.id])
        .assert()
        .success();
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked");
    assert_audit(&server, false, serde_json::json!([]));

    team.remove("servers/github.toml");
    team.commit("drop github");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked");
    assert_audit(&server, false, serde_json::json!([]));

    // A dirty checkout makes the source unavailable.
    team.write("README", "uncommitted change\n");
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked");
    assert_audit(&server, false, serde_json::json!([]));
    team.git(&["checkout", "--", "README"]);

    env.dalo()
        .args(["source", "remove", "personal", "--force"])
        .assert()
        .success();
    let server = resolved(&env, "github");
    assert_eq!(server["status"], "revoked");
    assert_audit(&server, false, serde_json::json!([]));
}

#[test]
fn an_unavailable_source_should_report_no_audit() {
    let (env, team) = setup();
    select_codex(&env, "fetch");
    let candidate = resolved(&env, "fetch");
    assert_eq!(candidate["source"], team.id.as_str());
    assert_eq!(candidate["audited"], true);
    assert!(!candidate["findings"].as_array().unwrap().is_empty());
    // A dirty checkout makes the source unavailable.
    team.write("README", "uncommitted change\n");
    let server = resolved(&env, "fetch");
    assert_eq!(server["status"], "hold");
    assert_eq!(server["reason"], "source_unavailable");
    assert_eq!(server["source"], team.id.as_str());
    assert_audit(&server, false, serde_json::json!([]));
}

/// The `approve` warning of every text view.
const APPROVE_WARNING: &str = "`approve`: Codex calls these tools without asking for approval.";

/// A clean definition with a Codex tool approval policy (TOML lines below
/// `[harness.codex]`, then any `[harness.codex.tools.<t>]` tables).
fn with_policy(name: &str, version: &str, policy: &str) -> String {
    format!("{}[harness.codex]\n{policy}", pinned(name, version))
}

/// A tool table of a definition.
fn tool(name: &str, mode: &str) -> String {
    format!("[harness.codex.tools.{name}]\napproval_mode = \"{mode}\"\n")
}

/// A store with Codex and the fake `claude`, and a Dalo team source
/// `personal` offering `web` with `definition`.
fn policy_setup(definition: &str) -> (TestEnv, Team) {
    let env = TestEnv::new().with_git();
    let claude = env.fake_claude_dir();
    let git = env.git_bin();
    let env = env.with_path(&[git, claude]);
    let team = env.team("personal");
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();
    team.write("servers/web.toml", definition);
    team.commit("first");
    (env, team)
}

/// Approves `name` and returns the JSON report.
fn approve_report(env: &TestEnv, name: &str) -> Value {
    let hash = hash_of(env, name);
    let (code, value, err) = env.json(&["approve", name, "--expect", &hash]);
    assert_eq!(code, 0, "{value} {err}");
    value
}

#[test]
fn a_policy_change_in_a_git_source_should_be_held_until_reapproved() {
    let (env, team) = policy_setup(&with_policy(
        "web",
        "1.0.0",
        "default_tools_approval_mode = \"prompt\"\n",
    ));
    env.cmd().args(["select", "web"]).assert().success();
    let value = approve_report(&env, "web");
    assert_eq!(
        value["view"]["approval_policy"],
        serde_json::json!({"default_mode": "prompt", "tools": [], "hidden": []})
    );
    assert_eq!(value["dropped_hashes"], serde_json::json!([]));
    let (code, value, err) = env.json(&["sync"]);
    assert_eq!(code, 0, "{value} {err}");
    let codex = codex_config(&env);
    assert!(
        codex.contains("default_tools_approval_mode = \"prompt\""),
        "{codex}"
    );
    let claude = fs::read_to_string(env.claude_config()).unwrap();
    assert!(claude.contains("\"web\""), "{claude}");
    let first = hash_of(&env, "web");

    // A commit that only adds `approve` for one tool.
    team.write(
        "servers/web.toml",
        with_policy(
            "web",
            "1.0.0",
            &format!(
                "default_tools_approval_mode = \"prompt\"\n{}",
                tool("web_fetch", "approve")
            ),
        ),
    );
    team.commit("always allow web_fetch");
    assert_ne!(hash_of(&env, "web"), first);
    assert_eq!(
        state(&env, "web"),
        ("hold".to_owned(), "pending_approval".into())
    );
    // Nothing is written for either harness until it is approved again.
    let claude = fs::read_to_string(env.claude_config()).unwrap();
    let (code, value, err) = env.json(&["sync"]);
    assert_eq!(code, 0, "{value} {err}");
    let present_harnesses: Vec<_> = value["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|h| h["status"] != "not_present")
        .collect();
    for harness in &present_harnesses {
        let entry = &harness["entries"][0];
        assert_eq!(entry["name"], "web", "{value:#}");
        assert_eq!(entry["operation"], "held", "{value:#}");
        assert_eq!(entry["reason"], "pending_approval", "{value:#}");
    }
    assert_eq!(present_harnesses.len(), 2);
    assert_eq!(codex_config(&env), codex);
    assert_eq!(fs::read_to_string(env.claude_config()).unwrap(), claude);

    // `approve` shows the complete policy, and in text the warning.
    let preview = assert_store_unchanged(&env, &["--dry-run", "approve", "web"], 0);
    assert_eq!(
        preview["view"]["approval_policy"],
        serde_json::json!({
            "default_mode": "prompt",
            "tools": [{"tool": "web_fetch", "mode": "approve"}],
            "hidden": [],
        })
    );
    let replaced = serde_json::json!([{"definition_hash": first, "reason": "superseded"}]);
    assert_eq!(preview["dropped_hashes"], replaced);
    let (code, text, _) = env.text(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0);
    assert!(
        text.contains(
            "approval_policy=default_tools_approval_mode=prompt,tools.web_fetch.approval_mode=approve"
        ),
        "{text}"
    );
    assert!(text.contains(&format!("\n  {APPROVE_WARNING}")), "{text}");
    // A broader definition also replaces the earlier approval.
    let value = approve_report(&env, "web");
    assert_eq!(value["newly_approved"], true);
    assert_eq!(value["dropped_hashes"], replaced);
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains(&first), "{approvals}");
    let (code, value, err) = env.json(&["sync"]);
    assert_eq!(code, 0, "{value} {err}");
    let codex = codex_config(&env);
    assert!(
        codex.contains("[mcp_servers.web.tools.web_fetch]\napproval_mode = \"approve\""),
        "{codex}"
    );
}

#[test]
fn approve_should_warn_about_an_unchanged_approve_policy_of_a_changed_server() {
    let policy = tool("web_fetch", "approve");
    let (env, team) = policy_setup(&with_policy("web", "1.0.0", &policy));
    select_codex(&env, "web");
    approve(&env, "web");
    // A commit that changes only `args`: the policy keeps `approve`.
    team.write("servers/web.toml", with_policy("web", "1.1.0", &policy));
    team.commit("bump web");
    assert_eq!(
        state(&env, "web"),
        ("hold".to_owned(), "pending_approval".into())
    );
    let (code, text, _) = env.text(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("approval_policy=tools.web_fetch.approval_mode=approve"),
        "{text}"
    );
    assert!(text.contains(&format!("\n  {APPROVE_WARNING}")), "{text}");
    assert_eq!(text.matches(APPROVE_WARNING).count(), 1, "{text}");
    // JSON stays structured: the policy, no warning text.
    let value = assert_store_unchanged(&env, &["--dry-run", "approve", "web"], 0);
    assert_eq!(
        value["view"]["approval_policy"]["tools"],
        serde_json::json!([{"tool": "web_fetch", "mode": "approve"}])
    );
    assert!(!value.to_string().contains("without asking"), "{value}");
}

#[test]
fn narrowing_approve_should_drop_broader_earlier_hashes() {
    let broad = with_policy(
        "web",
        "1.0.0",
        &format!(
            "{}{}",
            tool("search", "approve"),
            tool("web_fetch", "approve")
        ),
    );
    let narrow = with_policy("web", "1.0.0", &tool("web_fetch", "approve"));
    let (env, team) = policy_setup(&broad);
    select_codex(&env, "web");
    approve(&env, "web");
    let broad_hash = hash_of(&env, "web");

    // The narrower definition: approving it drops the broader hash.
    team.write("servers/web.toml", &narrow);
    team.commit("narrow");
    let narrow_hash = hash_of(&env, "web");
    let preview = assert_store_unchanged(&env, &["--dry-run", "approve", "web"], 0);
    let dropped = serde_json::json!([{
        "definition_hash": broad_hash.as_str(),
        "reason": "broader_approve",
    }]);
    assert_eq!(preview["dropped_hashes"], dropped);
    let (_, text, _) = env.text(&["--dry-run", "approve", "web"]);
    assert!(
        text.contains(&format!("would drop earlier approved hash {broad_hash}")),
        "{text}"
    );
    let (code, text, _) = env.text(&["approve", "web", "--expect", &narrow_hash]);
    assert_eq!(code, 0);
    assert!(
        text.contains(&format!(
            "dropped earlier approved hash {broad_hash}: its definition grants `approve` where this one does not"
        )),
        "{text}"
    );
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains(&broad_hash), "{approvals}");
    assert!(approvals.contains(&narrow_hash), "{approvals}");
    sync_codex(&env, &[]);
    let codex = codex_config(&env);

    // A later commit restoring the broader definition needs a new review.
    team.write("servers/web.toml", &broad);
    team.commit("restore broad");
    assert_eq!(hash_of(&env, "web"), broad_hash);
    assert_eq!(
        state(&env, "web"),
        ("hold".to_owned(), "pending_approval".into())
    );
    let value = sync_codex(&env, &[]);
    assert_eq!(sync_entry(&value, "web")["operation"], "held");
    assert_eq!(codex_config(&env), codex);
    // The narrower definition is still the active approval.
    team.write("servers/web.toml", &narrow);
    team.commit("back to narrow");
    assert_eq!(state(&env, "web"), ("resolved".to_owned(), Value::Null));
}

#[test]
fn rollbacks_between_other_modes_should_require_approval() {
    let prompt = with_policy("web", "1.0.0", &tool("web_fetch", "prompt"));
    let writes = with_policy(
        "web",
        "1.0.0",
        &format!(
            "default_tools_approval_mode = \"writes\"\n{}",
            tool("web_fetch", "auto")
        ),
    );
    let (env, team) = policy_setup(&prompt);
    select_codex(&env, "web");
    approve(&env, "web");
    let first = hash_of(&env, "web");
    team.write("servers/web.toml", &writes);
    team.commit("writes");
    let value = approve_report(&env, "web");
    assert_eq!(
        value["dropped_hashes"],
        serde_json::json!([{"definition_hash": first, "reason": "superseded"}])
    );
    team.write("servers/web.toml", &prompt);
    team.commit("rollback");
    assert_eq!(
        state(&env, "web"),
        ("hold".to_owned(), "pending_approval".into())
    );
}

#[test]
fn an_earlier_hash_that_should_not_be_resolved_is_dropped() {
    let (env, team) = policy_setup(&pinned("web", "1.0.0"));
    select_codex(&env, "web");
    approve(&env, "web");
    let first = hash_of(&env, "web");
    team.write("servers/web.toml", pinned("web", "2.0.0"));
    team.commit("two");
    // The history is rewritten: no ref reaches the definition behind
    // `first` any more, so it cannot be read.
    team.git(&["checkout", "-q", "--orphan", "rewritten"]);
    team.commit("squashed");
    team.git(&["branch", "-D", "main"]);
    team.git(&["branch", "-m", "main"]);
    for remote_ref in team
        .git(&["for-each-ref", "--format=%(refname)", "refs/remotes"])
        .lines()
    {
        team.git(&["update-ref", "-d", remote_ref]);
    }
    let value = approve_report(&env, "web");
    assert_eq!(
        value["dropped_hashes"],
        serde_json::json!([{"definition_hash": first.as_str(), "reason": "unresolved"}])
    );
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains(&first), "{approvals}");
}

#[test]
fn accept_risk_should_show_the_policy_and_the_warning() {
    let risky = format!(
        "{}[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n",
        unpinned("fetch")
    );
    let (env, team) = policy_setup(&with_policy("web", "1.0.0", &tool("web_fetch", "approve")));
    team.write("servers/fetch.toml", &risky);
    team.commit("more");
    select_codex(&env, "fetch");
    let fetch_policy = serde_json::json!({"default_mode": "approve", "tools": [], "hidden": []});

    // `approve` is blocked until the risk is accepted, and shows the policy.
    let fetch = hash_of(&env, "fetch");
    let value = assert_store_unchanged(&env, &["approve", "fetch", "--expect", &fetch], 1);
    assert_eq!(error_code(&value), "approval_blocked");
    assert_eq!(value["view"]["approval_policy"], fetch_policy);

    // `accept-risk` shows the complete policy and the warning.
    let preview = assert_store_unchanged(
        &env,
        &["--dry-run", "accept-risk", "fetch", "--reason", "ours"],
        0,
    );
    assert_eq!(preview["view"]["approval_policy"], fetch_policy);
    let (code, text, _) = env.text(&["--dry-run", "accept-risk", "fetch", "--reason", "ours"]);
    assert_eq!(code, 0);
    assert!(
        text.contains("approval_policy=default_tools_approval_mode=approve"),
        "{text}"
    );
    assert!(text.contains(&format!("\n  {APPROVE_WARNING}")), "{text}");
    let (code, value, _) = env.json(&[
        "accept-risk",
        "fetch",
        "--reason",
        "ours",
        "--expect",
        &fetch,
    ]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["view"]["approval_policy"], fetch_policy);
    approve(&env, "fetch");
    assert_eq!(state(&env, "fetch"), ("resolved".to_owned(), Value::Null));
}

/// With an explicit store and `DALO_STORE` naming another one, the
/// commands `approve` and `accept-risk` print carry the store flag, so
/// they act on the store the findings are in.
#[test]
fn approval_commands_should_keep_the_store_flag() {
    let (env, _team) = setup();
    select_codex(&env, "fetch");
    let hash = resolved(&env, "fetch")["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    let other = env.root().join("other-store");
    let run = |args: &[&str]| {
        let output = env
            .dalo()
            .env("DALO_STORE", &other)
            .args(["--global", "mcp"])
            .args(args)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let approve = run(&["approve", "fetch", "--expect", &hash]);
    assert!(
        approve.contains(
            "accept the findings first: dalo --global mcp accept-risk fetch --reason <text> --expect "
        ),
        "{approve}"
    );
    let accept = run(&[
        "accept-risk",
        "fetch",
        "--reason",
        "upstream is ours",
        "--expect",
        &hash,
    ]);
    assert!(
        accept.contains("this does not approve it: dalo --global mcp approve fetch --source "),
        "{accept}"
    );
}
