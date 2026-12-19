//! End-to-end tests for Dalo 2.0 unified target-driven instruction packs,
//! declarative store rebuild, and guided 1.x -> 2.0 store migration.

mod common;

use std::fs;
use std::path::Path;

use predicates::prelude::*;
use serde_json::Value;
use tempfile::TempDir;

fn dalo_in(home: &Path, store: &Path) -> common::DaloCommand {
    let mut cmd = common::dalo_command();
    cmd.env("HOME", home)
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

#[test]
fn migrate_v2_preserves_edited_existing_block_and_only_delivers_planned_targets() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();

    fs::write(
        store.join("local/instructions/style.md"),
        "Original house style.\n",
    )
    .unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", "--target", "codex"])
        .assert()
        .success();

    // Manually edit the already-active Codex block.
    let codex_agents = home.join(".codex/AGENTS.md");
    let edited = fs::read_to_string(&codex_agents)
        .unwrap()
        .replace("Original house style.", "User-edited house style.");
    fs::write(&codex_agents, &edited).unwrap();

    // Downgrade config.toml to legacy v2.
    let mut legacy =
        dalo::store::read_config(&dalo::store::StorePaths::new(store.clone())).unwrap();
    legacy.version = 2;
    legacy.targets.clear();
    legacy.instructions.global.clear();
    dalo::store::write_config(&dalo::store::StorePaths::new(store.clone()), &legacy).unwrap();

    let preview: Value = serde_json::from_slice(
        &dalo_in(&home, &store)
            .args(["--dry-run", "--json", "migrate-v2"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let deliveries = preview["plan"]["instruction_deliveries"]
        .as_array()
        .unwrap();
    assert_eq!(deliveries.len(), 1);
    assert!(
        deliveries[0]["target_file"]
            .as_str()
            .unwrap()
            .ends_with(".claude/CLAUDE.md")
    );

    dalo_in(&home, &store)
        .args(["migrate-v2", "--yes"])
        .assert()
        .success();

    // Codex's manually edited block was NOT overwritten.
    assert_eq!(fs::read_to_string(&codex_agents).unwrap(), edited);
    // Claude received the planned delivery.
    assert!(
        fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains("Original house style.")
    );
}

#[test]
fn sync_does_not_deadlock_when_rolling_out_second_global_pack_on_same_file() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();

    fs::write(store.join("local/instructions/pack-a.md"), "Rule A.\n").unwrap();
    fs::write(store.join("local/instructions/pack-b.md"), "Rule B.\n").unwrap();

    dalo_in(&home, &store)
        .args(["instructions", "enable", "pack-a"])
        .assert()
        .success();

    // Declare a second global pack directly in config.toml so `sync` both refreshes
    // pack-a and materializes pack-b onto `~/.codex/AGENTS.md` in one run.
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut cfg = dalo::store::read_config(&paths).unwrap();
    cfg.instructions.global.push("local:pack-b".to_owned());
    dalo::store::write_config(&paths, &cfg).unwrap();

    dalo_in(&home, &store).arg("sync").assert().success();

    let codex_agents = fs::read_to_string(home.join(".codex/AGENTS.md")).unwrap();
    assert!(codex_agents.contains("Rule A."));
    assert!(codex_agents.contains("Rule B."));
}

#[test]
fn cache_rebuild_supports_empty_targets_and_sync_honors_config_target_edits() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    fs::remove_file(store.join("state.toml")).unwrap();
    fs::remove_file(store.join("lock.toml")).unwrap();

    // Rebuilding derived caches must work even with zero linked targets.
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(store.join("state.toml").exists());
    assert!(store.join("lock.toml").exists());

    // Link codex, then disable it declaratively in config.toml while state.toml still exists.
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut cfg = dalo::store::read_config(&paths).unwrap();
    cfg.targets[0].enabled = false;
    dalo::store::write_config(&paths, &cfg).unwrap();

    dalo_in(&home, &store).arg("sync").assert().success();
    let state = dalo::store::read_state(&paths).unwrap();
    assert_eq!(state.targets.len(), 1);
    assert!(!state.targets[0].enabled);
}

#[test]
fn source_remove_cleans_global_instruction_refs_for_subsequent_sync() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    let repo = temp.path().join("team-repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(repo.join("instructions")).unwrap();
    fs::write(repo.join("instructions/rules.md"), "Team rule.\n").unwrap();

    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .current_dir(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success()
    };
    assert!(git(&["init", "-q", "-b", "main"]));
    assert!(git(&["add", "."]));
    assert!(git(&[
        "-c",
        "commit.gpgSign=false",
        "-c",
        "user.email=test@example.com",
        "-c",
        "user.name=Test",
        "commit",
        "-qm",
        "init",
    ]));

    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["source", "add", "team"])
        .arg(&repo)
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "team:rules"])
        .assert()
        .success();

    dalo_in(&home, &store)
        .args(["source", "remove", "team"])
        .assert()
        .success();

    let cfg = dalo::store::read_config(&dalo::store::StorePaths::new(store.clone())).unwrap();
    assert!(
        !cfg.instructions.global.iter().any(|p| p == "team:rules"),
        "expected team:rules to be cleaned from config.instructions.global: {:?}",
        cfg.instructions.global
    );

    // Next sync must succeed cleanly without `unknown source`.
    dalo_in(&home, &store).arg("sync").assert().success();
}

#[test]
fn plugin_review_prevalidates_instruction_packs_before_writing_any_change() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    fs::create_dir_all(&home).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();

    fs::create_dir_all(store.join("local/skills/s1")).unwrap();
    fs::write(
        store.join("local/skills/s1/SKILL.md"),
        "---\nname: s1\ndescription: Skill one.\n---\nBody.\n",
    )
    .unwrap();
    fs::write(store.join("local/instructions/good.md"), "Good pack.\n").unwrap();
    // Invalid nested Dalo managed-block marker inside the second instruction pack.
    fs::write(
        store.join("local/instructions/bad.md"),
        "<!-- dalo:start nested -->\nInvalid marker.\n",
    )
    .unwrap();
    let plugin_dir = store.join("local/plugins/two-packs");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::write(
        plugin_dir.join("PLUGIN.toml"),
        r#"schema_version = 1
[plugin]
name = "two-packs"
description = "Plugin with one valid and one invalid recommended instruction pack"
members = [
  { ref = "skill:s1", requirement = "required" },
  { ref = "instruction:good", requirement = "recommended" },
  { ref = "instruction:bad", requirement = "recommended" },
]
"#,
    )
    .unwrap();

    dalo_in(&home, &store)
        .args(["plugin", "select", "local:two-packs"])
        .assert()
        .success();

    let config_before = fs::read_to_string(store.join("config.toml")).unwrap();
    // Answer yes to both instruction packs and yes to commit.
    dalo_in(&home, &store)
        .args(["plugin", "review", "local:two-packs"])
        .write_stdin("y\ny\ny\n")
        .assert()
        .failure();

    // Neither config.toml nor ~/.codex/AGENTS.md should have partial writes from `good`.
    assert_eq!(
        fs::read_to_string(store.join("config.toml")).unwrap(),
        config_before
    );
    assert!(!home.join(".codex/AGENTS.md").exists());
}

fn instruction_store() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    for agent in ["codex", "claude"] {
        dalo_in(&home, &store)
            .args(["target", "link", agent])
            .assert()
            .success();
    }
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/style.md"),
        "Original rule.\n",
    )
    .unwrap();
    (temp, home, store)
}

#[test]
fn sync_rebuild_accepts_matching_blocks_but_preserves_edits() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let file = home.join(".codex/AGENTS.md");
    let original = fs::read_to_string(&file).unwrap();
    let edited = original.replace("Original", "Personal");
    fs::write(&file, &edited).unwrap();
    fs::remove_file(store.join("lock.toml")).unwrap();
    for args in [vec!["--dry-run", "sync"], vec!["sync"]] {
        dalo_in(&home, &store)
            .args(args)
            .assert()
            .failure()
            .stderr(predicates::str::contains("changed outside Dalo"));
        assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    }
    dalo_in(&home, &store)
        .args(["instructions", "reconcile", "--yes"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("dalo --store"))
        .stderr(predicates::str::contains("--dry-run sync"));
    fs::write(&file, &original).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn store_files_symlinked_into_dotfiles_are_written_through() {
    let (temp, home, store) = instruction_store();
    let dotfiles = temp.path().join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    for name in ["config.toml", "lock.toml"] {
        fs::rename(store.join(name), dotfiles.join(name)).unwrap();
        std::os::unix::fs::symlink(dotfiles.join(name), store.join(name)).unwrap();
    }

    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();

    for name in ["config.toml", "lock.toml"] {
        assert_eq!(
            fs::read_link(store.join(name)).unwrap(),
            dotfiles.join(name),
            "{name} stays a link into the dotfiles directory"
        );
    }
    let config = fs::read_to_string(dotfiles.join("config.toml")).unwrap();
    assert!(config.contains("\"local:style\""), "{config}");
    let lock = fs::read_to_string(dotfiles.join("lock.toml")).unwrap();
    assert!(lock.contains("style"), "{lock}");
    assert_eq!(
        fs::read_dir(&dotfiles).unwrap().count(),
        2,
        "no temp file is left in the dotfiles directory"
    );

    // A dangling link is refused and never replaced by a regular file.
    fs::remove_file(dotfiles.join("lock.toml")).unwrap();
    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicates::str::contains("lock.toml"));
    assert!(
        fs::symlink_metadata(store.join("lock.toml"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!dotfiles.join("lock.toml").exists());
}

#[test]
fn store_files_symlinked_to_a_fifo_fail_without_hanging() {
    // Reading a FIFO blocks until a writer opens it. Every store read opens
    // nonblocking and checks the type first, so the command fails at once.
    for name in [
        "config.toml",
        "lock.toml",
        "state.toml",
        "approvals.toml",
        "source-lock.toml",
    ] {
        let (temp, home, store) = instruction_store();
        dalo_in(&home, &store).arg("sync").assert().success();
        let fifo = temp.path().join("dotfiles").join(name);
        fs::create_dir_all(fifo.parent().unwrap()).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let _ = fs::remove_file(store.join(name));
        std::os::unix::fs::symlink(&fifo, store.join(name)).unwrap();

        for args in [vec!["sync"], vec!["status"]] {
            let output = dalo_in(&home, &store)
                .args(&args)
                .timeout(std::time::Duration::from_secs(20))
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            if name == "source-lock.toml" && args == ["status"] {
                // Status does not need the source lock; it only must not hang.
                assert!(output.status.code().is_some(), "{stderr}");
                continue;
            }
            assert_eq!(
                output.status.code(),
                Some(4),
                "{name} {args:?} must fail with an environment error, not hang: {stderr}"
            );
            assert!(
                stderr.contains("not a regular file"),
                "{name} {args:?}: {stderr}"
            );
        }
        assert!(
            fs::symlink_metadata(store.join(name))
                .unwrap()
                .file_type()
                .is_symlink(),
            "{name} stays a link"
        );
    }
}

/// Replaces a store file with a link to a FIFO. Reading a FIFO blocks until
/// a writer opens it, so any blocking read hangs the command.
fn link_store_file_to_fifo(temp: &Path, store: &Path, name: &str) {
    let fifo = temp.join("fifo").join(name);
    fs::create_dir_all(fifo.parent().unwrap()).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success());
    fs::remove_file(store.join(name)).unwrap();
    std::os::unix::fs::symlink(&fifo, store.join(name)).unwrap();
}

#[test]
fn migration_and_reconcile_backups_fail_without_hanging_on_a_fifo() {
    // Both commands back up the store files before changing anything; the
    // backup reads them nonblocking, so a FIFO stops the command at once.
    let (temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", claude.to_str().unwrap()])
        .assert()
        .success();
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut legacy = dalo::store::read_config(&paths).unwrap();
    legacy.version = 2;
    legacy.targets.clear();
    legacy.instructions.global.clear();
    dalo::store::write_config(&paths, &legacy).unwrap();
    let config_before = fs::read(store.join("config.toml")).unwrap();
    let lock_before = fs::read(store.join("lock.toml")).unwrap();
    link_store_file_to_fifo(temp.path(), &store, "approvals.toml");

    let output = dalo_in(&home, &store)
        .args(["migrate-v2", "--yes"])
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{stderr}");
    assert!(stderr.contains("not a regular file"), "{stderr}");
    assert_eq!(fs::read(store.join("config.toml")).unwrap(), config_before);
    assert_eq!(fs::read(store.join("lock.toml")).unwrap(), lock_before);
    assert!(!home.join(".codex/AGENTS.md").exists());

    let (temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let codex = home.join(".codex/AGENTS.md");
    fs::write(&codex, "Personal notes\n").unwrap();
    let lock_before = fs::read(store.join("lock.toml")).unwrap();
    link_store_file_to_fifo(temp.path(), &store, "approvals.toml");

    let output = dalo_in(&home, &store)
        .args(["instructions", "reconcile", "--yes"])
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{stderr}");
    assert!(stderr.contains("not a regular file"), "{stderr}");
    assert_eq!(fs::read_to_string(&codex).unwrap(), "Personal notes\n");
    assert_eq!(fs::read(store.join("lock.toml")).unwrap(), lock_before);
}

/// Makes `dir` read-only and reports whether that stops new files there;
/// it does not when the tests run as root.
fn make_read_only(dir: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    let probe = dir.join(".probe");
    if fs::write(&probe, "").is_ok() {
        fs::remove_file(&probe).unwrap();
        return false;
    }
    true
}

#[test]
fn global_disable_with_an_unwritable_config_changes_nothing() {
    // config.toml is written before any instruction file, so a config that
    // cannot be written stops the command with every file as it was.
    use std::os::unix::fs::PermissionsExt;

    let (temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let dotfiles = temp.path().join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    fs::rename(store.join("config.toml"), dotfiles.join("config.toml")).unwrap();
    std::os::unix::fs::symlink(dotfiles.join("config.toml"), store.join("config.toml")).unwrap();
    let files = [
        home.join(".claude/CLAUDE.md"),
        home.join(".codex/AGENTS.md"),
        store.join("lock.toml"),
        dotfiles.join("config.toml"),
    ];
    let before = files
        .iter()
        .map(|file| fs::read(file).unwrap())
        .collect::<Vec<_>>();
    if !make_read_only(&dotfiles) {
        fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let output = dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .output()
        .unwrap();
    fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{stderr}");
    for (file, before) in files.iter().zip(&before) {
        assert_eq!(&fs::read(file).unwrap(), before, "{}", file.display());
    }
    assert_eq!(
        fs::read_link(store.join("config.toml")).unwrap(),
        dotfiles.join("config.toml")
    );
}

#[test]
fn target_link_with_an_unwritable_config_changes_nothing() {
    // `target link` writes state.toml and then config.toml, and creates the
    // target directory first, so it checks both store files before any of
    // that: a config link into a read-only directory stops it with every
    // file as it was and no new directory left behind. Linking an already
    // linked target again changes no config and still succeeds.
    use std::os::unix::fs::PermissionsExt;

    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();
    let dotfiles = temp.path().join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    fs::rename(store.join("config.toml"), dotfiles.join("config.toml")).unwrap();
    std::os::unix::fs::symlink(dotfiles.join("config.toml"), store.join("config.toml")).unwrap();
    let files = [
        store.join("state.toml"),
        dotfiles.join("config.toml"),
        store.join("lock.toml"),
    ];
    let before = files
        .iter()
        .map(|file| fs::read(file).ok())
        .collect::<Vec<_>>();
    if !make_read_only(&dotfiles) {
        fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }

    let output = dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .output()
        .unwrap();
    let after = files
        .iter()
        .map(|file| fs::read(file).ok())
        .collect::<Vec<_>>();
    let relink = dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .output()
        .unwrap();
    fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(4), "{stderr}");
    for ((file, before), after) in files.iter().zip(&before).zip(&after) {
        assert_eq!(after, before, "{}", file.display());
    }
    assert!(
        relink.status.success(),
        "{}",
        String::from_utf8_lossy(&relink.stderr)
    );
    assert!(!home.join(".codex").exists(), "no new directory remains");
}

#[test]
fn target_unlink_with_an_unwritable_store_file_changes_nothing() {
    // `target unlink` removes the instruction block and lock entry before it
    // writes state.toml and config.toml, so it checks every store file it
    // writes first: a dangling state link or a config link into a read-only
    // directory stops it with every file as it was.
    use std::os::unix::fs::PermissionsExt;

    for case in ["dangling state", "read-only config"] {
        let (temp, home, store) = instruction_store();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        let dotfiles = temp.path().join("dotfiles");
        fs::create_dir_all(&dotfiles).unwrap();
        let config = if case == "dangling state" {
            fs::remove_file(store.join("state.toml")).unwrap();
            std::os::unix::fs::symlink(dotfiles.join("state.toml"), store.join("state.toml"))
                .unwrap();
            store.join("config.toml")
        } else {
            fs::rename(store.join("config.toml"), dotfiles.join("config.toml")).unwrap();
            std::os::unix::fs::symlink(dotfiles.join("config.toml"), store.join("config.toml"))
                .unwrap();
            dotfiles.join("config.toml")
        };
        let mut files = vec![
            home.join(".claude/CLAUDE.md"),
            home.join(".codex/AGENTS.md"),
            store.join("lock.toml"),
            config,
        ];
        if case == "read-only config" {
            files.push(store.join("state.toml"));
        }
        let before = files
            .iter()
            .map(|file| fs::read(file).unwrap())
            .collect::<Vec<_>>();
        if case == "read-only config" && !make_read_only(&dotfiles) {
            fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
            continue;
        }

        let output = dalo_in(&home, &store)
            .args(["target", "unlink", "codex"])
            .output()
            .unwrap();
        fs::set_permissions(&dotfiles, fs::Permissions::from_mode(0o755)).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(4), "{case}: {stderr}");
        for (file, before) in files.iter().zip(&before) {
            assert_eq!(
                &fs::read(file).unwrap(),
                before,
                "{case}: {}",
                file.display()
            );
        }
        if case == "dangling state" {
            assert!(!dotfiles.join("state.toml").exists(), "{case}");
            assert!(
                fs::symlink_metadata(store.join("state.toml"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
        let status = dalo_in(&home, &store)
            .args(["--json", "target", "list"])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&status.stdout).contains("codex"),
            "{case}: the target stays declared"
        );
    }
}

#[test]
fn scoped_packs_stay_scoped_and_reconcile_repairs_missing_global_blocks() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", "--target", "codex"])
        .assert()
        .success();
    for command in [
        vec!["instructions", "reconcile", "--yes"],
        vec!["migrate-v2", "--yes"],
    ] {
        dalo_in(&home, &store).args(command).assert().success();
        assert!(!home.join(".claude/CLAUDE.md").exists());
    }
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let file = home.join(".codex/AGENTS.md");
    let edited = fs::read_to_string(&file)
        .unwrap()
        .replace("Original", "Edited");
    fs::write(&file, &edited).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "reconcile", "--yes"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot reconcile"));
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    fs::write(&file, "Personal notes\n").unwrap();
    dalo_in(&home, &store)
        .args(["--dry-run", "instructions", "reconcile", "style"])
        .assert()
        .success()
        .stdout(predicates::str::contains("AGENTS.md"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "Personal notes\n");
    dalo_in(&home, &store)
        .args(["instructions", "reconcile", "style", "--yes"])
        .assert()
        .success();
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("Personal notes") && content.contains("Original rule."));
    let lock_before = fs::read(store.join("lock.toml")).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "disable", "style", "--target", "codex"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("enabled globally"))
        .stderr(predicates::str::contains("without `--target`"));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        content,
        "refused --target disable must not mutate the target file"
    );
    assert_eq!(
        fs::read(store.join("lock.toml")).unwrap(),
        lock_before,
        "refused --target disable must not mutate lock.toml"
    );
}

#[test]
fn sync_keeps_global_blocks_of_targets_removed_from_config_and_reports_them() {
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, "# Personal Claude rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let delivered = fs::read_to_string(&claude).unwrap();
    assert!(delivered.contains("Original rule."));

    // Remove the claude target by editing config.toml instead of `target unlink`.
    remove_config_target(&store, "claude");

    dalo_in(&home, &store)
        .args(["--dry-run", "sync"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "instruction left_in_place: local:style",
        ));
    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "instruction left_in_place: local:style -> ~/.claude/CLAUDE.md",
        ))
        .stdout(predicates::str::contains("instruction removed").not());
    assert_eq!(
        fs::read_to_string(&claude).unwrap(),
        delivered,
        "sync never removes the block of a removed target"
    );
    let lock_text = fs::read_to_string(store.join("lock.toml")).unwrap();
    assert!(!lock_text.contains("binding"), "{lock_text}");
    let lock = common::read_user_lock(&store);
    assert_eq!(lock.active_instruction_packs.len(), 2);

    // Later pack edits refresh only the remaining linked target.
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), delivered);
    assert!(
        fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("Updated rule.")
    );

    // Status, next, and doctor report it with manual steps; `status --check`
    // does not fail on it.
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "local:style in ~/.claude/CLAUDE.md: orphaned after `claude` left config.toml",
        ))
        .stdout(predicates::str::contains("remove the block: dalo --store"));
    let status = dalo_in(&home, &store)
        .args(["--json", "status"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(
        status["orphaned_instruction_blocks"][0]["logical_targets"][0],
        "claude"
    );
    // A newer pack is not drift for a block sync no longer refreshes.
    assert_eq!(
        status["orphaned_instruction_blocks"][0]["block_state"],
        "outdated"
    );
    assert!(
        status["instruction_block_drifts"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{status}"
    );
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Instruction pack `local:style` in ~/.claude/CLAUDE.md is orphaned",
        ));
    let doctor = dalo_in(&home, &store)
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let doctor: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let finding = doctor["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "instruction_block_orphaned")
        .expect("doctor reports the orphaned block");
    assert!(finding["next_command"].is_null(), "{finding}");

    // Only an explicit command removes it, and it keeps the prose.
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(
        fs::read_to_string(&claude).unwrap(),
        "# Personal Claude rules\n"
    );
    let lock = common::read_user_lock(&store);
    assert_eq!(lock.active_instruction_packs.len(), 1);
    assert_eq!(lock.active_instruction_packs[0].logical_targets, ["codex"]);
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());
}

fn remove_config_target(store: &Path, target_id: &str) {
    let config_path = store.join("config.toml");
    let mut config: toml::Table = fs::read_to_string(&config_path).unwrap().parse().unwrap();
    config["targets"]
        .as_array_mut()
        .unwrap()
        .retain(|target| target["id"].as_str() != Some(target_id));
    fs::write(&config_path, toml::to_string(&config).unwrap()).unwrap();
}

#[test]
fn sync_leaves_a_malformed_block_of_a_removed_target_untouched() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let broken = fs::read_to_string(&claude)
        .unwrap()
        .replace("<!-- dalo:end style -->", "");
    fs::write(&claude, &broken).unwrap();
    remove_config_target(&store, "claude");

    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "instruction left_in_place: local:style",
        ))
        .stdout(predicates::str::contains("no longer refreshes it"));
    assert_eq!(fs::read_to_string(&claude).unwrap(), broken);
    // The lock entry stays so status keeps pointing at the block.
    let lock = common::read_user_lock(&store);
    assert_eq!(lock.active_instruction_packs.len(), 2);
    let status = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(
        status.contains("orphaned after `claude` left config.toml; its Dalo markers are damaged"),
        "{status}"
    );
    assert!(status.contains("repair by hand"), "{status}");
    assert!(!status.contains("remove the block"), "{status}");
    assert!(!status.contains("instructions enable"), "{status}");
}

#[test]
fn sync_keeps_an_edited_block_of_a_removed_target_and_reports_it() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let edited = fs::read_to_string(&claude)
        .unwrap()
        .replace("Original rule.", "Edited by hand.");
    fs::write(&claude, &edited).unwrap();
    remove_config_target(&store, "claude");

    // Status keeps the drift visible but no longer claims it stops sync,
    // and next points at status instead of a sync.
    dalo_in(&home, &store)
        .arg("status")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "local:style in ~/.claude/CLAUDE.md: orphaned after `claude` left config.toml; the block was edited outside Dalo",
        ))
        .stdout(predicates::str::contains("which stops the next sync").not())
        .stdout(predicates::str::contains(
            "keep the text and stop tracking it: delete the two Dalo marker lines",
        ));
    let status = dalo_in(&home, &store)
        .args(["--json", "status"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    let drifts = status["instruction_block_drifts"].as_array().unwrap();
    assert_eq!(drifts.len(), 1, "{status}");
    assert_eq!(drifts[0]["kind"], "stale");
    assert_eq!(drifts[0]["refreshable"], false);
    assert!(
        drifts[0]["message"]
            .as_str()
            .unwrap()
            .contains("no longer refreshes it"),
        "{status}"
    );
    assert_eq!(
        status["orphaned_instruction_blocks"][0]["block_state"],
        "edited"
    );
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Instruction pack `local:style` in ~/.claude/CLAUDE.md is orphaned",
        ))
        .stdout(predicates::str::contains("dalo --store"))
        .stdout(predicates::str::contains(" sync\n").not());
    let doctor = dalo_in(&home, &store)
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let doctor: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let finding = doctor["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "instruction_block_orphaned")
        .expect("doctor reports the orphaned block");
    assert!(finding["next_command"].is_null(), "{finding}");
    assert!(
        finding["message"]
            .as_str()
            .unwrap()
            .contains("edited outside Dalo"),
        "{finding}"
    );

    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "instruction left_in_place: local:style -> ~/.claude/CLAUDE.md",
        ));
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);

    // Pack edits no longer reach the removed target's file.
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);
    assert!(
        fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("Updated rule.")
    );

    // The manual step converges: drop the markers, then forget the entry.
    let unmarked = edited
        .lines()
        .filter(|line| !line.contains("dalo:"))
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    fs::write(&claude, &unmarked).unwrap();
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), unmarked);
    let lock = common::read_user_lock(&store);
    assert_eq!(lock.active_instruction_packs.len(), 1);
    assert_eq!(lock.active_instruction_packs[0].logical_targets, ["codex"]);
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());
}

/// A damaged end marker, then personal notes, then an example of the real
/// end marker: a plain search pairs the start marker with the example and
/// spans the notes.
fn damage_end_marker(rendered: &str, quote_on_own_line: bool, damaged: &str) -> String {
    let quote = if quote_on_own_line {
        "```\r\n<!-- dalo:end style -->\r\n```\r\n"
    } else {
        "Write `<!-- dalo:end style -->` to close a block.\r\n"
    };
    format!(
        "{}My private notes.\r\n{quote}",
        rendered.replace("<!-- dalo:end style -->", damaged)
    )
}

#[test]
fn ambiguous_block_boundaries_refuse_every_rewrite_and_removal() {
    // A damaged end marker that keeps or loses the `dalo:end ` spelling, or a
    // deleted one, each followed by the real end marker quoted in prose or in
    // a code fence.
    for (quote_on_own_line, damaged) in [
        (false, "<!-- dalo:end sty -->"),
        (true, "<!-- dalo:end sty -->"),
        (true, "<!-- dalo:en style -->"),
        (false, "<!-- dalo:en style -->"),
        (true, ""),
    ] {
        let (_temp, home, store) = instruction_store();
        let claude = home.join(".claude/CLAUDE.md");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        fs::write(&claude, "# Personal rules\r\n").unwrap();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        let rendered = fs::read_to_string(&claude).unwrap();
        assert!(
            rendered.contains("<!-- dalo:end style -->\r\n"),
            "{rendered:?}"
        );
        let damaged = damage_end_marker(&rendered, quote_on_own_line, damaged);
        fs::write(&claude, &damaged).unwrap();

        // Status, next, and doctor offer only a manual repair.
        let status = String::from_utf8(
            dalo_in(&home, &store)
                .arg("status")
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert!(status.contains("damaged or ambiguous"), "{status}");
        assert!(status.contains("repair by hand"), "{status}");
        assert!(!status.contains("instructions disable"), "{status}");
        assert!(!status.contains("instructions enable"), "{status}");
        let doctor = dalo_in(&home, &store)
            .args(["--json", "doctor"])
            .output()
            .unwrap();
        let doctor: Value = serde_json::from_slice(&doctor.stdout).unwrap();
        let finding = doctor["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| {
                finding["code"] == "instruction_block_drift"
                    && finding["message"].as_str().unwrap().contains("malformed")
            })
            .expect("doctor reports the ambiguous block");
        assert!(finding["next_command"].is_null(), "{finding}");

        // Neither the file form nor the pack-wide commands touch the prose.
        dalo_in(&home, &store)
            .args([
                "instructions",
                "enable",
                "local:style",
                claude.to_str().unwrap(),
            ])
            .assert()
            .failure()
            .stderr(predicates::str::contains("ambiguous"));
        dalo_in(&home, &store).arg("sync").assert().failure();
        assert_eq!(fs::read_to_string(&claude).unwrap(), damaged);
        dalo_in(&home, &store)
            .args([
                "instructions",
                "disable",
                "local:style",
                claude.to_str().unwrap(),
            ])
            .assert()
            .success()
            .stdout(predicates::str::contains("target left untouched"));
        assert_eq!(fs::read_to_string(&claude).unwrap(), damaged);
        dalo_in(&home, &store)
            .args(["instructions", "disable", "local:style"])
            .assert()
            .success();
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            damaged,
            "quote_on_own_line={quote_on_own_line}"
        );
    }
}

#[test]
fn sync_never_removes_past_a_damaged_marker_of_a_removed_target() {
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, "# Personal rules\r\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let damaged = damage_end_marker(
        &fs::read_to_string(&claude).unwrap(),
        false,
        "<!-- dalo:end sty -->",
    );
    fs::write(&claude, &damaged).unwrap();
    remove_config_target(&store, "claude");

    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "instruction left_in_place: local:style",
        ));
    assert_eq!(fs::read_to_string(&claude).unwrap(), damaged);
    dalo_in(&home, &store)
        .arg("status")
        .assert()
        .success()
        .stdout(predicates::str::contains("repair by hand"))
        .stdout(predicates::str::contains("remove the block").not());
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), damaged);
}

#[test]
fn removed_target_keeps_a_block_another_binding_shares_through_a_symlink() {
    // The target's file became a link to a project file bound separately.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::remove_file(&claude).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    assert_eq!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .len(),
        3
    );
    remove_config_target(&store, "claude");

    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule."),
        "the project binding keeps its block"
    );
    assert_eq!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .len(),
        3,
        "sync drops no lock entry"
    );
    // The project binding keeps receiving updates.
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );

    // Status, next, and doctor offer no command for the orphan: every
    // command naming the Claude file would act on the project file and drop
    // the project binding's lock entry too.
    let claude_disable = format!(
        "instructions disable local:style {}",
        claude.to_str().unwrap()
    );
    for args in [vec!["status"], vec!["next"], vec!["doctor"]] {
        let output = dalo_in(&home, &store).args(&args).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(
            args == ["next"] || text.contains("no command is safe"),
            "{args:?}: {text}"
        );
        assert!(
            !text
                .lines()
                .any(|line| line.trim_end().ends_with(&claude_disable)),
            "{args:?}: {text}"
        );
        assert!(
            !text.contains(&format!(
                "instructions enable local:style {}",
                claude.to_str().unwrap()
            )),
            "{args:?}: {text}"
        );
    }
    // The manual steps drop only the orphan's entry. Status names the file
    // as the lock records it.
    let recorded_claude = fs::canonicalize(claude.parent().unwrap())
        .unwrap()
        .join("CLAUDE.md");
    fs::remove_file(&claude).unwrap();
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "local:style",
            recorded_claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );
    let lock = common::read_user_lock(&store);
    assert_eq!(lock.active_instruction_packs.len(), 2, "{lock:?}");
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets.is_empty()),
        "the project binding stays"
    );
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());
}

#[test]
fn removing_a_global_pack_everywhere_warns_about_edits_in_other_files() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let codex = home.join(".codex/AGENTS.md");
    fs::write(&claude, "# Claude rules\n").unwrap();
    let edited = fs::read_to_string(&codex)
        .unwrap()
        .replace("Original rule.", "My codex edit.");
    fs::write(&codex, &edited).unwrap();

    let status = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let everywhere = status
        .lines()
        .find(|line| line.contains("remove the pack everywhere"))
        .unwrap_or_else(|| panic!("{status}"));
    assert!(
        everywhere.contains(&format!(
            "the edited block in {} stays in place, edits included",
            shell_quote(&codex)
        )),
        "{everywhere}"
    );
    let doctor = dalo_in(&home, &store)
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let doctor: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert!(
        doctor["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|finding| finding["code"] == "instruction_block_drift")
            .filter(|finding| finding["message"]
                .as_str()
                .unwrap()
                .contains("remove the pack everywhere"))
            .all(|finding| finding["message"]
                .as_str()
                .unwrap()
                .contains("edits included")),
        "{doctor}"
    );

    // Removing the pack everywhere keeps the edited block byte for byte.
    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success()
        .stdout(predicates::str::contains("target left untouched"));
    assert_eq!(fs::read_to_string(&codex).unwrap(), edited);
    assert_eq!(fs::read_to_string(&claude).unwrap(), "# Claude rules\n");
}

#[test]
fn an_edit_is_found_by_its_render_hash_while_the_pack_cannot_be_read() {
    // The pack file is gone, or its body now holds marker text and cannot be
    // rendered, so no rendering can be compared. The recorded render hash
    // still tells the edited block from the untouched one, and removing the
    // pack everywhere keeps the edit.
    for unreadable in ["removed", "marker text"] {
        an_edit_is_found_by_its_render_hash(unreadable);
    }
}

fn an_edit_is_found_by_its_render_hash(unreadable: &str) {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let codex = home.join(".codex/AGENTS.md");
    let untouched = fs::read_to_string(&claude).unwrap();
    let edited = fs::read_to_string(&codex)
        .unwrap()
        .replace("Original rule.", "My codex edit.");
    fs::write(&codex, &edited).unwrap();
    let pack = store.join("local/instructions/style.md");
    if unreadable == "removed" {
        fs::remove_file(pack).unwrap();
    } else {
        fs::write(pack, "Changed rule with dalo:begin inside.\n").unwrap();
    }

    let status = dalo_in(&home, &store)
        .args(["--json", "status"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    let drifts = status["instruction_block_drifts"].as_array().unwrap();
    assert_eq!(drifts.len(), 2, "{unreadable}: {drifts:?}");
    for drift in drifts {
        assert_eq!(drift["kind"], "source_missing", "{unreadable}: {drift}");
        let edited_file = drift["target"].as_str().unwrap().ends_with("AGENTS.md");
        assert_eq!(
            drift["edited"].as_bool().unwrap_or(false),
            edited_file,
            "{unreadable}: {drift}"
        );
    }
    let human = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let everywhere = human
        .lines()
        .filter(|line| line.contains("remove the pack everywhere"))
        .collect::<Vec<_>>();
    assert_eq!(everywhere.len(), 2, "{unreadable}: {human}");
    for line in everywhere {
        assert!(
            line.contains(&format!(
                "the edited block in {} stays in place, edits included",
                shell_quote(&codex)
            )),
            "{unreadable}: {line}"
        );
    }

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success()
        .stdout(predicates::str::contains("target left untouched"));
    assert_eq!(fs::read_to_string(&codex).unwrap(), edited);
    assert!(!fs::read_to_string(&claude).unwrap().contains("dalo:"));
    assert_ne!(fs::read_to_string(&claude).unwrap(), untouched);
}

#[test]
fn inspecting_an_instruction_file_replaced_by_a_fifo_never_hangs() {
    // Reading a FIFO waits for a writer. Drift inspection opens instruction
    // files nonblocking, so status and doctor finish at once, whether or not
    // the pack can still be read.
    use std::os::unix::fs::FileTypeExt;

    for pack_missing in [true, false] {
        let (_temp, home, store) = instruction_store();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        if pack_missing {
            fs::remove_file(store.join("local/instructions/style.md")).unwrap();
        }
        let codex = home.join(".codex/AGENTS.md");
        fs::remove_file(&codex).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(&codex)
            .status()
            .unwrap();
        assert!(status.success());

        for args in [vec!["status"], vec!["--json", "status"], vec!["doctor"]] {
            let output = dalo_in(&home, &store)
                .args(&args)
                .timeout(std::time::Duration::from_secs(20))
                .output()
                .unwrap();
            assert!(
                output.status.code().is_some(),
                "{args:?} pack_missing={pack_missing} must finish, not hang"
            );
        }
        assert!(
            fs::symlink_metadata(&codex).unwrap().file_type().is_fifo(),
            "the FIFO is left in place"
        );
    }
}

#[test]
fn a_list_fence_in_a_pack_body_is_not_mistaken_for_a_moved_end_marker() {
    // The pack body holds a fenced example inside a list item, closed by an
    // indented fence, and the file has another fenced example after the
    // block. Read line by line without list items, the indented closer would
    // open a fence the later example closes, so the end marker would look
    // fenced. A body that ends inside an unclosed fence, followed by a
    // closer after the block, is refused by that heuristic alone; its exact
    // rendering is still accepted.
    for body in [
        "Run checks:\n\n- ```sh\n  cargo test\n  ```\n",
        "Intro.\n```sh\nunclosed\n",
    ] {
        let (_temp, home, store) = instruction_store();
        fs::write(store.join("local/instructions/style.md"), body).unwrap();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        let codex = home.join(".codex/AGENTS.md");
        let mut content = fs::read_to_string(&codex).unwrap();
        content.push_str("\nExample:\n\n```sh\necho after\n```\n");
        fs::write(&codex, &content).unwrap();

        dalo_in(&home, &store).arg("sync").assert().success();
        dalo_in(&home, &store)
            .args(["status", "--check"])
            .assert()
            .success();
        assert_eq!(fs::read_to_string(&codex).unwrap(), content, "{body}");

        dalo_in(&home, &store)
            .args(["instructions", "disable", "style"])
            .assert()
            .success()
            .stdout(predicates::str::contains("target left untouched").not());
        let after = fs::read_to_string(&codex).unwrap();
        assert!(!after.contains("dalo:"), "{body}: {after}");
        assert!(after.contains("echo after"), "{body}: {after}");
    }
}

#[test]
fn enable_replaces_an_unchanged_block_the_fence_heuristic_would_refuse() {
    // A list continuation opens a fence indented by four spaces and closes
    // it with two, and the file has another fenced example after the block.
    // After the pack changes, sync accepts the unchanged block by its
    // recorded render hash; both forms of `enable` accept it the same way.
    let body = "Run checks:\n\n- Test:\n\n    ```sh\n    cargo test\n  ```\n";
    for form in ["global", "file"] {
        let (temp, home, store) = instruction_store();
        let pack = store.join("local/instructions/style.md");
        fs::write(&pack, body).unwrap();
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        let (file, enable) = if form == "global" {
            (
                home.join(".codex/AGENTS.md"),
                vec!["instructions", "enable", "style"],
            )
        } else {
            (
                project.clone(),
                vec!["instructions", "enable", "style", project.to_str().unwrap()],
            )
        };
        dalo_in(&home, &store).args(&enable).assert().success();
        let mut content = fs::read_to_string(&file).unwrap();
        content.push_str("\nExample:\n\n```sh\necho after\n```\n");
        fs::write(&file, &content).unwrap();
        fs::write(&pack, body.replace("cargo test", "cargo test --locked")).unwrap();

        dalo_in(&home, &store)
            .args(["--dry-run", "sync"])
            .assert()
            .success();
        let output = dalo_in(&home, &store).args(&enable).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "{form}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let after = fs::read_to_string(&file).unwrap();
        assert!(after.contains("cargo test --locked"), "{form}: {after}");
        assert!(after.contains("echo after"), "{form}: {after}");
        dalo_in(&home, &store)
            .args(["status", "--check"])
            .assert()
            .success();
    }
}

#[test]
fn removing_a_block_whose_end_marker_was_moved_into_a_list_fence_keeps_the_file() {
    // The real end marker is deleted, personal notes follow, and the end
    // marker is quoted inside a fenced code block of a list item. The span
    // from the start marker to that quote is not what Dalo rendered, and the
    // list fence around the quote is recognized, so no command removes it,
    // whether or not the pack can still be read.
    for pack_missing in [false, true] {
        let (temp, home, store) = instruction_store();
        let file = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "# Project rules\n").unwrap();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", file.to_str().unwrap()])
            .assert()
            .success();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        let mut damaged = Vec::new();
        for path in [&file, &home.join(".codex/AGENTS.md")] {
            let content = fs::read_to_string(path).unwrap().replace(
                "<!-- dalo:end style -->\n",
                "My personal notes.\n\n- ```md\n  <!-- dalo:end style -->\n  ```\n\nMore notes.\n",
            );
            fs::write(path, &content).unwrap();
            damaged.push((path.clone(), content));
        }
        if pack_missing {
            fs::remove_file(store.join("local/instructions/style.md")).unwrap();
        }

        dalo_in(&home, &store)
            .args(["instructions", "disable", "style", file.to_str().unwrap()])
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "the end marker sits inside a fenced code block",
            ))
            .stdout(predicates::str::contains("target left untouched"));
        dalo_in(&home, &store)
            .args(["instructions", "disable", "style"])
            .assert()
            .success()
            .stdout(predicates::str::contains("target left untouched"));
        for (path, content) in &damaged {
            assert_eq!(
                &fs::read_to_string(path).unwrap(),
                content,
                "{} pack_missing={pack_missing}",
                path.display()
            );
        }
    }
}

#[test]
fn a_removed_target_swapped_for_a_link_to_an_active_file_never_empties_it() {
    // A removed target's file is swapped for a link to a file a linked
    // target still uses: sync must not remove the block through the link.
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, "# Claude rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    remove_config_target(&store, "claude");
    let codex = home.join(".codex/AGENTS.md");
    let codex_before = fs::read_to_string(&codex).unwrap();
    fs::remove_file(&claude).unwrap();
    std::os::unix::fs::symlink(&codex, &claude).unwrap();

    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&codex).unwrap(), codex_before);
    assert!(
        fs::symlink_metadata(&claude)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let logical_targets = || {
        common::read_user_lock(&store)
            .active_instruction_packs
            .iter()
            .map(|entry| entry.logical_targets.clone())
            .collect::<Vec<_>>()
    };
    // The removed target's entry stays its own; Codex's entry stays Codex's.
    assert_eq!(
        logical_targets(),
        vec![vec!["claude".to_owned()], vec!["codex".to_owned()]]
    );

    // A changed pack refreshes the shared file once, through either path.
    fs::write(store.join("local/instructions/style.md"), "Changed rule.\n").unwrap();
    for _ in 0..2 {
        dalo_in(&home, &store).arg("sync").assert().success();
    }
    assert_eq!(
        fs::read_to_string(&codex).unwrap(),
        codex_before.replace("Original rule.", "Changed rule.")
    );
    assert!(
        fs::symlink_metadata(&claude)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        logical_targets(),
        vec![vec!["claude".to_owned()], vec!["codex".to_owned()]]
    );
    dalo_in(&home, &store)
        .arg("status")
        .assert()
        .stdout(predicates::str::contains("edited").not());
}

#[test]
fn removed_target_keeps_a_project_binding_its_linked_file_absorbed() {
    // The target's file links to the project file before either binding
    // exists. Each binding keeps its own lock entry, the target's becomes an
    // orphan once the target leaves config.toml, and the block survives in
    // either enable order. Naming the file keeps it refreshed.
    for project_first in [true, false] {
        let (temp, home, store) = instruction_store();
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(&project, "# Project rules\n").unwrap();
        let claude = home.join(".claude/CLAUDE.md");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&project, &claude).unwrap();
        let enable_project = |home: &Path, store: &Path| {
            dalo_in(home, store)
                .args(["instructions", "enable", "style", project.to_str().unwrap()])
                .assert()
                .success();
        };
        if project_first {
            enable_project(&home, &store);
        }
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        if !project_first {
            enable_project(&home, &store);
        }
        remove_config_target(&store, "claude");

        dalo_in(&home, &store).arg("sync").assert().success();
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Original rule."),
            "project_first={project_first}"
        );
        assert_eq!(
            common::read_user_lock(&store)
                .active_instruction_packs
                .len(),
            3,
            "project_first={project_first}"
        );

        // Naming the file again turns any orphaned entry into a plain file
        // binding that sync refreshes.
        enable_project(&home, &store);
        fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
        dalo_in(&home, &store).arg("sync").assert().success();
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Updated rule."),
            "project_first={project_first}"
        );
        dalo_in(&home, &store)
            .arg("next")
            .assert()
            .success()
            .stdout(predicates::str::contains("orphaned").not());
    }
}

#[test]
fn discarding_an_edit_touches_only_that_file() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let codex = home.join(".codex/AGENTS.md");
    let claude_edit = fs::read_to_string(&claude)
        .unwrap()
        .replace("Original rule.", "Claude edit.");
    let codex_edit = fs::read_to_string(&codex)
        .unwrap()
        .replace("Original rule.", "Codex edit.");
    fs::write(&claude, &claude_edit).unwrap();
    fs::write(&codex, &codex_edit).unwrap();

    let status = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    for file in [&claude, &codex] {
        assert!(
            status.lines().any(|line| {
                line.contains("discard the edit in this file only: dalo")
                    && line.ends_with(&format!(
                        " instructions enable local:style {}",
                        shell_quote(file)
                    ))
            }),
            "{status}"
        );
    }
    assert!(
        !status.contains("instructions enable local:style\n"),
        "{status}"
    );

    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&claude)
            .unwrap()
            .contains("Original rule.")
    );
    assert_eq!(fs::read_to_string(&codex).unwrap(), codex_edit);
    let lock = common::read_user_lock(&store);
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets == ["claude"])
    );

    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "local:style",
            codex.to_str().unwrap(),
        ])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();
}

/// Mirror of Dalo's shell quoting for one argument, applied to the resolved
/// path Dalo records for an instruction file.
fn shell_quote(path: &Path) -> String {
    let path = fs::canonicalize(path).unwrap();
    let text = path.to_str().unwrap();
    if !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_@%+=:,./-".contains(character))
    {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

#[test]
fn explicit_target_binding_of_an_unconfigured_target_is_never_removed() {
    // The lock cannot tell this `--target` binding from a delivery of the
    // global pack to a removed target, so sync keeps it either way.
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/style.md"),
        "Original rule.\n",
    )
    .unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", "--target", "claude"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let delivered = fs::read_to_string(&claude).unwrap();
    assert!(delivered.contains("Original rule."));

    for _ in 0..2 {
        dalo_in(&home, &store)
            .arg("sync")
            .assert()
            .success()
            .stdout(predicates::str::contains("instruction removed").not());
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            delivered,
            "the explicitly requested block stays"
        );
        assert_eq!(
            common::read_user_lock(&store)
                .active_instruction_packs
                .len(),
            2
        );
    }
    dalo_in(&home, &store)
        .arg("status")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned after `claude`"));

    // Naming the file makes it a file binding that sync refreshes.
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", claude.to_str().unwrap()])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&claude)
            .unwrap()
            .contains("Updated rule.")
    );
}

#[test]
fn removed_named_target_keeps_its_block_and_stops_receiving_updates() {
    let (temp, home, store) = instruction_store();
    let work_skills = temp.path().join("work/skills");
    fs::create_dir_all(&work_skills).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .arg(&work_skills)
        .args(["--name", "work-claude"])
        .assert()
        .success();
    let work_claude = temp.path().join("work/CLAUDE.md");
    fs::write(&work_claude, "# Work rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let delivered = fs::read_to_string(&work_claude).unwrap();
    assert!(delivered.contains("Original rule."));
    remove_config_target(&store, "work-claude");

    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&work_claude).unwrap(), delivered);
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&work_claude).unwrap(), delivered);
    assert!(
        fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains("Updated rule.")
    );
    // The commands name the file recorded in the lock entry.
    let status = String::from_utf8(
        dalo_in(&home, &store)
            .arg("status")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(status.contains("orphaned after `work-claude`"), "{status}");
    assert!(
        status.lines().any(|line| line.ends_with(&format!(
            " instructions disable local:style {}",
            shell_quote(&work_claude)
        ))),
        "{status}"
    );
}

#[test]
fn missing_block_recovery_converges_while_another_block_waits_for_sync() {
    for disable_claude in [false, true] {
        let (_temp, home, store) = instruction_store();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        let claude = home.join(".claude/CLAUDE.md");
        fs::write(&claude, "# Only my rules\n").unwrap();
        fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
        if disable_claude {
            let config_path = store.join("config.toml");
            let mut config: toml::Table =
                fs::read_to_string(&config_path).unwrap().parse().unwrap();
            for target in config["targets"].as_array_mut().unwrap() {
                if target["id"].as_str() == Some("claude") {
                    target["enabled"] = toml::Value::Boolean(false);
                }
            }
            fs::write(&config_path, toml::to_string(&config).unwrap()).unwrap();
        }
        dalo_in(&home, &store).arg("sync").assert().failure();

        let doctor = dalo_in(&home, &store)
            .args(["--json", "doctor"])
            .output()
            .unwrap();
        let doctor: Value = serde_json::from_slice(&doctor.stdout).unwrap();
        let next = doctor["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| {
                finding["code"] == "instruction_block_drift"
                    && finding["message"].as_str().unwrap().contains("missing")
            })
            .and_then(|finding| finding["next_command"].as_str())
            .expect("doctor names a command for the missing block")
            .to_owned();
        assert!(
            next.ends_with(&format!(
                "instructions enable local:style {}",
                shell_quote(&claude)
            )),
            "disable_claude={disable_claude}: {next}"
        );

        dalo_in(&home, &store)
            .args([
                "instructions",
                "enable",
                "local:style",
                claude.to_str().unwrap(),
            ])
            .assert()
            .success();
        dalo_in(&home, &store).arg("sync").assert().success();
        assert!(
            fs::read_to_string(home.join(".codex/AGENTS.md"))
                .unwrap()
                .contains("Updated rule.")
        );
        let claude_text = fs::read_to_string(&claude).unwrap();
        assert!(
            claude_text.starts_with("# Only my rules\n"),
            "{claude_text}"
        );
        assert!(claude_text.contains("Updated rule."), "{claude_text}");
    }
}

#[test]
fn edited_local_block_names_the_blocker_and_keeps_global_bindings_on_reenable() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let edited = fs::read_to_string(&claude)
        .unwrap()
        .replace("Original rule.", "Edited by hand.");
    fs::write(&claude, &edited).unwrap();

    dalo_in(&home, &store)
        .arg("status")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "local:style in ~/.claude/CLAUDE.md: block edited outside Dalo, which stops the next sync",
        ))
        .stdout(predicates::str::contains("keep the edit: copy it into"))
        .stdout(predicates::str::contains(format!(
            "instructions enable local:style {}\n",
            shell_quote(&claude)
        )));
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("Instruction pack `local:style`"));
    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicates::str::contains("copy the edit into"));
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);

    // Re-enabling for the file itself keeps the global binding intact.
    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    let lock = common::read_user_lock(&store);
    let claude_entry = lock
        .active_instruction_packs
        .iter()
        .find(|entry| entry.logical_targets == ["claude"])
        .expect("the claude entry keeps its logical target");
    assert_eq!(claude_entry.pack_id, "style");
    dalo_in(&home, &store).arg("sync").assert().success();

    // A changed pack file is refreshed by sync, so next points at sync.
    fs::write(store.join("local/instructions/style.md"), "Newer rule.\n").unwrap();
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "An instruction pack changed since its blocks were rendered.",
        ));
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(fs::read_to_string(&claude).unwrap().contains("Newer rule."));
}

/// The text after `label` on the first `status` line that has it, up to
/// `end` when given.
fn status_option(output: &str, label: &str, end: Option<&str>) -> String {
    let line = output
        .lines()
        .find_map(|line| line.trim().strip_prefix(label))
        .unwrap_or_else(|| panic!("status offers `{label}`:\n{output}"));
    let text = end.map_or(line, |end| {
        line.split_once(end)
            .unwrap_or_else(|| panic!("`{end}` follows `{label}`:\n{output}"))
            .0
    });
    text.trim_matches('\'').to_owned()
}

fn status_stdout(home: &Path, store: &Path) -> String {
    let output = dalo_in(home, store)
        .arg("status")
        .assert()
        .success()
        .get_output()
        .clone();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn copying_an_edited_local_block_into_its_pack_records_the_new_render() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let edited = fs::read_to_string(&claude)
        .unwrap()
        .replace("Original rule.", "Edited by hand.");
    fs::write(&claude, &edited).unwrap();

    // Follow the printed advice: copy the edit into the named pack file.
    let pack_file = status_option(
        &status_stdout(&home, &store),
        "keep the edit: copy it into ",
        Some(", then run: "),
    );
    assert_eq!(
        fs::canonicalize(&pack_file).unwrap(),
        fs::canonicalize(store.join("local/instructions/style.md")).unwrap()
    );
    fs::write(&pack_file, "Edited by hand.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);
    assert!(
        fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("Edited by hand.")
    );
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
    let lock = common::read_user_lock(&store);
    let hashes = lock
        .active_instruction_packs
        .iter()
        .map(|entry| entry.rendered_block_hash.clone())
        .collect::<Vec<_>>();
    assert_eq!(hashes.len(), 2);
    assert_eq!(hashes[0], hashes[1], "both files hold the same render");

    // The next pack change refreshes the block instead of reporting the
    // old edit again.
    fs::write(&pack_file, "Newer rule.\n").unwrap();
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();
    for file in [claude, home.join(".codex/AGENTS.md")] {
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("Newer rule."), "{}: {text}", file.display());
        assert!(!text.contains("Edited by hand."), "{text}");
    }
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

/// A global pack whose edited block in `~/.claude/CLAUDE.md` was disabled
/// for that file alone: the block stays, untracked.
fn untracked_edited_global_block() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
    let (temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let edited = fs::read_to_string(&claude)
        .unwrap()
        .replace("Original rule.", "Edited by hand.");
    fs::write(&claude, &edited).unwrap();

    let output = dalo_in(&home, &store)
        .args(["instructions", "disable", "style", claude.to_str().unwrap()])
        .assert()
        .success()
        .get_output()
        .clone();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains("`dalo sync` stops on this file until you resolve it"),
        "{text}"
    );
    assert!(!text.contains("restores the block"), "{text}");
    // The report shortens home paths, as it does for the file it names.
    assert!(
        text.contains("instructions enable local:style ~/.claude/CLAUDE.md;"),
        "{text}"
    );
    assert!(text.contains("remove the block by hand"), "{text}");
    assert!(text.contains("instructions disable local:style;"), "{text}");
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);

    // Status agrees with sync: both stop on the untracked edit.
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .code(1)
        .stderr(predicates::str::contains(
            "instruction block drift (local:style)",
        ));
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .code(1);
    dalo_in(&home, &store)
        .arg("sync")
        .assert()
        .code(1)
        .stderr(predicates::str::contains("has no lock entry"));
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);
    let status = status_stdout(&home, &store);
    assert!(
        status.contains(
            "local:style in ~/.claude/CLAUDE.md: edited block of a global pack has no lock entry, which stops the next sync"
        ),
        "{status}"
    );
    (temp, home, store)
}

#[test]
fn untracked_edited_global_block_keeps_the_edit_through_its_pack() {
    let (_temp, home, store) = untracked_edited_global_block();
    let claude = home.join(".claude/CLAUDE.md");
    let pack_file = status_option(
        &status_stdout(&home, &store),
        "keep the edit: copy it into ",
        Some(", then run: "),
    );
    fs::write(&pack_file, "Edited by hand.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
    for file in [claude.clone(), home.join(".codex/AGENTS.md")] {
        assert!(
            fs::read_to_string(&file)
                .unwrap()
                .contains("Edited by hand.")
        );
    }
    // The file is tracked again, with its logical target.
    let lock = common::read_user_lock(&store);
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets == ["claude"])
    );
    fs::write(&pack_file, "Newer rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(fs::read_to_string(&claude).unwrap().contains("Newer rule."));
}

#[test]
fn untracked_edited_global_block_can_be_discarded_in_its_file() {
    let (_temp, home, store) = untracked_edited_global_block();
    let claude = home.join(".claude/CLAUDE.md");
    let status = status_stdout(&home, &store);
    let discard = status_option(&status, "discard the edit in this file only: ", None);
    assert!(
        discard.ends_with(&format!(
            "instructions enable local:style {}",
            shell_quote(&claude)
        )),
        "{discard}"
    );
    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "local:style",
            claude.to_str().unwrap(),
        ])
        .assert()
        .success();
    let text = fs::read_to_string(&claude).unwrap();
    assert!(text.contains("Original rule."), "{text}");
    assert!(!text.contains("Edited by hand."), "{text}");
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();
    let lock = common::read_user_lock(&store);
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets == ["claude"])
    );
}

#[test]
fn untracked_edited_global_block_removed_by_hand_is_rendered_again() {
    let (_temp, home, store) = untracked_edited_global_block();
    let claude = home.join(".claude/CLAUDE.md");
    let status = status_stdout(&home, &store);
    let manual = status_option(&status, "remove the block by hand: delete it from ", None);
    assert!(
        manual.contains(", then run: ") && manual.contains(" sync"),
        "{manual}"
    );
    let text = fs::read_to_string(&claude).unwrap();
    let start = text.find("<!-- dalo:start style -->").unwrap();
    let end_marker = "<!-- dalo:end style -->\n";
    let end = text.find(end_marker).unwrap() + end_marker.len();
    fs::write(&claude, format!("{}{}", &text[..start], &text[end..])).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    let text = fs::read_to_string(&claude).unwrap();
    assert!(text.contains("Original rule."), "{text}");
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn untracked_edited_global_block_stays_when_the_pack_is_disabled_everywhere() {
    let (_temp, home, store) = untracked_edited_global_block();
    let claude = home.join(".claude/CLAUDE.md");
    let edited = fs::read_to_string(&claude).unwrap();
    let status = status_stdout(&home, &store);
    let stop = status_option(&status, "stop delivering the pack everywhere: ", None);
    assert!(
        stop.contains("instructions disable local:style; the edited block stays in"),
        "{stop}"
    );
    dalo_in(&home, &store)
        .args(["instructions", "disable", "local:style"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&claude).unwrap(), edited);
    assert!(
        !fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap_or_default()
            .contains("dalo:start style")
    );
}

#[test]
fn file_disable_of_a_global_pack_warns_for_linked_instruction_files() {
    let (temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    // Same exit code as before: the file form still disables, and warns
    // that sync restores the block.
    for selector in ["style", "local:style"] {
        dalo_in(&home, &store).arg("sync").assert().success();
        let output = dalo_in(&home, &store)
            .args([
                "instructions",
                "disable",
                selector,
                claude.to_str().unwrap(),
            ])
            .assert()
            .success()
            .get_output()
            .clone();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(text.contains("`local:style` is enabled globally"), "{text}");
        assert!(
            text.contains(&format!("instructions disable {selector}` without a file")),
            "{text}"
        );
    }
    let json = dalo_in(&home, &store)
        .args([
            "--json",
            "instructions",
            "disable",
            "style",
            claude.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(json.status.success());
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert!(
        report["warning"]
            .as_str()
            .unwrap()
            .contains("enabled globally"),
        "{report}"
    );
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&claude)
            .unwrap()
            .contains("Original rule."),
        "sync restores the global block"
    );

    // A project file no linked target uses stays an independent binding.
    let project = temp.path().join("project/AGENTS.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "style",
            project.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicates::str::contains("enabled globally").not())
        .stderr(predicates::str::contains("enabled globally").not());
    assert!(
        !fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule.")
    );

    // Disabling globally removes the block from every linked file.
    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        !fs::read_to_string(&claude)
            .unwrap()
            .contains("Original rule.")
    );
}

#[test]
fn instructions_list_reports_global_scoped_and_available_packs_even_without_compatible_targets() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    let project_file = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(project_file.parent().unwrap()).unwrap();

    dalo_in(&home, &store).arg("init").assert().success();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/global-pack.md"),
        "Global rule.\n",
    )
    .unwrap();
    fs::write(
        store.join("local/instructions/scoped-pack.md"),
        "Scoped rule.\n",
    )
    .unwrap();
    fs::write(
        store.join("local/instructions/unused-pack.md"),
        "Unused rule.\n",
    )
    .unwrap();

    // Enable global-pack with 0 compatible linked targets (only cursor linked).
    dalo_in(&home, &store)
        .args(["target", "link", "cursor"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "global-pack"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "scoped-pack"])
        .arg(&project_file)
        .assert()
        .success();

    let output = dalo_in(&home, &store)
        .args(["instructions", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    assert!(
        text.contains("local:global-pack")
            && text.contains("global (0 compatible targets linked · 1 unsupported)"),
        "list should show global pack even with 0 compatible linked targets:\n{text}"
    );
    assert!(
        text.contains("scoped-pack -> ") && text.contains("AGENTS.md"),
        "list should show explicit file binding:\n{text}"
    );
    assert!(
        text.contains("local:unused-pack"),
        "list should show available disabled pack:\n{text}"
    );

    // Now link codex + claude too and verify `global (2 linked · 1 unsupported)`.
    for agent in ["codex", "claude"] {
        dalo_in(&home, &store)
            .args(["target", "link", agent])
            .assert()
            .success();
    }
    let output_linked = dalo_in(&home, &store)
        .args(["instructions", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text_linked = String::from_utf8(output_linked).unwrap();
    assert!(
        text_linked.contains("global (2 linked · 1 unsupported)"),
        "list should show 2 linked + 1 unsupported:\n{text_linked}"
    );

    // JSON preserves active_instruction_packs and adds additive global_packs, scoped_bindings, available_packs.
    let json_bytes = dalo_in(&home, &store)
        .args(["--json", "instructions", "list"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&json_bytes).unwrap();
    assert!(json["active_instruction_packs"].is_array());
    assert_eq!(json["global_packs"][0]["pack_ref"], "local:global-pack");
    assert_eq!(
        json["global_packs"][0]["linked_targets"],
        serde_json::json!(["claude", "codex"])
    );
    assert_eq!(
        json["global_packs"][0]["unsupported_targets"],
        serde_json::json!(["cursor"])
    );
    assert_eq!(json["scoped_bindings"][0]["pack_id"], "scoped-pack");
    assert_eq!(json["available_packs"][0]["id"], "unused-pack");
}

#[test]
fn instructions_show_is_read_only_and_reports_destinations_and_preview() {
    let (_temp, home, store) = instruction_store();
    let project_file = _temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project_file.parent().unwrap()).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "cursor"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .arg(&project_file)
        .assert()
        .success();

    let before_config = fs::read(store.join("config.toml")).unwrap();
    let before_lock = fs::read(store.join("lock.toml")).unwrap();
    let output = dalo_in(&home, &store)
        .args(["--dry-run", "instructions", "show", "style"])
        .assert()
        .success()
        .stderr(predicates::str::contains("--dry-run has no effect"))
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();
    assert!(text.contains("pack: local:style"), "{text}");
    assert!(text.contains("source: local"), "{text}");
    assert!(text.contains("global: yes"), "{text}");
    assert!(text.contains("AGENTS.md"), "{text}");
    assert!(text.contains("CLAUDE.md"), "{text}");
    assert!(text.contains("cursor:"), "{text}");
    assert!(text.contains("Original rule."), "{text}");
    assert_eq!(fs::read(store.join("config.toml")).unwrap(), before_config);
    assert_eq!(fs::read(store.join("lock.toml")).unwrap(), before_lock);

    let json_bytes = dalo_in(&home, &store)
        .args(["--json", "instructions", "show", "local:style"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let json: serde_json::Value = serde_json::from_slice(&json_bytes).unwrap();
    assert_eq!(json["pack_ref"], "local:style");
    assert_eq!(json["source_id"], "local");
    assert_eq!(json["global"], true);
    assert!(json["body"].as_str().unwrap().contains("Original rule."));
    assert_eq!(json["linked_targets"].as_array().unwrap().len(), 2);
    assert_eq!(json["skipped_targets"][0]["target_id"], "cursor");
    assert_eq!(json["explicit_files"].as_array().unwrap().len(), 1);
}

#[test]
fn missing_pack_blocks_preview_and_apply_before_any_store_change() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", "--target", "codex"])
        .assert()
        .success();
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut config = dalo::store::read_config(&paths).unwrap();
    config.version = 2;
    config.targets.clear();
    dalo::store::write_config(&paths, &config).unwrap();
    let before = fs::read(&paths.config_file).unwrap();
    let lock = fs::read(&paths.lock_file).unwrap();
    fs::remove_file(store.join("local/instructions/style.md")).unwrap();
    for args in [
        ["--dry-run", "migrate-v2"],
        ["migrate-v2", "--yes"],
        ["instructions", "reconcile"],
    ] {
        dalo_in(&home, &store).args(args).assert().failure();
        assert_eq!(fs::read(&paths.config_file).unwrap(), before);
        assert_eq!(fs::read(&paths.lock_file).unwrap(), lock);
        assert!(!home.join(".claude/CLAUDE.md").exists());
        assert!(!store.join("backup-v1").exists());
    }
}

#[test]
fn failed_global_sync_leaves_active_targets_and_lock_intact() {
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut config = dalo::store::read_config(&paths).unwrap();
    config.instructions.global.push("local:missing".into());
    dalo::store::write_config(&paths, &config).unwrap();
    let lock = fs::read(&paths.lock_file).unwrap();
    fs::write(store.join("local/instructions/style.md"), "Updated rule.").unwrap();
    dalo_in(&home, &store).arg("sync").assert().failure();
    assert_eq!(fs::read(&paths.lock_file).unwrap(), lock);
    assert!(
        fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("Original rule.")
    );
}

#[test]
fn clearing_last_declaration_does_not_revive_cached_targets() {
    let (_temp, home, store) = instruction_store();
    let paths = dalo::store::StorePaths::new(store.clone());
    let mut config = dalo::store::read_config(&paths).unwrap();
    config.targets.clear();
    dalo::store::write_config(&paths, &config).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(dalo::store::read_state(&paths).unwrap().targets.is_empty());
    assert!(dalo::store::read_config(&paths).unwrap().targets.is_empty());
}

#[test]
fn global_disable_handles_a_file_two_targets_share_through_a_symlink_once() {
    // Claude's instruction file links to Codex's, so both targets resolve to
    // one physical file. Disabling the pack must lock and edit that file
    // once, not wait on its own lock.
    let (_temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    let codex = home.join(".codex/AGENTS.md");
    fs::remove_file(&claude).unwrap();
    std::os::unix::fs::symlink(&codex, &claude).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    let before = fs::read_to_string(&codex).unwrap();
    assert_eq!(before.matches("Original rule.").count(), 1, "{before}");

    let output = dalo_in(&home, &store)
        .args(["--json", "instructions", "disable", "style"])
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "disable must not hang: {stderr}"
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let operations = report["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{report}");

    let after = fs::read_to_string(&codex).unwrap();
    assert!(!after.contains("Original rule."), "{after}");
    assert!(!after.contains("dalo:"), "{after}");
    assert!(
        fs::symlink_metadata(&claude)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let config = fs::read_to_string(store.join("config.toml")).unwrap();
    assert!(!config.contains("style"), "{config}");
    assert!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .is_empty()
    );
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&codex).unwrap(), after);
}

#[test]
fn global_disable_clears_every_lock_entry_of_a_missing_file_shared_through_a_linked_folder() {
    // Antigravity's folder links to Codex's, so both targets name one
    // instruction file, and that file is gone. Disabling the pack must drop
    // the lock entries of both paths, or the next sync looks for a managed
    // block that is no longer there.
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    for agent in ["codex", "antigravity"] {
        dalo_in(&home, &store)
            .args(["target", "link", agent])
            .assert()
            .success();
    }
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/style.md"),
        "Original rule.\n",
    )
    .unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    assert_eq!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .len(),
        2
    );
    let gemini = home.join(".gemini");
    fs::remove_dir_all(&gemini).unwrap();
    std::os::unix::fs::symlink(home.join(".codex"), &gemini).unwrap();
    fs::remove_file(home.join(".codex/AGENTS.md")).unwrap();

    let output = dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .timeout(std::time::Duration::from_secs(20))
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lock = common::read_user_lock(&store);
    assert!(
        lock.active_instruction_packs.is_empty(),
        "{:?}",
        lock.active_instruction_packs
    );
    dalo_in(&home, &store).arg("sync").assert().success();
}

#[test]
fn global_disable_resolves_relative_lock_entries_against_the_store() {
    // A legacy lock entry records an explicit binding relative to the store.
    // Run from a folder where that relative path names the deleted file of
    // another target, global disable must still resolve the entry against
    // the store and keep the unrelated binding.
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    let work_skills = home.join("work/skills");
    fs::create_dir_all(&work_skills).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .arg(&work_skills)
        .args(["--name", "work-claude"])
        .assert()
        .success();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/style.md"),
        "Original rule.\n",
    )
    .unwrap();
    let project = store.join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    // Record the explicit binding the way older releases did: relative to
    // the store root.
    let lock_path = store.join("lock.toml");
    let lock_text = fs::read_to_string(&lock_path).unwrap();
    let absolute = format!("\"{}\"", fs::canonicalize(&project).unwrap().display());
    assert!(lock_text.contains(&absolute), "{lock_text}");
    fs::write(
        &lock_path,
        lock_text.replace(&absolute, "\"project/CLAUDE.md\""),
    )
    .unwrap();
    // From `home`, `project/CLAUDE.md` names the work target's file.
    std::os::unix::fs::symlink(home.join("work"), home.join("project")).unwrap();
    fs::remove_file(home.join("work/CLAUDE.md")).unwrap();

    dalo_in(&home, &store)
        .current_dir(&home)
        .args(["instructions", "disable", "style"])
        .timeout(std::time::Duration::from_secs(20))
        .assert()
        .success();
    let lock = common::read_user_lock(&store);
    assert_eq!(
        lock.active_instruction_packs.len(),
        1,
        "{:?}",
        lock.active_instruction_packs
    );
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule.")
    );
}

#[test]
fn global_disable_retires_orphaned_blocks_of_removed_named_targets() {
    // A named target leaves config.toml and its block becomes an orphan.
    // Disabling the pack everywhere must also retire that block, or the
    // lock entry outlives the global pack and sync refreshes it again.
    for edited in [false, true] {
        let (temp, home, store) = instruction_store();
        let work_skills = temp.path().join("work/skills");
        fs::create_dir_all(&work_skills).unwrap();
        dalo_in(&home, &store)
            .args(["target", "link", "claude"])
            .arg(&work_skills)
            .args(["--name", "work-claude"])
            .assert()
            .success();
        let work_claude = temp.path().join("work/CLAUDE.md");
        fs::write(&work_claude, "# Work rules\n").unwrap();
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(&project, "# Project rules\n").unwrap();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", project.to_str().unwrap()])
            .assert()
            .success();
        remove_config_target(&store, "work-claude");
        dalo_in(&home, &store).arg("sync").assert().success();
        let kept = if edited {
            let text = fs::read_to_string(&work_claude)
                .unwrap()
                .replace("Original rule.", "My work edit.");
            fs::write(&work_claude, &text).unwrap();
            text
        } else {
            "# Work rules\n".to_owned()
        };

        let disable = dalo_in(&home, &store)
            .args(["instructions", "disable", "style"])
            .assert()
            .success();
        if edited {
            disable.stdout(predicates::str::contains("target left untouched"));
        }
        assert_eq!(
            fs::read_to_string(&work_claude).unwrap(),
            kept,
            "edited={edited}"
        );
        let entries = common::read_user_lock(&store).active_instruction_packs;
        assert_eq!(entries.len(), 1, "edited={edited}: {entries:?}");
        assert!(entries[0].logical_targets.is_empty(), "{entries:?}");
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Original rule.")
        );

        // A later pack change reaches the file binding, never the removed
        // target's file.
        fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
        for _ in 0..2 {
            dalo_in(&home, &store).arg("sync").assert().success();
        }
        assert_eq!(
            fs::read_to_string(&work_claude).unwrap(),
            kept,
            "edited={edited}"
        );
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Updated rule.")
        );
        assert!(
            !fs::read_to_string(home.join(".claude/CLAUDE.md"))
                .unwrap()
                .contains("rule.")
        );
    }
}

#[test]
fn global_disable_keeps_a_block_an_explicit_binding_reaches_through_a_link() {
    // The Claude file became a link to a project file that has its own
    // explicit binding of the pack. Disabling the pack everywhere retires
    // the Claude delivery but never the project binding.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::remove_file(&claude).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    // A sync in between keeps the project binding an explicit file binding
    // instead of handing it the Claude delivery.
    dalo_in(&home, &store).arg("sync").assert().success();
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 3, "{entries:?}");
    assert!(
        entries.iter().any(|entry| entry.logical_targets.is_empty()
            && entry.target == fs::canonicalize(&project).unwrap()),
        "{entries:?}"
    );

    let disable = dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule."),
        "the project binding keeps its block"
    );
    disable.stdout(predicates::str::contains(
        "the block stays because the explicit file binding",
    ));
    assert!(
        !fs::read_to_string(home.join(".codex/AGENTS.md"))
            .unwrap()
            .contains("rule.")
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].logical_targets.is_empty(), "{entries:?}");
    assert_eq!(entries[0].target, fs::canonicalize(&project).unwrap());

    // The kept entry still verifies the block: sync refreshes it, and the
    // project binding is reported as healthy.
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );
    dalo_in(&home, &store).arg("doctor").assert().success();
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());

    // Disabling the project binding itself removes the block.
    dalo_in(&home, &store)
        .args([
            "instructions",
            "disable",
            "style",
            project.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&project).unwrap(), "# Project rules\n");
    assert!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .is_empty()
    );
}

#[test]
fn global_disable_retires_a_removed_named_target_that_shares_a_project_binding() {
    // A removed named target's file links to a project file bound
    // separately. Disabling the pack everywhere retires the removed
    // target's orphaned entry on its own and keeps the project binding, so
    // the removed target never receives the pack again once the two files
    // separate.
    let (temp, home, store) = instruction_store();
    let work_skills = temp.path().join("work/skills");
    fs::create_dir_all(&work_skills).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .arg(&work_skills)
        .args(["--name", "work-claude"])
        .assert()
        .success();
    let work_claude = temp.path().join("work/CLAUDE.md");
    fs::write(&work_claude, "# Work rules\n").unwrap();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    fs::remove_file(&work_claude).unwrap();
    std::os::unix::fs::symlink(&project, &work_claude).unwrap();
    remove_config_target(&store, "work-claude");
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets == ["work-claude"]),
        "the removed target's entry is an orphan before the disable"
    );

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].logical_targets.is_empty(), "{entries:?}");
    assert_eq!(entries[0].target, fs::canonicalize(&project).unwrap());
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule."),
        "the project binding keeps its block"
    );

    // The two paths separate. A pack change reaches the project binding,
    // never the removed target's file.
    fs::remove_file(&work_claude).unwrap();
    fs::write(&work_claude, "# Work rules\n").unwrap();
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    for _ in 0..2 {
        dalo_in(&home, &store).arg("sync").assert().success();
    }
    assert_eq!(fs::read_to_string(&work_claude).unwrap(), "# Work rules\n");
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());
}

#[test]
fn global_disable_hands_a_kept_binding_the_render_its_block_holds() {
    // The project binding was rendered at one pack revision and the global
    // delivery at a later one. Once the project file links to Claude's file,
    // the block there is the global render. The kept project binding takes
    // over that render's hash, so the next pack change refreshes the block
    // instead of reporting an edit.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let recorded_project = fs::canonicalize(project.parent().unwrap())
        .unwrap()
        .join("CLAUDE.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Second rule.\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::remove_file(&project).unwrap();
    std::os::unix::fs::symlink(&claude, &project).unwrap();

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&claude)
            .unwrap()
            .contains("Second rule.")
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].target, recorded_project, "{entries:?}");

    fs::write(store.join("local/instructions/style.md"), "Third rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    let content = fs::read_to_string(&claude).unwrap();
    assert!(content.contains("Third rule."), "{content}");
    assert!(!content.contains("Second rule."), "{content}");
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicates::str::contains("changed outside Dalo").not());
}

#[test]
fn global_disable_reads_a_relative_binding_against_the_store_only() {
    // A legacy lock records an explicit binding as `.claude/CLAUDE.md`,
    // relative to the store. Run from the home folder, that spelling also
    // names Claude's own file, which must still lose its block and entry.
    let (_temp, home, store) = instruction_store();
    let binding = store.join(".claude/CLAUDE.md");
    fs::create_dir_all(binding.parent().unwrap()).unwrap();
    fs::write(&binding, "# Store-side rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", binding.to_str().unwrap()])
        .assert()
        .success();
    let lock_path = store.join("lock.toml");
    let lock_text = fs::read_to_string(&lock_path).unwrap();
    let absolute = format!("\"{}\"", fs::canonicalize(&binding).unwrap().display());
    assert!(lock_text.contains(&absolute), "{lock_text}");
    fs::write(
        &lock_path,
        lock_text.replace(&absolute, "\".claude/CLAUDE.md\""),
    )
    .unwrap();

    dalo_in(&home, &store)
        .current_dir(&home)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert!(
        !fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains("Original rule."),
        "Claude's block goes with its entry"
    );
    assert!(
        fs::read_to_string(&binding)
            .unwrap()
            .contains("Original rule."),
        "the store-relative binding keeps its block"
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0].target, Path::new(".claude/CLAUDE.md"));
}

#[test]
fn target_disable_of_a_built_in_target_does_not_need_state_toml() {
    // `--target claude` names a built-in target, whose file is known
    // without `state.toml`. A corrupt or missing state file must not turn
    // the disable into a failure.
    for case in ["corrupt", "missing"] {
        let (_temp, home, store) = instruction_store();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", "--target", "claude"])
            .assert()
            .success();
        if case == "corrupt" {
            fs::write(store.join("state.toml"), "not = [valid\n").unwrap();
        } else {
            fs::remove_file(store.join("state.toml")).unwrap();
            fs::remove_file(store.join("approvals.toml")).unwrap();
        }

        dalo_in(&home, &store)
            .args(["instructions", "disable", "style", "--target", "claude"])
            .assert()
            .success();
        assert!(
            !fs::read_to_string(home.join(".claude/CLAUDE.md"))
                .unwrap()
                .contains("Original rule."),
            "{case}"
        );
        assert!(
            common::read_user_lock(&store)
                .active_instruction_packs
                .is_empty(),
            "{case}"
        );
    }
}

#[test]
fn global_disable_retires_a_binding_of_a_case_only_alias_of_a_native_file() {
    // On a case-insensitive file system, `~/.claude/claude.md` is Claude's
    // own file. A binding recorded under that spelling is Claude's delivery,
    // so the global disable retires it and later syncs leave the file alone.
    // The binding creates the file, so it keeps the alias's spelling.
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    let alias = home.join(".claude/claude.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    assert!(!claude.exists());
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", alias.to_str().unwrap()])
        .assert()
        .success();
    if !claude.exists() {
        // A case-sensitive file system: the alias is another file.
        return;
    }
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].logical_targets.is_empty(), "{entries:?}");
    assert!(entries[0].target.ends_with("claude.md"), "{entries:?}");

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert!(
        !fs::read_to_string(&claude)
            .unwrap()
            .contains("Original rule.")
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert!(entries.is_empty(), "{entries:?}");

    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(!fs::read_to_string(&claude).unwrap().contains("rule."));
}

#[test]
fn global_disable_retires_a_delivery_to_a_file_no_configured_target_uses() {
    // Claude's file linked to the `work-claude` target's file, so the
    // global enable recorded one entry for both targets. Once `work-claude`
    // left config.toml and Claude got a file of its own, that entry names
    // neither target's file but is no orphan, because `claude` is still
    // configured. The global disable retires it anyway, and later syncs
    // never write into the removed target's file again.
    let (temp, home, store) = instruction_store();
    let work_skills = temp.path().join("work/skills");
    fs::create_dir_all(&work_skills).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .arg(&work_skills)
        .args(["--name", "work-claude"])
        .assert()
        .success();
    let work_claude = temp.path().join("work/CLAUDE.md");
    fs::write(&work_claude, "# Work rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    if fs::symlink_metadata(&claude).is_ok() {
        fs::remove_file(&claude).unwrap();
    }
    std::os::unix::fs::symlink(&work_claude, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    assert!(
        common::read_user_lock(&store)
            .active_instruction_packs
            .iter()
            .any(|entry| entry.logical_targets == ["claude", "work-claude"]),
        "one entry serves both targets"
    );
    remove_config_target(&store, "work-claude");
    fs::remove_file(&claude).unwrap();
    fs::write(&claude, "# Claude rules\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&work_claude).unwrap(), "# Work rules\n");
    assert_eq!(fs::read_to_string(&claude).unwrap(), "# Claude rules\n");
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert!(entries.is_empty(), "{entries:?}");

    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    for _ in 0..2 {
        dalo_in(&home, &store).arg("sync").assert().success();
    }
    assert_eq!(fs::read_to_string(&work_claude).unwrap(), "# Work rules\n");
    assert_eq!(fs::read_to_string(&claude).unwrap(), "# Claude rules\n");
}

#[test]
fn naming_a_file_never_reaches_a_store_relative_binding_through_the_working_directory() {
    // A legacy lock records a store file's binding as `CLAUDE.md`, relative
    // to the store. A project's `CLAUDE.md` has its own binding, and its
    // block was edited to match the store binding's older render. Disabling
    // `CLAUDE.md` from the project folder must act on the project binding
    // alone: the edit stays and the store binding keeps its entry, whether
    // or not the store file still exists.
    for store_file_exists in [true, false] {
        let (temp, home, store) = instruction_store();
        let store_file = store.join("CLAUDE.md");
        fs::write(&store_file, "# Store rules\n").unwrap();
        dalo_in(&home, &store)
            .args([
                "instructions",
                "enable",
                "style",
                store_file.to_str().unwrap(),
            ])
            .assert()
            .success();
        let lock_path = store.join("lock.toml");
        let lock_text = fs::read_to_string(&lock_path).unwrap();
        let absolute = format!("\"{}\"", fs::canonicalize(&store_file).unwrap().display());
        assert!(lock_text.contains(&absolute), "{lock_text}");
        fs::write(&lock_path, lock_text.replace(&absolute, "\"CLAUDE.md\"")).unwrap();
        if !store_file_exists {
            fs::remove_file(&store_file).unwrap();
        }

        fs::write(store.join("local/instructions/style.md"), "Second rule.\n").unwrap();
        let project_dir = temp.path().join("project");
        fs::create_dir_all(&project_dir).unwrap();
        let project = project_dir.join("CLAUDE.md");
        fs::write(&project, "# Project rules\n").unwrap();
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", project.to_str().unwrap()])
            .assert()
            .success();
        let edited = fs::read_to_string(&project)
            .unwrap()
            .replace("Second rule.", "Original rule.");
        fs::write(&project, &edited).unwrap();

        dalo_in(&home, &store)
            .current_dir(&project_dir)
            .args(["instructions", "disable", "style", "CLAUDE.md"])
            .assert()
            .success()
            .stdout(predicates::str::contains("warning:"));
        assert_eq!(
            fs::read_to_string(&project).unwrap(),
            edited,
            "the edited project block stays ({store_file_exists})"
        );
        let entries = common::read_user_lock(&store).active_instruction_packs;
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].target, Path::new("CLAUDE.md"), "{entries:?}");
        if store_file_exists {
            assert!(
                fs::read_to_string(&store_file)
                    .unwrap()
                    .contains("Original rule.")
            );
        }
    }
}

#[test]
fn sync_lets_an_explicit_binding_serve_a_target_file_linked_to_it() {
    // Claude's file is a link to a project file with its own binding of a
    // team pack that is also global. Linking Claude and syncing must not
    // record a second entry for that file, so the binding can still be
    // adopted by naming the file.
    let temp = TempDir::new().unwrap();
    let home = temp.path().join("home");
    let store = temp.path().join("store");
    fs::create_dir_all(&home).unwrap();
    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    let repo = temp.path().join("team");
    fs::create_dir_all(repo.join("instructions")).unwrap();
    fs::write(
        repo.join("instructions/design-context.md"),
        "version: 1\n\nTeam body.\n",
    )
    .unwrap();
    common::create_git_skill_repo(&repo);
    common::add_source(&store, "team", &repo);
    dalo_in(&home, &store)
        .args(["instructions", "enable", "team:design-context"])
        .assert()
        .success();
    let project = temp.path().join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args([
            "instructions",
            "enable",
            "team:design-context",
            project.to_str().unwrap(),
        ])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();
    dalo_in(&home, &store).arg("sync").assert().success();

    let canonical = fs::canonicalize(&project).unwrap();
    let entries = common::read_user_lock(&store).active_instruction_packs;
    let on_project = entries
        .iter()
        .filter(|entry| {
            fs::canonicalize(store.join(&entry.target)).ok().as_ref() == Some(&canonical)
        })
        .collect::<Vec<_>>();
    assert_eq!(on_project.len(), 1, "{entries:?}");
    assert!(on_project[0].logical_targets.is_empty(), "{entries:?}");
    // A second sync settles on the same lock.
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(
        common::read_user_lock(&store).active_instruction_packs,
        entries
    );
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();

    let edited = fs::read_to_string(&project)
        .unwrap()
        .replace("Team body.", "Project variant.");
    fs::write(&project, edited).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "adopt", "team:design-context"])
        .arg(&project)
        .assert()
        .success();
}

#[test]
fn global_disable_hands_kept_bindings_the_render_of_a_kept_binding() {
    // Bindings A and B were rendered at revisions 1 and 2, the global
    // delivery at revision 3. A and Claude's file then link to B, whose
    // block is B's own revision 2 render. After the global disable both
    // kept bindings verify that block, so sync refreshes it.
    let (temp, home, store) = instruction_store();
    let first = temp.path().join("a/CLAUDE.md");
    let second = temp.path().join("b/CLAUDE.md");
    for file in [&first, &second] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "# Project rules\n").unwrap();
    }
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", first.to_str().unwrap()])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Second rule.\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", second.to_str().unwrap()])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Third rule.\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    for link in [&first, &claude] {
        fs::remove_file(link).unwrap();
        std::os::unix::fs::symlink(&second, link).unwrap();
    }

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&second)
            .unwrap()
            .contains("Second rule.")
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(
        entries[0].rendered_block_hash, entries[1].rendered_block_hash,
        "{entries:?}"
    );

    fs::write(store.join("local/instructions/style.md"), "Fourth rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    let content = fs::read_to_string(&second).unwrap();
    assert!(content.contains("Fourth rule."), "{content}");
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn global_disable_retires_a_stale_delivery_whose_file_became_a_folder() {
    // Claude's file linked to a project file when the pack became global,
    // so the delivery names the project file. The link is gone and the
    // project file became a folder. The global disable leaves the folder
    // alone, retires the stale entry with a warning, and succeeds.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    if fs::symlink_metadata(&claude).is_ok() {
        fs::remove_file(&claude).unwrap();
    }
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    fs::remove_file(&claude).unwrap();
    fs::remove_file(&project).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("notes.md"), "keep\n").unwrap();

    let output = dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("warning:"), "{output}");
    assert!(output.contains("CLAUDE.md"), "{output}");
    assert!(project.is_dir());
    assert_eq!(
        fs::read_to_string(project.join("notes.md")).unwrap(),
        "keep\n"
    );
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert!(entries.is_empty(), "{entries:?}");
    let config = fs::read_to_string(store.join("config.toml")).unwrap();
    assert!(!config.contains("style"), "{config}");
}

#[test]
fn global_disable_retires_a_stale_delivery_whose_file_became_read_only() {
    // As above, but the project file stayed and became read-only. Writing
    // it would fail and roll the whole disable back, so it is left as it
    // is, the stale entry retires with a warning, and the disable succeeds.
    use std::os::unix::fs::PermissionsExt;
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/CLAUDE.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    if fs::symlink_metadata(&claude).is_ok() {
        fs::remove_file(&claude).unwrap();
    }
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    fs::remove_file(&claude).unwrap();
    let before = fs::read_to_string(&project).unwrap();
    fs::set_permissions(&project, fs::Permissions::from_mode(0o444)).unwrap();

    let output = dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains("warning:"), "{output}");
    assert_eq!(fs::read_to_string(&project).unwrap(), before);
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert!(entries.is_empty(), "{entries:?}");
    let config = fs::read_to_string(store.join("config.toml")).unwrap();
    assert!(!config.contains("style"), "{config}");
}

#[test]
fn target_disable_keeps_the_render_a_kept_binding_took_over() {
    // Bindings A and B were rendered at revisions 1 and 2. A and Claude's
    // file then link to B. A disable for Claude retires no entry, but A
    // takes over B's revision 2 render, and that must reach lock.toml, or
    // the next sync reports A's block as changed outside Dalo.
    let (temp, home, store) = instruction_store();
    let first = temp.path().join("a/CLAUDE.md");
    let second = temp.path().join("b/CLAUDE.md");
    for file in [&first, &second] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "# Project rules\n").unwrap();
    }
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", first.to_str().unwrap()])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Second rule.\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", second.to_str().unwrap()])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    for link in [&first, &claude] {
        if fs::symlink_metadata(link).is_ok() {
            fs::remove_file(link).unwrap();
        }
        std::os::unix::fs::symlink(&second, link).unwrap();
    }

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style", "--target", "claude"])
        .assert()
        .success();
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(
        entries[0].rendered_block_hash, entries[1].rendered_block_hash,
        "{entries:?}"
    );

    fs::write(store.join("local/instructions/style.md"), "Third rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    let content = fs::read_to_string(&second).unwrap();
    assert!(content.contains("Third rule."), "{content}");
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn an_untracked_block_equal_to_the_current_render_is_not_malformed() {
    // A newly linked target's file already holds the exact block the pack
    // renders now, with a list fence the fence heuristic would refuse and
    // another fenced example after it. Sync adopts it unchanged, so status
    // must not report it as malformed either.
    let body = "Run checks:\n\n- Test:\n\n    ```sh\n    cargo test\n  ```\n";
    let (_temp, home, store) = instruction_store();
    fs::write(store.join("local/instructions/style.md"), body).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let codex = fs::read_to_string(home.join(".codex/AGENTS.md")).unwrap();
    let gemini = home.join(".gemini/AGENTS.md");
    fs::create_dir_all(gemini.parent().unwrap()).unwrap();
    let content = format!("# Gemini rules\n\n{codex}\nExample:\n\n```sh\necho after\n```\n");
    fs::write(&gemini, &content).unwrap();
    dalo_in(&home, &store)
        .args(["target", "link", "antigravity"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&gemini).unwrap(), content);

    let status = dalo_in(&home, &store)
        .args(["status", "--check"])
        .output()
        .unwrap();
    assert_eq!(
        status.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(fs::read_to_string(&gemini).unwrap(), content);
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

/// Lock entries of the `style` pack as `(file, logical targets)`, with each
/// file resolved through links.
fn style_entries(store: &Path) -> Vec<(std::path::PathBuf, Vec<String>)> {
    let mut entries = common::read_user_lock(store)
        .active_instruction_packs
        .into_iter()
        .map(|entry| {
            (
                fs::canonicalize(&entry.target).unwrap_or(entry.target),
                entry.logical_targets,
            )
        })
        .collect::<Vec<_>>();
    entries.sort();
    entries
}

#[test]
fn target_unlink_keeps_an_explicit_binding_that_shares_the_target_file() {
    // The Claude file became a link to a project file with its own binding
    // of the pack after both were enabled. Unlinking Claude retires only
    // its delivery, like a global disable.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude = home.join(".claude/CLAUDE.md");
    fs::remove_file(&claude).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(style_entries(&store).len(), 3);

    dalo_in(&home, &store)
        .args(["target", "unlink", "claude"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "the block stays because the explicit file binding",
        ));
    let project_file = fs::canonicalize(&project).unwrap();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Original rule.")
    );
    assert_eq!(
        style_entries(&store),
        vec![
            (
                fs::canonicalize(home.join(".codex/AGENTS.md")).unwrap(),
                vec!["codex".to_owned()]
            ),
            (project_file, Vec::new()),
        ]
    );

    // The project binding stays live: sync refreshes it.
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );
}

#[test]
fn enabling_through_an_existing_link_keeps_the_explicit_binding_separate() {
    // The Claude file links to the project file before either binding
    // exists. In either enable order the project binding keeps its own
    // entry, so neither a global disable nor unlinking Claude removes it.
    for (project_first, unlink) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("project_first={project_first} unlink={unlink}");
        let (temp, home, store) = instruction_store();
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(&project, "# Project rules\n").unwrap();
        let claude = home.join(".claude/CLAUDE.md");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&project, &claude).unwrap();
        let enable_project = || {
            dalo_in(&home, &store)
                .args(["instructions", "enable", "style", project.to_str().unwrap()])
                .assert()
                .success();
        };
        if project_first {
            enable_project();
        }
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        if !project_first {
            enable_project();
        }
        let project_file = fs::canonicalize(&project).unwrap();
        let codex_file = fs::canonicalize(home.join(".codex/AGENTS.md")).unwrap();
        assert_eq!(
            style_entries(&store),
            vec![
                (codex_file.clone(), vec!["codex".to_owned()]),
                (project_file.clone(), Vec::new()),
                (project_file.clone(), vec!["claude".to_owned()]),
            ],
            "{case}"
        );
        // A sync keeps both entries and the block current.
        dalo_in(&home, &store).arg("sync").assert().success();
        assert_eq!(style_entries(&store).len(), 3, "{case}");
        dalo_in(&home, &store).arg("doctor").assert().success();

        let args: &[&str] = if unlink {
            &["target", "unlink", "claude"]
        } else {
            &["instructions", "disable", "style"]
        };
        dalo_in(&home, &store)
            .args(args)
            .assert()
            .success()
            .stdout(predicates::str::contains(
                "the block stays because the explicit file binding",
            ));
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Original rule."),
            "{case}"
        );
        let mut expected = vec![(project_file, Vec::new())];
        if unlink {
            expected.insert(0, (codex_file, vec!["codex".to_owned()]));
        }
        assert_eq!(style_entries(&store), expected, "{case}");

        fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
        dalo_in(&home, &store).arg("sync").assert().success();
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Updated rule."),
            "{case}"
        );
        fs::write(
            store.join("local/instructions/style.md"),
            "Original rule.\n",
        )
        .unwrap();
    }
}

#[test]
fn target_unlink_keeps_a_block_another_target_reaches_through_a_link() {
    // The Codex file links to the Claude file, so one entry delivers to
    // both. Unlinking Claude leaves the block for Codex; the next sync
    // records the entry for Codex alone.
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, "# Claude rules\n").unwrap();
    let codex = home.join(".codex/AGENTS.md");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    let _ = fs::remove_file(&codex);
    std::os::unix::fs::symlink(&claude, &codex).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    let claude_file = fs::canonicalize(&claude).unwrap();
    assert_eq!(
        style_entries(&store),
        vec![(
            claude_file.clone(),
            vec!["claude".to_owned(), "codex".to_owned()]
        )]
    );

    dalo_in(&home, &store)
        .args(["target", "unlink", "claude"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&claude)
            .unwrap()
            .contains("Original rule.")
    );
    dalo_in(&home, &store).arg("sync").assert().success();
    assert_eq!(
        style_entries(&store),
        vec![(claude_file, vec!["codex".to_owned()])]
    );
    dalo_in(&home, &store).arg("doctor").assert().success();
}

#[test]
fn target_unlink_retires_a_shared_entry_whose_other_target_no_longer_links_there() {
    // The Codex file linked to the Claude file when the pack was enabled,
    // so one entry lists both. Codex's file is a file of its own by the
    // time Claude is unlinked: the entry is Claude's alone and goes, and
    // sync delivers to Codex's current file.
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&claude, "# Claude rules\n").unwrap();
    let codex = home.join(".codex/AGENTS.md");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    let _ = fs::remove_file(&codex);
    std::os::unix::fs::symlink(&claude, &codex).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    fs::remove_file(&codex).unwrap();
    fs::write(&codex, "# Codex rules\n").unwrap();

    dalo_in(&home, &store)
        .args(["target", "unlink", "claude"])
        .assert()
        .success()
        .stdout(predicates::str::contains("still uses it").not());
    assert_eq!(fs::read_to_string(&claude).unwrap(), "# Claude rules\n");
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&codex)
            .unwrap()
            .contains("Updated rule.")
    );
    assert_eq!(fs::read_to_string(&claude).unwrap(), "# Claude rules\n");
    assert_eq!(
        style_entries(&store),
        vec![(fs::canonicalize(&codex).unwrap(), vec!["codex".to_owned()])]
    );
}

#[test]
fn naming_a_target_file_that_links_to_a_project_file_keeps_the_target_delivery() {
    // Re-enabling Claude's own file by its path stays Claude's delivery
    // even though the file links to a project file; a global disable then
    // removes the block, with no project binding left behind.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", claude.to_str().unwrap()])
        .assert()
        .success();
    assert!(
        style_entries(&store)
            .iter()
            .all(|(_, logical_targets)| !logical_targets.is_empty()),
        "{:?}",
        style_entries(&store)
    );

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&project).unwrap(), "# Project rules\n");
    assert!(style_entries(&store).is_empty());
}

#[test]
fn relinking_a_target_whose_project_binding_kept_its_block_current_syncs() {
    // While Claude was removed from config.toml, its entry was an orphan
    // and the project binding refreshed the shared block. Linking Claude
    // again makes its entry take over that render, so the next refresh
    // is not mistaken for an edit.
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    remove_config_target(&store, "claude");
    dalo_in(&home, &store).arg("sync").assert().success();
    fs::write(store.join("local/instructions/style.md"), "Rule B.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(fs::read_to_string(&project).unwrap().contains("Rule B."));

    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .assert()
        .success();
    fs::write(store.join("local/instructions/style.md"), "Rule C.\n").unwrap();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(fs::read_to_string(&project).unwrap().contains("Rule C."));
    dalo_in(&home, &store).arg("doctor").assert().success();
}

#[test]
fn a_target_binding_of_an_unlinked_target_survives_a_project_enable() {
    // A `--target` delivery to an unlinked Claude is no orphan of a global
    // pack: enabling the project file its file links to keeps it, so
    // `disable --target claude` still finds it, in either enable order.
    for target_first in [true, false] {
        let (temp, home, store) = instruction_store();
        dalo_in(&home, &store)
            .args(["target", "unlink", "claude"])
            .assert()
            .success();
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(&project, "# Project rules\n").unwrap();
        let claude = home.join(".claude/CLAUDE.md");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&claude);
        std::os::unix::fs::symlink(&project, &claude).unwrap();
        let enable_target = || {
            dalo_in(&home, &store)
                .args(["instructions", "enable", "style", "--target", "claude"])
                .assert()
                .success();
        };
        if target_first {
            enable_target();
        }
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", project.to_str().unwrap()])
            .assert()
            .success();
        if !target_first {
            enable_target();
        }
        let project_file = fs::canonicalize(&project).unwrap();
        assert_eq!(
            style_entries(&store),
            vec![
                (project_file.clone(), Vec::new()),
                (project_file.clone(), vec!["claude".to_owned()]),
            ],
            "target_first={target_first}"
        );

        dalo_in(&home, &store)
            .args(["instructions", "disable", "style", "--target", "claude"])
            .assert()
            .success()
            .stdout(predicates::str::contains("disabled"));
        assert_eq!(
            style_entries(&store),
            vec![(project_file, Vec::new())],
            "target_first={target_first}"
        );
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Original rule."),
            "target_first={target_first}"
        );
    }
}

/// A store whose Claude file links to `project/AGENTS.md`, returned with
/// that project file.
fn store_with_claude_linked_to_project() -> (
    TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let (temp, home, store) = instruction_store();
    let project = temp.path().join("project/AGENTS.md");
    fs::create_dir_all(project.parent().unwrap()).unwrap();
    fs::write(&project, "# Project rules\n").unwrap();
    let claude = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    let _ = fs::remove_file(&claude);
    std::os::unix::fs::symlink(&project, &claude).unwrap();
    (temp, home, store, project)
}

#[test]
fn re_enabling_a_linked_target_file_keeps_the_project_binding() {
    // Both bindings exist when Claude's own file is enabled again by its
    // path. Either enable order keeps both, and a global disable then
    // leaves the block for the project binding.
    for project_first in [true, false] {
        let case = format!("project_first={project_first}");
        let (_temp, home, store, project) = store_with_claude_linked_to_project();
        let enable_project = || {
            dalo_in(&home, &store)
                .args(["instructions", "enable", "style", project.to_str().unwrap()])
                .assert()
                .success();
        };
        if project_first {
            enable_project();
        }
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style"])
            .assert()
            .success();
        if !project_first {
            enable_project();
        }
        let claude = home.join(".claude/CLAUDE.md");
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", claude.to_str().unwrap()])
            .assert()
            .success();
        let project_file = fs::canonicalize(&project).unwrap();
        let entries = style_entries(&store);
        assert!(
            entries.contains(&(project_file.clone(), Vec::new())),
            "{case}: {entries:?}"
        );
        assert!(
            entries.contains(&(project_file.clone(), vec!["claude".to_owned()])),
            "{case}: {entries:?}"
        );

        dalo_in(&home, &store)
            .args(["instructions", "disable", "style"])
            .assert()
            .success();
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Original rule."),
            "{case}"
        );
        assert_eq!(
            style_entries(&store),
            vec![(project_file, Vec::new())],
            "{case}"
        );
    }
}

#[test]
fn enabling_a_linked_target_file_by_name_stays_that_targets_delivery() {
    // With no delivery yet, naming Claude's file records Claude's file, not
    // a binding of the project file it links to: a global enable and
    // disable later remove the block.
    let (_temp, home, store, project) = store_with_claude_linked_to_project();
    let claude = home.join(".claude/CLAUDE.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", claude.to_str().unwrap()])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&project).unwrap(), "# Project rules\n");
    assert!(
        style_entries(&store).is_empty(),
        "{:?}",
        style_entries(&store)
    );
}

#[test]
fn an_orphan_never_hides_a_pending_refresh_of_the_project_binding_it_shares() {
    // Claude left config.toml, so its entry is an orphan, while the
    // project binding of the same file is live. A changed pack is pending
    // for the project binding, and `status --check` says so. The orphan
    // shares the project binding's path, so its recovery offers no command
    // that would also act on that binding.
    let (_temp, home, store, project) = store_with_claude_linked_to_project();
    dalo_in(&home, &store)
        .args(["target", "unlink", "codex"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style"])
        .assert()
        .success();
    remove_config_target(&store, "claude");
    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "another binding of this pack is recorded for",
        ))
        .stdout(predicates::str::contains("stop tracking this entry only").not())
        .stdout(predicates::str::contains("of its own").not());
    fs::write(store.join("local/instructions/style.md"), "Updated rule.\n").unwrap();

    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .failure();
    dalo_in(&home, &store).arg("sync").assert().success();
    assert!(
        fs::read_to_string(&project)
            .unwrap()
            .contains("Updated rule.")
    );

    // Naming the project file again still leaves only its binding.
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", project.to_str().unwrap()])
        .assert()
        .success();
    assert_eq!(
        style_entries(&store),
        vec![(fs::canonicalize(&project).unwrap(), Vec::new())]
    );
    dalo_in(&home, &store)
        .arg("next")
        .assert()
        .success()
        .stdout(predicates::str::contains("orphaned").not());
}

#[test]
fn a_target_file_enabled_through_a_link_survives_replacing_the_link() {
    // Claude's file was enabled by its path while it linked to a project
    // file. Replacing the link with a file of its own afterwards leaves
    // sync and status as healthy as before.
    let (_temp, home, store, project) = store_with_claude_linked_to_project();
    let claude = home.join(".claude/CLAUDE.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", claude.to_str().unwrap()])
        .assert()
        .success();
    assert_eq!(
        style_entries(&store),
        vec![(
            fs::canonicalize(&project).unwrap(),
            vec!["claude".to_owned()]
        )]
    );
    fs::remove_file(&claude).unwrap();
    fs::write(&claude, "# Claude rules\n").unwrap();

    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn a_target_file_named_through_a_linked_folder_records_the_real_file() {
    // `alias/../CLAUDE.md` names Claude's file through a linked folder.
    // The entry records the file it reaches, so the next sync is clean.
    let (temp, home, store) = instruction_store();
    let nested = home.join(".claude/nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(home.join(".claude/CLAUDE.md"), "# Claude rules\n").unwrap();
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&nested, &alias).unwrap();
    let named = alias.join("../CLAUDE.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", named.to_str().unwrap()])
        .assert()
        .success();
    assert!(
        fs::read_to_string(home.join(".claude/CLAUDE.md"))
            .unwrap()
            .contains("Original rule.")
    );
    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn global_disable_retires_a_deleted_case_only_alias_of_a_native_file() {
    // On a case-insensitive file system, a binding recorded as
    // `~/.claude/claude.md` is Claude's delivery even after the file is
    // gone: the global disable retires it, and sync and `status --check`
    // stay clean afterwards.
    let (_temp, home, store) = instruction_store();
    let claude = home.join(".claude/CLAUDE.md");
    let alias = home.join(".claude/claude.md");
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", alias.to_str().unwrap()])
        .assert()
        .success();
    if !claude.exists() {
        // A case-sensitive file system: the alias is another file.
        return;
    }
    fs::remove_file(&alias).unwrap();

    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
    let entries = common::read_user_lock(&store).active_instruction_packs;
    assert!(entries.is_empty(), "{entries:?}");
    dalo_in(&home, &store).arg("sync").assert().success();
    dalo_in(&home, &store)
        .args(["status", "--check"])
        .assert()
        .success();
}

#[test]
fn disables_retire_deleted_case_only_aliases_of_named_and_listed_targets() {
    // The same holds for a named target's file and for `disable --target`:
    // the entry of a deleted case-only alias goes, and sync and
    // `status --check` stay clean afterwards.
    for named in [true, false] {
        let case = format!("named={named}");
        let (temp, home, store) = instruction_store();
        let alias = if named {
            let work_skills = temp.path().join("work/skills");
            fs::create_dir_all(&work_skills).unwrap();
            dalo_in(&home, &store)
                .args(["target", "link", "claude"])
                .arg(&work_skills)
                .args(["--name", "work-claude"])
                .assert()
                .success();
            temp.path().join("work/claude.md")
        } else {
            let folder = home.join(".claude");
            fs::create_dir_all(&folder).unwrap();
            folder.join("claude.md")
        };
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", alias.to_str().unwrap()])
            .assert()
            .success();
        if !alias.with_file_name("CLAUDE.md").exists() {
            // A case-sensitive file system: the alias is another file.
            return;
        }
        fs::remove_file(&alias).unwrap();

        let args: &[&str] = if named {
            &["instructions", "disable", "style"]
        } else {
            &["instructions", "disable", "style", "--target", "claude"]
        };
        dalo_in(&home, &store).args(args).assert().success();
        let entries = common::read_user_lock(&store).active_instruction_packs;
        assert!(entries.is_empty(), "{case}: {entries:?}");
        dalo_in(&home, &store).arg("sync").assert().success();
        dalo_in(&home, &store)
            .args(["status", "--check"])
            .assert()
            .success();
    }
}

#[test]
fn global_disable_leaves_a_dangling_link_alias_as_on_main() {
    // With only Codex linked, a case-only alias of Claude's file replaced
    // by a dangling link is not a deleted file: the global disable keeps
    // handling it as before and succeeds.
    let (temp, home, store) = instruction_store();
    dalo_in(&home, &store)
        .args(["target", "unlink", "claude"])
        .assert()
        .success();
    let folder = home.join(".claude");
    fs::create_dir_all(&folder).unwrap();
    let alias = folder.join("claude.md");
    dalo_in(&home, &store)
        .args(["instructions", "enable", "style", alias.to_str().unwrap()])
        .assert()
        .success();
    fs::remove_file(&alias).unwrap();
    std::os::unix::fs::symlink(temp.path().join("gone.md"), &alias).unwrap();

    dalo_in(&home, &store)
        .args(["--dry-run", "instructions", "disable", "style"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["instructions", "disable", "style"])
        .assert()
        .success();
}

#[test]
fn disables_report_a_deleted_case_only_alias_once_as_disabled() {
    // The report agrees with the cleanup: Claude's missing file and its
    // deleted alias are one file, reported once, as disabled.
    for listed in [false, true] {
        let case = format!("listed={listed}");
        let (_temp, home, store) = instruction_store();
        let folder = home.join(".claude");
        fs::create_dir_all(&folder).unwrap();
        let alias = folder.join("claude.md");
        dalo_in(&home, &store)
            .args(["instructions", "enable", "style", alias.to_str().unwrap()])
            .assert()
            .success();
        if !folder.join("CLAUDE.md").exists() {
            // A case-sensitive file system: the alias is another file.
            return;
        }
        fs::remove_file(&alias).unwrap();

        let mut args = vec!["--json", "instructions", "disable", "style"];
        if listed {
            args.extend(["--target", "claude"]);
        }
        let output = dalo_in(&home, &store)
            .args(&args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let report: Value = serde_json::from_slice(&output).unwrap();
        let claude_operations = report["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|operation| {
                operation["target"]
                    .as_str()
                    .is_some_and(|target| target.to_lowercase().ends_with(".claude/claude.md"))
            })
            .collect::<Vec<_>>();
        assert_eq!(claude_operations.len(), 1, "{case}: {report}");
        assert_eq!(
            claude_operations[0]["action"], "disabled",
            "{case}: {report}"
        );
        assert!(
            common::read_user_lock(&store)
                .active_instruction_packs
                .is_empty(),
            "{case}"
        );
    }
}
