//! CLI coverage of the target registry.

use crate::common::targets::{add, setup};
use crate::common::{ok as json_ok, snapshot};

#[test]
fn registry_previews_and_invalid_selectors_are_non_mutating() {
    let env = setup();
    let before = snapshot(env.root());
    env.cmd()
        .args([
            "target",
            "add",
            "work",
            "--harness",
            "codex",
            "--config-dir",
            "new-root",
            "--dry-run",
        ])
        .assert()
        .success();
    assert_eq!(before, snapshot(env.root()));
    for args in [
        vec!["sync", "--target", "unknown"],
        vec![
            "target",
            "add",
            "default-codex",
            "--harness",
            "codex",
            "--config-dir",
            "x",
        ],
    ] {
        env.cmd().args(args).assert().code(3);
        assert_eq!(before, snapshot(env.root()));
    }
    add(&env, "work", "codex");
    let before = snapshot(env.root());
    for args in [
        vec!["select", "one", "--target", "work", "--harness", "claude"],
        vec!["source", "list", "--target", "work"],
        vec!["uninstall", "--target", "work", "--purge", "--apply"],
    ] {
        env.cmd().args(args).assert().code(3);
        assert_eq!(before, snapshot(env.root()));
    }
    json_ok(&env, &["target", "list"]);
    let value = json_ok(&env, &["target", "show", "work"]);
    assert_eq!(value["data"]["targets"][0]["target"], "work");
}
