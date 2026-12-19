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
        .args(["--path", "team"])
        .assert()
        .success();
    ok(&env, &["mcp", "init"]);
    env
}
/// [`setup`] before `dalo mcp init`.
fn setup_without_mcp() -> TestEnv {
    let env = setup();
    fs::remove_dir_all(env.home().join(".dalo/mcp")).unwrap();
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
    assert_eq!(listed["kind"], "git");
    assert_eq!(listed["commit"], listed["provenance"]["commit"]);
    assert!(listed["commit"].as_str().is_some());
    assert!(listed["provenance"]["unavailable_reason"].is_null());
    fs::write(
        root.join(".dalo/sources/team/checkout/team/servers/demo.toml"),
        "dirty",
    )
    .unwrap();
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
    commit(&env, &root.join(".dalo/sources/team/checkout"));
    assert_eq!(listed_source()["available"], true);
    let (_, resolved, _) = json(&env, &["mcp", "resolve"]);
    assert!(
        resolved.to_string().contains("invalid_winner"),
        "{resolved:#}"
    );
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
    // A team source registered under the hashed ID of the lost identity is
    // a new identity: its own ID never redirects the lost one.
    env.dalo()
        .args(["source", "add", &id])
        .arg(root.join("repo"))
        .args(["--path", "team"])
        .assert()
        .success();
    let alias = inherited(&env);
    assert_ne!(alias, id);
    let value = json_ok(&env, &["mcp", "revoke", "demo", "--source", &id]);
    assert_eq!(value["source"], id);
    assert!(
        !fs::read_to_string(&approvals_file)
            .unwrap()
            .contains(&alias),
        "{value:#}"
    );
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
    // `second` is added later with the winning (lower) priority.
    for (id, priority) in [("first", "20"), ("second", "10")] {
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
fn sync_should_use_the_current_team_checkout_after_a_reset() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    let checkout = root.join(".dalo/sources/team/checkout");
    let base = source(&env, &id)["commit"].clone();

    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let (_, preview, _) = json(&env, &["mcp", "approve", "demo", "--dry-run"]);
    let expected = hash(&preview).expect("approval hash");
    ok(&env, &["mcp", "approve", "demo", "--expect", &expected]);
    fs::write(checkout.join("README.md"), "second\n").unwrap();
    commit(&env, &checkout);
    assert_ne!(source(&env, &id)["commit"], base);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);

    git(&env, &checkout, &["reset", "--hard", "HEAD~1"]);
    // A snapshot left by an earlier beta must not gate a valid checkout.
    let legacy = root
        .join(".dalo/mcp/sources")
        .join(&id)
        .join("inherited.json");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, "obsolete snapshot").unwrap();

    assert_eq!(source(&env, &id)["commit"], base);
    assert_eq!(source(&env, &id)["available"], true);
    ok(&env, &["mcp", "sync", "--harness", "codex"]);
    let client = fs::read_to_string(root.join(".codex/config.toml")).unwrap();
    assert!(client.contains("[mcp_servers.demo]"), "{client}");
    assert_eq!(fs::read_to_string(legacy).unwrap(), "obsolete snapshot");
}

/// A held update of an approved team definition keeps core `next` and
/// `status` from reporting everything synced.
#[test]
fn core_next_should_point_at_mcp_next_while_a_team_definition_update_is_held() {
    let env = setup();
    let root = &env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let expected = hash(&json_ok(
        &env,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    ))
    .expect("approval hash");
    ok(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--provider", "codex"]);
    sync_core_skills(&env);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "synced", "{next:#}");

    change_team_definition(&env);
    ok(&env, &["sync"]);

    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "needs_attention", "{next:#}");
    assert_eq!(next["command"], "dalo mcp next", "{next:#}");
    assert!(
        next["message"].as_str().unwrap().starts_with("MCP: "),
        "{next:#}"
    );
    let status = env.dalo().arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(status.contains("  next: dalo mcp next\n"), "{status}");
    assert!(!status.contains("--store"), "{status}");
}

/// Core skills: one local skill linked into one target, synced.
fn sync_core_skills(env: &TestEnv) {
    let root = env.home();
    let skill = root.join(".dalo/local/skills/notes");
    fs::create_dir_all(&skill).unwrap();
    fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Notes.\n---\n# Notes\n",
    )
    .unwrap();
    env.dalo()
        .args(["target", "link", "generic"])
        .arg(root.join("skills"))
        .assert()
        .success();
    ok(env, &["sync"]);
}

/// Commits a changed `demo` definition to the team repository.
fn change_team_definition(env: &TestEnv) {
    let repo = env.home().join("repo");
    fs::write(
        repo.join("team/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"changed\"\n",
    )
    .unwrap();
    commit(env, &repo);
}

/// A server selected only for a named target keeps core `next` from
/// reporting everything synced, and the command names that target.
#[test]
fn core_next_should_inspect_named_targets() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    let work = root.join("work-codex");
    fs::create_dir_all(&work).unwrap();
    env.dalo()
        .args([
            "mcp",
            "target",
            "add",
            "work",
            "--harness",
            "codex",
            "--config-dir",
        ])
        .arg(&work)
        .assert()
        .success();
    ok(
        &env,
        &["mcp", "select", "demo", "--source", &id, "--target", "work"],
    );
    sync_core_skills(&env);
    let held = |env: &TestEnv| {
        let next = json_ok(env, &["next"]);
        assert_eq!(next["state"], "needs_attention", "{next:#}");
        assert_eq!(next["command"], "dalo mcp next --target work", "{next:#}");
        assert!(
            next["message"].as_str().unwrap().starts_with("MCP: "),
            "{next:#}"
        );
        let targeted = json_ok(env, &["mcp", "next", "--target", "work"]);
        assert_eq!(
            targeted["targets"][0]["data"]["action"], "approve",
            "{targeted:#}"
        );
    };
    // A pending approval.
    held(&env);

    let preview = json_ok(
        &env,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    );
    let expected = hash(&preview).expect("approval hash");
    ok(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    ok(&env, &["mcp", "sync", "--target", "work"]);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "synced", "{next:#}");

    // A later definition change, held for a new approval.
    change_team_definition(&env);
    ok(&env, &["sync"]);
    held(&env);
    let status = env.dalo().arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        status.contains("  next: dalo mcp next --target work\n"),
        "{status}"
    );

    // A project manifest beside the selected store does not make the
    // suggestion a `--project` command, which `dalo mcp` refuses.
    fs::write(root.join("dalo-project.toml"), "schema_version = 1\n").unwrap();
    let other = root.join("other-store");
    let output = env
        .dalo()
        .env("DALO_STORE", &other)
        .args(["--global", "next", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let next: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let command = next["command"].as_str().unwrap();
    assert_eq!(command, "dalo --global mcp next --target work", "{next:#}");
    let words = command.split(' ').skip(1).collect::<Vec<_>>();
    env.dalo()
        .env("DALO_STORE", &other)
        .args(&words)
        .assert()
        .success();
}

/// Held team selections at a default and a named target: only `next
/// --all-targets` inspects both, so `status` suggests it rather than a
/// default-only `next` that finds nothing to do.
#[test]
fn core_status_should_suggest_all_targets_when_held_selections_span_targets() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    let work = root.join("work-codex");
    fs::create_dir_all(&work).unwrap();
    env.dalo()
        .args([
            "mcp",
            "target",
            "add",
            "work",
            "--harness",
            "codex",
            "--config-dir",
        ])
        .arg(&work)
        .assert()
        .success();
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    ok(
        &env,
        &["mcp", "select", "demo", "--source", &id, "--target", "work"],
    );
    let expected = hash(&json_ok(
        &env,
        &["mcp", "approve", "demo", "--source", &id, "--dry-run"],
    ))
    .expect("approval hash");
    ok(
        &env,
        &[
            "mcp", "approve", "demo", "--source", &id, "--expect", &expected,
        ],
    );
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--provider", "codex"]);
    sync_core_skills(&env);
    // Only the named target waits for a sync.
    let defaults = json_ok(&env, &["mcp", "next"]);
    assert_eq!(defaults["action"], "none", "{defaults:#}");

    let status = env.dalo().arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        status.contains("  next: dalo mcp next --all-targets\n"),
        "{status}"
    );
    let all = json_ok(&env, &["mcp", "next", "--all-targets"]);
    assert!(
        all["targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|target| target["target"] == "work" && target["data"]["action"] == "sync"),
        "{all:#}"
    );
}

/// A store path with a newline and an escape sequence cannot forge `next:`
/// lines: the text leaves the command out, the JSON keeps it raw.
#[test]
fn next_should_not_print_a_command_for_an_unprintable_store_path() {
    let env = setup_without_mcp();
    let store = env.home().join("store\n\u{1b}[2Knext: forged");
    let store = store.to_str().unwrap();
    ok(&env, &["--store", store, "init"]);
    ok(&env, &["--store", store, "mcp", "init"]);
    fs::write(
        Path::new(store).join("mcp/local/servers/demo.toml"),
        "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"demo\"\n",
    )
    .unwrap();
    for command in [&["next"][..], &["mcp", "next"][..]] {
        let output = env
            .dalo()
            .args(["--store", store])
            .args(command)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{command:?}: {output:?}");
        assert!(!stdout.contains("\nnext: forged"), "{command:?}: {stdout}");
        assert!(!stdout.contains('\u{1b}'), "{command:?}: {stdout}");
        assert!(
            stdout.contains("(no copyable command for this store path)"),
            "{command:?}: {stdout}"
        );
        let value = json_ok(&env, &[&["--store", store][..], command].concat());
        assert!(
            value["command"].as_str().unwrap().contains(store),
            "{command:?}: {value:#}"
        );
    }
}

/// An `mcp/` subtree redirected outside the Dalo store is refused by
/// `dalo mcp`, so core `next` does not inspect it either.
#[test]
fn core_next_should_not_inspect_a_redirected_mcp_store() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    sync_core_skills(&env);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "needs_attention", "{next:#}");

    let outside = root.join("outside-mcp");
    fs::rename(root.join(".dalo/mcp"), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".dalo/mcp")).unwrap();
    let (code, value, _) = json(&env, &["mcp", "next"]);
    assert_ne!(code, 0, "{value:#}");
    assert_eq!(
        common::error_code(&value),
        "mcp_store_redirected",
        "{value:#}"
    );
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "synced", "{next:#}");
    assert!(next["command"].is_null(), "{next:#}");
}

/// With `DALO_STORE` naming another store, a bare `dalo mcp` would act on
/// that store, so commands suggested for `~/.dalo` keep `--global`.
#[test]
fn suggested_commands_should_keep_the_store_when_dalo_store_points_elsewhere() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let approve = format!("dalo --global mcp approve demo --source {id} --dry-run");
    let other = root.join("other-store");
    let home_store = root.join(".dalo");
    let explicit = [
        vec!["--global".to_owned()],
        vec![
            "--store".to_owned(),
            home_store.to_string_lossy().into_owned(),
        ],
        vec!["--store".to_owned(), "~/.dalo".to_owned()],
    ];
    for flags in &explicit {
        for command in [&["mcp", "next"][..], &["status"][..]] {
            let output = env
                .dalo()
                .env("DALO_STORE", &other)
                .args(flags)
                .args(command)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{flags:?} {command:?}: {output:?}");
            assert!(stdout.contains(&approve), "{flags:?} {command:?}: {stdout}");
        }
    }
    // `DALO_STORE` naming the standard store changes nothing.
    let output = env
        .dalo()
        .env("DALO_STORE", &home_store)
        .args(["mcp", "next"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&format!(
            "next: dalo mcp approve demo --source {id} --dry-run\n"
        )),
        "{stdout}"
    );
}

/// The ID of the Dalo team source names its inherited source wherever a
/// source is typed; the hashed ID stays the binding and the commands Dalo
/// suggests keep it.
#[test]
fn the_team_source_id_should_name_its_inherited_source() {
    let env = setup();
    let id = inherited(&env);
    let typo = env
        .dalo()
        .args(["mcp", "select", "demo", "--source", "taem"])
        .output()
        .unwrap();
    assert!(!typo.status.success());
    let stderr = String::from_utf8_lossy(&typo.stderr);
    assert!(stderr.contains("(did you mean `team`?)"), "{stderr}");

    ok(&env, &["mcp", "select", "demo", "--source", "team"]);
    let resolved = json_ok(&env, &["mcp", "resolve"]);
    assert_eq!(
        resolved["servers"][0]["source"],
        id.as_str(),
        "{resolved:#}"
    );
    let preview = json_ok(
        &env,
        &["mcp", "approve", "demo", "--source", "team", "--dry-run"],
    );
    assert!(hash(&preview).is_some(), "{preview:#}");
    let all = json_ok(&env, &["mcp", "select", "--all-from", "team", "--dry-run"]);
    assert_eq!(all["source"], id.as_str(), "{all:#}");

    // The default store needs no `--store`; prose names the team source.
    let next = env.dalo().args(["mcp", "next"]).output().unwrap();
    let next = String::from_utf8_lossy(&next.stdout);
    assert!(
        next.contains(&format!(
            "next: dalo mcp approve demo --source {id} --dry-run\n"
        )),
        "{next}"
    );
    assert!(next.contains(&format!("`team` ({}…)", &id[..9])), "{next}");
    let resolve = env.dalo().args(["mcp", "resolve"]).output().unwrap();
    let resolve = String::from_utf8_lossy(&resolve.stdout);
    assert!(
        resolve.contains(&format!("\tsource=team ({}…)\t", &id[..9])),
        "{resolve}"
    );
    let list = env.dalo().args(["mcp", "source", "list"]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(
        list.contains("  Dalo team source `team`, subpath `team`; `--source team` also names it"),
        "{list}"
    );
    assert!(list.contains("\t~/.dalo/sources/team"), "{list}");
}

/// A directory source of the team source's own ID shadows the alias: a
/// typo of an approval source, which only a team source can be, suggests
/// nothing rather than `team`, which names the directory source.
#[test]
fn a_shadowed_team_source_id_should_not_be_suggested() {
    let env = setup();
    inherited(&env);
    let repo = env.home().join("native-repo");
    fs::create_dir_all(repo.join("servers")).unwrap();
    env.dalo()
        .args(["mcp", "source", "add"])
        .arg(&repo)
        .args(["--id", "team", "--priority", "99"])
        .assert()
        .success();
    let typo = env
        .dalo()
        .args(["mcp", "approve", "demo", "--source", "taem", "--dry-run"])
        .output()
        .unwrap();
    assert!(!typo.status.success());
    let stderr = String::from_utf8_lossy(&typo.stderr);
    assert!(stderr.contains("taem"), "{stderr}");
    assert!(!stderr.contains("did you mean `team`"), "{stderr}");
}

/// Before `dalo mcp init`, core status names the team source that ships
/// definitions, from file names alone: no Git, no definition read.
#[test]
fn core_status_should_mention_team_definitions_before_mcp_init() {
    let env = setup_without_mcp();
    let status = env.dalo().arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        status.contains(
            "mcp:\n  not set up; team source team has 1 MCP server definition\n  next: dalo mcp init\n"
        ),
        "{status}"
    );
    let value = json_ok(&env, &["status"]);
    assert_eq!(
        value["mcp_team_offers"],
        serde_json::json!([{"source": "team", "definitions": 1}]),
        "{value:#}"
    );
    assert!(value.get("mcp").is_none(), "{value:#}");
    // A project manifest beside the selected store does not make the
    // suggestion a `--project` command, which `dalo mcp` refuses.
    fs::write(env.home().join("dalo-project.toml"), "schema_version = 1\n").unwrap();
    let status = env
        .dalo()
        .env("DALO_STORE", env.home().join("other-store"))
        .args(["--global", "status"])
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        status.contains("  next: dalo --global mcp init\n"),
        "{status}"
    );
    fs::remove_file(env.home().join("dalo-project.toml")).unwrap();
    ok(&env, &["mcp", "init"]);
    let value = json_ok(&env, &["status"]);
    assert!(value.get("mcp_team_offers").is_none(), "{value:#}");
}

/// The offer scan resolves the scoped root as core Dalo does: a subpath
/// that leaves the checkout through a symlinked directory offers nothing.
#[test]
fn core_status_should_not_count_definitions_behind_an_escaping_subpath() {
    let env = setup_without_mcp();
    let root = env.home();
    let scoped = root.join(".dalo/sources/team/checkout/team");
    let outside = root.join("outside-team");
    fs::rename(&scoped, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, &scoped).unwrap();
    assert!(outside.join("servers/demo.toml").is_file());
    let value = json_ok(&env, &["status"]);
    assert!(value.get("mcp_team_offers").is_none(), "{value:#}");
}

/// A hand-edited team source ID cannot forge lines of the status text.
#[test]
fn core_status_should_escape_a_hand_edited_team_source_id() {
    let env = setup_without_mcp();
    let config = env.home().join(".dalo/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("id = \"team\""), "{text}");
    fs::write(
        &config,
        text.replace("id = \"team\"", "id = \"team\\nnext: dalo evil\\u001b[2K\""),
    )
    .unwrap();
    let status = env.dalo().arg("status").output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(!status.contains("\nnext: dalo evil"), "{status}");
    assert!(!status.contains('\u{1b}'), "{status}");
    assert!(
        status.contains("team source team\\nnext: dalo evil\\u{1b}[2K has 1"),
        "{status}"
    );
}

/// Adds the named Codex target `work` at `<home>/<dir>`.
fn add_work_target(env: &TestEnv, dir: &str) -> std::path::PathBuf {
    let work = env.home().join(dir);
    fs::create_dir_all(&work).unwrap();
    env.dalo()
        .args([
            "mcp",
            "target",
            "add",
            "work",
            "--harness",
            "codex",
            "--config-dir",
        ])
        .arg(&work)
        .assert()
        .success();
    work
}

/// Approves the team's `demo`.
fn approve_demo(env: &TestEnv, id: &str) {
    let expected = hash(&json_ok(
        env,
        &["mcp", "approve", "demo", "--source", id, "--dry-run"],
    ))
    .expect("approval hash");
    ok(
        env,
        &[
            "mcp", "approve", "demo", "--source", id, "--expect", &expected,
        ],
    );
}

/// Every string in a JSON document.
fn strings(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(text) => vec![text.clone()],
        serde_json::Value::Array(items) => items.iter().flat_map(strings).collect(),
        serde_json::Value::Object(fields) => fields.values().flat_map(strings).collect(),
        _ => Vec::new(),
    }
}

/// `demo` managed at the default Codex profile and at the named target
/// `work`: drift at `work` makes `doctor` and `uninstall` of `work`
/// suggest commands for `work`, never ones that act on the default
/// profile, and with the store flag the user needs.
#[test]
fn recovery_commands_should_name_the_target_and_the_store() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    let work = add_work_target(&env, "work-codex");
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    ok(
        &env,
        &["mcp", "select", "demo", "--source", &id, "--target", "work"],
    );
    approve_demo(&env, &id);
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--provider", "codex"]);
    ok(&env, &["mcp", "sync", "--target", "work"]);
    let file = work.join("config.toml");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"example\""), "{text}");
    fs::write(&file, text.replace("\"example\"", "\"tampered\"")).unwrap();

    let doctor = strings(&json(&env, &["mcp", "doctor", "--target", "work"]).1);
    for command in [
        "`dalo mcp sync --provider codex --take-over demo --target work`",
        "`dalo mcp unmanage demo --provider codex --target work`",
    ] {
        assert!(
            doctor.iter().any(|text| text.contains(command)),
            "{command}: {doctor:#?}"
        );
    }
    let uninstall = strings(&json(&env, &["mcp", "uninstall", "--target", "work"]).1);
    assert!(
        uninstall.iter().any(|text| text
            .contains("`dalo mcp unmanage demo --provider codex --target work` to keep it")),
        "{uninstall:#?}"
    );
    // A store `DALO_STORE` does not select keeps its flag.
    let other = root.join("other-store");
    let output = env
        .dalo()
        .env("DALO_STORE", &other)
        .args(["--global", "mcp", "doctor", "--target", "work"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("`dalo --global mcp unmanage demo --provider codex --target work`"),
        "{stdout}"
    );

    // The suggested command lets go of `work` only.
    ok(
        &env,
        &[
            "mcp",
            "unmanage",
            "demo",
            "--provider",
            "codex",
            "--target",
            "work",
        ],
    );
    let status = json_ok(&env, &["mcp", "status", "--provider", "codex"]);
    assert!(
        strings(&status).iter().any(|text| text == "managed"),
        "{status:#}"
    );
    let doctor = strings(&json(&env, &["mcp", "doctor", "--target", "work"]).1);
    assert!(
        !doctor
            .iter()
            .any(|text| text.contains("`demo` was changed outside")),
        "{doctor:#?}"
    );
}

/// A named target's configuration directory with a newline cannot forge a
/// `next:` line in the per-target header.
#[test]
fn a_target_header_should_escape_its_configuration_path() {
    let env = setup();
    add_work_target(&env, "work\nnext: forged");
    for command in [
        &["mcp", "next", "--target", "work"][..],
        &["mcp", "next", "--all-targets"][..],
        &["mcp", "target", "list"][..],
    ] {
        let output = env.dalo().args(command).output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{command:?}: {output:?}");
        assert!(!stdout.contains("\nnext: forged"), "{command:?}: {stdout}");
        assert!(
            stdout.contains("work\\nnext: forged"),
            "{command:?}: {stdout}"
        );
    }
}

/// A default Codex profile Dalo MCP does not use, with a broken
/// `config.toml`, does not hold up core `next`: it points at the named
/// target that waits, and once that is synced, at nothing, also after
/// another team source arrives.
#[test]
fn core_next_should_skip_an_unused_broken_default_profile() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    add_work_target(&env, "work-codex");
    fs::create_dir_all(root.join(".codex")).unwrap();
    fs::write(root.join(".codex/config.toml"), "[[[ not toml\n").unwrap();
    ok(
        &env,
        &["mcp", "select", "demo", "--source", &id, "--target", "work"],
    );
    sync_core_skills(&env);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["command"], "dalo mcp next --target work", "{next:#}");

    approve_demo(&env, &id);
    ok(&env, &["mcp", "sync", "--target", "work"]);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "synced", "{next:#}");

    let other = root.join("other-repo");
    fs::create_dir_all(other.join("servers")).unwrap();
    fs::write(
        other.join("servers/extra.toml"),
        "name = \"extra\"\n[transport]\ntype = \"stdio\"\ncommand = \"extra\"\n",
    )
    .unwrap();
    git(&env, &other, &["init"]);
    commit(&env, &other);
    env.dalo()
        .args(["source", "add", "other"])
        .arg(&other)
        .assert()
        .success();
    ok(&env, &["sync"]);
    let next = json_ok(&env, &["next"]);
    assert_eq!(next["state"], "synced", "{next:#}");
}

/// A team source ID that starts with a dash is advertised in the form
/// the parser accepts, `--source=<id>`.
#[test]
fn a_dash_prefixed_team_source_id_should_be_advertised_attached() {
    let env = setup();
    let config = env.home().join(".dalo/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("id = \"team\""), "{text}");
    fs::write(&config, text.replace("id = \"team\"", "id = \"-ops\"")).unwrap();
    let list = env.dalo().args(["mcp", "source", "list"]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(list.contains("; `--source=-ops` also names it"), "{list}");
    ok(
        &env,
        &["mcp", "select", "demo", "--source=-ops", "--dry-run"],
    );
}

/// A team source registered as `local` (the core local source renamed)
/// is not advertised as `--source local`, which names MCP's built-in
/// directory; the listing gives the inherited ID instead, which selects it.
#[test]
fn a_team_source_named_local_should_be_advertised_by_its_inherited_id() {
    let env = setup();
    let config = env.home().join(".dalo/config.toml");
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("id = \"team\""), "{text}");
    let text = text
        .replace("id = \"local\"", "id = \"personal\"")
        .replace("id = \"team\"", "id = \"local\"");
    fs::write(&config, text).unwrap();
    let id = inherited(&env);
    let list = env.dalo().args(["mcp", "source", "list"]).output().unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(list.contains("  Dalo team source `local`"), "{list}");
    assert!(!list.contains("`--source local`"), "{list}");
    let advertised = format!("; `--source {id}` names it");
    assert!(list.contains(&advertised), "{list}");
    // `--source local` names the built-in directory, which does not offer
    // `demo`; the advertised form selects the team definition.
    let (code, local, _) = json(
        &env,
        &["mcp", "select", "demo", "--source", "local", "--dry-run"],
    );
    assert_eq!(code, 1, "{local:#}");
    assert_eq!(local["error"]["reason"], "server_not_offered", "{local:#}");
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    let resolved = json_ok(&env, &["mcp", "resolve"]);
    assert_eq!(
        resolved["servers"][0]["source"],
        id.as_str(),
        "{resolved:#}"
    );
}

/// `demo` managed at the default Codex profile and at `work`, drifted and
/// no longer selected at `work`: `sync --target work` suggests the
/// take-over and the `unmanage` of `work`, never an `unmanage` that lets
/// go of the default profile, and with the store flag the user needs.
#[test]
fn sync_notices_should_name_the_target_and_the_store() {
    let env = setup();
    let root = env.home();
    let id = inherited(&env);
    let work = add_work_target(&env, "work-codex");
    ok(&env, &["mcp", "select", "demo", "--source", &id]);
    ok(
        &env,
        &["mcp", "select", "demo", "--source", &id, "--target", "work"],
    );
    approve_demo(&env, &id);
    fs::create_dir_all(root.join(".codex")).unwrap();
    ok(&env, &["mcp", "sync", "--provider", "codex"]);
    ok(&env, &["mcp", "sync", "--target", "work"]);
    let file = work.join("config.toml");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("\"example\"", "\"tampered\"")).unwrap();
    ok(&env, &["mcp", "unselect", "demo", "--target", "work"]);

    let sync = strings(&json(&env, &["mcp", "sync", "--target", "work", "--dry-run"]).1);
    let notice = sync
        .iter()
        .find(|text| text.contains("no longer selected"))
        .unwrap_or_else(|| panic!("{sync:#?}"));
    assert_eq!(
        notice,
        "changed outside dalo mcp and no longer selected; run `dalo mcp sync --provider codex --take-over demo --target work` to remove it; `dalo mcp unmanage demo --provider codex --target work` keeps it"
    );
    let other = root.join("other-store");
    let output = env
        .dalo()
        .env("DALO_STORE", &other)
        .args(["--global", "mcp", "sync", "--target", "work", "--dry-run"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout
            .contains("`dalo --global mcp unmanage demo --provider codex --target work` keeps it"),
        "{stdout}"
    );
}

/// An MCP store-level failure (a corrupt `approvals.toml`) with nothing
/// selected or managed yet holds core `next` as it holds `status` and
/// `dalo mcp next`: it is not a target's, so no target filter hides it.
#[test]
fn core_next_should_report_a_corrupt_mcp_store_without_selections() {
    let env = setup();
    fs::write(
        env.home().join(".dalo/mcp/approvals.toml"),
        "[[[ not toml\n",
    )
    .unwrap();
    sync_core_skills(&env);
    let (code, _, _) = json(&env, &["mcp", "next"]);
    assert_eq!(code, 1);
    let next = json_ok(&env, &["next"]);
    assert_ne!(next["state"], "synced", "{next:#}");
    assert_eq!(next["command"], "dalo mcp next", "{next:#}");
}
