//! Inherited sources stay read-only and preserve selection and approval identity.
use assert_cmd::cargo::cargo_bin_cmd;
use std::{fs, path::Path, process::Command};

fn cli(home: &Path) -> assert_cmd::Command {
    let mut cmd = cargo_bin_cmd!("dalo");
    cmd.env_clear()
        .env("HOME", home)
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(home.join("bin"))
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .current_dir(home);
    cmd
}
fn git(repo: &Path, args: &[&str]) {
    let result = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
fn commit(repo: &Path) {
    git(repo, &["add", "."]);
    git(
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-m",
            "fixture",
        ],
    );
}
fn setup() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join("bin")).unwrap();
    let fake = home.path().join("bin/codex");
    fs::write(
        &fake,
        "#!/bin/sh\ncase \"$1\" in --version) echo 'codex-cli 0.166.0';; *) echo '[]';; esac\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let repo = home.path().join("repo");
    fs::create_dir_all(repo.join("team/servers")).unwrap();
    fs::write(
        repo.join("team/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"example\"\n",
    )
    .unwrap();
    git(&repo, &["init", "-b", "main"]);
    commit(&repo);
    cli(home.path()).arg("init").assert().success();
    cli(home.path())
        .args(["source", "add", "team"])
        .arg(&repo)
        .args(["--subpath", "team"])
        .assert()
        .success();
    cli(home.path()).args(["mcp", "init"]).assert().success();
    home
}
fn sources(home: &Path) -> serde_json::Value {
    let output = cli(home)
        .args(["mcp", "source", "list", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn inherited(home: &Path) -> String {
    let value = sources(home);
    fn find(v: &serde_json::Value) -> Option<String> {
        if let Some(id) = v
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| s.starts_with("dalo-"))
        {
            return Some(id.to_owned());
        }
        match v {
            serde_json::Value::Object(o) => o.values().find_map(find),
            serde_json::Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    find(&value).expect("inherited source")
}
#[test]
fn discovery_selection_snapshot_and_source_loss() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    assert!(!root.join(".dalo/mcp/sources").exists());
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains(&format!("source = \"{id}\"")), "{config}");
    assert!(!config.contains(&format!("id = \"{id}\"")), "{config}");
    cli(root)
        .args(["mcp", "source", "trust", &id, "--on"])
        .assert()
        .failure();
    cli(root)
        .args(["mcp", "approve", "--all-from", &id, "--dry-run"])
        .assert()
        .failure()
        .stderr(predicates::str::contains(format!(
            "source `{id}` is not trusted"
        )));
    let refresh = cli(root)
        .args(["mcp", "source", "refresh", &id, "--json"])
        .assert()
        .success();
    let refresh: serde_json::Value = serde_json::from_slice(&refresh.get_output().stdout).unwrap();
    let refreshed = &refresh["data"]["source"];
    assert_eq!(refreshed["available"], true);
    assert_eq!(refreshed["commit"], refreshed["provenance"]["commit"]);
    assert_eq!(refreshed["provenance"], refresh["data"]["provenance"]);
    let snapshot = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    let before = fs::read(&snapshot).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&before).unwrap();
    assert!(value["identity"]["subpath"] == "team");
    assert!(value["commit"].as_str().unwrap().len() >= 40);
    assert!(value.get("blobs").is_none());
    assert_eq!(value["files"][0]["file"], "servers/demo.toml");
    assert_eq!(value["files"][0]["key"], "demo");
    assert!(value["files"][0]["hash"].as_str().is_some());
    let listed_source = || {
        sources(root)["data"]["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|source| source["id"] == id)
            .unwrap()
            .clone()
    };
    let listed = listed_source();
    assert_eq!(listed["available"], true);
    assert_eq!(listed["commit"], value["commit"]);
    assert_eq!(listed["kind"], "git");
    assert_eq!(listed["url"], value["identity"]["url"]);
    assert!(listed["ref"].is_null());
    assert_eq!(listed["trusted"], false);
    let provenance = || listed_source()["provenance"].clone();
    let current = &listed["provenance"];
    assert_eq!(current["commit"], value["commit"]);
    assert!(current["stale_snapshot"].is_null());
    assert!(current["unavailable_reason"].is_null());
    fs::write(
        root.join(".dalo/sources/team/checkout/team/servers/demo.toml"),
        "dirty",
    )
    .unwrap();
    cli(root)
        .args(["mcp", "source", "refresh", &id])
        .assert()
        .failure();
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    let listed = listed_source();
    assert_eq!(listed["available"], false);
    assert!(listed["commit"].is_null());
    let stale = &listed["provenance"];
    assert!(stale["commit"].is_null());
    assert!(
        stale["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("dirty")
    );
    assert_eq!(stale["stale_snapshot"], value);
    commit(&root.join(".dalo/sources/team/checkout"));
    cli(root)
        .args(["mcp", "source", "refresh", &id])
        .assert()
        .failure();
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    cli(root)
        .args(["mcp", "source", "refresh", &id, "--dry-run"])
        .assert()
        .failure();
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    let output = cli(root)
        .args(["mcp", "resolve", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("hold"), "{text}");

    // Older snapshots stored the raw definitions alongside the same metadata.
    // They remain usable for diagnostics, without exposing those blobs.
    let mut legacy = value.clone();
    legacy["blobs"] = serde_json::json!({
        "demo.toml": fs::read(root.join("repo/team/servers/demo.toml")).unwrap()
    });
    let legacy_bytes = serde_json::to_vec(&legacy).unwrap();
    fs::write(&snapshot, &legacy_bytes).unwrap();
    // A committed invalid definition is still inspectable; make the source
    // unavailable again so the CLI reads the legacy diagnostic snapshot.
    fs::write(
        root.join(".dalo/sources/team/checkout/team/servers/demo.toml"),
        "dirty again",
    )
    .unwrap();
    assert_eq!(provenance()["stale_snapshot"], value);
    assert_eq!(fs::read(&snapshot).unwrap(), legacy_bytes);
}
#[test]
fn explicit_collision_and_parent_lock_contention() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    fs::write(
        root.join(".dalo/mcp/local/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"local\"\n",
    )
    .unwrap();
    cli(root).args(["mcp", "select", "demo"]).assert().failure();
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
    let paths = dalo::store::StorePaths::new(root.join(".dalo"));
    let lock = dalo::store::StoreLock::acquire(&paths).unwrap();
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .failure();
    drop(lock);
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
}
fn hash(value: &serde_json::Value) -> Option<String> {
    if let Some(h) = value.get("definition_hash").and_then(|v| v.as_str()) {
        return Some(h.to_owned());
    }
    match value {
        serde_json::Value::Object(o) => o.values().find_map(hash),
        serde_json::Value::Array(a) => a.iter().find_map(hash),
        _ => None,
    }
}
#[test]
fn approval_survives_skills_commit_and_never_crosses_identity() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
    let preview = cli(root)
        .args([
            "mcp",
            "approve",
            "demo",
            "--source",
            &id,
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&preview.stdout).unwrap();
    let expected = hash(&value).expect("approval hash");
    cli(root)
        .args([
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ])
        .assert()
        .success();
    fs::create_dir_all(root.join(".codex")).unwrap();
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    cli(root).arg("sync").assert().success();
    assert_eq!(fs::read(&client).unwrap(), before);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "skills documentation\n").unwrap();
    commit(&checkout);
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(&client).unwrap(), before);
    let state = fs::read_to_string(root.join(".dalo/mcp/state.toml")).unwrap();
    assert!(state.contains(&format!("source = \"{id}\"")), "{state}");
    let config_file = root.join(".dalo/config.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    fs::write(
        &config_file,
        config.replace("enabled = true", "enabled = false"),
    )
    .unwrap();
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(&client).unwrap(), before);
    fs::write(
        &config_file,
        config.replace(
            &root.join("repo").to_string_lossy().to_string(),
            &root.join("other").to_string_lossy(),
        ),
    )
    .unwrap();
    let new_id = inherited(root);
    assert_ne!(id, new_id);
    let output = cli(root)
        .args(["mcp", "resolve", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("hold"), "{text}");
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(&client).unwrap(), before);
}

#[test]
fn parent_source_writers_cannot_interleave_with_dependent_selection() {
    use std::io::{BufRead, Write};
    use std::os::unix::fs::PermissionsExt;
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    for fifo in ["ready", "resume"] {
        assert!(
            Command::new("mkfifo")
                .arg(root.join(fifo))
                .status()
                .unwrap()
                .success()
        );
    }
    let wrapper = root.join("bin/git");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *' ls-tree '*) if mkdir \"$HOME/paused\" 2>/dev/null; then echo ready > \"$HOME/ready\"; read answer < \"$HOME/resume\"; fi;; esac\nexec '{}' \"$@\"\n",
        real_git.display()
    );
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let mut child = Command::new(assert_cmd::cargo::cargo_bin!("dalo"))
        .env_clear()
        .env("HOME", root)
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(root.join("bin"))
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .current_dir(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .spawn()
        .unwrap();
    let ready = fs::File::open(root.join("ready")).unwrap();
    let mut signal = String::new();
    std::io::BufReader::new(ready)
        .read_line(&mut signal)
        .unwrap();
    assert_eq!(signal.trim(), "ready");
    let config = fs::read(root.join(".dalo/config.toml")).unwrap();
    for args in [
        vec!["source", "priority", "team", "10"],
        vec!["source", "remove", "team"],
        vec!["sync"],
    ] {
        cli(root)
            .args(args)
            .assert()
            .failure()
            .stderr(predicates::str::contains("operation is running"));
        assert_eq!(fs::read(root.join(".dalo/config.toml")).unwrap(), config);
    }
    fs::File::create(root.join("resume"))
        .unwrap()
        .write_all(b"continue\n")
        .unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn identities_include_parent_store_and_normalized_subpath() {
    let first = setup();
    let second = setup();
    assert_ne!(inherited(first.path()), inherited(second.path()));
    let root = first.path();
    let id = inherited(root);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::create_dir_all(checkout.join("other/servers")).unwrap();
    fs::copy(
        checkout.join("team/servers/demo.toml"),
        checkout.join("other/servers/demo.toml"),
    )
    .unwrap();
    commit(&checkout);
    let config_file = root.join(".dalo/config.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    fs::write(
        &config_file,
        config.replace("subpath = \"team\"", "subpath = \"team/\""),
    )
    .unwrap();
    assert_eq!(id, inherited(root));
    fs::write(
        &config_file,
        config.replace("subpath = \"team\"", "subpath = \"other\""),
    )
    .unwrap();
    assert_ne!(id, inherited(root));
}

#[test]
fn native_affiliation_survives_a_later_inherited_offer() {
    let home = setup();
    let root = home.path();
    let definition = "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n";
    fs::write(root.join(".dalo/mcp/local/servers/native.toml"), definition).unwrap();
    cli(root)
        .args(["mcp", "select", "native"])
        .assert()
        .success();
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    assert_eq!(fs::read(&client).unwrap(), before);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"local\""), "{config}");
    let id = inherited(root);
    cli(root)
        .args(["mcp", "select", "native", "--source", &id])
        .assert()
        .failure();
    assert_eq!(fs::read(&client).unwrap(), before);
}

#[test]
fn native_selection_is_preserved_when_duplicate_appears_before_first_sync() {
    let home = setup();
    let root = home.path();
    let definition = "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n";
    fs::write(root.join(".dalo/mcp/local/servers/native.toml"), definition).unwrap();
    cli(root)
        .args(["mcp", "select", "native"])
        .assert()
        .success();
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);
    cli(root)
        .args(["mcp", "sync", "--harness", "codex"])
        .assert()
        .success();
    let client = fs::read_to_string(root.join(".codex/config.toml")).unwrap();
    assert!(client.contains("native"), "{client}");
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"local\""), "{config}");
}

#[test]
fn lost_inherited_identity_can_only_be_revoked() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
    let output = cli(root)
        .args(["mcp", "approve", "demo", "--json", "--dry-run"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected = hash(&value).unwrap();
    cli(root)
        .args(["mcp", "approve", "demo", "--expect", &expected])
        .assert()
        .success();
    cli(root)
        .args(["source", "remove", "team"])
        .assert()
        .success();
    cli(root)
        .args([
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ])
        .assert()
        .failure();
    cli(root)
        .args([
            "mcp",
            "accept-risk",
            "demo",
            "--source",
            &id,
            "--expect",
            &expected,
            "--reason",
            "test",
        ])
        .assert()
        .failure();
    cli(root).args(["mcp", "revoke", "demo"]).assert().success();
    cli(root)
        .args(["mcp", "revoke", "demo", "--source", &id])
        .assert()
        .success();
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
}

#[test]
fn approval_commands_follow_inherited_selection_instead_of_native_priority() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(
        checkout.join("team/servers/demo.toml"),
        r#"name = "demo"
[transport]
type = "stdio"
command = "uvx"
args = ["example-mcp"]
"#,
    )
    .unwrap();
    commit(&checkout);
    let repo = root.join("native-repo");
    fs::create_dir_all(repo.join("servers")).unwrap();
    // Same definition/hash deliberately: --expect alone cannot distinguish
    // which source the user intended to authorize.
    let definition = fs::read(checkout.join("team/servers/demo.toml")).unwrap();
    fs::write(repo.join("servers/demo.toml"), definition).unwrap();
    git(&repo, &["init", "-b", "main"]);
    commit(&repo);
    cli(root)
        .args(["mcp", "source", "add-git"])
        .arg(&repo)
        .args(["--id", "native", "--priority", "99"])
        .assert()
        .success();
    // Without a saved affiliation ambiguity must fail for every command.
    for args in [
        vec!["mcp", "approve", "demo", "--dry-run"],
        vec![
            "mcp",
            "accept-risk",
            "demo",
            "--dry-run",
            "--reason",
            "test",
        ],
        vec!["mcp", "revoke", "demo", "--dry-run"],
    ] {
        cli(root).args(args).assert().failure();
    }
    cli(root)
        .args(["mcp", "select", "demo", "--source", &id])
        .assert()
        .success();
    let output = cli(root)
        .args([
            "mcp",
            "accept-risk",
            "demo",
            "--reason",
            "reviewed",
            "--json",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["data"]["source"], id);
    let expected = hash(&value).unwrap();
    let output = cli(root)
        .args([
            "mcp",
            "accept-risk",
            "demo",
            "--expect",
            &expected,
            "--reason",
            "reviewed",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let risk: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(risk["data"]["source"], id);
    cli(root)
        .args(["mcp", "approve", "demo", "--expect", &expected])
        .assert()
        .success();
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("source = \"native\""), "{approvals}");
    let output = cli(root)
        .args(["mcp", "revoke", "demo", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["data"]["source"], id);
}

#[test]
fn approval_and_reselection_use_the_latest_native_owner_after_a_collision() {
    let home = setup();
    let root = home.path();
    let definition =
        "name = \"native\"\n[transport]\ntype = \"http\"\nurl = \"https://example.test/mcp\"\n";
    for (id, priority) in [("first", "10"), ("second", "20")] {
        let repo = root.join(id);
        fs::create_dir_all(repo.join("servers")).unwrap();
        fs::write(repo.join("servers/native.toml"), definition).unwrap();
        git(&repo, &["init", "-b", "main"]);
        commit(&repo);
        cli(root)
            .args(["mcp", "source", "add-git"])
            .arg(&repo)
            .args(["--id", id, "--priority", priority])
            .assert()
            .success();
        if id == "first" {
            cli(root)
                .args(["mcp", "select", "native"])
                .assert()
                .success();
        }
        let output = cli(root)
            .args([
                "mcp",
                "approve",
                "native",
                "--source",
                id,
                "--dry-run",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        let preview: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        cli(root)
            .args(["mcp", "approve", "native", "--source", id, "--expect"])
            .arg(hash(&preview).unwrap())
            .assert()
            .success();
        cli(root)
            .args(["mcp", "sync", "--harness", "codex"])
            .assert()
            .success();
    }
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);

    for operation in ["approve", "revoke"] {
        let output = cli(root)
            .args(["mcp", operation, "native", "--dry-run", "--json"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let preview: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(preview["data"]["source"], "second", "{preview:#}");
    }
    cli(root)
        .args(["mcp", "select", "native"])
        .assert()
        .success();
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"second\""), "{config}");
}
