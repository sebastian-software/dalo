//! Unit tests of the Claude Code permissions writer: insertion format,
//! splice, refusals, symlinks, the concurrent-change recheck, the read-back
//! restore and the read-only presence query. Every file lives in a tempdir.

use super::*;
use crate::mcp::adapter::Hooks;
use std::ffi::OsString;
use tempfile::TempDir;

/// The destination lock of `target`, as [`apply`] takes it.
fn lock(target: &Target) -> DestinationLock {
    crate::destination_lock::acquire(&target.path).unwrap()
}

const A: RuleArray = RuleArray::Allow;
const Q: RuleArray = RuleArray::Ask;
const D: RuleArray = RuleArray::Deny;

struct Fixture {
    temp: TempDir,
    env: Environment,
}

impl Fixture {
    /// `CLAUDE_CONFIG_DIR` is `<temp>/claude`, which exists.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir_all(temp.path().join("claude")).unwrap();
        fs::create_dir_all(temp.path().join("home")).unwrap();
        let env = Environment {
            home: Some(OsString::from(temp.path().join("home"))),
            claude_config_dir: Some(OsString::from(temp.path().join("claude"))),
            ..Environment::default()
        };
        Self { temp, env }
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    fn settings(&self) -> PathBuf {
        self.root().join("claude/settings.json")
    }

    fn location(&self) -> SettingsLocation {
        SettingsLocation::resolve(&self.env).unwrap()
    }

    fn write(&self, text: &str) {
        fs::write(self.settings(), text).unwrap();
    }

    fn text(&self) -> String {
        fs::read_to_string(self.settings()).unwrap()
    }

    fn apply(&self, edits: &EditSet) -> std::result::Result<WriteOutcome, PermissionsError> {
        apply(&self.location(), edits, &Hooks::default())
    }

    /// Writes `before`, applies `edits` and returns the new text.
    fn splice(&self, before: &str, edits: &EditSet) -> String {
        self.write(before);
        self.apply(edits).unwrap();
        self.text()
    }
}

fn edits(build: impl FnOnce(&mut EditSet)) -> EditSet {
    let mut edits = EditSet::new();
    build(&mut edits);
    edits
}

fn add(array: RuleArray, rule: &str) -> EditSet {
    edits(|edits| {
        edits.add(array, rule);
    })
}

fn remove(array: RuleArray, rule: &str) -> EditSet {
    edits(|edits| {
        edits.remove(array, rule);
    })
}

fn refusal(result: std::result::Result<impl Sized, PermissionsError>) -> &'static str {
    match result {
        Err(PermissionsError::Refused(refusal)) => refusal.code(),
        Err(other) => panic!("not a refusal: {other:?}"),
        Ok(_) => panic!("not refused"),
    }
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_missing_permissions_object_should_be_inserted_after_the_last_member() {
    let fixture = Fixture::new();
    let before = "{\n  \"model\": \"x\",\n  \"env\": {\"T\": \"CANARY\"}\n}\n";
    let edits = edits(|edits| {
        edits.add(D, "mcp__s__d").add(A, "mcp__s__a");
    });
    let after = fixture.splice(before, &edits);
    assert_eq!(
        after,
        "{\n  \"model\": \"x\",\n  \"env\": {\"T\": \"CANARY\"},\n  \"permissions\": {\n    \
         \"allow\": [\n      \"mcp__s__a\"\n    ],\n    \"deny\": [\n      \"mcp__s__d\"\n    \
         ]\n  }\n}\n"
    );
    let outcome = fixture.apply(&edits).unwrap();
    assert!(!outcome.written, "a second run is a no-op");
    assert_eq!(
        outcome
            .rules
            .iter()
            .map(|rule| rule.result)
            .collect::<Vec<_>>(),
        [RuleResult::AlreadyPresent, RuleResult::AlreadyPresent]
    );
}

#[test]
fn the_outcome_should_report_the_inserted_arrays() {
    let fixture = Fixture::new();
    fixture.write("{\"permissions\": {\"ask\": []}}");
    let outcome = fixture
        .apply(&edits(|edits| {
            edits.add(A, "a").add(Q, "q").add(D, "d");
        }))
        .unwrap();
    assert!(outcome.written);
    assert!(!outcome.created);
    assert_eq!(outcome.inserted_arrays, BTreeSet::from([A, D]));
    assert!(outcome.removed_arrays.is_empty());
    assert_eq!(outcome.target, fixture.settings());
    assert_eq!(
        outcome.rules,
        [
            RuleOutcome {
                array: A,
                rule: "a".into(),
                result: RuleResult::Added
            },
            RuleOutcome {
                array: Q,
                rule: "q".into(),
                result: RuleResult::Added
            },
            RuleOutcome {
                array: D,
                rule: "d".into(),
                result: RuleResult::Added
            },
        ]
    );
}

#[test]
fn an_empty_object_should_grow_to_one_member() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.splice("{}\n", &add(A, "a")),
        "{\n  \"permissions\": {\n    \"allow\": [\n      \"a\"\n    ]\n  }\n}\n"
    );
    // Whitespace inside an empty object is part of the changed region.
    assert_eq!(
        fixture.splice(" { \n } ", &add(Q, "q")),
        " {\n  \"permissions\": {\n    \"ask\": [\n      \"q\"\n    ]\n  }\n} "
    );
}

#[test]
fn an_empty_permissions_object_should_grow_one_indent_deeper() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.splice("{\n\t\"permissions\": {}\n}", &add(Q, "q")),
        "{\n\t\"permissions\": {\n\t\t\"ask\": [\n\t\t\t\"q\"\n\t\t]\n\t}\n}"
    );
}

#[test]
fn missing_arrays_should_be_appended_in_fixed_order() {
    let fixture = Fixture::new();
    let before = "{\n  \"permissions\": {\n    \"defaultMode\": \"default\"\n  }\n}";
    let after = fixture.splice(
        before,
        &edits(|edits| {
            edits.add(D, "d").add(A, "a");
        }),
    );
    assert_eq!(
        after,
        "{\n  \"permissions\": {\n    \"defaultMode\": \"default\",\n    \"allow\": [\n      \
         \"a\"\n    ],\n    \"deny\": [\n      \"d\"\n    ]\n  }\n}"
    );
}

#[test]
fn a_single_line_array_should_grow_inline_and_an_empty_one_grows_multi_line() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.splice(
            "{\"permissions\": {\"allow\": [\"Bash(ls)\"]}}",
            &add(A, "mcp__s__t")
        ),
        "{\"permissions\": {\"allow\": [\"Bash(ls)\", \"mcp__s__t\"]}}"
    );
    assert_eq!(
        fixture.splice("{\"permissions\": {\"deny\": [ ]}}", &add(D, "x")),
        "{\"permissions\": {\"deny\": [\n      \"x\"\n    ]}}"
    );
}

#[test]
fn a_multi_line_array_should_get_one_element_per_line() {
    let fixture = Fixture::new();
    let before = "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  },\n  \
                  \"theme\": \"dark\"\n}\n";
    let after = fixture.splice(
        before,
        &edits(|edits| {
            edits.add(A, "b").add(A, "a");
        }),
    );
    assert_eq!(
        after,
        "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\",\n      \"a\",\n      \
         \"b\"\n    ]\n  },\n  \"theme\": \"dark\"\n}\n"
    );
}

#[test]
fn a_removal_should_take_the_element_and_its_separator() {
    let fixture = Fixture::new();
    let multi = "{\"permissions\": {\"deny\": [\n  \"a\",\n  \"b\",\n  \"c\"\n]}}";
    for (rule, expected) in [
        (
            "a",
            "{\"permissions\": {\"deny\": [\n  \"b\",\n  \"c\"\n]}}",
        ),
        (
            "b",
            "{\"permissions\": {\"deny\": [\n  \"a\",\n  \"c\"\n]}}",
        ),
        (
            "c",
            "{\"permissions\": {\"deny\": [\n  \"a\",\n  \"b\"\n]}}",
        ),
    ] {
        assert_eq!(fixture.splice(multi, &remove(D, rule)), expected, "{rule}");
    }
    assert_eq!(
        fixture.splice("{\"permissions\": {\"deny\": [\"a\"]}}", &remove(D, "a")),
        "{\"permissions\": {\"deny\": []}}"
    );
    let outcome = fixture.apply(&remove(D, "a")).unwrap();
    assert!(!outcome.written);
    assert_eq!(outcome.rules[0].result, RuleResult::Absent);
}

#[test]
fn a_hand_made_duplicate_should_survive_a_removal() {
    let fixture = Fixture::new();
    let after = fixture.splice(
        "{\"permissions\": {\"ask\": [\"x\", \"f\", \"x\"]}}",
        &remove(Q, "x"),
    );
    assert_eq!(after, "{\"permissions\": {\"ask\": [\"x\", \"f\"]}}");
    let outcome = fixture.apply(&add(Q, "x")).unwrap();
    assert_eq!(outcome.rules[0].result, RuleResult::AlreadyPresent);
    assert!(!outcome.written);
}

#[test]
fn foreign_elements_should_keep_their_text_and_order() {
    let fixture = Fixture::new();
    let before = "{\"permissions\": {\"allow\": [\n    \"\\u0042ash(ls)\" ,  42,\n    \
                  {\"k\": [1,2]},\n    \"mine\",\n    null\n  ]}}";
    let after = fixture.splice(
        before,
        &edits(|edits| {
            edits.remove(A, "mine").add(A, "new");
        }),
    );
    assert_eq!(
        after,
        "{\"permissions\": {\"allow\": [\n    \"\\u0042ash(ls)\" ,  42,\n    \
         {\"k\": [1,2]},\n    null,\n      \"new\"\n  ]}}"
    );
}

#[test]
fn elements_should_compare_by_their_decoded_value() {
    let fixture = Fixture::new();
    let before = "{\"permissions\": {\"deny\": [\"mcp__s\\u005f_t\", \"other\"]}}";
    fixture.write(before);
    let outcome = fixture.apply(&add(D, "mcp__s__t")).unwrap();
    assert_eq!(outcome.rules[0].result, RuleResult::AlreadyPresent);
    assert_eq!(fixture.text(), before);
    assert_eq!(
        fixture.splice(before, &remove(D, "mcp__s__t")),
        "{\"permissions\": {\"deny\": [\"other\"]}}"
    );
}

#[test]
fn an_escaped_permissions_key_should_be_the_permissions_key() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.splice("{\"\\u0070ermissions\": {\"allow\": []}}", &add(A, "a")),
        "{\"\\u0070ermissions\": {\"allow\": [\n      \"a\"\n    ]}}"
    );
}

#[test]
fn duplicate_keys_on_the_permissions_path_should_be_refused() {
    let fixture = Fixture::new();
    for text in [
        "{\"permissions\": {}, \"permissions\": {}}",
        "{\"permissions\": {}, \"\\u0070ermissions\": {}}",
        "{\"permissions\": {\"allow\": [], \"allow\": []}}",
        "{\"permissions\": {\"deny\": [\"a\"], \"\\u0064eny\": []}}",
        "{\"permissions\": {\"ask\": [], \"a\\u0073k\": 1}}",
    ] {
        fixture.write(text);
        assert_eq!(
            refusal(fixture.apply(&add(D, "x"))),
            "duplicate_key",
            "{text}"
        );
        assert_eq!(fixture.text(), text);
        assert_eq!(refusal(read_presence(&fixture.location())), "duplicate_key");
    }
    // Duplicates elsewhere are foreign and kept.
    let foreign = "{\"model\": 1, \"model\": 2, \"permissions\": {\"x\": 1, \"x\": 2}}";
    assert_eq!(
        fixture.splice(foreign, &add(A, "a")),
        "{\"model\": 1, \"model\": 2, \"permissions\": {\"x\": 1, \"x\": 2,\n    \"allow\": [\n      \
         \"a\"\n    ]}}"
    );
}

#[test]
fn every_refused_shape_should_leave_the_file_unchanged() {
    let fixture = Fixture::new();
    let cases: &[(&[u8], &str)] = &[
        (b"", "invalid_json"),
        (b"{", "invalid_json"),
        (b"{// comment\n}", "invalid_json"),
        (b"{/* c */}", "invalid_json"),
        (b"{\"a\": 1,}", "invalid_json"),
        (b"{\"permissions\": {\"allow\": [\"a\",]}}", "invalid_json"),
        (b"{} {}", "invalid_json"),
        (b"\xEF\xBB\xBF{}", "invalid_json"),
        (b"{\"a\": \"\xff\"}", "invalid_json"),
        (b"[]", "not_an_object"),
        (b"\"settings\"", "not_an_object"),
        (b"null", "not_an_object"),
        (b"{\"permissions\": null}", "permissions_not_an_object"),
        (b"{\"permissions\": []}", "permissions_not_an_object"),
        (b"{\"permissions\": \"x\"}", "permissions_not_an_object"),
        (b"{\"permissions\": 1}", "permissions_not_an_object"),
        (
            b"{\"permissions\": {\"allow\": \"x\"}}",
            "rule_list_not_an_array",
        ),
        (
            b"{\"permissions\": {\"ask\": {}}}",
            "rule_list_not_an_array",
        ),
        (
            b"{\"permissions\": {\"deny\": null}}",
            "rule_list_not_an_array",
        ),
    ];
    for (bytes, code) in cases {
        fs::write(fixture.settings(), bytes).unwrap();
        let edits = edits(|edits| {
            edits.add(A, "a").remove(D, "d");
        });
        assert_eq!(
            refusal(fixture.apply(&edits)),
            *code,
            "{}",
            String::from_utf8_lossy(bytes)
        );
        assert_eq!(fs::read(fixture.settings()).unwrap(), *bytes);
        assert_eq!(refusal(read_presence(&fixture.location())), *code);
    }
    assert_eq!(
        fs::read_dir(fixture.root().join("claude")).unwrap().count(),
        1,
        "no backup or temp file"
    );
}

#[test]
fn a_refusal_should_name_no_foreign_data() {
    let fixture = Fixture::new();
    fixture.write("{\"env\": {\"TOKEN\": \"CANARY\"}, \"permissions\": [\"CANARY\"]}");
    let error = fixture.apply(&add(A, "a")).unwrap_err();
    let text = format!("{error} {error:?}");
    assert!(!text.contains("CANARY"), "{text}");
    assert_eq!(
        Refusal::RuleListNotAnArray(Q).to_string(),
        "`permissions.ask` in the Claude Code user settings is not a JSON array"
    );
    let duplicate = Refusal::DuplicateKey.to_string();
    for key in [
        "`permissions`",
        "`permissions.allow`",
        "`permissions.ask`",
        "`permissions.deny`",
    ] {
        assert!(duplicate.contains(key), "{duplicate}");
    }
}

#[test]
fn a_file_over_the_cap_should_be_refused() {
    let fixture = Fixture::new();
    let filler = "x".repeat(usize::try_from(MAX_REPOSITORY_FILE_BYTES).unwrap());
    let text = format!("{{\"a\": \"{filler}\"}}");
    fixture.write(&text);
    assert_eq!(refusal(fixture.apply(&add(A, "a"))), "too_large");
    assert_eq!(fixture.text(), text);
    assert_eq!(refusal(read_presence(&fixture.location())), "too_large");
}

#[test]
fn a_directory_in_place_of_the_file_should_be_refused() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.settings()).unwrap();
    assert_eq!(refusal(fixture.apply(&add(A, "a"))), "not_a_regular_file");
}

#[test]
fn an_unknown_location_should_be_refused() {
    let mut empty = Fixture::new().env;
    empty.claude_config_dir = Some(OsString::new());
    assert_eq!(
        SettingsLocation::resolve(&empty),
        Err(Refusal::UnknownLocation)
    );
    assert_eq!(Refusal::UnknownLocation.code(), "unknown_location");
    let no_home = Environment::default();
    assert_eq!(
        SettingsLocation::resolve(&no_home),
        Err(Refusal::UnknownLocation)
    );
}

#[test]
fn a_missing_file_should_be_created_with_only_the_owned_arrays() {
    let fixture = Fixture::new();
    let edits = edits(|edits| {
        edits.add(D, "mcp__s__d").remove(A, "mcp__s__gone");
    });
    let outcome = fixture.apply(&edits).unwrap();
    assert!(outcome.written && outcome.created);
    assert_eq!(outcome.inserted_arrays, BTreeSet::from([D]));
    assert_eq!(
        fixture.text(),
        "{\n  \"permissions\": {\n    \"deny\": [\n      \"mcp__s__d\"\n    ]\n  }\n}\n"
    );
    assert_eq!(mode(&fixture.settings()), 0o600);
}

#[test]
fn the_default_location_and_a_missing_config_root_should_be_created_once() {
    let fixture = Fixture::new();
    let mut env = fixture.env.clone();
    env.claude_config_dir = None;
    let location = SettingsLocation::resolve(&env).unwrap();
    let file = fixture.root().join("home/.claude/settings.json");
    assert_eq!(location.file(), file);
    apply(&location, &add(A, "a"), &Hooks::default()).unwrap();
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    assert_eq!(mode(&file), 0o600);
    // Only one missing level is created.
    env.claude_config_dir = Some(OsString::from(fixture.root().join("a/b/claude")));
    let deep = SettingsLocation::resolve(&env).unwrap();
    assert_eq!(
        refusal(apply(&deep, &add(A, "a"), &Hooks::default())),
        "config_root_parent_missing"
    );
    assert!(!fixture.root().join("a").exists());
}

#[test]
fn a_noop_edit_set_should_write_nothing() {
    let fixture = Fixture::new();
    let outcome = fixture.apply(&remove(D, "d")).unwrap();
    assert!(!outcome.written);
    assert!(!fixture.settings().exists(), "nothing is created");
    assert!(!fixture.apply(&EditSet::new()).unwrap().written);
    fixture.write("{\"permissions\": {\"ask\": [\"q\"]}}");
    let before = fs::metadata(fixture.settings())
        .unwrap()
        .modified()
        .unwrap();
    let outcome = fixture
        .apply(&edits(|edits| {
            edits.add(Q, "q").remove(A, "a");
        }))
        .unwrap();
    assert!(!outcome.written);
    assert_eq!(
        fs::metadata(fixture.settings())
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    // Every lock call would fail: a no-op takes no lock, so it neither
    // waits nor fails, and a real edit still locks.
    let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::IO);
    let outcome = fixture.apply(&add(Q, "q")).unwrap();
    assert!(!outcome.written);
    assert!(outcome.warnings.is_empty());
    assert!(fixture.apply(&add(Q, "r")).is_err());
}

#[test]
fn the_file_mode_should_be_kept() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    fixture.write("{}");
    fs::set_permissions(fixture.settings(), fs::Permissions::from_mode(0o644)).unwrap();
    fixture.apply(&add(A, "a")).unwrap();
    assert_eq!(mode(&fixture.settings()), 0o644);
}

#[test]
fn crlf_line_endings_should_be_kept() {
    let fixture = Fixture::new();
    assert_eq!(
        fixture.splice("{\r\n    \"a\": 1\r\n}\r\n", &add(A, "x")),
        "{\r\n    \"a\": 1,\r\n    \"permissions\": {\r\n        \"allow\": [\r\n            \
         \"x\"\r\n        ]\r\n    }\r\n}\r\n"
    );
}

#[test]
fn bytes_outside_the_changed_regions_should_be_identical() {
    let fixture = Fixture::new();
    let head = "\n{\n  \"env\" :{ \"T\":\"CANARY\" } ,\n  \"permissions\":{\n    \"defaultMode\": \
                \"acceptEdits\" ,\n    \"allow\":[\"Read\"],\n    \"deny\" : [\n      ";
    let tail = "\n    ],\n    \"additionalDirectories\": [\"/x\"]\n  },\n  \"hooks\": {}\n}\n\n";
    let before = format!("{head}\"Bash(rm)\",\n      \"mcp__s__old\"{tail}");
    let after = fixture.splice(
        &before,
        &edits(|edits| {
            edits.remove(D, "mcp__s__old").add(D, "mcp__s__new");
        }),
    );
    assert_eq!(
        after,
        format!("{head}\"Bash(rm)\",\n      \"mcp__s__new\"{tail}")
    );
}

#[test]
fn an_emptied_inserted_array_should_be_removed_and_a_pre_existing_one_stays() {
    let fixture = Fixture::new();
    let before = "{\n  \"permissions\": {\n    \"defaultMode\": \"x\",\n    \"allow\": [\n      \
                  \"a\"\n    ],\n    \"deny\": [\n      \"d\"\n    ]\n  }\n}\n";
    fixture.write(before);
    let outcome = fixture
        .apply(&edits(|edits| {
            edits
                .remove(A, "a")
                .remove(D, "d")
                .inserted_earlier(A)
                .inserted_earlier(Q);
        }))
        .unwrap();
    assert_eq!(outcome.removed_arrays, BTreeSet::from([A]));
    assert_eq!(
        fixture.text(),
        "{\n  \"permissions\": {\n    \"defaultMode\": \"x\",\n    \"deny\": []\n  }\n}\n"
    );
    // The permissions object and the file stay when the last array goes.
    let only = "{\"model\": 1, \"permissions\": {\"ask\": [\"q\"]}}";
    let after = fixture.splice(
        only,
        &edits(|edits| {
            edits.remove(Q, "q").inserted_earlier(Q);
        }),
    );
    assert_eq!(after, "{\"model\": 1, \"permissions\": {}}");
    // An inserted array with a foreign element is kept.
    let shared = "{\"permissions\": {\"ask\": [\"mine\", \"theirs\"]}}";
    assert_eq!(
        fixture.splice(
            shared,
            &edits(|edits| {
                edits.remove(Q, "mine").inserted_earlier(Q);
            })
        ),
        "{\"permissions\": {\"ask\": [\"theirs\"]}}"
    );
}

/// Every combination of short arrays, both layouts and one edit per rule
/// matches the list model: a removal takes the last equal element, an
/// addition appends a rule that is not there.
#[test]
fn splices_should_match_the_list_model() {
    let fixture = Fixture::new();
    let pool = ["a", "x", "y"];
    let mut arrays: Vec<Vec<&str>> = vec![Vec::new()];
    for _ in 0..3 {
        let longer: Vec<Vec<&str>> = arrays
            .iter()
            .filter(|array| array.len() < 3)
            .flat_map(|array| {
                pool.iter().map(move |element| {
                    let mut next = array.clone();
                    next.push(*element);
                    next
                })
            })
            .collect();
        arrays.extend(longer);
        arrays.sort();
        arrays.dedup();
    }
    let ops: [Option<bool>; 3] = [None, Some(true), Some(false)];
    for array in &arrays {
        for multi_line in [false, true] {
            for x in ops {
                for y in ops {
                    let quoted: Vec<String> = array
                        .iter()
                        .map(|element| format!("\"{element}\""))
                        .collect();
                    let body = if multi_line {
                        format!("[\n      {}\n    ]", quoted.join(",\n      "))
                    } else {
                        format!("[{}]", quoted.join(", "))
                    };
                    let before = format!("{{\"permissions\": {{\"deny\": {body}}}}}");
                    let mut set = EditSet::new();
                    let mut model: Vec<&str> = array.clone();
                    for (rule, op) in [("x", x), ("y", y)] {
                        match op {
                            Some(true) => {
                                set.add(D, rule);
                            }
                            Some(false) => {
                                set.remove(D, rule);
                                if let Some(index) = model.iter().rposition(|e| *e == rule) {
                                    model.remove(index);
                                }
                            }
                            None => {}
                        }
                    }
                    for (rule, op) in [("x", x), ("y", y)] {
                        if op == Some(true) && !array.contains(&rule) {
                            model.push(rule);
                        }
                    }
                    let after = fixture.splice(&before, &set);
                    let value: serde_json::Value = serde_json::from_str(&after).unwrap();
                    assert_eq!(
                        value["permissions"]["deny"],
                        serde_json::json!(model),
                        "{before} -> {after}"
                    );
                }
            }
        }
    }
}

mod symlinks {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_symlinked_file_should_be_followed_one_hop_and_the_link_is_kept() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.root().join("dotfiles")).unwrap();
        let target = fixture.root().join("dotfiles/settings.json");
        fs::write(&target, "{}").unwrap();
        // A relative link resolves against the link's directory.
        symlink("../dotfiles/settings.json", fixture.settings()).unwrap();
        let outcome = fixture.apply(&add(D, "d")).unwrap();
        assert_eq!(
            fs::canonicalize(&outcome.target).unwrap(),
            fs::canonicalize(&target).unwrap()
        );
        assert!(
            fs::symlink_metadata(fixture.settings())
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(fs::read_to_string(&target).unwrap().contains("\"d\""));
        let presence = read_presence(&fixture.location()).unwrap();
        assert!(presence.contains(D, "d"));
        assert!(!presence.contains(A, "d"));
        // An absolute link, too.
        fs::remove_file(fixture.settings()).unwrap();
        symlink(&target, fixture.settings()).unwrap();
        fixture.apply(&remove(D, "d")).unwrap();
        assert!(!fs::read_to_string(&target).unwrap().contains("\"d\""));
    }

    #[test]
    fn a_directory_symlink_among_the_parents_should_be_transparent() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.root().join("real")).unwrap();
        symlink(fixture.root().join("real"), fixture.root().join("linked")).unwrap();
        let mut env = fixture.env.clone();
        env.claude_config_dir = Some(OsString::from(fixture.root().join("linked")));
        let location = SettingsLocation::resolve(&env).unwrap();
        apply(&location, &add(A, "a"), &Hooks::default()).unwrap();
        let real = fixture.root().join("real/settings.json");
        assert!(fs::symlink_metadata(&real).unwrap().is_file());
        assert!(read_presence(&location).unwrap().contains(A, "a"));
    }

    #[test]
    fn unsafe_symlinks_should_be_refused_without_a_write() {
        let fixture = Fixture::new();
        let root = fixture.root();
        fs::create_dir_all(root.join("proj/.claude")).unwrap();
        fs::create_dir_all(root.join("dotfiles")).unwrap();
        let local = root.join("proj/.claude/settings.local.json");
        let project = root.join("proj/.claude/settings.json");
        let other = root.join("dotfiles/other.json");
        for file in [&local, &project, &other] {
            fs::write(file, "{}").unwrap();
        }
        symlink(&other, root.join("dotfiles/settings.json")).unwrap();
        let cases = [
            (root.join("dotfiles/missing.json"), "dangling_symlink"),
            (root.join("dotfiles/settings.json"), "symlink_chain"),
            (local.clone(), "local_settings_target"),
            (project.clone(), "foreign_claude_directory"),
        ];
        for (destination, code) in cases {
            let _ = fs::remove_file(fixture.settings());
            symlink(&destination, fixture.settings()).unwrap();
            assert_eq!(refusal(fixture.apply(&add(A, "a"))), code);
            assert_eq!(refusal(read_presence(&fixture.location())), code);
        }
        assert!(
            !root.join("dotfiles/missing.json").exists(),
            "never created"
        );
        for file in [&local, &project, &other] {
            assert_eq!(fs::read_to_string(file).unwrap(), "{}");
        }
        // A `.claude` directory reached through a directory symlink is
        // refused as well.
        symlink(root.join("proj/.claude"), root.join("dotfiles/linked")).unwrap();
        let _ = fs::remove_file(fixture.settings());
        symlink(
            root.join("dotfiles/linked/settings.json"),
            fixture.settings(),
        )
        .unwrap();
        assert_eq!(
            refusal(fixture.apply(&add(A, "a"))),
            "foreign_claude_directory"
        );
        assert_eq!(fs::read_to_string(&project).unwrap(), "{}");
    }

    #[test]
    fn a_retargeted_symlink_should_be_stale() {
        let fixture = Fixture::new();
        fs::create_dir(fixture.root().join("dotfiles")).unwrap();
        let first = fixture.root().join("dotfiles/a.json");
        let second = fixture.root().join("dotfiles/b.json");
        fs::write(&first, "{}").unwrap();
        fs::write(&second, "{}").unwrap();
        symlink(&first, fixture.settings()).unwrap();
        let link = fixture.settings();
        let retarget = || -> Result<()> {
            fs::remove_file(&link).unwrap();
            symlink(&second, &link).unwrap();
            Ok(())
        };
        let hooks = Hooks {
            before_persist: Some(&retarget),
            ..Hooks::default()
        };
        assert_eq!(
            refusal(apply(&fixture.location(), &add(A, "a"), &hooks)),
            "stale"
        );
        assert_eq!(fs::read_to_string(&first).unwrap(), "{}");
        assert_eq!(fs::read_to_string(&second).unwrap(), "{}");
    }
}

#[test]
fn a_concurrent_change_should_be_refused_as_stale() {
    let fixture = Fixture::new();
    fixture.write("{\"a\": 1}");
    let path = fixture.settings();
    let change = || -> Result<()> {
        fs::write(&path, "{\"a\": 2}").unwrap();
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&change),
        ..Hooks::default()
    };
    assert_eq!(
        refusal(apply(&fixture.location(), &add(A, "a"), &hooks)),
        "stale"
    );
    assert_eq!(fixture.text(), "{\"a\": 2}");
    assert_eq!(
        fs::read_dir(fixture.root().join("claude")).unwrap().count(),
        1
    );
    // A file that appears while dalo mcp creates one is stale, too.
    fs::remove_file(&path).unwrap();
    assert_eq!(
        refusal(apply(&fixture.location(), &add(A, "a"), &hooks)),
        "stale"
    );
    assert_eq!(fixture.text(), "{\"a\": 2}");
    // A seam error that is not a change passes through.
    let fail = || -> Result<()> { Err(Error::HomeUnset) };
    let hooks = Hooks {
        before_persist: Some(&fail),
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&fixture.location(), &add(A, "a"), &hooks),
        Err(PermissionsError::Failed(Error::HomeUnset))
    ));
    assert_eq!(fixture.text(), "{\"a\": 2}");
}

/// The error code of a failed (not refused) operation.
fn failure(result: std::result::Result<impl Sized, PermissionsError>) -> &'static str {
    match result {
        Err(PermissionsError::Failed(error)) => error.reason(),
        Err(other) => panic!("not an I/O failure: {other:?}"),
        Ok(_) => panic!("not failed"),
    }
}

/// Whether the process can still create a file in `dir`, as a privileged
/// user or a filesystem without permission bits can despite a read-only
/// mode. Tests that rely on a failing write skip themselves then.
fn writable_despite_mode(dir: &Path) -> bool {
    let probe = dir.join(".probe");
    let writable = fs::write(&probe, "").is_ok();
    let _ = fs::remove_file(&probe);
    writable
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_config_root_that_should_be_a_file_fails_and_stay_untouched() {
    let fixture = Fixture::new();
    let root = fixture.root().join("claude-is-a-file");
    fs::write(&root, "CANARY").unwrap();
    let mut env = fixture.env;
    env.claude_config_dir = Some(OsString::from(&root));
    let location = SettingsLocation::resolve(&env).unwrap();
    assert_eq!(
        failure(apply(&location, &add(A, "a"), &Hooks::default())),
        "io_error"
    );
    assert_eq!(failure(read_presence(&location)), "io_error");
    assert_eq!(fs::read_to_string(&root).unwrap(), "CANARY");
}

#[test]
fn a_symlink_below_a_regular_file_should_fail_without_a_write() {
    let fixture = Fixture::new();
    let plain = fixture.root().join("plain");
    fs::write(&plain, "CANARY").unwrap();
    std::os::unix::fs::symlink(plain.join("settings.json"), fixture.settings()).unwrap();
    assert_eq!(failure(fixture.apply(&add(A, "a"))), "io_error");
    assert_eq!(failure(read_presence(&fixture.location())), "io_error");
    assert_eq!(fs::read_to_string(&plain).unwrap(), "CANARY");
}

#[test]
fn a_file_replaced_by_a_dangling_link_during_the_should_write_is_stale() {
    let fixture = Fixture::new();
    fixture.write("{}");
    let path = fixture.settings();
    let missing = fixture.root().join("missing.json");
    let replace = || -> Result<()> {
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&missing, &path).unwrap();
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&replace),
        ..Hooks::default()
    };
    assert_eq!(
        refusal(apply(&fixture.location(), &add(A, "a"), &hooks)),
        "stale"
    );
    assert!(!missing.exists(), "the dangling target is never created");
}

#[test]
fn an_unreadable_settings_file_should_not_be_read_or_verified() {
    let fixture = Fixture::new();
    let original = "{\"permissions\": {\"deny\": [\"d\"]}}";
    fixture.write(original);
    set_mode(&fixture.settings(), 0o000);
    if fs::File::open(fixture.settings()).is_ok() {
        set_mode(&fixture.settings(), 0o600);
        return;
    }
    assert_eq!(failure(fixture.apply(&add(D, "e"))), "io_error");
    assert_eq!(failure(read_presence(&fixture.location())), "io_error");
    set_mode(&fixture.settings(), 0o600);
    assert_eq!(fixture.text(), original);
}

#[test]
fn a_failed_should_write_keeps_the_file_and_leaves_no_temp_file() {
    let fixture = Fixture::new();
    let original = "{\"permissions\": {\"deny\": [\"d\"]}}";
    fixture.write(original);
    let dir = fixture.root().join("claude");
    set_mode(&dir, 0o500);
    if writable_despite_mode(&dir) {
        set_mode(&dir, 0o700);
        return;
    }
    let result = fixture.apply(&add(D, "e"));
    set_mode(&dir, 0o700);
    assert!(
        matches!(result, Err(PermissionsError::Failed(_))),
        "{result:?}"
    );
    assert_eq!(fixture.text(), original);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp file");
    // A new file in a read-only root is not created either.
    fs::remove_file(fixture.settings()).unwrap();
    set_mode(&dir, 0o500);
    let result = fixture.apply(&add(D, "e"));
    set_mode(&dir, 0o700);
    assert!(
        matches!(result, Err(PermissionsError::Failed(_))),
        "{result:?}"
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn a_restore_that_should_fail_is_reported_as_not_restored() {
    let fixture = Fixture::new();
    fixture.write("{}");
    let dir = fixture.root().join("claude");
    set_mode(&dir, 0o500);
    let writable = writable_despite_mode(&dir);
    set_mode(&dir, 0o700);
    if writable {
        return;
    }
    let lock_down = || -> Result<()> {
        set_mode(&dir, 0o500);
        Ok(())
    };
    let hooks = Hooks {
        after_persist: Some(&lock_down),
        force_verify_failure: true,
        ..Hooks::default()
    };
    let result = apply(&fixture.location(), &add(D, "d"), &hooks);
    set_mode(&dir, 0o700);
    assert!(
        matches!(
            result,
            Err(PermissionsError::NotVerified { restored: false })
        ),
        "{result:?}"
    );
    // The original is not claimed back: the written text is what is left.
    assert!(fixture.text().contains("\"d\""));
}

#[test]
fn a_failed_read_back_should_restore_the_original() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let original = "{\"permissions\": {\"deny\": [\"x\"]}}";
    fixture.write(original);
    fs::set_permissions(fixture.settings(), fs::Permissions::from_mode(0o640)).unwrap();
    let forced = Hooks {
        force_verify_failure: true,
        ..Hooks::default()
    };
    // Nothing else changed the file, so the original is restored.
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &forced),
        Err(PermissionsError::NotVerified { restored: true })
    ));
    assert_eq!(fixture.text(), original);
    assert_eq!(mode(&fixture.settings()), 0o640);
    // A file this write created is removed again.
    let path = fixture.settings();
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &forced),
        Err(PermissionsError::NotVerified { restored: true })
    ));
    assert!(!path.exists());
    assert!(
        fixture.root().join("claude").is_dir(),
        "an existing root stays"
    );
}

#[test]
fn a_concurrent_change_after_the_persist_should_survive_the_restore() {
    let fixture = Fixture::new();
    let original = "{\"permissions\": {\"deny\": [\"x\"]}}";
    let foreign = "{\"permissions\": {\"deny\": [\"x\"]}, \"z\": 1}";
    fixture.write(original);
    let path = fixture.settings();
    // A rewrite after the persist that drops the owned rule: the read-back
    // fails, but the restore must not overwrite it.
    let rewrite = || -> Result<()> {
        fs::write(&path, foreign).unwrap();
        Ok(())
    };
    let hooks = Hooks {
        after_persist: Some(&rewrite),
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &hooks),
        Err(PermissionsError::NotVerified { restored: false })
    ));
    assert_eq!(fixture.text(), foreign);
    // The same with a forced verify failure and a file that keeps the
    // owned rule: what is there is not what dalo mcp wrote.
    let kept = "{\"permissions\": {\"deny\": [\"x\", \"d\"]}, \"y\": 2}";
    fixture.write(original);
    let rewrite = || -> Result<()> {
        fs::write(&path, kept).unwrap();
        Ok(())
    };
    let hooks = Hooks {
        after_persist: Some(&rewrite),
        force_verify_failure: true,
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &hooks),
        Err(PermissionsError::NotVerified { restored: false })
    ));
    assert_eq!(fixture.text(), kept);
    // A retargeted symlink is not restored through either.
    fs::create_dir(fixture.root().join("dotfiles")).unwrap();
    let first = fixture.root().join("dotfiles/a.json");
    let second = fixture.root().join("dotfiles/b.json");
    fs::write(&first, original).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&first, &path).unwrap();
    let retarget = || -> Result<()> {
        fs::write(&second, fs::read(&first).unwrap()).unwrap();
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&second, &path).unwrap();
        Ok(())
    };
    let hooks = Hooks {
        after_persist: Some(&retarget),
        force_verify_failure: true,
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &hooks),
        Err(PermissionsError::NotVerified { restored: false })
    ));
    assert!(fs::read_to_string(&first).unwrap().contains("\"d\""));
    assert!(fs::read_to_string(&second).unwrap().contains("\"d\""));
    // A file this write created and someone else changed is not removed.
    fs::remove_file(&path).unwrap();
    let rewrite = || -> Result<()> {
        fs::write(&path, foreign).unwrap();
        Ok(())
    };
    let hooks = Hooks {
        after_persist: Some(&rewrite),
        force_verify_failure: true,
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&fixture.location(), &add(D, "d"), &hooks),
        Err(PermissionsError::NotVerified { restored: false })
    ));
    assert_eq!(fixture.text(), foreign);
}

#[test]
fn a_file_created_after_the_recheck_should_be_never_replaced() {
    let fixture = Fixture::new();
    let location = fixture.location();
    let target = resolve_target(&location).unwrap();
    assert!(target.existing.is_none());
    let path = fixture.settings();
    // The seam runs after every check, right before the persist.
    let appear = |_: &Path| -> Result<()> {
        fs::write(&path, "{\"a\": 1}").unwrap();
        Ok(())
    };
    let change = Change::Create {
        bytes: b"{}\n",
        root: false,
    };
    assert_eq!(
        refusal(commit(
            &location,
            &target,
            change,
            &mut lock(&target),
            appear
        )),
        "stale"
    );
    assert_eq!(fixture.text(), "{\"a\": 1}");
    assert_eq!(
        fs::read_dir(fixture.root().join("claude")).unwrap().count(),
        1,
        "no temp file"
    );
}

#[test]
fn a_config_root_that_appears_before_its_creation_should_be_stale() {
    let fixture = Fixture::new();
    let mut env = fixture.env.clone();
    let root = fixture.root().join("fresh");
    env.claude_config_dir = Some(OsString::from(&root));
    let location = SettingsLocation::resolve(&env).unwrap();
    let target = resolve_target(&location).unwrap();
    assert!(root_missing(&location));
    // The root appears between the plan and the creation.
    fs::create_dir(&root).unwrap();
    fs::write(root.join("other.json"), "CANARY").unwrap();
    let change = Change::Create {
        bytes: b"{}\n",
        root: true,
    };
    assert_eq!(
        refusal(commit(
            &location,
            &target,
            change,
            &mut lock(&target),
            |_| Ok(())
        )),
        "stale"
    );
    assert!(!root.join("settings.json").exists());
    assert_eq!(
        fs::read_to_string(root.join("other.json")).unwrap(),
        "CANARY"
    );
}

#[test]
fn a_config_root_this_should_write_created_is_removed_again_while_empty() {
    let fixture = Fixture::new();
    let mut env = fixture.env.clone();
    let root = fixture.root().join("fresh");
    env.claude_config_dir = Some(OsString::from(&root));
    let location = SettingsLocation::resolve(&env).unwrap();
    let file = root.join("settings.json");
    // A failing write.
    let fail = || -> Result<()> { Err(Error::HomeUnset) };
    let hooks = Hooks {
        before_persist: Some(&fail),
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&location, &add(A, "a"), &hooks),
        Err(PermissionsError::Failed(Error::HomeUnset))
    ));
    assert!(!root.exists(), "removed after a failure");
    // A restore that removes the created file.
    let forced = Hooks {
        force_verify_failure: true,
        ..Hooks::default()
    };
    assert!(matches!(
        apply(&location, &add(A, "a"), &forced),
        Err(PermissionsError::NotVerified { restored: true })
    ));
    assert!(!root.exists(), "removed after the restore");
    // A stale refusal: a file appeared, so the root is not empty and stays.
    let appear = || -> Result<()> {
        fs::write(&file, "{\"a\": 1}").unwrap();
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&appear),
        ..Hooks::default()
    };
    assert_eq!(refusal(apply(&location, &add(A, "a"), &hooks)), "stale");
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"a\": 1}");
    assert!(root.is_dir(), "a non-empty root stays");
    // A successful write keeps the root.
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&root).unwrap();
    apply(&location, &add(A, "a"), &Hooks::default()).unwrap();
    assert!(file.is_file());
}

#[test]
fn the_presence_query_should_read_without_writing() {
    let fixture = Fixture::new();
    let presence = read_presence(&fixture.location()).unwrap();
    assert!(!presence.contains(D, "d"), "a missing file has no rules");
    assert!(!fixture.settings().exists());
    let text = "{\"permissions\": {\"deny\": [\"mcp__s\\u005f_d\", 1], \"ask\": [\"q\"]}}";
    fixture.write(text);
    let presence = read_presence(&fixture.location()).unwrap();
    assert!(presence.contains(D, "mcp__s__d"));
    assert!(presence.contains(Q, "q"));
    assert!(!presence.contains(A, "q"));
    assert!(!presence.contains(D, "1"));
    assert_eq!(fixture.text(), text);
    // Occurrences are counted by decoded value.
    fixture.write("{\"permissions\": {\"deny\": [\"d\", \"\\u0064\", \"e\", \"d\"]}}");
    let presence = read_presence(&fixture.location()).unwrap();
    assert_eq!(presence.count(D, "d"), 3);
    assert_eq!(presence.count(D, "e"), 1);
    assert_eq!(presence.count(D, "f"), 0);
    assert_eq!(presence.count(A, "d"), 0);
    fixture.write("{\"permissions\": {\"deny\": [\"d\"],}}");
    assert_eq!(refusal(read_presence(&fixture.location())), "invalid_json");
}

#[test]
fn a_hook_should_write_during_a_permission_write_waits_and_loses_nothing() {
    use crate::hook::{HookProvider, NativeHookProjection};
    use crate::hook_sidecar::{apply_sidecar, plan_sidecar};
    let fixture = Fixture::new();
    fixture.write("{\"model\":\"keep\"}\n");
    let paths = crate::store::StorePaths::new(fixture.root().join("different-store"));
    crate::store::init_store(paths.root.clone(), false).unwrap();
    let projection = NativeHookProjection {
        provider: HookProvider::Claude,
        provider_version: HookProvider::Claude.baseline().to_owned(),
        fingerprint: "ab".repeat(32),
        portable_hooks: 1,
        hooks: BTreeMap::from([(
            "PreToolUse".to_owned(),
            vec![serde_json::json!({"hooks":[{"type":"command","command":"example"}]})],
        )]),
        dispatcher_manifest: serde_json::json!({"schema_version":1,"hooks":[]}),
    };
    let plan = plan_sidecar(
        &paths,
        HookProvider::Claude,
        &fixture.settings(),
        &projection,
    )
    .unwrap();
    let settings = fixture.settings();
    let interleave = || {
        // The permission writer holds the destination lock between its
        // comparison and its persist: the hook writer waits through the
        // retries, then writes without the lock and warns.
        assert!(crate::destination_lock::parent_is_locked(&settings));
        let applied = apply_sidecar(&paths, &projection, plan.clone(), false).unwrap();
        let warning = applied.lock_warning().unwrap();
        assert!(warning.contains("still busy"), "{warning}");
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&interleave),
        ..Hooks::default()
    };
    // The permission writer's recheck sees the hook write and refuses.
    assert_eq!(
        refusal(apply(&fixture.location(), &add(A, "mcp__demo__*"), &hooks)),
        "stale"
    );
    // A fresh permission write keeps the hook entries and the model setting.
    fixture.apply(&add(A, "mcp__demo__*")).unwrap();
    let actual: serde_json::Value = serde_json::from_str(&fixture.text()).unwrap();
    assert_eq!(actual["model"], "keep");
    assert_eq!(actual["permissions"]["allow"][0], "mcp__demo__*");
    assert!(actual["hooks"]["PreToolUse"].is_array());
}

/// The destination-lock warnings of a write outcome.
fn lock_warnings(outcome: &WriteOutcome) -> Vec<String> {
    outcome
        .warnings
        .iter()
        .filter(|warning| matches!(warning, StoreWarning::DestinationUnlocked(_)))
        .map(ToString::to_string)
        .collect()
}

#[test]
fn an_unsupported_lock_writes_with_one_warning_and_still_should_refuse_a_change() {
    let fixture = Fixture::new();
    fixture.write("{}");
    let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::OPNOTSUPP);
    let outcome = fixture.apply(&add(A, "a")).unwrap();
    assert!(outcome.written);
    let warnings = lock_warnings(&outcome);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let path = fixture.settings().display().to_string();
    assert!(warnings[0].contains(&path), "{warnings:?}");
    assert!(warnings[0].contains("does not support"), "{warnings:?}");
    // A no-op writes nothing and warns about nothing.
    assert!(lock_warnings(&fixture.apply(&add(A, "a")).unwrap()).is_empty());
    // A concurrent change is still refused by the recheck.
    let path = fixture.settings();
    let change = || -> Result<()> {
        fs::write(&path, "{\"a\": 2}").unwrap();
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&change),
        ..Hooks::default()
    };
    assert_eq!(
        refusal(apply(&fixture.location(), &add(A, "b"), &hooks)),
        "stale"
    );
    assert_eq!(fixture.text(), "{\"a\": 2}");
}

#[test]
fn a_lock_busy_after_the_should_retry_writes_with_one_warning() {
    let fixture = Fixture::new();
    fixture.write("{}");
    let _holder = crate::destination_lock::acquire(&fixture.settings()).unwrap();
    let outcome = fixture.apply(&add(A, "a")).unwrap();
    assert!(outcome.written);
    let warnings = lock_warnings(&outcome);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("still busy"), "{warnings:?}");
    assert!(fixture.text().contains("\"a\""));
}

#[test]
fn a_created_config_root_should_be_locked_before_its_file_is_written() {
    let fixture = Fixture::new();
    let mut env = fixture.env.clone();
    let root = fixture.root().join("fresh");
    env.claude_config_dir = Some(OsString::from(&root));
    let location = SettingsLocation::resolve(&env).unwrap();
    let file = root.join("settings.json");
    let locked = || -> Result<()> {
        assert!(root.is_dir());
        assert!(crate::destination_lock::parent_is_locked(&file));
        Ok(())
    };
    let hooks = Hooks {
        before_persist: Some(&locked),
        ..Hooks::default()
    };
    let outcome = apply(&location, &add(A, "a"), &hooks).unwrap();
    assert!(outcome.created);
    assert!(lock_warnings(&outcome).is_empty());
}

#[test]
fn a_parent_that_appears_after_the_lock_should_be_locked_before_a_replace() {
    let fixture = Fixture::new();
    let mut env = fixture.env.clone();
    let root = fixture.root().join("fresh");
    env.claude_config_dir = Some(OsString::from(&root));
    let location = SettingsLocation::resolve(&env).unwrap();
    let file = root.join("settings.json");
    // The lock is taken while the config root is missing: on the ancestor.
    let mut lock = lock(&resolve_target(&location).unwrap());
    // Another writer creates the root and the file before the read.
    fs::create_dir(&root).unwrap();
    fs::write(&file, "{}").unwrap();
    assert!(!crate::destination_lock::parent_is_locked(&file));
    let target = resolve_target(&location).unwrap();
    let change = Change::Replace {
        bytes: b"{\"a\": 1}",
        mode: None,
    };
    let locked = |_: &Path| -> Result<()> {
        assert!(crate::destination_lock::parent_is_locked(&file));
        Ok(())
    };
    commit(&location, &target, change, &mut lock, locked).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "{\"a\": 1}");
}

#[test]
fn a_directory_that_should_not_be_opened_fails_naming_the_destination() {
    let fixture = Fixture::new();
    let dir = fixture.root().join("claude");
    set_mode(&dir, 0o300);
    let readable = fs::File::open(&dir).is_ok();
    let result = fixture.apply(&add(A, "a"));
    set_mode(&dir, 0o700);
    if readable {
        return; // a privileged user opens the directory anyway
    }
    match result {
        Err(PermissionsError::Failed(Error::Io {
            operation, path, ..
        })) => {
            assert_eq!(operation, "lock native settings");
            assert_eq!(path, fixture.settings());
        }
        other => panic!("not a lock failure: {other:?}"),
    }
    assert!(!fixture.settings().exists());
}
