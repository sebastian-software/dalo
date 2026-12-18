//! In-process tests of `bind --from-harness`, of adoption proposing a
//! binding, and of the redacted binding views of `status`, `inventory` and
//! `doctor`.

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use clap::Parser;
use serde_json::{Value, json};

use crate::mcp::cli::{Cli, run_in_process};
use crate::mcp::store::Environment;

/// The canary of the redaction tests: it is in the helper's command and in
/// its arguments, and no redacted view may show it.
const CANARY: &str = "CANARY";

struct Fixture {
    temp: tempfile::TempDir,
    env: Environment,
    /// The `mcp` store `--store` names, relative to `temp`.
    store: PathBuf,
}

impl Fixture {
    /// An initialized store with a team source that offers `stellara`, an
    /// HTTP server with bearer auth.
    fn new() -> Self {
        Self::with_store("store")
    }

    /// [`Fixture::new`] with the `mcp` store at `store` below the temporary
    /// directory.
    fn with_store(store: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let work = temp.path().join("work");
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::create_dir_all(&work).unwrap();
        let env = Environment {
            home: Some(OsString::from(&home)),
            cwd: Some(work),
            ..Environment::default()
        };
        let fixture = Self {
            temp,
            env,
            store: PathBuf::from(store),
        };
        assert_eq!(fixture.run(&["init"]).0, 0);
        let team = fixture.temp.path().join("team");
        fs::create_dir_all(team.join("servers")).unwrap();
        fs::write(
            team.join("servers/stellara.toml"),
            "name = \"stellara\"\n[transport]\ntype = \"http\"\n\
             url = \"https://knowledge.example/mcp\"\n\
             [auth]\ntype = \"bearer_env\"\nvar = \"STELLARA_TOKEN\"\n",
        )
        .unwrap();
        let team = team.to_str().unwrap();
        let (code, _, err) =
            fixture.run(&["source", "add", team, "--id", "team", "--priority", "5"]);
        assert_eq!(code, 0, "{err}");
        fixture
    }

    /// A fixture without the team source and without selections.
    fn bare() -> Self {
        let fixture = Self::new();
        assert_eq!(fixture.run(&["source", "remove", "team"]).0, 0);
        fixture
    }

    fn run(&self, args: &[&str]) -> (u8, String, String) {
        let store = self.store();
        let cli = Cli::try_parse_from(
            ["dalo-mcp", "--store", store.to_str().unwrap()]
                .into_iter()
                .chain(args.iter().copied()),
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_in_process(&cli, &self.env, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    /// Runs with `--json`: the exit code and the report, or the error
    /// document of a failure without a report.
    fn json(&self, args: &[&str]) -> (u8, Value) {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let (code, out, err) = self.run(&all);
        if out.is_empty() {
            assert_ne!(code, 0, "a success prints its report: {err}");
            return (code, serde_json::from_str(&err).unwrap());
        }
        (code, serde_json::from_str(&out).unwrap())
    }

    fn store(&self) -> PathBuf {
        self.temp.path().join(&self.store)
    }

    fn bindings(&self) -> PathBuf {
        self.store().join("bindings.toml")
    }

    fn codex_config(&self) -> PathBuf {
        self.temp.path().join("home/.codex/config.toml")
    }

    fn claude_config(&self) -> PathBuf {
        self.temp.path().join("home/.claude.json")
    }

    /// An executable helper in a private directory.
    fn helper(&self, name: &str) -> PathBuf {
        let bin = self.temp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let helper = bin.join(name);
        fs::write(&helper, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        helper
    }
}

fn path(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// The doctor checks of one id.
fn checks<'a>(doctor: &'a Value, id: &str) -> Vec<&'a Value> {
    doctor["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|check| check["check"] == id)
        .collect()
}

fn codes(checks: &[&Value]) -> Vec<String> {
    checks
        .iter()
        .filter_map(|check| check["code"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn from_harness_should_capture_the_codex_user_scope_helper() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let helper = f.helper("stellara-headers");
    fs::write(
        f.codex_config(),
        format!(
            "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
             http_headers_helper = \"{} --profile 'work'\"\nstartup_timeout_sec = 65\n",
            path(&helper)
        ),
    )
    .unwrap();

    let (code, preview) = f.json(&["--dry-run", "bind", "stellara", "--from-harness"]);
    assert_eq!(code, 0, "{preview:#}");
    assert!(!f.bindings().exists());
    assert_eq!(preview["from_harness"], true);
    assert_eq!(preview["credential_binding"]["command"], Value::Null);
    let target = &preview["targets"][0];
    assert_eq!(target["target"], "default-codex");
    assert_eq!(target["captured_from"], "user");
    assert_eq!(target["command"], path(&helper));
    assert_eq!(target["args"], json!(["--profile", "work"]));
    assert_eq!(target["dropped_timeout"], "startup_timeout_sec");
    assert_eq!(target["next"], "take_over");
    assert_eq!(preview["skipped"], json!([]));

    let (code, out, _) = f.run(&["bind", "stellara", "--from-harness"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("captured from the user-scope entry"), "{out}");
    let stored = fs::read_to_string(f.bindings()).unwrap();
    assert!(stored.contains("targets = [\"default-codex\"]"), "{stored}");
    // The timeout is not captured.
    assert!(!stored.contains("startup_timeout_sec"), "{stored}");
}

#[test]
fn from_harness_should_list_targets_without_a_usable_helper() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara"]).0, 0);
    let reason = |value: &Value| value["error"]["reason"].clone();

    // No entry anywhere: nothing to capture.
    let (code, value) = f.json(&["bind", "stellara", "--from-harness"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(reason(&value), "binding_no_native_helper");
    assert!(!f.bindings().exists());

    // A relative helper and an entry with only a static header.
    fs::write(
        f.codex_config(),
        "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
         http_headers_helper = \"bin/helper\"\n",
    )
    .unwrap();
    fs::write(
        f.claude_config(),
        r#"{"mcpServers":{"stellara":{"type":"http","url":"https://knowledge.example/mcp","headers":{"Authorization":"Bearer x"}}}}"#,
    )
    .unwrap();
    let (code, value) = f.json(&["bind", "stellara", "--from-harness"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(reason(&value), "binding_no_native_helper");

    // One usable target is bound; the other is listed with the manual hint.
    let helper = f.helper("stellara-headers");
    fs::write(
        f.codex_config(),
        format!(
            "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
             http_headers_helper = \"{}\"\n",
            path(&helper)
        ),
    )
    .unwrap();
    let (code, preview) = f.json(&["--dry-run", "bind", "stellara", "--from-harness"]);
    assert_eq!(code, 0, "{preview:#}");
    assert_eq!(preview["targets"][0]["target"], "default-codex");
    let skipped = preview["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .find(|skip| skip["target"] == "default-claude")
        .unwrap();
    assert_eq!(skipped["target"], "default-claude");
    assert_eq!(skipped["reason"], "binding_no_native_helper");
    assert_eq!(skipped["why"], "its entry has no header helper");
    // The command carries the store flag of the call.
    let command = skipped["command"].as_str().unwrap();
    assert!(
        command.starts_with("dalo --store ")
            && command
                .ends_with(" mcp bind stellara --headers-helper <path> --target default-claude"),
        "{command}"
    );
    let (_, text, _) = f.run(&["--dry-run", "bind", "stellara", "--from-harness"]);
    assert!(
        text.contains("bind it with: dalo --store ")
            && text.contains(" mcp bind stellara --headers-helper <path>"),
        "{text}"
    );

    // A captured helper that cannot run is listed, not bound, and the
    // refusal says why: it outranks the target that has no helper at all.
    fs::remove_file(&helper).unwrap();
    let (code, value) = f.json(&["bind", "stellara", "--from-harness"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(reason(&value), "binding_command_invalid");
    let message = value["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains("does not exist"), "{value:#}");
    assert!(!message.contains(path(&helper)), "{value:#}");
    assert!(!f.bindings().exists());

    // The manual form and the harness form exclude each other.
    assert!(
        Cli::try_parse_from([
            "dalo-mcp",
            "bind",
            "stellara",
            "--from-harness",
            "--headers-helper",
            "/x"
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["dalo-mcp", "bind", "stellara"]).is_err());
}

#[test]
fn from_harness_should_capture_a_claude_local_scope_helper_with_a_notice() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara", "--harness", "claude"]).0, 0);
    let helper = f.helper("claude-headers");
    let project = f.temp.path().join("project");
    let entry = json!({
        "type": "http",
        "url": "https://knowledge.example/mcp",
        "headersHelper": format!("{} stellara", path(&helper)),
    });
    // The project's `.mcp.json` is never a capture source.
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join(".mcp.json"),
        json!({ "mcpServers": { "stellara": entry } }).to_string(),
    )
    .unwrap();
    fs::write(
        f.claude_config(),
        json!({ "projects": { path(&project): { "mcpServers": { "stellara": entry } } } })
            .to_string(),
    )
    .unwrap();

    let (code, preview) = f.json(&["--dry-run", "bind", "stellara", "--from-harness"]);
    assert_eq!(code, 0, "{preview:#}");
    let target = &preview["targets"][0];
    assert_eq!(target["target"], "default-claude");
    assert_eq!(target["native_key"], "headersHelper");
    assert_eq!(target["captured_from"], "local");
    assert_eq!(target["args"], json!(["stellara"]));
    let notice = preview["notices"][0].as_str().unwrap();
    assert!(notice.contains(path(&project)), "{notice}");
    assert!(
        notice.contains("shadowed by a local-scope entry"),
        "{notice}"
    );

    // Several projects with different helpers are not guessed between.
    let other = f.temp.path().join("other");
    let mut second = entry.clone();
    second["headersHelper"] = json!(path(&helper));
    fs::write(
        f.claude_config(),
        json!({ "projects": {
            path(&project): { "mcpServers": { "stellara": entry } },
            path(&other): { "mcpServers": { "stellara": second } },
        } })
        .to_string(),
    )
    .unwrap();
    let (code, value) = f.json(&["bind", "stellara", "--from-harness"]);
    assert_eq!(code, 1, "{value:#}");
    assert_eq!(value["error"]["reason"], "binding_no_native_helper");
    assert!(!f.bindings().exists());
}

/// The redaction canary: once a helper with `CANARY` in its command and
/// arguments is bound and synced, `status`, `inventory` and `doctor` show the
/// binding only as kind, origin and targets, in JSON and in text.
#[test]
fn binding_views_should_never_show_the_helper_command_or_args() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let helper = f.helper(&format!("{CANARY}-headers"));
    // Codex is present through its config file.
    fs::write(f.codex_config(), "").unwrap();
    let (code, value) = f.json(&[
        "bind",
        "stellara",
        "--headers-helper",
        path(&helper),
        "--arg",
        &format!("op://vault/{CANARY}"),
    ]);
    assert_eq!(code, 0, "{value:#}");
    let (code, value) = f.json(&["sync"]);
    assert_eq!(code, 0, "{value:#}");
    let written = fs::read_to_string(f.codex_config()).unwrap();
    assert!(written.contains(CANARY), "the harness gets the helper");

    let expected = json!({
        "kind": "headers_helper",
        "origin": "https://knowledge.example:443",
        "targets": ["default-codex"],
        "problem": null,
    });
    let views = |document: &Value, key: &str| -> Vec<Value> {
        let mut found = Vec::new();
        collect(document, key, &mut found);
        found
    };
    for args in [
        &["status"][..],
        &["inventory"][..],
        &["doctor"][..],
        &["status", "--harness", "codex"][..],
    ] {
        let (_, document) = f.json(args);
        let rendered = document.to_string();
        assert!(!rendered.contains(CANARY), "{args:?}: {rendered}");
        let (_, text, err) = f.run(args);
        assert!(!text.contains(CANARY), "{args:?}: {text}");
        assert!(!err.contains(CANARY), "{args:?}: {err}");
        if args[0] != "doctor" {
            assert!(
                views(&document, "credential_binding").contains(&expected),
                "{args:?}: {document:#}"
            );
            assert!(text.contains("credential_binding=headers_helper"), "{text}");
        }
    }
    let (_, doctor) = f.json(&["doctor"]);
    let found = checks(&doctor, "credential_binding");
    assert_eq!(found.len(), 1, "{doctor:#}");
    assert_eq!(found[0]["severity"], "ok", "{doctor:#}");

    // The helper's problems surface without its path.
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o722)).unwrap();
    let (_, doctor) = f.json(&["doctor"]);
    let found = checks(&doctor, "credential_binding");
    assert_eq!(codes(&found), ["helper_writable"], "{doctor:#}");
    assert!(!doctor.to_string().contains(CANARY));
    fs::remove_file(&helper).unwrap();
    let (_, doctor) = f.json(&["doctor"]);
    let found = checks(&doctor, "credential_binding");
    assert_eq!(codes(&found), ["helper_missing"], "{doctor:#}");
    assert_eq!(found[0]["severity"], "error");
    assert!(!doctor.to_string().contains(CANARY));
    let (_, status) = f.json(&["status"]);
    assert!(!status.to_string().contains(CANARY));
    assert!(
        views(&status, "credential_binding")
            .iter()
            .any(|view| view["problem"] == "helper_missing"),
        "{status:#}"
    );

    // A binding whose target no longer selects the server is orphaned.
    f.helper(&format!("{CANARY}-headers"));
    assert_eq!(f.run(&["unselect", "stellara"]).0, 0);
    let (_, doctor) = f.json(&["doctor"]);
    let found = checks(&doctor, "credential_binding");
    assert_eq!(codes(&found), ["binding_orphaned"], "{doctor:#}");
    assert!(
        found[0]["hint"]
            .as_str()
            .unwrap()
            .contains(" mcp unbind stellara --target default-codex`"),
        "{doctor:#}"
    );
    assert!(!doctor.to_string().contains(CANARY));
}

/// The redaction canary of the `bind` preview: a current helper that does
/// not split into one absolute command (an inline secret) is reported only
/// as present and unusable, never as its text.
#[test]
fn bind_preview_should_never_show_an_unparseable_current_helper() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    fs::write(
        f.codex_config(),
        format!(
            "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
             http_headers_helper = '''echo '{{\"Authorization\":\"Bearer {CANARY}-token\"}}' '''\n"
        ),
    )
    .unwrap();
    let helper = f.helper("stellara-headers");
    let args = [
        "--dry-run",
        "bind",
        "stellara",
        "--headers-helper",
        path(&helper),
    ];
    let (code, preview) = f.json(&args);
    assert_eq!(code, 0, "{preview:#}");
    assert!(!preview.to_string().contains(CANARY), "{preview:#}");
    assert_eq!(
        preview["targets"][0]["current_helper"],
        json!({ "present": true, "usable": false }),
        "{preview:#}"
    );
    let (code, text, err) = f.run(&args);
    assert_eq!(code, 0, "{err}");
    assert!(!text.contains(CANARY), "{text}");
    assert!(!err.contains(CANARY), "{err}");
    assert!(
        text.contains("current entry's helper: present, not one absolute command"),
        "{text}"
    );
}

#[test]
fn unbind_should_list_a_target_named_twice_once() {
    let f = Fixture::new();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let helper = f.helper("stellara-headers");
    let (code, _, err) = f.run(&["bind", "stellara", "--headers-helper", path(&helper)]);
    assert_eq!(code, 0, "{err}");
    let (code, report) = f.json(&[
        "unbind",
        "stellara",
        "--target",
        "default-codex",
        "--target",
        "default-codex",
    ]);
    assert_eq!(code, 0, "{report:#}");
    assert_eq!(report["removed"].as_array().unwrap().len(), 1, "{report:#}");
    assert_eq!(report["not_bound"], json!([]), "{report:#}");
}

/// The doctor's `bind` hint for a broken helper names only the binding's
/// targets, and only the requested one under `--target`: run as printed
/// (with a real helper for `<path>`), it previews only those targets, never
/// the auth of a provider whose binding is fine.
#[test]
fn doctor_bind_hint_should_rebind_only_the_broken_binding_targets() {
    let f = Fixture::new();
    let select = [
        "select",
        "stellara",
        "--harness",
        "codex",
        "--harness",
        "claude",
    ];
    assert_eq!(f.run(&select).0, 0);
    let codex_helper = f.helper("codex-headers");
    let claude_helper = f.helper("claude-headers");
    for (target, helper) in [
        ("default-codex", &codex_helper),
        ("default-claude", &claude_helper),
    ] {
        let (code, _, err) = f.run(&[
            "--target",
            target,
            "bind",
            "stellara",
            "--headers-helper",
            path(helper),
        ]);
        assert_eq!(code, 0, "{err}");
    }
    // The Codex-only helper breaks.
    fs::remove_file(&codex_helper).unwrap();
    let replacement = f.helper("fixed-headers");
    // The `helper_missing` checks of one report, or of one per target
    // without `--target`.
    let broken = |doctor: &Value| -> Vec<Value> {
        let reports: Vec<&Value> = doctor["targets"].as_array().map_or_else(
            || vec![doctor],
            |targets| targets.iter().map(|target| &target["data"]).collect(),
        );
        reports
            .into_iter()
            .flat_map(|report| checks(report, "credential_binding"))
            .filter(|check| check["code"] == "helper_missing")
            .cloned()
            .collect()
    };
    for scope in [&["--target", "default-codex"][..], &[][..]] {
        let mut args = scope.to_vec();
        args.push("doctor");
        let (_, doctor) = f.json(&args);
        let found = broken(&doctor);
        assert_eq!(found.len(), 1, "{scope:?}: {doctor:#}");
        let hint = found[0]["hint"].as_str().unwrap();
        let command = hint
            .split('`')
            .nth(1)
            .unwrap_or_else(|| panic!("no command in {hint}"));
        assert!(
            command.ends_with(
                " mcp bind stellara --headers-helper <path> --target default-codex --dry-run"
            ),
            "{scope:?}: {command}"
        );
        let words: Vec<String> = command
            .split_once(" mcp ")
            .unwrap()
            .1
            .split_whitespace()
            .map(|word| {
                if word == "<path>" {
                    path(&replacement).to_owned()
                } else {
                    word.to_owned()
                }
            })
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let (code, preview) = f.json(&words);
        assert_eq!(code, 0, "{preview:#}");
        let targets: Vec<&str> = preview["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|target| target["target"].as_str().unwrap())
            .collect();
        assert_eq!(targets, ["default-codex"], "{scope:?}: {preview:#}");
    }
    // A broken helper on another target leaves the scoped doctor alone.
    let (_, doctor) = f.json(&["--target", "default-claude", "doctor"]);
    assert!(broken(&doctor).is_empty(), "{doctor:#}");
}

/// Every value under `key`, at any depth.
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

#[test]
fn doctor_should_omit_the_check_without_bindings() {
    let f = Fixture::new();
    let (_, doctor) = f.json(&["doctor"]);
    assert!(
        checks(&doctor, "credential_binding").is_empty(),
        "{doctor:#}"
    );
}

#[test]
fn adoption_should_propose_and_write_a_binding_for_a_user_scope_helper() {
    let f = Fixture::bare();
    let helper = f.helper("stellara-headers");
    // Quoted where the canonical render does not quote: only an update.
    fs::write(
        f.codex_config(),
        format!(
            "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
             http_headers_helper = \"'{}' 'work'\"\n",
            path(&helper)
        ),
    )
    .unwrap();
    let origin = "codex:user:stellara";
    let (code, preview) = f.json(&["adopt", origin]);
    assert_eq!(code, 0, "{preview:#}");
    let server = &preview["servers"][0];
    assert_eq!(server["refusals"], json!([]), "{preview:#}");
    let entry = &server["entries"][0];
    assert_eq!(entry["write"], "update", "{preview:#}");
    assert_eq!(
        entry["credential_binding"],
        json!({
            "kind": "headers_helper",
            "target": "default-codex",
            "native_key": "http_headers_helper",
            "command": path(&helper),
            "args": ["work"],
            "origin": "https://knowledge.example:443",
        })
    );
    assert_eq!(server["definition"]["auth"], "none", "{preview:#}");
    let (_, text, _) = f.run(&["adopt", origin]);
    assert!(
        text.contains("credential binding for default-codex: http_headers_helper"),
        "{text}"
    );
    assert!(!f.bindings().exists());

    let hash = entry["display_hash"].as_str().unwrap();
    let (code, applied) = f.json(&[
        "adopt",
        origin,
        "--apply",
        &format!("--expect={origin}={hash}"),
    ]);
    assert_eq!(code, 0, "{applied:#}");
    assert_eq!(
        applied["written"]["bindings"],
        json!(["stellara@default-codex"])
    );
    let stored = fs::read_to_string(f.bindings()).unwrap();
    assert!(stored.contains("targets = [\"default-codex\"]"), "{stored}");
    let config = fs::read_to_string(f.codex_config()).unwrap();
    assert!(
        config.contains(&format!("http_headers_helper = \"{} work\"", path(&helper))),
        "{config}"
    );
    let (code, value) = f.json(&["sync"]);
    assert_eq!(code, 0, "{value:#}");
    assert_eq!(fs::read_to_string(f.codex_config()).unwrap(), config);
}

#[test]
fn adoption_should_check_the_helper_on_disk_before_proposing_it() {
    let f = Fixture::bare();
    let helper = f.helper(&format!("{CANARY}-headers"));
    let write = |command: &Path| {
        fs::write(
            f.codex_config(),
            format!(
                "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
                 http_headers_helper = \"{}\"\n",
                path(command)
            ),
        )
        .unwrap();
    };
    let origin = "codex:user:stellara";

    // A helper writable by others is proposed, with a notice.
    write(&helper);
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o722)).unwrap();
    let (code, preview) = f.json(&["adopt", origin]);
    assert_eq!(code, 0, "{preview:#}");
    let server = &preview["servers"][0];
    assert_eq!(server["refusals"], json!([]), "{preview:#}");
    assert_eq!(
        server["entries"][0]["credential_binding"]["command"],
        path(&helper)
    );
    let notices = server["notices"].to_string();
    assert!(
        notices.contains("writable by group or others"),
        "{preview:#}"
    );

    // A helper that cannot run is not captured; the entry is refused rather
    // than adopted without its headers, and the notice omits the path.
    let missing = helper.with_file_name(format!("{CANARY}-missing"));
    write(&missing);
    let (_, preview) = f.json(&["adopt", origin]);
    let server = &preview["servers"][0];
    assert_eq!(
        server["entries"][0]["credential_binding"],
        Value::Null,
        "{preview:#}"
    );
    assert!(
        server["refusals"].to_string().contains("excluded_key"),
        "{preview:#}"
    );
    let notices = server["notices"].to_string();
    assert!(
        notices.contains("cannot run here (the file does not exist)"),
        "{preview:#}"
    );
    assert!(!notices.contains(CANARY), "{preview:#}");
    assert!(!f.bindings().exists());
}

#[test]
fn adoption_should_keep_refusing_a_helper_it_cannot_bind() {
    let f = Fixture::bare();
    fs::write(
        f.codex_config(),
        "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
         http_headers_helper = \"bin/helper\"\n",
    )
    .unwrap();
    let (_, preview) = f.json(&["adopt", "codex:user:stellara"]);
    let rendered = preview.to_string();
    assert!(rendered.contains("excluded_key"), "{preview:#}");
    assert_eq!(
        preview["servers"][0]["entries"][0]["credential_binding"],
        Value::Null,
        "{preview:#}"
    );
}

/// Every string in `value`, at any depth.
fn strings(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Object(map) => map.values().for_each(|inner| strings(inner, found)),
        Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
        _ => {}
    }
}

/// The `bind` commands the origin-change hints of `sync --dry-run`,
/// `status` and `doctor` suggest, each with the call it came from: the
/// command between backticks after `<invocation> bind stellara`.
fn origin_hints(f: &Fixture, invocation: &str) -> Vec<(&'static str, String)> {
    let prefix = format!("{invocation} bind stellara ");
    let mut hints = Vec::new();
    for (call, args) in [
        ("sync", &["sync", "--dry-run"][..]),
        ("status", &["status"][..]),
        ("doctor", &["doctor"][..]),
    ] {
        let (_, value) = f.json(args);
        let mut found = Vec::new();
        strings(&value, &mut found);
        let commands: Vec<String> = found
            .iter()
            .filter(|text| {
                text.contains("binding_origin_changed")
                    || text.contains("new origin")
                    || text.contains("confirm the binding")
            })
            .flat_map(|text| {
                text.split('`')
                    .skip(1)
                    .step_by(2)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|command| command.starts_with(&prefix))
            .collect();
        assert!(!commands.is_empty(), "{call}: {value:#}");
        hints.extend(commands.into_iter().map(|command| (call, command)));
    }
    hints
}

/// Runs a suggested `dalo ... mcp <words>` command in process with
/// `--dry-run`, `<path>` replaced by `helper`: its exit code and report.
fn run_suggested(f: &Fixture, command: &str, helper: Option<&Path>) -> (u8, Value) {
    let words: Vec<String> = command
        .split_once(" mcp ")
        .unwrap()
        .1
        .split_whitespace()
        .map(|word| match (word, helper) {
            ("<path>", Some(helper)) => path(helper).to_owned(),
            _ => word.to_owned(),
        })
        .collect();
    let mut args = vec!["--dry-run"];
    args.extend(
        words
            .iter()
            .map(String::as_str)
            .filter(|word| *word != "--dry-run"),
    );
    f.json(&args)
}

/// Rewrites the team definition of `stellara` with `url`.
fn move_stellara(f: &Fixture, url: &str) {
    fs::write(
        f.temp.path().join("team/servers/stellara.toml"),
        format!(
            "name = \"stellara\"\n[transport]\ntype = \"http\"\nurl = \"{url}\"\n\
             [auth]\ntype = \"bearer_env\"\nvar = \"STELLARA_TOKEN\"\n"
        ),
    )
    .unwrap();
}

/// After an origin change, sync, status and doctor suggest `bind
/// --from-harness` only while the held entry carries the stored helper: it
/// then re-confirms that helper. After a `bind` of another helper that no
/// `sync` wrote, capturing would silently take the old helper back, so they
/// suggest `--headers-helper <path>` instead.
#[test]
fn origin_hint_should_capture_only_the_stored_helper() {
    let f = Fixture::new();
    fs::write(f.codex_config(), "").unwrap();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let first = f.helper("first-headers");
    let second = f.helper("second-headers");
    let bind = |helper: &Path| {
        let (code, _, err) = f.run(&["bind", "stellara", "--headers-helper", path(helper)]);
        assert_eq!(code, 0, "{err}");
    };
    bind(&first);
    let (code, _, err) = f.run(&["sync"]);
    assert_eq!(code, 0, "{err}");
    assert!(
        fs::read_to_string(f.codex_config())
            .unwrap()
            .contains(path(&first)),
        "the first helper is in the entry"
    );
    let invocation = format!("dalo --store {} mcp", f.temp.path().display());

    // The held entry carries the stored helper: `--from-harness` runs as
    // printed and confirms that helper for the new origin.
    move_stellara(&f, "https://moved.example/mcp");
    let hints = origin_hints(&f, &invocation);
    assert_eq!(hints.len(), 3, "{hints:?}");
    for (call, command) in &hints {
        let expected = if *call == "doctor" {
            " --from-harness --target default-codex --dry-run"
        } else {
            " --from-harness --target default-codex"
        };
        assert!(command.ends_with(expected), "{call}: {command}");
        let (code, preview) = run_suggested(&f, command, None);
        assert_eq!(code, 0, "{call}: {preview:#}");
        let targets = preview["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 1, "{preview:#}");
        assert_eq!(targets[0]["target"], "default-codex", "{preview:#}");
        assert_eq!(targets[0]["origin"], "https://moved.example:443");
        assert_eq!(targets[0]["command"], path(&first), "{preview:#}");
    }

    // Back on the confirmed origin, the binding moves to the second helper
    // without a sync; the entry still holds the first.
    move_stellara(&f, "https://knowledge.example/mcp");
    bind(&second);
    move_stellara(&f, "https://moved.example/mcp");
    let hints = origin_hints(&f, &invocation);
    assert_eq!(hints.len(), 3, "{hints:?}");
    for (call, command) in &hints {
        assert!(!command.contains("--from-harness"), "{call}: {command}");
        assert!(
            command.starts_with(&format!(
                "{invocation} bind stellara --headers-helper <path> --target default-codex"
            )),
            "{call}: {command}"
        );
        // With the second helper for `<path>`, it confirms that one.
        let (code, preview) = run_suggested(&f, command, Some(&second));
        assert_eq!(code, 0, "{call}: {preview:#}");
        assert_eq!(preview["targets"][0]["command"], path(&second));
        assert_eq!(preview["targets"][0]["origin"], "https://moved.example:443");
    }
    // `--from-harness` would have confirmed the first helper instead.
    let (code, preview) = f.json(&[
        "--dry-run",
        "bind",
        "stellara",
        "--from-harness",
        "--target",
        "default-codex",
    ]);
    assert_eq!(code, 0, "{preview:#}");
    assert_eq!(preview["targets"][0]["command"], path(&first));
}

/// Without a held entry, the origin hints of sync, status and doctor name
/// `--headers-helper <path>` with the store flag of an explicit project
/// store, and the command runs as printed.
#[test]
fn origin_hint_without_a_held_entry_should_keep_the_project_store() {
    let f = Fixture::with_store("work/.dalo/mcp");
    // Codex is present, without a `stellara` entry.
    fs::write(f.codex_config(), "").unwrap();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let helper = f.helper("headers");
    let (code, _, err) = f.run(&["bind", "stellara", "--headers-helper", path(&helper)]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(fs::read_to_string(f.codex_config()).unwrap(), "");
    move_stellara(&f, "https://moved.example/mcp");
    let invocation = format!(
        "dalo --store {} mcp",
        crate::error::shell_quote_argument(path(&f.temp.path().join("work/.dalo")))
    );
    let hints = origin_hints(&f, &invocation);
    assert_eq!(hints.len(), 3, "{hints:?}");
    for (call, command) in &hints {
        assert!(!command.contains("--from-harness"), "{call}: {command}");
        assert!(!command.contains("--project"), "{call}: {command}");
        assert!(
            command.starts_with(&format!(
                "{invocation} bind stellara --headers-helper <path> --target default-codex"
            )),
            "{call}: {command}"
        );
        let (code, preview) = run_suggested(&f, command, Some(&helper));
        assert_eq!(code, 0, "{call}: {preview:#}");
        assert_eq!(preview["targets"][0]["origin"], "https://moved.example:443");
    }
}

/// The explicit origin hint keeps one `--arg` placeholder per stored helper
/// argument, without showing the arguments, so filling it in restores the
/// whole binding instead of dropping its arguments.
#[test]
fn origin_hint_should_keep_a_placeholder_for_each_helper_argument() {
    let f = Fixture::new();
    // Codex is present, without a `stellara` entry to capture from.
    fs::write(f.codex_config(), "").unwrap();
    assert_eq!(f.run(&["select", "stellara", "--harness", "codex"]).0, 0);
    let helper = f.helper("headers");
    let (code, _, err) = f.run(&[
        "bind",
        "stellara",
        "--headers-helper",
        path(&helper),
        "--arg",
        "stellara",
    ]);
    assert_eq!(code, 0, "{err}");
    move_stellara(&f, "https://moved.example/mcp");
    let invocation = format!("dalo --store {} mcp", f.temp.path().display());
    let hints = origin_hints(&f, &invocation);
    assert_eq!(hints.len(), 3, "{hints:?}");
    for (call, command) in &hints {
        assert!(
            command.starts_with(&format!(
                "{invocation} bind stellara --headers-helper <path> --arg <arg> --target default-codex"
            )),
            "{call}: {command}"
        );
        assert!(!command.contains("--arg stellara"), "{call}: {command}");
        let filled = command.replace("<arg>", "stellara");
        let (code, preview) = run_suggested(&f, &filled, Some(&helper));
        assert_eq!(code, 0, "{call}: {preview:#}");
        assert_eq!(preview["targets"][0]["args"], json!(["stellara"]));
        assert_eq!(preview["targets"][0]["origin"], "https://moved.example:443");
    }
}
