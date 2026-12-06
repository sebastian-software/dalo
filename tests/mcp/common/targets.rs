//! Helpers for the target registry tests.

use std::fs;
use std::path::PathBuf;

use super::TestEnv;

/// The definition of the server `one`.
pub const SERVER: &str =
    "name = \"one\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\nargs = [\"server.js\"]\n";

/// Registers the target `id` for `harness` with the configuration directory
/// `<root>/<id>` and returns that directory.
pub fn add(env: &TestEnv, id: &str, harness: &str) -> PathBuf {
    let root = env.root().join(id);
    fs::create_dir_all(&root).unwrap();
    // A Codex file establishes presence without putting a real CLI on PATH.
    if harness == "codex" {
        fs::write(root.join("config.toml"), "").unwrap();
    }
    env.cmd()
        .args(["target", "add", id, "--harness", harness, "--config-dir"])
        .arg(&root)
        .assert()
        .success();
    root
}

/// An initialized store whose local source offers `one`.
pub fn setup() -> TestEnv {
    let env = TestEnv::new();
    env.init();
    env.write_local("one", SERVER);
    env
}
