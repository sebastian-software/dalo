//! Refusals of the target registry, its selectors and its destinations.
//!
//! Each refusal has its own reason, exit class and message. A message names
//! the problem and the next step; it never contains a target ID, a path or
//! any other client content, because the refusals carry no data.

use super::{EXIT_ENVIRONMENT, EXIT_FAILURE, EXIT_UNSAFE};

/// One refusal of a target operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetError {
    /// The store's `schema_version` is missing or not an integer.
    SchemaUnsupported,
    /// The target registry or the target state is structurally invalid.
    StoreCorrupt,
    /// A registered target names an unknown harness.
    HarnessInvalid,
    /// A target ID breaks the neutral name rule.
    IdInvalid,
    /// A target configuration directory is empty, not UTF-8, has `..`
    /// components or is not a directory.
    PathInvalid,
    /// A target configuration directory cannot be inspected.
    PathUnavailable,
    /// A target path cannot be resolved through its existing ancestors.
    PathUnresolved,
    /// A selection names an invalid source ID.
    SelectionSourceInvalid,
    /// A selection has an invalid server name or no targets.
    SelectionInvalid,
    /// The registry or the state refers to a target that is not registered.
    ReferenceUnknown,
    /// The same server is selected twice for one target.
    SelectionDuplicate,
    /// The target changed while the command was working on it.
    ContextChanged,
    /// Two targets resolve to the same configuration file.
    DestinationCollision,
    /// A target destination lies inside the Dalo or the MCP store.
    StoreOverlap,
    /// The `mcp` directory of the Dalo store resolves outside it.
    StoreRedirected,
    /// `target add` names an ID that is already registered.
    IdDuplicate,
    /// No target with the given ID is registered.
    Unknown,
    /// An environment-based compatibility target cannot be changed.
    Reserved,
    /// The target still has selections or managed entries.
    NotEmpty,
    /// The command does not take a target filter.
    FilterInvalid,
    /// A target-qualified adoption reference needs a target filter.
    AdoptionFilterRequired,
    /// `uninstall --purge` cannot be limited to targets.
    FilteredPurge,
    /// A selected target does not match the `--provider` filter.
    FilterIncompatible,
    /// The target filter selects no target.
    FilterEmpty,
    /// An adoption reference matches no selected target or several.
    AdoptionAmbiguous,
    /// An adoption binding does not match its target or its entries.
    AdoptionOriginMismatch,
    /// The recorded state of a target belongs to another harness.
    HarnessMismatch,
    /// A named target still has selections or managed entries, so
    /// `--purge` is blocked.
    PurgeBlocked,
    /// The server is managed from another source.
    SourceHandoffRequired,
    /// `login` works on one target at a time.
    LoginTargetInvalid,
}

impl TargetError {
    /// Every refusal, for contract tests and documentation checks.
    pub const ALL: [TargetError; 30] = [
        TargetError::SchemaUnsupported,
        TargetError::StoreCorrupt,
        TargetError::HarnessInvalid,
        TargetError::IdInvalid,
        TargetError::PathInvalid,
        TargetError::PathUnavailable,
        TargetError::PathUnresolved,
        TargetError::SelectionSourceInvalid,
        TargetError::SelectionInvalid,
        TargetError::ReferenceUnknown,
        TargetError::SelectionDuplicate,
        TargetError::ContextChanged,
        TargetError::DestinationCollision,
        TargetError::StoreOverlap,
        TargetError::StoreRedirected,
        TargetError::IdDuplicate,
        TargetError::Unknown,
        TargetError::Reserved,
        TargetError::NotEmpty,
        TargetError::FilterInvalid,
        TargetError::AdoptionFilterRequired,
        TargetError::FilteredPurge,
        TargetError::FilterIncompatible,
        TargetError::FilterEmpty,
        TargetError::AdoptionAmbiguous,
        TargetError::AdoptionOriginMismatch,
        TargetError::HarnessMismatch,
        TargetError::PurgeBlocked,
        TargetError::SourceHandoffRequired,
        TargetError::LoginTargetInvalid,
    ];

    /// The reason, its exit code and its message, decided together in one
    /// exhaustive match so a new refusal needs all three.
    fn classify(self) -> (&'static str, u8, &'static str) {
        match self {
            TargetError::SchemaUnsupported => (
                "target_schema_unsupported",
                EXIT_FAILURE,
                "the MCP store configuration has no integer schema_version; MCP config and state require version 2, fix the file by hand",
            ),
            TargetError::StoreCorrupt => (
                "target_store_corrupt",
                EXIT_FAILURE,
                "the target registry or the target state of the MCP store is corrupt; fix config.toml or state.toml by hand, dalo mcp will not rewrite them",
            ),
            TargetError::HarnessInvalid => (
                "target_harness_invalid",
                EXIT_FAILURE,
                "a registered target names an unknown harness; use `claude` or `codex` and fix config.toml by hand",
            ),
            TargetError::IdInvalid => (
                "target_id_invalid",
                EXIT_FAILURE,
                "a target ID is not a valid name: use lowercase letters, digits, `-` and `_`, start with a letter or digit, do not end with `-` or `_`, avoid `__`, at most 32 characters",
            ),
            TargetError::PathInvalid => (
                "target_path_invalid",
                EXIT_FAILURE,
                "a target configuration directory must be a non-empty UTF-8 path without `..` components that is a directory or does not exist yet",
            ),
            TargetError::PathUnavailable => (
                "target_path_unavailable",
                EXIT_ENVIRONMENT,
                "the target configuration directory cannot be inspected; check its permissions and run the command again",
            ),
            TargetError::PathUnresolved => (
                "target_path_unresolved",
                EXIT_ENVIRONMENT,
                "a target path cannot be resolved; check that its existing parent directories are readable and run the command again",
            ),
            TargetError::SelectionSourceInvalid => (
                "selection_source_invalid",
                EXIT_FAILURE,
                "a selection in the MCP store configuration names an invalid source ID; fix config.toml by hand",
            ),
            TargetError::SelectionInvalid => (
                "target_selection_invalid",
                EXIT_FAILURE,
                "a selection in the MCP store configuration has an invalid server name or no targets; fix config.toml by hand",
            ),
            TargetError::ReferenceUnknown => (
                "target_reference_unknown",
                EXIT_FAILURE,
                "the MCP store configuration or state refers to a target that is not registered, or names it with another harness; fix config.toml or state.toml by hand",
            ),
            TargetError::SelectionDuplicate => (
                "target_selection_duplicate",
                EXIT_FAILURE,
                "the MCP store configuration selects one server twice for the same target; fix config.toml by hand",
            ),
            TargetError::ContextChanged => (
                "target_context_changed",
                EXIT_UNSAFE,
                "the target changed while dalo mcp was working on it; nothing more was written, run the command again",
            ),
            TargetError::DestinationCollision => (
                "target_destination_collision",
                EXIT_FAILURE,
                "two targets resolve to the same configuration file; give each target its own configuration directory with `dalo mcp target set-path`",
            ),
            TargetError::StoreOverlap => (
                "target_store_overlap",
                EXIT_FAILURE,
                "a target configuration file lies inside the Dalo store or the MCP store; choose a configuration directory outside the store",
            ),
            TargetError::StoreRedirected => (
                "mcp_store_redirected",
                EXIT_FAILURE,
                "the `mcp` directory of the Dalo store resolves outside the store (a symlink or another alias); remove the redirect so dalo mcp keeps its state inside the Dalo store",
            ),
            TargetError::IdDuplicate => (
                "target_id_duplicate",
                EXIT_FAILURE,
                "a target with this ID is already registered; choose another ID, `dalo mcp target list` shows the registered targets",
            ),
            TargetError::Unknown => (
                "target_unknown",
                EXIT_FAILURE,
                "no target with this ID is registered; `dalo mcp target list` shows the registered targets",
            ),
            TargetError::Reserved => (
                "target_reserved",
                EXIT_FAILURE,
                "this is an environment-based compatibility target; its root follows CLAUDE_CONFIG_DIR or CODEX_HOME, so it cannot be moved or removed",
            ),
            TargetError::NotEmpty => (
                "target_not_empty",
                EXIT_FAILURE,
                "the target still has selections or managed entries; unselect or unmanage them for this target before removing it",
            ),
            TargetError::FilterInvalid => (
                "target_filter_invalid",
                EXIT_FAILURE,
                "this command does not take `--target` or `--all-targets`; run it without a target filter",
            ),
            TargetError::AdoptionFilterRequired => (
                "target_adoption_filter_required",
                EXIT_FAILURE,
                "a target-qualified adoption reference needs `--target` or `--all-targets`",
            ),
            TargetError::FilteredPurge => (
                "target_filtered_purge",
                EXIT_FAILURE,
                "`uninstall --purge` deletes the whole store and cannot be limited to targets; run it without a target filter",
            ),
            TargetError::FilterIncompatible => (
                "target_filter_incompatible",
                EXIT_FAILURE,
                "a selected target does not match the `--provider` filter. Drop the filter or select targets of that provider",
            ),
            TargetError::FilterEmpty => (
                "target_filter_empty",
                EXIT_FAILURE,
                "the target filter selects no target; `dalo mcp target list` shows the registered targets",
            ),
            TargetError::AdoptionAmbiguous => (
                "target_adoption_ambiguous",
                EXIT_FAILURE,
                "an adoption reference matches no selected target or several; qualify it as `<target>@<harness>:<scope>:<name>`",
            ),
            TargetError::AdoptionOriginMismatch => (
                "target_adoption_origin_mismatch",
                EXIT_UNSAFE,
                "an adoption expectation or preferred origin does not match the adopted entries of its target, or the target changed; run `dalo mcp adopt` without `--apply` again",
            ),
            TargetError::HarnessMismatch => (
                "target_harness_mismatch",
                EXIT_UNSAFE,
                "the recorded state of this target belongs to another harness; nothing was written, check state.toml by hand",
            ),
            TargetError::PurgeBlocked => (
                "target_purge_blocked",
                EXIT_FAILURE,
                "a named target still has selections or managed entries; run `dalo mcp uninstall --target <id> --apply` (or `--all-targets --apply`) before `uninstall --purge`",
            ),
            TargetError::SourceHandoffRequired => (
                "source_handoff_required",
                EXIT_FAILURE,
                "the server is managed from another source; run `dalo mcp unmanage` for it before selecting it from a new source",
            ),
            TargetError::LoginTargetInvalid => (
                "login_target_invalid",
                EXIT_FAILURE,
                "`dalo mcp login` needs one target. Pass a single `--target <id>` or use `--provider <provider>` to log in to the default root",
            ),
        }
    }

    /// The stable snake_case reason.
    pub fn reason(self) -> &'static str {
        self.classify().0
    }

    /// The documented exit code.
    pub fn exit_code(self) -> u8 {
        self.classify().1
    }

    /// The message: the problem and the next step, without client content.
    pub fn message(self) -> &'static str {
        self.classify().2
    }
}

impl std::fmt::Display for TargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}
