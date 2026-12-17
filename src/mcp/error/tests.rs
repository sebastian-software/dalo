use super::*;

#[test]
fn every_variant_should_match_the_error_contract() {
    let contract: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/mcp/fixtures/json-contract.json"
    )))
    .expect("valid MCP JSON contract fixture");
    let exits = contract["error_exits"].as_object().unwrap();
    let samples = samples();
    assert_eq!(exits.len(), samples.len(), "error contract size");
    for sample in samples {
        assert_eq!(
            exits
                .get(sample.reason())
                .and_then(serde_json::Value::as_u64),
            Some(u64::from(sample.exit_code())),
            "exit for `{}`",
            sample.reason()
        );
        assert!(!sample.message().is_empty());
    }
}

#[test]
fn exit_codes_should_be_in_the_documented_range() {
    for sample in samples() {
        assert!(matches!(
            sample.exit_code(),
            EXIT_FAILURE | EXIT_UNSAFE | EXIT_ENVIRONMENT
        ));
    }
}

#[test]
fn io_errors_should_keep_only_the_kind() {
    let error = Error::io(
        "read",
        "/store/config.toml",
        &io::Error::new(io::ErrorKind::NotFound, "ghp_secret in an OS message"),
    );
    assert!(!error.to_string().contains("ghp_secret"));
    assert_eq!(error.reason(), "io_error");
    assert_eq!(error.exit_code(), EXIT_ENVIRONMENT);
}

#[test]
fn error_should_cover_harness_hints_name_positions_only() {
    let invalid = Error::HarnessConfigInvalid {
        path: PathBuf::from("/c/config.toml"),
        reason: "not valid TOML",
        position: Some((4, 2)),
    };
    assert_eq!(
        invalid.message(),
        "/c/config.toml is not valid TOML at line 4, column 2; fix it by hand, dalo mcp will not edit it"
    );
    let regular = Error::HarnessConfigInvalid {
        path: PathBuf::from("/c/config.toml"),
        reason: "not a regular file",
        position: None,
    };
    assert!(regular.message().contains("not a regular file; fix"));
    let failed = Error::HarnessVerifyFailed {
        path: PathBuf::from("/c/config.toml"),
        restored: Some(false),
    };
    assert!(failed.message().contains("FAILED"));
    let cli = Error::HarnessVerifyFailed {
        path: PathBuf::from("/c/.claude.json"),
        restored: None,
    };
    assert!(cli.message().contains("left as the harness wrote it"));
    let failed = Error::HarnessCliFailed {
        program: "claude",
        subcommand: "add-json",
        status: "exit status 1".into(),
    };
    assert_eq!(
        failed.message(),
        "`claude mcp add-json` failed (exit status 1); its output is not shown because it can contain secrets"
    );
    let neutral = Error::HarnessNoNeutralDir {
        harness: "claude",
        program: "claude",
        path: PathBuf::from("/tmp/dalo-mcp-x"),
    };
    assert_eq!(
        neutral.message(),
        "no neutral working directory for `claude`: /tmp/dalo-mcp-x has a `.mcp.json` at or above it or an exact working-directory `projects` entry of the claude configuration, so nothing was run for claude; remove it or set TMPDIR to another directory"
    );
    assert_eq!(neutral.reason(), "harness_no_neutral_dir");
    assert_eq!(neutral.exit_code(), EXIT_ENVIRONMENT);
    assert!(
        Error::SyncBlocked { count: 1 }
            .message()
            .starts_with("1 entry is")
    );
    let state = Error::StateCorrupt {
        path: PathBuf::from("/s/state.toml"),
        line: 2,
        column: 1,
        field: String::new(),
    };
    assert!(state.message().contains("line 2, column 1; fix"));
}

#[test]
fn error_should_cover_suggestions_extend_the_hint_on_one_line() {
    let with = |suggestions: &[&str]| -> Vec<Error> {
        let suggestions: Vec<String> = suggestions.iter().map(|s| (*s).to_owned()).collect();
        vec![
            Error::SourceNotFound {
                id: "tem".into(),
                suggestions: suggestions.clone(),
            },
            Error::NotSelected {
                server: "githb".into(),
                suggestions: suggestions.clone(),
            },
            Error::NotManaged {
                server: "githb".into(),
                suggestions: suggestions.clone(),
            },
            Error::UnknownTakeOver {
                name: "githb".into(),
                suggestions: suggestions.clone(),
            },
            Error::ApprovalNotNeeded {
                server: "githb".into(),
                what: "approval",
                why: "no source offers it",
                suggestions,
            },
        ]
    };
    for (plain, suggested) in with(&[]).into_iter().zip(with(&["github", "gitlab"])) {
        let hint = suggested.message();
        assert!(!hint.is_empty());
        assert!(!hint.contains('\n'), "{hint}");
        assert_eq!(
            hint,
            format!("{} (did you mean `github`, `gitlab`?)", plain.message())
        );
        assert_eq!(suggested.reason(), plain.reason());
        assert_eq!(suggested.exit_code(), plain.exit_code());
    }
    assert_eq!(
        with(&[])[0].message(),
        "no source with id `tem` exists",
        "unchanged without suggestions"
    );
}

#[test]
fn corrupt_config_hint_should_name_position_and_rule() {
    let error = Error::ConfigCorrupt {
        path: PathBuf::from("/s/config.toml"),
        line: 3,
        column: 7,
        field: String::new(),
        rule: Rule::TomlSyntax,
    };
    assert_eq!(
        error.message(),
        "/s/config.toml is corrupt at line 3, column 7 (rule `toml_syntax`); fix it by hand, dalo mcp will not rewrite it"
    );
}

#[test]
fn inherited_source_hints_should_explain_source_selection() {
    assert_eq!(
        Error::SourceSelectionRequired {
            server: "github".into(),
            offers: vec!["dalo-a".into(), "dalo-b".into()],
            select_first: false,
        }
        .message(),
        "`github` is offered by several sources (`dalo-a`, `dalo-b`); select one with `--source <id>`"
    );
    assert_eq!(
        Error::SourceSelectionRequired {
            server: "github".into(),
            offers: vec!["dalo-a".into(), "dalo-b".into()],
            select_first: true,
        }
        .message(),
        "`github` is offered by several sources (`dalo-a`, `dalo-b`); select one with `dalo mcp select github --source <id>`, then run the command again"
    );
    let config = Error::InheritedSourceUnavailable {
        id: String::new(),
        reason: "the Dalo configuration cannot be read",
        path: Some(PathBuf::from("/home/me/.dalo/config.toml")),
    };
    assert_eq!(
        config.message(),
        "the Dalo configuration cannot be read (/home/me/.dalo/config.toml), so dalo mcp cannot read the inherited Dalo sources; `dalo doctor` shows the problem"
    );
    assert_eq!(config.exit_code(), EXIT_ENVIRONMENT);
    let locked = Error::StoreLocked {
        path: PathBuf::from("/home/me/.dalo/.lock"),
    };
    assert!(locked.message().contains("/home/me/.dalo/.lock"));
    assert!(
        locked
            .message()
            .contains("a dalo mcp run or a core Dalo command")
    );
}

/// One sample of every error code, for contract tests. The exhaustive match
/// makes adding a variant without a sample a compile error.
fn samples() -> Vec<Error> {
    let path = PathBuf::from("/store");
    let mut samples = vec![
        Error::ReleaseIncomplete {
            phase: "initial state save failed (ownership unchanged)",
            retry: "dalo mcp unmanage x --target default-codex".into(),
        },
        Error::ReleaseIncomplete {
            phase: "config save failed (ownership released)",
            retry: "dalo mcp unmanage x --target default-codex".into(),
        },
        Error::ReleaseIncomplete {
            phase: "cleanup save failed (config persisted)",
            retry: "dalo mcp unmanage x --target default-codex".into(),
        },
        Error::ReleaseIncomplete {
            phase: "overlaps a pending release",
            retry: "dalo mcp unmanage x --target default-codex".into(),
        },
        Error::StoreNotInitialized { path: path.clone() },
        Error::StorePathInvalid { path: path.clone() },
        Error::ForeignDirectory { path: path.clone() },
        Error::InvalidName { what: "source id" },
        Error::SourceIdReserved,
        Error::SourceIdTaken { id: "team".into() },
        Error::PriorityInvalid,
        Error::PriorityTaken {
            priority: 1,
            id: "team".into(),
        },
        Error::SourcePathNotFound { path: path.clone() },
        Error::SourcePathNotDirectory { path: path.clone() },
        Error::SourcePathNotUtf8,
        Error::SourcePathRegistered {
            path: path.clone(),
            id: "team".into(),
        },
        Error::SourcePathInStore { path: path.clone() },
        Error::SourceNotFound {
            id: "team".into(),
            suggestions: Vec::new(),
        },
        Error::NotSelected {
            server: "github".into(),
            suggestions: Vec::new(),
        },
        Error::ConfigCorrupt {
            path: path.clone(),
            line: 1,
            column: 1,
            field: "sources[0].id".into(),
            rule: Rule::NameRule,
        },
        Error::SchemaUnsupported {
            path: path.clone(),
            found: 2,
        },
        Error::StoreLocked { path: path.clone() },
        Error::UnsafeStoreLock {
            path: path.clone(),
            reason: "expected a regular file",
        },
        Error::SourceSelectionRequired {
            server: "github".into(),
            offers: vec!["dalo-team".into(), "local".into()],
            select_first: false,
        },
        Error::ServerNotOffered {
            server: "github".into(),
            source_id: "dalo-team".into(),
        },
        Error::InheritedSourceUnavailable {
            id: "dalo-team".into(),
            reason: "the Dalo checkout is dirty",
            path: None,
        },
        Error::HarnessFileChanged { path: path.clone() },
        Error::HarnessConfigInvalid {
            path: path.clone(),
            reason: "not valid TOML",
            position: Some((2, 3)),
        },
        Error::HarnessVerifyFailed {
            path: path.clone(),
            restored: Some(true),
        },
        Error::HarnessCliNotFound {
            harness: "claude",
            program: "claude",
        },
        Error::HarnessCliFailed {
            program: "claude",
            subcommand: "add-json",
            status: "exit status 1".into(),
        },
        Error::HarnessCliTimeout {
            program: "claude",
            subcommand: "remove",
        },
        Error::HarnessNoNeutralDir {
            harness: "claude",
            program: "claude",
            path: PathBuf::from("/tmp/dalo-mcp-x"),
        },
        Error::LoginUnsupported {
            server: "github".into(),
            harness: "antigravity",
            why: "its CLI has no login command Dalo can drive",
        },
        Error::LoginEntryNotFound {
            server: "github".into(),
            harness: "claude",
            suggestions: Vec::new(),
        },
        Error::LoginNotPending {
            server: "github".into(),
            harness: "claude",
            why: "the last one expired".into(),
            command: "dalo mcp login github --provider claude".into(),
        },
        Error::LoginCallbackMismatch {
            why: "its `state` belongs to another login",
        },
        Error::LoginCallbackUnreachable {
            server: "github".into(),
            harness: "claude",
        },
        Error::LoginFailed {
            server: "github".into(),
            harness: "claude",
            why: "`claude` ended with exit status 1".into(),
            command: "claude mcp login --no-browser -- github".into(),
        },
        Error::LoginStateUnsafe {
            path: path.clone(),
            reason: "expected a regular file",
        },
        Error::HarnessEditFailed { path: path.clone() },
        Error::HarnessPathNotUtf8 { harness: "codex" },
        Error::StateCorrupt {
            path: path.clone(),
            line: 1,
            column: 1,
            field: "records[0].sent".into(),
        },
        Error::SyncBlocked { count: 2 },
        Error::NotManaged {
            server: "github".into(),
            suggestions: Vec::new(),
        },
        Error::UnknownTakeOver {
            name: "github".into(),
            suggestions: Vec::new(),
        },
        Error::AdoptRefused { count: 2 },
        Error::AdoptEntryChanged {
            entry: "claude:user:github".into(),
        },
        Error::ClaudeSettingsRefused {
            path: path.clone(),
            refusal: "invalid_json",
        },
        Error::DoctorFailed { count: 1 },
        Error::UninstallIncomplete { count: 2 },
        Error::PurgeBlocked { count: 1 },
        Error::AssistantBlocked {
            reason: "the bundled assistant has local changes".to_owned(),
        },
        Error::HomeUnset,
        Error::CurrentDirUnavailable,
        Error::OutputWrite {
            kind: io::ErrorKind::StorageFull,
        },
        Error::HashKeyCorrupt { path: path.clone() },
        Error::HashKeyUnavailable,
        Error::ApprovalBlocked { count: 1 },
        Error::ApprovalNotNeeded {
            server: "github".into(),
            what: "approval",
            why: "it does not come from an inherited Dalo source",
            suggestions: Vec::new(),
        },
        Error::ExpectRequired {
            command: "approve",
            value: "definition_hash",
        },
        Error::ReasonInvalid {
            why: "it looks like a secret",
        },
        Error::ApprovalChanged {
            server: "github".into(),
        },
        Error::ApprovalsCorrupt {
            path: path.clone(),
            line: 1,
            column: 1,
            field: String::new(),
        },
        Error::BindingsCorrupt {
            path: path.clone(),
            line: 2,
            column: 1,
            field: "binding[0].targets".into(),
        },
        Error::BindingCommandInvalid {
            why: "the path is not absolute",
        },
        Error::BindingUnsupported {
            server: "github".into(),
            why: "it is a stdio server".into(),
        },
        Error::BindingAuthConflict {
            server: "github".into(),
        },
        Error::BindingNoNativeHelper {
            server: "github".into(),
            target: "default-codex".into(),
        },
        Error::GitNotFound,
        Error::GitTimeout { operation: "clone" },
        Error::GitFailed {
            operation: "ls-tree",
            status: "exit status 128".into(),
        },
        Error::Io {
            operation: "read",
            path,
            kind: io::ErrorKind::PermissionDenied,
        },
    ];
    samples.extend(TargetError::ALL.iter().copied().map(Error::Target));
    for sample in &samples {
        // Exhaustiveness guard: a new variant must be listed here and
        // above.
        match sample {
            Error::StoreNotInitialized { .. }
            | Error::ReleaseIncomplete { .. }
            | Error::Target(_)
            | Error::StorePathInvalid { .. }
            | Error::ForeignDirectory { .. }
            | Error::InvalidName { .. }
            | Error::SourceIdReserved
            | Error::SourceIdTaken { .. }
            | Error::PriorityInvalid
            | Error::PriorityTaken { .. }
            | Error::SourcePathNotFound { .. }
            | Error::SourcePathNotDirectory { .. }
            | Error::SourcePathNotUtf8
            | Error::SourcePathRegistered { .. }
            | Error::SourcePathInStore { .. }
            | Error::SourceNotFound { .. }
            | Error::NotSelected { .. }
            | Error::ConfigCorrupt { .. }
            | Error::SchemaUnsupported { .. }
            | Error::StoreLocked { .. }
            | Error::OutputWrite { .. }
            | Error::UnsafeStoreLock { .. }
            | Error::SourceSelectionRequired { .. }
            | Error::ServerNotOffered { .. }
            | Error::InheritedSourceUnavailable { .. }
            | Error::HarnessFileChanged { .. }
            | Error::HarnessConfigInvalid { .. }
            | Error::HarnessVerifyFailed { .. }
            | Error::HarnessEditFailed { .. }
            | Error::HarnessPathNotUtf8 { .. }
            | Error::HarnessCliNotFound { .. }
            | Error::HarnessCliFailed { .. }
            | Error::HarnessCliTimeout { .. }
            | Error::HarnessNoNeutralDir { .. }
            | Error::LoginUnsupported { .. }
            | Error::LoginEntryNotFound { .. }
            | Error::LoginNotPending { .. }
            | Error::LoginCallbackMismatch { .. }
            | Error::LoginCallbackUnreachable { .. }
            | Error::LoginFailed { .. }
            | Error::LoginStateUnsafe { .. }
            | Error::StateCorrupt { .. }
            | Error::SyncBlocked { .. }
            | Error::NotManaged { .. }
            | Error::UnknownTakeOver { .. }
            | Error::AdoptRefused { .. }
            | Error::AdoptEntryChanged { .. }
            | Error::ClaudeSettingsRefused { .. }
            | Error::DoctorFailed { .. }
            | Error::UninstallIncomplete { .. }
            | Error::PurgeBlocked { .. }
            | Error::AssistantBlocked { .. }
            | Error::HomeUnset
            | Error::CurrentDirUnavailable
            | Error::HashKeyCorrupt { .. }
            | Error::HashKeyUnavailable
            | Error::ApprovalBlocked { .. }
            | Error::ApprovalNotNeeded { .. }
            | Error::ExpectRequired { .. }
            | Error::ReasonInvalid { .. }
            | Error::ApprovalChanged { .. }
            | Error::ApprovalsCorrupt { .. }
            | Error::BindingsCorrupt { .. }
            | Error::BindingCommandInvalid { .. }
            | Error::BindingUnsupported { .. }
            | Error::BindingAuthConflict { .. }
            | Error::BindingNoNativeHelper { .. }
            | Error::GitNotFound
            | Error::GitTimeout { .. }
            | Error::GitFailed { .. }
            | Error::Io { .. } => {}
        }
    }
    samples
}

/// Whether `reason` is snake_case: `^[a-z0-9]+(_[a-z0-9]+)*$`.
fn is_snake_case(reason: &str) -> bool {
    !reason.is_empty()
        && reason.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

#[test]
fn reasons_should_be_unique_snake_case() {
    let mut seen = std::collections::BTreeSet::new();
    for sample in samples() {
        assert!(is_snake_case(sample.reason()), "`{}`", sample.reason());
        seen.insert(sample.reason());
    }
    assert_eq!(
        seen.len(),
        samples().len(),
        "every sample has its own reason"
    );
}

#[test]
fn exit_classes_should_follow_the_core_taxonomy() {
    let exits: std::collections::BTreeMap<&str, u8> = samples()
        .iter()
        .map(|sample| (sample.reason(), sample.exit_code()))
        .collect();
    for reason in [
        "config_corrupt",
        "state_corrupt",
        "approvals_corrupt",
        "bindings_corrupt",
        "hash_key_corrupt",
        "schema_unsupported",
        "server_not_offered",
        "source_selection_required",
        "target_unknown",
        "target_store_overlap",
        "target_store_corrupt",
        "target_schema_unsupported",
    ] {
        assert_eq!(exits[reason], EXIT_FAILURE, "`{reason}`");
    }
    for reason in [
        "store_locked",
        "harness_file_changed",
        "harness_verify_failed",
        "approval_changed",
        "adopt_entry_changed",
        "claude_settings_refused",
        "login_state_unsafe",
        "release_state_save_failed",
        "release_config_incomplete",
        "release_cleanup_incomplete",
        "release_conflict",
        "target_context_changed",
        "target_adoption_origin_mismatch",
        "target_harness_mismatch",
    ] {
        assert_eq!(exits[reason], EXIT_UNSAFE, "`{reason}`");
    }
    for reason in [
        "io_error",
        "git_not_found",
        "git_failed",
        "git_timeout",
        "harness_cli_not_found",
        "harness_cli_failed",
        "harness_cli_timeout",
        "login_callback_unreachable",
        "login_failed",
        "home_unset",
        "cwd_unavailable",
        "inherited_source_unavailable",
    ] {
        assert_eq!(exits[reason], EXIT_ENVIRONMENT, "`{reason}`");
    }
}

#[test]
fn exit_class_should_match_the_exit_code() {
    for sample in samples() {
        assert_eq!(
            sample.exit_class() as u8,
            sample.exit_code(),
            "`{}`",
            sample.reason()
        );
    }
}

#[test]
fn target_refusals_should_name_the_problem_without_a_code() {
    for refusal in TargetError::ALL {
        // Exhaustiveness guard: a new refusal must be listed in `ALL`.
        match refusal {
            TargetError::SchemaUnsupported
            | TargetError::StoreCorrupt
            | TargetError::HarnessInvalid
            | TargetError::IdInvalid
            | TargetError::PathInvalid
            | TargetError::PathUnavailable
            | TargetError::PathUnresolved
            | TargetError::SelectionSourceInvalid
            | TargetError::SelectionInvalid
            | TargetError::ReferenceUnknown
            | TargetError::SelectionDuplicate
            | TargetError::ContextChanged
            | TargetError::DestinationCollision
            | TargetError::StoreOverlap
            | TargetError::StoreRedirected
            | TargetError::IdDuplicate
            | TargetError::Unknown
            | TargetError::Reserved
            | TargetError::NotEmpty
            | TargetError::FilterInvalid
            | TargetError::AdoptionFilterRequired
            | TargetError::FilteredPurge
            | TargetError::FilterIncompatible
            | TargetError::FilterEmpty
            | TargetError::AdoptionAmbiguous
            | TargetError::AdoptionOriginMismatch
            | TargetError::HarnessMismatch
            | TargetError::PurgeBlocked
            | TargetError::SourceHandoffRequired
            | TargetError::LoginTargetInvalid => {}
        }
        let message = Error::Target(refusal).message();
        assert!(!message.contains("refused"), "{message}");
        assert!(!message.contains(refusal.reason()), "{message}");
        assert!(!message.contains('['), "{message}");
    }
    let unknown = Error::Target(TargetError::Unknown);
    assert_eq!(unknown.reason(), "target_unknown");
    assert_eq!(unknown.exit_code(), EXIT_FAILURE);
}

#[test]
fn to_json_should_use_the_core_error_object() {
    let error = Error::StoreLocked {
        path: PathBuf::from("/s/mcp/.lock"),
    };
    assert_eq!(
        error.to_json(),
        serde_json::json!({
            "code": "unsafe_state",
            "message": error.message(),
            "reason": "store_locked",
        })
    );
}
