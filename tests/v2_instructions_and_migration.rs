//! End-to-end tests for Dalo 2.0 unified target-driven instruction packs,
//! declarative store rebuild, and guided 1.x -> 2.0 store migration.

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

fn dalo_in(home: &Path, store: &Path) -> Command {
    let mut cmd = Command::cargo_bin("dalo").expect("dalo binary should build");
    cmd.env("HOME", home)
        .env("DALO_TELEMETRY", "off")
        .env("DALO_UPDATE_CHECK", "never")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("XDG_CONFIG_HOME")
        .args(["--store", store.to_str().unwrap()]);
    cmd
}

#[test]
fn global_instructions_follow_linked_targets_and_cleanup_on_unlink() {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/worktrees.md"),
        "Always use clean worktrees.\n",
    )
    .unwrap();

    // Seed user-authored prose in Antigravity's global AGENTS.md.
    fs::create_dir_all(home.join(".gemini")).unwrap();
    fs::write(
        home.join(".gemini/AGENTS.md"),
        "# Personal Gemini rules\nKeep this line intact.\n",
    )
    .unwrap();

    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "cursor"])
        .assert()
        .success();

    // Enable globally without file or --target flags.
    let enable_out = dalo_in(&home, &store)
        .args(["instructions", "enable", "worktrees", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let enable_json: Value = serde_json::from_slice(&enable_out).unwrap();
    assert_eq!(enable_json["global"], Value::Bool(true));
    assert_eq!(enable_json["operations"].as_array().unwrap().len(), 2);
    assert_eq!(enable_json["skipped_targets"].as_array().unwrap().len(), 1);
    assert_eq!(enable_json["skipped_targets"][0]["target_id"], "cursor");

    assert!(
        fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains("Always use clean worktrees.")
    );
    assert!(
        fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("Always use clean worktrees.")
    );

    // Link Antigravity and OpenCode AFTER enabling globally, then sync.
    dalo_in(&home, &store)
        .args(["target", "link", "antigravity"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "opencode"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();

    let gemini_text = fs::read_to_string(home.join(".gemini/AGENTS.md")).unwrap();
    assert!(gemini_text.contains("# Personal Gemini rules\nKeep this line intact."));
    assert!(gemini_text.contains("Always use clean worktrees."));
    assert!(!home.join(".gemini/GEMINI.md").exists());

    let opencode_text = fs::read_to_string(home.join(".config/opencode/AGENTS.md")).unwrap();
    assert!(opencode_text.contains("Always use clean worktrees."));

    // Dry-run unlink previews removal without editing the file.
    let unlink_dry = dalo_in(&home, &store)
        .args(["--dry-run", "--json", "target", "unlink", "antigravity"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let unlink_dry_json: Value = serde_json::from_slice(&unlink_dry).unwrap();
    assert_eq!(
        unlink_dry_json["instruction_removals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        fs::read_to_string(home.join(".gemini/AGENTS.md"))
            .unwrap()
            .contains("Always use clean worktrees.")
    );

    // Real unlink removes only Dalo's managed block, preserving user prose.
    dalo_in(&home, &store)
        .args(["target", "unlink", "antigravity"])
        .assert()
        .success();
    let gemini_after = fs::read_to_string(home.join(".gemini/AGENTS.md")).unwrap();
    assert!(gemini_after.contains("# Personal Gemini rules\nKeep this line intact."));
    assert!(!gemini_after.contains("Always use clean worktrees."));

    // Deleting derived cache (state.toml + lock.toml) and running sync rebuilds cleanly!
    fs::remove_file(store.join("state.toml")).unwrap();
    fs::remove_file(store.join("lock.toml")).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(store.join("state.toml").exists());
    assert!(store.join("lock.toml").exists());
    assert!(
        fs::read_to_string(home.join(".config/opencode/AGENTS.md"))
            .unwrap()
            .contains("Always use clean worktrees.")
    );
}

#[test]
fn migrate_v2_backs_up_promotes_legacy_global_packs_and_preserves_project_files() {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/team-comm.md"),
        "Keep PR comments concise.\n",
    )
    .unwrap();
    fs::write(
        store.join("local/instructions/repo-only.md"),
        "Repo-local guidance.\n",
    )
    .unwrap();

    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "antigravity"])
        .assert()
        .success();

    // Simulate a 1.x store with partial global instruction pack + project file binding.
    let project_agents = temp.path().join("my-repo/AGENTS.md");
    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "team-comm",
            home.join(".claude/CLAUDE.md").to_str().unwrap(),
        ])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "repo-only",
            project_agents.to_str().unwrap(),
        ])
        .assert()
        .success();

    // Downgrade config.toml to 1.x schema v2 without declarative targets/instructions.
    let config_path = store.join("config.toml");
    let mut legacy_config =
        dalo::store::read_config(&dalo::store::StorePaths::new(store.clone())).unwrap();
    legacy_config.version = 2;
    legacy_config.targets.clear();
    legacy_config.instructions.global.clear();
    dalo::store::write_config(&dalo::store::StorePaths::new(store.clone()), &legacy_config)
        .unwrap();
    assert!(
        fs::read_to_string(&config_path)
            .unwrap()
            .contains("version = 2")
    );

    // Status surfaces v2_migration in JSON without mutating anything.
    let status_out = dalo_in(&home, &store)
        .args(["status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status_json: Value = serde_json::from_slice(&status_out).unwrap();
    assert_eq!(
        status_json["v2_migration"]["needs_migration"],
        Value::Bool(true)
    );
    assert_eq!(
        status_json["v2_migration"]["global_instructions_to_promote"][0],
        "local:team-comm"
    );
    let status_text = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    assert!(
        status_text.contains(
            "v2 migration: 1 global instruction pack to promote and 1 missing target delivery"
        ),
        "expected distinct pack and delivery counts in status output:\n{status_text}"
    );

    // Non-interactive migrate-v2 without --yes fails closed without mutating.
    dalo_in(&home, &store)
        .args(["migrate-v2", "--json"])
        .assert()
        .failure();
    assert!(!home.join(".gemini/AGENTS.md").exists());

    // Applying with --yes backs up 1.x metadata, upgrades config.toml to v3, delivers to antigravity,
    // and keeps repo-only isolated to the project file.
    let migrate_out = dalo_in(&home, &store)
        .args(["migrate-v2", "--yes", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let migrate_json: Value = serde_json::from_slice(&migrate_out).unwrap();
    assert_eq!(migrate_json["applied"], Value::Bool(true));
    let backup_dir = Path::new(migrate_json["backup_created"].as_str().unwrap());
    assert!(backup_dir.join("config.toml").exists());
    assert!(backup_dir.join("state.toml").exists());
    assert!(backup_dir.join("lock.toml").exists());

    let gemini_text = fs::read_to_string(home.join(".gemini/AGENTS.md")).unwrap();
    assert!(gemini_text.contains("Keep PR comments concise."));
    assert!(!gemini_text.contains("Repo-local guidance."));
    assert!(
        fs::read_to_string(&project_agents)
            .unwrap()
            .contains("Repo-local guidance.")
    );
}
