use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::mcp::state::rule::{RuleKey, RuleRecord, RuleState};

/// A store with two Claude targets (`work`, `play`) and a Codex target
/// (`cx`), each with its own root under a temporary directory.
struct Fixture {
    _temp: tempfile::TempDir,
    base: PathBuf,
    paths: StorePaths,
    env: Environment,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(temp.path()).unwrap();
        let store = base.join("store");
        for dir in ["store", "home", "work", "play", "cx"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        let paths = StorePaths::new(store);
        let env = Environment {
            home: Some(base.join("home").into_os_string()),
            ..Environment::default()
        };
        let mut config = "schema_version = 2\n".to_owned();
        for (id, harness) in [("work", "claude"), ("play", "claude"), ("cx", "codex")] {
            config.push_str(&format!(
                "\n[[targets]]\nid = \"{id}\"\nharness = \"{harness}\"\nconfig_dir = \"{}\"\n",
                base.join(id).display()
            ));
        }
        fs::write(&paths.config, config).unwrap();
        Self {
            _temp: temp,
            base,
            paths,
            env,
        }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.base.join(relative)
    }

    /// Writes a v2 `state.toml` with one owned rule record per
    /// `(target, settings)`.
    fn rules(&self, records: &[(&str, &Path)]) {
        let mut text = "schema_version = 2\n".to_owned();
        for (target, settings) in records {
            text.push_str(&rule_block(settings, Some(target)));
        }
        fs::write(&self.paths.state, text).unwrap();
    }

    fn check(&self) -> Result<()> {
        let registry = Registry::load(&self.paths)?;
        let state = TargetState::load(&self.paths, &registry)?;
        preflight_registry(&self.paths, &registry, &state, &self.env)
    }
}

fn rule_block(settings: &Path, target: Option<&str>) -> String {
    let mut block = format!(
        "\n[[records]]\nkind = \"permission-rule\"\nharness = \"claude\"\nsettings = \"{}\"\n\
         array = \"deny\"\nrule = \"mcp__gh__delete_repo\"\nstatus = \"owned\"\n\
         inserted_array = true\ntime = 7\nversion = \"0.1.0\"\n",
        settings.display()
    );
    if let Some(target) = target {
        block.push_str(&format!("target = \"{target}\"\n"));
    }
    block
}

fn code(result: Result<()>) -> &'static str {
    match result {
        Err(Error::Target(refusal)) => refusal.reason(),
        other => panic!("not refused: {other:?}"),
    }
}

fn link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn v2_rule_records_should_load_view_update_and_render_by_target() {
    let fixture = Fixture::new();
    let settings = fixture.path("work/settings.json");
    fixture.rules(&[("work", &settings)]);
    let text = fs::read_to_string(&fixture.paths.state).unwrap();
    let registry = Registry::load(&fixture.paths).unwrap();
    let mut state = TargetState::load(&fixture.paths, &registry).unwrap();
    assert_eq!(
        state.render(),
        text.replace("permission-rule", "permission_rule")
    );
    let work = state.view(Some("work"));
    assert!(work.records.is_empty() && !work.is_empty());
    assert_eq!(
        work.rules.keys().next().unwrap(),
        &RuleKey {
            settings: settings.clone(),
            array: crate::mcp::adapter::claude::RuleArray::Deny,
            rule: "mcp__gh__delete_repo".to_owned(),
        }
    );
    assert!(state.view(None).is_empty());
    assert!(state.view(Some("play")).is_empty());
    // A scoped write of another target keeps the rule records.
    state.update(Some("play"), &State::default());
    state.update(None, &State::default());
    assert_eq!(
        state.render(),
        text.replace("permission-rule", "permission_rule")
    );
    state.update(Some("work"), &work);
    assert_eq!(
        state.render(),
        text.replace("permission-rule", "permission_rule")
    );
    // A rule record of a Codex target is refused like an entry record.
    fs::write(
        &fixture.paths.state,
        format!("schema_version = 2\n{}", rule_block(&settings, Some("cx"))),
    )
    .unwrap();
    assert_eq!(
        TargetState::load(&fixture.paths, &registry)
            .err()
            .unwrap()
            .reason(),
        "target_reference_unknown"
    );
}

#[test]
fn unscoped_should_update_route_rule_records_to_the_claude_compatibility_target() {
    let mut full = TargetState {
        releases: Vec::new(),
        states: BTreeMap::new(),
    };
    let mut state = State::default();
    state.rules.insert(
        RuleKey {
            settings: PathBuf::from("/h/.claude/settings.json"),
            array: crate::mcp::adapter::claude::RuleArray::Allow,
            rule: "mcp__gh__read".to_owned(),
        },
        RuleRecord {
            time: 7,
            version: "0.1.0".to_owned(),
            state: RuleState::Owned,
            inserted_array: false,
        },
    );
    full.update(None, &state);
    assert_eq!(full.view(Some("default-claude")), state);
    assert!(full.view(Some("default-codex")).is_empty());
    assert_eq!(full.view(None), state);
    assert!(full.render().contains("target = \"default-claude\"\n"));
}

#[test]
fn legacy_state_should_be_refused_without_conversion() {
    let fixture = Fixture::new();
    let text = "schema_version = 1\n";
    fs::write(&fixture.paths.state, text).unwrap();
    assert!(validate(&fixture.paths).is_err());
    assert_eq!(fs::read_to_string(&fixture.paths.state).unwrap(), text);
}

#[test]
fn saving_rule_records_into_a_codex_target_should_be_refused() {
    let fixture = Fixture::new();
    let mut paths = StorePaths::new(fixture.paths.root.clone());
    let registry = Registry::load(&paths).unwrap();
    paths.target = Some(registry.targets["cx"].clone());
    let mut state = State::default();
    state.rules.insert(
        RuleKey {
            settings: fixture.path("cx/settings.json"),
            array: crate::mcp::adapter::claude::RuleArray::Deny,
            rule: "mcp__gh__x".to_owned(),
        },
        RuleRecord {
            time: 7,
            version: "0.1.0".to_owned(),
            state: RuleState::Owned,
            inserted_array: false,
        },
    );
    let lock = paths.acquire_lock().unwrap();
    assert_eq!(
        code(crate::mcp::state::save(&paths, &lock, &state).map(|_| ())),
        "target_harness_mismatch"
    );
}

#[test]
fn saving_a_v2_state_that_should_load_would_reject_is_refused_without_a_write() {
    let fixture = Fixture::new();
    let settings = fixture.path("work/settings.json");
    fixture.rules(&[("work", &settings)]);
    let before = fs::read(&fixture.paths.state).unwrap();
    let mut paths = StorePaths::new(fixture.paths.root.clone());
    let registry = Registry::load(&paths).unwrap();
    paths.target = Some(registry.targets["work"].clone());
    // Two records of one (settings, array) that disagree on
    // `inserted_array`.
    let mut state = State::default();
    for (rule, inserted_array) in [("mcp__gh__a", true), ("mcp__gh__b", false)] {
        state.rules.insert(
            RuleKey {
                settings: settings.clone(),
                array: crate::mcp::adapter::claude::RuleArray::Deny,
                rule: rule.to_owned(),
            },
            RuleRecord {
                time: 7,
                version: "0.1.0".to_owned(),
                state: RuleState::Owned,
                inserted_array,
            },
        );
    }
    let lock = paths.acquire_lock().unwrap();
    let error = crate::mcp::state::save(&paths, &lock, &state).unwrap_err();
    assert_eq!(error.reason(), "state_corrupt");
    assert_eq!(fs::read(&fixture.paths.state).unwrap(), before);
}

#[test]
fn targets_without_rule_records_should_gain_no_settings_destination() {
    let fixture = Fixture::new();
    // Settings files that would overlap the store or another target are
    // nobody's destination while no rule record refers to them.
    link(&fixture.paths.state, &fixture.path("work/settings.json"));
    link(
        &fixture.path("work/settings.json"),
        &fixture.path("play/settings.json"),
    );
    fixture.check().unwrap();
    fixture.rules(&[]);
    fixture.check().unwrap();
}

#[test]
fn a_recorded_settings_path_should_stay_reserved_for_its_target() {
    let fixture = Fixture::new();
    // `work` moved away from `old` but still holds rules for its settings.
    let old = fixture.path("old/settings.json");
    fixture.rules(&[
        ("work", &old),
        ("work", &fixture.path("work/settings.json")),
    ]);
    fixture.check().unwrap();
    // Another target that holds rules for the same file collides.
    fixture.rules(&[("work", &old), ("play", &old)]);
    assert_eq!(code(fixture.check()), "target_destination_collision");
    // The scoped preflight of an uninvolved target does not check the pair.
    let mut scoped = StorePaths::new(fixture.paths.root.clone());
    let registry = Registry::load(&scoped).unwrap();
    scoped.target = Some(registry.targets["cx"].clone());
    preflight(&scoped, &fixture.env).unwrap();
    scoped.target = Some(registry.targets["play"].clone());
    assert_eq!(
        code(preflight(&scoped, &fixture.env)),
        "target_destination_collision"
    );
    // Recorded settings inside the store overlap it.
    fixture.rules(&[("work", &fixture.paths.root.join("settings.json"))]);
    assert_eq!(code(fixture.check()), "target_store_overlap");
}

#[test]
fn recorded_settings_should_be_checked_after_the_one_hop_symlink() {
    let fixture = Fixture::new();
    let work = fixture.path("work/settings.json");
    let play = fixture.path("play/settings.json");

    // A settings link into the store overlaps it, also when relative.
    link(&fixture.paths.state, &work);
    fixture.rules(&[("work", &work)]);
    assert_eq!(code(fixture.check()), "target_store_overlap");
    fs::remove_file(&work).unwrap();
    link(Path::new("../store/settings.json"), &work);
    assert_eq!(code(fixture.check()), "target_store_overlap");
    fs::remove_file(&work).unwrap();

    // Two rule-holding targets whose settings resolve to the same file.
    let shared = fixture.path("shared/settings.json");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "{}").unwrap();
    link(&shared, &work);
    link(Path::new("../shared/settings.json"), &play);
    fixture.rules(&[("work", &work)]);
    fixture.check().unwrap();
    fixture.rules(&[("work", &work), ("play", &play)]);
    assert_eq!(code(fixture.check()), "target_destination_collision");
    // The same with a dangling target: both reserve the missing file.
    fs::remove_file(&shared).unwrap();
    assert_eq!(code(fixture.check()), "target_destination_collision");
    fixture.rules(&[("work", &work)]);
    fixture.check().unwrap();

    // A settings link onto another target's client file collides.
    fs::remove_file(&work).unwrap();
    link(&fixture.path("cx/config.toml"), &work);
    assert_eq!(code(fixture.check()), "target_destination_collision");
}

#[test]
fn an_existing_regular_settings_file_should_be_a_destination_as_it_is() {
    let fixture = Fixture::new();
    let work = fixture.path("work/settings.json");
    fs::write(&work, "{}").unwrap();
    fixture.rules(&[("work", &work)]);
    fixture.check().unwrap();
    fixture.rules(&[("work", &work), ("play", &work)]);
    assert_eq!(code(fixture.check()), "target_destination_collision");
    // Inside the store, an existing file overlaps it.
    let inside = fixture.paths.root.join("settings.json");
    fs::write(&inside, "{}").unwrap();
    fixture.rules(&[("work", &inside)]);
    assert_eq!(code(fixture.check()), "target_store_overlap");
}

#[test]
fn a_recorded_settings_path_below_a_regular_file_should_be_unresolved() {
    let fixture = Fixture::new();
    let plain = fixture.path("work/plain");
    fs::write(&plain, "{}").unwrap();
    fixture.rules(&[("work", &plain.join("settings.json"))]);
    assert_eq!(code(fixture.check()), "target_path_unresolved");
}

#[test]
fn destinations_should_protect_the_parent_store_and_managed_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("dalo");
    crate::store::init_store(root.clone(), false).unwrap();
    fs::create_dir(root.join("mcp")).unwrap();
    let paths = StorePaths::new(root.join("mcp"));
    fs::write(&paths.config, "schema_version = 2\n").unwrap();
    let env = Environment {
        home: Some(temp.path().join("home").into_os_string()),
        claude_config_dir: Some(root.clone().into_os_string()),
        ..Environment::default()
    };
    assert_eq!(
        code(check_settings_destination(&paths, &env)),
        "target_store_overlap"
    );
    let registry = Registry::parse(&format!(
        "schema_version = 2\n[[targets]]\nid = \"bad\"\nharness = \"codex\"\nconfig_dir = {:?}\n",
        root.to_str().unwrap()
    ))
    .unwrap();
    let state = TargetState::load(&paths, &registry).unwrap();
    assert_eq!(
        code(preflight_registry(&paths, &registry, &state, &env)),
        "target_store_overlap"
    );
    for file in [
        root.join("config.toml"),
        root.join("settings.json"),
        root.join("sources/foreign/config.toml"),
    ] {
        assert_eq!(
            code(check_store_destination(&paths, &file)),
            "target_store_overlap"
        );
    }
    let alias = temp.path().join("alias.toml");
    fs::hard_link(root.join("config.toml"), &alias).unwrap();
    assert_eq!(
        code(check_store_destination(&paths, &alias)),
        "target_store_overlap"
    );
    {
        let external = temp.path().join("external");
        fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(&external, root.join("redirected")).unwrap();
        assert_eq!(
            code(check_store_destination(
                &paths,
                &external.join("settings.json")
            )),
            "target_store_overlap"
        );
    }
    check_store_destination(&paths, &temp.path().join("normal/settings.json")).unwrap();
}

#[test]
fn target_record_errors_should_keep_original_spans_and_record_indices() {
    let fixture = Fixture::new();
    let registry = Registry::load(&fixture.paths).unwrap();
    let settings = fixture.path("work/settings.json");
    let text = format!(
        "schema_version = 2\n# Original input, including comments.\n{}{}{}",
        rule_block(&settings, Some("work")),
        rule_block(&settings, Some("play")),
        rule_block(&settings, Some("work"))
            .replace("mcp__gh__delete_repo", "mcp__gh__write")
            .replace("inserted_array = true", "inserted_array = 42"),
    );
    let offset = text.rfind("42").unwrap();
    let (expected_line, expected_column) = spanned::line_column(&text, offset);
    match TargetState::parse(&text, &fixture.paths, &registry)
        .err()
        .unwrap()
    {
        Error::StateCorrupt {
            path,
            line,
            column,
            field,
        } => {
            assert_eq!(path, fixture.paths.state);
            assert_eq!((line, column), (expected_line, expected_column));
            assert_eq!(field, "records[2].inserted_array");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn target_record_order_and_uniqueness_should_be_scoped_and_bytes_stay_canonical() {
    let fixture = Fixture::new();
    let registry = Registry::load(&fixture.paths).unwrap();
    let settings = fixture.path("work/settings.json");
    let a = rule_block(&settings, Some("work"));
    let b = a.replace("delete_repo", "write");
    let other = a.replace("target = \"work\"", "target = \"play\"");
    let text = format!("schema_version = 2\n{a}{other}{b}");
    let state = TargetState::parse(&text, &fixture.paths, &registry).unwrap();
    assert_eq!(state.view(Some("work")).rules.len(), 2);
    assert_eq!(state.view(Some("play")).rules.len(), 1);
    // Compare with the previous writer's roundtrip, including table decor.
    let mut expected = DocumentMut::new();
    expected["schema_version"] = value(2);
    let mut records = Vec::new();
    for (id, scoped) in &state.states {
        let legacy: DocumentMut = scoped.render().parse().unwrap();
        for mut record in tables(legacy.as_table(), "records").unwrap() {
            record["target"] = value(id);
            records.push(record);
        }
    }
    array_tables(&mut expected, "records", records);
    assert_eq!(state.render(), expected.to_string());
    for invalid in [
        format!("schema_version = 2\n{a}{other}{a}"),
        format!("schema_version = 2\n{b}{other}{a}"),
        format!(
            "schema_version = 2\n{a}{}",
            b.replace("inserted_array = true\n", "")
        ),
    ] {
        assert!(matches!(
            TargetState::parse(&invalid, &fixture.paths, &registry),
            Err(Error::StateCorrupt { .. })
        ));
    }
}

#[test]
fn target_state_should_keep_array_of_tables_shape_restriction() {
    let fixture = Fixture::new();
    let registry = Registry::load(&fixture.paths).unwrap();
    for records in ["[]", "[{}]", "{}", "1"] {
        let text = format!("schema_version = 2\nrecords = {records}\n");
        assert!(matches!(
            TargetState::parse(&text, &fixture.paths, &registry),
            Err(Error::Target(TargetError::StoreCorrupt))
        ));
    }
}
