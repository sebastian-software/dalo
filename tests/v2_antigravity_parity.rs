//! End-to-end verification of Dalo 2.0 Google Antigravity parity across
//! skills, instructions, canonical agents, native plugins, native hooks, and MCP.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};

mod common;

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn antigravity_full_stack_skills_instructions_agents_plugins_hooks_and_review() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    let bin = temp.path().join("bin");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&bin).unwrap();

    // Fake `agy` binary returning the verified baseline version.
    write_executable(
        &bin.join("agy"),
        &format!(
            "#!/bin/sh\necho 'agy {}'\n",
            dalo::hook::ANTIGRAVITY_HOOK_BASELINE
        ),
    );

    let run = || {
        let mut cmd = common::dalo_command();
        let search = std::env::join_paths([&bin, &cmd.test_environment().path]).unwrap();
        cmd.args(["--store"])
            .arg(&store)
            .env("HOME", &home)
            .env("PATH", search)
            .env("DALO_OFFLINE", "1")
            .env("DALO_UPDATE_CHECK", "never")
            .env("DALO_ASSISTANT_CHECK", "never");
        cmd
    };

    run().arg("init").assert().success();
    run()
        .args(["target", "link", "antigravity"])
        .assert()
        .success();

    // Pre-populate foreign entries in ~/.gemini/config/hooks.json and ~/.gemini/AGENTS.md.
    let agy_config = home.join(".gemini/config");
    fs::create_dir_all(&agy_config).unwrap();
    let hooks_file = agy_config.join("hooks.json");
    fs::write(
        &hooks_file,
        serde_json::to_string_pretty(&json!({
            "user-custom": {
                "PreInvocation": [{"command": "echo foreign"}]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let agents_md = home.join(".gemini/AGENTS.md");
    fs::write(
        &agents_md,
        "# Personal Antigravity Notes\n\nKeep me intact.\n",
    )
    .unwrap();

    // Create a local skill, instruction pack, canonical agent, and portable plugin with a hook.
    let local = store.join("local");
    fs::create_dir_all(local.join("skills/code-check")).unwrap();
    fs::write(
        local.join("skills/code-check/SKILL.md"),
        "---\nname: code-check\ndescription: Check code carefully.\n---\nCheck every diff.\n",
    )
    .unwrap();

    fs::create_dir_all(local.join("instructions")).unwrap();
    fs::write(
        local.join("instructions/house-rules.md"),
        "Always verify before shipping.\n",
    )
    .unwrap();

    fs::create_dir_all(local.join("agents/auditor")).unwrap();
    fs::write(
        local.join("agents/auditor/AGENT.md"),
        "---\nschema_version: 1\nname: auditor\ndescription: Audits pull requests.\n---\nAudit every change carefully.\n",
    )
    .unwrap();

    let plugin_dir = local.join("plugins/agy-suite");
    fs::create_dir_all(&plugin_dir).unwrap();
    write_executable(
        &plugin_dir.join("guard.sh"),
        "#!/bin/sh\nprintf '{\"kind\":\"add_context\",\"context\":\"guarded\"}'\n",
    );
    fs::write(
        plugin_dir.join("PLUGIN.toml"),
        r#"schema_version = 1

[plugin]
name = "agy-suite"
description = "Full Antigravity stack plugin"
members = [
  { ref = "skill:code-check", requirement = "required" },
  { ref = "agent:auditor", requirement = "optional" },
  { ref = "instruction:house-rules", requirement = "recommended" },
]

[[tool]]
schema_version = 1
id = "guard"
entry = "guard.sh"
runtime = "executable"
argv = []
cwd = "tool_root"
availability = "required"

[[hook]]
schema_version = 1
id = "guard"
tool = "guard"
subject = "user_prompt"
phase = "before"
effect = "add_context"
requirement = "required"
timeout_ms = 2000
failure_policy = "report"
retry = "never"
error_visibility = "model_and_user"
blocking_scope = "matched_event"
"#,
    )
    .unwrap();

    // 1. Canonical agent compiles for antigravity.
    let agent_out = run()
        .args(["--json", "agent", "show", "local:auditor"])
        .assert()
        .success();
    let agent_json: Value = serde_json::from_slice(&agent_out.get_output().stdout).unwrap();
    let compilations = agent_json["compilations"].as_array().unwrap();
    assert!(
        compilations
            .iter()
            .any(|p| p["provider"] == "antigravity" && p["overall"] == "mapped"),
        "expected antigravity provider in agent show output: {agent_json}"
    );

    // 2. Select plugin and review + commit ALL pending decisions (tool, hook, AND instruction pack!)
    // through the real CLI flow under the isolated HOME.
    run()
        .args(["plugin", "select", "local:agy-suite"])
        .assert()
        .success();

    let review_json_out = run()
        .args(["--json", "plugin", "review", "local:agy-suite"])
        .assert()
        .success();
    let review_json: Value = serde_json::from_slice(&review_json_out.get_output().stdout).unwrap();
    let pending_count = review_json["decisions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| matches!(d["state"].as_str(), Some("pending" | "invalidated")))
        .count();
    assert!(
        pending_count >= 3,
        "expected tool, hook, and instruction decisions in plugin review: {review_json}"
    );
    let answers = "y\n".repeat(pending_count + 1);
    let review_commit_out = run()
        .args(["plugin", "review", "local:agy-suite"])
        .write_stdin(answers)
        .assert()
        .success();
    let review_stdout = String::from_utf8_lossy(&review_commit_out.get_output().stdout);
    assert!(
        review_stdout.contains("instruction enabled globally = local:house-rules"),
        "expected plugin review CLI to enable local:house-rules globally; stdout:\n{review_stdout}"
    );

    // 3. Sync and verify all 4 pillars on disk for Antigravity!
    run().arg("sync").assert().success();

    // Skills linked into ~/.gemini/config/skills
    assert!(home.join(".gemini/config/skills/code-check").is_symlink());

    // Global instruction pack delivered to ~/.gemini/AGENTS.md with user prose preserved
    let rendered_agents_md = fs::read_to_string(&agents_md).unwrap();
    assert!(rendered_agents_md.contains("Keep me intact."));
    assert!(rendered_agents_md.contains("Always verify before shipping."));

    // Native plugin projected into ~/.gemini/config/plugins/ with plugin.json and agents/auditor.md
    let plugins_root = home.join(".gemini/config/plugins");
    let projected: Vec<_> = fs::read_dir(&plugins_root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("dalo-local-agy-suite-")
        })
        .collect();
    assert_eq!(
        projected.len(),
        1,
        "expected 1 projected antigravity plugin"
    );
    assert!(projected[0].join("plugin.json").is_file());
    assert!(
        fs::read_to_string(projected[0].join("agents/auditor.md"))
            .unwrap()
            .contains("Audit every change carefully.")
    );

    // Verify `agent show --provider antigravity` restricts previews to Antigravity only.
    let agent_show_json = run()
        .args([
            "--json",
            "agent",
            "show",
            "local:auditor",
            "--provider",
            "antigravity",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let agent_show: Value = serde_json::from_slice(&agent_show_json).unwrap();
    let compilations = agent_show["compilations"].as_array().unwrap();
    assert_eq!(compilations.len(), 1, "{agent_show}");
    assert_eq!(compilations[0]["provider"], "antigravity");

    // Native hook written under "dalo" key in ~/.gemini/config/hooks.json while preserving foreign key
    let hooks_json: Value = serde_json::from_slice(&fs::read(&hooks_file).unwrap()).unwrap();
    assert_eq!(
        hooks_json["user-custom"]["PreInvocation"][0]["command"],
        "echo foreign"
    );
    let projected_command = hooks_json["dalo"]["PreInvocation"][0]["command"]
        .as_str()
        .expect("expected dalo PreInvocation command in hooks.json");

    // Execute the actual projected dispatcher command and verify native Antigravity output format.
    let mut dispatch_cmd = std::process::Command::new("sh");
    dispatch_cmd
        .args(["-c", projected_command])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = dispatch_cmd.spawn().unwrap();
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(
                br#"{"conversationId":"conv-1","hookEventName":"PreInvocation","cwd":"/tmp","lastUserInput":"hello"}"#,
            )
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "projected antigravity hook failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dispatched: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        dispatched,
        json!({
            "injectSteps": [{
                "systemMessage": { "systemMessage": "guarded" }
            }]
        }),
        "expected Antigravity injectSteps output contract, got: {dispatched}"
    );
}

#[test]
fn antigravity_mcp_sync_preserves_unmanaged_servers() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    let agy_config = home.join(".gemini/config");
    fs::create_dir_all(&agy_config).unwrap();

    // Seed an existing unmanaged server in ~/.gemini/config/mcp_config.json.
    let mcp_config_path = agy_config.join("mcp_config.json");
    fs::write(
        &mcp_config_path,
        serde_json::to_string_pretty(&json!({
            "mcpServers": {
                "unmanaged-local": {
                    "command": "/usr/bin/env",
                    "args": ["node", "server.js"]
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let run = || {
        let mut cmd = common::dalo_command();
        cmd.args(["--store"])
            .arg(&store)
            .env("HOME", &home)
            .env("DALO_OFFLINE", "1")
            .env("DALO_UPDATE_CHECK", "never")
            .env("DALO_ASSISTANT_CHECK", "never");
        cmd
    };

    run().args(["mcp", "init"]).assert().success();

    // Add a local MCP server definition.
    let local_servers = store.join("mcp/local/servers");
    fs::create_dir_all(&local_servers).unwrap();
    fs::write(
        local_servers.join("docs.toml"),
        r#"name = "docs"
[transport]
type = "http"
url = "https://mcp.example.com/docs"
"#,
    )
    .unwrap();

    // Select and sync into antigravity.
    run()
        .args(["mcp", "select", "docs", "--harness", "antigravity"])
        .assert()
        .success();
    run()
        .args(["mcp", "sync", "--harness", "antigravity"])
        .assert()
        .success();

    let updated: Value = serde_json::from_slice(&fs::read(&mcp_config_path).unwrap()).unwrap();
    assert_eq!(
        updated["mcpServers"]["unmanaged-local"]["command"], "/usr/bin/env",
        "unmanaged server must be preserved"
    );
    assert_eq!(
        updated["mcpServers"]["docs"]["url"], "https://mcp.example.com/docs",
        "managed server must be rendered into Antigravity mcp_config.json"
    );

    // Status JSON should report antigravity as synced/unchanged.
    let status_out = run()
        .args(["mcp", "status", "--harness", "antigravity", "--json"])
        .assert()
        .success();
    let status: Value = serde_json::from_slice(&status_out.get_output().stdout).unwrap();
    let agy_entry = status["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["harness"] == "antigravity")
        .expect("antigravity harness in mcp status");
    assert!(
        agy_entry["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == "docs" && e["operation"] == "unchanged"),
        "expected docs to be unchanged in antigravity status: {agy_entry}"
    );
}
