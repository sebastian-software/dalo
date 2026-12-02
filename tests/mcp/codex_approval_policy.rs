//! Codex tool approval policies (`default_tools_approval_mode`,
//! `tools.<tool>.approval_mode`) end to end: inventory and adoption accept
//! valid policies and refuse invalid ones without echoing them, adopt ->
//! stored definition -> sync -> readback keeps the policy, removing an
//! override restores inheritance, and a same-name Claude Code entry keeps
//! the Codex policy with a `note` gap and an unchanged Claude Code entry.
//!
//! Every command runs in an isolated `TestEnv`, with the fake `claude` on
//! `PATH` and Codex present through its config file.

use super::common;

use std::fs;

use common::TestEnv;
use serde_json::{Value, json};

/// A 128-character descriptive tool name (the MCP limit).
const LONG_TOOL: &str = "list_all_open_pull_requests_with_their_review_status_and_the_names_of_the_requested_reviewers_for_the_selected_repo_and_its_fork";

/// Codex user entries: valid policies in every form, and invalid ones next
/// to canaries that must never reach an output.
fn codex_config() -> String {
    format!(
        "[mcp_servers.pol]\ncommand = \"pol-mcp\"\ndefault_tools_approval_mode = \"prompt\"\n\n\
         [mcp_servers.pol.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n\
         [mcp_servers.pol.tools.empty]\n\n\
         [mcp_servers.pol.tools.web]\napproval_mode = \"auto\"\n\n\
         [mcp_servers.remote]\nurl = \"https://remote.example.test/mcp\"\n\
         tools = {{ search_documentation_by_keyword_v2 = {{ approval_mode = \"writes\" }}, \
         {LONG_TOOL} = {{ approval_mode = \"approve\" }} }}\n\n\
         [mcp_servers.helper]\nurl = \"https://helper.example.test/mcp\"\n\
         http_headers_helper = \"/usr/local/bin/CANARY_HELPER\"\n\
         default_tools_approval_mode = \"approve\"\n\n\
         [mcp_servers.environment]\ncommand = \"env-mcp\"\nexperimental_environment = \"remote\"\n\
         tools.web.approval_mode = \"prompt\"\n\n\
         [mcp_servers.badname]\ncommand = \"badalo-mcp\"\n\n\
         [mcp_servers.badname.tools.\"CANARY tool\"]\napproval_mode = \"approve\"\n\n\
         [mcp_servers.limit]\ncommand = \"limit-mcp\"\n\n\
         [mcp_servers.limit.tools.web]\napproval_mode = \"auto\"\noutput_token_limit = 100\n\n\
         [mcp_servers.nested]\ncommand = \"nestedalo-mcp\"\n\n\
         [mcp_servers.nested.tools.web]\napproval_mode = \"auto\"\nCANARY_KEY = 1\n\n\
         [mcp_servers.badmode]\ncommand = \"mode-mcp\"\n\
         default_tools_approval_mode = \"ghp_CANARYabcdefghijklmnopqrstuvwxyz\"\n\n\
         [mcp_servers.dup]\ncommand = \"dup-mcp\"\nargs = [\"--stdio\"]\n\
         default_tools_approval_mode = \"writes\"\n\n\
         [mcp_servers.dup.tools.deploy]\napproval_mode = \"approve\"\n"
    )
}

fn setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    fs::write(
        env.claude_config(),
        json!({"mcpServers": {"dup": {"type": "stdio", "command": "dup-mcp", "args": ["--stdio"], "env": {}}}})
            .to_string(),
    )
    .unwrap();
    fs::write(env.codex_config(), codex_config()).unwrap();
    env
}

fn codex_scope(data: &Value) -> &Value {
    data["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["harness"] == "codex")
        .flat_map(|item| item["scopes"].as_array().unwrap())
        .find(|item| item["scope"] == "user")
        .unwrap()
}

fn entry<'a>(scope: &'a Value, name: &str) -> &'a Value {
    scope["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry {name} in {scope:#}"))
}

fn gaps(entry: &Value) -> Vec<String> {
    entry["import"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gap| {
            format!(
                "{} {}",
                gap["field"].as_str().unwrap(),
                gap["reason"].as_str().unwrap()
            )
        })
        .collect()
}

fn adopt(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["adopt"];
    all.extend_from_slice(args);
    let (code, value, stderr) = env.json(&all);
    assert!(!stderr.contains("CANARY"), "{stderr}");
    assert!(!value.to_string().contains("CANARY"), "{value:#}");
    (code, value)
}

/// Previews, then applies with the preview's `--expect` flags.
fn adopt_apply(env: &TestEnv, args: &[&str]) -> Value {
    let (code, preview) = adopt(env, args);
    assert_eq!(code, 0, "{preview:#}");
    let expects: Vec<String> = preview["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|server| server["entries"].as_array().unwrap())
        .map(|entry| {
            format!(
                "--expect={}={}",
                entry["entry"].as_str().unwrap(),
                entry["display_hash"].as_str().unwrap()
            )
        })
        .collect();
    let mut all: Vec<&str> = args.to_vec();
    all.push("--apply");
    all.extend(expects.iter().map(String::as_str));
    let (code, value) = adopt(env, &all);
    assert_eq!(code, 0, "{value:#}");
    value
}

fn definition(env: &TestEnv, name: &str) -> String {
    fs::read_to_string(
        env.default_store()
            .join(format!("local/servers/{name}.toml")),
    )
    .unwrap()
}

fn codex_entry(env: &TestEnv, name: &str) -> Value {
    let text = fs::read_to_string(env.codex_config()).unwrap();
    let value: toml_edit::DocumentMut = text.parse().unwrap();
    let json = toml_to_json(value.as_item());
    json["mcp_servers"][name].clone()
}

fn toml_to_json(item: &toml_edit::Item) -> Value {
    fn value(item: &toml_edit::Value) -> Value {
        match item {
            toml_edit::Value::String(text) => json!(text.value()),
            toml_edit::Value::Integer(number) => json!(number.value()),
            toml_edit::Value::Float(number) => json!(number.value()),
            toml_edit::Value::Boolean(flag) => json!(flag.value()),
            toml_edit::Value::Datetime(time) => json!(time.value().to_string()),
            toml_edit::Value::Array(items) => Value::Array(items.iter().map(value).collect()),
            toml_edit::Value::InlineTable(table) => Value::Object(
                table
                    .iter()
                    .map(|(key, inner)| (key.to_owned(), value(inner)))
                    .collect(),
            ),
        }
    }
    match item {
        toml_edit::Item::Value(inner) => value(inner),
        toml_edit::Item::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_owned(), toml_to_json(item)))
                .collect(),
        ),
        toml_edit::Item::ArrayOfTables(_) | toml_edit::Item::None => Value::Null,
    }
}

fn sync_operations(env: &TestEnv) -> Vec<(String, String, String)> {
    let (code, value, _) = env.json(&["sync"]);
    assert_eq!(code, 0, "{value:#}");
    value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|harness| {
            let id = harness["harness"].as_str().unwrap().to_owned();
            harness["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |entry| {
                    (
                        id.clone(),
                        entry["name"].as_str().unwrap().to_owned(),
                        entry["operation"].as_str().unwrap().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn inventory_accepts_valid_policies_and_refuses_the_rest_without_echo() {
    let env = setup();
    let (code, value, stderr) = env.json(&["inventory"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(!stderr.contains("CANARY"), "{stderr}");
    assert!(!value.to_string().contains("CANARY"), "{value:#}");
    let codex = codex_scope(&value["data"]);
    for name in ["pol", "remote", "dup"] {
        assert_eq!(entry(codex, name)["import"]["ok"], true, "{name}");
    }
    assert_eq!(
        entry(codex, "pol")["import"]["normalizations"],
        json!([{"field": "tools.empty", "kind": "approval-policy-empty"}])
    );
    // A valid policy is no longer an excluded key; the other refused keys
    // still are.
    assert_eq!(
        gaps(entry(codex, "helper")),
        ["http_headers_helper excluded-key"]
    );
    assert_eq!(
        gaps(entry(codex, "environment")),
        ["experimental_environment excluded-key"]
    );
    assert_eq!(gaps(entry(codex, "badname")), ["tools unsafe-tool-name"]);
    assert_eq!(
        gaps(entry(codex, "limit")),
        ["tools.web.output_token_limit unknown-key"]
    );
    assert_eq!(gaps(entry(codex, "nested")), ["tools.web unknown-key"]);
    assert_eq!(
        gaps(entry(codex, "badmode")),
        ["default_tools_approval_mode invalid-value"]
    );
}

#[test]
fn adopted_policies_round_trip_and_removing_an_override_restores_inheritance() {
    let env = setup();
    // Invalid policies are refused, never echoed, and write nothing.
    let before = fs::read_to_string(env.codex_config()).unwrap();
    for (origin, field, reason) in [
        ("codex:user:badname", "tools", "unsafe-tool-name"),
        (
            "codex:user:limit",
            "tools.web.output_token_limit",
            "unknown-key",
        ),
        ("codex:user:nested", "tools.web", "unknown-key"),
        (
            "codex:user:badmode",
            "default_tools_approval_mode",
            "invalid-value",
        ),
    ] {
        let (code, value) = adopt(&env, &[origin, "--apply"]);
        assert_ne!(code, 0, "{origin}: {value:#}");
        let text = value.to_string();
        assert!(
            text.contains(field) && text.contains(reason),
            "{origin}: {value:#}"
        );
    }
    assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), before);
    assert!(
        !env.default_store()
            .join("local/servers/badname.toml")
            .exists()
    );

    adopt_apply(&env, &["codex:user:pol", "codex:user:remote"]);
    let pol = definition(&env, "pol");
    assert!(
        pol.contains(
            "[harness.codex]\ndefault_tools_approval_mode = \"prompt\"\n\n\
             [harness.codex.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n\
             [harness.codex.tools.web]\napproval_mode = \"auto\"\n"
        ),
        "{pol}"
    );
    // The empty tool table is not carried into the definition.
    assert!(!pol.contains("empty"), "{pol}");
    let remote = definition(&env, "remote");
    assert!(
        remote.contains(&format!(
            "[harness.codex.tools.{LONG_TOOL}]\napproval_mode = \"approve\"\n"
        )),
        "{remote}"
    );
    assert!(remote.contains(
        "[harness.codex.tools.search_documentation_by_keyword_v2]\napproval_mode = \"writes\"\n"
    ));
    // The readback keeps the effective policy, explicit `auto` included. The
    // entry was taken over as it is: its empty tool table has no effect, so
    // it hashes like the rendering and is not rewritten.
    assert_eq!(
        codex_entry(&env, "pol"),
        json!({"command": "pol-mcp", "default_tools_approval_mode": "prompt",
               "tools": {"a.b": {"approval_mode": "approve"}, "empty": {},
                         "web": {"approval_mode": "auto"}}})
    );
    assert_eq!(
        codex_entry(&env, "remote")["tools"],
        json!({LONG_TOOL: {"approval_mode": "approve"},
               "search_documentation_by_keyword_v2": {"approval_mode": "writes"}})
    );
    let unchanged = |env: &TestEnv| {
        sync_operations(env)
            .into_iter()
            .filter(|(harness, _, _)| harness == "codex")
            .map(|(_, name, operation)| (name, operation))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        unchanged(&env),
        [
            ("pol".to_owned(), "unchanged".to_owned()),
            ("remote".to_owned(), "unchanged".to_owned())
        ]
    );

    // Removing the override of `a.b` makes it inherit the server default;
    // the tool itself stays.
    let edited = pol.replace(
        "[harness.codex.tools.\"a.b\"]\napproval_mode = \"approve\"\n\n",
        "",
    );
    assert_ne!(edited, pol);
    env.write_local("pol", &edited);
    let operations = unchanged(&env);
    assert!(
        operations.contains(&("pol".to_owned(), "update".to_owned())),
        "{operations:?}"
    );
    assert_eq!(
        codex_entry(&env, "pol"),
        json!({"command": "pol-mcp", "default_tools_approval_mode": "prompt",
               "tools": {"web": {"approval_mode": "auto"}}})
    );
    // Removing the last override drops the `tools` tables, and removing the
    // server default returns to Codex's `auto`.
    let bare = edited
        .replace("[harness.codex.tools.web]\napproval_mode = \"auto\"\n", "")
        .replace("default_tools_approval_mode = \"prompt\"\n", "");
    env.write_local("pol", &bare);
    assert!(unchanged(&env).contains(&("pol".to_owned(), "update".to_owned())));
    assert_eq!(codex_entry(&env, "pol"), json!({"command": "pol-mcp"}));
    assert!(
        unchanged(&env)
            .iter()
            .all(|(_, operation)| operation == "unchanged")
    );
}

#[test]
fn a_same_name_claude_entry_keeps_the_codex_policy_and_gets_a_note_gap() {
    let env = setup();
    let claude_before = fs::read_to_string(env.claude_config()).unwrap();
    let (code, preview) = adopt(&env, &["claude:user:dup", "codex:user:dup"]);
    assert_eq!(code, 0, "{preview:#}");
    let server = &preview["data"]["servers"][0];
    assert_eq!(server["verdict"], "duplicate", "{preview:#}");
    let value = adopt_apply(&env, &["claude:user:dup", "codex:user:dup"]);
    let dup = definition(&env, "dup");
    assert!(
        dup.contains("default_tools_approval_mode = \"writes\"\n\n[harness.codex.tools.deploy]\napproval_mode = \"approve\"\n"),
        "{dup}"
    );
    // The policy reaches Codex only; Claude Code's entry is unchanged.
    assert_eq!(
        codex_entry(&env, "dup")["tools"]["deploy"]["approval_mode"],
        "approve"
    );
    let claude: Value =
        serde_json::from_str(&fs::read_to_string(env.claude_config()).unwrap()).unwrap();
    let before: Value = serde_json::from_str(&claude_before).unwrap();
    assert_eq!(claude["mcpServers"]["dup"], before["mcpServers"]["dup"]);
    let text = fs::read_to_string(env.claude_config()).unwrap();
    assert!(
        !text.contains("approval") && !text.contains("deploy"),
        "{text}"
    );
    let claude_entry = value["data"]["sync"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == "claude")
        .and_then(|harness| harness["entries"].as_array())
        .and_then(|entries| entries.iter().find(|entry| entry["name"] == "dup"))
        .unwrap_or_else(|| panic!("{value:#}"));
    let gaps: Vec<(&str, &str, &str)> = claude_entry["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|gap| {
            (
                gap["field"].as_str().unwrap(),
                gap["severity"].as_str().unwrap(),
                gap["reason"].as_str().unwrap(),
            )
        })
        .collect();
    let text = "Codex tool approval policy is not applied in Claude Code; Claude Code's own \
                permission settings govern these tools.";
    assert_eq!(
        gaps,
        [
            ("harness.codex.default_tools_approval_mode", "note", text),
            ("harness.codex.tools", "note", text)
        ],
        "{value:#}"
    );
    // A plain sync changes nothing in either harness.
    assert!(
        sync_operations(&env)
            .iter()
            .all(|(_, _, operation)| operation == "unchanged")
    );
}

fn view<'a>(scope: &'a Value, name: &str) -> &'a Value {
    &entry(scope, name)["view"]
}

fn refusals(value: &Value) -> Vec<String> {
    value["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|server| server["refusals"].as_array().unwrap())
        .map(|refusal| {
            format!(
                "{} {} {}",
                refusal["entry"].as_str().unwrap_or("-"),
                refusal["field"].as_str().unwrap(),
                refusal["reason"].as_str().unwrap()
            )
        })
        .collect()
}

const APPROVE_WARNING: &str = "`approve`: Codex calls these tools without asking for approval.";

#[test]
fn previews_show_the_complete_policy_and_never_echo_invalid_parts() {
    let env = setup();
    let (code, value, stderr) = env.json(&["inventory"]);
    assert_eq!(code, 0, "{value:#}");
    assert!(!format!("{value}{stderr}").contains("CANARY"));
    let codex = codex_scope(&value["data"]);
    let pol = view(codex, "pol");
    assert_eq!(
        pol["approval_policy"],
        json!({"default_mode": "prompt", "tools": [
            {"tool": "a.b", "mode": "approve"}, {"tool": "web", "mode": "auto"}
        ], "hidden": []})
    );
    assert_eq!(
        pol["override_keys"],
        json!(["default_tools_approval_mode", "tools"])
    );
    // A valid policy is no longer hidden as `other`.
    assert_eq!(pol["hidden"], json!(["command"]));
    assert_eq!(
        view(codex, "remote")["approval_policy"]["tools"],
        json!([
            {"tool": LONG_TOOL, "mode": "approve"},
            {"tool": "search_documentation_by_keyword_v2", "mode": "writes"}
        ])
    );
    // The policy is read from the raw entry, whatever else fails to import.
    assert_eq!(
        view(codex, "helper")["approval_policy"],
        json!({"default_mode": "approve", "tools": [], "hidden": []})
    );
    // Invalid parts are named by their path only, never shown.
    for (name, policy) in [
        (
            "limit",
            json!({"default_mode": null, "tools": [{"tool": "web", "mode": "auto"}],
                   "hidden": ["tools.web.output_token_limit"]}),
        ),
        (
            "nested",
            json!({"default_mode": null, "tools": [{"tool": "web", "mode": "auto"}],
                   "hidden": ["tools.web"]}),
        ),
        (
            "badname",
            json!({"default_mode": null, "tools": [], "hidden": ["tools"]}),
        ),
        (
            "badmode",
            json!({"default_mode": null, "tools": [], "hidden": ["default_tools_approval_mode"]}),
        ),
    ] {
        assert_eq!(view(codex, name)["approval_policy"], policy, "{name}");
        assert!(
            view(codex, name)["hidden"]
                .as_array()
                .unwrap()
                .contains(&json!("other")),
            "{name}"
        );
    }
    // Claude Code entries carry no policy.
    let claude = value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["harness"] == "claude")
        .unwrap();
    let claude_dup = claude["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|scope| scope["entries"].as_array().unwrap())
        .find(|entry| entry["name"] == "dup")
        .unwrap();
    assert_eq!(claude_dup["view"]["approval_policy"], Value::Null);

    let (code, text, stderr) = env.text(&["inventory"]);
    assert_eq!(code, 0, "{text}");
    assert!(!format!("{text}{stderr}").contains("CANARY"), "{text}");
    let pol_line = text
        .lines()
        .find(|line| line.trim_start().starts_with("pol\t"))
        .unwrap();
    assert!(
        pol_line.contains(
            "approval_policy=default_tools_approval_mode=prompt,tools.\"a.b\".approval_mode=approve,tools.web.approval_mode=auto"
        ),
        "{text}"
    );
    let after_pol = text.split(pol_line).nth(1).unwrap();
    assert!(
        after_pol.starts_with(&format!("\n    {APPROVE_WARNING}")),
        "{text}"
    );
    let limit_line = text
        .lines()
        .find(|line| line.trim_start().starts_with("limit\t"))
        .unwrap();
    assert!(
        limit_line.contains("tools.web.output_token_limit"),
        "{text}"
    );
    // `limit` has no `approve`, so no warning follows it.
    let after_limit = text.split(limit_line).nth(1).unwrap();
    assert!(!after_limit.starts_with("\n    `approve`"), "{text}");
}

#[test]
fn the_adopt_preview_shows_the_policy_and_is_bound_to_it() {
    let env = setup();
    let before = common::snapshot(env.root());
    let (code, preview) = adopt(&env, &["codex:user:pol"]);
    assert_eq!(code, 0, "{preview:#}");
    assert_eq!(
        common::snapshot(env.root()),
        before,
        "the preview is read-only"
    );
    let server = &preview["data"]["servers"][0];
    let policy = json!({"default_mode": "prompt", "tools": [
        {"tool": "a.b", "mode": "approve"}, {"tool": "web", "mode": "auto"}
    ], "hidden": []});
    assert_eq!(server["definition"]["approval_policy"], policy);
    assert!(
        !server["definition"]["hidden"]
            .as_array()
            .unwrap()
            .contains(&json!("override.values")),
        "{preview:#}"
    );
    let origin = &server["entries"][0];
    assert_eq!(origin["before"]["approval_policy"], policy);
    assert_eq!(origin["after"]["approval_policy"], policy);
    // The empty tool table has no effect: nothing changes.
    assert_eq!(origin["changed"], json!([]));
    let (code, text, _) = env.text(&["adopt", "codex:user:pol"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("approval_policy=default_tools_approval_mode=prompt"),
        "{text}"
    );
    assert!(text.contains(&format!("  {APPROVE_WARNING}")), "{text}");
    assert!(text.contains(&format!("    {APPROVE_WARNING}")), "{text}");

    // A policy change after the preview breaks the `--expect` binding.
    let expect = format!(
        "--expect=codex:user:pol={}",
        origin["display_hash"].as_str().unwrap()
    );
    let config = fs::read_to_string(env.codex_config()).unwrap();
    let changed = config.replace(
        "[mcp_servers.pol.tools.web]\napproval_mode = \"auto\"",
        "[mcp_servers.pol.tools.web]\napproval_mode = \"approve\"",
    );
    assert_ne!(changed, config);
    fs::write(env.codex_config(), &changed).unwrap();
    let (code, value) = adopt(&env, &["codex:user:pol", "--apply", &expect]);
    assert_eq!(code, 3, "{value:#}");
    assert_eq!(value["error"]["code"], "adopt-entry-changed");
    assert_eq!(value["data"]["written"], Value::Null);
    assert!(!env.default_store().join("local/servers/pol.toml").exists());
    assert_eq!(fs::read_to_string(env.codex_config()).unwrap(), changed);
}

/// Same-name entries that differ in their command: a conflict.
fn conflict_setup() -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    fs::write(
        env.claude_config(),
        json!({"mcpServers": {"conf": {"type": "stdio", "command": "claude-conf", "args": [], "env": {}}}})
            .to_string(),
    )
    .unwrap();
    fs::write(
        env.codex_config(),
        "[mcp_servers.conf]\ncommand = \"codex-conf\"\n\n\
         [mcp_servers.conf.tools.deploy]\napproval_mode = \"approve\"\n",
    )
    .unwrap();
    env
}

#[test]
fn a_conflict_carries_the_policy_only_from_the_codex_origin() {
    let env = conflict_setup();
    let origins = ["claude:user:conf", "codex:user:conf"];
    let (code, value) = adopt(&env, &origins);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(refusals(&value), ["-  conflict"]);
    // `--from` on the Claude Code origin would carry the Codex policy onto
    // another server: refused.
    let mut args = origins.to_vec();
    args.extend(["--from", "claude:user"]);
    let (code, value) = adopt(&env, &args);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(
        refusals(&value),
        ["codex:user:conf tools.deploy.approval_mode policy-origin"]
    );
    let mut args = origins.to_vec();
    args.extend(["--from", "codex:user"]);
    let value = adopt_apply(&env, &args);
    assert_eq!(value["data"]["servers"][0]["verdict"], "conflict");
    let conf = definition(&env, "conf");
    assert!(
        conf.contains("command = \"codex-conf\"")
            && conf.contains("[harness.codex.tools.deploy]\napproval_mode = \"approve\"\n"),
        "{conf}"
    );
    assert_eq!(
        codex_entry(&env, "conf"),
        json!({"command": "codex-conf", "tools": {"deploy": {"approval_mode": "approve"}}})
    );
}

/// A trusted project with a Codex entry `proj` that carries `policy`.
fn project_setup(policy: &str, user: &str) -> TestEnv {
    let env = TestEnv::new();
    let bin = env.fake_claude_dir();
    let env = env.with_path(&[bin]);
    env.init();
    fs::create_dir_all(env.work().join(".git")).unwrap();
    fs::create_dir_all(env.work().join(".codex")).unwrap();
    fs::write(
        env.work().join(".codex/config.toml"),
        format!("[mcp_servers.proj]\ncommand = \"proj-mcp\"\n{policy}"),
    )
    .unwrap();
    fs::write(
        env.codex_config(),
        format!(
            "[projects.\"{}\"]\ntrust_level = \"trusted\"\n{user}",
            env.work().display()
        ),
    )
    .unwrap();
    env
}

#[test]
fn widening_a_project_approve_policy_to_the_user_scope_is_refused() {
    let args = ["codex:project:proj", "--to-user-scope"];
    for (policy, field) in [
        (
            "default_tools_approval_mode = \"approve\"\n",
            "default_tools_approval_mode",
        ),
        (
            "default_tools_approval_mode = \"prompt\"\n\n[mcp_servers.proj.tools.web]\napproval_mode = \"approve\"\n",
            "tools.web.approval_mode",
        ),
    ] {
        let env = project_setup(policy, "");
        let before = common::snapshot(env.root());
        let (code, value) = adopt(&env, &args);
        assert_eq!(code, 1, "{value:#}");
        assert_eq!(
            refusals(&value),
            [format!("codex:project:proj {field} policy-origin")]
        );
        let mut apply = args.to_vec();
        apply.push("--apply");
        let (code, _) = adopt(&env, &apply);
        assert_ne!(code, 0);
        assert_eq!(common::snapshot(env.root()), before);
    }
    // A project policy without `approve` may move.
    let env = project_setup(
        "\n[mcp_servers.proj.tools.web]\napproval_mode = \"prompt\"\n",
        "",
    );
    adopt_apply(&env, &args);
    assert_eq!(
        codex_entry(&env, "proj"),
        json!({"command": "proj-mcp", "tools": {"web": {"approval_mode": "prompt"}}})
    );
}

#[test]
fn adopting_a_policy_entry_keeps_unmanaged_entries_and_the_selection() {
    // A project entry never overwrites the unmanaged user entry of its name.
    let user = "\n[mcp_servers.proj]\ncommand = \"user-proj\"\n";
    let env = project_setup(
        "\n[mcp_servers.proj.tools.web]\napproval_mode = \"prompt\"\n",
        user,
    );
    let before = common::snapshot(env.root());
    let (code, value) = adopt(&env, &["codex:project:proj", "--to-user-scope", "--apply"]);
    assert_ne!(code, 0, "{value:#}");
    let (code, value) = adopt(&env, &["codex:project:proj", "--to-user-scope"]);
    assert_eq!(code, 1);
    assert_eq!(refusals(&value), ["codex:project:proj  user-entry-exists"]);
    assert_eq!(common::snapshot(env.root()), before);

    // Adopting the Codex entry selects Codex only; the unmanaged Claude Code
    // entry of the same name stays as it is.
    let env = setup();
    let claude_before = fs::read_to_string(env.claude_config()).unwrap();
    let value = adopt_apply(&env, &["codex:user:dup"]);
    assert_eq!(
        value["data"]["servers"][0]["harnesses"],
        json!(["codex"]),
        "{value:#}"
    );
    assert_eq!(
        fs::read_to_string(env.claude_config()).unwrap(),
        claude_before
    );
    let config = fs::read_to_string(env.default_store().join("config.toml")).unwrap();
    assert!(
        config.contains("server = \"dup\"") && config.contains("\"default-codex\""),
        "{config}"
    );
    assert!(!config.contains("\"default-claude\""), "{config}");
    // A plain sync leaves the Claude Code entry unmanaged and unchanged.
    let (_, value, _) = env.json(&["sync"]);
    let claude = value["data"]["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == "claude")
        .unwrap();
    assert!(
        claude["entries"].as_array().unwrap().is_empty(),
        "{value:#}"
    );
    assert_eq!(
        fs::read_to_string(env.claude_config()).unwrap(),
        claude_before
    );
}
