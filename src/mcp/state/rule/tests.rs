use std::path::{Path, PathBuf};

use super::*;
use crate::mcp::adapter::Scope;
use crate::mcp::config::Harness;
use crate::mcp::error::Error;
use crate::mcp::state::{Hashes, Record, RecordKey, State, load, save};
use crate::mcp::store::StorePaths;

const SEPARATOR: &str = "\n[[records]]\n";

fn key(settings: &str, array: RuleArray, rule: &str) -> RuleKey {
    RuleKey {
        settings: PathBuf::from(settings),
        array,
        rule: rule.to_owned(),
    }
}

fn pending(op: RuleOp, prior_count: u64) -> RuleState {
    RuleState::Pending { op, prior_count }
}

fn record(state: RuleState, inserted_array: bool) -> RuleRecord {
    RuleRecord {
        time: 7,
        version: "0.1.0".to_owned(),
        state,
        inserted_array,
    }
}

fn entry(harness: Harness, name: &str) -> (RecordKey, Record) {
    let mut record = Record::owned(
        PathBuf::from("/h/.claude.json"),
        Hashes {
            sent: "a".repeat(64),
            readback: "a".repeat(64),
            definition_hash: "f".repeat(64),
            written: true,
        },
    );
    record.time = 7;
    record.version = "0.1.0".to_owned();
    (
        RecordKey {
            harness,
            scope: Scope::User,
            name: name.to_owned(),
        },
        record,
    )
}

/// Two entry records, then four rule records over two settings files.
fn mixed() -> State {
    let mut state = State::default();
    state
        .records
        .extend([entry(Harness::Claude, "gh"), entry(Harness::Codex, "gh")]);
    state.rules.extend([
        (
            key("/b/settings.json", RuleArray::Ask, "mcp__gh__write"),
            record(pending(RuleOp::Remove, 1), false),
        ),
        (
            key("/a/settings.json", RuleArray::Deny, "mcp__gh__drop"),
            record(pending(RuleOp::Add, 0), true),
        ),
        (
            key("/a/settings.json", RuleArray::Allow, "mcp__gh__read"),
            record(RuleState::Owned, false),
        ),
        (
            key("/a/settings.json", RuleArray::Deny, "mcp__gh__delete_repo"),
            record(RuleState::Owned, true),
        ),
    ]);
    state
}

/// The `[[records]]` blocks of a rendered state, after the header.
fn blocks(text: &str) -> (String, Vec<String>) {
    let mut parts = text.split(SEPARATOR).map(str::to_owned);
    let header = parts.next().unwrap();
    (header, parts.collect())
}

fn join(header: &str, blocks: &[String]) -> String {
    let mut text = header.to_owned();
    for block in blocks {
        text.push_str(SEPARATOR);
        text.push_str(block);
    }
    text
}

/// The `field` of a `state-corrupt` error.
fn corrupt_field(text: &str) -> String {
    match State::parse(text, Path::new("/s/state.toml")) {
        Err(Error::StateCorrupt { field, .. }) => field,
        other => panic!("not corrupt: {other:?}\n{text}"),
    }
}

#[test]
fn rule_records_should_round_trip_after_the_entry_records_in_canonical_order() {
    let state = mixed();
    let text = state.render();
    let (header, blocks) = blocks(&text);
    assert_eq!(header, "schema_version = 2\n");
    assert_eq!(blocks.len(), 6);
    assert!(
        blocks[0].starts_with("harness = \"claude\"\nscope"),
        "{text}"
    );
    assert!(blocks[1].starts_with("harness = \"codex\""), "{text}");
    // Settings path, then allow < ask < deny, then rule.
    let rules: Vec<&str> = blocks[2..]
        .iter()
        .map(|block| block.lines().nth(4).unwrap())
        .collect();
    assert_eq!(
        rules,
        [
            "rule = \"mcp__gh__read\"",
            "rule = \"mcp__gh__delete_repo\"",
            "rule = \"mcp__gh__drop\"",
            "rule = \"mcp__gh__write\"",
        ]
    );
    assert_eq!(
        blocks[3],
        "kind = \"permission_rule\"\nharness = \"claude\"\nsettings = \"/a/settings.json\"\n\
         array = \"deny\"\nrule = \"mcp__gh__delete_repo\"\nstatus = \"owned\"\n\
         inserted_array = true\ntime = 7\nversion = \"0.1.0\"\n"
    );
    assert_eq!(
        blocks[5],
        "kind = \"permission_rule\"\nharness = \"claude\"\nsettings = \"/b/settings.json\"\n\
         array = \"ask\"\nrule = \"mcp__gh__write\"\nstatus = \"pending\"\nop = \"remove\"\n\
         prior_count = 1\ntime = 7\nversion = \"0.1.0\"\n"
    );
    assert_eq!(State::parse(&text, Path::new("/s")).unwrap(), state);
    assert!(!state.is_empty());
    assert_eq!(
        state.rule_settings().into_iter().collect::<Vec<_>>(),
        [Path::new("/a/settings.json"), Path::new("/b/settings.json")]
    );

    // A store that holds only rule records.
    let mut rules_only = state;
    rules_only.records.clear();
    let text = rules_only.render();
    assert!(text.starts_with("schema_version = 2\n\n[[records]]\nkind = \"permission_rule\""));
    assert_eq!(State::parse(&text, Path::new("/s")).unwrap(), rules_only);
}

#[test]
fn rule_record_kind_should_read_the_legacy_kebab_spelling_and_write_snake_case() {
    let state = mixed();
    let current = state.render();
    assert!(!current.contains("permission-rule"), "{current}");
    let legacy = current.replace("kind = \"permission_rule\"", "kind = \"permission-rule\"");
    assert_ne!(legacy, current);
    let parsed = State::parse(&legacy, Path::new("/s")).unwrap();
    assert_eq!(parsed, state);
    assert_eq!(parsed.render(), current);
}

#[test]
fn a_store_without_rule_records_should_render_as_before() {
    let mut state = State::default();
    state.records.extend([entry(Harness::Codex, "gh")]);
    let digest = "a".repeat(64);
    let definition = "f".repeat(64);
    assert_eq!(
        state.render(),
        format!(
            "schema_version = 2\n\n[[records]]\nharness = \"codex\"\nscope = \"user\"\n\
             name = \"gh\"\nfile = \"/h/.claude.json\"\nstatus = \"owned\"\n\
             sent = \"{digest}\"\nreadback = \"{digest}\"\ndefinition_hash = \"{definition}\"\n\
             written = true\ntime = 7\nversion = \"0.1.0\"\n"
        )
    );
    assert!(State::default().is_empty());
    assert_eq!(State::default().render(), "schema_version = 2\n");
    // Unsorted entry records stay tolerated.
    let mut two = state.clone();
    two.records.extend([entry(Harness::Claude, "gh")]);
    let (header, mut parts) = blocks(&two.render());
    parts.swap(0, 1);
    assert_eq!(
        State::parse(&join(&header, &parts), Path::new("/s")).unwrap(),
        two
    );
}

#[test]
fn every_deviation_of_a_rule_record_should_be_corrupt() {
    let text = mixed().render();
    let (header, parts) = blocks(&text);
    // The edits apply to the owned `allow` rule (block 2) or the pending
    // `add` (block 4); each names the field it breaks.
    let edit = |index: usize, from: &str, to: &str| {
        let mut changed = parts.clone();
        assert!(changed[index].contains(from), "{from}");
        changed[index] = changed[index].replacen(from, to, 1);
        join(&header, &changed)
    };
    let long = format!("mcp__gh__{}", "t".repeat(120));
    let cases = [
        (edit(2, "status = ", "extra = 1\nstatus = "), "records[2]"),
        (
            edit(2, "kind = \"permission_rule\"", "kind = \"rule\""),
            "records[2].kind",
        ),
        (
            edit(2, "kind = \"permission_rule\"", "kind = 1"),
            "records[2].kind",
        ),
        (
            edit(2, "harness = \"claude\"", "harness = \"codex\""),
            "records[2].harness",
        ),
        (edit(2, "harness = \"claude\"\n", ""), "records[2].harness"),
        (
            edit(2, "settings = \"/a/", "settings = \"a/"),
            "records[2].settings",
        ),
        (
            edit(2, "settings = \"/a/settings.json\"", "settings = 1"),
            "records[2].settings",
        ),
        (
            edit(2, "array = \"allow\"", "array = \"maybe\""),
            "records[2].array",
        ),
        (
            edit(2, "array = \"allow\"", "array = \"Allow\""),
            "records[2].array",
        ),
        (edit(2, "mcp__gh__read", "gh__read"), "records[2].rule"),
        (edit(2, "mcp__gh__read", "mcp__gh"), "records[2].rule"),
        (edit(2, "mcp__gh__read", "mcp__gh__"), "records[2].rule"),
        (edit(2, "mcp__gh__read", "mcp__GH__read"), "records[2].rule"),
        (edit(2, "mcp__gh__read", "mcp____read"), "records[2].rule"),
        (
            edit(2, "mcp__gh__read", "mcp__gh__re.ad"),
            "records[2].rule",
        ),
        (
            edit(2, "mcp__gh__read", "mcp__gh__re ad"),
            "records[2].rule",
        ),
        (edit(2, "mcp__gh__read", "mcp__gh__*"), "records[2].rule"),
        (edit(2, "mcp__gh__read", &long), "records[2].rule"),
        (
            edit(2, "status = \"owned\"", "status = \"pending\""),
            "records[2].status",
        ),
        (
            edit(2, "status = \"owned\"", "status = \"owned\"\nop = \"add\""),
            "records[2].status",
        ),
        (
            edit(2, "status = \"owned\"", "status = \"other\""),
            "records[2].status",
        ),
        (edit(4, "op = \"add\"", "op = \"update\""), "records[4].op"),
        (edit(4, "op = \"add\"\n", ""), "records[4].status"),
        (
            edit(
                2,
                "status = \"owned\"",
                "status = \"owned\"\nprior_count = 0",
            ),
            "records[2].prior_count",
        ),
        (edit(4, "prior_count = 0\n", ""), "records[4].prior_count"),
        (
            edit(4, "prior_count = 0", "prior_count = -1"),
            "records[4].prior_count",
        ),
        (
            edit(4, "prior_count = 0", "prior_count = \"0\""),
            "records[4].prior_count",
        ),
        (
            edit(4, "inserted_array = true", "inserted_array = false"),
            "records[4].inserted_array",
        ),
        (
            edit(4, "inserted_array = true", "inserted_array = 1"),
            "records[4].inserted_array",
        ),
        (edit(2, "time = 7", "time = -7"), "records[2].time"),
        (edit(2, "time = 7\n", ""), "records[2].time"),
        (edit(2, "version = \"0.1.0\"\n", ""), "records[2].version"),
        // The two `deny` records of /a disagree on `inserted_array`.
        (edit(4, "inserted_array = true\n", ""), "records[4]"),
    ];
    for (text, field) in &cases {
        assert_eq!(corrupt_field(text), *field, "{text}");
    }
    // Order: rule records sorted and unique, after every entry record.
    let reorder = |order: &[usize]| {
        let changed: Vec<String> = order.iter().map(|index| parts[*index].clone()).collect();
        join(&header, &changed)
    };
    for (order, field) in [
        (&[0, 1, 3, 2, 4, 5][..], "records[3]"),
        (&[0, 1, 2, 3, 5, 4], "records[5]"),
        (&[0, 2, 1, 3, 4, 5], "records[2]"),
        (&[2, 0, 1, 3, 4, 5], "records[1]"),
        (&[0, 1, 2, 2, 3, 4, 5], "records[3]"),
        (&[0, 1, 2, 3, 4, 5, 5], "records[6]"),
    ] {
        assert_eq!(corrupt_field(&reorder(order)), field, "{order:?}");
    }
    let error = State::parse(&reorder(&[0, 1, 3, 2, 4, 5]), Path::new("/s")).unwrap_err();
    assert_eq!(error.reason(), "state_corrupt");
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn state_should_settle_rule_records_by_occurrence_count() {
    let owned = record(RuleState::Owned, true);
    let settle = |op: RuleOp, prior_count: u64, count: usize| {
        settle_rule(&record(pending(op, prior_count), true), count)
    };
    let promoted = (Some(owned.clone()), Settled::Promoted);
    let reverted = (Some(owned.clone()), Settled::Reverted);
    let dropped = (None, Settled::Dropped);
    // (op, prior_count, count now, result)
    let cases = [
        // A plain add: absent before; present now, or not.
        (RuleOp::Add, 0, 1, &promoted),
        (RuleOp::Add, 0, 0, &dropped),
        // dalo-mcp's writer never adds a second decoded-equal element
        // (`EditSet::add` is a no-op when one is present), so a grown count
        // over an existing element comes only from another writer; the
        // count must still grow for a promotion.
        (RuleOp::Add, 1, 2, &promoted),
        (RuleOp::Add, 1, 1, &dropped),
        (RuleOp::Add, 2, 1, &dropped),
        // A plain remove: completed, or not.
        (RuleOp::Remove, 1, 0, &dropped),
        (RuleOp::Remove, 1, 1, &reverted),
        // A remove next to a hand-made duplicate: the duplicate survives a
        // crash after the removal and is not taken for the owned element.
        (RuleOp::Remove, 2, 1, &dropped),
        (RuleOp::Remove, 2, 2, &reverted),
        // Someone else added another occurrence: still owned.
        (RuleOp::Remove, 1, 2, &reverted),
        (RuleOp::Remove, 3, 0, &dropped),
        // Already absent before the remove: nothing of dalo-mcp's remains, and
        // an equal element that appeared since is not dalo-mcp's.
        (RuleOp::Remove, 0, 0, &dropped),
        (RuleOp::Remove, 0, 1, &dropped),
    ];
    for (op, prior_count, count, expected) in cases {
        assert_eq!(
            settle(op, prior_count, count),
            *expected,
            "{op:?} {prior_count} -> {count}"
        );
    }
    for count in [0, 1, 2] {
        assert_eq!(settle_rule(&owned, count), promoted, "owned {count}");
    }
    let plain = record(pending(RuleOp::Add, 0), false);
    assert!(!settle_rule(&plain, 1).0.unwrap().inserted_array);
    // A count beyond the range of a recorded count still compares.
    let huge = record(pending(RuleOp::Remove, u64::MAX), true);
    assert_eq!(settle_rule(&huge, usize::MAX), reverted);
}

#[test]
fn state_should_save_rule_records() {
    let temp = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(temp.path().to_path_buf());
    crate::mcp::store::init(&paths, false).unwrap();
    let lock = paths.acquire_lock().unwrap();
    save(&paths, &lock, &mixed()).unwrap();
    assert_eq!(load(&paths).unwrap(), mixed());
    {
        use std::os::unix::ffi::OsStrExt;
        let mut lossy = mixed();
        lossy.rules.insert(
            RuleKey {
                settings: PathBuf::from(std::ffi::OsStr::from_bytes(b"/c/\xff/settings.json")),
                array: RuleArray::Deny,
                rule: "mcp__gh__x".to_owned(),
            },
            record(RuleState::Owned, false),
        );
        let error = save(&paths, &lock, &lossy).unwrap_err();
        assert_eq!(error.reason(), "harness_path_not_utf8");
        assert_eq!(load(&paths).unwrap(), mixed());
    }
}

/// Two records of one (settings, array) that disagree on `inserted_array`.
fn disagreeing() -> State {
    let mut state = State::default();
    state.rules.extend([
        (
            key("/a/settings.json", RuleArray::Deny, "mcp__gh__a"),
            record(RuleState::Owned, true),
        ),
        (
            key("/a/settings.json", RuleArray::Deny, "mcp__gh__b"),
            record(RuleState::Owned, false),
        ),
    ]);
    state
}

#[test]
fn saving_a_state_that_should_load_would_reject_is_refused_without_a_write() {
    let temp = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(temp.path().to_path_buf());
    crate::mcp::store::init(&paths, false).unwrap();
    let lock = paths.acquire_lock().unwrap();
    save(&paths, &lock, &mixed()).unwrap();
    let before = std::fs::read(&paths.state).unwrap();
    let error = save(&paths, &lock, &disagreeing()).unwrap_err();
    assert_eq!(error.reason(), "state_corrupt");
    assert_eq!(std::fs::read(&paths.state).unwrap(), before);
    assert_eq!(load(&paths).unwrap(), mixed());
}

#[test]
fn only_owned_deny_and_should_ask_records_are_verified_by_server() {
    let owned = record(RuleState::Owned, false);
    let rules: std::collections::BTreeMap<RuleKey, RuleRecord> = [
        (key("/s.json", RuleArray::Allow, "mcp__a__x"), owned.clone()),
        (key("/s.json", RuleArray::Ask, "mcp__a__y"), owned.clone()),
        (key("/s.json", RuleArray::Deny, "mcp__a__z"), owned.clone()),
        (key("/s.json", RuleArray::Deny, "mcp__b_c__x_y"), owned),
        (
            key("/s.json", RuleArray::Deny, "mcp__d__x"),
            record(pending(RuleOp::Add, 0), false),
        ),
    ]
    .into_iter()
    .collect();
    let grouped = verified_by_server(&rules);
    let names: Vec<(&str, Vec<&str>)> = grouped
        .iter()
        .map(|(server, keys)| (*server, keys.iter().map(|key| key.rule.as_str()).collect()))
        .collect();
    assert_eq!(
        names,
        [
            ("a", vec!["mcp__a__y", "mcp__a__z"]),
            ("b_c", vec!["mcp__b_c__x_y"]),
        ]
    );
    let first = grouped["a"][0];
    assert_eq!(
        first.as_check(),
        (Path::new("/s.json"), RuleArray::Ask, "mcp__a__y")
    );
}
