use std::fs;

use super::*;
use crate::config::UserConfig;
use crate::mcp::store::init;
use crate::mcp::sync::{SyncOptions, sync};
use crate::source::SourceKind;

const SERVER: &str =
    "name = \"one\"\n[transport]\ntype = \"stdio\"\ncommand = \"node\"\nargs = [\"server.js\"]\n";

fn environment(root: &Path) -> Environment {
    Environment {
        home: Some(root.as_os_str().to_owned()),
        path: Some(root.join("empty-bin").into_os_string()),
        ..Environment::default()
    }
}

#[test]
fn compact_summary_should_skip_uninitialized_stores_and_surface_corrupt_ones() {
    let dir = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(dir.path().join("store/mcp"));
    let env = environment(dir.path());
    assert!(compact_summary(&paths.root, &env).is_none());
    assert!(!paths.root.exists());

    init(&paths, false).unwrap();
    fs::remove_file(&paths.lock).unwrap();
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.configured_sources, 1);
    assert_eq!(summary.selected_servers, 0);
    assert_eq!(summary.drift_or_sync_needed, 0);
    assert_eq!(summary.warnings_or_errors, 0);
    assert!(summary.next_command.is_none());
    assert!(!paths.lock.exists());

    fs::write(&paths.config, "broken").unwrap();
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.warnings_or_errors, 1);
    assert!(summary.next_command.unwrap().ends_with("mcp doctor"));
    assert_eq!(fs::read_to_string(&paths.config).unwrap(), "broken");
    assert!(!paths.lock.exists());
}

#[test]
fn compact_summary_should_count_changes_at_each_target_and_deduplicate_servers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let paths = StorePaths::new(root.join("store/mcp"));
    let env = environment(&root);
    init(&paths, false).unwrap();
    fs::write(paths.local_root.join("servers/one.toml"), SERVER).unwrap();
    for id in ["first", "second"] {
        fs::create_dir(root.join(id)).unwrap();
        fs::write(root.join(id).join("config.toml"), "").unwrap();
    }
    let config = format!(
        "schema_version = 2\n\
         [[targets]]\nid = 'first'\nharness = 'codex'\nconfig_dir = {:?}\n\
         [[targets]]\nid = 'second'\nharness = 'codex'\nconfig_dir = {:?}\n\
         [[selections]]\nserver = 'one'\ntargets = ['first', 'second']\n",
        root.join("first"),
        root.join("second"),
    );
    fs::write(&paths.config, &config).unwrap();
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.selected_servers, 1);
    assert_eq!(summary.drift_or_sync_needed, 2);
    assert_eq!(summary.warnings_or_errors, 0);
    assert!(
        summary
            .next_command
            .unwrap()
            .ends_with("mcp sync --dry-run --target first")
    );
    assert_eq!(
        fs::read_to_string(root.join("first/config.toml")).unwrap(),
        ""
    );
    assert_eq!(fs::read_to_string(&paths.config).unwrap(), config);

    let registry = Registry::load(&paths).unwrap();
    for target in ["first", "second"] {
        let target = &registry.targets[target];
        let mut scoped = paths.clone();
        scoped.target = Some(target.clone());
        scoped.target_environment = Some(env.clone());
        let (_, error) = sync(
            &scoped,
            &target.environment(&env),
            &SyncOptions::default(),
            &mut Vec::new(),
        )
        .unwrap();
        assert!(error.is_none(), "{error:?}");
    }
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.drift_or_sync_needed, 0);
    assert!(summary.next_command.is_none());

    let file = root.join("first/config.toml");
    let edited = fs::read_to_string(&file)
        .unwrap()
        .replace("server.js", "edited.js");
    fs::write(&file, &edited).unwrap();
    fs::write(root.join("second/config.toml"), "bad TOML }").unwrap();
    let journal = fs::read(&paths.state).unwrap();
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.drift_or_sync_needed, 1);
    assert_eq!(summary.warnings_or_errors, 2);
    assert!(
        summary
            .next_command
            .unwrap()
            .ends_with("mcp doctor --target first")
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), edited);
    assert_eq!(fs::read(&paths.state).unwrap(), journal);
}

#[test]
fn compact_summary_should_count_missing_approvals_without_git_or_a_store_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("store");
    let parent = crate::store::StorePaths::new(root.clone());
    let paths = StorePaths::new(parent.mcp.root.clone());
    init(&paths, false).unwrap();
    let mut config = UserConfig::default_for_store(&root);
    let mut team = config.sources[0].clone();
    team.id = "team".to_owned();
    team.kind = SourceKind::Team;
    team.path = parent.sources_dir.join("team/checkout");
    team.url = Some("https://example.test/team.git".to_owned());
    config.sources.push(team);
    crate::store::write_config(&parent, &config).unwrap();
    let config = paths.load_config().unwrap();
    let source = &config.sources[0].id;
    let selection = format!(
        "schema_version = 2\n[[selections]]\nserver = 'one'\nsource = '{source}'\n\
         targets = ['default-codex', 'default-claude']\n"
    );
    fs::write(&paths.config, selection).unwrap();

    let _parent_lock = crate::store::StoreLock::acquire(&parent).unwrap();
    let _mcp_lock = paths.acquire_lock().unwrap();
    let env = environment(dir.path());
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.configured_sources, 2);
    assert_eq!(summary.selected_servers, 1);
    assert_eq!(summary.pending_approvals, 1);
    assert_eq!(summary.drift_or_sync_needed, 0);
    assert_eq!(summary.inherited_sources_unchecked, 1);
    assert!(
        summary
            .next_command
            .unwrap()
            .ends_with(&format!("mcp approve one --source {source} --dry-run",))
    );
    assert!(!paths.approvals.exists());

    // An earlier approval says nothing about the current team definition,
    // which may be held for a new approval: only `mcp next` can tell.
    let mut approvals = approval::load(&paths).unwrap();
    approvals.approve(&ApprovalKey::new(source, "one"), &"a".repeat(64));
    approval::save(&paths, &_mcp_lock, &approvals).unwrap();
    let summary = compact_summary(&paths.root, &env).unwrap();
    assert_eq!(summary.pending_approvals, 0);
    assert_eq!(summary.inherited_sources_unchecked, 1);
    let next = summary.next_command.unwrap();
    assert!(next.ends_with(" mcp next"), "{next}");
}
