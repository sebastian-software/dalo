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
fn fresh_default_store_should_be_v2_and_opt_in() {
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
fn unsupported_and_mixed_pairs_should_be_untouched() {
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
            command(home.path()).args(args).assert().code(1);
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
fn dry_should_run_and_help_do_not_create_stores() {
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
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage: dalo mcp sync"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn explicit_parent_store_should_work_on_both_sides_of_namespace() {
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
fn unsupported_orphan_state_should_be_untouched() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join(".dalo/mcp");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("state.toml"), "schema_version = 1\n").unwrap();
    // An unsupported persisted schema is an expected failure, as in the core.
    command(home.path()).args(["mcp", "init"]).assert().code(1);
    assert_eq!(fs::read_dir(store).unwrap().count(), 1);
}

fn assistant(home: &std::path::Path, command: &str) -> (bool, serde_json::Value) {
    let output = self::command(home)
        .args(["mcp", "assistant", command, "--json"])
        .output()
        .unwrap();
    // A failure prints no report, only the error document on stderr.
    let document = if output.stdout.is_empty() {
        &output.stderr
    } else {
        &output.stdout
    };
    (
        output.status.success(),
        serde_json::from_slice(document).unwrap(),
    )
}

#[test]
fn bundled_skill_lives_in_the_local_source_and_should_preserve_edited_content() {
    let home = tempfile::tempdir().unwrap();
    let (ok, report) = assistant(home.path(), "install");
    assert!(!ok);
    assert_eq!(report["error"]["reason"], "assistant_blocked");
    command(home.path()).arg("init").assert().success();
    let (ok, report) = assistant(home.path(), "status");
    assert!(ok);
    assert_eq!(report["state"], "missing");
    let (ok, report) = assistant(home.path(), "install");
    assert!(ok);
    assert_eq!(report["action"], "install");
    assert_eq!(report["next_command"], "dalo --dry-run sync");
    let (_, report) = assistant(home.path(), "status");
    assert_eq!(report["state"], "current");
    assert_eq!(report["installed_version"], env!("CARGO_PKG_VERSION"));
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
    assert_eq!(report["error"]["reason"], "assistant_blocked");
    let hint = report["error"]["message"].as_str().unwrap();
    assert!(hint.contains("the bundled dalo-mcp skill at"), "{hint}");
    assert_eq!(
        fs::read_to_string(&skill).unwrap(),
        "user-authored content\n"
    );
    fs::remove_dir_all(skill.parent().unwrap()).unwrap();
    assistant(home.path(), "install");
    let (ok, report) = assistant(home.path(), "uninstall");
    assert!(ok);
    assert_eq!(report["action"], "remove");
    assert!(!skill.exists());
    command(home.path()).arg("sync").assert().success();
    assert!(!target.join("dalo-mcp").exists());
}

#[test]
fn an_interrupted_skill_removal_should_be_reported_then_finished_by_install() {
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
    assert_eq!(report["state"], "missing");
    let canonical_removal = removal.canonicalize().unwrap();
    assert_eq!(
        report["pending_removal"],
        canonical_removal.display().to_string()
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
    assert_eq!(report["action"], "install");
    assert_eq!(report["pending_removal"], serde_json::Value::Null);
    assert!(!removal.exists());
    assert!(store.join("local/skills/dalo-mcp/SKILL.md").is_file());
}

#[test]
fn nested_store_alias_should_not_escape_its_reserved_subtree() {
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
            .code(1);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    }
}

#[test]
fn mcp_inside_a_project_should_use_the_global_store() {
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
fn explicit_project_should_be_rejected_for_mcp() {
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
fn all_from_should_conflict_with_a_server_name() {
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
fn doctor_should_name_the_current_schema_of_a_valid_store() {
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
    let store = report["checks"]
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
fn doctor_should_report_a_corrupt_config_or_state_with_its_file() {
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
        let found = report["checks"]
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
        let checks = report["checks"].as_array().unwrap();
        let canonical_path = path.canonicalize().unwrap().display().to_string();
        let naming = checks
            .iter()
            .filter(|entry| {
                entry["message"]
                    .as_str()
                    .is_some_and(|message| message.contains(&canonical_path))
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

/// Parses stderr as the one core error document of a `--json` run.
fn error_document(output: &std::process::Output) -> serde_json::Value {
    assert!(output.stdout.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stderr).unwrap_or_else(|_| panic!("{output:?}"))
}

#[test]
fn mcp_target_refusal_should_name_the_problem_without_a_code_suffix() {
    let home = tempfile::tempdir().unwrap();
    command(home.path())
        .args(["mcp", "init"])
        .assert()
        .success();
    let output = command(home.path())
        .args(["mcp", "target", "show", "nope", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let document = error_document(&output);
    assert_eq!(document["error"]["code"], "expected_failure");
    assert_eq!(document["error"]["reason"], "target_unknown");
    let message = document["error"]["message"].as_str().unwrap();
    assert!(!message.contains("refused"), "{message}");
    assert!(!message.contains('['), "{message}");

    let output = command(home.path())
        .args(["mcp", "target", "show", "nope"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr, format!("error: {message}\n"));
}

#[test]
fn mcp_errors_inside_a_project_should_name_the_mcp_store() {
    let home = tempfile::tempdir().unwrap();
    let project = home.path().join("project");
    let nested = project.join("nested");
    fs::create_dir_all(&nested).unwrap();
    fs::write(project.join("dalo-project.toml"), "schema_version = 1\n").unwrap();
    let output = command(home.path())
        .current_dir(&nested)
        .args(["mcp", "sync", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let document = error_document(&output);
    assert_eq!(document["error"]["reason"], "store_not_initialized");
    let message = document["error"]["message"].as_str().unwrap();
    let store = home.path().join(".dalo");
    assert!(
        message.contains(&format!("`dalo --store '{}' mcp init`", store.display())),
        "{message}"
    );
    assert!(!project.join(".dalo").exists());
}

#[test]
fn mcp_errors_should_name_a_custom_store() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join("custom");
    let output = command(home.path())
        .arg("--store")
        .arg(&store)
        .args(["mcp", "sync", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let document = error_document(&output);
    assert_eq!(document["error"]["reason"], "store_not_initialized");
    let message = document["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("`dalo --store '{}' mcp init`", store.display())),
        "{message}"
    );
    command(home.path())
        .arg("--store")
        .arg(&store)
        .args(["mcp", "sync"])
        .assert()
        .code(1)
        .stderr(predicates::str::contains(format!(
            "`dalo --store '{}' mcp init`",
            store.display()
        )));
}

#[test]
fn mcp_relative_store_should_report_an_unavailable_current_directory() {
    let home = tempfile::tempdir().unwrap();
    let gone = home.path().join("gone");
    fs::create_dir(&gone).unwrap();
    // LLVM writes the profile after the child has lost its working directory.
    let profile = std::env::var_os("LLVM_PROFILE_FILE").map_or_else(
        || home.path().join("dalo-%p.profraw"),
        |path| std::path::absolute(path).unwrap(),
    );
    let output = std::process::Command::new("/bin/sh")
        .env_clear()
        .env("HOME", home.path())
        .env("LLVM_PROFILE_FILE", profile)
        .args([
            "-ec",
            "cd \"$1\"; rmdir \"$1\"; exec \"$2\" --store relative mcp status --json",
            "dalo-test",
        ])
        .arg(&gone)
        .arg(assert_cmd::cargo::cargo_bin!("dalo"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(4), "{output:?}");
    assert_eq!(
        error_document(&output)["error"]["reason"],
        "cwd_unavailable"
    );
}

#[test]
fn mcp_color_should_follow_the_color_flag() {
    let home = tempfile::tempdir().unwrap();
    let uninitialized = command(home.path())
        .args(["--color", "always", "mcp", "sync"])
        .output()
        .unwrap();
    assert_eq!(uninitialized.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&uninitialized.stderr);
    assert!(stderr.starts_with("\x1b[31;1merror\x1b[0m: "), "{stderr:?}");

    command(home.path())
        .args(["mcp", "init"])
        .assert()
        .success();
    let colored = command(home.path())
        .args(["--color", "always", "mcp", "next"])
        .output()
        .unwrap();
    assert_eq!(colored.status.code(), Some(0), "{colored:?}");
    let stdout = String::from_utf8_lossy(&colored.stdout);
    assert!(stdout.starts_with("\x1b[1mnext\x1b[0m: "), "{stdout:?}");

    let codex = home.path().join(".codex");
    fs::create_dir(&codex).unwrap();
    fs::write(codex.join("config.toml"), "invalid = [").unwrap();
    command(home.path())
        .args(["mcp", "status", "--color", "always"])
        .assert()
        .success()
        .stdout(predicates::str::contains("\x1b[31;1merror\x1b[0m ["));

    for args in [
        &["--color", "never", "mcp", "next"][..],
        &["mcp", "status", "--color", "never"][..],
        &["--color", "never", "mcp", "target", "show", "nope"][..],
    ] {
        let plain = command(home.path()).args(args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&plain.stdout),
            String::from_utf8_lossy(&plain.stderr)
        );
        assert!(!text.contains('\x1b'), "{args:?}: {text:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn stdout_write_failures_should_exit_1_without_a_panic() {
    let home = tempfile::tempdir().unwrap();
    command(home.path()).arg("init").assert().success();
    command(home.path())
        .args(["mcp", "init"])
        .assert()
        .success();
    for args in [
        &["mcp", "target", "list", "--json"][..],
        &["mcp", "target", "list"][..],
        &["--json", "status"][..],
    ] {
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let output = std::process::Command::new(assert_cmd::cargo::cargo_bin!("dalo"))
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .args(args)
            .stdout(full)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
        assert!(
            stderr.contains("could not write the command output"),
            "{args:?}: {stderr}"
        );
        if args.contains(&"--json") {
            let error = error_document(&output);
            assert_eq!(error["error"]["code"], "expected_failure");
            if args.contains(&"mcp") {
                assert_eq!(error["error"]["reason"], "output_write_failed");
            } else {
                assert!(error["error"].get("reason").is_none());
            }
        }
    }
}
