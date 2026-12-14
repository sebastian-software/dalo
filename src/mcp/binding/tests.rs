use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::mcp::adapter::GapSeverity;
use crate::mcp::definition::parse_definition;

const ONE: &str = "schema_version = 1\n\n[[binding]]\nserver = \"stellara\"\n\
                   targets = [\"default-claude\", \"default-codex\"]\n\
                   command = \"/opt/helpers/stellara\"\nargs = [\"--alias\", \"s k\"]\n\
                   origin = \"https://knowledge.example:443\"\ncreated = 10\nupdated = 20\n";

fn helper(command: &str) -> HeaderHelper {
    HeaderHelper {
        command: command.to_owned(),
        args: Vec::new(),
    }
}

fn field_of(text: &str) -> String {
    match Bindings::parse(text, Path::new("/s/bindings.toml")) {
        Err(Error::BindingsCorrupt { field, .. }) => field,
        other => panic!("expected bindings_corrupt, got {other:?}"),
    }
}

#[test]
fn bindings_should_parse_and_render_canonically() {
    let bindings = Bindings::parse(ONE, Path::new("/s/bindings.toml")).unwrap();
    let binding = bindings.get("stellara", "default-codex").unwrap();
    assert_eq!(binding.helper.args, ["--alias", "s k"]);
    assert_eq!(binding.created, 10);
    assert!(bindings.get("stellara", "named").is_none());
    assert_eq!(bindings.render(), ONE);
    assert_eq!(Bindings::default().render(), "schema_version = 1\n");
    let debug = format!("{bindings:?}");
    assert!(!debug.contains("/opt/helpers"), "{debug}");
    assert!(!debug.contains("--alias"), "{debug}");
}

#[test]
fn bindings_should_reject_every_deviation() {
    let with = |from: &str, to: &str| ONE.replacen(from, to, 1);
    assert_eq!(
        field_of(&with("updated = 20", "updated = 20\ntimeout = 5")),
        "binding[0]"
    );
    assert_eq!(field_of(&format!("{ONE}extra = 1\n")), "binding[0]");
    assert_eq!(field_of("schema_version = 1\nother = 1\n"), "");
    assert_eq!(
        field_of(&with(
            "targets = [\"default-claude\", \"default-codex\"]",
            "targets = []"
        )),
        "binding[0].targets"
    );
    assert_eq!(
        field_of(&with("\"default-codex\"]", "\"default-claude\"]")),
        "binding[0].targets"
    );
    assert_eq!(
        field_of(&with("/opt/helpers/stellara", "helpers/stellara")),
        "binding[0].command"
    );
    assert_eq!(field_of(&with(":443", "")), "binding[0].origin");
    assert_eq!(
        field_of(&with("created = 10", "created = -1")),
        "binding[0].created"
    );
    assert_eq!(field_of(&with("\"s k\"", "1")), "binding[0].args");
    assert_eq!(
        field_of(&with("server = \"stellara\"", "server = \"Bad\"")),
        "binding[0].server"
    );
    let duplicate = format!(
        "{ONE}\n[[binding]]\nserver = \"stellara\"\ntargets = [\"default-codex\"]\n\
         command = \"/opt/other\"\norigin = \"https://knowledge.example:443\"\n\
         created = 1\nupdated = 1\n"
    );
    assert_eq!(field_of(&duplicate), "binding[1].targets");
    match Bindings::parse("schema_version = 2\n", Path::new("/s/bindings.toml")) {
        Err(Error::SchemaUnsupported { found: 2, .. }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(field_of("not toml ="), "");
}

#[test]
fn origins_should_normalize_scheme_host_and_port() {
    for (url, origin) in [
        ("https://Example.COM/mcp", Some("https://example.com:443")),
        (
            "https://example.com:443/x?y",
            Some("https://example.com:443"),
        ),
        ("HTTP://example.com/", Some("http://example.com:80")),
        ("http://example.com:8080", Some("http://example.com:8080")),
        (
            "https://user@example.com:8443/",
            Some("https://example.com:8443"),
        ),
        ("https://[::1]:9000/mcp", Some("https://[::1]:9000")),
        ("https://[FE80::1]/mcp", Some("https://[fe80::1]:443")),
        ("https://example.com:/mcp", Some("https://example.com:443")),
        ("ftp://example.com", None),
        ("example.com", None),
        ("https:///path", None),
    ] {
        assert_eq!(origin_of(url).as_deref(), origin, "{url}");
    }
}

#[test]
fn bind_should_merge_split_and_replace_per_target() {
    let mut bindings = Bindings::default();
    let a = helper("/opt/a");
    let b = helper("/opt/b");
    let origin = "https://x.test:443";
    assert!(
        bindings
            .bind("s", "default-claude", &a, origin, 1)
            .is_none()
    );
    assert!(bindings.bind("s", "default-codex", &a, origin, 2).is_none());
    assert_eq!(bindings.iter().count(), 1);
    assert_eq!(bindings.get("s", "default-codex").unwrap().updated, 2);
    let previous = bindings.bind("s", "default-codex", &b, origin, 3).unwrap();
    assert_eq!(previous.helper, a);
    assert_eq!(bindings.iter().count(), 2);
    assert_eq!(bindings.get("s", "default-claude").unwrap().helper, a);
    assert_eq!(bindings.get("s", "default-codex").unwrap().helper, b);
    let removed = bindings.unbind("s", "default-claude").unwrap();
    assert_eq!(removed.helper, a);
    assert_eq!(bindings.iter().count(), 1);
    assert!(bindings.unbind("s", "default-claude").is_none());
    let reparsed = Bindings::parse(&bindings.render(), Path::new("/s/b")).unwrap();
    assert_eq!(reparsed, bindings);
}

#[test]
fn save_should_write_the_file_with_mode_0600() {
    let temp = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(temp.path().to_path_buf());
    let lock = paths.acquire_lock().unwrap();
    let mut bindings = load(&paths).unwrap();
    assert_eq!(bindings.iter().count(), 0);
    bindings.bind(
        "s",
        "default-codex",
        &helper("/opt/a"),
        "https://x.test:443",
        7,
    );
    save(&paths, &lock, &bindings).unwrap();
    let mode = std::fs::metadata(&paths.bindings)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(load(&paths).unwrap(), bindings);
    std::fs::write(&paths.bindings, "schema_version = 1\nx = 1\n").unwrap();
    assert_eq!(load(&paths).unwrap_err().reason(), "bindings_corrupt");
}

#[test]
fn partial_unbind_should_keep_the_canonical_order_through_save() {
    let temp = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(temp.path().to_path_buf());
    let lock = paths.acquire_lock().unwrap();
    let origin = "https://x.test:443";
    let (x, y) = (helper("/opt/x"), helper("/opt/y"));
    let mut bindings = Bindings::default();
    bindings.bind("s", "default-claude", &x, origin, 1);
    bindings.bind("s", "work-claude", &x, origin, 1);
    bindings.bind("s", "default-codex", &y, origin, 1);
    save(&paths, &lock, &bindings).unwrap();
    // {default-claude, work-claude} sorts before {default-codex}; without
    // default-claude it sorts after it.
    assert!(bindings.unbind("s", "default-claude").is_some());
    save(&paths, &lock, &bindings).unwrap();
    let reloaded = load(&paths).unwrap();
    assert_eq!(reloaded, bindings);
    assert_eq!(reloaded.get("s", "work-claude").unwrap().helper, x);
    assert_eq!(reloaded.get("s", "default-codex").unwrap().helper, y);
    assert!(reloaded.get("s", "default-claude").is_none());
}

#[test]
fn save_should_refuse_bindings_out_of_canonical_order_as_internal() {
    let temp = tempfile::tempdir().unwrap();
    let paths = StorePaths::new(temp.path().to_path_buf());
    let lock = paths.acquire_lock().unwrap();
    let mut bindings = Bindings::default();
    bindings.bind(
        "a",
        "default-codex",
        &helper("/opt/a"),
        "https://x.test:443",
        1,
    );
    bindings.bind(
        "b",
        "default-codex",
        &helper("/opt/b"),
        "https://x.test:443",
        1,
    );
    bindings.bindings.reverse();
    let error = save(&paths, &lock, &bindings).unwrap_err();
    assert_eq!(error.reason(), "io_error");
    assert!(!paths.bindings.exists());
}

#[test]
fn binding_the_same_helper_again_should_change_nothing() {
    let mut bindings = Bindings::default();
    let a = helper("/opt/a");
    let origin = "https://x.test:443";
    bindings.bind("s", "default-claude", &a, origin, 1);
    let before = bindings.clone();
    assert!(
        bindings
            .bind("s", "default-claude", &a, origin, 9)
            .is_none()
    );
    assert_eq!(bindings, before);
    assert_eq!(bindings.get("s", "default-claude").unwrap().created, 1);
    // Another origin is a change and reports what it replaces.
    let previous = bindings
        .bind("s", "default-claude", &a, "https://y.test:443", 9)
        .unwrap();
    assert_eq!(previous.origin, origin);
}

#[test]
fn shell_commands_should_round_trip_through_the_helper() {
    let helper = HeaderHelper {
        command: "/opt/my helpers/run".to_owned(),
        args: vec!["it's".to_owned(), "$X".to_owned(), "*".to_owned()],
    };
    let text = helper.shell_command();
    assert_eq!(text, r"'/opt/my helpers/run' 'it'\''s' '$X' '*'");
    assert_eq!(HeaderHelper::from_shell_command(&text), Some(helper));
    assert_eq!(HeaderHelper::from_shell_command("relative/helper"), None);
    assert_eq!(HeaderHelper::from_shell_command("/opt/h $TOKEN"), None);
    assert_eq!(HeaderHelper::from_shell_command(""), None);
}

#[test]
fn blocking_gaps_should_cover_origin_auth_and_transport() {
    let definition =
        |rest: &str| parse_definition(&format!("name = \"s\"\n[transport]\n{rest}"), "s").unwrap();
    let binding = Binding {
        server: "s".to_owned(),
        targets: ["default-codex".to_owned()].into(),
        helper: helper("/opt/a"),
        origin: "https://x.test:443".to_owned(),
        created: 1,
        updated: 1,
    };
    let bearer = "[auth]\ntype = \"bearer_env\"\nvar = \"T\"\n";
    let same = definition(&format!(
        "type = \"http\"\nurl = \"https://X.test/other\"\n{bearer}"
    ));
    assert!(blocking_gap(&same, &binding).is_none());
    let moved = definition(&format!(
        "type = \"http\"\nurl = \"https://y.test/mcp\"\n{bearer}"
    ));
    let oauth = definition("type = \"http\"\nurl = \"https://x.test/mcp\"\n");
    let stdio = definition("type = \"stdio\"\ncommand = \"x\"\n");
    for (definition, code) in [
        (&moved, ORIGIN_CHANGED),
        (&oauth, AUTH_CONFLICT),
        (&stdio, UNSUPPORTED),
    ] {
        let gap = blocking_gap(definition, &binding).unwrap();
        assert_eq!(gap.field, GAP_FIELD);
        assert_eq!(gap.severity, GapSeverity::Important);
        assert!(
            gap.reason.starts_with(&format!("`{code}`")),
            "{}",
            gap.reason
        );
        assert!(!gap.reason.contains("/opt/a"));
    }
}
