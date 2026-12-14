//! The error enum, its exit codes and its stable reasons.
//!
//! Every variant maps to exactly one documented exit code and one stable
//! snake_case reason (see `docs/reference.md`). An MCP error reaches the user
//! as [`crate::error::DaloError::Mcp`], so it is rendered like every core
//! error: the reason is the additive `reason` field of the JSON error
//! envelope. Messages name paths, ids, rule codes and positions only; they
//! never contain a definition or config value.
//!
//! The exit codes follow the core taxonomy ([`DaloExitCode`]):
//!
//! | Exit | Meaning |
//! |---:|---|
//! | 0 | Success, including resolution problems, holds and warnings |
//! | 1 | Expected failure: invalid input, an unreadable or unsupported persisted file |
//! | 2 | Usage error (clap) |
//! | 3 | Unsafe state: a held source, a busy lock, a file or approval that changed under the user, partly applied state |
//! | 4 | Environment problem: I/O, Git, a harness CLI, HOME or the working directory |

use std::io;
use std::path::PathBuf;

use crate::error::DaloExitCode;
use crate::mcp::rule::Rule;
use crate::mcp::suggest::did_you_mean;

mod target;

pub use target::TargetError;

/// Exit code for an expected failure.
pub const EXIT_FAILURE: u8 = DaloExitCode::ExpectedFailure as u8;
/// Exit code for an unsafe store state.
pub const EXIT_UNSAFE: u8 = DaloExitCode::UnsafeState as u8;
/// Exit code for an environment problem.
pub const EXIT_ENVIRONMENT: u8 = DaloExitCode::EnvironmentProblem as u8;

/// Result alias for dalo mcp operations.
pub type Result<T> = std::result::Result<T, Error>;

/// A dalo mcp error.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Error {
    /// Writing a command report to stdout failed.
    #[error("could not write the command output: {kind}")]
    OutputWrite {
        /// Filesystem or stream error kind.
        kind: io::ErrorKind,
    },
    /// Ownership release stopped at a recoverable boundary.
    #[error("unmanage {phase}; retry `{retry}`")]
    ReleaseIncomplete {
        /// The boundary or conflicting operation.
        phase: &'static str,
        /// The normalized original request.
        retry: String,
    },
    /// A target registry, selector or destination failed validation; each
    /// refusal has its own reason, exit class and message.
    #[error("{0}")]
    Target(TargetError),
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
    /// The store lock is not a regular file owned by the current user.
    #[error("unsafe store lock `{path}`: {reason}")]
    UnsafeStoreLock {
        /// Lock file path.
        path: PathBuf,
        /// Why the file cannot be locked.
        reason: &'static str,
    },
    /// Several sources offer the server and `--source` is missing.
    #[error(
        "`{server}` is offered by several sources ({}); {}",
        offers.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", "),
        if *select_first {
            format!("select one with `dalo mcp select {server} --source <id>`, then run the command again")
        } else {
            "select one with `--source <id>`".to_owned()
        }
    )]
    SourceSelectionRequired {
        /// The server name.
        server: String,
        /// The ids of the sources that offer it.
        offers: Vec<String>,
        /// Whether the command has no `--source` (`accept-risk`), so the
        /// hint names `dalo mcp select` instead.
        select_first: bool,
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
    /// `login` of an entry or in a harness that has no OAuth login Dalo can
    /// drive.
    #[error("dalo mcp cannot log in to `{server}` in {harness}: {why}")]
    LoginUnsupported {
        /// The entry name.
        server: String,
        /// The harness.
        harness: &'static str,
        /// Why, from a fixed vocabulary.
        why: &'static str,
    },
    /// `login` of a name without a user-scope entry in the harness.
    #[error(
        "{harness} has no user-scope entry `{server}`; `dalo mcp sync` writes the selected servers{}",
        did_you_mean(suggestions)
    )]
    LoginEntryNotFound {
        /// The entry name.
        server: String,
        /// The harness.
        harness: &'static str,
        /// Similar entry names, named in the hint.
        suggestions: Vec<String>,
    },
    /// `login --callback-stdin` or `--cancel` without a running login.
    #[error("no login of `{server}` in {harness} is waiting: {why}; start one with `{command}`")]
    LoginNotPending {
        /// The entry name.
        server: String,
        /// The harness.
        harness: &'static str,
        /// What became of the last login.
        why: String,
        /// The command that starts a login.
        command: String,
    },
    /// The callback URL on stdin does not fit the waiting login. It is never
    /// echoed, because it holds an authorization code.
    #[error(
        "the callback URL was not accepted: {why}; it is not shown, nothing was sent and the login still waits"
    )]
    LoginCallbackMismatch {
        /// Why, from a fixed vocabulary.
        why: &'static str,
    },
    /// Nothing accepts the callback on the loopback port of the login.
    #[error(
        "the callback could not be delivered: {harness} no longer listens for the login of `{server}`, or not on this machine; cancel the login and start it again"
    )]
    LoginCallbackUnreachable {
        /// The entry name.
        server: String,
        /// The harness.
        harness: &'static str,
    },
    /// A login ended without success. The output of the harness CLI is never
    /// shown.
    #[error(
        "the login of `{server}` in {harness} did not succeed: {why}; start it again, or run `{command}` in a terminal to see what {harness} says"
    )]
    LoginFailed {
        /// The entry name.
        server: String,
        /// The harness.
        harness: &'static str,
        /// What happened, without harness output.
        why: String,
        /// The harness command that does the same in a terminal.
        command: String,
    },
    /// An entry in `logins/` of the store is not what dalo mcp wrote.
    #[error(
        "unsafe login state {}: {reason}; check it and remove it by hand, dalo mcp will not change it",
        path.display()
    )]
    LoginStateUnsafe {
        /// The file or directory.
        path: PathBuf,
        /// What is wrong, from a fixed vocabulary.
        reason: &'static str,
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
        /// The refusal code, such as `invalid_json` or `stale`.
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
    /// `bindings.toml` breaks a rule. It is never rewritten.
    #[error(
        "{} is corrupt at line {line}, column {column}{}; fix it by hand, dalo mcp will not rewrite it",
        path.display(),
        if field.is_empty() { String::new() } else { format!(", field `{field}`") }
    )]
    BindingsCorrupt {
        /// The file.
        path: PathBuf,
        /// 1-based line.
        line: usize,
        /// 1-based column.
        column: usize,
        /// The field path.
        field: String,
    },
    /// The header helper of `bind` is not usable. The path and the
    /// arguments are never echoed: they can hold secret-manager references.
    #[error("the header helper is not accepted: {why}; nothing was written")]
    BindingCommandInvalid {
        /// Why, from a fixed vocabulary.
        why: &'static str,
    },
    /// `bind` of a server or target that cannot carry a credential binding:
    /// a stdio server, a held server, or a harness without a helper key.
    #[error("`{server}` cannot get a credential binding: {why}; nothing was written")]
    BindingUnsupported {
        /// The server name.
        server: String,
        /// Why, built from names only.
        why: String,
    },
    /// `bind` of a server that authenticates through OAuth.
    #[error(
        "`{server}` authenticates through OAuth, which a header helper cannot replace; nothing was written"
    )]
    BindingAuthConflict {
        /// The server name.
        server: String,
    },
    /// The harness entry of a target has no native header helper to capture.
    #[error(
        "the entry `{server}` of target `{target}` has no header helper to capture; bind it with `dalo mcp bind {server} --headers-helper <path> --target {target}`"
    )]
    BindingNoNativeHelper {
        /// The server name.
        server: String,
        /// The target id.
        target: String,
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

    /// The stable reason and the documented exit code, decided together in
    /// one exhaustive match so a new variant needs both.
    fn classify(&self) -> (&'static str, u8) {
        match self {
            Error::OutputWrite { .. } => ("output_write_failed", EXIT_FAILURE),
            Error::ReleaseIncomplete { phase, .. } => {
                let reason = match *phase {
                    "initial state save failed (ownership unchanged)" => {
                        "release_state_save_failed"
                    }
                    "config save failed (ownership released)" => "release_config_incomplete",
                    "cleanup save failed (config persisted)" => "release_cleanup_incomplete",
                    _ => "release_conflict",
                };
                (reason, EXIT_UNSAFE)
            }
            Error::Target(refusal) => (refusal.reason(), refusal.exit_code()),
            Error::StoreNotInitialized { .. } => ("store_not_initialized", EXIT_FAILURE),
            Error::StorePathInvalid { .. } => ("store_path_invalid", EXIT_FAILURE),
            Error::ForeignDirectory { .. } => ("foreign_directory", EXIT_FAILURE),
            Error::InvalidName { .. } => ("invalid_name", EXIT_FAILURE),
            Error::SourceIdReserved => ("source_id_reserved", EXIT_FAILURE),
            Error::SourceIdTaken { .. } => ("source_id_taken", EXIT_FAILURE),
            Error::PriorityInvalid => ("priority_invalid", EXIT_FAILURE),
            Error::PriorityTaken { .. } => ("priority_taken", EXIT_FAILURE),
            Error::SourcePathNotFound { .. } => ("source_path_not_found", EXIT_FAILURE),
            Error::SourcePathNotDirectory { .. } => ("source_path_not_directory", EXIT_FAILURE),
            Error::SourcePathNotUtf8 => ("source_path_not_utf8", EXIT_FAILURE),
            Error::SourcePathRegistered { .. } => ("source_path_registered", EXIT_FAILURE),
            Error::SourcePathInStore { .. } => ("source_path_in_store", EXIT_FAILURE),
            Error::SourceNotFound { .. } => ("source_not_found", EXIT_FAILURE),
            Error::NotSelected { .. } => ("not_selected", EXIT_FAILURE),
            // Unreadable or unsupported persisted files are expected
            // failures, as `CorruptState`, `FileParse` and
            // `UnsupportedSchema` are in the core.
            Error::ConfigCorrupt { .. } => ("config_corrupt", EXIT_FAILURE),
            Error::SchemaUnsupported { .. } => ("schema_unsupported", EXIT_FAILURE),
            Error::StoreLocked { .. } => ("store_locked", EXIT_UNSAFE),
            Error::UnsafeStoreLock { .. } => ("unsafe_store_lock", EXIT_UNSAFE),
            Error::SourceSelectionRequired { .. } => ("source_selection_required", EXIT_FAILURE),
            Error::ServerNotOffered { .. } => ("server_not_offered", EXIT_FAILURE),
            Error::InheritedSourceUnavailable { .. } => {
                ("inherited_source_unavailable", EXIT_ENVIRONMENT)
            }
            Error::HarnessFileChanged { .. } => ("harness_file_changed", EXIT_UNSAFE),
            Error::HarnessConfigInvalid { .. } => ("harness_config_invalid", EXIT_FAILURE),
            Error::HarnessVerifyFailed { .. } => ("harness_verify_failed", EXIT_UNSAFE),
            Error::HarnessEditFailed { .. } => ("harness_edit_failed", EXIT_UNSAFE),
            Error::HarnessPathNotUtf8 { .. } => ("harness_path_not_utf8", EXIT_ENVIRONMENT),
            Error::HarnessCliNotFound { .. } => ("harness_cli_not_found", EXIT_ENVIRONMENT),
            Error::HarnessCliFailed { .. } => ("harness_cli_failed", EXIT_ENVIRONMENT),
            Error::HarnessCliTimeout { .. } => ("harness_cli_timeout", EXIT_ENVIRONMENT),
            Error::HarnessNoNeutralDir { .. } => ("harness_no_neutral_dir", EXIT_ENVIRONMENT),
            Error::LoginUnsupported { .. } => ("login_unsupported", EXIT_FAILURE),
            Error::LoginEntryNotFound { .. } => ("login_entry_not_found", EXIT_FAILURE),
            Error::LoginNotPending { .. } => ("login_not_pending", EXIT_FAILURE),
            Error::LoginCallbackMismatch { .. } => ("login_callback_mismatch", EXIT_FAILURE),
            Error::LoginCallbackUnreachable { .. } => {
                ("login_callback_unreachable", EXIT_ENVIRONMENT)
            }
            Error::LoginFailed { .. } => ("login_failed", EXIT_ENVIRONMENT),
            Error::LoginStateUnsafe { .. } => ("login_state_unsafe", EXIT_UNSAFE),
            Error::StateCorrupt { .. } => ("state_corrupt", EXIT_FAILURE),
            Error::SyncBlocked { .. } => ("sync_blocked", EXIT_FAILURE),
            Error::NotManaged { .. } => ("not_managed", EXIT_FAILURE),
            Error::UnknownTakeOver { .. } => ("unknown_take_over", EXIT_FAILURE),
            Error::AdoptRefused { .. } => ("adopt_refused", EXIT_FAILURE),
            Error::AdoptEntryChanged { .. } => ("adopt_entry_changed", EXIT_UNSAFE),
            Error::ClaudeSettingsRefused { .. } => ("claude_settings_refused", EXIT_UNSAFE),
            Error::DoctorFailed { .. } => ("doctor_failed", EXIT_FAILURE),
            Error::UninstallIncomplete { .. } => ("uninstall_incomplete", EXIT_FAILURE),
            Error::PurgeBlocked { .. } => ("purge_blocked", EXIT_FAILURE),
            Error::AssistantBlocked { .. } => ("assistant_blocked", EXIT_FAILURE),
            Error::HomeUnset => ("home_unset", EXIT_ENVIRONMENT),
            Error::CurrentDirUnavailable => ("cwd_unavailable", EXIT_ENVIRONMENT),
            Error::HashKeyCorrupt { .. } => ("hash_key_corrupt", EXIT_FAILURE),
            Error::HashKeyUnavailable => ("hash_key_unavailable", EXIT_ENVIRONMENT),
            Error::ApprovalBlocked { .. } => ("approval_blocked", EXIT_FAILURE),
            Error::ApprovalNotNeeded { .. } => ("approval_not_needed", EXIT_FAILURE),
            Error::ExpectRequired { .. } => ("expect_required", EXIT_FAILURE),
            Error::ReasonInvalid { .. } => ("reason_invalid", EXIT_FAILURE),
            Error::ApprovalChanged { .. } => ("approval_changed", EXIT_UNSAFE),
            Error::ApprovalsCorrupt { .. } => ("approvals_corrupt", EXIT_FAILURE),
            Error::BindingsCorrupt { .. } => ("bindings_corrupt", EXIT_FAILURE),
            Error::BindingCommandInvalid { .. } => ("binding_command_invalid", EXIT_FAILURE),
            Error::BindingUnsupported { .. } => ("binding_unsupported", EXIT_FAILURE),
            Error::BindingAuthConflict { .. } => ("binding_auth_conflict", EXIT_FAILURE),
            Error::BindingNoNativeHelper { .. } => ("binding_no_native_helper", EXIT_FAILURE),
            Error::GitNotFound => ("git_not_found", EXIT_ENVIRONMENT),
            Error::GitTimeout { .. } => ("git_timeout", EXIT_ENVIRONMENT),
            Error::GitFailed { .. } => ("git_failed", EXIT_ENVIRONMENT),
            Error::Io { .. } => ("io_error", EXIT_ENVIRONMENT),
        }
    }

    /// The stable snake_case reason, the `reason` field of the JSON error
    /// envelope.
    pub fn reason(&self) -> &'static str {
        self.classify().0
    }

    /// The documented exit code.
    pub fn exit_code(&self) -> u8 {
        self.classify().1
    }

    /// The exit class in the core taxonomy.
    pub fn exit_class(&self) -> DaloExitCode {
        match self.exit_code() {
            EXIT_UNSAFE => DaloExitCode::UnsafeState,
            EXIT_ENVIRONMENT => DaloExitCode::EnvironmentProblem,
            _ => DaloExitCode::ExpectedFailure,
        }
    }

    /// The human-readable message; the same text as [`std::fmt::Display`].
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// The error object of the core JSON error envelope,
    /// `{ "code", "message", "reason" }`, as reports embed it for a failed
    /// entry, harness or target.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "code": self.exit_class().as_str(),
            "message": self.message(),
            "reason": self.reason(),
        })
    }
}

#[cfg(test)]
mod tests;
