//! CLI regression coverage for Dalo MCP.
//! Internal hook tests and obsolete V1 compatibility are outside this CLI suite.

use crate::common::{TestEnv, snapshot};
use crate::common::{codex_config as config, select_codex, state};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::path::PathBuf;
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp/fixtures");

const NEW: &str = "name = \"demo-new\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n\
                   args = [\"-y\", \"pkg@1\"]\n[env]\nTOKEN_VAR = { forward = true }\n";

const GITHUB: &str = "name = \"github\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n\
                      [env]\nLOG_LEVEL = { value = \"info\" }\n";

const APPROVE_WARNING: &str = "`approve`: Codex calls these tools without asking for approval.";

fn fixture(name: &str) -> String {
    fs::read_to_string(format!("{FIXTURES}/codex/{name}")).expect("read fixture")
}

/// An initialized environment without a `codex` binary on `PATH`.
fn setup() -> TestEnv {
    let env = TestEnv::new().without_codex();
    env.init();
    env
}

fn write_config(env: &TestEnv, text: &str) {
    fs::create_dir_all(env.codex_home()).unwrap();
    fs::write(env.codex_config(), text).unwrap();
}

fn sync_json(env: &TestEnv, args: &[&str]) -> (i32, Value, String) {
    let mut all = vec!["sync"];
    all.extend_from_slice(args);
    env.json(&all)
}

fn harness(value: &Value) -> &Value {
    &value["harnesses"][0]
}

fn entry<'a>(value: &'a Value, name: &str) -> &'a Value {
    harness(value)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry `{name}` in {value:#}"))
}

fn op(value: &Value, name: &str) -> String {
    entry(value, name)["operation"].as_str().unwrap().to_owned()
}

/// `original` followed by the separator dalo-mcp inserts before appended
/// entries.
fn with_separator(original: &str) -> String {
    let eol = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = original.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    if !out.is_empty() && !out.ends_with(&format!("{eol}{eol}")) {
        out.push_str(eol);
    }
    out
}

#[test]
fn every_fixture_should_keep_all_bytes_outside_the_managed_subtree() {
    for name in [
        "comments.toml",
        "crlf.toml",
        "no-trailing-newline.toml",
        "last-table.toml",
        "subtables.toml",
        "foreign-canaries.toml",
    ] {
        let env = setup();
        let original = fixture(name);
        write_config(&env, &original);
        env.write_local("demo-new", NEW);
        select_codex(&env, "demo-new");
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{name}: {value:#}");
        assert_eq!(op(&value, "demo-new"), "add", "{name}");
        let added = config(&env);
        let prefix = with_separator(&original);
        assert!(added.starts_with(&prefix), "{name}: {added:?}");
        let eol = if original.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let expected_entry =
            "[mcp_servers.demo-new]\ncommand = \"npx\"\nargs = [\"-y\", \"pkg@1\"]\n\
                              env_vars = [\"TOKEN_VAR\"]\n"
                .replace('\n', eol);
        assert_eq!(&added[prefix.len()..], expected_entry, "{name}");

        // A second sync right after the first plans only Unchanged.
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0);
        assert_eq!(op(&value, "demo-new"), "unchanged", "{name}");
        assert_eq!(config(&env), added);

        env.cmd().args(["unselect", "demo-new"]).assert().success();
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0);
        assert_eq!(op(&value, "demo-new"), "remove", "{name}");
        assert_eq!(config(&env), prefix, "{name}");
        assert!(!state(&env).contains("demo-new"));
    }
}

#[test]
fn an_update_in_the_middle_should_keep_comments_and_neighbours() {
    let env = setup();
    let original = fixture("comments.toml");
    write_config(&env, &original);
    env.write_local("github", GITHUB);
    select_codex(&env, "github");

    // The hand-written `github` entry is a collision: reported, untouched.
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "sync_blocked");
    assert_eq!(op(&value, "github"), "collision");
    assert_eq!(entry(&value, "github")["hash"], Value::Null);
    assert_eq!(config(&env), original);
    assert!(!state(&env).contains("github"));

    // The take-over accepts it and updates it in the same run.
    let (code, value, _) = sync_json(&env, &["--take-over", "github"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "github"), "update");
    assert!(
        entry(&value, "github")["notice"]
            .as_str()
            .unwrap()
            .contains("taken over")
    );
    let updated = config(&env);
    let header = original.find("[mcp_servers.github]").unwrap();
    let next = original
        .find("\n# Comment above the next foreign table.")
        .unwrap();
    assert_eq!(&updated[..header], &original[..header]);
    assert!(updated.ends_with(&original[next..]));
    assert_eq!(
        &updated[header..updated.len() - (original.len() - next)],
        "[mcp_servers.github]\ncommand = \"npx\"\n\n[mcp_servers.github.env]\nLOG_LEVEL = \"info\"\n"
    );

    // Remove keeps the comment above the header.
    env.cmd().args(["unselect", "github"]).assert().success();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "remove");
    let removed = config(&env);
    assert_eq!(
        removed,
        format!("{}{}", &original[..header], &original[next..])
    );
    assert!(removed.contains("# Comment directly above a header dalo-mcp will manage"));
}

#[test]
fn drift_should_be_reported_and_never_modified_until_taken_over() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    assert_eq!(sync_json(&env, &[]).0, 0);
    let state_before = state(&env);
    let edited = config(&env).replace("command = \"npx\"", "command = \"edited\"");
    fs::write(env.codex_config(), &edited).unwrap();
    // A definition change does not override drift either.
    env.write_local("github", &GITHUB.replace("info", "debug"));
    for _ in 0..2 {
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 1);
        assert_eq!(op(&value, "github"), "drift");
        assert_eq!(entry(&value, "github")["outcome"], "blocked");
        assert!(
            entry(&value, "github")["notice"]
                .as_str()
                .unwrap()
                .contains("--take-over github")
        );
        assert_eq!(config(&env), edited);
        assert_eq!(state(&env), state_before);
    }
    let (code, value, _) = sync_json(&env, &["--take-over", "github"]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "update");
    assert!(config(&env).contains("LOG_LEVEL = \"debug\""));
    assert!(config(&env).contains("command = \"npx\""));
    assert_eq!(op(&sync_json(&env, &[]).1, "github"), "unchanged");
}

#[test]
fn an_identical_collision_should_be_taken_over_without_a_write() {
    let env = setup();
    let text = "[mcp_servers.github]\ncommand = \"npx\"\n\n[mcp_servers.github.env]\nLOG_LEVEL = \"info\"\n";
    // The same content in another style is identical too.
    let inline =
        "[mcp_servers.github]\nargs = []\ncommand = \"npx\"\nenv = { LOG_LEVEL = \"info\" }\n";
    for existing in [text, inline] {
        let env_case = setup();
        write_config(&env_case, existing);
        env_case.write_local("github", GITHUB);
        select_codex(&env_case, "github");
        let (code, value, _) = sync_json(&env_case, &[]);
        assert_eq!(code, 1);
        assert_eq!(op(&value, "github"), "identical_collision");
        assert_eq!(entry(&value, "github")["hash"], Value::Null);
        let (code, value, _) = sync_json(&env_case, &["--take-over", "github"]);
        assert_eq!(code, 0, "{value:#}");
        assert_eq!(op(&value, "github"), "unchanged");
        assert_eq!(entry(&value, "github")["outcome"], "recorded");
        assert_eq!(config(&env_case), existing);
        assert!(state(&env_case).contains("name = \"github\""));
    }
    drop(env);
}

#[test]
fn sync_codex_should_cover_update_changes_the_sent_hash_and_a_definition_only_change_refreshes() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    let first = state(&env);
    env.write_local("github", &GITHUB.replace("info", "debug"));
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "update");
    assert_eq!(entry(&value, "github")["outcome"], "applied");
    let second = state(&env);
    assert_ne!(first, second);
    assert!(config(&env).contains("LOG_LEVEL = \"debug\""));
    // A description change alters only the definition hash.
    env.write_local(
        "github",
        &GITHUB
            .replace("info", "debug")
            .replace("[transport]", "description = \"GitHub\"\n[transport]"),
    );
    let before = config(&env);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "unchanged");
    assert_eq!(entry(&value, "github")["outcome"], "recorded");
    assert_eq!(config(&env), before);
    assert_ne!(state(&env), second);
}

#[test]
fn vanished_entries_should_be_re_added_with_a_notice() {
    let env = setup();
    write_config(&env, "model = \"o3\"\n");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    fs::write(env.codex_config(), "model = \"o3\"\n").unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "vanished");
    assert_eq!(entry(&value, "github")["outcome"], "applied");
    let notice = entry(&value, "github")["notice"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(notice.contains("removed outside dalo mcp"), "{notice}");
    assert!(
        notice.contains("dalo mcp unmanage github --provider codex"),
        "{notice}"
    );
    assert!(config(&env).contains("[mcp_servers.github]"));
    assert_eq!(op(&sync_json(&env, &[]).1, "github"), "unchanged");
}

#[test]
fn held_servers_should_keep_their_entries_and_resolve_agrees() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    let written = config(&env);
    // An invalid Codex override invalidates the whole definition.
    env.write_local("github", &format!("{GITHUB}[harness.codex]\nknob = 1\n"));
    let (code, value, _) = env.json(&["resolve"]);
    assert_eq!(code, 0);
    let server = &value["servers"][0];
    assert_eq!(server["status"], "hold");
    assert_eq!(server["reason"], "invalid_winner");
    let problem = value["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|problem| problem["code"] == "invalid_winner")
        .unwrap();
    assert_eq!(problem["rule"], "override_key");
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "held");
    assert_eq!(entry(&value, "github")["reason"], "invalid_winner");
    assert_eq!(entry(&value, "github")["outcome"], "kept");
    assert!(
        value["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["code"] == "invalid_winner")
    );
    assert_eq!(config(&env), written);

    // A recorded, still-selected server that no source offers is held too.
    fs::remove_file(env.default_store().join("local/servers/github.toml")).unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "held");
    assert_eq!(entry(&value, "github")["reason"], "not_offered");
    assert_eq!(config(&env), written);

    // A held server without a record plans nothing.
    select_codex(&env, "nothing");
    let (_, value, _) = sync_json(&env, &[]);
    assert_eq!(harness(&value)["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn orphaned_records_should_be_dropped() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    fs::write(env.codex_config(), "").unwrap();
    env.cmd().args(["unselect", "github"]).assert().success();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "github"), "orphaned");
    assert_eq!(entry(&value, "github")["outcome"], "recorded");
    assert!(!state(&env).contains("github"));
    assert_eq!(config(&env), "");
}

#[test]
fn a_changed_codex_home_should_be_a_location_change_until_relocate() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    let old = config(&env);
    let other = env.root().join("codex-other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("config.toml"), "").unwrap();
    let run = |args: &[&str]| {
        let output = env
            .cmd()
            .env("CODEX_HOME", &other)
            .arg("--json")
            .arg("sync")
            .args(args)
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.code().unwrap(), value)
    };
    let (code, value) = run(&[]);
    assert_eq!(code, 1);
    assert_eq!(harness(&value)["status"], "location_changed");
    assert_eq!(op(&value, "github"), "location_changed");
    assert_eq!(fs::read_to_string(other.join("config.toml")).unwrap(), "");
    let (code, value) = run(&["--relocate"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "github"), "vanished");
    let notices = harness(&value)["notices"].as_array().unwrap();
    assert!(
        notices
            .iter()
            .any(|n| n.as_str().unwrap().contains("still contains"))
    );
    assert!(
        fs::read_to_string(other.join("config.toml"))
            .unwrap()
            .contains("[mcp_servers.github]")
    );
    // The old file is never edited.
    assert_eq!(config(&env), old);
    let other_text = other.to_string_lossy();
    assert!(state(&env).contains(other_text.as_ref()));
}

#[test]
fn unsupported_styles_and_roots_should_be_left_untouched() {
    for root in ["inline-root.toml", "dotted-root.toml"] {
        let env = setup();
        let original = fixture(root);
        write_config(&env, &original);
        env.write_local("github", GITHUB);
        select_codex(&env, "github");
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 1, "{root}");
        assert_eq!(harness(&value)["status"], "unsupported");
        assert_eq!(crate::common::error_code(&value), "sync_blocked");
        assert_eq!(config(&env), original);
    }
    // An owned entry turned into an inline table.
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    let inline = "[mcp_servers]\ngithub = { command = \"npx\", args = [], env = { LOG_LEVEL = \"info\" } }\n";
    fs::write(env.codex_config(), inline).unwrap();
    assert_eq!(op(&sync_json(&env, &[]).1, "github"), "unchanged");
    env.write_local("github", &GITHUB.replace("info", "debug"));
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(op(&value, "github"), "unsupported");
    assert_eq!(config(&env), inline);
}

#[test]
fn invalid_configs_should_abort_with_exit_3_and_never_echo_the_line() {
    let env = setup();
    let original = fixture("invalid.toml");
    write_config(&env, &original);
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    let (code, value, stderr) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "harness_config_invalid");
    assert_eq!(harness(&value)["status"], "failed");
    assert!(
        harness(&value)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("line")
    );
    let text = format!("{value}{stderr}");
    assert!(!text.contains("CANARY"), "{text}");
    assert_eq!(config(&env), original);
    let (code, stdout, stderr) = env.text(&["sync"]);
    assert_eq!(code, 1);
    assert!(stderr.starts_with("error: "), "{stderr}");
    assert!(!stderr.contains("[harness_config_invalid]"), "{stderr}");
    assert!(!format!("{stdout}{stderr}").contains("CANARY"));
    // Non-UTF-8 and non-regular files.
    fs::write(env.codex_config(), b"\xff\xfe").unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert!(
        harness(&value)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not UTF-8")
    );
    fs::remove_file(env.codex_config()).unwrap();
    fs::create_dir(env.codex_config()).unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert!(
        harness(&value)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not a regular file")
    );
}

#[test]
fn rendering_should_cover_every_auth_form_and_never_write_secret_values() {
    let env = setup();
    write_config(&env, "");
    let definitions = [
        (
            "stdio-all",
            "name = \"stdio-all\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"pkg\"]\n\
             [env]\nGITHUB_TOKEN = { forward = true }\nAPI_VAR = { forward = true }\nLOG_LEVEL = { value = \"info\" }\n\
             [harness.codex]\ncwd = \"/srv/app\"\nstartup_timeout_sec = 20\nenabled_tools = [\"search\"]\n",
            "[mcp_servers.stdio-all]\ncommand = \"npx\"\nargs = [\"-y\", \"pkg\"]\nenv_vars = [\"API_VAR\", \"GITHUB_TOKEN\"]\n\
             cwd = \"/srv/app\"\nstartup_timeout_sec = 20\nenabled_tools = [\"search\"]\n\n\
             [mcp_servers.stdio-all.env]\nLOG_LEVEL = \"info\"\n",
        ),
        (
            "bearer",
            "name = \"bearer\"\n[transport]\ntype = \"http\"\nurl = \"https://b.example/mcp\"\n\
             [auth]\ntype = \"bearer_env\"\nvar = \"B_TOKEN\"\noauth_supported = true\n",
            "[mcp_servers.bearer]\nurl = \"https://b.example/mcp\"\nbearer_token_env_var = \"B_TOKEN\"\n",
        ),
        (
            "header",
            "name = \"header\"\n[transport]\ntype = \"http\"\nurl = \"https://h.example/mcp\"\n\
             [auth]\ntype = \"header_env\"\nheader = \"X-Api-Key\"\nvar = \"H_KEY\"\n",
            "[mcp_servers.header]\nurl = \"https://h.example/mcp\"\n\n[mcp_servers.header.env_http_headers]\nX-Api-Key = \"H_KEY\"\n",
        ),
        (
            "oauth",
            "name = \"oauth\"\n[transport]\ntype = \"http\"\nurl = \"https://o.example/mcp\"\n\
             [auth]\ntype = \"oauth\"\nclient_id = \"dalo-mcp-client\"\nscopes = [\"write\", \"read\"]\nclient_secret_env = \"O_SECRET\"\n",
            "[mcp_servers.oauth]\nurl = \"https://o.example/mcp\"\nscopes = [\"read\", \"write\"]\n\n[mcp_servers.oauth.oauth]\nclient_id = \"dalo-mcp-client\"\n",
        ),
        (
            "open",
            "name = \"open\"\n[transport]\ntype = \"http\"\nurl = \"https://n.example/mcp\"\n[auth]\ntype = \"none\"\n",
            "[mcp_servers.open]\nurl = \"https://n.example/mcp\"\n",
        ),
    ];
    for (name, definition, _) in &definitions {
        env.write_local(name, definition);
        select_codex(&env, name);
    }
    let output = env
        .cmd()
        .env("GITHUB_TOKEN", "CANARY_PROCESS_ENV_SECRET")
        .env("O_SECRET", "CANARY_PROCESS_CLIENT_SECRET")
        .args(["--json", "sync"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let written = config(&env);
    for (name, _, expected) in &definitions {
        assert!(written.contains(expected), "{name}:\n{written}");
    }
    assert!(!written.contains("CANARY"));
    assert!(!written.contains("auth ="));
    let gaps = |name: &str| -> Vec<String> {
        entry(&value, name)["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gap| {
                assert_eq!(gap["severity"], "note");
                gap["field"].as_str().unwrap().to_owned()
            })
            .collect()
    };
    assert_eq!(gaps("open"), ["auth"]);
    assert_eq!(gaps("bearer"), ["auth.oauth_supported"]);
    assert_eq!(gaps("oauth"), ["auth.client_secret_env"]);
    assert!(gaps("stdio-all").is_empty());

    // The manual step: a hand-entered client secret is preserved, never
    // hashed (no drift) and kept on Update; the gap disappears.
    let with_secret = written.replace(
        "client_id = \"dalo-mcp-client\"\n",
        "client_id = \"dalo-mcp-client\"\nclient_secret = \"CANARY_HAND_ENTERED_SECRET\"\n",
    );
    fs::write(env.codex_config(), &with_secret).unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "oauth"), "unchanged");
    assert!(gaps_of(&value, "oauth").is_empty());
    env.write_local(
        "oauth",
        &definitions[3]
            .1
            .replace("[\"write\", \"read\"]", "[\"read\"]"),
    );
    let (code, value, stderr) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert_eq!(op(&value, "oauth"), "update");
    let updated = config(&env);
    assert!(updated.contains(
        "[mcp_servers.oauth]\nurl = \"https://o.example/mcp\"\nscopes = [\"read\"]\n\n\
         [mcp_servers.oauth.oauth]\nclient_id = \"dalo-mcp-client\"\nclient_secret = \"CANARY_HAND_ENTERED_SECRET\"\n"
    ));
    assert!(!format!("{value}{stderr}{}", state(&env)).contains("CANARY"));
}

/// Codex's own load rules for `oauth` keys (verified against Codex
/// 0.165.0): it refuses its whole configuration when an `oauth` table sits on
/// a stdio entry, or when `oauth.client_secret` has no `oauth.client_id`.
fn assert_codex_accepts_oauth(text: &str) {
    let document: toml_edit::DocumentMut = text.parse().expect("valid TOML");
    let Some(servers) = document.get("mcp_servers").and_then(|s| s.as_table()) else {
        return;
    };
    for (name, entry) in servers {
        let Some(oauth) = entry.get("oauth") else {
            continue;
        };
        assert!(
            entry.get("command").is_none(),
            "{name}: oauth on stdio\n{text}"
        );
        if oauth.get("client_secret").is_some() {
            assert!(
                oauth.get("client_id").is_some(),
                "{name}: secret without id\n{text}"
            );
        }
    }
}

#[test]
fn an_update_should_remove_preserved_keys_that_no_longer_fit() {
    const SECRET: &str = "CANARY_STALE_CLIENT_SECRET";
    const OAUTH: &str = "name = \"x\"\n[transport]\ntype = \"http\"\nurl = \"https://x.example/mcp\"\n\
                         [auth]\ntype = \"oauth\"\nclient_id = \"cid\"\n";
    let http = |auth: &str| {
        format!(
            "name = \"x\"\n[transport]\ntype = \"http\"\nurl = \"https://x.example/mcp\"\n{auth}"
        )
    };
    let cases: [(&str, String, &[&str]); 6] = [
        (
            "stdio",
            "name = \"x\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n".to_owned(),
            &[
                "oauth.callback_port",
                "oauth.callback_url",
                "oauth.client_secret",
            ],
        ),
        (
            "bearer",
            http("[auth]\ntype = \"bearer_env\"\nvar = \"X_TOKEN\"\n"),
            &[
                "oauth.callback_port",
                "oauth.callback_url",
                "oauth.client_secret",
            ],
        ),
        (
            "header",
            http("[auth]\ntype = \"header_env\"\nheader = \"X-Key\"\nvar = \"X_KEY\"\n"),
            &[
                "oauth.callback_port",
                "oauth.callback_url",
                "oauth.client_secret",
            ],
        ),
        (
            "no-client-id",
            http("[auth]\ntype = \"oauth\"\nscopes = [\"read\"]\n"),
            &["oauth.client_secret"],
        ),
        (
            "compatible",
            http("[auth]\ntype = \"oauth\"\nclient_id = \"cid\"\nscopes = [\"read\"]\n"),
            &[],
        ),
        // The secret was entered for another server: never sent to the new
        // URL; the callback fields stay.
        (
            "moved",
            OAUTH.replace("https://x.example/mcp", "https://other.example/mcp"),
            &["oauth.client_secret"],
        ),
    ];
    for (case, definition, dropped) in cases {
        let env = setup();
        write_config(&env, "");
        env.write_local("x", OAUTH);
        select_codex(&env, "x");
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{case}: {value:#}");
        // The hand-entered local OAuth client fields.
        let local = config(&env).replace(
            "client_id = \"cid\"\n",
            &format!(
                "client_id = \"cid\"\nclient_secret = \"{SECRET}\"\n\
                 callback_url = \"http://127.0.0.1:5555/cb\"\ncallback_port = 5555\n"
            ),
        );
        assert!(local.contains(SECRET), "{case}");
        write_config(&env, &local);

        env.write_local("x", &definition);
        let (code, value, stderr) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{case}: {value:#}");
        assert_eq!(op(&value, "x"), "update", "{case}");
        let written = config(&env);
        assert_codex_accepts_oauth(&written);
        let notes: Vec<String> = gaps_of(&value, "x")
            .iter()
            .filter(|gap| gap["field"].as_str().unwrap().starts_with("oauth."))
            .map(|gap| {
                assert_eq!(gap["severity"], "note", "{case}");
                let field = gap["field"].as_str().unwrap().to_owned();
                let why = if case == "moved" {
                    "url or oauth.client_id changed; enter the client secret again for the new server"
                } else {
                    "no longer used by this definition"
                };
                assert_eq!(gap["reason"], format!("{field} removed: {why}"), "{case}");
                field
            })
            .collect();
        assert_eq!(notes, dropped, "{case}");
        for key in ["client_secret", "callback_url", "callback_port"] {
            let gone = dropped.contains(&format!("oauth.{key}").as_str());
            assert_eq!(
                !written.contains(&format!("{key} = ")),
                gone,
                "{case}: {key}\n{written}"
            );
        }
        // The secret value is never shown or recorded, kept or not.
        assert!(
            !format!("{value}{stderr}{}", state(&env)).contains(SECRET),
            "{case}"
        );
        assert!(!format!("{value}{stderr}").contains("127.0.0.1"), "{case}");

        // The read-back verification recorded what is on disk: the next run
        // sees no drift and reports no removal again.
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{case}: {value:#}");
        assert_eq!(op(&value, "x"), "unchanged", "{case}");
        assert!(
            gaps_of(&value, "x")
                .iter()
                .all(|gap| !gap["field"].as_str().unwrap().starts_with("oauth.")),
            "{case}"
        );
        assert_eq!(config(&env), written, "{case}");
    }
}

fn gaps_of(value: &Value, name: &str) -> Vec<Value> {
    entry(value, name)["gaps"].as_array().unwrap().clone()
}

#[test]
fn codex_absent_should_create_nothing() {
    for env in [
        TestEnv::new().without_codex(),
        TestEnv::new().without_codex().without_codex_home(),
    ] {
        env.init();
        env.write_local("github", GITHUB);
        select_codex(&env, "github");
        let before = snapshot(env.root());
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{value:#}");
        assert_eq!(harness(&value)["status"], "not_present");
        assert_eq!(harness(&value)["notices"][0], "harness not present");
        assert!(!env.codex_config().exists());
        let after = snapshot(env.root());
        // V2 initialization already created state.toml; an absent harness changes nothing.
        assert_eq!(before, after);
        let (_, text, _) = env.text(&["sync"]);
        assert!(text.contains("not_present"), "{text}");
    }
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_present_binary_without_a_file_should_create_it_with_safe_modes() {
    let env = TestEnv::new();
    let bin = env.fake_codex_dir();
    let env = env.with_path(&[bin]);
    env.init();
    fs::remove_dir(env.codex_home()).unwrap();
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0);
    assert_eq!(entry(&value, "github")["outcome"], "planned");
    assert!(!env.codex_home().exists());
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(harness(&value)["created"], true);
    assert_eq!(mode(&env.codex_config()), 0o600);
    assert_eq!(mode(&env.codex_home()), 0o700);
    // `sync` never runs `codex`.
    assert!(!env.codex_home().join("fake-codex.log").exists());
}

#[test]
fn symlinks_and_modes_should_be_preserved() {
    use std::os::unix::fs::PermissionsExt;
    let env = setup();
    let dotfiles = env.root().join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    let target = dotfiles.join("codex.toml");
    fs::write(&target, "model = \"o3\"\n").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    fs::create_dir_all(env.codex_home()).unwrap();
    std::os::unix::fs::symlink(&target, env.codex_config()).unwrap();
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        fs::symlink_metadata(env.codex_config())
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::read_to_string(&target)
            .unwrap()
            .contains("[mcp_servers.github]")
    );
    assert_eq!(mode(&target), 0o640);
    // The recorded path is the link, not its target.
    let link = env.codex_config();
    assert!(state(&env).contains(&format!("file = \"{}\"", link.display())));
    // Retargeting the dotfile link is not a location change.
    let moved = dotfiles.join("moved.toml");
    fs::write(&moved, fs::read(&target).unwrap()).unwrap();
    fs::set_permissions(&moved, fs::metadata(&target).unwrap().permissions()).unwrap();
    fs::remove_file(env.codex_config()).unwrap();
    std::os::unix::fs::symlink(&moved, env.codex_config()).unwrap();
    assert_eq!(op(&sync_json(&env, &[]).1, "github"), "unchanged");
}

#[test]
fn dry_runs_should_leave_every_file_byte_identical() {
    let env = setup();
    write_config(&env, &fixture("comments.toml"));
    env.write_local("github", GITHUB);
    env.write_local("demo-new", NEW);
    select_codex(&env, "github");
    select_codex(&env, "demo-new");
    let before = snapshot(env.root());
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 1);
    assert_eq!(value["dry_run"], true);
    assert_eq!(entry(&value, "demo-new")["outcome"], "planned");
    let (_, text, _) = env.text(&["--dry-run", "sync", "--take-over", "github"]);
    // The unpinned `npx` of the local definitions adds audit warnings below.
    assert!(
        text.contains("Dry run: nothing was written.\nproblems:\n  audit_finding: "),
        "{text}"
    );
    assert_eq!(snapshot(env.root()), before);
    // With a record in place, `unmanage --dry-run` only reports.
    sync_json(&env, &["--take-over", "github"]);
    let before = snapshot(env.root());
    let (code, value, _) = env.json(&["--dry-run", "unmanage", "github"]);
    assert_eq!(code, 0);
    assert_eq!(value["dry_run"], true);
    let (_, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(op(&value, "github"), "unchanged");
    assert_eq!(snapshot(env.root()), before);
}

#[test]
fn unmanage_should_drop_records_and_harnesses() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    env.write_local("demo-new", NEW);
    env.cmd().args(["select", "github"]).assert().success();
    select_codex(&env, "demo-new");
    sync_json(&env, &[]);
    let written = config(&env);

    let (code, value, _) = env.json(&["unmanage", "github"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(value["harnesses"], serde_json::json!(["codex"]));
    assert_eq!(
        value["selection"],
        serde_json::json!(["antigravity", "claude"])
    );
    assert_eq!(value["converted_from_all"], true);
    assert_eq!(value["selection_removed"], false);
    let config_text = fs::read_to_string(env.default_store().join("config.toml")).unwrap();
    let saved: toml::Value = toml::from_str(&config_text).unwrap();
    let selected = saved["selections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|selection| selection["server"].as_str() == Some("github"))
        .unwrap();
    assert_eq!(
        selected["targets"].as_array().unwrap(),
        &[
            toml::Value::from("default-antigravity"),
            toml::Value::from("default-claude"),
        ]
    );

    let (code, stdout, _) = env.text(&["unmanage", "demo-new", "--harness", "codex"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("was removed"), "{stdout}");
    let config_text = fs::read_to_string(env.default_store().join("config.toml")).unwrap();
    assert!(!config_text.contains("demo-new"));
    assert!(!state(&env).contains("[[records]]"));
    // The entries are left as they are, and the next sync reports nothing.
    assert_eq!(config(&env), written);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    assert!(harness(&value)["entries"].as_array().unwrap().is_empty());
    assert_eq!(config(&env), written);

    let (code, value, _) = env.json(&["unmanage", "github"]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "not_managed");
    // `claude` has an adapter now; without a record it is not managed there.
    let (code, value, _) = env.json(&["unmanage", "github", "--harness", "claude"]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "not_managed");
    let (code, value, _) = sync_json(&env, &["--harness", "claude"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(harness(&value)["harness"], "claude");
    assert_eq!(harness(&value)["status"], "not_present");
    let output = env
        .cmd()
        .args(["sync", "--harness", "cursor"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn sync_should_never_calls_codex_and_never_print_its_output() {
    let env = TestEnv::new();
    let bin = env.fake_codex_dir();
    let env = env.with_path(&[bin]);
    env.init();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    let (code, value, stderr) = sync_json(&env, &[]);
    assert_eq!(code, 0);
    let (_, text, text_err) = env.text(&["sync"]);
    assert!(!env.codex_home().join("fake-codex.log").exists());
    assert!(!format!("{value}{stderr}{text}{text_err}").contains("CANARY"));
}

#[test]
fn the_fake_codex_should_refuse_to_run_outside_a_test_root() {
    let env = TestEnv::new();
    let fake = env.fake_codex_dir().join("codex");
    let unmarked = tempfile::tempdir().unwrap();
    fs::create_dir_all(unmarked.path().join("codex")).unwrap();
    let run = |codex_home: Option<&Path>| {
        let mut command = std::process::Command::new(&fake);
        command.arg("--version").env_remove("CODEX_HOME");
        if let Some(home) = codex_home {
            command.env("CODEX_HOME", home);
        }
        command.output().unwrap()
    };
    let deep = env.root().join("a/b/c");
    fs::create_dir_all(&deep).unwrap();
    for home in [
        None,
        Some(unmarked.path().join("codex")),
        Some(PathBuf::from("/")),
        Some(deep),
    ] {
        let output = run(home.as_deref());
        assert_eq!(output.status.code(), Some(97), "{home:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("fake codex refuses to run"));
    }
    assert!(!unmarked.path().join("codex/fake-codex.log").exists());
    assert!(!env.codex_home().join("fake-codex.log").exists());
    // `<root>/codex` and `$HOME/.codex` (also before it exists) are inside
    // the test root.
    for home in [env.codex_home(), env.home().join(".codex")] {
        let output = run(Some(&home));
        assert_eq!(output.status.code(), Some(0), "{}", home.display());
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "codex-cli 0.165.0\n"
        );
    }
    // Only `--version` and `mcp list --json` are accepted, word for word.
    let codex_home = env.codex_home();
    let argv = |args: &[&str]| {
        std::process::Command::new(&fake)
            .args(args)
            .env("CODEX_HOME", &codex_home)
            .output()
            .unwrap()
    };
    assert_eq!(argv(&["mcp", "list", "--json"]).status.code(), Some(0));
    for args in [
        &[][..],
        &["--version", "--json"],
        &["mcp", "list"],
        &["mcp", "list", "--json", "x"],
        &["mcp", "--json", "list"],
        &["mcp list --json"],
        &["mcp", "add", "x", "--", "npx"],
        &["mcp", "remove", "x"],
        &["mcp", "login", "x"],
    ] {
        let output = argv(args);
        assert_eq!(output.status.code(), Some(98), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn update_and_remove_in_the_middle_should_keep_every_other_byte_on_every_fixture() {
    for name in [
        "crlf.toml",
        "no-trailing-newline.toml",
        "last-table.toml",
        "subtables.toml",
        "comments.toml",
    ] {
        let env = setup();
        let original = fixture(name);
        write_config(&env, &original);
        env.write_local("demo-new", NEW);
        select_codex(&env, "demo-new");
        assert_eq!(sync_json(&env, &[]).0, 0, "{name}");
        let added = config(&env);
        let head = with_separator(&original);
        let entry_text = &added[head.len()..];
        let eol = if original.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };

        // A hand-written comment above the header, and foreign content
        // (without a trailing newline) after the entry.
        let above = format!("# above the managed header{eol}");
        let tail = format!("{eol}# foreign tail{eol}[tail-table]{eol}k = 1");
        fs::write(
            env.codex_config(),
            format!("{head}{above}{entry_text}{tail}"),
        )
        .unwrap();
        assert_eq!(
            op(&sync_json(&env, &[]).1, "demo-new"),
            "unchanged",
            "{name}"
        );

        env.write_local("demo-new", &NEW.replace("pkg@1", "pkg@2"));
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{name}: {value:#}");
        assert_eq!(op(&value, "demo-new"), "update", "{name}");
        let updated = config(&env);
        let start = head.len() + above.len();
        assert!(updated.starts_with(&format!("{head}{above}")), "{name}");
        assert!(updated.ends_with(&tail), "{name}");
        let middle = &updated[start..updated.len() - tail.len()];
        assert!(
            middle.contains("pkg@2") && !middle.contains("pkg@1"),
            "{name}"
        );
        assert_eq!(middle.contains("\r\n"), eol == "\r\n", "{name}");

        env.cmd().args(["unselect", "demo-new"]).assert().success();
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{name}");
        assert_eq!(op(&value, "demo-new"), "remove", "{name}");
        assert_eq!(config(&env), format!("{head}{above}{tail}"), "{name}");
    }
}

#[test]
fn codex_sync_should_skip_lock_on_dry_runs_and_reject_unknown_harnesses() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    sync_json(&env, &[]);
    let lock = env.default_store().join(".lock");
    fs::remove_file(&lock).unwrap();
    let before = snapshot(env.root());
    for args in [
        vec!["--dry-run", "sync"],
        vec!["--dry-run", "sync", "--take-over", "github"],
        vec!["--dry-run", "unmanage", "github"],
    ] {
        let output = env.cmd().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert!(!lock.exists(), "{args:?}");
    }
    assert_eq!(snapshot(env.root()), before);
    for args in [
        vec!["sync", "--harness", "nope"],
        vec!["unmanage", "github", "--harness", "nope"],
    ] {
        let output = env.cmd().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
    assert_eq!(snapshot(env.root()), before);
}

#[test]
fn trailing_comments_after_the_last_managed_table_should_survive_update_and_remove() {
    for name in ["trailing-comments.toml", "trailing-comments-crlf.toml"] {
        let env = setup();
        let original = fixture(name);
        let eol = if original.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        write_config(&env, &original);
        env.write_local("github", GITHUB);
        select_codex(&env, "github");
        let header = original.find("[mcp_servers.github]").unwrap();
        let last_line = format!("OLD = \"value\" # same-line comment{eol}");
        let tail_start = original.find(&last_line).unwrap() + last_line.len();
        let tail = &original[tail_start..];
        assert!(
            tail.contains("# Trailing comment after the last table"),
            "{name}"
        );

        let (code, value, _) = sync_json(&env, &["--take-over", "github"]);
        assert_eq!(code, 0, "{name}: {value:#}");
        assert_eq!(op(&value, "github"), "update", "{name}");
        let updated = config(&env);
        let expected_entry = "[mcp_servers.github]\ncommand = \"npx\"\n\n\
                              [mcp_servers.github.env]\nLOG_LEVEL = \"info\"\n"
            .replace('\n', eol);
        assert_eq!(
            updated,
            format!("{}{expected_entry}{tail}", &original[..header]),
            "{name}"
        );
        assert_eq!(op(&sync_json(&env, &[]).1, "github"), "unchanged", "{name}");

        env.cmd().args(["unselect", "github"]).assert().success();
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{name}");
        assert_eq!(op(&value, "github"), "remove", "{name}");
        assert_eq!(
            config(&env),
            format!("{}{tail}", &original[..header]),
            "{name}"
        );
    }
}

#[test]
fn drift_of_an_unselected_entry_should_point_to_take_over_and_unmanage() {
    let env = setup();
    write_config(&env, "");
    env.write_local("github", GITHUB);
    select_codex(&env, "github");
    assert_eq!(sync_json(&env, &[]).0, 0);
    let edited = config(&env).replace("command = \"npx\"", "command = \"edited\"");
    fs::write(env.codex_config(), &edited).unwrap();
    env.cmd().args(["unselect", "github"]).assert().success();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(op(&value, "github"), "drift");
    // `--take-over` removes the entry, `unmanage` keeps it; the entry has
    // no approval policy, so the notice does not mention one.
    let notice = entry(&value, "github")["notice"].as_str().unwrap();
    assert_eq!(
        notice,
        "changed outside dalo mcp and no longer selected; run `dalo mcp sync --provider codex --take-over github` to remove it; \
         `dalo mcp unmanage github --provider codex` keeps it"
    );
    assert_eq!(config(&env), edited);
}

/// `tests/fixtures/codex-rewrite/approval-policies`: four definitions with
/// Codex tool approval policies (every mode, an explicit `auto`, a server
/// default with and without tool overrides, a quoted dotted tool name and a
/// 128-character descriptive one, stdio and HTTP), the file dalo-mcp wrote for
/// them, the same file after the real Codex 0.166.0 re-saved it for
/// `codex mcp add foreign --env FOREIGN=... -- /bin/echo hi`, and that file
/// after Codex persisted two "always allow" answers (`config/value/write` of
/// `codex app-server` on `mcp_servers.<s>.tools.web_fetch.approval_mode`, the
/// path Codex itself writes), all captured in a temporary `HOME` and
/// `CODEX_HOME`. The re-save is no drift; an "always allow" is.
#[test]
fn real_codex_should_rewrite_of_approval_policies() {
    let dir = Path::new(FIXTURES).join("codex-rewrite/approval-policies");
    let names = ["pol-default", "pol-http", "pol-oauth", "pol-stdio"];
    let env = setup();
    write_config(&env, "");
    for name in names {
        let text = fs::read_to_string(dir.join(format!("servers/{name}.toml"))).unwrap();
        env.write_local(name, &text);
        select_codex(&env, name);
    }
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    for name in names {
        assert_eq!(op(&value, name), "add", "{name}");
    }
    let written = fs::read_to_string(dir.join("written-by-dalo-mcp.toml")).unwrap();
    assert_eq!(
        config(&env),
        written,
        "the fixture matches today's rendering"
    );
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    for name in names {
        assert_eq!(op(&value, name), "unchanged", "{name}");
    }

    let rewritten = fs::read_to_string(dir.join("rewritten-by-codex.toml")).unwrap();
    assert_ne!(rewritten, written);
    write_config(&env, &rewritten);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    for name in names {
        assert_eq!(op(&value, name), "unchanged", "{name}");
    }
    assert_eq!(config(&env), rewritten);

    // Codex's "always allow" writes `approve` for one tool: drift, never
    // overwritten without `--take-over`.
    let always = fs::read_to_string(dir.join("always-allow-by-codex.toml")).unwrap();
    write_config(&env, &always);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(op(&value, "pol-default"), "drift");
    assert_eq!(op(&value, "pol-oauth"), "drift");
    assert_eq!(op(&value, "pol-http"), "unchanged");
    assert_eq!(op(&value, "pol-stdio"), "unchanged");
    assert_eq!(config(&env), always);
    assert!(!format!("{value}{}", state(&env)).contains("CANARY"));
}

/// `tests/fixtures/codex-rewrite`: three definitions, the file dalo-mcp wrote
/// for them, and the same file after the real Codex 0.165.0 re-saved it
/// for `codex mcp add foreign --env FOREIGN=... -- /bin/echo hi` (captured
/// in a temporary `CODEX_HOME`; Codex 0.166.0 produced the same bytes). Codex reorders keys, rewrites `30` as
/// `30.0` and drops default values; none of that may count as drift.
#[test]
fn sync_codex_should_cover_a_real_codex_rewrite_plans_unchanged() {
    let dir = Path::new(FIXTURES).join("codex-rewrite");
    let names = ["demo-header", "demo-oauth", "demo-stdio"];
    let env = setup();
    write_config(&env, "");
    for name in names {
        let text = fs::read_to_string(dir.join(format!("servers/{name}.toml"))).unwrap();
        env.write_local(name, &text);
        select_codex(&env, name);
    }
    assert_eq!(sync_json(&env, &[]).0, 0);
    let written = fs::read_to_string(dir.join("written-by-dalo-mcp.toml")).unwrap();
    assert_eq!(
        config(&env),
        written,
        "the fixture matches today's rendering"
    );

    let rewritten = fs::read_to_string(dir.join("rewritten-by-codex.toml")).unwrap();
    assert_ne!(rewritten, written);
    write_config(&env, &rewritten);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    for name in names {
        assert_eq!(op(&value, name), "unchanged", "{name}");
    }
    assert_eq!(config(&env), rewritten);

    // The OAuth client fields Codex keeps locally (the client secret and
    // the callback URL it writes next to it) are preserved keys: adding them
    // is no drift either, and an Update keeps them verbatim.
    let local = rewritten.replace(
        "client_id = \"demo-client\"\n",
        "client_id = \"demo-client\"\nclient_secret = \"CANARY_CLIENT_SECRET\"\n\
         callback_url = \"http://127.0.0.1/callback/abc\"\n",
    );
    write_config(&env, &local);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "demo-oauth"), "unchanged");
    let oauth = fs::read_to_string(dir.join("servers/demo-oauth.toml")).unwrap();
    env.write_local("demo-oauth", &oauth.replace("\"write\"", "\"admin\""));
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "demo-oauth"), "update");
    let updated = config(&env);
    assert!(updated.contains("client_secret = \"CANARY_CLIENT_SECRET\"\n"));
    assert!(updated.contains("callback_url = \"http://127.0.0.1/callback/abc\"\n"));
    assert!(updated.contains("\"admin\""));
    assert!(!format!("{value}{}", state(&env)).contains("CANARY"));
    assert!(!format!("{value}").contains("127.0.0.1"));
}

fn policy_changes<'a>(value: &'a Value, name: &str) -> &'a Value {
    &entry(value, name)["approval_policy_changes"]
}

fn notice(value: &Value, name: &str) -> String {
    entry(value, name)["notice"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The approval-policy fixtures as definitions, selected for Codex, in a
/// fresh environment with an empty Codex config.
fn policy_setup() -> (TestEnv, std::path::PathBuf) {
    let dir = Path::new(FIXTURES).join("codex-rewrite/approval-policies");
    let env = setup();
    write_config(&env, "");
    for name in ["pol-default", "pol-http", "pol-oauth", "pol-stdio"] {
        let text = fs::read_to_string(dir.join(format!("servers/{name}.toml"))).unwrap();
        env.write_local(name, &text);
        select_codex(&env, name);
    }
    (env, dir)
}

#[test]
fn sync_should_report_approval_policy_changes_for_add_update_and_remove() {
    let (env, dir) = policy_setup();
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(
        policy_changes(&value, "pol-default"),
        &json!({
            "kind": "add", "take_over_preview": false,
            "before": {"default_mode": null, "tools": [], "hidden": []},
            "after": {"default_mode": "approve", "tools": [], "hidden": []},
            "changes": [{"field": "default_tools_approval_mode", "tool": null,
                         "before": null, "after": "approve"}],
        })
    );
    let stdio = policy_changes(&value, "pol-stdio");
    assert_eq!(stdio["kind"], "add");
    assert_eq!(
        stdio["after"]["tools"],
        json!([
            {"tool": "docs.search", "mode": "writes"},
            {"tool": "explicit_auto", "mode": "auto"},
            {"tool": "web_fetch", "mode": "approve"}
        ])
    );
    assert_eq!(
        stdio["changes"][1]["field"],
        "tools.\"docs.search\".approval_mode"
    );
    let (code, text, _) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains(&format!(
            "\n  add\tpol-default\tplanned\n    approval policy (add): default_tools_approval_mode: unset -> approve\n    {APPROVE_WARNING}"
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "approval policy (add): tools.explicit_auto.approval_mode: inherited -> auto"
        ),
        "{text}"
    );
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(policy_changes(&value, "pol-oauth")["kind"], "add");
    let (_, value, _) = sync_json(&env, &[]);
    for name in ["pol-default", "pol-http", "pol-oauth", "pol-stdio"] {
        assert_eq!(op(&value, name), "unchanged", "{name}");
        assert_eq!(policy_changes(&value, name), &Value::Null, "{name}");
    }

    // An update: the server default changes, `web_fetch` returns to
    // inheritance, and `extra` is added.
    let stdio = fs::read_to_string(dir.join("servers/pol-stdio.toml"))
        .unwrap()
        .replace(
            "default_tools_approval_mode = \"prompt\"",
            "default_tools_approval_mode = \"writes\"",
        )
        .replace(
            "[harness.codex.tools.web_fetch]\napproval_mode = \"approve\"\n",
            "[harness.codex.tools.extra]\napproval_mode = \"prompt\"\n",
        );
    env.write_local("pol-stdio", &stdio);
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "pol-stdio"), "update");
    let update = policy_changes(&value, "pol-stdio");
    assert_eq!(update["kind"], "update");
    assert_eq!(update["take_over_preview"], false);
    assert_eq!(
        update["changes"],
        json!([
            {"field": "default_tools_approval_mode", "tool": null, "before": "prompt", "after": "writes"},
            {"field": "tools.extra.approval_mode", "tool": "extra", "before": null, "after": "prompt"},
            {"field": "tools.web_fetch.approval_mode", "tool": "web_fetch", "before": "approve", "after": null},
        ])
    );
    let (_, text, _) = env.text(&["sync", "--dry-run"]);
    assert!(
        text.contains(
            "approval policy (update): tools.web_fetch.approval_mode: approve -> inherited"
        ),
        "{text}"
    );
    // The old policy contained `approve`, so the warning is shown.
    assert!(text.contains(APPROVE_WARNING), "{text}");
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(policy_changes(&value, "pol-stdio")["kind"], "update");

    // A removal: actual -> empty.
    env.cmd().args(["unselect", "pol-oauth"]).assert().success();
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(op(&value, "pol-oauth"), "remove");
    assert_eq!(
        policy_changes(&value, "pol-oauth"),
        &json!({
            "kind": "remove", "take_over_preview": false,
            "before": {"default_mode": null, "tools": [{"tool": "search", "mode": "writes"}], "hidden": []},
            "after": {"default_mode": null, "tools": [], "hidden": []},
            "changes": [{"field": "tools.search.approval_mode", "tool": "search",
                         "before": "writes", "after": null}],
        })
    );
    // A server without a policy change carries `null`.
    assert_eq!(policy_changes(&value, "pol-http"), &Value::Null);
}

/// The not-desired notice names the approval policy also when the entry
/// carries only parts the view does not show (an unsafe tool name, a mode
/// outside the enum): `unmanage` keeps them, and Codex reads them.
#[test]
fn the_unselected_drift_notice_should_name_a_policy_of_hidden_parts_only() {
    for (part, hidden) in [
        (
            "\n[mcp_servers.plain.tools.\"bad name\"]\napproval_mode = \"approve\"\n",
            "tools",
        ),
        (
            "default_tools_approval_mode = \"always\"\n",
            "default_tools_approval_mode",
        ),
    ] {
        let env = setup();
        write_config(&env, "");
        env.write_local(
            "plain",
            "name = \"plain\"\n[transport]\ntype = \"stdio\"\ncommand = \"/usr/local/bin/plain\"\n",
        );
        select_codex(&env, "plain");
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 0, "{value:#}");
        let written = config(&env);
        let drifted = if part.starts_with('\n') {
            format!("{written}{part}")
        } else {
            written.replacen(
                "command = \"/usr/local/bin/plain\"\n",
                &format!("command = \"/usr/local/bin/plain\"\n{part}"),
                1,
            )
        };
        assert_ne!(drifted, written);
        write_config(&env, &drifted);
        env.cmd().args(["unselect", "plain"]).assert().success();
        let (code, value, _) = sync_json(&env, &[]);
        assert_eq!(code, 1, "{value:#}");
        assert_eq!(op(&value, "plain"), "drift", "{value:#}");
        assert!(
            notice(&value, "plain").ends_with(
                "`dalo mcp unmanage plain --provider codex` keeps it, including its approval policy"
            ),
            "{part}: {value:#}"
        );
        // The hidden part is named by its path, never echoed.
        let text = value.to_string();
        assert!(
            !text.contains("bad name") && !text.contains("always"),
            "{text}"
        );
        assert!(
            policy_changes(&value, "plain")["before"]["hidden"]
                .as_array()
                .is_some_and(|paths| paths.iter().any(|path| path == hidden)),
            "{part}: {value:#}"
        );
        assert_eq!(config(&env), drifted);
    }
}

#[test]
fn policy_drift_should_be_reported_with_its_notices_and_never_overwritten() {
    let (env, dir) = policy_setup();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 0, "{value:#}");
    // Codex's "always allow" adds `approve` for `web_fetch`.
    let always = fs::read_to_string(dir.join("always-allow-by-codex.toml")).unwrap();
    write_config(&env, &always);
    let (code, value, _) = sync_json(&env, &["--dry-run"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(op(&value, "pol-oauth"), "drift");
    assert_eq!(
        notice(&value, "pol-oauth"),
        "changed outside dalo mcp in its approval policy only (tools.web_fetch.approval_mode=approve); \
         `dalo mcp sync --provider codex --take-over pol-oauth` discards these modes and writes the definition's policy"
    );
    assert_eq!(
        policy_changes(&value, "pol-oauth"),
        &json!({
            "kind": "drift", "take_over_preview": true,
            "before": {"default_mode": null, "tools": [
                {"tool": "search", "mode": "writes"}, {"tool": "web_fetch", "mode": "approve"}
            ], "hidden": []},
            "after": {"default_mode": null, "tools": [{"tool": "search", "mode": "writes"}], "hidden": []},
            "changes": [{"field": "tools.web_fetch.approval_mode", "tool": "web_fetch",
                         "before": "approve", "after": null}],
        })
    );
    assert!(
        notice(&value, "pol-default")
            .contains("approval policy only (tools.web_fetch.approval_mode=approve)"),
        "{value:#}"
    );
    let (code, text, _) = env.text(&["sync", "--dry-run"]);
    assert_eq!(code, 1, "{text}");
    assert!(
        text.contains(&format!(
            "    approval policy (drift, what `dalo mcp sync --take-over` would write): \
             tools.web_fetch.approval_mode: approve -> inherited\n    {APPROVE_WARNING}"
        )),
        "{text}"
    );

    // A drift that also changes another field gets the generic notice.
    let mixed = always.replace(
        "url = \"https://oauth.example.com/mcp\"",
        "url = \"https://moved.example.com/mcp\"",
    );
    assert_ne!(mixed, always);
    write_config(&env, &mixed);
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(
        notice(&value, "pol-oauth"),
        "changed outside Dalo MCP; run `dalo mcp sync --provider codex --take-over pol-oauth` to accept the change"
    );
    assert_eq!(policy_changes(&value, "pol-oauth")["kind"], "drift");
    // Without `--take-over`, dalo-mcp never modifies a drifted entry.
    assert_eq!(config(&env), mixed);

    // A drifted server that is no longer selected is kept, with a removal
    // preview, until `--take-over` removes it.
    write_config(&env, &always);
    env.cmd()
        .args(["unselect", "pol-default"])
        .assert()
        .success();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(op(&value, "pol-default"), "drift");
    assert_eq!(
        notice(&value, "pol-default"),
        "changed outside dalo mcp and no longer selected; run `dalo mcp sync --provider codex --take-over pol-default` \
         to remove it; `dalo mcp unmanage pol-default --provider codex` keeps it, including its approval policy"
    );
    let removal = policy_changes(&value, "pol-default");
    assert_eq!(removal["take_over_preview"], true);
    assert_eq!(
        removal["after"],
        json!({"default_mode": null, "tools": [], "hidden": []})
    );
    assert_eq!(
        removal["changes"],
        json!([
            {"field": "default_tools_approval_mode", "tool": null, "before": "approve", "after": null},
            {"field": "tools.web_fetch.approval_mode", "tool": "web_fetch", "before": "approve", "after": null},
        ])
    );
    assert_eq!(config(&env), always);
    let (code, value, _) = sync_json(&env, &["--take-over", "pol-default"]);
    assert_eq!(op(&value, "pol-default"), "remove", "{value:#}");
    assert_eq!(entry(&value, "pol-default")["outcome"], "applied");
    assert_eq!(code, 1, "pol-oauth still drifts: {value:#}");
    let after = config(&env);
    assert!(!after.contains("pol-default"), "{after}");
    // Everything else is left as it is, the foreign entry included.
    assert!(
        after.contains("[mcp_servers.pol-oauth.tools.web_fetch]"),
        "{after}"
    );
    assert!(
        after.contains("FOREIGN = \"CANARY_FOREIGN_ENV\""),
        "{after}"
    );
    assert!(!format!("{value}{}", state(&env)).contains("CANARY"));
}

#[test]
fn codex_sync_should_report_rejected_updates() {
    let env = TestEnv::new().without_codex();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "store_not_initialized");
    assert!(!env.default_store().exists());
    env.init();
    let (code, value, _) = sync_json(&env, &["--take-over", "nobody"]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "unknown_take_over");
    fs::write(
        env.default_store().join("state.toml"),
        "schema_version = 2\nx = 1\n",
    )
    .unwrap();
    let (code, value, _) = sync_json(&env, &[]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "target_store_corrupt");
    fs::write(
        env.default_store().join("state.toml"),
        "schema_version = 9\n",
    )
    .unwrap();
    let (code, value, _) = env.json(&["unmanage", "x"]);
    assert_eq!(code, 1);
    assert_eq!(crate::common::error_code(&value), "schema_unsupported");
    fs::remove_file(env.default_store().join("state.toml")).unwrap();
    let (code, value, _) = sync_json(&env, &["--harness", "codex"]);
    assert_eq!(code, 0);
    assert_eq!(harness(&value)["harness"], "codex");
}
