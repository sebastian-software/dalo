//! Inherited Dalo sources in the read-only health views: the doctor checks
//! `approvals` (orphaned approvals), `git` and `pending_approval`; the
//! `orphaned_approval` problem of `resolve` and `sync`; and how `status` and
//! `inventory` show held and revoked servers in text form. Every team source
//! is a local repository; no test uses the network.

use super::common;

use std::fs;

use crate::common::inherited::{self, approve, hash_of, pinned};
use crate::common::{ok, store};
use common::{Team, TestEnv, snapshot};
use serde_json::Value;

/// A store with Codex present and the inherited team source `personal`
/// offering `github` (clean) and `fetch` (unpinned), both selected for Codex.
fn setup() -> (TestEnv, Team) {
    let (env, team) = inherited::setup();
    for name in ["github", "fetch"] {
        ok(&env, &["select", name, "--harness", "codex"]);
    }
    (env, team)
}

fn accept_and_approve_fetch(env: &TestEnv) {
    let hash = hash_of(env, "fetch");
    ok(
        env,
        &[
            "accept-risk",
            "fetch",
            "--reason",
            "ours",
            "--expect",
            &hash,
        ],
    );
    approve(env, "fetch");
}

/// The doctor checks of one kind.
fn checks<'v>(value: &'v Value, id: &str) -> Vec<&'v Value> {
    value["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == id)
        .collect()
}

/// The one check of a kind.
fn check<'v>(value: &'v Value, id: &str) -> &'v Value {
    let found = checks(value, id);
    assert_eq!(found.len(), 1, "{id}: {value:#}");
    found[0]
}

fn doctor(env: &TestEnv) -> (i32, Value) {
    let (code, value, _) = env.json(&["doctor"]);
    (code, value)
}

/// `(code, server, source)` of every problem of a `resolve`.
fn problems(env: &TestEnv) -> Vec<(String, Value, Value)> {
    let value = ok(env, &["resolve"]);
    value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| {
            (
                problem["code"].as_str().unwrap().to_owned(),
                problem["server"].clone(),
                problem["source"].clone(),
            )
        })
        .collect()
}

fn orphaned(env: &TestEnv) -> Vec<String> {
    problems(env)
        .into_iter()
        .filter(|(code, _, _)| code == "orphaned_approval")
        .map(|(_, server, source)| {
            format!("{}/{}", source.as_str().unwrap(), server.as_str().unwrap())
        })
        .collect()
}

#[test]
fn doctor_should_report_git_approvals_and_pending_approval() {
    let (env, team) = setup();
    let (code, value) = doctor(&env);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(check(&value, "approvals")["severity"], "ok");
    let git = check(&value, "git");
    assert_eq!(git["severity"], "ok");
    let id = format!("`{}`", team.id);
    assert!(git["message"].as_str().unwrap().contains(&id), "{git}");
    // Both selected servers wait for approval; one `warn` each.
    let pending = checks(&value, "pending_approval");
    let servers: Vec<&str> = pending
        .iter()
        .map(|check| check["server"].as_str().unwrap())
        .collect();
    assert_eq!(servers, ["fetch", "github"]);
    for check in &pending {
        assert_eq!(check["severity"], "warn");
        assert!(
            check["hint"].as_str().unwrap().contains("--dry-run"),
            "{check}"
        );
    }

    // Approved and accepted: nothing waits.
    approve(&env, "github");
    accept_and_approve_fetch(&env);
    let (_, value) = doctor(&env);
    let pending = check(&value, "pending_approval");
    assert_eq!(pending["severity"], "ok");

    // An acceptance whose findings hash no longer matches: risk not accepted.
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
    let (code, value) = doctor(&env);
    assert_eq!(code, 0);
    let pending = check(&value, "pending_approval");
    assert_eq!(pending["severity"], "warn");
    assert_eq!(pending["server"], "fetch");
    assert!(
        pending["message"]
            .as_str()
            .unwrap()
            .contains("audit findings")
    );
    assert!(
        pending["hint"]
            .as_str()
            .unwrap()
            .contains("accept-risk fetch")
    );

    // A revoked server is the user's decision, not a pending approval.
    ok(&env, &["revoke", "fetch"]);
    let (_, value) = doctor(&env);
    assert_eq!(check(&value, "pending_approval")["severity"], "ok");
}

#[test]
fn doctor_should_warn_when_git_is_missing_and_never_run_it() {
    let (env, _team) = setup();
    let before = snapshot(&store(&env));
    let output = env
        .cmd()
        .env("PATH", env.root().join("empty-bin"))
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let git = check(&value, "git");
    assert_eq!(git["severity"], "warn");
    assert_eq!(git["code"], "git_not_found");
    assert!(git["hint"].as_str().unwrap().contains("inherited"));
    // Read-only work goes on without git.
    let output = env
        .cmd()
        .env("PATH", env.root().join("empty-bin"))
        .args(["--json", "resolve"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(snapshot(&store(&env)), before);

    // Without a Git source, a missing git is fine.
    let plain = TestEnv::new();
    plain.init();
    let (code, value) = doctor(&plain);
    assert_eq!(code, 0, "{value:#}");
    let git = check(&value, "git");
    assert_eq!(git["severity"], "ok");
    assert!(git["message"].as_str().unwrap().contains("not needed"));
    assert_eq!(check(&value, "approvals")["severity"], "ok");
    assert_eq!(check(&value, "pending_approval")["severity"], "ok");
}

#[test]
fn doctor_should_report_corrupt_approvals_as_errors() {
    let (env, _team) = setup();
    approve(&env, "github");
    let approvals = store(&env).join("approvals.toml");
    fs::write(&approvals, "schema_version = 2\nbogus = 1\n").unwrap();
    let (code, value) = doctor(&env);
    assert_eq!(code, 1, "{value:#}");
    let check_approvals = check(&value, "approvals");
    assert_eq!(check_approvals["severity"], "error");
    assert_eq!(check_approvals["code"], "approvals_corrupt");
    assert!(checks(&value, "drift").is_empty());
    assert_eq!(
        fs::read_to_string(&approvals).unwrap(),
        "schema_version = 2\nbogus = 1\n"
    );
}

#[test]
fn approvals_of_schema_1_should_be_unsupported_and_a_url_key_is_corrupt() {
    let (env, team) = setup();
    approve(&env, "github");
    let approvals = store(&env).join("approvals.toml");
    let written = fs::read_to_string(&approvals).unwrap();
    assert!(written.starts_with("schema_version = 2\n"), "{written}");
    assert!(!written.contains("url"), "{written}");
    let with_url = written.replacen(
        "server = \"github\"\n",
        &format!("server = \"github\"\nurl = \"{}\"\n", team.url),
        1,
    );
    // Schema 1 bound entries to a stored URL; it has no reader.
    for (text, code) in [
        (
            with_url.replacen("schema_version = 2", "schema_version = 1", 1),
            "schema_unsupported",
        ),
        (with_url.clone(), "approvals_corrupt"),
    ] {
        fs::write(&approvals, &text).unwrap();
        let (_, value) = doctor(&env);
        assert_eq!(check(&value, "approvals")["code"], code, "{value:#}");
        let (exit, value, _) = env.json(&["approve", "github", "--source", &team.id, "--dry-run"]);
        assert_eq!(exit, 1, "{value:#}");
        assert_eq!(value["error"]["reason"], code, "{value:#}");
        assert_eq!(fs::read_to_string(&approvals).unwrap(), text);
    }
}

#[test]
fn orphaned_approvals_should_be_reported_when_the_source_is_removed() {
    let (env, team) = setup();
    approve(&env, "github");
    accept_and_approve_fetch(&env);
    assert!(orphaned(&env).is_empty());

    // Removing the source keeps its approvals; they are orphaned.
    let output = env
        .dalo()
        .args(["source", "remove", "personal", "--force"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let id = &team.id;
    assert_eq!(
        orphaned(&env),
        [format!("{id}/fetch"), format!("{id}/github")]
    );
    let (code, value, _) = env.json(&["sync", "--harness", "codex", "--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    let codes: Vec<&str> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|problem| problem["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"orphaned_approval"), "{codes:?}");
    let (code, value) = doctor(&env);
    assert_eq!(code, 0, "{value:#}");
    let found = checks(&value, "approvals");
    assert_eq!(found.len(), 2, "{value:#}");
    for check in found {
        assert_eq!(check["severity"], "warn");
        assert_eq!(check["code"], "orphaned_approval");
        let quoted = format!("`{id}`");
        assert!(
            check["message"].as_str().unwrap().contains(&quoted),
            "{check}"
        );
    }
    let (_, text, _) = env.text(&["resolve"]);
    assert!(text.contains("orphaned"), "{text}");
}

#[test]
fn status_and_inventory_should_show_held_and_revoked_servers_in_text() {
    let (env, team) = setup();
    approve(&env, "github");
    accept_and_approve_fetch(&env);
    ok(&env, &["sync", "--harness", "codex"]);
    team.write("servers/github.toml", pinned("github", "2.0.0"));
    team.commit("bump");
    ok(&env, &["revoke", "fetch"]);

    let (code, text, _) = env.text(&["status"]);
    assert_eq!(code, 0);
    let line = |name: &str| {
        text.lines()
            .find(|line| line.trim_start().starts_with(&format!("{name}\t")))
            .unwrap_or_else(|| panic!("no line for {name}:\n{text}"))
            .to_owned()
    };
    // The first five columns: name, desired state, record, actual entry
    // and the next sync's operation.
    let columns = |name: &str| -> Vec<String> {
        line(name)
            .trim_start()
            .split('\t')
            .take(5)
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        columns("github"),
        [
            "github",
            "desired=held (pending_approval)",
            "recorded=owned",
            "actual=present",
            "next sync: held"
        ]
    );
    assert_eq!(
        columns("fetch"),
        [
            "fetch",
            "desired=revoked",
            "recorded=owned",
            "actual=present",
            "next sync: remove"
        ]
    );

    // The inventory classifies by ownership and content: both stay managed.
    let (code, text, _) = env.text(&["inventory"]);
    assert_eq!(code, 0);
    for name in ["github", "fetch"] {
        let entry = text
            .lines()
            .find(|line| line.trim_start().starts_with(&format!("{name}\t")))
            .unwrap_or_else(|| panic!("no line for {name}:\n{text}"));
        assert!(entry.contains("\tmanaged"), "{entry}");
    }

    // The next sync keeps the held entry and removes the revoked one.
    let before = fs::read_to_string(env.codex_config()).unwrap();
    assert!(before.contains("[mcp_servers.fetch]"));
    ok(&env, &["sync", "--harness", "codex"]);
    let after = fs::read_to_string(env.codex_config()).unwrap();
    assert!(after.contains("github-mcp@1.0.0"), "{after}");
    assert!(!after.contains("[mcp_servers.fetch]"), "{after}");
}
