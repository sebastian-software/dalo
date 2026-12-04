//! Helpers for the approval, audit and health tests of an inherited Dalo
//! team source.

use std::fs;

use serde_json::Value;

use super::{Team, TestEnv};

/// A clean definition: `npx` with an exact version.
pub fn pinned(name: &str, version: &str) -> String {
    format!(
        "name = \"{name}\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"{name}-mcp@{version}\"]\n"
    )
}

/// A definition with an audit finding: `uvx` without a version.
pub fn unpinned(name: &str) -> String {
    format!(
        "name = \"{name}\"\n[transport]\ntype = \"stdio\"\ncommand = \"uvx\"\nargs = [\"{name}-mcp\"]\n"
    )
}

/// A store with Codex present (an empty config file) and a Dalo team source
/// `personal` whose first commit holds `servers/<name>.toml` for every
/// `(name, definition)`.
pub fn team_with(servers: &[(&str, &str)]) -> (TestEnv, Team) {
    let env = TestEnv::new().with_git();
    let team = env.team("personal");
    fs::write(env.codex_config(), "").unwrap();
    for (name, definition) in servers {
        team.write(&format!("servers/{name}.toml"), definition);
    }
    team.commit("first");
    (env, team)
}

/// A store with Codex present and a Dalo team source `personal` offering
/// `github` (clean) and `fetch` (unpinned).
pub fn setup() -> (TestEnv, Team) {
    team_with(&[
        ("github", &pinned("github", "1.0.0")),
        ("fetch", &unpinned("fetch")),
    ])
}

/// The server `name` of `resolve`.
pub fn resolved(env: &TestEnv, name: &str) -> Value {
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0, "{value}");
    value["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["name"] == name)
        .unwrap_or_else(|| panic!("no server {name} in {value}"))
        .clone()
}

/// The definition hash of the server `name` of `resolve`.
pub fn hash_of(env: &TestEnv, name: &str) -> String {
    resolved(env, name)["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Approves the current definition hash of `name`.
pub fn approve(env: &TestEnv, name: &str) -> Value {
    let hash = hash_of(env, name);
    let (code, value, err) = env.json(&["approve", name, "--expect", &hash]);
    assert_eq!(code, 0, "{value} {err}");
    value
}
