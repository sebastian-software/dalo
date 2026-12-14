//! Unit tests of the Claude Code adapter: declarations, rendering, the
//! credential-name check and the structural read-only guard.

use super::*;
use crate::mcp::adapter::GapSeverity;
use crate::mcp::definition::parse_definition;
use serde_json::json;

fn render(text: &str) -> Rendered {
    let name = text
        .lines()
        .find_map(|line| line.strip_prefix("name = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap();
    ClaudeAdapter.render(&parse_definition(text, name).unwrap(), None)
}

fn object(rendered: &Rendered) -> Value {
    cli::entry_object(&rendered.entry)
}

fn http(auth: &str) -> String {
    format!("name = \"h\"\n[transport]\ntype = \"http\"\nurl = \"https://x.test/mcp\"\n{auth}")
}

#[test]
fn tests_should_declare_its_adapter_capabilities() {
    let adapter = ClaudeAdapter;
    assert_eq!(adapter.harness(), Harness::Claude);
    assert_eq!(adapter.apply_mode(), ApplyMode::HarnessCli);
    assert_eq!(adapter.write_scopes(), [Scope::User]);
    assert!(adapter.hashes_comparable());
    assert!(adapter.reserved_names().contains(&"workspace"));
    assert_eq!(
        adapter.verified_versions(),
        [
            "2.1.292 (Claude Code)",
            "2.1.310 (Claude Code)",
            "2.1.312 (Claude Code)",
            "2.1.316 (Claude Code)"
        ]
    );
    assert_eq!(adapter.override_keys().len(), 2);
    assert!(adapter.excluded_override_keys().contains(&"headersHelper"));
    assert_eq!(
        adapter.foreign_security_keys(),
        [
            (Harness::Codex, "enabled_tools"),
            (Harness::Codex, "disabled_tools")
        ]
    );
    assert_eq!(adapter.texts().location_variable, "CLAUDE_CONFIG_DIR");
    let read = ScopeRead::new(
        crate::mcp::adapter::DiscoveredScope::User,
        "/c/.claude.json".into(),
    );
    assert_eq!(
        adapter.import(&read, "x").unwrap_err()[0].reason,
        crate::mcp::adapter::ImportGapReason::NotFound
    );
}

#[test]
fn stdio_rendering_should_forward_with_an_empty_default() {
    let rendered = render(
        "name = \"s\"\n[transport]\ntype = \"stdio\"\ncommand = \"/bin/s\"\nargs = [\"-v\"]\n\
         [env]\nTOKEN = { forward = true }\nMODE = { value = \"fast\" }\n\
         [harness.claude]\ntimeout = 30000\n[harness.codex]\ncwd = \"/srv\"\n",
    );
    assert_eq!(
        object(&rendered),
        json!({"command": "/bin/s", "args": ["-v"], "env": {"MODE": "fast", "TOKEN": "${TOKEN:-}"}, "timeout": 30000})
    );
    assert_eq!(rendered.gaps.len(), 1);
    assert_eq!(rendered.gaps[0].field, "harness.codex.cwd");
    assert_eq!(rendered.gaps[0].severity, GapSeverity::Note);
    assert_eq!(rendered.secret_env, None);
    let bare = render("name = \"b\"\n[transport]\ntype = \"stdio\"\ncommand = \"b\"\n");
    assert_eq!(object(&bare), json!({"command": "b"}));
    // Claude Code adds `args = []`; the hash does not change.
    assert_eq!(
        bare.sent_hash,
        entry_hash(&json!({"command": "b", "args": []}))
    );
}

#[test]
fn http_rendering_should_cover_every_auth_form() {
    let oauth = render(&http(
        "[auth]\ntype = \"oauth\"\nclient_id = \"cid\"\nscopes = [\"write\", \"read\"]\n\
         client_secret_env = \"LINEAR_SECRET\"\n[harness.claude]\noauth_callback_port = 8123\n",
    ));
    assert_eq!(
        object(&oauth),
        json!({"type": "http", "url": "https://x.test/mcp", "oauth": {"clientId": "cid", "scopes": "read write", "callbackPort": 8123}})
    );
    assert_eq!(oauth.secret_env.as_deref(), Some("LINEAR_SECRET"));
    assert!(oauth.gaps.is_empty());
    let default = render(&http(""));
    assert_eq!(
        object(&default),
        json!({"type": "http", "url": "https://x.test/mcp"})
    );
    let bearer = render(&http(
        "[auth]\ntype = \"bearer_env\"\nvar = \"API_KEY\"\noauth_supported = true\n\
         [harness.claude]\noauth_callback_port = 8123\n",
    ));
    assert_eq!(
        object(&bearer)["headers"],
        json!({"Authorization": "Bearer ${API_KEY}"})
    );
    let fields: Vec<&str> = bearer.gaps.iter().map(|gap| gap.field.as_str()).collect();
    assert_eq!(
        fields,
        ["auth.oauth_supported", "harness.claude.oauth_callback_port"]
    );
    let header = render(&http(
        "[auth]\ntype = \"header_env\"\nheader = \"X-Api-Key\"\nvar = \"MY_KEY\"\n",
    ));
    assert_eq!(
        object(&header)["headers"],
        json!({"X-Api-Key": "${MY_KEY}"})
    );
    assert!(header.gaps.is_empty());
    let none = render(&http("[auth]\ntype = \"none\"\n"));
    assert_eq!(none.gaps[0].field, "auth");
    assert_eq!(none.gaps[0].severity, GapSeverity::Note);
    // No rendering carries a secret value, only variable names.
    for rendered in [&oauth, &default, &bearer, &header, &none] {
        let text = object(rendered).to_string();
        assert!(!text.contains("secret"), "{text}");
    }
}

#[test]
fn credential_should_name_block_remote_headers_only() {
    for name in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "AWS_BEARER_TOKEN_BEDROCK",
        "HTTPS_PROXY",
        "NPM_TOKEN",
        "ANTHROPIC_OTHER",
        "AWS_ACCESS_KEY_ID",
        "NO_PROXY",
        "https_proxy",
    ] {
        assert!(is_credential_name(name), "{name}");
        for auth in [
            format!("[auth]\ntype = \"bearer_env\"\nvar = \"{name}\"\n"),
            format!("[auth]\ntype = \"header_env\"\nheader = \"X-K\"\nvar = \"{name}\"\n"),
        ] {
            let rendered = render(&http(&auth));
            assert_eq!(rendered.gaps.len(), 1, "{name}");
            assert_eq!(rendered.gaps[0].severity, GapSeverity::Important);
            assert_eq!(rendered.gaps[0].field, "auth.var");
            assert!(rendered.gaps[0].reason.contains(name));
        }
    }
    for name in ["API_KEY", "ANTHROPIC_BASE_URL", "GITHUB_TOKEN", "PROXY_URL"] {
        assert!(!is_credential_name(name), "{name}");
    }
    // stdio forwards are not checked.
    let stdio = render(
        "name = \"s\"\n[transport]\ntype = \"stdio\"\ncommand = \"s\"\n[env]\nNPM_TOKEN = { forward = true }\n",
    );
    assert!(stdio.gaps.is_empty());
}

#[test]
fn reading_hashes_every_key_and_should_report_shadows() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(".claude.json");
    std::fs::write(
        &path,
        r#"{"mcpServers":{"a":{"command":"x","args":[]},"odd":"text"},
            "projects":{"/p":{"mcpServers":{"a":{}}}}}"#,
    )
    .unwrap();
    let location = Location {
        scope: Scope::User,
        file: path.clone(),
        file_exists: true,
        binary_found: false,
    };
    let read = ClaudeAdapter.read(&location).unwrap();
    assert_eq!(read.entries["a"].hash, entry_hash(&json!({"command": "x"})));
    assert!(read.entries["a"].supported_style);
    assert!(!read.entries["odd"].supported_style);
    assert_eq!(read.shadowed["a"], BTreeSet::from(["/p".to_owned()]));
    assert!(read.private.bytes.is_empty());
    std::fs::write(&path, r#"{"mcpServers":[1]}"#).unwrap();
    assert!(!ClaudeAdapter.read(&location).unwrap().root_supported);
}

#[test]
fn locate_should_follow_the_environment() {
    let temp = tempfile::tempdir().unwrap();
    let env = Environment {
        home: Some(temp.path().as_os_str().to_owned()),
        claude_config_dir: Some(temp.path().join("cfg").into_os_string()),
        ..Environment::default()
    };
    let location = ClaudeAdapter.locate(&env, Scope::User).unwrap();
    assert_eq!(location.file, temp.path().join("cfg/.claude.json"));
    assert!(!location.present());
    assert!(matches!(
        ClaudeAdapter.locate(&Environment::default(), Scope::User),
        Err(Error::HomeUnset)
    ));
    {
        use std::os::unix::ffi::OsStrExt;
        let env = Environment {
            claude_config_dir: Some(std::ffi::OsStr::from_bytes(b"/c/\xff").to_owned()),
            ..Environment::default()
        };
        assert_eq!(
            ClaudeAdapter
                .locate(&env, Scope::User)
                .unwrap_err()
                .reason(),
            "harness_path_not_utf8"
        );
    }
}

/// The production sources of the adapter that never write, by path relative
/// to `src/adapter/claude/`. A new source file must be classified here (or
/// in [`NOT_READ_ONLY`]) before the guard passes.
const READ_ONLY: &[(&str, &str)] = &[
    ("../claude.rs", include_str!("../claude.rs")),
    ("file.rs", include_str!("file.rs")),
    ("cli.rs", include_str!("cli.rs")),
    ("discover.rs", include_str!("discover.rs")),
    ("import.rs", include_str!("import.rs")),
    ("settings.rs", include_str!("settings.rs")),
    ("verify.rs", include_str!("verify.rs")),
    (
        "permissions/splice.rs",
        include_str!("permissions/splice.rs"),
    ),
];

/// The sources outside [`READ_ONLY`]: the test modules, and the
/// permissions writer, which has its own guard.
const NOT_READ_ONLY: &[&str] = &["tests.rs", "permissions.rs", "permissions/tests.rs"];

/// File APIs that write, built at run time so this test's own source does
/// not match.
fn write_apis() -> Vec<String> {
    vec![
        [".write", "(true)"].concat(),
        [".append", "(true)"].concat(),
        [".create", "(true)"].concat(),
        [".truncate", "(true)"].concat(),
        ["File::", "create"].concat(),
        ["fs::", "write"].concat(),
        ["write_", "atomic"].concat(),
        ["fs::", "copy"].concat(),
        ["fs::", "rename"].concat(),
        ["remove_", "file"].concat(),
        ["remove_", "dir"].concat(),
        ["create_", "dir"].concat(),
        ["set_", "permissions"].concat(),
    ]
}

/// The part of a source before its test module.
fn production(source: &str) -> &str {
    source.split("#[cfg(test)]\nmod tests").next().unwrap()
}

/// The body of the item whose header starts with `header`, from its first
/// `{` to the matching `}`; the item must hold no brace in a literal.
fn body<'a>(source: &'a str, header: &str) -> &'a str {
    assert_eq!(source.matches(header).count(), 1, "`{header}`");
    let start = source.find(header).unwrap();
    let open = start + source[start..].find('{').unwrap();
    let mut depth = 0usize;
    for (offset, byte) in source[open..].bytes().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &source[start..=open + offset];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced `{header}`");
}

/// The source files under `src/adapter/claude/`, relative to it, plus
/// `../claude.rs`.
fn source_files() -> BTreeSet<String> {
    fn walk(dir: &std::path::Path, prefix: &str, files: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), files);
            } else if name.ends_with(".rs") {
                files.insert(format!("{prefix}{name}"));
            }
        }
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp/adapter/claude");
    let mut files = BTreeSet::from(["../claude.rs".to_owned()]);
    walk(&dir, "", &mut files);
    files
}

/// Structural guard: the Claude Code adapter never opens its configuration
/// file or any other file for writing, except through the permissions
/// writer. Every production source but `permissions.rs` contains no write
/// API; the only other file access is [`ReadOnlyFile`], which opens with
/// read access only.
#[test]
fn the_adapter_should_never_write_its_configuration_file() {
    let classified: BTreeSet<String> = READ_ONLY
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .chain(NOT_READ_ONLY.iter().map(|name| (*name).to_owned()))
        .collect();
    assert_eq!(
        source_files(),
        classified,
        "classify every source file of the Claude Code adapter"
    );
    for (name, source) in READ_ONLY {
        // Test modules may write fixtures into their own tempdirs.
        let production = production(source);
        for token in write_apis() {
            assert!(!production.contains(&token), "found `{token}` in {name}");
        }
    }
    let file = production(include_str!("file.rs"));
    assert_eq!(file.matches("OpenOptions::new()").count(), 1);
    assert!(file.contains("options.read(true);"));
}

/// Structural guard: `permissions.rs` writes only a settings file that
/// `SettingsLocation::resolve` resolved (and the empty config root it
/// creates or removes again). Its write APIs appear only in `commit`, which
/// takes the location and the [`permissions::Target`] built from it; only
/// `resolve` builds a `SettingsLocation` (from `user_settings_file`), only
/// `resolve_target` builds a `Target`, and neither has a public field, a
/// `Default` or a conversion, so no caller can name another path. Which
/// environments reach `resolve` is pinned by
/// [`settings_locations_come_only_from_the_target_or_a_recorded_path`].
#[test]
fn the_permissions_writer_should_target_only_the_resolved_settings_file() {
    let source = production(include_str!("permissions.rs"));
    let commit = body(source, "\nfn commit(");
    let signature = &commit[..commit.find('{').unwrap()];
    assert!(
        signature.contains("location: &SettingsLocation"),
        "{signature}"
    );
    assert!(signature.contains("target: &Target"), "{signature}");
    let mut found = 0;
    for token in write_apis() {
        let count = source.matches(&token).count();
        assert_eq!(
            count,
            commit.matches(&token).count(),
            "`{token}` outside commit"
        );
        found += count;
    }
    assert_eq!(
        found, 6,
        "write_atomic_file, write_atomic_new_file, create_dir, remove_file and two remove_dir"
    );
    for writer in ["write_atomic_file(", "write_atomic_new_file("] {
        assert_eq!(commit.matches(writer).count(), 1, "{writer}");
        let call = &commit[commit.find(writer).unwrap() + writer.len()..];
        assert!(
            call.trim_start().starts_with("&target.path,"),
            "{writer} writes the target only"
        );
    }
    assert!(commit.contains("create_dir(&location.root)"));
    assert!(commit.contains("remove_file(&target.path)"));
    // The config root is removed only as an empty directory it created.
    assert_eq!(commit.matches("fs::remove_dir(&location.root)").count(), 2);
    // The reads go through the capped, no-follow open at the target only.
    let read_target = body(source, "\nfn read_target(");
    assert_eq!(source.matches("read_regular_capped(").count(), 1);
    assert_eq!(read_target.matches("read_regular_capped(").count(), 1);
    assert!(!source.contains("File::open") && !source.contains("OpenOptions"));
    // Only the resolvers construct the location and the target.
    let constructions = |name: &str| {
        let literal = format!("{name} {{");
        source
            .match_indices(&literal)
            .filter(|(index, _)| {
                let before = &source[..*index];
                !before.ends_with("struct ") && !before.ends_with("impl ")
            })
            .count()
    };
    let resolve = body(source, "pub(crate) fn resolve(env: &Environment)");
    assert!(resolve.contains("user_settings_file(env)"));
    assert_eq!(constructions("SettingsLocation"), 1);
    assert_eq!(resolve.matches("SettingsLocation {").count(), 1);
    let resolve_target = body(source, "\nfn resolve_target(");
    assert_eq!(constructions("Target"), 2);
    assert_eq!(resolve_target.matches("Target {").count(), 2);
    for (name, derive) in [
        (
            "SettingsLocation",
            "#[derive(Debug, Clone, PartialEq, Eq)]\npub(crate) struct SettingsLocation {",
        ),
        (
            "Target",
            "#[derive(Debug, Clone, PartialEq, Eq)]\nstruct Target {",
        ),
    ] {
        assert!(source.contains(derive), "{name} derives only these traits");
        let item = body(source, derive);
        let fields = &item[item.find('{').unwrap()..];
        assert!(!fields.contains("pub"), "{name} has no public field");
        assert!(
            !source.contains(&format!("for {name} ")),
            "{name} has no conversion"
        );
    }
    // The writer module is private to the adapter.
    assert!(include_str!("../claude.rs").contains("\nmod permissions;\n"));
}

/// Structural guard of the settings locations the writer can be given:
/// every production call of `SettingsLocation::resolve` in the crate either
/// resolves a target's own environment (`status` / `doctor` verification,
/// the start of a Claude Code rule sync, the read-only approval read of
/// `settings`, the read-only conflict preview of `approve` for the ambient
/// environment, the path-only shared settings-file check of
/// `target::check_settings_destination`, and the path-only comparison of
/// the uninstall rule notices with the recorded paths), or resolves a recorded
/// settings path in `rule_sync::recorded_location`, for the re-add of a lost
/// owned `deny` / `ask` there: an environment that differs from the target's
/// only in `CLAUDE_CONFIG_DIR`, set to the directory of an absolute recorded
/// path named `settings.json`, and kept only when it resolves to exactly
/// that path. No other location reaches the reader or the writer.
#[test]
fn settings_locations_should_come_only_from_the_target_or_a_recorded_path() {
    fn walk(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/mcp");
    let mut files = Vec::new();
    walk(&src, &mut files);
    let call = ["SettingsLocation::", "resolve("].concat();
    let mut calls = BTreeMap::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        let count = production(&text).matches(&call).count();
        let relative = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if count > 0 && !relative.ends_with("tests.rs") {
            calls.insert(relative, count);
        }
    }
    assert_eq!(
        calls,
        BTreeMap::from([
            ("adapter/claude/settings.rs".to_owned(), 1),
            ("adapter/claude/verify.rs".to_owned(), 1),
            ("sync/conflicts.rs".to_owned(), 1),
            ("sync/rule_sync.rs".to_owned(), 2),
            ("target.rs".to_owned(), 1),
            ("uninstall.rs".to_owned(), 1),
        ])
    );
    let verify = production(include_str!("verify.rs"));
    assert!(verify.contains(&format!("{call}env)")));
    // The approval read, the approval conflict preview, the destination
    // check and the uninstall notices resolve the environment they are
    // given.
    for source in [
        production(include_str!("settings.rs")),
        production(include_str!("../../sync/conflicts.rs")),
        production(include_str!("../../target.rs")),
        production(include_str!("../../uninstall.rs")),
    ] {
        assert!(source.contains(&format!("{call}env)")));
    }
    let sync = production(include_str!("../../sync/rule_sync.rs"));
    let start = body(sync, "pub(super) fn start(");
    assert!(start.contains(&format!("{call}env)")), "{start}");
    let recorded = body(sync, "\nfn recorded_location(");
    assert!(recorded.contains(&format!("{call}&env)")), "{recorded}");
    for guard in [
        "!recorded.is_absolute()",
        "recorded.file_name()? != \"settings.json\"",
        "env.claude_config_dir = Some(recorded.parent()?.as_os_str().to_owned());",
        "Ok(location) if location.file() != recorded => None,",
    ] {
        assert!(recorded.contains(guard), "`{guard}` in {recorded}");
    }
    // The derived environment changes nothing but `CLAUDE_CONFIG_DIR`.
    assert_eq!(recorded.matches("env.").count(), 2, "{recorded}");
}

#[test]
fn a_codex_approval_policy_should_be_a_note_gap_and_never_rendered() {
    let base = "name = \"p\"\n[transport]\ntype = \"http\"\nurl = \"https://p.test/mcp\"\n";
    let plain = render(base);
    let with_policy = render(&format!(
        "{base}[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n\
         [harness.codex.tools.\"a.b\"]\napproval_mode = \"prompt\"\n"
    ));
    // The Claude Code entry is the same with and without the policy.
    assert_eq!(object(&with_policy), object(&plain));
    assert_eq!(with_policy.sent_hash, plain.sent_hash);
    let policy_gaps: Vec<_> = with_policy
        .gaps
        .iter()
        .filter(|gap| !plain.gaps.contains(gap))
        .collect();
    let fields: Vec<&str> = policy_gaps.iter().map(|gap| gap.field.as_str()).collect();
    assert_eq!(
        fields,
        [
            "harness.codex.default_tools_approval_mode",
            "harness.codex.tools"
        ]
    );
    for gap in policy_gaps {
        assert_eq!(gap.severity, GapSeverity::Note);
        assert_eq!(
            gap.reason,
            "Codex tool approval policy is not applied in Claude Code; Claude Code's own \
             permission settings govern these tools."
        );
    }
    let tools_only = render(&format!(
        "{base}[harness.codex.tools.web]\napproval_mode = \"writes\"\n"
    ));
    assert_eq!(
        tools_only
            .gaps
            .iter()
            .filter(|gap| gap.field.starts_with("harness.codex"))
            .count(),
        1
    );
    // Not a foreign security key: no important gap.
    let definition = crate::mcp::definition::parse_definition(
        &format!("{base}[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n"),
        "p",
    )
    .unwrap();
    assert!(crate::mcp::adapter::foreign_security_gaps(&ClaudeAdapter, &definition).is_empty());
}

/// A native `harness.codex.disabled_tools` blocks the Claude Code entry
/// (an `important` gap: Claude Code has no per-server tool filter), while a
/// neutral `deny` excluded from Claude Code by `limit_to = ["codex"]` is
/// only a `note`, and the entry is still written. A neutral policy that
/// reaches Claude Code gets a `note` for a dotted `deny` / `ask` only.
#[test]
fn a_native_disabled_tools_should_block_but_an_excluded_neutral_deny_is_a_note() {
    let base = "name = \"gh\"\n[transport]\ntype = \"stdio\"\ncommand = \"gh-mcp\"\n";
    let native = parse_definition(
        &format!("{base}[harness.codex]\ndisabled_tools = [\"zap\"]\n"),
        "gh",
    )
    .unwrap();
    let important = crate::mcp::adapter::foreign_security_gaps(&ClaudeAdapter, &native);
    assert_eq!(important.len(), 1);
    assert_eq!(important[0].field, "harness.codex.disabled_tools");
    assert_eq!(important[0].severity, GapSeverity::Important);

    let neutral = parse_definition(
        &format!(
            "{base}[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nzap = \"deny\"\n"
        ),
        "gh",
    )
    .unwrap();
    assert!(crate::mcp::adapter::foreign_security_gaps(&ClaudeAdapter, &neutral).is_empty());
    let rendered = ClaudeAdapter.render(&neutral, None);
    let gaps: Vec<_> = rendered
        .gaps
        .iter()
        .map(|gap| (gap.field.as_str(), gap.severity))
        .collect();
    assert_eq!(gaps, [("tool_policy.tools.zap", GapSeverity::Note)]);
    assert!(
        rendered.gaps[0]
            .reason
            .contains("`deny` rule is not applied in Claude Code")
    );

    let dotted = render(&format!(
        "{base}[tool_policy.tools]\n\"get.user\" = \"deny\"\nread = \"allow\"\n"
    ));
    assert_eq!(dotted.gaps.len(), 1);
    assert_eq!(dotted.gaps[0].field, "tool_policy.tools.\"get.user\"");
    assert!(
        dotted.gaps[0]
            .reason
            .contains("`mcp__gh__get_user` also matches a tool named `get_user`")
    );
}

fn helper() -> HeaderHelper {
    HeaderHelper {
        command: "/opt/my helpers/stellara".to_owned(),
        args: vec!["--alias".to_owned(), "it's".to_owned()],
    }
}

#[test]
fn bound_rendering_should_replace_the_env_header_with_the_helper() {
    let helper = helper();
    for auth in [
        "[auth]\ntype = \"bearer_env\"\nvar = \"ANTHROPIC_API_KEY\"\n",
        "[auth]\ntype = \"header_env\"\nheader = \"X-Key\"\nvar = \"KEY\"\n",
        "[auth]\ntype = \"none\"\n",
    ] {
        let definition = parse_definition(&http(auth), "h").unwrap();
        let bound = ClaudeAdapter.render(&definition, Some(&helper));
        assert_eq!(
            object(&bound),
            json!({"type": "http", "url": "https://x.test/mcp",
                   "headersHelper": "'/opt/my helpers/stellara' --alias 'it'\\''s'"}),
            "{auth}"
        );
        assert!(bound.gaps.is_empty(), "{auth}: {:?}", bound.gaps);
        let unbound = ClaudeAdapter.render(&definition, None);
        assert_ne!(bound.sent_hash, unbound.sent_hash);
        assert!(object(&unbound).get("headersHelper").is_none());
    }
    // OAuth is never bound: the helper is ignored.
    let oauth = parse_definition(&http(""), "h").unwrap();
    assert_eq!(
        ClaudeAdapter.render(&oauth, Some(&helper)),
        ClaudeAdapter.render(&oauth, None)
    );
    let stdio = parse_definition(
        "name = \"s\"\n[transport]\ntype = \"stdio\"\ncommand = \"x\"\n",
        "s",
    )
    .unwrap();
    assert_eq!(
        ClaudeAdapter.render(&stdio, Some(&helper)),
        ClaudeAdapter.render(&stdio, None)
    );
    assert_eq!(ClaudeAdapter.headers_helper_key(), Some("headersHelper"));
}

#[test]
fn bound_rendering_should_round_trip_through_the_helper_value() {
    let helper = helper();
    let definition =
        parse_definition(&http("[auth]\ntype = \"bearer_env\"\nvar = \"T\"\n"), "h").unwrap();
    let bound = ClaudeAdapter.render(&definition, Some(&helper));
    let value = object(&bound)["headersHelper"].as_str().unwrap().to_owned();
    assert_eq!(HeaderHelper::from_shell_command(&value), Some(helper));
}
