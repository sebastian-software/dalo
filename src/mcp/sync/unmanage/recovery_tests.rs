use super::*;
use crate::mcp::adapter::Scope;
use crate::mcp::state::{Hashes, Record};
use crate::mcp::store;
use std::fs;

fn setup() -> (tempfile::TempDir, StorePaths) {
    let root = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(root.path().join("store"));
    store::init(&paths, false).unwrap();
    let lock = paths.acquire_lock().unwrap();
    let mut config = paths.load_config().unwrap();
    config.select(Selection {
        native_source: None,
        source: None,
        server: "x".into(),
        harnesses: HarnessSet::All,
    });
    paths.save_config(&lock, &config).unwrap();
    let native = root.path().join("native.toml");
    fs::write(&native, "# native canary\n").unwrap();
    let mut state = State::default();
    for harness in Harness::ALL {
        state.records.insert(
            RecordKey {
                harness,
                scope: Scope::User,
                name: "x".into(),
            },
            Record::owned(
                native.clone(),
                Hashes {
                    sent: "a".repeat(64),
                    readback: "b".repeat(64),
                    definition_hash: "c".repeat(64),
                    written: false,
                },
            ),
        );
    }
    state::save(&paths, &lock, &state).unwrap();
    (root, paths)
}

fn fail(_: ReleaseBoundary) -> Result<()> {
    // Any error stands in for a failed save.
    Err(Error::HashKeyUnavailable)
}

#[test]
fn each_save_boundary_should_recover_without_native_writes() {
    for stop in [
        ReleaseBoundary::State,
        ReleaseBoundary::Config,
        ReleaseBoundary::Cleanup,
    ] {
        let (root, paths) = setup();
        let before_state = fs::read(&paths.state).unwrap();
        let before_config = fs::read(&paths.config).unwrap();
        let hook = |at| if at == stop { fail(at) } else { Ok(()) };
        let error = unmanage_with(
            &paths,
            "x",
            &[Harness::Codex].into(),
            false,
            &mut Vec::new(),
            &UnmanageHooks {
                before_save: Some(&hook),
            },
        )
        .unwrap_err();
        let expected = match stop {
            ReleaseBoundary::State => "release_state_save_failed",
            ReleaseBoundary::Config => "release_config_incomplete",
            ReleaseBoundary::Cleanup => "release_cleanup_incomplete",
        };
        assert_eq!(error.reason(), expected);
        assert!(error.message().contains("--target default-codex"));
        assert_ne!(error.exit_code(), 0);
        if stop == ReleaseBoundary::State {
            assert_eq!(fs::read(&paths.state).unwrap(), before_state);
        } else {
            let state = state::load(&paths).unwrap();
            assert_eq!(state.records.len(), Harness::ALL.len() - 1);
            assert_eq!(state.releases.len(), 1);
        }
        if stop != ReleaseBoundary::Cleanup {
            assert_eq!(fs::read(&paths.config).unwrap(), before_config);
        }
        let snapshot = (
            fs::read(&paths.state).unwrap(),
            fs::read(&paths.config).unwrap(),
        );
        unmanage(&paths, "x", &[Harness::Codex].into(), true, &mut Vec::new()).unwrap();
        assert_eq!(
            (
                fs::read(&paths.state).unwrap(),
                fs::read(&paths.config).unwrap()
            ),
            snapshot
        );
        unmanage(
            &paths,
            "x",
            &[Harness::Codex].into(),
            false,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(state::load(&paths).unwrap().releases.is_empty());
        assert_eq!(
            paths
                .load_config()
                .unwrap()
                .selection("x")
                .unwrap()
                .harnesses,
            HarnessSet::Only([Harness::Antigravity, Harness::Claude].into())
        );
        assert_eq!(
            unmanage(
                &paths,
                "x",
                &[Harness::Codex].into(),
                false,
                &mut Vec::new()
            )
            .unwrap_err()
            .reason(),
            "not_managed"
        );
        assert_eq!(
            fs::read(root.path().join("native.toml")).unwrap(),
            b"# native canary\n"
        );
    }
}

#[test]
fn different_request_should_keep_intent() {
    let (_root, paths) = setup();
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &paths,
        "x",
        &[Harness::Codex].into(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let before = fs::read(&paths.state).unwrap();
    assert_eq!(
        unmanage(&paths, "x", &BTreeSet::new(), false, &mut Vec::new())
            .unwrap_err()
            .reason(),
        "release_conflict"
    );
    assert!(
        super::super::release::guard(&paths, &["other".into()].into(), &BTreeSet::new()).is_ok()
    );
    assert!(
        super::super::release::guard(&paths, &["x".into()].into(), &[Harness::Claude].into())
            .is_ok()
    );
    assert!(
        super::super::release::guard(&paths, &["x".into()].into(), &[Harness::Codex].into())
            .is_err()
    );
    assert_eq!(fs::read(&paths.state).unwrap(), before);
}

#[test]
fn partially_changed_affected_selection_should_keep_intent() {
    let (_root, paths) = setup();
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &paths,
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let before = fs::read(&paths.state).unwrap();
    let lock = paths.acquire_lock().unwrap();
    let mut config = paths.load_config().unwrap();
    config.select(Selection {
        native_source: None,
        source: None,
        server: "x".into(),
        harnesses: HarnessSet::Only([Harness::Codex].into()),
    });
    paths.save_config(&lock, &config).unwrap();
    drop(lock);
    assert_eq!(
        unmanage(&paths, "x", &BTreeSet::new(), false, &mut Vec::new())
            .unwrap_err()
            .reason(),
        "release_conflict"
    );
    assert_eq!(fs::read(&paths.state).unwrap(), before);
}

#[test]
fn multi_target_retry_should_skip_completed_targets_and_survive_peer_saves() {
    let (root, paths) = setup();
    let lock = paths.acquire_lock().unwrap();
    let mut registry = crate::mcp::target::Registry::load(&paths).unwrap();
    for id in ["empty", "one", "two"] {
        registry.targets.insert(
            id.into(),
            crate::mcp::target::Target {
                id: id.into(),
                harness: Harness::Codex,
                config_dir: Some(root.path().join(id)),
            },
        );
    }
    store::write_atomic(&paths.config, registry.render().as_bytes()).unwrap();
    let original = state::load(&paths).unwrap();
    let mut full = crate::mcp::target::TargetState::load(&paths, &registry).unwrap();
    for id in ["one", "two"] {
        let mut scoped = paths.clone();
        scoped.target = Some(registry.targets[id].clone());
        scoped
            .save_config(&lock, &paths.load_config().unwrap())
            .unwrap();
        let mut ownership = original.clone();
        ownership
            .records
            .retain(|key, _| key.harness == Harness::Codex);
        full.update(Some(id), &ownership);
    }
    store::write_atomic(&paths.state, full.render().as_bytes()).unwrap();
    drop(lock);
    let scoped = |id: &str| {
        let mut scoped = paths.clone();
        scoped.target = Some(registry.targets[id].clone());
        scoped.release_targets = vec!["empty".into(), "one".into(), "two".into()];
        scoped
    };
    unmanage(
        &scoped("one"),
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
    )
    .unwrap();
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &scoped("two"),
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let lock = paths.acquire_lock().unwrap();
    let peer = state::load(&paths).unwrap();
    state::save(&paths, &lock, &peer).unwrap();
    crate::mcp::target::validate(&paths).unwrap();
    drop(lock);
    assert_eq!(state::load(&scoped("two")).unwrap().releases.len(), 1);
    let snapshot = fs::read(&paths.state).unwrap();
    assert_eq!(
        unmanage(
            &scoped("empty"),
            "x",
            &BTreeSet::new(),
            false,
            &mut Vec::new()
        )
        .unwrap_err()
        .reason(),
        "not_managed"
    );
    assert_eq!(fs::read(&paths.state).unwrap(), snapshot);
    unmanage(
        &scoped("one"),
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(fs::read(&paths.state).unwrap(), snapshot);
    let mut narrower = scoped("two");
    narrower.release_targets.clear();
    assert_eq!(
        unmanage(&narrower, "x", &BTreeSet::new(), false, &mut Vec::new())
            .unwrap_err()
            .reason(),
        "release_conflict"
    );
    unmanage(
        &scoped("two"),
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(state::load(&paths).unwrap().releases.is_empty());
    assert_eq!(
        unmanage(
            &scoped("empty"),
            "x",
            &BTreeSet::new(),
            false,
            &mut Vec::new()
        )
        .unwrap_err()
        .reason(),
        "not_managed"
    );
    assert_eq!(
        state::load(&paths).unwrap().records.len(),
        Harness::ALL.len()
    );
    assert!(state::load(&scoped("one")).unwrap().records.is_empty());
    assert!(state::load(&scoped("two")).unwrap().records.is_empty());
}

#[test]
fn retry_should_keep_local_policy_and_permission_rule_disclosures() {
    use crate::mcp::adapter::claude::RuleArray;
    use crate::mcp::state::rule::{RuleKey, RuleRecord, RuleState};
    let (_root, paths) = setup();
    let lock = paths.acquire_lock().unwrap();
    let mut state = state::load(&paths).unwrap();
    state.records.values_mut().for_each(|r| {
        r.meta.policy_ownership = crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
    });
    // Only Codex can carry local policy metadata.
    for (key, record) in &mut state.records {
        if key.harness != Harness::Codex {
            record.meta.policy_ownership =
                crate::mcp::adapter::codex::ownership::PolicyOwnership::Managed;
        }
    }
    state.rules.insert(
        RuleKey {
            settings: paths.root.join("settings.json"),
            array: RuleArray::Allow,
            rule: "mcp__x__read".into(),
        },
        RuleRecord {
            time: 1,
            version: "0.1.0".into(),
            state: RuleState::Owned,
            inserted_array: false,
        },
    );
    state::save(&paths, &lock, &state).unwrap();
    drop(lock);
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &paths,
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let report = unmanage(&paths, "x", &BTreeSet::new(), false, &mut Vec::new()).unwrap();
    assert_eq!(report.data["local_policy_released"], true);
    assert!(
        report
            .text
            .contains("machine-local approvals remain unchanged")
    );
    assert_eq!(report.data["rules_left_behind"][0]["rule"], "mcp__x__read");
    assert!(report.text.contains("mcp__x__read"));
}

#[test]
fn sync_takeover_should_be_blocked_before_native_work_and_clean_after_recovery() {
    use crate::mcp::store::Environment;
    use crate::mcp::sync::{SyncOptions, sync};
    let (root, paths) = setup();
    let native = root.path().join("config.toml");
    fs::write(&native, "# native connection and approvals stay here\n").unwrap();
    let env = Environment {
        home: Some(root.path().into()),
        codex_home: Some(root.path().into()),
        cwd: Some(root.path().into()),
        path: Some("".into()),
        ..Environment::default()
    };
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &paths,
        "x",
        &[Harness::Codex].into(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let before = fs::read(&native).unwrap();
    let options = SyncOptions {
        harnesses: [Harness::Codex].into(),
        take_over: ["x".into()].into(),
        ..SyncOptions::default()
    };
    assert_eq!(
        sync(&paths, &env, &options, &mut Vec::new())
            .unwrap_err()
            .reason(),
        "release_conflict"
    );
    assert_eq!(fs::read(&native).unwrap(), before);
    // Equivalent explicit compatibility target scope resumes the omitted target filter.
    let mut equivalent = paths.clone();
    equivalent.release_targets = vec!["default-codex".into()];
    unmanage(&equivalent, "x", &BTreeSet::new(), false, &mut Vec::new()).unwrap();
    let (_, error) = sync(
        &paths,
        &env,
        &SyncOptions {
            harnesses: [Harness::Codex].into(),
            ..SyncOptions::default()
        },
        &mut Vec::new(),
    )
    .unwrap();
    assert!(error.is_none(), "{error:?}");
    assert_eq!(fs::read(&native).unwrap(), before);
}

#[test]
fn no_selection_change_should_require_only_the_ownership_save() {
    let (_root, paths) = setup();
    let lock = paths.acquire_lock().unwrap();
    let mut config = paths.load_config().unwrap();
    config.unselect("x");
    paths.save_config(&lock, &config).unwrap();
    drop(lock);
    let boundaries = std::cell::RefCell::new(Vec::new());
    let hook = |at| {
        boundaries.borrow_mut().push(at);
        Ok(())
    };
    unmanage_with(
        &paths,
        "x",
        &BTreeSet::new(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap();
    assert_eq!(*boundaries.borrow(), vec![ReleaseBoundary::State]);
    assert!(state::load(&paths).unwrap().releases.is_empty());
}

#[test]
fn legacy_pending_release_should_survive_target_migration() {
    let (root, paths) = setup();
    let hook = |at| {
        if at == ReleaseBoundary::Config {
            fail(at)
        } else {
            Ok(())
        }
    };
    unmanage_with(
        &paths,
        "x",
        &[Harness::Codex].into(),
        false,
        &mut Vec::new(),
        &UnmanageHooks {
            before_save: Some(&hook),
        },
    )
    .unwrap_err();
    let lock = paths.acquire_lock().unwrap();
    let mut registry = crate::mcp::target::Registry::load(&paths).unwrap();
    registry.targets.insert(
        "peer".into(),
        crate::mcp::target::Target {
            id: "peer".into(),
            harness: Harness::Codex,
            config_dir: Some(root.path().join("peer")),
        },
    );
    store::write_atomic(&paths.config, registry.render().as_bytes()).unwrap();
    crate::mcp::target::validate(&paths).unwrap();
    drop(lock);
    unmanage(
        &paths,
        "x",
        &[Harness::Codex].into(),
        false,
        &mut Vec::new(),
    )
    .unwrap();
    assert!(state::load(&paths).unwrap().releases.is_empty());
    assert_eq!(
        paths
            .load_config()
            .unwrap()
            .selection("x")
            .unwrap()
            .harnesses,
        HarnessSet::Only([Harness::Antigravity, Harness::Claude].into())
    );
}
