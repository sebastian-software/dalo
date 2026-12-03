//! The neutral `tool_policy` in Codex sync (d-mcp ADR 0009, phase 4 of #28): the
//! deny change in `approval_policy_changes` (`disabled_tools`,
//! `deny_changes`), the inherited-behavior notice, and the re-render of a
//! hand-removed neutral `deny` (fail closed) next to every other difference,
//! which stays entry drift until `sync --harness codex --take-over <server>`.

use super::common;

use std::fs;

use common::{TestEnv, snapshot, stdio};
use serde_json::{Value, json};

/// `read` allowed, `delete` and `wipe` denied.
const TOOLS: &str = "read = \"allow\"\ndelete = \"deny\"\nwipe = \"deny\"\n";

const RESTORED: &str = "a denied tool was removed from `disabled_tools` outside dalo mcp and is denied again; change `tool_policy` to allow it";
const INHERITED: &str =
    "removed approval rules fall back to the server default mode or the tool annotations";

fn definition(tools: &str) -> String {
    format!(
        "{}[tool_policy.tools]\n{tools}",
        stdio("gh", "/usr/local/bin/gh-mcp")
    )
}

/// A store with Codex present (its config file) and `gh` selected for it.
fn setup(tools: &str) -> TestEnv {
    let env = TestEnv::new().without_codex();
    env.init();
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), "").unwrap();
    env.write_local("gh", &definition(tools));
    env.cmd()
        .args(["select", "gh", "--harness", "codex"])
        .assert()
        .success();
    env
}

fn config(env: &TestEnv) -> String {
    fs::read_to_string(env.codex_config()).unwrap()
}

/// Replaces `from` in the Codex config by hand.
fn edit(env: &TestEnv, from: &str, to: &str) {
    let text = config(env);
    assert!(text.contains(from), "`{from}` not in {text}");
    fs::write(env.codex_config(), text.replacen(from, to, 1)).unwrap();
}

fn sync(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["sync", "--harness", "codex"];
    all.extend_from_slice(args);
    let (code, value, _) = env.json(&all);
    (code, value)
}

fn harness(value: &Value) -> &Value {
    &value["data"]["harnesses"][0]
}

fn entry(value: &Value) -> &Value {
    harness(value)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "gh")
        .unwrap_or_else(|| panic!("no entry `gh` in {value:#}"))
}

fn notice(value: &Value) -> String {
    entry(value)["notice"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

const DENIES: &str = "disabled_tools = [\"delete\", \"wipe\"]";

/// A synced store: the entry carries both denies.
fn synced() -> TestEnv {
    let env = setup(TOOLS);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(config(&env).contains(DENIES), "{}", config(&env));
    env
}

#[test]
fn an_add_reports_the_denies_as_a_deny_change() {
    let env = setup(TOOLS);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let changes = &entry(&value)["approval_policy_changes"];
    assert_eq!(changes["kind"], "add");
    assert_eq!(
        changes["after"]["disabled_tools"],
        json!(["delete", "wipe"])
    );
    assert!(
        changes["before"].get("disabled_tools").is_none(),
        "{changes}"
    );
    assert_eq!(
        changes["deny_changes"],
        json!([
            {"tool": "delete", "before": false, "after": true},
            {"tool": "wipe", "before": false, "after": true},
        ])
    );
    let (_, text, _) = env.text(&["sync", "--harness", "codex"]);
    assert!(!text.contains("disabled_tools"), "unchanged: {text}");
}

#[test]
fn a_hand_removed_deny_is_re_rendered_as_an_update() {
    let env = synced();
    let written = config(&env);
    edit(&env, DENIES, "disabled_tools = [\"delete\"]");
    // The dry run plans the re-render and writes nothing.
    let before = snapshot(env.root());
    let (code, value) = sync(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(snapshot(env.root()), before);
    assert_eq!(entry(&value)["operation"], "update");
    assert_eq!(entry(&value)["outcome"], "planned");
    assert!(notice(&value).contains(RESTORED), "{value:#}");
    let (_, text, _) = env.text(&["--dry-run", "sync", "--harness", "codex"]);
    assert!(
        text.contains("approval policy (update): disabled_tools: wipe: absent -> listed"),
        "{text}"
    );
    // The run writes it again: no drift, no take-over, no restart notice.
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value)["operation"], "update");
    assert_eq!(entry(&value)["outcome"], "applied");
    assert_eq!(notice(&value), RESTORED);
    let changes = &entry(&value)["approval_policy_changes"];
    assert_eq!(changes["kind"], "update");
    assert_eq!(changes["take_over_preview"], false);
    assert_eq!(changes["before"]["disabled_tools"], json!(["delete"]));
    assert_eq!(
        changes["deny_changes"],
        json!([{"tool": "wipe", "before": false, "after": true}])
    );
    assert!(
        !harness(&value)["notices"].to_string().contains("restart"),
        "{value:#}"
    );
    assert_eq!(config(&env), written);
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(entry(&value)["operation"], "unchanged");
    // A removed key is every deny missing: re-rendered as well.
    edit(&env, &format!("{DENIES}\n"), "");
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value)["operation"], "update");
    assert_eq!(
        entry(&value)["approval_policy_changes"]["deny_changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(config(&env), written);
}

/// Each hand edit stays entry drift: nothing is written until a take-over.
#[test]
fn every_other_difference_stays_drift() {
    for (from, to, policy_only) in [
        // An added element.
        (
            DENIES,
            "disabled_tools = [\"delete\", \"wipe\", \"extra\"]",
            true,
        ),
        // A changed mode.
        (
            "approval_mode = \"approve\"",
            "approval_mode = \"prompt\"",
            true,
        ),
        // A removed deny next to a non-policy change.
        (
            DENIES,
            "disabled_tools = [\"delete\"]\ntool_timeout_sec = 5",
            false,
        ),
    ] {
        let env = synced();
        edit(&env, from, to);
        let edited = config(&env);
        let (code, value) = sync(&env, &[]);
        assert_eq!(code, 1, "{to}: {value:#}");
        assert_eq!(value["error"]["code"], "sync-blocked");
        assert_eq!(entry(&value)["operation"], "drift", "{to}");
        assert_eq!(config(&env), edited, "{to}");
        let notice = notice(&value);
        assert!(!notice.contains(RESTORED), "{to}: {notice}");
        assert!(notice.contains("dalo mcp sync --take-over gh"), "{notice}");
        assert_eq!(
            notice.contains("in its approval policy only"),
            policy_only,
            "{to}: {notice}"
        );
        if to.contains("extra") {
            assert!(notice.contains("disabled_tools: extra: listed"), "{notice}");
        }
        let (code, value) = sync(&env, &["--take-over", "gh"]);
        assert_eq!(code, 0, "{to}: {value:#}");
        assert!(config(&env).contains(DENIES), "{to}");
    }
}

#[test]
fn removed_denies_report_the_change_and_the_inherited_behavior() {
    let env = synced();
    // `wipe` leaves the policy, `delete` becomes `ask`.
    env.write_local("gh", &definition("read = \"allow\"\ndelete = \"ask\"\n"));
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value)["operation"], "update");
    let changes = &entry(&value)["approval_policy_changes"];
    assert_eq!(
        changes["deny_changes"],
        json!([
            {"tool": "delete", "before": true, "after": false},
            {"tool": "wipe", "before": true, "after": false},
        ])
    );
    assert!(
        changes["after"].get("disabled_tools").is_none(),
        "{changes}"
    );
    assert_eq!(notice(&value), INHERITED);
    assert!(!config(&env).contains("disabled_tools"), "{}", config(&env));
    // A changed permission that keeps a rule states no fallback.
    env.write_local("gh", &definition("read = \"deny\"\ndelete = \"ask\"\n"));
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(entry(&value)["notice"], Value::Null, "{value:#}");
    // Dropping the whole policy is reported in the native scope: the modes
    // that leave are changes, the denies that leave are no deny change.
    env.write_local("gh", &stdio("gh", "/usr/local/bin/gh-mcp"));
    let (code, value) = sync(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    let changes = &entry(&value)["approval_policy_changes"];
    assert_eq!(changes["kind"], "update");
    assert!(changes.get("deny_changes").is_none(), "{changes}");
    assert!(!config(&env).contains("disabled_tools"), "{}", config(&env));
}
