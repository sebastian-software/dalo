//! CLI flows of machine-local credential bindings (ADR 0015): `bind`,
//! `unbind`, `sync --take-over` with a binding, adoption of a native helper,
//! and the redacted binding views.
//!
//! The fixture mirrors the reference setup of issue #1117: a team source
//! offers two HTTP `bearer_env` servers, `alpha-knowledge` and `beta-mail`;
//! the machine has hand-written Codex entries with `http_headers_helper`
//! (`alpha-knowledge` also with `startup_timeout_sec = 65`), a Claude Code
//! entry of `beta-mail` with `headersHelper`, and one of `alpha-knowledge`
//! with a static `Authorization` header (a fake value). The in-process tests
//! in `src/mcp/cli/binding/tests.rs` cover the same commands without the
//! harness fakes; these go through the binary.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::common::{CANARY, Team, TestEnv, ok, snapshot};

const ALPHA: &str = include_str!("fixtures/binding/alpha-knowledge.toml");
const BETA: &str = include_str!("fixtures/binding/beta-mail.toml");
const CODEX_TEMPLATE: &str = include_str!("fixtures/binding/codex-config.toml");
const CLAUDE_TEMPLATE: &str = include_str!("fixtures/binding/claude.json");

const ALPHA_URL: &str = "https://alpha.example.test/mcp";
const STATIC_TOKEN: &str = "FAKE-STATIC-TOKEN";

/// A machine with the fake `claude` and `codex`, `git`, and a team source.
struct Machine {
    env: TestEnv,
    team: Option<Team>,
    /// The wrapper script of `alpha-knowledge`.
    alpha: PathBuf,
    /// The wrapper script of `beta-mail`.
    beta: PathBuf,
}

/// An executable helper in the private directory `<root>/helpers`.
fn helper_in(root: &Path, directory: &str, name: &str) -> PathBuf {
    let dir = root.join(directory);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let helper = dir.join(name);
    fs::write(&helper, "#!/bin/sh\nprintf '{}'\n").unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    helper
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// An initialized store with a team source that offers `definitions`, and
/// no harness files.
fn bare_machine(definitions: &[(&str, &str)]) -> Machine {
    let env = TestEnv::new().with_git();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let git = env.git_bin();
    let env = env.with_path(&[claude, codex, git]);
    env.init();
    let team = env.team("team");
    for (name, body) in definitions {
        team.write(&format!("servers/{name}.toml"), body);
    }
    team.commit("offer servers");
    let alpha = helper_in(env.root(), "helpers", "alpha-knowledge-headers");
    let beta = helper_in(env.root(), "helpers", "beta-mail-headers");
    Machine {
        env,
        team: Some(team),
        alpha,
        beta,
    }
}

impl Machine {
    /// The reference setup's hand-written harness entries.
    fn write_reference_entries(&self) {
        let substitute = |template: &str| {
            template
                .replace("@ALPHA_HELPER@", text(&self.alpha))
                .replace("@BETA_HELPER@", text(&self.beta))
        };
        fs::write(self.env.codex_config(), substitute(CODEX_TEMPLATE)).unwrap();
        let claude = self.env.claude_config();
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        fs::write(claude, substitute(CLAUDE_TEMPLATE)).unwrap();
    }

    /// Approves a resolved server by its current definition hash.
    fn approve(&self, name: &str) {
        let resolved = ok(&self.env, &["resolve"]);
        let server = resolved["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|server| server["name"] == name)
            .unwrap_or_else(|| panic!("{name} is not offered: {resolved:#}"));
        let hash = server["definition_hash"].as_str().unwrap();
        ok(&self.env, &["approve", name, "--expect", hash]);
    }

    /// Selects `name` for Claude Code and Codex.
    fn select(&self, name: &str) {
        ok(
            &self.env,
            &["select", name, "--harness", "claude", "--harness", "codex"],
        );
    }

    /// The reference setup with both servers approved and selected.
    fn reference() -> Self {
        let machine = bare_machine(&[("alpha-knowledge", ALPHA), ("beta-mail", BETA)]);
        machine.write_reference_entries();
        for name in ["alpha-knowledge", "beta-mail"] {
            machine.select(name);
            machine.approve(name);
        }
        machine
    }

    fn claude_config_parent(&self) -> PathBuf {
        self.env.claude_config().parent().unwrap().to_path_buf()
    }

    fn bindings(&self) -> PathBuf {
        self.env.default_store().join("bindings.toml")
    }

    fn claude_servers(&self) -> Value {
        let config: Value =
            serde_json::from_str(&fs::read_to_string(self.env.claude_config()).unwrap()).unwrap();
        config["mcpServers"].clone()
    }

    fn codex_entry(&self, name: &str) -> Value {
        crate::common::codex_entry(&self.env, name)
    }

    /// The bytes of both harness files.
    fn harness_files(&self) -> (Vec<u8>, Vec<u8>) {
        (
            fs::read(self.env.codex_config()).unwrap_or_default(),
            fs::read(self.env.claude_config()).unwrap_or_default(),
        )
    }

    /// `sync --json` with its exit code.
    fn sync(&self, args: &[&str]) -> (i32, Value) {
        let mut all = vec!["sync"];
        all.extend_from_slice(args);
        let (code, value, stderr) = self.env.json(&all);
        let rendered = format!("{value}{stderr}");
        assert!(
            !rendered.contains(STATIC_TOKEN),
            "a token leaked: {rendered}"
        );
        (code, value)
    }

    /// The sync entry `name` of a harness.
    fn sync_entry(report: &Value, harness: &str, name: &str) -> Value {
        crate::common::harness_entry(report, harness, name).clone()
    }
}

/// The operations of every entry of a sync report.
fn operations(report: &Value) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for harness in report["harnesses"].as_array().unwrap() {
        for entry in harness["entries"].as_array().unwrap() {
            found.push((
                harness["harness"].as_str().unwrap().to_owned(),
                entry["name"].as_str().unwrap().to_owned(),
                entry["operation"].as_str().unwrap().to_owned(),
            ));
        }
    }
    found
}

fn has_gap(entry: &Value, field: &str, reason: &str) -> bool {
    entry["gaps"].as_array().is_some_and(|gaps| {
        gaps.iter().any(|gap| {
            gap["field"] == field
                && gap["reason"]
                    .as_str()
                    .is_some_and(|text| text.contains(reason))
        })
    })
}

fn skipped_reason(preview: &Value, target: &str) -> Option<String> {
    preview["skipped"]
        .as_array()?
        .iter()
        .find(|skip| skip["target"] == target)
        .and_then(|skip| skip["reason"].as_str())
        .map(str::to_owned)
}

#[test]
fn reference_setup_should_bind_take_over_and_then_settle_without_operations() {
    let machine = Machine::reference();
    let env = &machine.env;

    // Without a binding the hand-written entries collide with the team
    // definitions, and nothing is written.
    let before = machine.harness_files();
    let (code, collided) = machine.sync(&[]);
    assert_eq!(code, 1, "{collided:#}");
    assert!(
        operations(&collided)
            .iter()
            .all(|(_, _, operation)| operation == "collision"),
        "{collided:#}"
    );
    assert_eq!(machine.harness_files(), before);

    // `alpha-knowledge`: Codex has a helper to capture, Claude Code only a
    // static header.
    let preview = ok(
        env,
        &["--dry-run", "bind", "alpha-knowledge", "--from-harness"],
    );
    assert_eq!(preview["dry_run"], true);
    let codex = &preview["targets"][0];
    assert_eq!(codex["target"], "default-codex");
    assert_eq!(codex["native_key"], "http_headers_helper");
    assert_eq!(codex["command"], text(&machine.alpha));
    assert_eq!(codex["captured_from"], "user");
    assert_eq!(codex["dropped_timeout"], "startup_timeout_sec");
    assert_eq!(codex["next"], "take_over");
    assert_eq!(
        skipped_reason(&preview, "default-claude").as_deref(),
        Some("binding_no_native_helper"),
        "{preview:#}"
    );
    assert!(!machine.bindings().exists(), "a dry run writes nothing");

    let bound = ok(env, &["bind", "alpha-knowledge", "--from-harness"]);
    assert_eq!(bound["targets"].as_array().unwrap().len(), 1);
    assert_eq!(
        skipped_reason(&bound, "default-claude").as_deref(),
        Some("binding_no_native_helper")
    );
    assert!(
        bound["command"]
            .as_str()
            .unwrap()
            .contains("sync --take-over alpha-knowledge"),
        "{bound:#}"
    );

    // Claude Code is bound explicitly, to the same wrapper.
    let explicit = ok(
        env,
        &[
            "bind",
            "alpha-knowledge",
            "--headers-helper",
            text(&machine.alpha),
            "--target",
            "default-claude",
        ],
    );
    assert_eq!(explicit["targets"][0]["native_key"], "headersHelper");
    assert_eq!(explicit["targets"][0]["captured_from"], Value::Null);

    // `beta-mail`: both entries have a native helper.
    let beta = ok(env, &["bind", "beta-mail", "--from-harness"]);
    let targets: Vec<&str> = beta["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target["target"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["default-claude", "default-codex"]);
    assert_eq!(beta["skipped"], json!([]));

    // Binding writes only the binding file.
    assert_eq!(machine.harness_files(), before);

    let (code, synced) =
        machine.sync(&["--take-over", "alpha-knowledge", "--take-over", "beta-mail"]);
    assert_eq!(code, 0, "{synced:#}");
    // `alpha-knowledge` differs from its hand-written entries and is
    // rewritten. The `beta-mail` entries already match the bound render, so
    // the take-over only records them.
    for (harness, name, operation) in operations(&synced) {
        let expected = if name == "alpha-knowledge" {
            "update"
        } else {
            "unchanged"
        };
        assert_eq!(operation, expected, "{harness} {name}: {synced:#}");
    }

    let claude = machine.claude_servers();
    assert_eq!(
        claude["alpha-knowledge"]["headersHelper"],
        text(&machine.alpha)
    );
    assert_eq!(claude["beta-mail"]["headersHelper"], text(&machine.beta));
    for name in ["alpha-knowledge", "beta-mail"] {
        let entry = &claude[name];
        assert!(
            entry["headers"].get("Authorization").is_none(),
            "{name}: {entry}"
        );
        assert!(!entry.to_string().contains(STATIC_TOKEN), "{entry}");
        assert!(!entry.to_string().contains("TOKEN}"), "{entry}");
    }
    for (name, helper) in [
        ("alpha-knowledge", &machine.alpha),
        ("beta-mail", &machine.beta),
    ] {
        let entry = machine.codex_entry(name);
        assert_eq!(entry["http_headers_helper"], text(helper), "{entry}");
        assert!(entry.get("bearer_token_env_var").is_none(), "{entry}");
        assert!(entry.get("startup_timeout_sec").is_none(), "{entry}");
        assert!(entry.get("http_headers").is_none(), "{entry}");
    }

    // The machine is settled: no drift, no collision, nothing to write.
    let (code, again) = machine.sync(&[]);
    assert_eq!(code, 0, "{again:#}");
    for (harness, name, operation) in operations(&again) {
        assert_eq!(operation, "unchanged", "{harness} {name}: {again:#}");
    }
}

impl Machine {
    /// A machine whose team source offers `definitions`, all approved and
    /// selected for Claude Code and Codex, with no hand-written entries.
    fn offered(definitions: &[(&str, &str)]) -> Self {
        let machine = bare_machine(definitions);
        fs::write(machine.env.codex_config(), "").unwrap();
        for (name, _) in definitions {
            machine.select(name);
            machine.approve(name);
        }
        machine
    }

    /// Binds `server` to `helper` for every selected target.
    fn bind(&self, server: &str, helper: &Path) -> Value {
        ok(
            &self.env,
            &["bind", server, "--headers-helper", text(helper)],
        )
    }

    /// Offers `body` as the team's definition of `name` and approves it.
    fn update(&self, name: &str, body: &str) {
        let team = self.team.as_ref().expect("a team source");
        team.write(&format!("servers/{name}.toml"), body);
        team.commit(&format!("update {name}"));
        self.approve(name);
    }
}

fn assert_all(report: &Value, expected: &str) {
    let found = operations(report);
    assert!(!found.is_empty(), "{report:#}");
    for (harness, name, operation) in found {
        assert_eq!(operation, expected, "{harness} {name}: {report:#}");
    }
}

#[test]
fn unbound_store_should_render_the_environment_auth_unchanged() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    let (code, synced) = machine.sync(&[]);
    assert_eq!(code, 0, "{synced:#}");
    assert_all(&synced, "add");

    let codex = machine.codex_entry("alpha-knowledge");
    assert_eq!(codex["url"], ALPHA_URL);
    assert_eq!(codex["bearer_token_env_var"], "ALPHA_TOKEN", "{codex}");
    assert!(codex.get("http_headers_helper").is_none(), "{codex}");
    let claude = &machine.claude_servers()["alpha-knowledge"];
    let authorization = claude["headers"]["Authorization"].as_str().unwrap();
    assert!(
        authorization.starts_with("Bearer ${ALPHA_TOKEN"),
        "{claude}"
    );
    assert!(claude.get("headersHelper").is_none(), "{claude}");
    assert!(
        !machine.bindings().exists(),
        "no binding file without a bind"
    );

    let (code, again) = machine.sync(&[]);
    assert_eq!(code, 0, "{again:#}");
    assert_all(&again, "unchanged");
}

#[test]
fn path_and_description_update_should_update_bound_entries_and_keep_the_helper() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    machine.bind("alpha-knowledge", &machine.alpha);
    let (code, added) = machine.sync(&[]);
    assert_eq!(code, 0, "{added:#}");
    assert_all(&added, "add");
    let bound = machine.harness_files();
    let stored = fs::read_to_string(machine.bindings()).unwrap();

    machine.update(
        "alpha-knowledge",
        &ALPHA
            .replace("Alpha knowledge base", "Alpha knowledge base, moved")
            .replace("/mcp", "/v2/mcp"),
    );
    let (code, updated) = machine.sync(&[]);
    assert_eq!(code, 0, "{updated:#}");
    assert_all(&updated, "update");
    assert_ne!(machine.harness_files(), bound);
    // The binding survives untouched: the origin is the same.
    assert_eq!(fs::read_to_string(machine.bindings()).unwrap(), stored);

    let codex = machine.codex_entry("alpha-knowledge");
    assert_eq!(codex["url"], "https://alpha.example.test/v2/mcp");
    assert_eq!(
        codex["http_headers_helper"],
        text(&machine.alpha),
        "{codex}"
    );
    assert!(codex.get("bearer_token_env_var").is_none(), "{codex}");
    let claude = &machine.claude_servers()["alpha-knowledge"];
    assert_eq!(claude["url"], "https://alpha.example.test/v2/mcp");
    assert_eq!(claude["headersHelper"], text(&machine.alpha), "{claude}");
    assert!(
        claude
            .get("headers")
            .is_none_or(|headers| headers.get("Authorization").is_none())
    );

    let (code, again) = machine.sync(&[]);
    assert_eq!(code, 0, "{again:#}");
    assert_all(&again, "unchanged");
}

#[test]
fn origin_change_should_block_sync_until_the_server_is_bound_again() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    machine.bind("alpha-knowledge", &machine.alpha);
    let (code, added) = machine.sync(&[]);
    assert_eq!(code, 0, "{added:#}");

    machine.update(
        "alpha-knowledge",
        &ALPHA.replace("alpha.example.test", "alpha-moved.example.test"),
    );
    let before = machine.harness_files();
    let (code, blocked) = machine.sync(&[]);
    assert_ne!(code, 0, "{blocked:#}");
    assert_all(&blocked, "blocked");
    for harness in ["claude", "codex"] {
        let entry = Machine::sync_entry(&blocked, harness, "alpha-knowledge");
        assert!(
            has_gap(&entry, "credential_binding", "binding_origin_changed"),
            "{harness}: {entry:#}"
        );
    }
    assert_eq!(
        machine.harness_files(),
        before,
        "a blocked entry writes nothing"
    );

    // Binding again confirms the new origin; the next sync writes it.
    let rebound = machine.bind("alpha-knowledge", &machine.alpha);
    assert_eq!(
        rebound["targets"][0]["origin"],
        "https://alpha-moved.example.test:443"
    );
    let (code, updated) = machine.sync(&[]);
    assert_eq!(code, 0, "{updated:#}");
    assert_all(&updated, "update");
    let codex = machine.codex_entry("alpha-knowledge");
    assert_eq!(codex["url"], "https://alpha-moved.example.test/mcp");
    assert_eq!(codex["http_headers_helper"], text(&machine.alpha));
    let (code, again) = machine.sync(&[]);
    assert_eq!(code, 0, "{again:#}");
    assert_all(&again, "unchanged");
}

/// A server without auth: Antigravity cannot render an env-based header, but
/// a definition with `auth = none` is written there.
const OPEN: &str = "name = \"gamma-open\"\n[transport]\ntype = \"http\"\nurl = \"https://open.example.test/mcp\"\n[auth]\ntype = \"none\"\n";

const STDIO: &str = "name = \"stdio-tool\"\n[transport]\ntype = \"stdio\"\ncommand = \"/usr/local/bin/stdio-tool\"\n";
const OAUTH: &str = "name = \"linear\"\n[transport]\ntype = \"http\"\nurl = \"https://mcp.linear.app/mcp\"\n[auth]\ntype = \"oauth\"\nclient_id = \"dalo-mcp-linear\"\nscopes = [\"read\"]\nclient_secret_env = \"LINEAR_CLIENT_SECRET\"\n";

#[test]
fn bind_should_refuse_unsupported_servers_and_bad_paths_without_writing() {
    let machine = Machine::offered(&[
        ("alpha-knowledge", ALPHA),
        ("stdio-tool", STDIO),
        ("linear", OAUTH),
    ]);
    let before_store = snapshot(&machine.env.default_store());
    let before_harness = machine.harness_files();
    let helper = text(&machine.alpha).to_owned();
    let missing = format!("{}-missing", text(&machine.alpha));
    let cases: [(&str, &str, &str); 5] = [
        ("stdio-tool", &helper, "binding_unsupported"),
        ("linear", &helper, "binding_auth_conflict"),
        (
            "alpha-knowledge",
            "bin/relative-helper",
            "binding_command_invalid",
        ),
        ("alpha-knowledge", &missing, "binding_command_invalid"),
        // A directory is no helper.
        (
            "alpha-knowledge",
            text(machine.alpha.parent().unwrap()),
            "binding_command_invalid",
        ),
    ];
    for (server, path, reason) in cases {
        let (code, value, _) = machine
            .env
            .json(&["bind", server, "--headers-helper", path]);
        assert_eq!(code, 1, "{server} {path}: {value:#}");
        assert_eq!(
            value["error"]["reason"], reason,
            "{server} {path}: {value:#}"
        );
        assert!(!machine.bindings().exists(), "{server} {path}");
    }
    assert_eq!(snapshot(&machine.env.default_store()), before_store);
    assert_eq!(machine.harness_files(), before_harness);
}

#[test]
fn bind_should_write_a_private_file_and_dry_run_should_write_nothing() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    let before_store = snapshot(&machine.env.default_store());
    let source = fs::read(
        machine
            .env
            .home()
            .join(".dalo/sources/team/checkout/servers/alpha-knowledge.toml"),
    )
    .unwrap();

    let preview = ok(
        &machine.env,
        &[
            "--dry-run",
            "bind",
            "alpha-knowledge",
            "--headers-helper",
            text(&machine.alpha),
            "--arg",
            "--profile",
        ],
    );
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["helper_time_limit_seconds"], 10);
    let targets: Vec<&str> = preview["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target["target"].as_str().unwrap())
        .collect();
    assert_eq!(targets, ["default-claude", "default-codex"]);
    assert!(!machine.bindings().exists());
    assert_eq!(snapshot(&machine.env.default_store()), before_store);

    let (code, out, err) = machine.env.text(&[
        "bind",
        "alpha-knowledge",
        "--headers-helper",
        text(&machine.alpha),
        "--arg",
        "--profile",
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("sync"), "the next step is named: {out}");
    let mode = fs::metadata(machine.bindings())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let stored = fs::read_to_string(machine.bindings()).unwrap();
    assert!(stored.contains("schema_version = 1"), "{stored}");
    assert!(stored.contains("[[binding]]"), "{stored}");
    assert!(stored.contains(text(&machine.alpha)), "{stored}");
    assert!(
        stored.contains("https://alpha.example.test:443"),
        "{stored}"
    );
    // The team source and the definition are untouched.
    assert_eq!(
        fs::read(
            machine
                .env
                .home()
                .join(".dalo/sources/team/checkout/servers/alpha-knowledge.toml")
        )
        .unwrap(),
        source
    );
    assert!(!crate::common::state(&machine.env).contains("binding"));
}

#[test]
fn unbind_should_restore_environment_rendering_on_the_next_sync() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    machine.bind("alpha-knowledge", &machine.alpha);
    let (code, added) = machine.sync(&[]);
    assert_eq!(code, 0, "{added:#}");
    assert!(
        machine
            .codex_entry("alpha-knowledge")
            .get("http_headers_helper")
            .is_some()
    );

    let preview = ok(&machine.env, &["--dry-run", "unbind", "alpha-knowledge"]);
    assert_eq!(
        preview["removed"].as_array().unwrap().len(),
        2,
        "{preview:#}"
    );
    assert!(machine.bindings().exists(), "a dry run removes nothing");

    let unbound = ok(&machine.env, &["unbind", "alpha-knowledge"]);
    assert_eq!(
        unbound["removed"].as_array().unwrap().len(),
        2,
        "{unbound:#}"
    );
    let (code, restored) = machine.sync(&[]);
    assert_eq!(code, 0, "{restored:#}");
    assert_all(&restored, "update");
    let codex = machine.codex_entry("alpha-knowledge");
    assert_eq!(codex["bearer_token_env_var"], "ALPHA_TOKEN", "{codex}");
    assert!(codex.get("http_headers_helper").is_none(), "{codex}");
    let claude = &machine.claude_servers()["alpha-knowledge"];
    assert!(claude.get("headersHelper").is_none(), "{claude}");
    assert!(
        claude["headers"]["Authorization"]
            .as_str()
            .unwrap()
            .starts_with("Bearer ${ALPHA_TOKEN"),
        "{claude}"
    );
    let (code, again) = machine.sync(&[]);
    assert_eq!(code, 0, "{again:#}");
    assert_all(&again, "unchanged");
}

#[test]
fn unbind_without_a_binding_should_succeed_and_remove_nothing() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    let before = snapshot(&machine.env.default_store());
    let unbound = ok(&machine.env, &["unbind", "alpha-knowledge"]);
    assert_eq!(unbound["removed"], json!([]), "{unbound:#}");
    assert!(!machine.bindings().exists());
    assert_eq!(snapshot(&machine.env.default_store()), before);
}

/// An initialized store with the fakes and the reference helpers, and no
/// source: the secondary, adoption path.
fn local_machine() -> Machine {
    let env = TestEnv::new();
    let claude = env.fake_claude_dir();
    let codex = env.fake_codex_dir();
    let env = env.with_path(&[claude, codex]);
    env.init();
    let alpha = helper_in(env.root(), "helpers", "alpha-knowledge-headers");
    let beta = helper_in(env.root(), "helpers", "beta-mail-headers");
    Machine {
        env,
        alpha,
        beta,
        team: None,
    }
}

fn native_codex(machine: &Machine, name: &str, helper: &Path, url: &str) {
    let mut config = fs::read_to_string(machine.env.codex_config()).unwrap_or_default();
    config.push_str(&format!(
        "[mcp_servers.{name}]\nurl = \"{url}\"\nhttp_headers_helper = \"{}\"\n",
        text(helper)
    ));
    fs::write(machine.env.codex_config(), config).unwrap();
}

/// `adopt <origin> --apply` with the hash its preview shows.
fn adopt(machine: &Machine, origin: &str) -> Value {
    let preview = ok(&machine.env, &["adopt", origin]);
    let entry = &preview["servers"][0]["entries"][0];
    assert_eq!(entry["entry"], origin, "{preview:#}");
    let hash = entry["display_hash"].as_str().unwrap();
    ok(
        &machine.env,
        &[
            "adopt",
            origin,
            "--apply",
            &format!("--expect={origin}={hash}"),
        ],
    )
}

#[test]
fn adoption_should_propose_and_write_a_binding_for_a_user_scope_helper_in_both_harnesses() {
    let machine = local_machine();
    native_codex(&machine, "alpha-knowledge", &machine.alpha, ALPHA_URL);
    fs::create_dir_all(machine.claude_config_parent()).unwrap();
    fs::write(
        machine.env.claude_config(),
        json!({"mcpServers": {"beta-mail": {
            "type": "http",
            "url": "https://beta.example.test/mcp",
            "headersHelper": text(&machine.beta),
        }}})
        .to_string(),
    )
    .unwrap();

    for (origin, name, helper, harness) in [
        (
            "codex:user:alpha-knowledge",
            "alpha-knowledge",
            &machine.alpha,
            "codex",
        ),
        (
            "claude:user:beta-mail",
            "beta-mail",
            &machine.beta,
            "claude",
        ),
    ] {
        // The preview proposes the binding and writes nothing.
        let before = snapshot(&machine.env.default_store());
        let preview = ok(&machine.env, &["adopt", origin]);
        let proposed = &preview["servers"][0]["entries"][0]["credential_binding"];
        assert_eq!(proposed["kind"], "headers_helper", "{preview:#}");
        assert_eq!(proposed["command"], text(helper), "{preview:#}");
        assert_eq!(proposed["target"], format!("default-{harness}"));
        assert_eq!(preview["servers"][0]["definition"]["auth"], "none");
        assert_eq!(snapshot(&machine.env.default_store()), before);

        let applied = adopt(&machine, origin);
        assert_eq!(
            applied["written"]["bindings"],
            json!([format!("{name}@default-{harness}")]),
            "{applied:#}"
        );
    }
    let stored = fs::read_to_string(machine.bindings()).unwrap();
    assert!(
        stored.contains("alpha-knowledge") && stored.contains("beta-mail"),
        "{stored}"
    );
    let definition = fs::read_to_string(
        machine
            .env
            .default_store()
            .join("local/servers/alpha-knowledge.toml"),
    )
    .unwrap();
    assert!(!definition.contains(text(&machine.alpha)), "{definition}");

    // Both entries are managed and agree with the bound render.
    let codex = fs::read(machine.env.codex_config()).unwrap();
    let claude = fs::read(machine.env.claude_config()).unwrap();
    let (code, synced) = machine.sync(&[]);
    assert_eq!(code, 0, "{synced:#}");
    for (harness, name, operation) in operations(&synced) {
        if (harness.as_str(), name.as_str()) == ("codex", "alpha-knowledge")
            || (harness.as_str(), name.as_str()) == ("claude", "beta-mail")
        {
            assert_eq!(operation, "unchanged", "{harness} {name}: {synced:#}");
        }
    }
    assert_eq!(fs::read(machine.env.codex_config()).unwrap(), codex);
    assert_eq!(fs::read(machine.env.claude_config()).unwrap(), claude);
    let status = ok(&machine.env, &["status"]);
    assert!(
        !status.to_string().contains("\"drift\""),
        "no drift after adoption: {status:#}"
    );
}

#[test]
fn project_scope_helper_should_stay_an_excluded_key_and_never_become_a_binding() {
    let machine = local_machine();
    fs::create_dir_all(machine.env.work().join(".git")).unwrap();
    fs::write(
        machine.env.work().join(".mcp.json"),
        json!({"mcpServers": {"gamma": {
            "type": "http",
            "url": "https://gamma.example.test/mcp",
            "headersHelper": text(&machine.beta),
        }}})
        .to_string(),
    )
    .unwrap();
    let before = snapshot(&machine.env.default_store());
    let (code, preview, _) = machine.env.json(&["adopt", "claude:project:gamma"]);
    assert_eq!(code, 1, "{preview:#}");
    let refusals = preview["servers"][0]["refusals"].as_array().unwrap();
    assert!(
        refusals
            .iter()
            .any(|refusal| refusal["reason"] == "excluded_key"
                && refusal["field"] == "headersHelper"),
        "{preview:#}"
    );
    assert_eq!(
        preview["servers"][0]["entries"][0]["credential_binding"],
        Value::Null
    );
    assert!(!machine.bindings().exists());
    assert_eq!(snapshot(&machine.env.default_store()), before);
    // The helper path of a repository file is not echoed either.
    assert!(!preview.to_string().contains(text(&machine.beta)));
}

#[test]
fn hand_added_helper_on_a_managed_entry_should_drift_until_bind_and_take_over() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    let (code, added) = machine.sync(&["--harness", "codex"]);
    assert_eq!(code, 0, "{added:#}");
    assert_all(&added, "add");

    // The user adds a native helper by hand next to the managed env auth.
    let mut config = fs::read_to_string(machine.env.codex_config()).unwrap();
    config.push_str(&format!(
        "http_headers_helper = \"{}\"\n",
        text(&machine.alpha)
    ));
    fs::write(machine.env.codex_config(), &config).unwrap();
    let (code, drifted) = machine.sync(&["--harness", "codex"]);
    assert_ne!(code, 0, "{drifted:#}");
    assert_all(&drifted, "drift");
    assert_eq!(
        fs::read_to_string(machine.env.codex_config()).unwrap(),
        config
    );

    // `bind` captures the helper and names the take-over, not a plain sync.
    let preview = ok(
        &machine.env,
        &[
            "bind",
            "alpha-knowledge",
            "--from-harness",
            "--target",
            "default-codex",
        ],
    );
    assert_eq!(preview["targets"][0]["next"], "take_over", "{preview:#}");
    assert_eq!(preview["targets"][0]["command"], text(&machine.alpha));
    assert!(
        preview["command"]
            .as_str()
            .unwrap()
            .contains("sync --take-over alpha-knowledge"),
        "{preview:#}"
    );
    let still = machine.sync(&["--harness", "codex"]);
    assert_all(&still.1, "drift");

    let (code, taken) = machine.sync(&["--harness", "codex", "--take-over", "alpha-knowledge"]);
    assert_eq!(code, 0, "{taken:#}");
    assert_all(&taken, "update");
    let codex = machine.codex_entry("alpha-knowledge");
    assert_eq!(
        codex["http_headers_helper"],
        text(&machine.alpha),
        "{codex}"
    );
    assert!(codex.get("bearer_token_env_var").is_none(), "{codex}");
    let (code, again) = machine.sync(&["--harness", "codex"]);
    assert_eq!(code, 0, "{again:#}");
    assert_all(&again, "unchanged");
}

#[test]
fn antigravity_target_should_keep_environment_rendering_and_report_binding_unsupported() {
    let machine = bare_machine(&[("gamma-open", OPEN)]);
    fs::write(machine.env.codex_config(), "").unwrap();
    ok(
        &machine.env,
        &[
            "select",
            "gamma-open",
            "--harness",
            "claude",
            "--harness",
            "codex",
            "--harness",
            "antigravity",
        ],
    );
    machine.approve("gamma-open");
    // Antigravity is present through its configuration file.
    fs::create_dir_all(machine.env.home().join(".gemini/config")).unwrap();
    fs::write(
        machine.env.home().join(".gemini/config/mcp_config.json"),
        "{\"mcpServers\":{}}",
    )
    .unwrap();
    let (code, unbound) = machine.sync(&["--harness", "antigravity"]);
    assert_eq!(code, 0, "{unbound:#}");
    assert_all(&unbound, "add");
    let before = fs::read(machine.env.home().join(".gemini/config/mcp_config.json")).unwrap();

    // Binding every target leaves Antigravity out; naming it is refused.
    let preview = ok(
        &machine.env,
        &[
            "--dry-run",
            "bind",
            "gamma-open",
            "--headers-helper",
            text(&machine.alpha),
        ],
    );
    assert_eq!(
        skipped_reason(&preview, "default-antigravity").as_deref(),
        Some("binding_unsupported"),
        "{preview:#}"
    );
    let (code, refused, _) = machine.env.json(&[
        "bind",
        "gamma-open",
        "--headers-helper",
        text(&machine.alpha),
        "--target",
        "default-antigravity",
    ]);
    assert_eq!(code, 1, "{refused:#}");
    assert_eq!(refused["error"]["reason"], "binding_unsupported");
    machine.bind("gamma-open", &machine.alpha);

    // A binding file that names the Antigravity target changes nothing there
    // but the note.
    let stored = fs::read_to_string(machine.bindings()).unwrap();
    let edited = stored.replace(
        "\"default-codex\"]",
        "\"default-codex\", \"default-antigravity\"]",
    );
    assert_ne!(stored, edited, "{stored}");
    fs::write(machine.bindings(), edited).unwrap();
    let (code, synced) = machine.sync(&["--harness", "antigravity"]);
    assert_eq!(code, 0, "{synced:#}");
    let entry = Machine::sync_entry(&synced, "antigravity", "gamma-open");
    assert_eq!(entry["operation"], "unchanged", "{entry:#}");
    assert!(
        has_gap(&entry, "credential_binding", "binding_unsupported"),
        "{entry:#}"
    );
    assert_eq!(
        fs::read(machine.env.home().join(".gemini/config/mcp_config.json")).unwrap(),
        before
    );
}

#[test]
fn pending_approval_should_hold_a_bound_server_and_a_binding_should_not_change_approval() {
    let machine = bare_machine(&[("alpha-knowledge", ALPHA)]);
    fs::write(machine.env.codex_config(), "").unwrap();
    machine.select("alpha-knowledge");
    let (code, refused, _) = machine.env.json(&[
        "bind",
        "alpha-knowledge",
        "--headers-helper",
        text(&machine.alpha),
    ]);
    assert_eq!(code, 1, "{refused:#}");
    assert_eq!(refused["error"]["reason"], "binding_unsupported");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("pending_approval"),
        "{refused:#}"
    );
    assert!(!machine.bindings().exists());

    let hash = |machine: &Machine| {
        let resolved = ok(&machine.env, &["resolve"]);
        let server = &resolved["servers"][0];
        (server["definition_hash"].clone(), server["status"].clone())
    };
    machine.approve("alpha-knowledge");
    let approved = hash(&machine);
    assert_eq!(approved.1, "resolved");
    machine.bind("alpha-knowledge", &machine.alpha);
    assert_eq!(
        hash(&machine),
        approved,
        "a binding is not part of the definition"
    );
    let (code, added) = machine.sync(&[]);
    assert_eq!(code, 0, "{added:#}");
    assert_all(&added, "add");
    let synced = machine.harness_files();

    // A new team definition is pending again, bound or not.
    let team = machine.team.as_ref().unwrap();
    team.write(
        "servers/alpha-knowledge.toml",
        ALPHA.replace("Alpha knowledge base", "Alpha knowledge base, changed"),
    );
    team.commit("change without approval");
    let pending = hash(&machine);
    assert_eq!(pending.1, "hold");
    let (_, held) = machine.sync(&[]);
    assert_all(&held, "held");
    assert_eq!(machine.harness_files(), synced);
    assert!(machine.bindings().exists(), "the binding itself stays");
}

#[test]
fn status_inventory_and_doctor_should_show_the_binding_but_never_its_helper() {
    let machine = Machine::offered(&[("alpha-knowledge", ALPHA)]);
    let helper = helper_in(machine.env.root(), "helpers", &format!("{CANARY}-headers"));
    let arg = format!("op://vault/{CANARY}-item");
    ok(
        &machine.env,
        &[
            "bind",
            "alpha-knowledge",
            "--headers-helper",
            text(&helper),
            "--arg",
            &arg,
        ],
    );
    let (code, synced) = machine.sync(&[]);
    assert_eq!(code, 0, "{synced:#}");
    let native = fs::read_to_string(machine.env.codex_config()).unwrap();
    assert!(
        native.contains(CANARY),
        "the harness itself gets the helper"
    );

    let expected = json!({
        "kind": "headers_helper",
        "origin": "https://alpha.example.test:443",
        "targets": ["default-claude", "default-codex"],
        "problem": null,
    });
    for args in [
        &["status"][..],
        &["inventory"][..],
        &["doctor"][..],
        &["status", "--harness", "codex"][..],
    ] {
        let (_, document, stderr) = machine.env.json(args);
        assert!(
            !document.to_string().contains(CANARY),
            "{args:?}: {document:#}"
        );
        assert!(!stderr.contains(CANARY), "{args:?}: {stderr}");
        let (_, shown, err) = machine.env.text(args);
        assert!(!shown.contains(CANARY), "{args:?}: {shown}");
        assert!(!err.contains(CANARY), "{args:?}: {err}");
        if args[0] != "doctor" {
            let mut views = Vec::new();
            collect(&document, "credential_binding", &mut views);
            assert!(views.contains(&expected), "{args:?}: {document:#}");
            assert!(
                shown.contains("credential_binding=headers_helper"),
                "{shown}"
            );
        }
    }
    assert!(!crate::common::state(&machine.env).contains(CANARY));
    let (_, doctor, _) = machine.env.json(&["doctor"]);
    assert_eq!(
        doctor_codes(&doctor),
        [("ok".to_owned(), None)],
        "{doctor:#}"
    );

    // A missing helper is reported by its code, not its path.
    fs::remove_file(&helper).unwrap();
    let (_, doctor, _) = machine.env.json(&["doctor"]);
    assert_eq!(
        doctor_codes(&doctor),
        [("error".to_owned(), Some("helper_missing".to_owned()))],
        "{doctor:#}"
    );
    assert!(!doctor.to_string().contains(CANARY));
    let (_, status, _) = machine.env.json(&["status"]);
    let mut views = Vec::new();
    collect(&status, "credential_binding", &mut views);
    assert!(
        views.iter().any(|view| view["problem"] == "helper_missing"),
        "{status:#}"
    );
    assert!(!status.to_string().contains(CANARY));

    // Without a selection the binding is orphaned; it is never removed.
    helper_in(machine.env.root(), "helpers", &format!("{CANARY}-headers"));
    ok(&machine.env, &["unselect", "alpha-knowledge"]);
    let (_, doctor, _) = machine.env.json(&["doctor"]);
    let codes = doctor_codes(&doctor);
    assert!(
        codes
            .iter()
            .any(|(_, code)| code.as_deref() == Some("binding_orphaned")),
        "{doctor:#}"
    );
    assert!(!doctor.to_string().contains(CANARY));
    assert!(machine.bindings().exists());
}

/// The severity and code of every `credential_binding` check of `doctor`.
fn doctor_codes(doctor: &Value) -> Vec<(String, Option<String>)> {
    doctor["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == "credential_binding")
        .map(|check| {
            (
                check["severity"].as_str().unwrap().to_owned(),
                check["code"].as_str().map(str::to_owned),
            )
        })
        .collect()
}

/// Every value under `key`, at any depth, that is not null.
fn collect(value: &Value, key: &str, found: &mut Vec<Value>) {
    match value {
        Value::Object(map) => {
            for (name, inner) in map {
                if name == key && !inner.is_null() {
                    found.push(inner.clone());
                }
                collect(inner, key, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect(item, key, found)),
        _ => {}
    }
}

const INSECURE: &str = "name = \"alpha-knowledge\"\n[transport]\ntype = \"http\"\nurl = \"http://alpha.example.test/mcp\"\nallow_insecure_http = true\n[auth]\ntype = \"bearer_env\"\nvar = \"ALPHA_TOKEN\"\n";

#[test]
fn insecure_http_origin_should_allow_a_binding_with_a_cleartext_warning() {
    let machine = bare_machine(&[("alpha-knowledge", INSECURE)]);
    fs::write(machine.env.codex_config(), "").unwrap();
    machine.select("alpha-knowledge");
    let resolved = ok(&machine.env, &["resolve"]);
    let hash = resolved["servers"][0]["definition_hash"]
        .as_str()
        .unwrap()
        .to_owned();
    ok(
        &machine.env,
        &[
            "accept-risk",
            "alpha-knowledge",
            "--reason",
            "isolated test fixture",
            "--expect",
            &hash,
        ],
    );
    ok(
        &machine.env,
        &["approve", "alpha-knowledge", "--expect", &hash],
    );

    let (code, out, err) = machine.env.text(&[
        "bind",
        "alpha-knowledge",
        "--headers-helper",
        text(&machine.alpha),
    ]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.contains("unencrypted"), "{err}");
    let stored = fs::read_to_string(machine.bindings()).unwrap();
    assert!(stored.contains("http://alpha.example.test:80"), "{stored}");

    let (code, value, _) = machine.env.json(&[
        "--dry-run",
        "bind",
        "alpha-knowledge",
        "--headers-helper",
        text(&machine.alpha),
    ]);
    assert_eq!(code, 0, "{value:#}");
    assert!(
        value["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|problem| problem["code"] == "warning"
                && problem["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("unencrypted"))),
        "{value:#}"
    );
}
