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
    #[error("{} has schema_version {found}, which is unsupported; MCP config and state require version 2, approvals and source locks require version 1", path.display())]
    SchemaUnsupported {
        /// The file.
        path: PathBuf,
        /// The declared version.
        found: i64,
    },
    /// Another process holds the store lock.
    #[error("the store is locked by another dalo mcp process ({}); try again later", path.display())]
    StoreLocked {
        /// The lock file.
        path: PathBuf,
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
    /// `CLAUDE_CONFIG_DIR` is set but empty, or relative, so Claude Code's
    /// skill folder is unknown.
    #[error(
        "CLAUDE_CONFIG_DIR is empty or a relative path, so Claude Code resolves its skills folder against its own working directory; nothing was done for Claude Code (unset it or set it to an absolute path)"
    )]
    ClaudeTargetUnknown,
    /// A skill folder holds something dalo mcp did not write, is a symlink, or
    /// lies in a symlinked `skills` folder.
    #[error(
        "{} holds a skill dalo mcp did not write, is a symlink, or lies in a symlinked skills folder; dalo mcp leaves it as it is",
        path.display()
    )]
    AssistantTargetForeign {
        /// The folder.
        path: PathBuf,
    },
    /// dalo-mcp's skill folder was changed after dalo mcp wrote it.
    #[error(
        "{} was changed after dalo mcp wrote it; dalo mcp leaves it as it is (review it and remove it by hand)",
        path.display()
    )]
    AssistantTargetModified {
        /// The folder.
        path: PathBuf,
    },
    /// A skill folder appeared, disappeared or was replaced by another
    /// dalo mcp run while this command was writing it.
    #[error(
        "{} changed while dalo mcp was writing it (another dalo mcp run?); nothing was changed there; run the command again",
        path.display()
    )]
    AssistantTargetChanged {
        /// The folder.
        path: PathBuf,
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
    /// A Git source URL is not accepted. The hint never echoes the URL.
    #[error(
        "the Git source URL is not accepted (rule `{rule}`): use an `https://`, `ssh://`, scp-like (`git@host:org/repo.git`) or `file://` URL or an absolute path, without a password, a query or a fragment, and without user info on `https` and `file`; keep credentials in a credential helper or SSH"
    )]
    SourceUrlInvalid {
        /// The broken rule: `url-invalid`, `url-scheme`, `url-userinfo`,
        /// `url-query` or a secret rule.
        rule: Rule,
    },
    /// A Git ref or commit id is not valid.
    #[error(
        "the {what} is not valid: a ref must pass `git check-ref-format` and must not start with `-`; a commit id is 40 or 64 hex characters"
    )]
    SourceRefInvalid {
        /// `ref` or `commit`.
        what: &'static str,
    },
    /// The requested commit does not exist or is not reachable from the ref.
    #[error("commit {commit} is not reachable from the ref `{reference}` of source `{id}`")]
    SourceCommitUnreachable {
        /// The source id.
        id: String,
        /// The ref.
        reference: String,
        /// The commit id.
        commit: String,
    },
    /// The new commit of a refresh does not descend from the pinned one,
    /// or the source has no pin to check it against.
    #[error(
        "the ref `{reference}` of source `{id}` was rewritten (force-push or moved tag), or the source has no pin to check the new commit against; the old pin stays reachable, pass --allow-rewrite to accept the new commit"
    )]
    SourceRewrite {
        /// The source id.
        id: String,
        /// The ref.
        reference: String,
    },
    /// The ref of a Git source no longer exists on the remote.
    #[error(
        "the ref `{reference}` of source `{id}` no longer exists on the remote; the pin is kept"
    )]
    SourceRefDeleted {
        /// The source id.
        id: String,
        /// The ref.
        reference: String,
    },
    /// A Git source changed (removed, re-added or re-pinned) while a command
    /// worked on it. Nothing was written.
    #[error(
        "source `{id}` changed while dalo mcp was working on it; nothing was written, run the command again"
    )]
    SourceChanged {
        /// The source id.
        id: String,
    },
    /// An approval is blocked: audit findings without a matching risk
    /// acceptance, an invalid or revoked definition (`--all-from`), or an
    /// untrusted source for `--all-from`.
    #[error("{}", approval_blocked_hint(*count, untrusted.as_deref()))]
    ApprovalBlocked {
        /// The number of blocked servers.
        count: usize,
        /// The source id, when `approve --all-from` was refused because the
        /// source is not trusted.
        untrusted: Option<String>,
    },
    /// `approve`, `accept-risk` or `revoke` of a server that needs no
    /// approval or has nothing to accept.
    #[error("`{server}` needs no {what}: {why}{}", did_you_mean(suggestions))]
    ApprovalNotNeeded {
        /// The server name, or the source id for `--all-from`.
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
        /// What `--expect` takes: `definition_hash` or `pinned commit`.
        value: &'static str,
    },
    /// The `accept-risk` reason is not accepted. The reason is never echoed.
    #[error("the --reason is not accepted: {why}; it is not shown")]
    ReasonInvalid {
        /// Why, from a fixed vocabulary.
        why: &'static str,
    },
    /// The definition (or pinned commit) changed since the preview, or the
    /// `--expect` value does not match.
    #[error(
        "`{server}` changed since the preview (or its `--expect` value does not match); run the command with --dry-run again"
    )]
    ApprovalChanged {
        /// The server name, or the source id for `--all-from`.
        server: String,
    },
    /// `lock.toml` breaks a rule. It is never rewritten.
    #[error(
        "{} is corrupt at line {line}, column {column}{}; fix it by hand, dalo mcp will not rewrite it",
        path.display(),
        if field.is_empty() { String::new() } else { format!(", field `{field}`") }
    )]
    LockCorrupt {
        /// The file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// The field path.
        field: String,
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
    #[error("`git` was not found on PATH; Git sources need it for add-git and refresh")]
    GitNotFound,
    /// A `git` call did not finish in time and was stopped.
    #[error("`git {operation}` did not finish in time and was stopped")]
    GitTimeout {
        /// The git subcommand.
        operation: &'static str,
    },
    /// `git` reported failed authentication. Its output is never shown.
    #[error(
        "`git {operation}` failed: authentication failed; dalo mcp never prompts, so set up a credential helper or an SSH key (its output is not shown)"
    )]
    GitAuthFailed {
        /// The git subcommand.
        operation: &'static str,
    },
    /// `git` refused an unknown or changed SSH host key.
    #[error(
        "`git {operation}` failed: the SSH host key is unknown or changed; verify it and add it to known_hosts first (its output is not shown)"
    )]
    GitHostUnknown {
        /// The git subcommand.
        operation: &'static str,
    },
    /// `git` could not reach the host or the repository.
    #[error(
        "`git {operation}` failed: the host or repository cannot be reached (its output is not shown)"
    )]
    GitUnreachable {
        /// The git subcommand.
        operation: &'static str,
    },
    /// The requested ref does not exist on the remote.
    #[error(
        "`git {operation}` failed: the ref does not exist on the remote (its output is not shown)"
    )]
    GitRefNotFound {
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
fn approval_blocked_hint(count: usize, untrusted: Option<&str>) -> String {
    match untrusted {
        Some(id) => format!(
            "source `{id}` is not trusted; `approve --all-from` needs a trusted source (`dalo mcp source trust {id} --on`), or approve servers one by one"
        ),
        None => format!(
            "{count} {} blocked from approval (audit findings without a matching `accept-risk`, an invalid definition, or a revoked server); see the report",
            if count == 1 {
                "server is"
            } else {
                "servers are"
            }
        ),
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
            Error::ClaudeTargetUnknown => "claude-target-unknown",
            Error::AssistantTargetForeign { .. } => "assistant-target-foreign",
            Error::AssistantTargetModified { .. } => "assistant-target-modified",
            Error::AssistantTargetChanged { .. } => "assistant-target-changed",
            Error::HomeUnset => "home-unset",
            Error::CurrentDirUnavailable => "cwd-unavailable",
            Error::HashKeyCorrupt { .. } => "hash-key-corrupt",
            Error::HashKeyUnavailable => "hash-key-unavailable",
            Error::SourceUrlInvalid { .. } => "source-url-invalid",
            Error::SourceRefInvalid { .. } => "source-ref-invalid",
            Error::SourceCommitUnreachable { .. } => "source-commit-unreachable",
            Error::SourceRewrite { .. } => "source-rewrite",
            Error::SourceRefDeleted { .. } => "source-ref-deleted",
            Error::SourceChanged { .. } => "source-changed",
            Error::ApprovalBlocked { .. } => "approval-blocked",
            Error::ApprovalNotNeeded { .. } => "approval-not-needed",
            Error::ExpectRequired { .. } => "expect-required",
            Error::ReasonInvalid { .. } => "reason-invalid",
            Error::ApprovalChanged { .. } => "approval-changed",
            Error::LockCorrupt { .. } => "lock-corrupt",
            Error::ApprovalsCorrupt { .. } => "approvals-corrupt",
            Error::GitNotFound => "git-not-found",
            Error::GitTimeout { .. } => "git-timeout",
            Error::GitAuthFailed { .. } => "git-auth-failed",
            Error::GitHostUnknown { .. } => "git-host-unknown",
            Error::GitUnreachable { .. } => "git-unreachable",
            Error::GitRefNotFound { .. } => "git-ref-not-found",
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
            | Error::SyncBlocked { .. }
            | Error::NotManaged { .. }
            | Error::UnknownTakeOver { .. }
            | Error::AdoptRefused { .. }
            | Error::DoctorFailed { .. }
            | Error::UninstallIncomplete { .. }
            | Error::PurgeBlocked { .. }
            | Error::ClaudeTargetUnknown
            | Error::AssistantTargetForeign { .. }
            | Error::AssistantTargetModified { .. }
            | Error::AssistantTargetChanged { .. }
            | Error::HarnessCliFailed { .. }
            | Error::HarnessNoNeutralDir { .. }
            | Error::SourceUrlInvalid { .. }
            | Error::SourceRefInvalid { .. }
            | Error::SourceCommitUnreachable { .. }
            | Error::SourceRewrite { .. }
            | Error::SourceRefDeleted { .. }
            | Error::ApprovalBlocked { .. }
            | Error::ApprovalNotNeeded { .. }
            | Error::ExpectRequired { .. }
            | Error::ReasonInvalid { .. } => EXIT_FAILURE,
            Error::ConfigCorrupt { .. }
            | Error::SchemaUnsupported { .. }
            | Error::StoreLocked { .. }
            | Error::HarnessFileChanged { .. }
            | Error::HarnessConfigInvalid { .. }
            | Error::HarnessVerifyFailed { .. }
            | Error::HarnessEditFailed { .. }
            | Error::StateCorrupt { .. }
            | Error::AdoptEntryChanged { .. }
            | Error::ClaudeSettingsRefused { .. }
            | Error::HashKeyCorrupt { .. }
            | Error::ApprovalChanged { .. }
            | Error::SourceChanged { .. }
            | Error::LockCorrupt { .. }
            | Error::ApprovalsCorrupt { .. } => EXIT_UNSAFE,
            Error::HomeUnset
            | Error::CurrentDirUnavailable
            | Error::HarnessPathNotUtf8 { .. }
            | Error::HarnessCliNotFound { .. }
            | Error::HarnessCliTimeout { .. }
            | Error::HashKeyUnavailable
            | Error::GitNotFound
            | Error::GitTimeout { .. }
            | Error::GitAuthFailed { .. }
            | Error::GitHostUnknown { .. }
            | Error::GitUnreachable { .. }
            | Error::GitRefNotFound { .. }
            | Error::GitFailed { .. }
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
