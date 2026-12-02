use super::common;

use std::fs;

use common::{CANARY, TestEnv, snapshot};
use serde_json::{Value, json};

const CLEAR: &str = "name = \"clear\"\n[transport]\ntype = \"http\"\nurl = \"http://homeassistant/private-path\"\nallow_insecure_http = true\n[auth]\ntype = \"none\"\n";

fn ready() -> TestEnv {
    let env = TestEnv::new();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let env = env.with_path(&[claude, codex]);
    env.init();
    fs::write(env.codex_config(), "").unwrap();
    env
}

fn ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, stderr) = env.json(args);
    assert_eq!(code, 0, "{args:?}: {value:#} {stderr}");
    assert!(!value.to_string().contains(CANARY));
    assert!(!stderr.contains(CANARY));
    value
}

fn warnings_survive_sync(env: &TestEnv) {
    ok(env, &["sync", "--harness", "codex"]);
    let before = snapshot(&env.default_store());
    let status = ok(env, &["status"]);
    assert!(
        status["data"]["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|notice| notice.as_str().unwrap().contains("insecure-http"))
    );
    let doctor = ok(env, &["doctor"]);
    assert!(
        doctor["data"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["check"] == "insecure-http"
                && check["severity"] == "warn"
                && check["server"] == "clear")
    );
    for command in ["status", "doctor"] {
        let (code, text, stderr) = env.text(&[command]);
        assert_eq!(code, 0, "{text} {stderr}");
        assert!(text.contains("insecure-http") && text.contains("cleartext"));
        assert!(!text.contains("private-path"));
        assert!(!text.contains(CANARY) && !stderr.contains(CANARY));
    }
    assert!(!status.to_string().contains("private-path"));
    assert!(!doctor.to_string().contains("private-path"));
    assert_eq!(snapshot(&env.default_store()), before);
}

#[test]
fn directory_cleartext_warning_is_nonfatal_and_opt_out_holds_owned_entry() {
    for replacement in ["", "allow_insecure_http = false\n"] {
        let env = ready();
        env.write_local("clear", CLEAR);
        ok(&env, &["select", "clear", "--harness", "codex"]);
        warnings_survive_sync(&env);
        let native = fs::read(env.codex_config()).unwrap();
        env.write_local(
            "clear",
            &CLEAR.replace("allow_insecure_http = true\n", replacement),
        );
        let sync = ok(&env, &["sync", "--harness", "codex"]);
        let entry = &sync["data"]["harnesses"][0]["entries"][0];
        assert_eq!(entry["operation"], "held");
        assert_eq!(entry["reason"], "invalid-winner");
        assert_eq!(fs::read(env.codex_config()).unwrap(), native);
        ok(&env, &["unselect", "clear"]);
        ok(&env, &["sync", "--harness", "codex"]);
        assert!(
            !fs::read_to_string(env.codex_config())
                .unwrap()
                .contains("mcp_servers.clear")
        );
    }
}

#[test]
fn approved_git_cleartext_warning_remains_after_risk_acceptance_and_sync() {
    let env = TestEnv::new().with_git();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let git = env.git_bin();
    let env = env.with_path(&[claude, codex, git]);
    env.init();
    fs::write(env.codex_config(), "").unwrap();
    let remote = env.remote("team");
    remote.write("servers/clear.toml", CLEAR);
    remote.commit("cleartext definition");
    ok(&env, &["source", "add-git", &remote.url(), "--id", "team"]);
    ok(&env, &["select", "clear", "--harness", "codex"]);
    let resolved = ok(&env, &["resolve"]);
    let server = &resolved["data"]["servers"][0];
    assert_eq!(server["status"], "hold");
    let hash = server["definition_hash"].as_str().unwrap();
    let (code, blocked, _) = env.json(&["approve", "clear", "--expect", hash]);
    assert_eq!(code, 1);
    assert_eq!(blocked["data"]["blocked"], "risk-not-accepted");
    ok(
        &env,
        &[
            "accept-risk",
            "clear",
            "--reason",
            "isolated test fixture",
            "--expect",
            hash,
        ],
    );
    let accepted = ok(&env, &["resolve"]);
    assert_eq!(accepted["data"]["servers"][0]["status"], "hold");
    ok(&env, &["approve", "clear", "--expect", hash]);
    warnings_survive_sync(&env);
}

#[test]
fn adopt_opt_in_is_explicit_and_present_in_preview_and_apply_reports() {
    let env = ready();
    fs::write(
        env.codex_config(),
        "[mcp_servers.clear]\nurl = \"http://homeassistant/private-path\"\n",
    )
    .unwrap();
    let before = snapshot(&env.default_store());
    let (code, refused, _) = env.json(&["adopt", "codex:user:clear"]);
    assert_eq!(code, 1);
    assert!(
        refused["data"]["servers"][0]["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|refusal| refusal["reason"] == "url-scheme")
    );
    let args = ["adopt", "codex:user:clear", "--allow-insecure-http"];
    let preview = ok(&env, &args);
    let candidate = &preview["data"]["servers"][0];
    assert_eq!(candidate["definition"]["allow_insecure_http"], true);
    assert!(candidate["notices"].to_string().contains("cleartext"));
    assert!(!preview.to_string().contains("private-path"));
    assert_eq!(snapshot(&env.default_store()), before);
    let (code, text, _) = env.text(&args);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("allow_insecure_http=true") && text.contains("cleartext"));
    let hash = candidate["entries"][0]["display_hash"].as_str().unwrap();
    let binding = format!("codex:user:clear={hash}");
    let applied = ok(
        &env,
        &[
            "adopt",
            "codex:user:clear",
            "--allow-insecure-http",
            "--apply",
            "--expect",
            &binding,
        ],
    );
    assert_eq!(
        applied["data"]["servers"][0]["definition"]["allow_insecure_http"],
        true
    );
    assert!(
        applied["data"]["servers"][0]["notices"]
            .to_string()
            .contains("cleartext")
    );
    assert!(
        fs::read_to_string(env.default_store().join("local/servers/clear.toml"))
            .unwrap()
            .contains("allow_insecure_http = true")
    );
    let native: toml_edit::DocumentMut = fs::read_to_string(env.codex_config())
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        native["mcp_servers"]["clear"]
            .get("allow_insecure_http")
            .is_none()
    );
    assert_eq!(
        native["mcp_servers"]["clear"]["url"].as_str(),
        Some("http://homeassistant/private-path")
    );
    assert_eq!(
        applied["data"]["servers"][0]["entries"][0]["changed"],
        json!([])
    );
}

#[test]
fn insecure_http_adoption_refusal_preserves_unmanaged_entries_and_store() {
    let env = ready();
    fs::write(
        env.codex_config(),
        "[mcp_servers.clear]\nurl = \"http://homeassistant/private-path\"\n[mcp_servers.unmanaged]\nurl = \"https://unmanaged.example.test/mcp\"\n",
    )
    .unwrap();
    let before_config = fs::read(env.codex_config()).unwrap();
    let before_store = snapshot(&env.default_store());

    let (code, refused, stderr) = env.json(&["adopt", "codex:user:clear"]);
    assert_eq!(code, 1, "{refused:#} {stderr}");
    assert!(
        refused["data"]["servers"][0]["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|refusal| refusal["reason"] == "url-scheme")
    );
    assert_eq!(fs::read(env.codex_config()).unwrap(), before_config);
    assert_eq!(snapshot(&env.default_store()), before_store);
}

#[test]
fn approved_git_cleartext_change_needs_new_approval_then_revoke_removes_entry() {
    let env = TestEnv::new().with_git();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let git = env.git_bin();
    let env = env.with_path(&[claude, codex, git]);
    env.init();
    fs::write(env.codex_config(), "").unwrap();
    let remote = env.remote("team");
    remote.write("servers/clear.toml", CLEAR);
    remote.commit("cleartext definition");
    ok(&env, &["source", "add-git", &remote.url(), "--id", "team"]);
    ok(&env, &["select", "clear", "--harness", "codex"]);

    let resolved = ok(&env, &["resolve"]);
    let hash = resolved["data"]["servers"][0]["definition_hash"]
        .as_str()
        .unwrap();
    ok(
        &env,
        &[
            "accept-risk",
            "clear",
            "--reason",
            "isolated test fixture",
            "--expect",
            hash,
        ],
    );
    ok(&env, &["approve", "clear", "--expect", hash]);
    ok(&env, &["sync", "--harness", "codex"]);
    let synced = fs::read(env.codex_config()).unwrap();

    remote.write(
        "servers/clear.toml",
        CLEAR.replace("private-path", "changed-path"),
    );
    remote.commit("change cleartext definition");
    ok(&env, &["source", "refresh", "team"]);
    let changed = ok(&env, &["resolve"]);
    assert_eq!(changed["data"]["servers"][0]["status"], "hold");
    assert_eq!(changed["data"]["servers"][0]["reason"], "pending-approval");
    let sync = ok(&env, &["sync", "--harness", "codex"]);
    assert_eq!(
        sync["data"]["harnesses"][0]["entries"][0]["operation"],
        "held"
    );
    assert_eq!(fs::read(env.codex_config()).unwrap(), synced);

    ok(&env, &["revoke", "clear"]);
    let sync = ok(&env, &["sync", "--harness", "codex"]);
    assert_eq!(
        sync["data"]["harnesses"][0]["entries"][0]["operation"],
        "remove"
    );
    assert!(
        !fs::read_to_string(env.codex_config())
            .unwrap()
            .contains("mcp_servers.clear")
    );
}

#[test]
fn text_apply_reports_cleartext_and_does_not_opt_in_unrelated_candidates() {
    let env = ready();
    fs::write(env.codex_config(), "[mcp_servers.clear]\nurl = \"http://homeassistant/private-path\"\n[mcp_servers.secure]\nurl = \"https://example.test/private-path\"\n").unwrap();
    let preview = ok(
        &env,
        &[
            "adopt",
            "codex:user:clear",
            "codex:user:secure",
            "--allow-insecure-http",
        ],
    );
    let mut bindings = Vec::new();
    for candidate in preview["data"]["servers"].as_array().unwrap() {
        assert_eq!(
            candidate["definition"]["allow_insecure_http"],
            candidate["name"] == "clear"
        );
        let entry = &candidate["entries"][0];
        bindings.push(format!(
            "--expect={}={}",
            entry["entry"].as_str().unwrap(),
            entry["display_hash"].as_str().unwrap()
        ));
    }
    let mut args = vec![
        "adopt",
        "codex:user:clear",
        "codex:user:secure",
        "--allow-insecure-http",
        "--apply",
    ];
    args.extend(bindings.iter().map(String::as_str));
    let (code, text, stderr) = env.text(&args);
    assert_eq!(code, 0, "{text} {stderr}");
    assert!(text.contains("allow_insecure_http=true"));
    assert!(text.contains("insecure-http") && text.contains("cleartext"));
    assert!(!text.contains("private-path") && !text.contains(CANARY));
    assert!(
        !fs::read_to_string(env.default_store().join("local/servers/secure.toml"))
            .unwrap()
            .contains("allow_insecure_http")
    );
    assert_eq!(env.text(&["status", "--allow-insecure-http"]).0, 2);
}
