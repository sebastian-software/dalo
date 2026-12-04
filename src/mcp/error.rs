//! The error enum, its exit codes and its stable error codes.
//!
//! Every variant maps to exactly one documented exit code and one stable
//! error code (see `docs/reference.md`). Messages name paths, ids, rule codes
//! and positions only; they never contain a definition or config value.
//!
//! | Exit | Meaning |
//! |---:|---|
//! | 0 | Success, including resolution problems, holds and warnings |
//! | 1 | Expected failure |
//! | 2 | Usage error (clap) |
//! | 3 | Unsafe state |
//! | 4 | Environment problem |

use std::io;
use std::path::PathBuf;

use crate::mcp::rule::Rule;
use crate::mcp::suggest::did_you_mean;

/// Exit code for an expected failure.
pub const EXIT_FAILURE: u8 = 1;
/// Exit code for an unsafe store state.
pub const EXIT_UNSAFE: u8 = 3;
/// Exit code for an environment problem.
pub const EXIT_ENVIRONMENT: u8 = 4;

/// Result alias for dalo mcp operations.
pub type Result<T> = std::result::Result<T, Error>;

/// A dalo mcp error.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// Ownership release stopped at a recoverable boundary.
    #[error("unmanage {phase}; retry `{retry}`")]
    ReleaseIncomplete {
        /// The boundary or conflicting operation.
        phase: &'static str,
        /// The normalized original request.
        retry: String,
    },
    /// A target registry, selector or destination failed validation.
    #[error("target operation refused: {code}")]
    TargetInvalid {
        /// Stable failure classification; never client content.
        code: &'static str,
    },
    /// The store directory has no `config.toml`.
    #[error("the store at {} is not initialized; run `dalo mcp init`", path.display())]
    StoreNotInitialized {
        /// The store root.
        path: PathBuf,
    },
    /// The store path is not a directory, or `local/` or `sources/` inside
    /// it is not a real directory.
    #[error("the store path {} is not a directory dalo mcp can use (inside the store, a symlink is refused)", path.display())]
    StorePathInvalid {
        /// The store root, or `local/` or `sources/` inside it.
        path: PathBuf,
    },
    /// `init` was pointed at a non-empty directory that is not a store.
    #[error("{} is not empty and is not a dalo mcp store; refusing to initialize it", path.display())]
    ForeignDirectory {
        /// The directory.
        path: PathBuf,
    },
    /// A name argument breaks the neutral name rule.
    #[error(
        "the {what} is not a valid name: use lowercase letters, digits, `-` and `_`, start with a \
         letter or digit, do not end with `-` or `_`, avoid `__`, at most 32 characters"
    )]
    InvalidName {
        /// What was named: `source id` or `server name`.
        what: &'static str,
    },
    /// The id `local` belongs to the built-in source.
    #[error(
        "the source id `local` is reserved for the built-in local source, which cannot be added, removed or re-prioritized"
    )]
    SourceIdReserved,
    /// The source id is already registered.
    #[error("a source with id `{id}` already exists")]
    SourceIdTaken {
        /// The id.
        id: String,
    },
    /// The priority is 0.
    #[error("the priority must be at least 1 (0 belongs to the built-in local source)")]
    PriorityInvalid,
    /// The priority is used by another source.
    #[error("priority {priority} is already used by source `{id}`")]
    PriorityTaken {
        /// The priority.
        priority: u32,
        /// The source using it.
        id: String,
    },
    /// The source path does not exist or cannot be resolved.
    #[error("the source path {} does not exist", path.display())]
    SourcePathNotFound {
        /// The path as given, after `~` expansion.
        path: PathBuf,
    },
    /// The source path is not a directory.
    #[error("the source path {} is not a directory", path.display())]
    SourcePathNotDirectory {
        /// The canonical path.
        path: PathBuf,
    },
    /// The source path is not valid UTF-8.
    #[error("the source path is not valid UTF-8")]
    SourcePathNotUtf8,
    /// The path is already registered under another id.
    #[error("the source path {} is already registered as `{id}`", path.display())]
    SourcePathRegistered {
        /// The canonical path.
        path: PathBuf,
        /// The registered id.
        id: String,
    },
    /// The path lies inside the store.
    #[error("the source path {} lies inside the store; use the built-in `local` source instead", path.display())]
    SourcePathInStore {
        /// The canonical path.
        path: PathBuf,
    },
    /// No source with this id exists.
    #[error("no source with id `{id}` exists{}", did_you_mean(suggestions))]
    SourceNotFound {
        /// The id.
        id: String,
        /// Similar source ids, named in the hint (see [`crate::mcp::suggest`]).
        suggestions: Vec<String>,
    },
    /// `unselect` of a server that is not selected.
    #[error("`{server}` is not selected{}", did_you_mean(suggestions))]
    NotSelected {
        /// The server name.
        server: String,
        /// Similar selected names, named in the hint.
        suggestions: Vec<String>,
    },
    /// `config.toml` breaks a rule. It is never rewritten.
    #[error(
        "{} is corrupt at line {line}, column {column}{} (rule `{rule}`); fix it by hand, dalo mcp will not rewrite it",
        path.display(),
        if field.is_empty() { String::new() } else { format!(", field `{field}`") }
    )]
    ConfigCorrupt {
        /// The file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// The field path.
        field: String,
        /// The broken rule.
        rule: Rule,
    },
    /// A persisted file declares an unsupported schema version.
    #[error("{} has schema_version {found}, which is unsupported; MCP config, state and approvals require version 2", path.display())]
    SchemaUnsupported {
        /// The file.
        path: PathBuf,
        /// The declared version.
        found: i64,
    },
    /// Another process holds a store lock: the MCP store lock, or the lock of
    /// the parent Dalo store, which core Dalo commands hold while they change
    /// their sources.
    #[error(
        "the store is locked by another process ({}): a dalo mcp run or a core Dalo command; try again when it has finished",
        path.display()
    )]
    StoreLocked {
        /// The lock file.
        path: PathBuf,
    },
    /// A command needs an inherited Dalo source that is held: its checkout
    /// no longer descends from the commit dalo mcp last saw, or its record
    /// `inherited.json` is unreadable or corrupt. `source refresh` releases
    /// it.
    #[error("{}", source_held_hint(id, record.as_deref()))]
    SourceHeld {
        /// The source id.
        id: String,
        /// The record, when it is unreadable or corrupt; `None` when the
        /// checkout moved off the last seen commit.
        record: Option<PathBuf>,
    },
    /// Several sources offer the server and `--source` is missing.
    #[error(
        "`{server}` is offered by several sources ({}); select one with `--source <id>`",
        offers.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ")
    )]
    SourceSelectionRequired {
        /// The server name.
        server: String,
        /// The ids of the sources that offer it.
        offers: Vec<String>,
    },
    /// The source named with `--source` does not offer the server.
    #[error(
        "source `{source_id}` does not offer `{server}`; `dalo mcp source list` shows whether it is available"
    )]
    ServerNotOffered {
        /// The server name.
        server: String,
        /// The source id given with `--source`.
        source_id: String,
    },
    /// An inherited Dalo source cannot be used, for a fixed reason. With a
    /// `path`, the Dalo configuration itself cannot be read; its parser text
    /// is never shown, because it can quote a line of the file.
    #[error("{}", inherited_unavailable_hint(id, reason, path.as_deref()))]
    InheritedSourceUnavailable {
        /// The source id, or the Dalo source id for a registration refused
        /// before a source id exists; empty with a `path`.
        id: String,
        /// Why, from a fixed vocabulary.
        reason: &'static str,
        /// The Dalo configuration file, when it cannot be read.
        path: Option<PathBuf>,
    },
    /// `HOME` is unset or empty, but it is needed.
    #[error("HOME is unset or empty; set HOME, DALO_STORE or pass --store")]
    HomeUnset,
    /// The current directory cannot be determined.
    #[error("the current directory cannot be determined")]
    CurrentDirUnavailable,
    /// A harness configuration file changed between dalo-mcp's read and its
    /// persist, or its symlink was retargeted. Nothing was written.
    #[error(
        "{} changed while dalo mcp was editing it; nothing was written, run the command again",
        path.display()
    )]
    HarnessFileChanged {
        /// The harness file, as resolved before following symlinks.
        path: PathBuf,
    },
    /// A harness configuration file is not valid TOML, not UTF-8 or not a
    /// regular file. It is reported by position only.
    #[error(
        "{} is {reason}{}; fix it by hand, dalo mcp will not edit it",
        path.display(),
        position.map_or_else(String::new, |(line, column)| format!(" at line {line}, column {column}"))
    )]
    HarnessConfigInvalid {
        /// The harness file.
        path: PathBuf,
        /// What is wrong: `not valid TOML`, `not UTF-8` or `not a regular file`.
        reason: &'static str,
        /// 1-based line and column, for a syntax error.
        position: Option<(usize, usize)>,
    },
    /// dalo mcp could not produce a valid edit of a harness file: the spliced
    /// text did not parse, or it changed something outside the plan. Nothing
    /// was written.
    #[error(
        "dalo mcp could not produce a valid edit of {}; nothing was written, please report this",
        path.display()
    )]
    HarnessEditFailed {
        /// The harness file.
        path: PathBuf,
    },
    /// A harness configuration path is not valid UTF-8, so the write state
    /// cannot record it.
    #[error("the {harness} configuration path is not valid UTF-8; dalo mcp cannot record it")]
    HarnessPathNotUtf8 {
        /// The harness.
        harness: &'static str,
    },
    /// A harness file did not read back as written.
    #[error(
        "{} did not read back as written; {}",
        path.display(),
        match restored {
            Some(true) => "the original content was restored",
            Some(false) => "restoring the original content FAILED, check the file by hand",
            None => "the entry is left as the harness wrote it and is not taken as dalo-mcp's write (a new entry stays unowned; a replaced one is reported as drift on the next sync)",
        }
    )]
    HarnessVerifyFailed {
        /// The harness file.
        path: PathBuf,
        /// Whether the original bytes were restored; `None` when the harness
        /// wrote the file through its own CLI and nothing was restored.
        restored: Option<bool>,
    },
    /// A harness CLI that dalo mcp writes through is not on `PATH`.
    #[error(
        "the `{program}` CLI was not found on PATH; dalo mcp writes {harness} entries through it, so nothing was written for {harness}"
    )]
    HarnessCliNotFound {
        /// The harness.
        harness: &'static str,
        /// The program name.
        program: &'static str,
    },
    /// A harness CLI call exited unsuccessfully. Its output is never shown.
    #[error(
        "`{program} mcp {subcommand}` failed ({status}); its output is not shown because it can contain secrets"
    )]
    HarnessCliFailed {
        /// The program name.
        program: &'static str,
        /// The subcommand, such as `add-json`.
        subcommand: &'static str,
        /// The exit status, such as `exit status 1`.
        status: String,
    },
    /// No neutral working directory exists for a harness CLI: even a fresh
    /// temporary directory has a `.mcp.json` at or above it, or an exact
    /// working-directory project entry of the harness configuration.
    /// Nothing was run.
    #[error(
        "no neutral working directory for `{program}`: {} has a `.mcp.json` at or above it or an exact working-directory `projects` entry of the {harness} configuration, so nothing was run for {harness}; remove it or set TMPDIR to another directory",
        path.display()
    )]
    HarnessNoNeutralDir {
        /// The harness.
        harness: &'static str,
        /// The program name.
        program: &'static str,
        /// The temporary directory that was tried.
        path: PathBuf,
    },
    /// A harness CLI call did not finish in time.
    #[error(
        "`{program} mcp {subcommand}` did not finish in time and was stopped; dalo mcp re-read the harness file to settle the write"
    )]
    HarnessCliTimeout {
        /// The program name.
        program: &'static str,
        /// The subcommand.
        subcommand: &'static str,
    },
    /// `state.toml` breaks a rule. It is never rewritten.
    #[error(
        "{} is corrupt at line {line}, column {column}{}; fix or remove it by hand, dalo mcp will not rewrite it",
        path.display(),
        if field.is_empty() { String::new() } else { format!(", field `{field}`") }
    )]
    StateCorrupt {
        /// The file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// The field path.
        field: String,
    },
    /// At least one entry was blocked during `sync`.
    #[error(
        "{count} entr{} blocked (drift, collision, location change, unsupported style or an important gap); see the report",
        if *count == 1 { "y is" } else { "ies are" }
    )]
    SyncBlocked {
        /// The number of blocked entries.
        count: usize,
    },
    /// `unmanage` of a server without a write-state record.
    #[error(
        "`{server}` is not managed by dalo mcp in the requested harnesses{}",
        did_you_mean(suggestions)
    )]
    NotManaged {
        /// The server name.
        server: String,
        /// Similar managed or selected names, named in the hint.
        suggestions: Vec<String>,
    },
    /// `sync --take-over` names a server that is neither selected nor
    /// recorded.
    #[error(
        "`{name}` is neither selected nor managed; nothing to take over{}",
        did_you_mean(suggestions)
    )]
    UnknownTakeOver {
        /// The name.
        name: String,
        /// Similar selected or managed names, named in the hint.
        suggestions: Vec<String>,
    },
    /// `adopt` refused: an entry cannot be adopted losslessly and
    /// literal-free, or an adoption precondition does not hold. The `data`
    /// of the `adopt` document names each refusal by entry and field, never
    /// by value.
    #[error(
        "{count} {} the adoption; see the report (nothing was written)",
        if *count == 1 { "refusal blocks" } else { "refusals block" }
    )]
    AdoptRefused {
        /// The number of refusals.
        count: usize,
    },
    /// The Claude Code user settings file of a target was refused while
    /// reading or writing its permission rules: the entry and its
    /// rules are not written. `refusal` is the writer's stable refusal code;
    /// no part of the file is ever shown.
    #[error(
        "the Claude Code user settings file {} was refused ({refusal}); the entry and its permission rules are not written; {}",
        path.display(),
        if *refusal == "stale" {
            "it changed while dalo mcp was editing it, run the command again"
        } else {
            "fix the file by hand, dalo mcp edits only a valid user settings file"
        }
    )]
    ClaudeSettingsRefused {
        /// The user settings path, as resolved before following a symlink.
        path: PathBuf,
        /// The refusal code, such as `invalid-json` or `stale`.
        refusal: &'static str,
    },
    /// An entry to adopt changed after the preview it was bound to with
    /// `--expect`. Nothing was written for it.
    #[error(
        "the entry `{entry}` changed since the preview (or its `--expect` hash does not match); run `dalo mcp adopt` without `--apply` again"
    )]
    AdoptEntryChanged {
        /// `<harness>:<scope>:<name>`.
        entry: String,
    },
    /// `doctor` found at least one check at severity `error`. The `doctor`
    /// document lists every check.
    #[error(
        "{count} doctor {} at `error`; see the report",
        if *count == 1 { "check is" } else { "checks are" }
    )]
    DoctorFailed {
        /// The number of checks at `error`.
        count: usize,
    },
    /// `uninstall` left entries in the harnesses: drifted, location-changed
    /// or unsupported ones, whose records are kept unless `--purge`. The
    /// `uninstall` document names each entry.
    #[error(
        "{count} {} left in the harnesses (drifted, location changed or unsupported); see the report",
        if *count == 1 { "entry is" } else { "entries are" }
    )]
    UninstallIncomplete {
        /// The number of entries left.
        count: usize,
    },
    /// `uninstall --purge` was blocked (a location-changed record, a
    /// missing harness CLI, a failed harness, or a `local/` Git repository
    /// without `--include-local-repo`); nothing was purged.
    #[error(
        "{count} {} `--purge`; nothing was purged; see the report",
        if *count == 1 { "condition blocks" } else { "conditions block" }
    )]
    PurgeBlocked {
        /// The number of blocking conditions.
        count: usize,
    },
    /// Dalo's bundle installer refused to change the `dalo-mcp` skill.
    #[error("the dalo-mcp skill was left unchanged: {reason}")]
    AssistantBlocked {
        /// Why.
        reason: String,
    },
    /// `<store>/.hash-key` is not a regular file or does not hold a key.
    #[error(
        "the display-hash key {} is corrupt; remove it and run `dalo mcp init` to create a new one",
        path.display()
    )]
    HashKeyCorrupt {
        /// The key file.
        path: PathBuf,
    },
    /// The operating system has no random source for a new display-hash key.
    #[error("cannot create the display-hash key: the system random source is unavailable")]
    HashKeyUnavailable,
    /// An approval is blocked: audit findings without a matching risk
    /// acceptance, an invalid definition or a revoked server.
    #[error("{}", approval_blocked_hint(*count))]
    ApprovalBlocked {
        /// The number of blocked servers.
        count: usize,
    },
    /// `approve`, `accept-risk` or `revoke` of a server that needs no
    /// approval or has nothing to accept.
    #[error("`{server}` needs no {what}: {why}{}", did_you_mean(suggestions))]
    ApprovalNotNeeded {
        /// The server name.
        server: String,
        /// `approval` or `risk acceptance`.
        what: &'static str,
        /// Why, from a fixed vocabulary.
        why: &'static str,
        /// Similar names offered by Git sources, only on the "not offered"
        /// paths; named in the hint.
        suggestions: Vec<String>,
    },
    /// `approve` or `accept-risk` without `--expect` outside a dry run.
    #[error("`{command}` needs --expect <{value}> from its preview; run it with --dry-run first")]
    ExpectRequired {
        /// The command.
        command: &'static str,
        /// What `--expect` takes: `definition_hash`.
        value: &'static str,
    },
    /// The `accept-risk` reason is not accepted. The reason is never echoed.
    #[error("the --reason is not accepted: {why}; it is not shown")]
    ReasonInvalid {
        /// Why, from a fixed vocabulary.
        why: &'static str,
    },
    /// The definition changed since the preview, or the `--expect` value
    /// does not match.
    #[error(
        "`{server}` changed since the preview (or its `--expect` value does not match); run the command with --dry-run again"
    )]
    ApprovalChanged {
        /// The server name.
        server: String,
    },
    /// `approvals.toml` breaks a rule. It is never rewritten.
    #[error(
        "{} is corrupt at line {line}, column {column}{}; fix it by hand, dalo mcp will not rewrite it",
        path.display(),
        if field.is_empty() { String::new() } else { format!(", field `{field}`") }
    )]
    ApprovalsCorrupt {
        /// The file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// The field path.
        field: String,
    },
    /// `git` was not found on `PATH`.
    #[error("`git` was not found on PATH; inherited Dalo sources need it to read their checkouts")]
    GitNotFound,
    /// A `git` call did not finish in time and was stopped.
    #[error("`git {operation}` did not finish in time and was stopped")]
    GitTimeout {
        /// The git subcommand.
        operation: &'static str,
    },
    /// Any other `git` failure. Its output is never shown.
    #[error("`git {operation}` failed ({status}); its output is not shown")]
    GitFailed {
        /// The git subcommand.
        operation: &'static str,
        /// The exit status, such as `exit status 128`.
        status: String,
    },
    /// A file-system operation failed.
    #[error("cannot {operation} {}: {}", path.display(), io::Error::from(*kind))]
    Io {
        /// What dalo mcp was doing.
        operation: &'static str,
        /// The path involved.
        path: PathBuf,
        /// The I/O error kind (the OS message is not kept).
        kind: io::ErrorKind,
    },
}

/// The hint of [`Error::ApprovalBlocked`].
fn approval_blocked_hint(count: usize) -> String {
    format!(
        "{count} {} blocked from approval (audit findings without a matching `accept-risk`, an invalid definition, or a revoked server); see the report",
        if count == 1 {
            "server is"
        } else {
            "servers are"
        }
    )
}

/// The hint of [`Error::SourceHeld`]: why the source is held, and the
/// command that releases it.
fn source_held_hint(id: &str, record: Option<&std::path::Path>) -> String {
    let why = match record {
        None => format!(
            "the checkout of inherited Dalo source `{id}` no longer descends from the commit dalo mcp last saw"
        ),
        Some(record) => format!(
            "the record {} of inherited Dalo source `{id}` is unreadable or corrupt, so the commit dalo mcp last saw is unknown",
            record.display()
        ),
    };
    format!(
        "{why}; the source is held until you review the checkout and accept its current HEAD with `dalo mcp source refresh {id}`"
    )
}

/// The hint of [`Error::InheritedSourceUnavailable`].
fn inherited_unavailable_hint(id: &str, reason: &str, path: Option<&std::path::Path>) -> String {
    match path {
        Some(path) => format!(
            "{reason} ({}), so dalo mcp cannot read the inherited Dalo sources; `dalo doctor` shows the problem",
            path.display()
        ),
        None => format!("inherited Dalo source `{id}` is unavailable: {reason}"),
    }
}

impl Error {
    /// Builds an [`Error::Io`] from an I/O error.
    pub fn io(operation: &'static str, path: impl Into<PathBuf>, error: &io::Error) -> Self {
        Error::Io {
            operation,
            path: path.into(),
            kind: error.kind(),
        }
    }

    /// The stable error code.
    pub fn code(&self) -> &'static str {
        match self {
            Error::ReleaseIncomplete { phase, .. } => match *phase {
                "initial state save failed (ownership unchanged)" => "release-state-save-failed",
                "config save failed (ownership released)" => "release-config-incomplete",
                "cleanup save failed (config persisted)" => "release-cleanup-incomplete",
                _ => "release-conflict",
            },
            Error::TargetInvalid { .. } => "target-invalid",
            Error::StoreNotInitialized { .. } => "store-not-initialized",
            Error::StorePathInvalid { .. } => "store-path-invalid",
            Error::ForeignDirectory { .. } => "foreign-directory",
            Error::InvalidName { .. } => "invalid-name",
            Error::SourceIdReserved => "source-id-reserved",
            Error::SourceIdTaken { .. } => "source-id-taken",
            Error::PriorityInvalid => "priority-invalid",
            Error::PriorityTaken { .. } => "priority-taken",
            Error::SourcePathNotFound { .. } => "source-path-not-found",
            Error::SourcePathNotDirectory { .. } => "source-path-not-directory",
            Error::SourcePathNotUtf8 => "source-path-not-utf8",
            Error::SourcePathRegistered { .. } => "source-path-registered",
            Error::SourcePathInStore { .. } => "source-path-in-store",
            Error::SourceNotFound { .. } => "source-not-found",
            Error::NotSelected { .. } => "not-selected",
            Error::ConfigCorrupt { .. } => "config-corrupt",
            Error::SchemaUnsupported { .. } => "schema-unsupported",
            Error::StoreLocked { .. } => "store-locked",
            Error::SourceHeld { .. } => "source-held",
            Error::SourceSelectionRequired { .. } => "source-selection-required",
            Error::ServerNotOffered { .. } => "server-not-offered",
            Error::InheritedSourceUnavailable { .. } => "inherited-source-unavailable",
            Error::HarnessFileChanged { .. } => "harness-file-changed",
            Error::HarnessConfigInvalid { .. } => "harness-config-invalid",
            Error::HarnessVerifyFailed { .. } => "harness-verify-failed",
            Error::HarnessEditFailed { .. } => "harness-edit-failed",
            Error::HarnessPathNotUtf8 { .. } => "harness-path-not-utf8",
            Error::HarnessCliNotFound { .. } => "harness-cli-not-found",
            Error::HarnessCliFailed { .. } => "harness-cli-failed",
            Error::HarnessCliTimeout { .. } => "harness-cli-timeout",
            Error::HarnessNoNeutralDir { .. } => "harness-no-neutral-dir",
            Error::StateCorrupt { .. } => "state-corrupt",
            Error::SyncBlocked { .. } => "sync-blocked",
            Error::NotManaged { .. } => "not-managed",
            Error::UnknownTakeOver { .. } => "unknown-take-over",
            Error::AdoptRefused { .. } => "adopt-refused",
            Error::AdoptEntryChanged { .. } => "adopt-entry-changed",
            Error::ClaudeSettingsRefused { .. } => "claude-settings-refused",
            Error::DoctorFailed { .. } => "doctor-failed",
            Error::UninstallIncomplete { .. } => "uninstall-incomplete",
            Error::PurgeBlocked { .. } => "purge-blocked",
            Error::AssistantBlocked { .. } => "assistant-blocked",
            Error::HomeUnset => "home-unset",
            Error::CurrentDirUnavailable => "cwd-unavailable",
            Error::HashKeyCorrupt { .. } => "hash-key-corrupt",
            Error::HashKeyUnavailable => "hash-key-unavailable",
            Error::ApprovalBlocked { .. } => "approval-blocked",
            Error::ApprovalNotNeeded { .. } => "approval-not-needed",
            Error::ExpectRequired { .. } => "expect-required",
            Error::ReasonInvalid { .. } => "reason-invalid",
            Error::ApprovalChanged { .. } => "approval-changed",
            Error::ApprovalsCorrupt { .. } => "approvals-corrupt",
            Error::GitNotFound => "git-not-found",
            Error::GitTimeout { .. } => "git-timeout",
            Error::GitFailed { .. } => "git-failed",
            Error::Io { .. } => "io-error",
        }
    }

    /// The documented exit code.
    pub fn exit_code(&self) -> u8 {
        match self {
            Error::ReleaseIncomplete { .. } => EXIT_UNSAFE,
            Error::TargetInvalid { .. } => EXIT_UNSAFE,
            Error::StoreNotInitialized { .. }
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
            | Error::SourceSelectionRequired { .. }
            | Error::ServerNotOffered { .. }
            | Error::SyncBlocked { .. }
            | Error::NotManaged { .. }
            | Error::UnknownTakeOver { .. }
            | Error::AdoptRefused { .. }
            | Error::DoctorFailed { .. }
            | Error::UninstallIncomplete { .. }
            | Error::PurgeBlocked { .. }
            | Error::AssistantBlocked { .. }
            | Error::HarnessCliFailed { .. }
            | Error::HarnessNoNeutralDir { .. }
            | Error::ApprovalBlocked { .. }
            | Error::ApprovalNotNeeded { .. }
            | Error::ExpectRequired { .. }
            | Error::ReasonInvalid { .. } => EXIT_FAILURE,
            Error::ConfigCorrupt { .. }
            | Error::SchemaUnsupported { .. }
            | Error::StoreLocked { .. }
            | Error::SourceHeld { .. }
            | Error::HarnessFileChanged { .. }
            | Error::HarnessConfigInvalid { .. }
            | Error::HarnessVerifyFailed { .. }
            | Error::HarnessEditFailed { .. }
            | Error::StateCorrupt { .. }
            | Error::AdoptEntryChanged { .. }
            | Error::ClaudeSettingsRefused { .. }
            | Error::HashKeyCorrupt { .. }
            | Error::ApprovalChanged { .. }
            | Error::ApprovalsCorrupt { .. } => EXIT_UNSAFE,
            Error::HomeUnset
            | Error::CurrentDirUnavailable
            | Error::HarnessPathNotUtf8 { .. }
            | Error::HarnessCliNotFound { .. }
            | Error::HarnessCliTimeout { .. }
            | Error::HashKeyUnavailable
            | Error::GitNotFound
            | Error::GitTimeout { .. }
            | Error::GitFailed { .. }
            | Error::InheritedSourceUnavailable { .. }
            | Error::Io { .. } => EXIT_ENVIRONMENT,
        }
    }

    /// The human-readable hint; the same text as [`std::fmt::Display`].
    pub fn hint(&self) -> String {
        self.to_string()
    }

    /// The `{ "code", "hint" }` object of JSON output.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "code": self.code(), "hint": self.hint() })
    }
}

#[cfg(test)]
mod tests;
