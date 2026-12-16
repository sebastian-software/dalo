use std::fs;
use std::path::Path;

use serde_json::Value;

mod common;
use common::{create_git_skill_repo_with_skill, dalo_command, read_user_lock};

fn dalo_in(home: &Path, store: &Path) -> common::DaloCommand {
    let mut cmd = dalo_command();
    cmd.env("HOME", home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("DALO_OFFLINE", "1")
        .env("DALO_UPDATE_CHECK", "never")
        .env("DALO_ASSISTANT_CHECK", "never")
        .arg("--store")
        .arg(store);
    cmd
}

/// Locks down the exact Dalo 2.0 store recovery / rebuild contract:
/// - `config.toml` + `approvals.toml` + `local/` (+ `source-lock.toml` and
///   existing `sources/` checkouts) allow `dalo sync` to deterministically
///   rebuild `state.toml` targets (including named targets), `lock.toml` active
///   skills, target symlinks, and global managed instruction blocks.
/// - Deleting `state.toml` drops `resolve keep` protection (unmanaged content
///   is still never overwritten, so `sync --check` reports a safe conflict).
/// - Deleting `lock.toml` drops explicit file-scoped instruction bindings
///   (such as `./AGENTS.md`), leaving the project file untouched on disk and
///   never promoting it into `config.instructions.global`.
/// - `source-lock.toml` and `sources/` checkouts are required to preserve
///   pinned catalog integrity and remote source availability offline.
#[test]
fn v2_store_recovery_distinguishes_rebuilt_state_from_required_intent_files() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let store = home.join(".dalo");
    let work_claude_root = home.join("work-claude");
    let work_claude_skills = work_claude_root.join("skills");
    let project_repo = temp.path().join("project-repo");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&work_claude_skills).unwrap();
    fs::create_dir_all(&project_repo).unwrap();

    // Create offline team and catalog Git repositories.
    let team_repo = temp.path().join("team-repo");
    create_git_skill_repo_with_skill(&team_repo, "team-review", "# Team Review\n");
    let catalog_repo = temp.path().join("catalog-repo");
    create_git_skill_repo_with_skill(&catalog_repo, "cat-lint", "# Catalog Lint\n");

    // 1. Initialize store and link both a built-in target (`codex`) and a named target (`work-claude`).
    dalo_in(&home, &store).arg("init").assert().success();
    dalo_in(&home, &store)
        .args(["target", "link", "codex"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["target", "link", "claude"])
        .arg(&work_claude_skills)
        .args(["--name", "work-claude"])
        .assert()
        .success();

    // 2. Populate local skill, global instruction pack, and file-scoped instruction pack.
    fs::create_dir_all(store.join("local/skills/local-helper")).unwrap();
    fs::write(
        store.join("local/skills/local-helper/SKILL.md"),
        "---\nname: local-helper\ndescription: Local helper skill.\n---\n# Local Helper\n",
    )
    .unwrap();
    fs::create_dir_all(store.join("local/instructions")).unwrap();
    fs::write(
        store.join("local/instructions/global-rules.md"),
        "Always check edge cases.\n",
    )
    .unwrap();
    fs::write(
        store.join("local/instructions/repo-only.md"),
        "Project-only convention.\n",
    )
    .unwrap();

    // 3. Add team source and pinned catalog source (with selection + explicit skill approval).
    dalo_in(&home, &store)
        .args(["source", "add", "team"])
        .arg(&team_repo)
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["source", "add-catalog", "catalog"])
        .arg(&catalog_repo)
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["source", "select", "catalog", "cat-lint"])
        .assert()
        .success();
    dalo_in(&home, &store)
        .args(["approve", "skill", "catalog:cat-lint"])
        .assert()
        .success();

    // 4. Seed an unmanaged skill in `codex` colliding with `team:team-review` and protect it with `resolve keep`.
    let codex_skills = home.join(".agents/skills");
    let unmanaged_dir = codex_skills.join("team-review");
    fs::create_dir_all(&unmanaged_dir).unwrap();
    fs::write(
        unmanaged_dir.join("SKILL.md"),
        "# My unmanaged team-review\n",
    )
    .unwrap();
    dalo_in(&home, &store)
        .args(["resolve", "keep", "team-review"])
        .assert()
        .success();

    // 5. Enable one global instruction pack and one explicit file-scoped binding (`./AGENTS.md`).
    dalo_in(&home, &store)
        .args(["instructions", "enable", "global-rules"])
        .assert()
        .success();
    let project_agents = project_repo.join("AGENTS.md");
    fs::write(&project_agents, "# Project notes\n").unwrap();
    dalo_in(&home, &store)
        .args(["instructions", "enable", "repo-only"])
        .arg(&project_agents)
        .assert()
        .success();

    // 6. Baseline sync succeeds cleanly with zero blockers.
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .success();
    assert!(codex_skills.join("local-helper").is_symlink());
    assert!(codex_skills.join("cat-lint").is_symlink());
    assert!(unmanaged_dir.is_dir() && !unmanaged_dir.is_symlink());
    assert!(work_claude_skills.join("local-helper").is_symlink());
    assert!(work_claude_skills.join("team-review").is_symlink());
    assert!(work_claude_skills.join("cat-lint").is_symlink());

    let codex_agents = home.join(".codex/AGENTS.md");
    let work_claude_md = work_claude_root.join("CLAUDE.md");
    assert!(
        fs::read_to_string(&codex_agents)
            .unwrap()
            .contains("Always check edge cases.")
    );
    assert!(
        fs::read_to_string(&work_claude_md)
            .unwrap()
            .contains("Always check edge cases.")
    );
    let project_agents_with_block = fs::read_to_string(&project_agents).unwrap();
    assert!(project_agents_with_block.contains("Project-only convention."));

    // Save known-good persisted files for later comparisons and phase 2.
    let saved_state = fs::read(store.join("state.toml")).unwrap();
    let saved_lock = fs::read(store.join("lock.toml")).unwrap();
    let saved_source_lock = fs::read(store.join("source-lock.toml")).unwrap();

    // === PHASE 1: Simulate clearing derived cache (`state.toml`, `lock.toml`),
    // target symlinks, and global instruction files while retaining `config.toml`,
    // `approvals.toml`, `local/`, `source-lock.toml`, and `sources/` checkouts. ===
    fs::remove_file(store.join("state.toml")).unwrap();
    fs::remove_file(store.join("lock.toml")).unwrap();
    fs::remove_file(codex_skills.join("local-helper")).unwrap();
    fs::remove_file(codex_skills.join("cat-lint")).unwrap();
    fs::remove_file(work_claude_skills.join("local-helper")).unwrap();
    fs::remove_file(work_claude_skills.join("team-review")).unwrap();
    fs::remove_file(work_claude_skills.join("cat-lint")).unwrap();
    fs::remove_file(&codex_agents).unwrap();
    fs::remove_file(&work_claude_md).unwrap();

    // Plain `dalo sync` rebuilds derived state without overwriting unmanaged slots.
    let rebuilt_output = dalo_in(&home, &store)
        .args(["--json", "sync"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let rebuilt: Value = serde_json::from_slice(&rebuilt_output).unwrap();

    // Rebuilt: named + built-in targets, skill symlinks, and global instruction files.
    assert!(store.join("state.toml").is_file());
    assert!(store.join("lock.toml").is_file());
    assert!(codex_skills.join("local-helper").is_symlink());
    assert!(codex_skills.join("cat-lint").is_symlink());
    assert!(work_claude_skills.join("local-helper").is_symlink());
    assert!(work_claude_skills.join("team-review").is_symlink());
    assert!(work_claude_skills.join("cat-lint").is_symlink());
    assert!(
        fs::read_to_string(&codex_agents)
            .unwrap()
            .contains("Always check edge cases.")
    );
    assert!(
        fs::read_to_string(&work_claude_md)
            .unwrap()
            .contains("Always check edge cases.")
    );

    // Required file check #1: deleting `state.toml` dropped `protected_skills`, so
    // the unmanaged directory is NEVER overwritten and `sync` reports it as blocked.
    assert!(unmanaged_dir.is_dir() && !unmanaged_dir.is_symlink());
    assert_eq!(
        fs::read_to_string(unmanaged_dir.join("SKILL.md")).unwrap(),
        "# My unmanaged team-review\n"
    );
    let blocked_codex_team = rebuilt["operations"].as_array().unwrap().iter().any(|op| {
        op["status"] == "blocked"
            && op["link_path"]
                .as_str()
                .is_some_and(|path| path.ends_with("/.agents/skills/team-review"))
    });
    assert!(
        blocked_codex_team,
        "expected unmanaged slot to be safely blocked after state.toml removal: {rebuilt}"
    );
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .code(1);

    // Required file check #2: deleting `lock.toml` dropped the explicit file-scoped
    // binding (`repo-only`), leaving `<repo>/AGENTS.md` untouched and never
    // promoting `repo-only` into `config.instructions.global`.
    assert_eq!(
        fs::read_to_string(&project_agents).unwrap(),
        project_agents_with_block
    );
    let config_after = dalo::store::read_config(&dalo::store::StorePaths::new(store.clone()))
        .expect("config should read");
    assert_eq!(
        config_after.instructions.global,
        vec!["local:global-rules".to_owned()]
    );
    let rebuilt_lock = read_user_lock(&store);
    assert!(
        !rebuilt_lock
            .active_instruction_packs
            .iter()
            .any(|pack| pack.pack_id == "repo-only"),
        "explicit file binding is stored in lock.toml and is not re-derived by sync"
    );
    assert!(
        rebuilt_lock
            .active_instruction_packs
            .iter()
            .any(|pack| pack.pack_id == "global-rules"),
        "global instruction pack should be rebuilt into lock.toml"
    );

    // === PHASE 2: Restore `state.toml` + `lock.toml`, then verify `source-lock.toml`
    // and `sources/` checkouts are required for pinned catalogs and offline sources. ===
    fs::write(store.join("state.toml"), &saved_state).unwrap();
    fs::write(store.join("lock.toml"), &saved_lock).unwrap();
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .success();

    // Removing `source-lock.toml` degrades/blocks pinned catalog verification instead
    // of silently unpinning the catalog.
    fs::remove_file(store.join("source-lock.toml")).unwrap();
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .failure();
    fs::write(store.join("source-lock.toml"), &saved_source_lock).unwrap();

    // Removing a remote checkout degrades that source explicitly rather than silently
    // deleting its owned records.
    let team_checkout = store.join("sources/team/checkout");
    let team_backup = temp.path().join("team-checkout-backup");
    fs::rename(&team_checkout, &team_backup).unwrap();
    let degraded_out = dalo_in(&home, &store)
        .args(["--json", "sync"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let degraded: Value = serde_json::from_slice(&degraded_out).unwrap();
    assert!(
        degraded["degraded_sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|source| source["id"] == "team"),
        "missing checkout should report team as degraded: {degraded}"
    );
    assert!(
        work_claude_skills.join("team-review").is_symlink(),
        "owned symlink should be preserved while source checkout is degraded"
    );

    // Restoring the checkout brings the full 2.0 store back to clean `--check` health.
    fs::rename(&team_backup, &team_checkout).unwrap();
    dalo_in(&home, &store)
        .args(["sync", "--check"])
        .assert()
        .success();
}
