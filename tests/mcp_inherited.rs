//! Inherited sources stay read-only and preserve selection and approval identity.
//!
//! Every command runs in the isolated environment of the shared MCP test
//! module: `HOME` is a temporary home, and `PATH` holds only a fake `codex`
//! and the resolved `git`, so no `codex` or `claude` of the host is found.
#[path = "mcp/common/mod.rs"]
mod common;

use common::TestEnv;
use std::{fs, path::Path, process::Command};

fn ok(env: &TestEnv, args: &[&str]) -> assert_cmd::assert::Assert {
    env.dalo().args(args).assert().success()
}
fn fails(env: &TestEnv, args: &[&str]) -> assert_cmd::assert::Assert {
    env.dalo().args(args).assert().failure()
}
/// Runs a command with `--json`: exit code, document and stderr. A
/// `dalo mcp` command is checked against the MCP output contract and
/// returns its error document when it prints no report.
fn json(env: &TestEnv, args: &[&str]) -> (i32, serde_json::Value, String) {
    let output = env.dalo().args(args).arg("--json").output().unwrap();
    if args.first() == Some(&"mcp") {
        return common::checked_json(args, output);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let value = serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("{args:?}: {stdout}"));
    (
        output.status.code().unwrap(),
        value,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}
/// The document of a successful command run with `--json`.
fn json_ok(env: &TestEnv, args: &[&str]) -> serde_json::Value {
    let (code, value, err) = json(env, args);
    assert_eq!(code, 0, "{args:?}: {value:#}\n{err}");
    value
}
/// The text output (stdout) of a successful command.
fn text(env: &TestEnv, args: &[&str]) -> String {
    String::from_utf8(ok(env, args).get_output().stdout.clone()).unwrap()
}
/// Runs the fixture `git` in `repo` with the test's own `HOME` and the
/// isolated global configuration of [`TestEnv::with_git`], so no host
/// configuration (signing, hooks, templates) reaches the fixtures.
fn git(env: &TestEnv, repo: &Path, args: &[&str]) {
    let result = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("HOME", env.home())
        .env("GIT_CONFIG_GLOBAL", env.root().join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
fn commit(env: &TestEnv, repo: &Path) {
    git(env, repo, &["add", "."]);
    git(
        env,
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
fn setup() -> TestEnv {
    setup_at("repo")
}
/// A home whose Dalo team repository lives at `<home>/<repo>`.
fn setup_at(repo: &str) -> TestEnv {
    let env = TestEnv::new().with_git().without_codex_home();
    let bin = env.root().join("bin");
    fs::create_dir(&bin).unwrap();
    let fake = bin.join("codex");
    fs::write(
        &fake,
        "#!/bin/sh\ncase \"$1\" in --version) echo 'codex-cli 0.166.0';; *) echo '[]';; esac\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let git_bin = env.git_bin();
    let env = env.with_path(&[bin, git_bin]);
    let repo = env.home().join(repo);
    fs::create_dir_all(repo.join("team/servers")).unwrap();
    fs::write(
        repo.join("team/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"example\"\n",
    )
    .unwrap();
    git(&env, &repo, &["init"]);
    commit(&env, &repo);
    ok(&env, &["init"]);
    env.dalo()
        .args(["source", "add", "team"])
        .arg(&repo)
        .args(["--subpath", "team"])
        .assert()
        .success();
    ok(&env, &["mcp", "init"]);
    env
}
fn sources(env: &TestEnv) -> serde_json::Value {
    json_ok(env, &["mcp", "source", "list"])
}
fn inherited(env: &TestEnv) -> String {
    let value = sources(env);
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
fn inherited_source_should_support_selection_and_freeze_on_source_loss() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    assert!(!root.join(".dalo/mcp/sources").exists());
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains(&format!("source = \"{id}\"")), "{config}");
    assert!(!config.contains(&format!("id = \"{id}\"")), "{config}");
    let refresh = json_ok(&env, &["mcp", "source", "refresh", &id]);
    let refreshed = &refresh["source"];
    assert_eq!(refreshed["available"], true);
    assert_eq!(refreshed["commit"], refreshed["provenance"]["commit"]);
    assert_eq!(refreshed["provenance"], refresh["provenance"]);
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
        sources(&env)["sources"]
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
    fails(&env, &["mcp", "source", "refresh", &id]);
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
    commit(&env, &root.join(".dalo/sources/team/checkout"));
    // An invalid definition does not stop a refresh: it is listed, and the
    // record advances with a null hash for it.
    ok(&env, &["mcp", "source", "refresh", &id, "--dry-run"])
        .stderr(predicates::str::contains("1 invalid definition"));
    assert_eq!(fs::read(&snapshot).unwrap(), before);
    let refreshed = ok(&env, &["mcp", "source", "refresh", &id])
        .stderr(predicates::str::contains("servers/demo.toml (toml_syntax)"));
    let refreshed = String::from_utf8_lossy(&refreshed.get_output().stdout).into_owned();
    assert!(!refreshed.contains("Validated"), "{refreshed}");
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&snapshot).unwrap()).unwrap();
    assert_ne!(after["commit"], value["commit"]);
    assert!(after["files"][0]["hash"].is_null(), "{after:#}");
    let (_, resolved, _) = json(&env, &["mcp", "resolve"]);
    assert!(resolved.to_string().contains("hold"), "{resolved:#}");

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
fn inherited_source_should_report_collisions_and_parent_lock_contention() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    fs::write(
        root.join(".dalo/mcp/local/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"local\"\n",
    )
    .unwrap();
    let (code, value, _) = json(&env, &["mcp", "select", "demo"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(common::error_code(&value), "source_selection_required");
    let hint = value["error"]["message"].as_str().unwrap();
    assert!(
        hint.contains(&format!("`{id}`")) && hint.contains("`local`"),
        "{hint}"
    );
    // The approval commands need a source as well; `accept-risk` has no
    // `--source`, so its hint names `select`.
    let (code, value, _) = json(&env, &["mcp", "approve", "demo", "--dry-run"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(common::error_code(&value), "source_selection_required");
    let hint = value["error"]["message"].as_str().unwrap();
    assert!(hint.ends_with("select one with `--source <id>`"), "{hint}");
    let (code, value, _) = json(
        &env,
        &["mcp", "accept-risk", "demo", "--reason", "r", "--dry-run"],
    );
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(common::error_code(&value), "source_selection_required");
    let hint = value["error"]["message"].as_str().unwrap();
    assert!(
        hint.contains("`dalo mcp select demo --source <id>`"),
        "{hint}"
    );
    let approvals = root.join(".dalo/mcp/approvals.toml");
    let before = fs::read(&approvals).ok();
    for args in [
        vec!["mcp", "select", "ghost", "--source", id.as_str()],
        vec![
            "mcp",
            "approve",
            "ghost",
            "--source",
            id.as_str(),
            "--dry-run",
        ],
        vec![
            "mcp",
            "revoke",
            "ghost",
            "--source",
            id.as_str(),
            "--dry-run",
        ],
        vec!["mcp", "revoke", "ghost", "--source", id.as_str()],
    ] {
        let (code, value, _) = json(&env, &args);
        assert_eq!(code, 1, "{args:?}: {value:#}");
        assert_eq!(common::error_code(&value), "server_not_offered", "{args:?}");
    }
    assert_eq!(fs::read(&approvals).ok(), before);
    // A mistyped source id is `source-not-found`, with a suggestion.
    let typo = format!("{id}x");
    let (code, value, _) = json(&env, &["mcp", "select", "demo", "--source", &typo]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(common::error_code(&value), "source_not_found");
    let hint = value["error"]["message"].as_str().unwrap();
    assert!(hint.contains(&format!("`{id}`")), "{hint}");
    ok(&env, &["mcp", "select", "demo", "--source", &id]);

    // A core Dalo command holding the parent store lock is waited for: a
    // lock released within the retry window lets the command succeed.
    let paths = dalo::store::StorePaths::new(root.join(".dalo"));
    let lock = dalo::store::StoreLock::acquire(&paths).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        drop(lock);
    });
    let started = std::time::Instant::now();
    ok(&env, &["mcp", "status"]);
    assert!(started.elapsed() >= std::time::Duration::from_millis(300));
    release.join().unwrap();
    // A lock held longer than the window fails with the retryable code.
    let lock = dalo::store::StoreLock::acquire(&paths).unwrap();
    let (code, value, _) = json(&env, &["mcp", "status"]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(common::error_code(&value), "store_locked");
    let hint = value["error"]["message"].as_str().unwrap();
    assert!(
        hint.contains(&paths.lock_guard_file.display().to_string()),
        "{hint}"
    );
    fails(&env, &["mcp", "select", "demo", "--source", &id]);
    drop(lock);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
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
fn approval_should_survive_skills_commit_and_never_crosses_identity() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let (_, value, _) = json(
        &env,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    );
    let expected = hash(&value).expect("approval hash");
    ok(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    env.dalo().arg("sync").assert().success();
    assert_eq!(fs::read(&client).unwrap(), before);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "skills documentation\n").unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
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
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&client).unwrap(), before);
    fs::write(
        &config_file,
        config.replace(
            &root.join("repo").to_string_lossy().to_string(),
            &root.join("other").to_string_lossy(),
        ),
    )
    .unwrap();
    let new_id = inherited(&env);
    assert_ne!(id, new_id);
    let (_, resolved, _) = json(&env, &["mcp", "resolve"]);
    assert!(resolved.to_string().contains("hold"), "{resolved:#}");
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&client).unwrap(), before);
}

#[test]
fn inherited_source_refresh_should_honor_the_git_timeout_override() {
    use std::{os::unix::fs::PermissionsExt, time::Duration};

    let env = setup();
    let id = inherited(&env);
    let wrapper = env.root().join("bin/git");
    let real_git = env.git_bin().join("git");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\ncase \" $* \" in *' ls-tree '*) exec /bin/sleep 30;; esac\nexec '{}' \"$@\"\n",
            real_git.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

    let result = env
        .dalo()
        .env("DALO_GIT_TIMEOUT_SECS", "1")
        .timeout(Duration::from_secs(8))
        .args(["mcp", "source", "refresh", &id, "--dry-run", "--json"])
        .assert()
        .code(4)
        .stdout("");
    let error: serde_json::Value = serde_json::from_slice(&result.get_output().stderr).unwrap();
    assert_eq!(error["error"]["reason"], "git_timeout");
}

#[test]
fn parent_source_writers_should_not_interleave_with_dependent_selection() {
    use std::io::{BufRead, Write};
    use std::os::unix::fs::PermissionsExt;
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    // The wrapper runs with the isolated `PATH`, so it names the host's
    // `mkdir` and `git` by their full paths.
    let host = |name: &str| {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
            .unwrap()
    };
    for fifo in ["ready", "resume"] {
        assert!(
            Command::new("mkfifo")
                .arg(root.join(fifo))
                .status()
                .unwrap()
                .success()
        );
    }
    let wrapper = env.root().join("bin/git");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in *' ls-tree '*) if '{}' \"$HOME/paused\" 2>/dev/null; then echo ready > \"$HOME/ready\"; read answer < \"$HOME/resume\"; fi;; esac\nexec '{}' \"$@\"\n",
        host("mkdir").display(),
        host("git").display()
    );
    fs::write(&wrapper, script).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let mut select = env.dalo();
    select.args(["mcp", "select", "demo", "--source", &id]);
    let child = std::thread::spawn(move || select.output().unwrap());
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
        env.dalo()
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
    let output = child.join().unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn mcp_inherited_should_cover_identities_include_parent_store_and_normalized_subpath() {
    let env = setup();
    let second = setup();
    assert_ne!(inherited(&env), inherited(&second));
    let root = &env.home();
    let id = inherited(&env);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::create_dir_all(checkout.join("other/servers")).unwrap();
    fs::copy(
        checkout.join("team/servers/demo.toml"),
        checkout.join("other/servers/demo.toml"),
    )
    .unwrap();
    commit(&env, &checkout);
    let config_file = root.join(".dalo/config.toml");
    let config = fs::read_to_string(&config_file).unwrap();
    fs::write(
        &config_file,
        config.replace("subpath = \"team\"", "subpath = \"team/\""),
    )
    .unwrap();
    assert_eq!(id, inherited(&env));
    fs::write(
        &config_file,
        config.replace("subpath = \"team\"", "subpath = \"other\""),
    )
    .unwrap();
    assert_ne!(id, inherited(&env));
}

#[test]
fn native_affiliation_should_survive_a_later_inherited_offer() {
    let env = setup();
    let root = &env.home();
    let definition = "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n";
    fs::write(root.join(".dalo/mcp/local/servers/native.toml"), definition).unwrap();
    ok(&env, &["mcp", "select", "native"]);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    let before = fs::read(&client).unwrap();
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&client).unwrap(), before);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"local\""), "{config}");
    let id = inherited(&env);
    fails(&env, &["mcp", "select", "native", "--source", &id]);
    assert_eq!(fs::read(&client).unwrap(), before);
}

#[test]
fn native_selection_should_be_preserved_when_duplicate_appears_before_first_sync() {
    let env = setup();
    let root = &env.home();
    let definition = "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n";
    fs::write(root.join(".dalo/mcp/local/servers/native.toml"), definition).unwrap();
    ok(&env, &["mcp", "select", "native"]);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = fs::read_to_string(root.join(".codex/config.toml")).unwrap();
    assert!(client.contains("native"), "{client}");
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"local\""), "{config}");
}

#[test]
fn lost_inherited_identity_should_be_able_to_only_be_revoked() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let value = json_ok(&env, &["mcp", "approve", "demo", "--dry-run"]);
    let expected = hash(&value).unwrap();
    ok(&env, &["mcp", "approve", "demo", "--expect", &expected]);
    ok(&env, &["source", "remove", "team"]);
    fails(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fails(
        &env,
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
    env.dalo()
        .args(["mcp", "revoke", "demo"])
        .assert()
        .success();
    let approvals_file = root.join(".dalo/mcp/approvals.toml");
    let approvals = fs::read_to_string(&approvals_file).unwrap();
    // A source id that is not configured is revoked only when
    // `approvals.toml` already holds an entry for it, so a mistyped id never
    // records a permanent marker.
    let unknown = "dalo-000000000000000000000000000";
    for (server, source) in [("demo", unknown), ("other", id.as_str())] {
        let (code, value, _) = json(&env, &["mcp", "revoke", server, "--source", source]);
        assert_ne!(code, 0, "{value:#}");
        assert_eq!(common::error_code(&value), "source_not_found", "{value:#}");
        assert_eq!(fs::read_to_string(&approvals_file).unwrap(), approvals);
    }
    let value = json_ok(&env, &["mcp", "revoke", "demo", "--source", &id]);
    assert_eq!(value["source"], id);
    // The URL is display information of the current registration only.
    assert!(value["url"].is_null(), "{value:#}");
    let approvals = fs::read_to_string(&approvals_file).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("url"), "{approvals}");
}

/// Approves, syncs and revokes the team source of a repository at
/// `<home>/<repo>`; the source id binds the location, so no URL syntax
/// stands in the way.
fn approve_sync_and_revoke_at(repo: &str) {
    let env = setup_at(repo);
    let root = &env.home();
    let id = inherited(&env);
    let url = source(&env, &id)["url"].as_str().unwrap().to_owned();
    assert!(url.contains(repo), "{url}");
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let value = json_ok(
        &env,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    );
    assert_eq!(value["url"], url.as_str(), "{value:#}");
    let expected = hash(&value).expect("approval hash");
    ok(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.starts_with("schema_version = 2\n"), "{approvals}");
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("url"), "{approvals}");
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = root.join(".codex/config.toml");
    assert!(
        fs::read_to_string(&client)
            .unwrap()
            .contains("[mcp_servers.demo]")
    );
    let value = json_ok(&env, &["mcp", "revoke", "demo", "--source", &id]);
    assert_eq!(value["had_approval"], true, "{value:#}");
    assert_eq!(value["url"], url.as_str(), "{value:#}");
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert!(!fs::read_to_string(&client).unwrap().contains("demo"));
}

#[test]
fn a_team_source_at_a_path_with_a_space_should_be_approved_synced_and_revoked() {
    approve_sync_and_revoke_at("team repo");
}

#[test]
fn a_team_source_at_a_path_with_an_at_sign_should_be_approved_synced_and_revoked() {
    approve_sync_and_revoke_at("team@repo");
}

#[test]
fn a_team_source_without_a_url_should_be_refused_as_unavailable() {
    let env = setup();
    let root = &env.home();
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
    let id = inherited(&env);
    let listed = source(&env, &id);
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
        let (code, value, _) = json(&env, &args);
        assert_eq!(code, 4, "{value:#}");
        assert_eq!(common::error_code(&value), "inherited_source_unavailable");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("team source has no URL"),
            "{value:#}"
        );
    }
    // Nothing from it can be selected, approved or revoked: each command
    // names the fixed reason.
    for args in [
        vec!["mcp", "select", "demo", "--source", id.as_str()],
        vec![
            "mcp",
            "approve",
            "demo",
            "--source",
            id.as_str(),
            "--dry-run",
        ],
        vec![
            "mcp",
            "revoke",
            "demo",
            "--source",
            id.as_str(),
            "--dry-run",
        ],
    ] {
        let (code, value, _) = json(&env, &args);
        assert_eq!(code, 4, "{args:?}: {value:#}");
        assert_eq!(common::error_code(&value), "inherited_source_unavailable");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains("team source has no URL"),
            "{value:#}"
        );
    }
    fs::write(
        root.join(".dalo/mcp/local/servers/native.toml"),
        "name = \"native\"\n[transport]\ntype = \"stdio\"\ncommand = \"native\"\n",
    )
    .unwrap();
    ok(&env, &["mcp", "select", "native"]);
    let (code, value, _) = json(&env, &["mcp", "resolve"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["servers"][0]["status"], "resolved", "{value:#}");
    assert!(!root.join(".dalo/mcp/approvals.toml").exists());
    assert!(!root.join(".dalo/mcp/sources").join(&id).exists());
}

#[test]
fn approval_commands_should_follow_inherited_selection_instead_of_native_priority() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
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
    commit(&env, &checkout);
    let repo = root.join("native-repo");
    fs::create_dir_all(repo.join("servers")).unwrap();
    // Same definition/hash deliberately: --expect alone cannot distinguish
    // which source the user intended to authorize.
    let definition = fs::read(checkout.join("team/servers/demo.toml")).unwrap();
    fs::write(repo.join("servers/demo.toml"), definition).unwrap();
    env.dalo()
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
        env.dalo().args(args).assert().failure();
    }
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let value = json_ok(
        &env,
        &[
            "mcp",
            "accept-risk",
            "demo",
            "--reason",
            "reviewed",
            "--dry-run",
        ],
    );
    assert_eq!(value["source"], id);
    let expected = hash(&value).unwrap();
    let risk = json_ok(
        &env,
        &[
            "mcp",
            "accept-risk",
            "demo",
            "--expect",
            &expected,
            "--reason",
            "reviewed",
        ],
    );
    assert_eq!(risk["source"], id);
    ok(&env, &["mcp", "approve", "demo", "--expect", &expected]);
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains("source = \"native\""), "{approvals}");
    let value = json_ok(&env, &["mcp", "revoke", "demo"]);
    assert_eq!(value["source"], id);
}

#[test]
fn approval_commands_and_reselection_should_use_the_latest_native_owner_after_a_collision() {
    let env = setup();
    let root = &env.home();
    let definition =
        "name = \"native\"\n[transport]\ntype = \"http\"\nurl = \"https://example.test/mcp\"\n";
    for (id, priority) in [("first", "10"), ("second", "20")] {
        let dir = root.join(id);
        fs::create_dir_all(dir.join("servers")).unwrap();
        fs::write(dir.join("servers/native.toml"), definition).unwrap();
        env.dalo()
            .args(["mcp", "source", "add"])
            .arg(&dir)
            .args(["--id", id, "--priority", priority])
            .assert()
            .success();
        if id == "first" {
            ok(&env, &["mcp", "select", "native"]);
        }
        ok(&env, &["mcp", "sync", "--harness", "codex"]);
    }
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/native.toml"), definition).unwrap();
    commit(&env, &checkout);

    // Approval commands follow the latest native owner, a directory source
    // that needs no approval, instead of the later inherited offer.
    for operation in ["approve", "revoke"] {
        let (code, value, _) = json(&env, &["mcp", operation, "native", "--dry-run"]);
        assert_ne!(code, 0, "{value:#}");
        assert_eq!(
            common::error_code(&value),
            "approval_not_needed",
            "{value:#}"
        );
    }
    ok(&env, &["mcp", "select", "native"]);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(config.contains("source = \"second\""), "{config}");
}

fn source(env: &TestEnv, id: &str) -> serde_json::Value {
    sources(env)["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|source| source["id"] == id)
        .cloned()
        .unwrap()
}

#[test]
fn a_checkout_moved_off_the_last_seen_commit_should_wait_for_an_explicit_refresh() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(
        checkout.join("team/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"fixed\"\n",
    )
    .unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "source", "refresh", &id]);
    assert_eq!(source(&env, &id)["available"], true);

    git(&env, &checkout, &["reset", "--hard", "HEAD~1"]);
    let moved = source(&env, &id);
    assert_eq!(moved["available"], false);
    assert!(
        moved["provenance"]["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("no longer descends from the commit dalo mcp last saw"),
        "{moved}"
    );
    ok(&env, &["mcp", "source", "refresh", &id, "--dry-run"])
        .stderr(predicates::str::contains("would accept its current HEAD"));
    assert_eq!(source(&env, &id)["available"], false);
    ok(&env, &["mcp", "source", "refresh", &id])
        .stderr(predicates::str::contains("accepts its current HEAD"));
    assert_eq!(source(&env, &id)["available"], true);
}

/// A home with `demo` selected from the team source, its record at a second
/// commit, and the checkout moved back to the first: the source is held.
fn held_home() -> (TestEnv, String) {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let (_, preview, _) = json(&env, &["mcp", "approve", "demo", "--dry-run"]);
    let expected = hash(&preview).expect("approval hash");
    ok(&env, &["mcp", "approve", "demo", "--expect", &expected]);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "second\n").unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = fs::read_to_string(root.join(".codex/config.toml")).unwrap();
    assert!(client.contains("[mcp_servers.demo]"), "{client}");
    git(&env, &checkout, &["reset", "--hard", "HEAD~1"]);
    (env, id)
}

#[test]
fn a_held_source_should_name_source_held_and_its_release_command() {
    let (env, id) = held_home();
    let release = format!("`dalo mcp source refresh {id}`");

    let (code, value, _) = json(&env, &["mcp", "resolve"]);
    assert_eq!(code, 0, "{value:#}");
    let demo = &value["servers"][0];
    assert_eq!(demo["status"], "hold", "{value:#}");
    assert_eq!(demo["reason"], "source_held", "{value:#}");
    let held: Vec<&serde_json::Value> = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|problem| problem["code"] == "source_held")
        .collect();
    assert!(!held.is_empty(), "{value:#}");
    for problem in held {
        let message = problem["message"].as_str().unwrap();
        assert!(message.contains("no longer descends"), "{message}");
        assert!(message.contains(&release), "{message}");
    }
    let resolved = text(&env, &["mcp", "resolve"]);
    assert!(resolved.contains("source_held"), "{resolved}");
    assert!(resolved.contains(&release), "{resolved}");

    let (code, value, _) = json(&env, &["mcp", "status", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#}");
    let entry = &value["harnesses"][0]["entries"][0];
    assert_eq!(entry["name"], "demo", "{value:#}");
    assert_eq!(entry["reason"], "source_held", "{value:#}");
    assert!(
        value["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|notice| notice.as_str().unwrap().contains(&release)),
        "{value:#}"
    );
    let status = text(&env, &["mcp", "status", "--harness", "codex"]);
    assert!(status.contains("(source_held)"), "{status}");
    assert!(status.contains(&release), "{status}");

    let (code, value, _) = json(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(code, 0, "{value:#}");
    let entry = &value["harnesses"][0]["entries"][0];
    assert_eq!(entry["operation"], "held", "{value:#}");
    assert_eq!(entry["reason"], "source_held", "{value:#}");
    let problems = value["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .any(|problem| problem["code"] == "source_held"
                && problem["server"] == "demo"
                && problem["message"].as_str().unwrap().contains(&release)),
        "{value:#}"
    );
    let synced = text(&env, &["mcp", "sync", "--harness", "codex", "--dry-run"]);
    assert!(synced.contains("(source_held)"), "{synced}");
    assert!(synced.contains(&release), "{synced}");

    let (code, value, _) = json(&env, &["mcp", "next"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["action"], "refresh_source", "{value:#}");
    let command = value["command"].as_str().unwrap();
    assert!(command.starts_with("dalo mcp "), "{command}");
    assert!(
        command.ends_with(&format!(" source refresh {id} --dry-run")),
        "{command}"
    );
    assert!(
        value["reason"].as_str().unwrap().contains(&release),
        "{value:#}"
    );
    let next = text(&env, &["mcp", "next"]);
    assert!(
        next.contains(&format!("source refresh {id} --dry-run")),
        "{next}"
    );
    assert!(next.contains(&release), "{next}");

    // A command that needs the held source returns `source_held`.
    for args in [
        vec!["mcp", "select", "demo", "--source", id.as_str()],
        vec!["mcp", "approve", "demo", "--dry-run"],
        vec![
            "mcp",
            "approve",
            "demo",
            "--source",
            id.as_str(),
            "--dry-run",
        ],
        vec!["mcp", "accept-risk", "demo", "--reason", "r", "--dry-run"],
    ] {
        let (code, value, _) = json(&env, &args);
        assert_eq!(code, 3, "{args:?}: {value:#}");
        assert_eq!(common::error_code(&value), "source_held", "{args:?}");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&release),
            "{value:#}"
        );
    }
    // `revoke` of the approved server still works: `approvals.toml` lists it.
    let value = json_ok(&env, &["mcp", "revoke", "demo", "--dry-run"]);
    assert_eq!(value["had_approval"], true, "{value:#}");

    ok(&env, &["mcp", "source", "refresh", &id]);
    let (_, value, _) = json(&env, &["mcp", "resolve"]);
    assert_ne!(value["servers"][0]["reason"], "source_held");
}

#[test]
fn a_held_source_without_a_selection_should_be_named_and_its_approval_can_be_revoked() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    // Approved without `select`: no selection names the source.
    let (_, preview, _) = json(&env, &["mcp", "approve", "demo", "--dry-run"]);
    let expected = hash(&preview).expect("approval hash");
    ok(&env, &["mcp", "approve", "demo", "--expect", &expected]);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("README.md"), "second\n").unwrap();
    commit(&env, &checkout);
    ok(&env, &["mcp", "source", "refresh", &id]);
    git(&env, &checkout, &["reset", "--hard", "HEAD~1"]);
    assert_eq!(source(&env, &id)["available"], false);
    let config = fs::read_to_string(root.join(".dalo/mcp/config.toml")).unwrap();
    assert!(!config.contains("demo"), "{config}");

    let release = format!("`dalo mcp source refresh {id}`");
    for args in [
        vec!["mcp", "approve", "demo", "--dry-run"],
        vec!["mcp", "approve", "demo", "--expect", expected.as_str()],
        vec!["mcp", "accept-risk", "demo", "--reason", "r", "--dry-run"],
    ] {
        let (code, value, _) = json(&env, &args);
        assert_eq!(code, 3, "{args:?}: {value:#}");
        assert_eq!(common::error_code(&value), "source_held", "{args:?}");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&release),
            "{value:#}"
        );
    }
    // A server nothing approved or synced is still not offered.
    let (code, value, _) = json(&env, &["mcp", "approve", "other", "--dry-run"]);
    assert_ne!(code, 0, "{value:#}");
    assert_eq!(
        common::error_code(&value),
        "approval_not_needed",
        "{value:#}"
    );

    // Revoking the existing approval stays possible.
    let value = json_ok(&env, &["mcp", "revoke", "demo", "--dry-run"]);
    assert_eq!(value["source"], id, "{value:#}");
    assert_eq!(value["had_approval"], true, "{value:#}");
    let value = json_ok(&env, &["mcp", "revoke", "demo"]);
    assert_eq!(value["had_approval"], true, "{value:#}");
    let approvals = fs::read_to_string(root.join(".dalo/mcp/approvals.toml")).unwrap();
    assert!(approvals.contains(&id), "{approvals}");
    assert!(!approvals.contains(&expected), "{approvals}");
}

#[test]
fn a_corrupt_record_should_hold_the_source_until_a_refresh_rewrites_it() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    ok(&env, &["mcp", "source", "refresh", &id]);
    let record = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    let shown = record.display().to_string();
    fs::write(&record, "not json").unwrap();

    let listed = source(&env, &id);
    assert_eq!(listed["available"], false, "{listed:#}");
    let (_, value, _) = json(&env, &["mcp", "next"]);
    assert_eq!(value["action"], "refresh_source", "{value:#}");
    assert!(
        value["reason"].as_str().unwrap().contains(&shown),
        "{value:#}"
    );
    let (_, value, _) = json(&env, &["mcp", "resolve"]);
    assert_eq!(value["servers"][0]["reason"], "source_held");
    // `sync` keeps holding it and leaves the record alone.
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(fs::read(&record).unwrap(), b"not json");

    // An availability error wins over the corrupt record; nothing is
    // written.
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/demo.toml"), "dirty").unwrap();
    let (code, value, _) = json(&env, &["mcp", "source", "refresh", &id]);
    assert_eq!(code, 4, "{value:#}");
    assert_eq!(common::error_code(&value), "inherited_source_unavailable");
    assert_eq!(fs::read(&record).unwrap(), b"not json");
    git(&env, &checkout, &["checkout", "--", "."]);

    let (code, value, err) = json(&env, &["mcp", "source", "refresh", &id, "--dry-run"]);
    assert_eq!(code, 0, "{value:#} {err}");
    let warnings = value["problems"].to_string();
    assert!(err.is_empty(), "{err}");
    assert!(
        warnings.contains(&shown) && warnings.contains("would rewrite"),
        "{value:#}"
    );
    assert_eq!(fs::read(&record).unwrap(), b"not json");

    let (code, value, err) = json(&env, &["mcp", "source", "refresh", &id]);
    assert_eq!(code, 0, "{value:#} {err}");
    let warnings = value["problems"].to_string();
    assert!(err.is_empty(), "{err}");
    assert!(
        warnings.contains(&shown) && warnings.contains("rewrites"),
        "{value:#}"
    );
    let rewritten: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert!(rewritten["commit"].as_str().unwrap().len() >= 40);
    assert_eq!(source(&env, &id)["available"], true);
}

#[test]
fn a_first_publish_with_an_invalid_definition_still_should_anchor_the_hold() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    let checkout = root.join(".dalo/sources/team/checkout");
    fs::write(checkout.join("team/servers/broken.toml"), "name = ").unwrap();
    commit(&env, &checkout);
    let record = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    assert!(!record.exists());
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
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
    git(&env, &checkout, &["add", "."]);
    git(
        &env,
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
    let listed = source(&env, &id);
    assert_eq!(listed["available"], false, "{listed:#}");
    assert!(
        listed["provenance"]["unavailable_reason"]
            .as_str()
            .unwrap()
            .contains("no longer descends"),
        "{listed:#}"
    );
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&record).unwrap()).unwrap(),
        first
    );
}
