use std::collections::BTreeSet;
use std::fs;

use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::mcp::adapter::codex::CodexAdapter;
use crate::mcp::adapter::{Adapter, Hooks, Scope};
use crate::mcp::adopt::{AdoptOptions, Expect, adopt};
use crate::mcp::error::Error;
use crate::mcp::output::Report;
use crate::mcp::state::{self, RecordKey, RecordState};
use crate::mcp::store::{self, Environment, StoreLock, StorePaths};
use crate::mcp::sync::{SyncHooks, SyncOptions, sync, unmanage};

struct Setup {
    _root: TempDir,
    env: Environment,
    paths: StorePaths,
}

impl Setup {
    fn new(native: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        for directory in ["home", "codex", "claude", "bin", "work"] {
            fs::create_dir(root.path().join(directory)).unwrap();
        }
        let env = Environment {
            home: Some(root.path().join("home").into_os_string()),
            cwd: Some(root.path().join("work")),
            codex_home: Some(root.path().join("codex").into_os_string()),
            claude_config_dir: Some(root.path().join("claude").into_os_string()),
            path: Some(root.path().join("bin").into_os_string()),
            ..Environment::default()
        };
        let paths = StorePaths::new(root.path().join("store"));
        store::init(&paths, false).unwrap();
        let setup = Self {
            _root: root,
            env,
            paths,
        };
        setup.write_native(native);
        setup
    }

    fn write_native(&self, text: &str) {
        fs::write(self.env.codex_home().unwrap().join("config.toml"), text).unwrap();
    }

    fn native_text(&self) -> String {
        fs::read_to_string(self.env.codex_home().unwrap().join("config.toml")).unwrap()
    }

    fn native(&self) -> Value {
        let location = CodexAdapter.locate(&self.env, Scope::User).unwrap();
        CodexAdapter.read(&location).unwrap().entries["x"]
            .value
            .as_ref()
            .unwrap()
            .value()
            .clone()
    }

    fn adoption_options(&self, local_policy: bool) -> AdoptOptions<'static> {
        AdoptOptions {
            local_policy,
            entries: vec!["codex:user:x".parse().unwrap()],
            var: Some(&|_| None),
            ..AdoptOptions::default()
        }
    }

    fn adopt(&self, local_policy: bool) {
        let mut options = self.adoption_options(local_policy);
        let (preview, error) = adopt(&self.paths, &self.env, &options, &mut Vec::new()).unwrap();
        assert!(error.is_none(), "{preview:?} {error:?}");
        options.apply = true;
        options.expect.push(Expect {
            entry: options.entries[0].clone(),
            display_hash: preview.data["servers"][0]["entries"][0]["display_hash"]
                .as_str()
                .unwrap()
                .to_owned(),
        });
        let (applied, error) = adopt(&self.paths, &self.env, &options, &mut Vec::new()).unwrap();
        assert!(error.is_none(), "{applied:?} {error:?}");
    }

    fn run(&self, options: &SyncOptions<'_>) -> crate::mcp::error::Result<(Report, Option<Error>)> {
        sync(&self.paths, &self.env, options, &mut Vec::new())
    }

    fn sync(&self) -> Report {
        let (report, error) = self.run(&SyncOptions::default()).unwrap();
        assert!(error.is_none(), "{report:?} {error:?}");
        report
    }

    fn record(&self) -> Record {
        state::load(&self.paths).unwrap().records[&RecordKey {
            harness: crate::mcp::config::Harness::Codex,
            scope: Scope::User,
            name: "x".to_owned(),
        }]
            .clone()
    }

    fn definition_text(&self) -> String {
        fs::read_to_string(self.paths.local_servers.join("x.toml")).unwrap()
    }

    fn write_definition(&self, text: &str) {
        fs::write(self.paths.local_servers.join("x.toml"), text).unwrap();
    }
}

fn entry(report: &Report) -> &Value {
    report.data["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == "codex")
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == "x")
        .unwrap()
}

fn crash() -> crate::mcp::error::Result<()> {
    Err(Error::Io {
        operation: "injected interruption",
        path: "/injected".into(),
        kind: std::io::ErrorKind::StorageFull,
    })
}

#[test]
fn local_adoption_and_connection_updates_keep_modes_and_empty_tables() {
    for connection in ["command = 'first'", "url = 'https://example.com/mcp'"] {
        for mode in ["auto", "prompt", "writes", "approve"] {
            let native = format!(
                "[mcp_servers.x]\n{connection}\ndefault_tools_approval_mode = '{mode}'\n[mcp_servers.x.tools.\"exact.name\"]\napproval_mode = '{mode}'\n[mcp_servers.x.tools.inherit]\n"
            );
            let setup = Setup::new(&native);
            setup.adopt(true);
            assert_eq!(setup.native_text(), native);
            let definition = setup.definition_text();
            assert!(definition.contains("approval_policy = \"local\""));
            assert!(!definition.contains("approval_mode"));
            assert!(!definition.contains("tools"));
            setup.write_definition(
                &definition
                    .replace("first", "second")
                    .replace("example.com", "second.example.com"),
            );
            let revised = native
                .replace(
                    &format!("default_tools_approval_mode = '{mode}'"),
                    "default_tools_approval_mode = 'prompt'",
                )
                .replace(
                    &format!("\napproval_mode = '{mode}'"),
                    "\napproval_mode = 'writes'",
                );
            setup.write_native(&revised);
            assert_eq!(entry(&setup.sync())["operation"], "update");
            let after = setup.native();
            assert_eq!(after["default_tools_approval_mode"], "prompt");
            assert_eq!(after["tools"]["exact.name"]["approval_mode"], "writes");
            assert_eq!(after["tools"]["inherit"], json!({}));
            assert_eq!(entry(&setup.sync())["operation"], "unchanged");
            setup.write_native(
                &setup
                    .native_text()
                    .replace("approval_mode = \"writes\"", ""),
            );
            setup.write_definition(&setup.definition_text().replace("second", "third"));
            assert_eq!(entry(&setup.sync())["operation"], "update");
            assert_eq!(setup.native()["tools"]["exact.name"], json!({}));
            let record = setup.record();
            assert_eq!(record.meta.policy_ownership, PolicyOwnership::Local);
            assert_eq!(
                record.hashes().unwrap().readback,
                ownership::connection_hash(&setup.native()).unwrap()
            );
        }
    }
    let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\ntools = {}\n");
    setup.adopt(true);
    setup.write_definition(&setup.definition_text().replace("first", "second"));
    setup.sync();
    assert_eq!(setup.native()["tools"], json!({}));
}

#[test]
fn a_local_preview_binds_empty_policy_tables_before_any_writes() {
    let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
    let mut options = setup.adoption_options(true);
    let (preview, error) = adopt(&setup.paths, &setup.env, &options, &mut Vec::new()).unwrap();
    assert!(error.is_none());
    options.apply = true;
    options.expect.push(Expect {
        entry: options.entries[0].clone(),
        display_hash: preview.data["servers"][0]["entries"][0]["display_hash"]
            .as_str()
            .unwrap()
            .to_owned(),
    });
    let revised = "[mcp_servers.x]\ncommand = 'first'\n[mcp_servers.x.tools.inherit]\n";
    setup.write_native(revised);
    let (_, error) = adopt(&setup.paths, &setup.env, &options, &mut Vec::new()).unwrap();
    assert!(matches!(error, Some(Error::AdoptEntryChanged { .. })));
    assert!(!setup.paths.local_servers.join("x.toml").exists());
    assert_eq!(
        std::fs::read_to_string(&setup.paths.state).unwrap(),
        "schema_version = 2\n"
    );
    assert_eq!(setup.native_text(), revised);
}

#[test]
fn ownership_changes_in_both_directions_never_promote_a_takeover() {
    for local in [false, true] {
        let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
        setup.adopt(local);
        let before = fs::read(&setup.paths.state).unwrap();
        let definition = setup.definition_text();
        let changed = if local {
            definition.replace(
                "approval_policy = \"local\"",
                "approval_policy = \"managed\"",
            )
        } else {
            format!("{definition}\n[harness.codex]\napproval_policy = 'local'\n")
        };
        setup.write_definition(&changed);
        let (report, error) = setup
            .run(&SyncOptions {
                take_over: BTreeSet::from(["x".to_owned()]),
                ..SyncOptions::default()
            })
            .unwrap();
        assert!(error.is_some());
        assert_eq!(entry(&report)["operation"], "blocked");
        assert!(report.text.contains("policy-ownership-change"));
        assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
        assert_eq!(setup.native_text(), "[mcp_servers.x]\ncommand = 'first'\n");
    }
}

#[test]
fn policy_edits_after_an_interrupted_write_settle_in_the_connection_domain() {
    let setup = Setup::new(
        "[mcp_servers.x]\ncommand = 'first'\n[mcp_servers.x.tools.\"exact.name\"]\napproval_mode = 'prompt'\n",
    );
    setup.adopt(true);
    setup.write_definition(&setup.definition_text().replace("first", "second"));
    assert!(
        setup
            .run(&SyncOptions {
                hooks: SyncHooks {
                    before_promote: Some(&crash),
                    ..SyncHooks::default()
                },
                ..SyncOptions::default()
            })
            .is_err()
    );
    assert!(matches!(setup.record().state, RecordState::Pending { .. }));
    setup.write_native(&setup.native_text().replace("\"prompt\"", "\"approve\""));
    assert_eq!(entry(&setup.sync())["operation"], "unchanged");
    let record = setup.record();
    assert!(matches!(record.state, RecordState::Owned(_)));
    assert_eq!(record.meta.policy_ownership, PolicyOwnership::Local);
    assert_eq!(
        setup.native()["tools"]["exact.name"]["approval_mode"],
        "approve"
    );
    assert_eq!(
        record.hashes().unwrap().readback,
        ownership::connection_hash(&setup.native()).unwrap()
    );
}

#[test]
fn local_connection_drift_and_whole_file_races_still_block_writes() {
    let setup =
        Setup::new("[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = 'prompt'\n");
    setup.adopt(true);
    setup.write_definition(&setup.definition_text().replace("first", "second"));
    let changed = setup
        .native_text()
        .replace("first", "external")
        .replace("prompt", "approve");
    setup.write_native(&changed);
    let (report, error) = setup.run(&SyncOptions::default()).unwrap();
    assert!(error.is_some());
    assert_eq!(entry(&report)["operation"], "drift");
    assert_eq!(setup.native_text(), changed);
    let racing = format!("{changed}\n[unrelated]\nvalue = 'external'\n");
    let race = || {
        setup.write_native(&racing);
        Ok(())
    };
    let (report, error) = setup
        .run(&SyncOptions {
            take_over: BTreeSet::from(["x".to_owned()]),
            hooks: SyncHooks {
                adapter: Hooks {
                    before_persist: Some(&race),
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(
        matches!(error, Some(Error::HarnessFileChanged { .. })),
        "{report:?}"
    );
    assert_eq!(setup.native_text(), racing);
    assert_eq!(setup.record().meta.policy_ownership, PolicyOwnership::Local);
}

#[test]
fn deselection_refuses_policy_loss_and_unmanage_discloses_the_retained_server() {
    let setup =
        Setup::new("[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = 'prompt'\n");
    setup.adopt(true);
    let before = fs::read(&setup.paths.state).unwrap();
    let native = setup.native_text();
    let lock = StoreLock::acquire(&setup.paths).unwrap();
    let mut config = setup.paths.load_config().unwrap();
    config.selections.clear();
    setup.paths.save_config(&lock, &config).unwrap();
    drop(lock);
    let (report, error) = setup
        .run(&SyncOptions {
            take_over: ["x".to_owned()].into(),
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(error.is_some());
    assert_eq!(entry(&report)["operation"], "blocked");
    assert!(report.text.contains("local-policy-removal-blocked"));
    assert_eq!(setup.native_text(), native);
    assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
    let preview = unmanage(&setup.paths, "x", &BTreeSet::new(), true, &mut Vec::new()).unwrap();
    assert!(preview.text.contains("potentially callable"));
    assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
    let applied = unmanage(&setup.paths, "x", &BTreeSet::new(), false, &mut Vec::new()).unwrap();
    assert_eq!(applied.data["local_policy_released"], true);
    assert!(applied.text.contains("potentially callable"));
    assert!(state::load(&setup.paths).unwrap().records.is_empty());
    assert_eq!(setup.native_text(), native);
}

#[test]
fn security_revocation_preserves_the_complete_entry_and_blocks_reactivation() {
    let setup = Setup::new(
        "[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = 'prompt'\n[mcp_servers.x.tools.inherit]\n",
    );
    setup.adopt(true);
    let definition = setup.definition_text();
    fs::remove_file(setup.paths.local_servers.join("x.toml")).unwrap();
    let mut approvals = crate::mcp::approval::Approvals::default();
    approvals.revoke(
        &crate::mcp::approval::ApprovalKey::new("removed-source", "x"),
        "https://example.com/source.git",
    );
    let lock = StoreLock::acquire(&setup.paths).unwrap();
    crate::mcp::approval::save(&setup.paths, &lock, &approvals).unwrap();
    drop(lock);
    let before = setup.native();
    let preview = setup
        .run(&SyncOptions {
            dry_run: true,
            ..SyncOptions::default()
        })
        .unwrap()
        .0;
    assert_eq!(entry(&preview)["operation"], "update");
    assert!(preview.text.contains("planned security revocation"));
    assert_eq!(setup.native(), before);
    let (failed, error) = setup
        .run(&SyncOptions {
            hooks: SyncHooks {
                adapter: Hooks {
                    before_persist: Some(&crash),
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(error.is_some());
    assert_eq!(entry(&failed)["outcome"], "failed");
    assert!(failed.text.contains("security revocation blocked"));
    assert!(!failed.text.contains("verified configuration disablement"));
    assert_eq!(setup.native(), before);
    assert!(setup.record().meta.revocation_blocked);
    assert!(
        setup
            .run(&SyncOptions {
                hooks: SyncHooks {
                    before_promote: Some(&crash),
                    ..SyncHooks::default()
                },
                ..SyncOptions::default()
            })
            .is_err()
    );
    assert!(matches!(setup.record().state, RecordState::Pending { .. }));
    assert!(setup.record().meta.revocation_blocked);
    let mut disabled = before;
    disabled["enabled"] = json!(false);
    assert_eq!(setup.native(), disabled);
    assert_eq!(entry(&setup.sync())["operation"], "unchanged");
    assert!(matches!(setup.record().state, RecordState::Owned(_)));
    assert!(setup.record().meta.revocation_blocked);
    assert_eq!(entry(&setup.sync())["operation"], "unchanged");
    setup.write_definition(&definition);
    let (report, error) = setup
        .run(&SyncOptions {
            take_over: ["x".to_owned()].into(),
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(error.is_some());
    assert_eq!(entry(&report)["operation"], "blocked");
    assert!(report.text.contains("revocation-blocked"));
    assert_eq!(setup.native(), disabled);
}

#[test]
fn unsupported_local_policy_is_validated_before_excluding_it_from_drift() {
    for policy in [
        "tools = { fetch = { output_token_limit = 10 } }",
        "tools = { fetch = { unknown = 'CANARY_HIDDEN_VALUE' } }",
        "tools = { fetch = { approval_mode = 'CANARY_HIDDEN_MODE' } }",
        "tools = { 'invalid/name' = { approval_mode = 'approve' } }",
    ] {
        let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
        setup.adopt(true);
        setup.write_definition(&setup.definition_text().replace("first", "second"));
        let native = format!("[mcp_servers.x]\ncommand = 'first'\n{policy}\n");
        setup.write_native(&native);
        let before = fs::read(&setup.paths.state).unwrap();
        let (report, error) = setup
            .run(&SyncOptions {
                take_over: ["x".to_owned()].into(),
                ..SyncOptions::default()
            })
            .unwrap();
        assert!(error.is_some());
        assert_eq!(entry(&report)["operation"], "blocked");
        assert!(report.text.contains("local-policy-invalid"));
        assert!(!report.text.contains("CANARY"));
        assert!(!report.data.to_string().contains("CANARY"));
        assert!(!report.text.contains("invalid/name"));
        assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
        assert_eq!(setup.native_text(), native);
    }
}

#[test]
fn invalid_local_policy_in_the_splice_cannot_create_an_invalid_journal() {
    let native = "[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = 'prompt'\n";
    let setup = Setup::new(native);
    setup.adopt(true);
    setup.write_definition(&setup.definition_text().replace("first", "second"));
    let before = fs::read(&setup.paths.state).unwrap();
    let tamper = |text: &str| text.replace("\"prompt\"", "\"unsupported\"");
    let (_, error) = setup
        .run(&SyncOptions {
            hooks: SyncHooks {
                adapter: Hooks {
                    after_splice: Some(&tamper),
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(matches!(error, Some(Error::HarnessEditFailed { .. })));
    assert_eq!(setup.native_text(), native);
    assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
}

#[test]
fn project_local_adoption_refuses_scope_promotion_before_writes() {
    let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
    for mode in ["prompt", "approve"] {
        let project = setup.env.cwd.as_ref().unwrap();
        fs::create_dir_all(project.join(".git")).unwrap();
        fs::create_dir_all(project.join(".codex")).unwrap();
        let native =
            format!("[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = '{mode}'\n");
        fs::write(project.join(".codex/config.toml"), &native).unwrap();
        let options = AdoptOptions {
            entries: vec!["codex:project:x".parse().unwrap()],
            apply: true,
            to_user_scope: true,
            ..setup.adoption_options(true)
        };
        let (report, error) = adopt(&setup.paths, &setup.env, &options, &mut Vec::new()).unwrap();
        assert!(error.is_some());
        assert!(report.text.contains("local-policy-user-scope-only"));
        assert_eq!(
            fs::read_to_string(project.join(".codex/config.toml")).unwrap(),
            native
        );
        assert!(!setup.paths.local_servers.join("x.toml").exists());
        assert_eq!(
            std::fs::read_to_string(&setup.paths.state).unwrap(),
            "schema_version = 2\n"
        );
        assert_eq!(setup.native_text(), "[mcp_servers.x]\ncommand = 'first'\n");
    }
}

#[test]
fn local_uninstall_releases_the_complete_entry_and_is_repeatable() {
    let native = "[mcp_servers.x]\ncommand = 'first'\ndefault_tools_approval_mode = 'prompt'\n";
    let setup = Setup::new(native);
    setup.adopt(true);
    let before = fs::read(&setup.paths.state).unwrap();
    let (preview, error) = crate::mcp::uninstall::uninstall(
        &setup.paths,
        &setup.env,
        &crate::mcp::uninstall::UninstallOptions::default(),
        &mut Vec::new(),
    )
    .unwrap();
    assert!(error.is_none(), "{preview:?} {error:?}");
    assert!(preview.text.contains("potentially callable"));
    assert_eq!(fs::read(&setup.paths.state).unwrap(), before);
    let options = crate::mcp::uninstall::UninstallOptions {
        apply: true,
        ..crate::mcp::uninstall::UninstallOptions::default()
    };
    let (applied, error) =
        crate::mcp::uninstall::uninstall(&setup.paths, &setup.env, &options, &mut Vec::new())
            .unwrap();
    assert!(error.is_none(), "{applied:?} {error:?}");
    assert!(applied.text.contains("potentially callable"));
    assert!(state::load(&setup.paths).unwrap().records.is_empty());
    assert_eq!(setup.native_text(), native);
    let (_, error) =
        crate::mcp::uninstall::uninstall(&setup.paths, &setup.env, &options, &mut Vec::new())
            .unwrap();
    assert!(error.is_none());
    assert_eq!(setup.native_text(), native);
}

fn verify_failure(error: Option<Error>) -> Option<bool> {
    match error {
        Some(Error::HarnessVerifyFailed { restored, .. }) => restored,
        other => panic!("expected a verification failure, got {other:?}"),
    }
}

#[test]
fn a_failed_codex_verification_restores_only_the_bytes_dalo_wrote() {
    let original = "# keep\n[mcp_servers.x]\ncommand = 'first'\n[other]\nk = 1\n";
    let setup = Setup::new(original);
    setup.adopt(false);
    let adopted = setup.native_text();
    setup.write_definition(&setup.definition_text().replace("first", "second"));
    let failing = SyncOptions {
        hooks: SyncHooks {
            adapter: Hooks {
                force_verify_failure: true,
                ..Hooks::default()
            },
            ..SyncHooks::default()
        },
        ..SyncOptions::default()
    };
    // The file still holds what dalo wrote: the original bytes come back.
    let (report, error) = setup.run(&failing).unwrap();
    assert_eq!(verify_failure(error), Some(true), "{report:?}");
    assert_eq!(setup.native_text(), adopted);

    // The file changed after the write: it is never overwritten with the
    // old bytes, and the report says nothing was restored.
    let foreign = "[mcp_servers.x]\ncommand = 'edited elsewhere'\n";
    let edit = || {
        setup.write_native(foreign);
        Ok(())
    };
    let (report, error) = setup
        .run(&SyncOptions {
            hooks: SyncHooks {
                adapter: Hooks {
                    after_persist: Some(&edit),
                    force_verify_failure: true,
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert_eq!(verify_failure(error), Some(false), "{report:?}");
    assert_eq!(setup.native_text(), foreign);
}

#[cfg(unix)]
fn install_codex_binary(setup: &Setup) {
    use std::os::unix::fs::PermissionsExt;
    let program = std::path::PathBuf::from(setup.env.path.clone().unwrap()).join("codex");
    fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_failed_codex_verification_removes_a_config_dalo_created() {
    let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
    setup.adopt(false);
    install_codex_binary(&setup);
    let file = setup.env.codex_home().unwrap().join("config.toml");
    fs::remove_file(&file).unwrap();
    let (report, error) = setup
        .run(&SyncOptions {
            hooks: SyncHooks {
                adapter: Hooks {
                    force_verify_failure: true,
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert_eq!(verify_failure(error), Some(true), "{report:?}");
    assert!(
        fs::symlink_metadata(&file).is_err(),
        "the created file is removed"
    );
}

#[cfg(unix)]
#[test]
fn a_codex_config_that_appears_during_creation_is_never_replaced() {
    let setup = Setup::new("[mcp_servers.x]\ncommand = 'first'\n");
    setup.adopt(false);
    install_codex_binary(&setup);
    let file = setup.env.codex_home().unwrap().join("config.toml");
    fs::remove_file(&file).unwrap();
    let theirs = "[other]\nk = 'created concurrently'\n";
    let race = || {
        setup.write_native(theirs);
        Ok(())
    };
    let (report, error) = setup
        .run(&SyncOptions {
            hooks: SyncHooks {
                adapter: Hooks {
                    before_persist: Some(&race),
                    ..Hooks::default()
                },
                ..SyncHooks::default()
            },
            ..SyncOptions::default()
        })
        .unwrap();
    assert!(
        matches!(error, Some(Error::HarnessFileChanged { .. })),
        "{report:?} {error:?}"
    );
    assert_eq!(setup.native_text(), theirs);
}
