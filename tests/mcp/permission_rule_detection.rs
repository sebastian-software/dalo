//! Read-only detection of missing owned permission rules (d-mcp ADR 0009, phase 3
//! of #28): `status` reports `permission_rules` per Claude Code entry and
//! `doctor` a `permission-rules` check, from rule records in `state.toml`
//! and the target's user `settings.json`. Sync cannot write rules yet, so
//! the tests write both files directly. Nothing is ever written to the
//! settings file, and none of its foreign elements, keys or values (all
//! `CANARY`) reaches the output.

use super::common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{CANARY, TestEnv, stdio};
use serde_json::{Value, json};

/// The rule records of the tests: `(array, rule, status)`, in canonical
/// order (array, then rule).
const RECORDS: &[(&str, &str, &str)] = &[
    ("allow", "mcp__one__read", "owned"),
    ("ask", "mcp__one__write", "owned"),
    ("deny", "mcp__one__delete", "owned"),
    ("deny", "mcp__one__purge", "pending"),
];

/// A settings file with the owned `ask` but not the owned `deny` (or the
/// owned `allow`), and foreign canaries everywhere else.
const MISSING_DENY: &str = r#"{
  "CANARY_KEY": "CANARY_VALUE",
  "env": { "CANARY_ENV": "CANARY_SECRET" },
  "permissions": {
    "allow": ["CANARY_ALLOW"],
    "ask": ["CANARY_ASK", "mcp__one__write"],
    "deny": ["CANARY_DENY", "mcp__one__delete_CANARY"],
    "defaultMode": "CANARY_MODE"
  }
}
"#;

/// Every owned `deny` and `ask` is present (the owned `allow` is not).
const ALL_PRESENT: &str = r#"{
  "CANARY_KEY": "CANARY_VALUE",
  "permissions": {
    "ask": ["mcp__one__write"],
    "deny": ["CANARY_DENY", "mcp__one__delete"]
  }
}
"#;

/// `state.toml` (schema 1, so the records belong to `default-claude`) with
/// the given rule records for `settings`.
fn rule_state(settings: &Path, records: &[(&str, &str, &str)]) -> String {
    let mut text = "schema_version = 2\n".to_owned();
    for (array, rule, status) in records {
        text.push_str(&format!(
            "\n[[records]]\nkind = \"permission-rule\"\ntarget = \"default-claude\"\nharness = \"claude\"\n\
             settings = \"{}\"\narray = \"{array}\"\nrule = \"{rule}\"\nstatus = \"{status}\"\n",
            settings.display()
        ));
        if *status == "pending" {
            text.push_str("op = \"add\"\nprior_count = 0\n");
        }
        text.push_str("time = 7\nversion = \"0.1.0\"\n");
    }
    text
}

/// An initialized store that selects `one` and `two` for both harnesses,
/// with the rule records of `one` recorded for `recorded`. Returns the
/// target's user settings path.
fn store(env: &TestEnv, recorded: Option<&Path>, records: &[(&str, &str, &str)]) -> PathBuf {
    env.init();
    for name in ["one", "two"] {
        env.write_local(name, &stdio(name, "x"));
        env.cmd().args(["select", name]).assert().success();
    }
    let settings = env.claude_dir().join("settings.json");
    fs::write(
        env.default_store().join("state.toml"),
        rule_state(recorded.unwrap_or(&settings), records),
    )
    .unwrap();
    settings
}

/// Every path below `root` with its bytes, or a symlink's target, so a
/// dangling symlink is part of the snapshot too.
fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let metadata = fs::symlink_metadata(&path).unwrap();
        if metadata.file_type().is_symlink() {
            let target = fs::read_link(&path).unwrap();
            entries.push((path, target.into_os_string().into_encoded_bytes()));
        } else if metadata.is_dir() {
            entries.push((path.clone(), Vec::new()));
            for entry in fs::read_dir(&path).unwrap() {
                stack.push(entry.unwrap().path());
            }
        } else {
            let bytes = fs::read(&path).unwrap();
            entries.push((path, bytes));
        }
    }
    entries.sort();
    entries
}

fn entry<'a>(value: &'a Value, harness: &str, name: &str) -> &'a Value {
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["harness"] == harness)
        .flat_map(|item| item["entries"].as_array().unwrap())
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no {harness} entry {name}: {value:#}"))
}

fn rule_checks(value: &Value) -> Vec<&Value> {
    value["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "permission-rules")
        .collect()
}

/// Runs `status` and `doctor` in both forms; every run exits 0, nothing
/// below the temporary root changes, and no canary reaches any stream.
/// Returns the JSON documents of `status` and `doctor` and their text.
fn observe(env: &TestEnv) -> (Value, Value, String) {
    let before = tree(env.root());
    let (code, status, err) = env.json(&["status"]);
    assert_eq!(code, 0, "{status:#}\n{err}");
    let mut seen = format!("{status}\n{err}");
    let (code, doctor, err) = env.json(&["doctor"]);
    assert_eq!(code, 0, "{doctor:#}\n{err}");
    seen.push_str(&format!("{doctor}\n{err}"));
    let mut text = String::new();
    for args in [&["status"][..], &["doctor"]] {
        let (code, out, err) = env.text(args);
        assert_eq!(code, 0, "{args:?}: {out}\n{err}");
        text.push_str(&format!("{out}\n{err}\n"));
    }
    seen.push_str(&text);
    assert!(!seen.contains(CANARY), "a canary leaked:\n{seen}");
    assert_eq!(before, tree(env.root()), "status or doctor wrote a file");
    (status, doctor, text)
}

#[test]
fn a_missing_owned_deny_is_reported_also_through_a_symlink() {
    for symlinked in [false, true] {
        let env = TestEnv::new();
        let settings = store(&env, None, RECORDS);
        if symlinked {
            let real = env.root().join("dotfiles").join("settings.json");
            fs::create_dir_all(real.parent().unwrap()).unwrap();
            fs::write(&real, MISSING_DENY).unwrap();
            std::os::unix::fs::symlink(&real, &settings).unwrap();
        } else {
            fs::write(&settings, MISSING_DENY).unwrap();
        }
        let (status, doctor, text) = observe(&env);
        // The owned `allow` and the pending `deny` are not reported.
        assert_eq!(
            entry(&status, "claude", "one")["permission_rules"],
            json!({
                "state": "missing",
                "missing": [{ "array": "deny", "rule": "mcp__one__delete" }],
                "reason": null,
            }),
            "symlinked: {symlinked}"
        );
        assert_eq!(
            entry(&status, "claude", "two")["permission_rules"],
            json!(null)
        );
        assert_eq!(
            entry(&status, "codex", "one")["permission_rules"],
            json!(null)
        );
        // Not a blocking gap: the planned operation is the usual one.
        assert_eq!(
            entry(&status, "claude", "one")["operation"],
            entry(&status, "claude", "two")["operation"]
        );
        let checks = rule_checks(&doctor);
        assert_eq!(checks.len(), 1, "{doctor:#}");
        let check = checks[0];
        assert_eq!(check["severity"], "warn");
        assert_eq!(check["harness"], "claude");
        assert_eq!(check["server"], "one");
        assert_eq!(check["code"], json!(null));
        let message = check["message"].as_str().unwrap();
        assert!(message.contains("`mcp__one__delete` (deny)"), "{message}");
        assert!(!message.contains("mcp__one__read"), "{message}");
        assert!(!message.contains("mcp__one__purge"), "{message}");
        let hint = check["hint"].as_str().unwrap();
        for part in ["`dalo mcp sync`", "`claude doctor`", "\"Invalid settings\""] {
            assert!(hint.contains(part), "{hint}");
        }
        assert!(
            text.contains("permission rules missing: deny mcp__one__delete"),
            "{text}"
        );
        assert!(text.contains("warn\tpermission-rules\tclaude"), "{text}");
    }
}

#[test]
fn present_rules_are_ok_and_a_missing_file_misses_them() {
    let env = TestEnv::new();
    let settings = store(&env, None, RECORDS);
    fs::write(&settings, ALL_PRESENT).unwrap();
    let (status, doctor, text) = observe(&env);
    assert_eq!(
        entry(&status, "claude", "one")["permission_rules"],
        json!({ "state": "ok", "missing": [], "reason": null })
    );
    let checks = rule_checks(&doctor);
    assert_eq!(checks.len(), 1, "{doctor:#}");
    assert_eq!(checks[0]["severity"], "ok");
    assert_eq!(checks[0]["server"], json!(null));
    assert!(
        checks[0]["hint"]
            .as_str()
            .unwrap()
            .contains("`claude doctor`")
    );
    assert!(!text.contains("permission rules"), "{text}");

    fs::remove_file(&settings).unwrap();
    let (status, doctor, _) = observe(&env);
    assert_eq!(
        entry(&status, "claude", "one")["permission_rules"],
        json!({
            "state": "missing",
            "missing": [
                { "array": "ask", "rule": "mcp__one__write" },
                { "array": "deny", "rule": "mcp__one__delete" },
            ],
            "reason": null,
        })
    );
    assert_eq!(rule_checks(&doctor)[0]["severity"], "warn");
    assert!(!settings.exists(), "the settings file was created");
}

#[test]
fn a_refused_settings_file_cannot_be_verified_and_is_never_missing() {
    let cases: &[(&str, Option<&str>)] = &[
        (
            "invalid-json",
            Some("{ \"CANARY_KEY\": 1, \"permissions\": { \"deny\": [] }, }\n"),
        ),
        (
            "duplicate-key",
            Some(
                "{ \"permissions\": { \"deny\": [\"mcp__one__delete\"] },\n  \
                 \"permissions\": { \"ask\": [\"CANARY_ASK\"] } }\n",
            ),
        ),
        (
            "permissions-not-an-object",
            Some("{ \"permissions\": [\"CANARY_ARRAY\"] }\n"),
        ),
        ("dangling-symlink", None),
    ];
    for (reason, contents) in cases {
        let env = TestEnv::new();
        let settings = store(&env, None, RECORDS);
        match contents {
            Some(contents) => fs::write(&settings, contents).unwrap(),
            None => {
                std::os::unix::fs::symlink(env.root().join("CANARY_TARGET.json"), &settings)
                    .unwrap();
            }
        }
        let (status, doctor, text) = observe(&env);
        assert_eq!(
            entry(&status, "claude", "one")["permission_rules"],
            json!({ "state": "cannot-verify", "missing": [], "reason": reason }),
        );
        let checks = rule_checks(&doctor);
        assert_eq!(checks.len(), 1, "{doctor:#}");
        assert_eq!(checks[0]["severity"], "warn");
        assert_eq!(checks[0]["server"], "one");
        assert_eq!(checks[0]["code"], *reason);
        let message = checks[0]["message"].as_str().unwrap();
        assert!(message.contains("cannot verify"), "{message}");
        assert!(!message.contains("missing"), "{message}");
        assert!(
            text.contains(&format!("permission rules: cannot verify ({reason})")),
            "{text}"
        );
        if contents.is_none() {
            assert!(!env.root().join("CANARY_TARGET.json").exists());
        }
    }
}

#[test]
fn rules_recorded_for_another_settings_file_cannot_be_verified() {
    let env = TestEnv::new();
    let elsewhere = env.root().join("elsewhere").join("settings.json");
    let settings = store(&env, Some(&elsewhere), RECORDS);
    fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
    fs::write(&elsewhere, ALL_PRESENT).unwrap();
    fs::write(&settings, ALL_PRESENT).unwrap();
    let (status, doctor, _) = observe(&env);
    assert_eq!(
        entry(&status, "claude", "one")["permission_rules"],
        json!({ "state": "cannot-verify", "missing": [], "reason": "location-changed" }),
    );
    let checks = rule_checks(&doctor);
    assert_eq!(checks[0]["code"], "location-changed");
    assert_eq!(checks[0]["severity"], "warn");
}

#[test]
fn without_owned_deny_or_ask_records_nothing_is_reported() {
    // No rule record at all, and only an owned `allow` and a pending `deny`.
    let without = &[];
    let ignored = &[
        ("allow", "mcp__one__read", "owned"),
        ("deny", "mcp__one__purge", "pending"),
    ];
    for records in [&without[..], &ignored[..]] {
        let env = TestEnv::new();
        let settings = store(&env, None, records);
        fs::write(&settings, MISSING_DENY).unwrap();
        let (status, doctor, text) = observe(&env);
        for harness in status["data"]["harnesses"].as_array().unwrap() {
            for entry in harness["entries"].as_array().unwrap() {
                let object = entry.as_object().unwrap();
                assert_eq!(object["permission_rules"], json!(null), "{entry:#}");
            }
        }
        assert!(rule_checks(&doctor).is_empty(), "{doctor:#}");
        assert!(
            !text.contains("permission rules") && !text.contains("permission-rules"),
            "{text}"
        );
    }
}
