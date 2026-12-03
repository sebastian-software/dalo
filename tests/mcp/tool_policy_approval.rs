//! The neutral `tool_policy` in the approval flow of a Git source (d-mcp ADR 0009,
//! phase 4 of #28): a policy change is a hash change (`hold(pending-
//! approval)` until `approve --expect <new hash>`), `source refresh` shows
//! the pin-to-pin `tool_policy` diff and warns about a new `allow`,
//! `approve` warns about every new neutral `allow` (`new_allows`), the
//! rollback guard drops an earlier hash that lacks a new `deny`
//! (`lost-deny`, a native `enabled_tools` or `disabled_tools` included) or
//! allows a tool on Claude Code beyond it (also when the new hash approves
//! every Codex tool), and `approve --all-from` shows the conflicting manual
//! permission rules.

use super::common;

use std::fs;

use common::{Remote, TestEnv, snapshot};
use serde_json::{Value, json};

const ALLOW_WARNING: &str =
    "new `allow` in tool_policy: read: the harnesses call this tool without asking for approval";

fn web(tail: &str) -> String {
    format!(
        "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"web-mcp@1.0.0\"]\n{tail}"
    )
}

fn neutral(tools: &str) -> String {
    web(&format!("[tool_policy.tools]\n{tools}"))
}

/// A store with Codex present and a remote `personal` offering `web` with
/// `definition`, registered as a Git source; `web` selected for Codex.
fn setup(definition: &str, trusted: bool) -> (TestEnv, Remote) {
    let env = TestEnv::new().with_git();
    let git = env.git_bin();
    let env = env.with_path(&[git]);
    env.init();
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();
    let remote = env.remote("personal");
    remote.write("servers/web.toml", definition);
    remote.commit("first");
    let url = remote.url();
    let mut args = vec!["source", "add-git", url.as_str(), "--id", "personal"];
    if trusted {
        args.push("--trusted");
    }
    let (code, value, err) = env.json(&args);
    assert_eq!(code, 0, "{value} {err}");
    env.cmd()
        .args(["select", "web", "--harness", "codex"])
        .assert()
        .success();
    (env, remote)
}

fn resolved(env: &TestEnv) -> Value {
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0, "{value}");
    value["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == "web")
        .unwrap()
        .clone()
}

fn hash(env: &TestEnv) -> String {
    resolved(env)["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn approve(env: &TestEnv) -> Value {
    let hash = hash(env);
    let (code, value, err) = env.json(&["approve", "web", "--expect", &hash]);
    assert_eq!(code, 0, "{value} {err}");
    value
}

fn sync(env: &TestEnv) -> Value {
    let (code, value, err) = env.json(&["sync", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#} {err}");
    value
}

fn sync_entry(value: &Value) -> &Value {
    &value["data"]["harnesses"][0]["entries"][0]
}

fn store(env: &TestEnv) -> std::path::PathBuf {
    env.default_store()
}

#[test]
fn a_policy_change_holds_the_server_until_the_new_hash_is_approved() {
    let (env, remote) = setup(&neutral("read = \"ask\"\ndelete = \"deny\"\n"), false);
    // The first approval: no `allow`, so nothing new.
    let (code, preview, _) = env.json(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0, "{preview}");
    assert_eq!(preview["data"]["new_allows"], json!([]));
    let first = hash(&env);
    approve(&env);
    let value = sync(&env);
    assert_eq!(sync_entry(&value)["operation"], "add");
    let written = fs::read_to_string(env.codex_config()).unwrap();

    // `read` becomes `allow`, `wipe` is denied: a new hash.
    remote.write(
        "servers/web.toml",
        neutral("read = \"allow\"\ndelete = \"deny\"\nwipe = \"deny\"\n"),
    );
    remote.commit("allow read");
    let before = snapshot(&store(&env));
    let (code, text, _) = env.text(&["--dry-run", "source", "refresh", "personal"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(snapshot(&store(&env)), before);
    for line in [
        "tool_policy: read: ask -> allow",
        "tool_policy: wipe: absent -> deny",
        ALLOW_WARNING,
        "approval policy: disabled_tools: wipe: absent -> listed",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    let change = &value["data"]["changes"][0];
    assert_eq!(change["approval"], "pending-approval");
    assert_eq!(
        change["tool_policy_changes"],
        json!({
            "tools": [
                {"tool": "read", "before": "ask", "after": "allow"},
                {"tool": "wipe", "before": null, "after": "deny"},
            ],
            "limit_to": null,
        })
    );
    assert_eq!(
        change["approval_policy_changes"]["deny_changes"],
        json!([{"tool": "wipe", "before": false, "after": true}])
    );
    let second = hash(&env);
    assert_ne!(first, second);
    assert_eq!(resolved(&env)["status"], "hold");
    assert_eq!(resolved(&env)["reason"], "pending-approval");
    // Held: sync leaves the entry as it is.
    let value = sync(&env);
    assert_eq!(sync_entry(&value)["operation"], "held");
    assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), written);

    // `approve` warns about the new `allow`, and the guard drops the
    // earlier hash, which lacks the new `deny`.
    let (code, preview, _) = env.json(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0, "{preview}");
    assert_eq!(preview["data"]["new_allows"], json!(["read"]));
    let dropped = json!([{"definition_hash": first, "reason": "lost-deny"}]);
    assert_eq!(preview["data"]["dropped_hashes"], dropped);
    let (_, text, _) = env.text(&["--dry-run", "approve", "web"]);
    assert!(text.contains(ALLOW_WARNING), "{text}");
    assert!(
        text.contains("its definition lacks a `deny` this one has"),
        "{text}"
    );
    // `--expect` binds the new hash.
    let (code, value, _) = env.json(&["approve", "web", "--expect", &first]);
    assert_eq!(code, 3, "{value}");
    assert_eq!(value["error"]["code"], "approval-changed");
    let value = approve(&env);
    assert_eq!(value["data"]["dropped_hashes"], dropped);
    assert_eq!(value["data"]["new_allows"], json!(["read"]));
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains(&first) && approvals.contains(&second));
    // Approved again: nothing new to warn about.
    let (_, preview, _) = env.json(&["--dry-run", "approve", "web"]);
    assert_eq!(preview["data"]["new_allows"], json!([]));
    let value = sync(&env);
    assert_eq!(sync_entry(&value)["operation"], "update");
    let config = fs::read_to_string(env.codex_config()).unwrap();
    assert!(
        config.contains("disabled_tools = [\"delete\", \"wipe\"]"),
        "{config}"
    );

    // A rollback to the first definition needs a new review.
    remote.write(
        "servers/web.toml",
        neutral("read = \"ask\"\ndelete = \"deny\"\n"),
    );
    remote.commit("rollback");
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["changes"][0]["approval"], "pending-approval");
}

#[test]
fn native_denies_drop_an_earlier_policy_without_them() {
    // (a) A native `disabled_tools` next to `approve` for every tool.
    let (env, remote) = setup(&neutral("x = \"ask\"\n"), false);
    let first = hash(&env);
    approve(&env);
    remote.write(
        "servers/web.toml",
        web("[harness.codex]\ndefault_tools_approval_mode = \"approve\"\ndisabled_tools = [\"x\"]\n"),
    );
    remote.commit("native");
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    // The policy is dropped: every tool leaves it.
    assert_eq!(
        value["data"]["changes"][0]["tool_policy_changes"]["tools"],
        json!([{"tool": "x", "before": "ask", "after": null}])
    );
    let value = approve(&env);
    assert_eq!(
        value["data"]["dropped_hashes"],
        json!([{"definition_hash": first, "reason": "lost-deny"}])
    );
    // Without `tool_policy`, no `new_allows` key.
    assert!(value["data"].get("new_allows").is_none(), "{value}");

    // (b) A native `enabled_tools` against an earlier policy that allows
    // `b`.
    let (env, remote) = setup(&neutral("a = \"ask\"\nb = \"allow\"\n"), false);
    let first = hash(&env);
    approve(&env);
    remote.write(
        "servers/web.toml",
        web("[harness.codex]\nenabled_tools = [\"a\"]\n"),
    );
    remote.commit("enabled");
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    let value = approve(&env);
    let dropped = value["data"]["dropped_hashes"].as_array().unwrap();
    assert_eq!(dropped.len(), 1, "{value}");
    assert_eq!(dropped[0]["definition_hash"], first.as_str());
    assert_eq!(dropped[0]["reason"], "broader-approve");
}

#[test]
fn approving_every_codex_tool_drops_an_earlier_claude_code_allow() {
    // The first hash allows `x` on both clients.
    let (env, remote) = setup(&neutral("x = \"allow\"\n"), false);
    let first = hash(&env);
    approve(&env);
    // The new hash has no `tool_policy` and approves every Codex tool:
    // nothing is broader on Codex, but the Claude Code `allow` is.
    remote.write(
        "servers/web.toml",
        web("[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n"),
    );
    remote.commit("approve every tool");
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    let dropped = json!([{"definition_hash": first, "reason": "broader-approve"}]);
    let (code, preview, _) = env.json(&["--dry-run", "approve", "web"]);
    assert_eq!(code, 0, "{preview}");
    assert_eq!(preview["data"]["dropped_hashes"], dropped);
    let value = approve(&env);
    assert_eq!(value["data"]["dropped_hashes"], dropped);
    let approvals = fs::read_to_string(store(&env).join("approvals.toml")).unwrap();
    assert!(!approvals.contains(&first), "{approvals}");

    // A rollback to the first definition needs a new review, so it
    // never silently restores the Claude Code `allow`.
    remote.write("servers/web.toml", neutral("x = \"allow\"\n"));
    remote.commit("rollback");
    let (code, value, _) = env.json(&["source", "refresh", "personal"]);
    assert_eq!(code, 0, "{value}");
    assert_eq!(value["data"]["changes"][0]["approval"], "pending-approval");
    assert_eq!(hash(&env), first);
}

#[test]
fn approve_all_from_shows_new_allows_and_permission_rule_conflicts() {
    let (env, _remote) = setup(&neutral("read = \"allow\"\nwipe = \"deny\"\n"), true);
    // A manual `deny` contradicts the policy's `allow` in the user settings.
    fs::create_dir_all(env.claude_dir()).unwrap();
    fs::write(
        env.claude_dir().join("settings.json"),
        json!({"permissions": {"deny": ["mcp__web__read"]}}).to_string(),
    )
    .unwrap();
    let (code, value, _) = env.json(&["--dry-run", "approve", "--all-from", "personal"]);
    assert_eq!(code, 0, "{value}");
    let item = &value["data"]["approved"][0];
    assert_eq!(item["new_allows"], json!(["read"]));
    let conflicts = &item["permission_rule_conflicts"];
    assert_eq!(
        conflicts["settings"],
        json!(env.claude_dir().join("settings.json").to_string_lossy())
    );
    assert_eq!(
        conflicts["conflicts"],
        json!([{"kind": "contradicting", "source": "user-settings", "array": "deny", "rule": "mcp__web__read"}])
    );
    let (_, text, _) = env.text(&["--dry-run", "approve", "--all-from", "personal"]);
    assert!(text.contains(ALLOW_WARNING), "{text}");
    assert!(
        text.contains(
            "permission rule conflict (contradicting, user-settings): deny mcp__web__read"
        ),
        "{text}"
    );
}
