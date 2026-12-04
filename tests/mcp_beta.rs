//! The opt-in binary boundary leaves the public exhaustive CLI API unchanged.
use assert_cmd::cargo::cargo_bin_cmd;
use std::fs;

fn command(home: &std::path::Path) -> assert_cmd::Command {
    let mut cmd = cargo_bin_cmd!("dalo");
    cmd.env_clear().env("HOME", home).current_dir(home);
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        cmd.env("LLVM_PROFILE_FILE", profile);
    }
    cmd
}

#[test]
fn fresh_default_store_is_v2_and_opt_in() {
    let home = tempfile::tempdir().unwrap();
    command(home.path()).arg("init").assert().success();
    assert!(!home.path().join(".dalo/mcp").exists());
    command(home.path())
        .args(["mcp", "init"])
        .assert()
        .success();
    for file in ["config.toml", "state.toml"] {
        let text = fs::read_to_string(home.path().join(".dalo/mcp").join(file)).unwrap();
        assert!(text.starts_with("schema_version = 2\n"), "{text}");
    }
    command(home.path())
        .args(["mcp", "target", "list", "--json"])
        .assert()
        .success();
}

#[test]
fn unsupported_and_mixed_pairs_are_untouched() {
    for (config, state) in [(1, 1), (1, 2), (2, 1), (99, 2), (2, 99)] {
        let home = tempfile::tempdir().unwrap();
        let store = home.path().join(".dalo/mcp");
        fs::create_dir_all(&store).unwrap();
        let config = format!("schema_version = {config}\n");
        let state = format!("schema_version = {state}\n");
        fs::write(store.join("config.toml"), &config).unwrap();
        fs::write(store.join("state.toml"), &state).unwrap();
        for args in [
            vec!["mcp", "init"],
            vec!["mcp", "select", "server"],
            vec![
                "mcp",
                "target",
                "add",
                "sandbox",
                "--harness",
                "codex",
                "--config-dir",
                "/sandbox",
            ],
        ] {
            command(home.path()).args(args).assert().code(3);
        }
        assert_eq!(
            fs::read_to_string(store.join("config.toml")).unwrap(),
            config
        );
        assert_eq!(fs::read_to_string(store.join("state.toml")).unwrap(), state);
        assert_eq!(fs::read_dir(store).unwrap().count(), 2);
    }
}

#[test]
fn dry_run_and_help_do_not_create_stores() {
    let home = tempfile::tempdir().unwrap();
    command(home.path())
        .args(["mcp", "init", "--dry-run", "--json"])
        .assert()
        .success();
    let output = command(home.path())
        .args(["mcp", "sync", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("beta"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn explicit_parent_store_works_on_both_sides_of_namespace() {
    for before in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let store = home.path().join("custom");
        let mut cmd = command(home.path());
        if before {
            cmd.arg("--store").arg(&store).arg("mcp");
        } else {
            cmd.arg("mcp").arg("--store").arg(&store);
        }
        cmd.arg("init").assert().success();
        assert!(store.join("mcp/config.toml").exists());
        assert!(!store.join("config.toml").exists());
    }
}

#[test]
fn unsupported_orphan_state_is_untouched() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join(".dalo/mcp");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("state.toml"), "schema_version = 1\n").unwrap();
    command(home.path()).args(["mcp", "init"]).assert().code(3);
    assert_eq!(fs::read_dir(store).unwrap().count(), 1);
}

fn assistant(home: &std::path::Path, command: &str) -> (bool, serde_json::Value) {
    let output = self::command(home)
        .args(["mcp", "assistant", command, "--json"])
        .output()
        .unwrap();
    (
        output.status.success(),
        serde_json::from_slice(&output.stdout).unwrap(),
    )
}

#[test]
fn bundled_skill_lives_in_the_local_source_and_preserves_edited_content() {
    let home = tempfile::tempdir().unwrap();
    let (ok, report) = assistant(home.path(), "install");
    assert!(!ok);
    assert_eq!(report["error"]["code"], "assistant-blocked");
    command(home.path()).arg("init").assert().success();
    let (ok, report) = assistant(home.path(), "status");
    assert!(ok);
    assert_eq!(report["data"]["state"], "missing");
    let (ok, report) = assistant(home.path(), "install");
    assert!(ok);
    assert_eq!(report["data"]["action"], "install");
    assert_eq!(report["data"]["next_command"], "dalo --dry-run sync");
    let (_, report) = assistant(home.path(), "status");
    assert_eq!(report["data"]["state"], "current");
    assert_eq!(
        report["data"]["installed_version"],
        env!("CARGO_PKG_VERSION")
    );
    let skill = home.path().join(".dalo/local/skills/dalo-mcp/SKILL.md");
    assert!(skill.is_file());
    let target = home.path().join("agent-skills");
    command(home.path())
        .args(["target", "link", "generic"])
        .arg(&target)
        .assert()
        .success();
    command(home.path()).arg("sync").assert().success();
    assert!(target.join("dalo-mcp/SKILL.md").is_file());
    fs::write(&skill, "user-authored content\n").unwrap();
    let (ok, report) = assistant(home.path(), "uninstall");
    assert!(!ok);
    assert_eq!(report["error"]["code"], "assistant-blocked");
    let hint = report["error"]["hint"].as_str().unwrap();
    assert!(hint.contains("the bundled dalo-mcp skill at"), "{hint}");
    assert_eq!(
        fs::read_to_string(&skill).unwrap(),
        "user-authored content\n"
    );
    fs::remove_dir_all(skill.parent().unwrap()).unwrap();
    assistant(home.path(), "install");
    let (ok, report) = assistant(home.path(), "uninstall");
    assert!(ok);
    assert_eq!(report["data"]["action"], "remove");
    assert!(!skill.exists());
    command(home.path()).arg("sync").assert().success();
    assert!(!target.join("dalo-mcp").exists());
}

#[test]
fn an_interrupted_skill_removal_is_reported_then_finished_by_install() {
    let home = tempfile::tempdir().unwrap();
    command(home.path()).arg("init").assert().success();
    assert!(assistant(home.path(), "install").0);
    let store = home.path().join(".dalo");
    let removal = store.join(".assistant-removing-dalo-mcp");
    // What a removal killed while deleting the moved skill leaves behind.
    fs::rename(store.join("local/skills/dalo-mcp"), &removal).unwrap();
    fs::remove_file(removal.join("SKILL.md")).unwrap();
    let (ok, report) = assistant(home.path(), "status");
    assert!(ok, "{report:#}");
    assert_eq!(report["data"]["state"], "missing");
    assert_eq!(
        report["data"]["pending_removal"],
        removal.display().to_string()
    );
    let output = command(home.path())
        .args(["mcp", "assistant", "install", "--dry-run"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("an interrupted removal left"), "{text}");
    assert!(removal.join(".dalo-bundle.toml").is_file());
    let (ok, report) = assistant(home.path(), "install");
    assert!(ok, "{report:#}");
    assert_eq!(report["data"]["action"], "install");
    assert_eq!(report["data"]["pending_removal"], serde_json::Value::Null);
    assert!(!removal.exists());
    assert!(store.join("local/skills/dalo-mcp/SKILL.md").is_file());
}

#[test]
fn nested_store_alias_cannot_escape_its_reserved_subtree() {
    for alias_parent in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let parent = home.path().join(".dalo");
        let other = home.path().join("other");
        fs::create_dir_all(&parent).unwrap();
        fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(
            if alias_parent { &parent } else { &other },
            parent.join("mcp"),
        )
        .unwrap();
        command(home.path())
            .args(["mcp", "init", "--json"])
            .assert()
            .code(3);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }
}

#[test]
fn mcp_inside_a_project_uses_the_global_store() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("project");
    let nested = project.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(project.join("dalo-project.toml"), "schema_version = 1\n").unwrap();
    command(home.path())
        .current_dir(&nested)
        .args(["mcp", "init"])
        .assert()
        .success();
    assert!(home.path().join(".dalo/mcp/config.toml").is_file());
    assert!(!project.join(".dalo").exists());
}

#[test]
fn explicit_project_is_rejected_for_mcp() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("dalo-project.toml"), "schema_version = 1\n").unwrap();
    for before in [true, false] {
        let mut cmd = command(home.path());
        if before {
            cmd.arg("--project").arg(&project).args(["mcp", "init"]);
        } else {
            cmd.args(["mcp", "init", "--project"]).arg(&project);
        }
        let output = cmd.output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("user-level client configuration"),
            "{stderr}"
        );
    }
    assert!(!project.join(".dalo").exists());
    assert!(!home.path().join(".dalo").exists());
}

#[test]
fn all_from_conflicts_with_a_server_name() {
    let home = tempfile::tempdir().unwrap();
    let output = command(home.path())
        .args(["mcp", "select", "server", "--all-from", "personal"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cannot be used with"), "{stderr}");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn doctor_names_the_current_schema_of_a_valid_store() {
    let home = tempfile::tempdir().unwrap();
    command(home.path())
        .args(["mcp", "init"])
        .assert()
        .success();
    let output = command(home.path())
        .args(["mcp", "doctor", "--json"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let store = report["data"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["check"] == "store")
        .unwrap_or_else(|| panic!("{report:#}"))
        .clone();
    assert_eq!(store["severity"], "ok", "{store:#}");
    assert!(
        store["message"]
            .as_str()
            .unwrap()
            .ends_with("config.toml is valid (schema version 2)"),
        "{store:#}"
    );
}

#[test]
fn doctor_reports_a_corrupt_config_or_state_with_its_file() {
    for (file, check) in [("config.toml", "store"), ("state.toml", "state")] {
        let home = tempfile::tempdir().unwrap();
        command(home.path())
            .args(["mcp", "init"])
            .assert()
            .success();
        let path = home.path().join(".dalo/mcp").join(file);
        fs::write(&path, "schema_version = 2\nbroken = [\n").unwrap();
        let output = command(home.path())
            .args(["mcp", "doctor", "--json"])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let report: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|_| panic!("{file}: {stdout} {:?}", output.stderr));
        let found = report["data"]["checks"]
            .as_array()
            .unwrap_or_else(|| panic!("{file}: no doctor report: {report:#}"))
            .iter()
            .find(|entry| entry["check"] == check && entry["severity"] == "error")
            .unwrap_or_else(|| panic!("{file}: {report:#}"))
            .clone();
        assert!(
            found["message"].as_str().unwrap().contains(file),
            "{file}: {found:#}"
        );
        // The file is reported once, under its own check; the other store
        // check does not repeat it.
        let checks = report["data"]["checks"].as_array().unwrap();
        let naming = checks
            .iter()
            .filter(|entry| {
                entry["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(&path.display().to_string()))
            })
            .count();
        assert_eq!(naming, 1, "{file}: {report:#}");
        assert_eq!(
            checks
                .iter()
                .filter(|entry| entry["severity"] == "error")
                .count(),
            1,
            "{file}: {report:#}"
        );
        // Mutating commands still stop at the schema gate.
        command(home.path())
            .args(["mcp", "select", "server"])
            .assert()
            .failure();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "schema_version = 2\nbroken = [\n"
        );
    }
}
