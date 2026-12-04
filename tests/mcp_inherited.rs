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
fn ok(home: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    cli(home).args(args).assert().success()
}
fn fails(home: &Path, args: &[&str]) -> assert_cmd::assert::Assert {
    cli(home).args(args).assert().failure()
}
/// Runs a command with `--json`: exit code, document and stderr.
fn json(home: &Path, args: &[&str]) -> (i32, serde_json::Value, String) {
    let output = cli(home).args(args).arg("--json").output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("{args:?}: {stdout}"));
    (
        output.status.code().unwrap(),
        value,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}
/// The text output (stdout) of a successful command.
fn text(home: &Path, args: &[&str]) -> String {
    String::from_utf8(ok(home, args).get_output().stdout.clone()).unwrap()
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
    setup_at("repo")
}
/// A home whose Dalo team repository lives at `<home>/<repo>`.
fn setup_at(repo: &str) -> tempfile::TempDir {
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
    let repo = home.path().join(repo);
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
    ok(root, &["mcp", "select", "demo", "--source", &id]);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains(&format!("source = \"{id}\"")), "{config}");
    assert!(!config.contains(&format!("id = \"{id}\"")), "{config}");
    let refresh = ok(root, &["mcp", "source", "refresh", &id, "--json"]);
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
    assert!(listed.get("ref").is_none(), "{listed:#}");
    assert!(listed.get("trusted").is_none(), "{listed:#}");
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
    fails(root, &["mcp", "source", "refresh", &id]);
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
    // An invalid definition does not stop a refresh: it is listed, and the
    // record advances with a null hash for it.
    ok(root, &["mcp", "source", "refresh", &id, "--dry-run"])
        .stderr(predicates::str::contains("1 invalid definition"));
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    let refreshed = ok(root, &["mcp", "source", "refresh", &id])
        .stderr(predicates::str::contains("servers/demo.toml (toml-syntax)"));
    let refreshed = String::from_utf8_lossy(&refreshed.get_output().stdout).into_owned();
    assert!(!refreshed.contains("Validated"), "{refreshed}");
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&snapshot).unwrap()).unwrap();
    assert_ne!(after["commit"], value["commit"]);
    assert!(after["files"][0]["hash"].is_null(), "{after:#}");
    let output = cli(root)
        .args(["mcp", "resolve", "--json"])
        .output()
        .unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("hold"), "{text}");

    // Diagnostics show the fields `publish` writes and nothing else.
    let mut extended = value.clone();
    extended["extra"] = serde_json::json!("not shown");
    let extended_bytes = serde_json::to_vec(&extended).unwrap();
    fs::write(&snapshot, &extended_bytes).unwrap();
    // A committed invalid definition is still inspectable; make the source
    // unavailable again so the CLI reads the diagnostic snapshot.
    fs::write(
        root.join(".dalo/sources/team/checkout/team/servers/demo.toml"),
        "dirty again",
    )
    .unwrap();
    assert_eq!(provenance()["stale_snapshot"], value);
    assert_eq!(fs::read(&snapshot).unwrap(), extended_bytes);
    // A record above the 10 MiB read cap is not read.
    extended["extra"] = serde_json::json!("x".repeat(10 * 1024 * 1024));
    fs::write(&snapshot, serde_json::to_vec(&extended).unwrap()).unwrap();
    assert!(provenance()["stale_snapshot"].is_null());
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
    let (code, value, _) = json(root, &["mcp", "select", "demo"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["error"]["code"], "source-selection-required");
    let hint = value["error"]["hint"].as_str().unwrap();
    assert!(
        hint.contains(&format!("`{id}`")) && hint.contains("`local`"),
        "{hint}"
    );
    let (code, value, _) = json(root, &["mcp", "select", "ghost", "--source", &id]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["error"]["code"], "server-not-offered");
    ok(root, &["mcp", "select", "demo", "--source", &id]);

    // A core Dalo command holding the parent store lock is waited for: a
    // lock released within the retry window lets the command succeed.
    let paths = dalo::store::StorePaths::new(root.join(".dalo"));
    let lock = dalo::store::StoreLock::acquire(&paths).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        drop(lock);
    });
    let started = std::time::Instant::now();
    ok(root, &["mcp", "status"]);
    assert!(started.elapsed() >= std::time::Duration::from_millis(300));
    release.join().unwrap();
    // A lock held longer than the window fails with the retryable code.
    let lock = dalo::store::StoreLock::acquire(&paths).unwrap();
    let (code, value, _) = json(root, &["mcp", "status"]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(value["error"]["code"], "store-locked");
    let hint = value["error"]["hint"].as_str().unwrap();
    assert!(
        hint.contains(&paths.lock_guard_file.display().to_string()),
        "{hint}"
    );
    fails(root, &["mcp", "select", "demo", "--source", &id]);
    drop(lock);
    ok(root, &["mcp", "select", "demo", "--source", &id]);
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
    ok(root, &["mcp", "select", "demo", "--source", &id]);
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
    ok(
        root,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    cli(root).arg("sync").assert().success();
    assert_eq!(fs::read(&client).unwrap(), before);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "skills documentation\n").unwrap();
    commit(&checkout);
    ok(root, &["mcp", "sync", "--harness", "codex"]);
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
    ok(root, &["mcp", "sync", "--harness", "codex"]);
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
    ok(root, &["mcp", "sync", "--harness", "codex"]);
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
    ok(root, &["mcp", "select", "native"]);
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&client).unwrap(), before);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"local\""), "{config}");
    let id = inherited(root);
    fails(root, &["mcp", "select", "native", "--source", &id]);
    assert_eq!(fs::read(&client).unwrap(), before);
}

#[test]
fn native_selection_is_preserved_when_duplicate_appears_before_first_sync() {
    let home = setup();
    let root = home.path();
    let definition = "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n";
    fs::write(root.join(".dalo/mcp/local/servers/native.toml"), definition).unwrap();
    ok(root, &["mcp", "select", "native"]);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);
    ok(root, &["mcp", "sync", "--harness", "codex"]);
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
    ok(root, &["mcp", "select", "demo", "--source", &id]);
    let output = cli(root)
        .args(["mcp", "approve", "demo", "--json", "--dry-run"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected = hash(&value).unwrap();
    ok(root, &["mcp", "approve", "demo", "--expect", &expected]);
    ok(root, &["source", "remove", "team"]);
    fails(
        root,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fails(
        root,
        &[
            "mcp",
            "accept-risk",
            "demo",
            "--source",
            &id,
            "--expect",
            &expected,
            "--reason",
            "test",
        ],
    );
    cli(root).args(["mcp", "revoke", "demo"]).assert().success();
    let approvals_file = root.join(".dalo/mcp/approvals.toml");
    let approvals = fs::read_to_string(&approvals_file).unwrap();
    // A source id that is not configured is revoked only when
    // `approvals.toml` already holds an entry for it, so a mistyped id never
    // records a permanent marker.
    let unknown = "dalo-000000000000000000000000000";
    for (server, source) in [("demo", unknown), ("other", id.as_str())] {
        let output = cli(root)
            .args(["mcp", "revoke", server, "--source", source, "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "source-not-found", "{value:#}");
        assert_eq!(fs::read_to_string(&approvals_file).unwrap(), approvals);
    }
    let output = ok(root, &["mcp", "revoke", "demo", "--source", &id, "--json"]);
    let value: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(value["data"]["source"], id);
    // The URL is display information of the current registration only.
    assert!(value["data"]["url"].is_null(), "{value:#}");
    let approvals = fs::read_to_string(&approvals_file).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("url"), "{approvals}");
}

/// Approves, syncs and revokes the team source of a repository at
/// `<home>/<repo>`; the source id binds the location, so no URL syntax
/// stands in the way.
fn approve_sync_and_revoke_at(repo: &str) {
    let home = setup_at(repo);
    let root = home.path();
    let id = inherited(root);
    let url = source(root, &id)["url"].as_str().unwrap().to_owned();
    assert!(url.contains(repo), "{url}");
    ok(root, &["mcp", "select", "demo", "--source", &id]);
    let preview = ok(
        root,
        &[
            "mcp",
            "approve",
            "demo",
            "--source",
            &id,
            "--dry-run",
            "--json",
        ],
    );
    let value: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(value["data"]["url"], url.as_str(), "{value:#}");
    let expected = hash(&value).expect("approval hash");
    ok(
        root,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.starts_with("schema_version = 2\n"), "{approvals}");
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("url"), "{approvals}");
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    assert!(
        fs::read_to_string(&client)
            .unwrap()
            .contains("[mcp_servers.demo]")
    );
    let revoked = ok(root, &["mcp", "revoke", "demo", "--source", &id, "--json"]);
    let value: serde_json::Value = serde_json::from_slice(&revoked.get_output().stdout).unwrap();
    assert_eq!(value["data"]["had_approval"], true, "{value:#}");
    assert_eq!(value["data"]["url"], url.as_str(), "{value:#}");
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    assert!(!fs::read_to_string(&client).unwrap().contains("demo"));
}

#[test]
fn a_team_source_at_a_path_with_a_space_is_approved_synced_and_revoked() {
    approve_sync_and_revoke_at("team repo");
}

#[test]
fn a_team_source_at_a_path_with_an_at_sign_is_approved_synced_and_revoked() {
    approve_sync_and_revoke_at("team@repo");
}

#[test]
fn a_team_source_without_a_url_is_refused_as_unavailable() {
    let home = setup();
    let root = home.path();
    let config_file = root.join(".dalo/config.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    let without_url: String = config
        .lines()
        .filter(|line| !line.starts_with("url = "))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_ne!(without_url, config, "{config}");
    fs::write(&config_file, &without_url).unwrap();
    // Only that source is unavailable; the other sources keep working.
    let id = inherited(root);
    let listed = source(root, &id);
    assert_eq!(listed["available"], false, "{listed:#}");
    assert!(listed["url"].is_null(), "{listed:#}");
    assert!(
        listed["provenance"]["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("team source has no URL"),
        "{listed:#}"
    );
    for args in [
        vec!["mcp", "source", "refresh", id.as_str()],
        vec!["mcp", "source", "refresh", id.as_str(), "--dry-run"],
    ] {
        let (code, value, _) = json(root, &args);
        assert_eq!(code, 4, "{value:#}");
        assert_eq!(value["error"]["code"], "inherited-source-unavailable");
        assert!(
            value["error"]["hint"]
                .as_str()
                .unwrap()
                .contains("team source has no URL"),
            "{value:#}"
        );
    }
    // It offers nothing, so nothing from it can be selected or approved.
    let (code, value, _) = json(root, &["mcp", "select", "demo", "--source", &id]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["error"]["code"], "server-not-offered");
    fails(
        root,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    );
    fs::write(
        root.join(".dalo/mcp/local/servers/native.toml"),
        "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n",
    )
    .unwrap();
    ok(root, &["mcp", "select", "native"]);
    let (code, value, _) = json(root, &["mcp", "resolve"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        value["data"]["servers"][0]["status"], "resolved",
        "{value:#}"
    );
    assert!(!root.join(".dalo/mcp/approvals.toml").exists());
    assert!(!root.join(".dalo/mcp/sources").join(&id).exists());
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
    cli(root)
        .args(["mcp", "source", "add"])
        .arg(&repo)
        .args(["--id", "native", "--priority", "99"])
        .assert()
        .success();
    // Without a saved affiliation every command fails: the higher-priority
    // directory source wins and needs no approval.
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
    ok(root, &["mcp", "select", "demo", "--source", &id]);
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
    ok(root, &["mcp", "approve", "demo", "--expect", &expected]);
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
fn approval_commands_and_reselection_use_the_latest_native_owner_after_a_collision() {
    let home = setup();
    let root = home.path();
    let definition =
        "name = \"native\"\n[transport]\ntype = \"http\"\nurl = \"https://example.test/mcp\"\n";
    for (id, priority) in [("first", "10"), ("second", "20")] {
        let dir = root.join(id);
        fs::create_dir_all(dir.join("servers")).unwrap();
        fs::write(dir.join("servers/native.toml"), definition).unwrap();
        cli(root)
            .args(["mcp", "source", "add"])
            .arg(&dir)
            .args(["--id", id, "--priority", priority])
            .assert()
            .success();
        if id == "first" {
            ok(root, &["mcp", "select", "native"]);
        }
        ok(root, &["mcp", "sync", "--harness", "codex"]);
    }
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&checkout);

    // Approval commands follow the latest native owner, a directory source
    // that needs no approval, instead of the later inherited offer.
    for operation in ["approve", "revoke"] {
        let output = cli(root)
            .args(["mcp", operation, "native", "--dry-run", "--json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["error"]["code"], "approval-not-needed", "{value:#}");
    }
    ok(root, &["mcp", "select", "native"]);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"second\""), "{config}");
}

fn source(home: &Path, id: &str) -> serde_json::Value {
    sources(home)["data"]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["id"] == id)
        .cloned()
        .unwrap()
}

#[test]
fn a_checkout_moved_off_the_last_seen_commit_waits_for_an_explicit_refresh() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(
        checkout.join("team/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"fixed\"\n",
    )
    .unwrap();
    commit(&checkout);
    ok(root, &["mcp", "source", "refresh", &id]);
    assert_eq!(source(root, &id)["available"], true);

    git(&checkout, &["reset", "--hard", "HEAD~1"]);
    let moved = source(root, &id);
    assert_eq!(moved["available"], false);
    assert!(
        moved["provenance"]["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("no longer descends from the commit dalo mcp last saw"),
        "{moved}"
    );
    ok(root, &["mcp", "source", "refresh", &id, "--dry-run"])
        .stderr(predicates::str::contains("would accept its current HEAD"));
    assert_eq!(source(root, &id)["available"], false);
    ok(root, &["mcp", "source", "refresh", &id])
        .stderr(predicates::str::contains("accepts its current HEAD"));
    assert_eq!(source(root, &id)["available"], true);
}

/// A home with `demo` selected from the team source, its record at a second
/// commit, and the checkout moved back to the first: the source is held.
fn held_home() -> (tempfile::TempDir, String) {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(root, &["mcp", "select", "demo", "--source", &id]);
    let (_, preview, _) = json(root, &["mcp", "approve", "demo", "--dry-run"]);
    let expected = hash(&preview).expect("approval hash");
    ok(root, &["mcp", "approve", "demo", "--expect", &expected]);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "second\n").unwrap();
    commit(&checkout);
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    let client = fs::read_to_string(root.join(".codex/config.toml")).unwrap();
    assert!(client.contains("[mcp_servers.demo]"), "{client}");
    git(&checkout, &["reset", "--hard", "HEAD~1"]);
    (home, id)
}

#[test]
fn a_held_source_names_source_held_and_its_release_command() {
    let (home, id) = held_home();
    let root = home.path();
    let release = format!("`dalo mcp source refresh {id}`");

    let (code, value, _) = json(root, &["mcp", "resolve"]);
    assert_eq!(code, 0, "{value:#}");
    let demo = &value["data"]["servers"][0];
    assert_eq!(demo["status"], "hold", "{value:#}");
    assert_eq!(demo["reason"], "source-held", "{value:#}");
    let held: Vec<&serde_json::Value> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "source-held")
        .collect();
    assert!(!held.is_empty(), "{value:#}");
    for problem in held {
        let message = problem["message"].as_str().unwrap();
        assert!(message.contains("no longer descends"), "{message}");
        assert!(message.contains(&release), "{message}");
    }
    let resolved = text(root, &["mcp", "resolve"]);
    assert!(resolved.contains("source-held"), "{resolved}");
    assert!(resolved.contains(&release), "{resolved}");

    let (code, value, _) = json(root, &["mcp", "status", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#}");
    let entry = &value["data"]["harnesses"][0]["entries"][0];
    assert_eq!(entry["name"], "demo", "{value:#}");
    assert_eq!(entry["reason"], "source-held", "{value:#}");
    assert!(
        value["data"]["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|notice| notice.as_str().unwrap().contains(&release)),
        "{value:#}"
    );
    let status = text(root, &["mcp", "status", "--harness", "codex"]);
    assert!(status.contains("(source-held)"), "{status}");
    assert!(status.contains(&release), "{status}");

    let (code, value, _) = json(root, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#}");
    let entry = &value["data"]["harnesses"][0]["entries"][0];
    assert_eq!(entry["operation"], "held", "{value:#}");
    assert_eq!(entry["reason"], "source-held", "{value:#}");
    let problems = value["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|problem| problem["code"] == "source-held"
                && problem["server"] == "demo"
                && problem["message"].as_str().unwrap().contains(&release)),
        "{value:#}"
    );
    let synced = text(root, &["mcp", "sync", "--harness", "codex", "--dry-run"]);
    assert!(synced.contains("(source-held)"), "{synced}");
    assert!(synced.contains(&release), "{synced}");

    let (code, value, _) = json(root, &["mcp", "next"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["data"]["action"], "refresh-source", "{value:#}");
    let command = value["data"]["command"].as_str().unwrap();
    assert!(command.starts_with("dalo mcp "), "{command}");
    assert!(
        command.ends_with(&format!(" source refresh {id} --dry-run")),
        "{command}"
    );
    assert!(
        value["data"]["reason"].as_str().unwrap().contains(&release),
        "{value:#}"
    );
    let next = text(root, &["mcp", "next"]);
    assert!(
        next.contains(&format!("source refresh {id} --dry-run")),
        "{next}"
    );
    assert!(next.contains(&release), "{next}");

    // A command that needs the held source returns `source-held`.
    let (code, value, _) = json(root, &["mcp", "select", "demo", "--source", &id]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(value["error"]["code"], "source-held");
    assert!(
        value["error"]["hint"].as_str().unwrap().contains(&release),
        "{value:#}"
    );

    ok(root, &["mcp", "source", "refresh", &id]);
    let (_, value, _) = json(root, &["mcp", "resolve"]);
    assert_ne!(value["data"]["servers"][0]["reason"], "source-held");
}

#[test]
fn a_corrupt_record_holds_the_source_until_a_refresh_rewrites_it() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    ok(root, &["mcp", "select", "demo", "--source", &id]);
    ok(root, &["mcp", "source", "refresh", &id]);
    let record = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    let shown = record.display().to_string();
    fs::write(&record, "not json").unwrap();

    let listed = source(root, &id);
    assert_eq!(listed["available"], false, "{listed:#}");
    let (_, value, _) = json(root, &["mcp", "next"]);
    assert_eq!(value["data"]["action"], "refresh-source", "{value:#}");
    assert!(
        value["data"]["reason"].as_str().unwrap().contains(&shown),
        "{value:#}"
    );
    let (_, value, _) = json(root, &["mcp", "resolve"]);
    assert_eq!(value["data"]["servers"][0]["reason"], "source-held");
    // `sync` keeps holding it and leaves the record alone.
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&record).unwrap(), b"not json");

    // An availability error wins over the corrupt record; nothing is
    // written.
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/demo.toml"), "dirty").unwrap();
    let (code, value, _) = json(root, &["mcp", "source", "refresh", &id]);
    assert_eq!(code, 4, "{value:#}");
    assert_eq!(value["error"]["code"], "inherited-source-unavailable");
    assert_eq!(fs::read(&record).unwrap(), b"not json");
    git(&checkout, &["checkout", "--", "."]);

    let (code, value, err) = json(root, &["mcp", "source", "refresh", &id, "--dry-run"]);
    assert_eq!(code, 0, "{value:#} {err}");
    assert!(
        err.contains(&shown) && err.contains("would rewrite"),
        "{err}"
    );
    assert_eq!(fs::read(&record).unwrap(), b"not json");

    let (code, value, err) = json(root, &["mcp", "source", "refresh", &id]);
    assert_eq!(code, 0, "{value:#} {err}");
    assert!(err.contains(&shown) && err.contains("rewrites"), "{err}");
    let rewritten: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert!(rewritten["commit"].as_str().unwrap().len() >= 40);
    assert_eq!(source(root, &id)["available"], true);
}

#[test]
fn a_first_publish_with_an_invalid_definition_still_anchors_the_hold() {
    let home = setup();
    let root = home.path();
    let id = inherited(root);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/broken.toml"), "name = ").unwrap();
    commit(&checkout);
    let record = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    assert!(!record.exists());
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    let first: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let broken = first["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["file"] == "servers/broken.toml")
        .unwrap();
    assert!(broken["hash"].is_null(), "{first:#}");

    // Rewriting the published commit leaves the anchor's history.
    fs::write(checkout.join("team/servers/broken.toml"), "name = \"x").unwrap();
    git(&checkout, &["add", "."]);
    git(
        &checkout,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--amend",
            "-m",
            "rewritten",
        ],
    );
    let listed = source(root, &id);
    assert_eq!(listed["available"], false, "{listed:#}");
    assert!(
        listed["provenance"]["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("no longer descends"),
        "{listed:#}"
    );
    ok(root, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&record).unwrap()).unwrap(),
        first
    );
}
