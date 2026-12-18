//! Error types and process exit-code mapping.

use std::io;
use std::num::NonZeroU32;
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;

use thiserror::Error;

/// Crate-wide result type.
pub type DaloResult<T> = Result<T, DaloError>;

/// Separator between Dalo's summary of a Git failure and Git's own output.
pub const GIT_SAID_SEPARATOR: &str = "\n\nGit said: ";

/// Errors returned by dalo library operations.
#[derive(Debug, Error)]
pub enum DaloError {
    /// A command argument failed semantic validation after parsing.
    #[error("{reason}")]
    InvalidArgument {
        /// Human-readable validation error and expected input shape.
        reason: String,
    },
    /// An explicit automation check (a `--check` flag) found a state requiring
    /// review. Do not use this for ordinary state, environment, or validation
    /// errors that occur without `--check`; use `StateError` (or a more specific
    /// variant) for those so the output does not imply the user ran a check.
    #[error("check failed: {reason}")]
    CheckFailed {
        /// Human-readable summary of the state that needs attention.
        reason: String,
    },
    /// The store, repository, or environment is in a state that blocks the
    /// requested command, outside of an explicit `--check`.
    #[error("{reason}")]
    StateError {
        /// Human-readable summary of the blocking state and how to resolve it.
        reason: String,
    },
    /// A pre-materialization security audit found an unaccepted blocking risk.
    #[error("security audit blocked operation: {reason}")]
    AuditBlocked {
        /// Evidence-backed summary and recovery guidance.
        reason: String,
    },
    /// A planned command exists in the CLI but has not been implemented yet.
    #[error("command `{command}` is not implemented yet")]
    NotImplemented {
        /// Command name.
        command: String,
    },

    /// The store path could not be resolved.
    #[error("could not resolve the dalo store path: {reason}")]
    StorePath {
        /// Human-readable reason.
        reason: String,
    },

    /// The configured store path is invalid.
    #[error("invalid store path `{path}`: {reason}")]
    InvalidStorePath {
        /// Invalid path.
        path: PathBuf,
        /// Human-readable reason.
        reason: String,
    },

    /// TOML serialization failed.
    #[error(transparent)]
    TomlSerialize(#[from] toml::ser::Error),

    /// JSON serialization failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),

    /// The store has not been initialized yet.
    #[error(
        "dalo store is not initialized at `{path}`; run `{}` first",
        crate::store::dalo_command(.path.as_path(), "init")
    )]
    StoreNotInitialized {
        /// Store path.
        path: PathBuf,
    },

    /// Target ID is unknown.
    #[error("unknown target `{target}`{hint}")]
    UnknownTarget {
        /// Target ID.
        target: String,
        /// Known target IDs or a recovery command.
        hint: String,
    },

    /// Target requires an explicit path.
    #[error("target `{target}` requires an explicit path")]
    TargetPathRequired {
        /// Target ID.
        target: String,
    },

    /// A source ID already exists.
    #[error("source `{source_id}` already exists")]
    SourceAlreadyExists {
        /// Source ID.
        source_id: String,
    },

    /// An unconfigured source checkout needs an explicit recovery decision.
    #[error("source checkout already exists at `{path}`; {reason}")]
    SourceCheckoutExists {
        /// Existing checkout path.
        path: PathBuf,
        /// Actionable recovery guidance.
        reason: String,
    },

    /// A source ID is not a valid path component.
    #[error("invalid source id `{id}`: {reason}")]
    InvalidSourceId {
        /// Rejected source ID.
        id: String,
        /// Human-readable reason.
        reason: String,
    },

    /// A Git URL uses an unsafe transport or embeds credentials.
    #[error(
        "Git URL uses an unsafe transport or contains userinfo; use a local path, an SSH URL, or a credential helper instead"
    )]
    UnsafeRemoteUrl,

    /// A source ID does not exist.
    #[error("unknown source `{source_id}`{hint}")]
    UnknownSource {
        /// Source ID.
        source_id: String,
        /// Known IDs or a recovery command when available.
        hint: String,
    },

    /// A source has local changes that block the operation.
    #[error(
        "source `{source_id}` has local changes at `{path}`; inspect with `git -C {} status`, then resolve or commit them before syncing",
        shell_quote_path(.path.as_path())
    )]
    DirtySource {
        /// Source ID.
        source_id: String,
        /// Source checkout path.
        path: PathBuf,
    },

    /// A tracking source diverged from its configured upstream.
    #[error("source `{source_id}` at `{path}` cannot fast-forward to its configured upstream")]
    TrackingSourceNotFastForward {
        /// Source ID.
        source_id: String,
        /// Source checkout path.
        path: PathBuf,
    },

    /// A catalog's upstream diverged from its pinned revision during a reviewed
    /// advance, so it cannot fast-forward.
    #[error(
        "catalog `{catalog_id}` upstream revision {upstream} is not a fast-forward from pinned revision {pinned}"
    )]
    CatalogNotFastForward {
        /// Catalog source ID.
        catalog_id: String,
        /// Fetched upstream revision.
        upstream: String,
        /// Pinned revision.
        pinned: String,
    },

    /// The local source priority is fixed and cannot be changed.
    #[error(
        "source `{source_id}` is the local source; its priority is fixed and cannot be changed"
    )]
    LocalSourcePriorityFixed {
        /// Source ID.
        source_id: String,
    },

    /// A requested skill could not be found.
    #[error("skill `{skill}` was not found{hint}")]
    SkillNotFound {
        /// Skill slot, ID, or path.
        skill: String,
        /// Known IDs or a recovery command when available.
        hint: String,
    },

    /// A requested local instruction pack could not be found.
    #[error(
        "instruction pack `{pack_id}` was not found; {did_you_mean}create `{path}` before enabling it",
        did_you_mean = suggestion
            .as_deref()
            .map(|pack_ref| format!("did you mean `{pack_ref}`? Otherwise "))
            .unwrap_or_default()
    )]
    InstructionPackNotFound {
        /// Requested pack ID.
        pack_id: String,
        /// Expected local pack file.
        path: PathBuf,
        /// The one source-qualified pack with this ID, for an unqualified
        /// request that only matched no local pack.
        suggestion: Option<String>,
    },

    /// An instruction target changed after it was read for a mutation.
    #[error("instruction target `{path}` changed on disk; re-run the command")]
    InstructionTargetChanged {
        /// Instruction-file target that changed during the operation.
        path: PathBuf,
    },

    /// A local skill destination already exists.
    #[error("local skill destination `{path}` already exists; dalo will not overwrite it")]
    AdoptionDestinationExists {
        /// Existing destination path.
        path: PathBuf,
    },

    /// Another dalo operation is already running.
    #[error("another dalo operation is running (lock `{path}`)")]
    StoreLocked {
        /// Lock file path.
        path: PathBuf,
    },

    /// The store's lock path is not a regular file owned by the current user.
    #[error("unsafe store lock `{path}`: {reason}")]
    UnsafeStoreLock {
        /// Lock file path.
        path: PathBuf,
        /// Why the file cannot be locked.
        reason: &'static str,
    },

    /// A persisted store file uses an unsupported schema version.
    #[error(
        "unsupported schema version {version} in `{path}`; this dalo supports version {supported}; upgrade dalo"
    )]
    UnsupportedSchema {
        /// Store file path.
        path: PathBuf,
        /// Persisted version.
        version: u32,
        /// Supported version.
        supported: u32,
    },

    /// Additive metadata from a newer binary cannot be merged losslessly.
    #[error(
        "cannot merge additive state field `{field}` for materialization directory `{path}` because previous target records contain conflicting values; use a newer dalo version or keep the targets on separate paths"
    )]
    StateMetadataConflict {
        /// Materialization directory whose records would be combined.
        path: PathBuf,
        /// Opaque additive field with conflicting values.
        field: String,
    },

    /// A required catalog could not be rehashed while migrating a legacy lock.
    #[error("could not migrate legacy inventory for catalog `{source_id}`: {reason}")]
    CatalogMigrationFailed {
        /// Catalog whose pinned inventory could not be rebuilt.
        source_id: String,
        /// Underlying checkout or inventory failure.
        reason: String,
    },

    /// A system command failed.
    #[error("command `{program}` failed with status {status}: {stderr}")]
    CommandFailed {
        /// Program name.
        program: String,
        /// Shell-escaped-ish argument display for humans.
        args: String,
        /// Working directory. Boxed so the error stays small enough to return
        /// by value with the paragraph offset below.
        cwd: Box<Path>,
        /// Exit status.
        status: String,
        /// Standard error output, or Dalo's summary of a Git failure followed
        /// by Git's own output as a `Git said:` paragraph.
        stderr: String,
        /// Byte offset in `stderr` of the `Git said:` paragraph separator,
        /// recorded where the separator is written. Only with it does the
        /// human error print Git's output as its own paragraph; a separator
        /// found anywhere else in the text stays escaped.
        git_said_at: Option<NonZeroU32>,
    },

    /// The Git executable is not installed or not on `PATH`.
    #[error("git is not installed or not on PATH; install Git, then rerun the command")]
    GitMissing {
        /// Program Dalo tried to start.
        program: String,
    },

    /// A requested AI-agent reviewer is not installed or discoverable.
    #[error("agent reviewer `{requested}` is unavailable: {reason}")]
    AgentUnavailable {
        /// Requested provider or automatic selection.
        requested: String,
        /// Discovery failure detail.
        reason: String,
    },

    /// An installed AI-agent reviewer failed to return a valid assessment.
    #[error("agent reviewer `{provider}` failed: {reason}")]
    AgentReviewFailed {
        /// Provider CLI that failed.
        provider: String,
        /// Execution or output-validation detail.
        reason: String,
    },

    /// A store file exists but could not be parsed.
    #[error("could not parse `{path}`: {reason}")]
    FileParse {
        /// File path.
        path: PathBuf,
        /// Parser error message.
        reason: String,
    },

    /// The state file exists but could not be parsed and can be regenerated.
    #[error(
        "could not parse state file `{path}`: {reason}; run `dalo init` to back it up and regenerate an empty state file"
    )]
    CorruptState {
        /// State file path.
        path: PathBuf,
        /// Parser error message.
        reason: String,
    },

    /// A catalog command targeted a source that is not a catalog source.
    #[error(
        "source `{source_id}` is not a catalog source; team sources sync all skills automatically (`dalo sync` refreshes them). To select individual skills, re-add it with `dalo source add-catalog`"
    )]
    NotACatalogSource {
        /// Source ID.
        source_id: String,
    },

    /// A catalog skill selector matches more than one candidate.
    #[error(
        "catalog skill reference `{reference}` is ambiguous; select by catalog-relative path; matches: {matches}"
    )]
    AmbiguousSkillReference {
        /// User-provided selector.
        reference: String,
        /// Human-readable matching candidates.
        matches: String,
    },

    /// An unmanaged-skill selector matches more than one target path.
    #[error("skill selector `{selector}` is ambiguous; choose one of: {matches}")]
    AmbiguousSkillSelector {
        /// User-provided selector.
        selector: String,
        /// Human-readable matching candidate IDs.
        matches: String,
    },

    /// Managed instruction block markers are malformed.
    #[error("malformed instruction block for `{pack_id}`: {reason}")]
    MalformedInstructionBlock {
        /// Instruction pack ID.
        pack_id: String,
        /// Human-readable reason.
        reason: String,
    },

    /// Terminal or filesystem I/O failed.
    #[error(transparent)]
    Io(#[from] io::Error),

    /// Filesystem I/O failed at a known path.
    #[error("could not {op} `{path}`: {source}")]
    IoAt {
        /// Short verb phrase describing the failed operation (for example `read` or `write`).
        op: &'static str,
        /// Path the operation targeted.
        path: PathBuf,
        /// Underlying operating-system error.
        #[source]
        source: io::Error,
    },

    /// Writing command output to stdout failed for a reason other than a
    /// broken pipe.
    #[error("could not write the command output: {0}")]
    OutputWrite(io::Error),

    /// A `dalo mcp` error. Its message and exit class come from the MCP
    /// domain, and its snake_case reason is the additive `reason` field of
    /// the JSON error envelope (see [`DaloError::detail_code`]).
    #[error(transparent)]
    Mcp(#[from] crate::mcp::error::Error),
}

/// Render a path as one POSIX shell word for copyable recovery commands.
#[must_use]
pub(crate) fn shell_quote_path(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\"'\"'"))
}

/// Render untrusted command data as one POSIX shell word.
///
/// Conventional CLI identifiers remain unquoted so existing recovery output
/// stays compact. Every other value is single-quoted, including embedded
/// single quotes, to keep copied recovery commands from interpreting data as
/// shell syntax.
#[must_use]
pub(crate) fn shell_quote_argument(value: &str) -> String {
    if value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'_' | b'@' | b'%' | b'+' | b'=' | b':' | b',' | b'.' | b'/' | b'-'
            )
    }) && !value.is_empty()
    {
        return value.to_owned();
    }

    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

impl DaloError {
    /// Build an unknown-target error with concise recovery guidance.
    #[must_use]
    pub fn unknown_target(target: impl Into<String>, known_targets: Vec<String>) -> Self {
        let target = target.into();
        Self::UnknownTarget {
            hint: known_ids_hint("targets", &target, known_targets, "dalo target detect"),
            target,
        }
    }

    /// Build an unknown-source error with concise recovery guidance.
    #[must_use]
    pub fn unknown_source(source_id: impl Into<String>, known_sources: Vec<String>) -> Self {
        let source_id = source_id.into();
        Self::UnknownSource {
            hint: known_ids_hint("sources", &source_id, known_sources, "dalo source list"),
            source_id,
        }
    }

    /// Build an unknown-skill error with concise recovery guidance.
    #[must_use]
    pub fn skill_not_found(
        skill: impl Into<String>,
        known_skills: Vec<String>,
        next_command: impl AsRef<str>,
    ) -> Self {
        let skill = skill.into();
        Self::skill_not_found_for_reference(skill.clone(), &skill, known_skills, next_command)
    }

    /// Build an unknown-skill error whose displayed selector differs from the
    /// reference users type to select a candidate.
    #[must_use]
    pub fn skill_not_found_for_reference(
        skill: impl Into<String>,
        reference: &str,
        known_skills: Vec<String>,
        next_command: impl AsRef<str>,
    ) -> Self {
        let skill = skill.into();
        Self::SkillNotFound {
            hint: known_ids_hint("skills", reference, known_skills, next_command.as_ref()),
            skill,
        }
    }

    /// Build an unknown source-backed instruction-pack error with concise recovery guidance.
    #[must_use]
    pub(crate) fn source_instruction_pack_not_found(
        pack: impl Into<String>,
        pack_id: &str,
        known_packs: Vec<String>,
    ) -> Self {
        Self::StateError {
            reason: format!(
                "instruction pack `{}` was not found{}; add the pack to the source repository and sync",
                pack.into(),
                known_ids_hint("instruction packs", pack_id, known_packs, "dalo status")
            ),
        }
    }

    /// Exit code for this error.
    #[must_use]
    pub fn exit_code(&self) -> DaloExitCode {
        match self {
            Self::InvalidArgument { .. }
            | Self::CheckFailed { .. }
            | Self::StateError { .. }
            | Self::CatalogNotFastForward { .. }
            | Self::AuditBlocked { .. }
            | Self::NotImplemented { .. }
            | Self::StoreNotInitialized { .. }
            | Self::UnknownTarget { .. }
            | Self::TargetPathRequired { .. }
            | Self::SourceAlreadyExists { .. }
            | Self::SourceCheckoutExists { .. }
            | Self::InvalidSourceId { .. }
            | Self::UnsafeRemoteUrl
            | Self::TrackingSourceNotFastForward { .. }
            | Self::NotACatalogSource { .. }
            | Self::AmbiguousSkillReference { .. }
            | Self::AmbiguousSkillSelector { .. }
            | Self::UnknownSource { .. }
            | Self::SkillNotFound { .. }
            | Self::InstructionPackNotFound { .. }
            | Self::AdoptionDestinationExists { .. }
            | Self::UnsupportedSchema { .. }
            | Self::FileParse { .. }
            | Self::CorruptState { .. }
            | Self::LocalSourcePriorityFixed { .. } => DaloExitCode::ExpectedFailure,
            Self::DirtySource { .. }
            | Self::StoreLocked { .. }
            | Self::UnsafeStoreLock { .. }
            | Self::StateMetadataConflict { .. }
            | Self::MalformedInstructionBlock { .. }
            | Self::InstructionTargetChanged { .. } => DaloExitCode::UnsafeState,
            Self::StorePath { .. }
            | Self::InvalidStorePath { .. }
            | Self::CommandFailed { .. }
            | Self::GitMissing { .. }
            | Self::CatalogMigrationFailed { .. }
            | Self::AgentUnavailable { .. }
            | Self::AgentReviewFailed { .. } => DaloExitCode::EnvironmentProblem,
            Self::TomlSerialize(_) | Self::Json(_) | Self::OutputWrite(_) => {
                DaloExitCode::ExpectedFailure
            }
            Self::Io(_) | Self::IoAt { .. } => DaloExitCode::EnvironmentProblem,
            Self::Mcp(error) => error.exit_class(),
        }
    }

    /// Split a Git failure into Dalo's summary line and Git's raw output.
    ///
    /// Only a [`DaloError::CommandFailed`] whose `git_said_at` points at the
    /// `Git said:` separator splits; the summary is the rendered error up to
    /// that separator.
    #[must_use]
    pub fn git_said_parts(&self) -> Option<(String, &str)> {
        let Self::CommandFailed {
            program,
            status,
            stderr,
            git_said_at: Some(at),
            ..
        } = self
        else {
            return None;
        };
        let at = usize::try_from(at.get()).ok()?;
        let summary = stderr.get(..at)?;
        let git_said = stderr.get(at..)?.strip_prefix(GIT_SAID_SEPARATOR)?;
        Some((
            format!("command `{program}` failed with status {status}: {summary}"),
            git_said,
        ))
    }

    /// The stable detail code of this error: the `reason` field of the JSON
    /// error envelope.
    ///
    /// `dalo mcp` errors carry one, and so does a missing Git executable
    /// (`git_missing`); every other core error returns `None`, so its
    /// envelope keeps the `code` and `message` fields only. The method is
    /// not called `reason`, because many variants carry a `reason` field with
    /// human prose.
    #[must_use]
    pub fn detail_code(&self) -> Option<&'static str> {
        match self {
            Self::Mcp(error) => Some(error.reason()),
            Self::GitMissing { .. } => Some("git_missing"),
            _ => None,
        }
    }
}

const MAX_KNOWN_IDS_IN_HINT: usize = 8;
const MAX_SUGGESTION_DISTANCE: usize = 2;

pub(crate) fn known_ids_hint(
    label: &str,
    unknown_id: &str,
    mut ids: Vec<String>,
    next_command: &str,
) -> String {
    ids.sort();
    ids.dedup();
    let suggestion = unique_nearby_id(unknown_id, &ids)
        .map(|id| format!("; did you mean `{id}`?"))
        .unwrap_or_default();
    let recovery = if ids.is_empty() {
        format!("; run `{next_command}`")
    } else if ids.len() <= MAX_KNOWN_IDS_IN_HINT {
        format!("; known {label}: {}", ids.join(", "))
    } else {
        format!("; run `{next_command}`")
    };
    format!("{suggestion}{recovery}")
}

fn unique_nearby_id<'a>(unknown_id: &str, ids: &'a [String]) -> Option<&'a str> {
    let mut candidates = ids
        .iter()
        .filter(|id| levenshtein_distance(unknown_id, id) <= MAX_SUGGESTION_DISTANCE);
    match (candidates.next(), candidates.next()) {
        (Some(candidate), None) => Some(candidate),
        _ => None,
    }
}

fn levenshtein_distance(left: &str, right: &str) -> usize {
    let right = right.chars().collect::<Vec<_>>();
    let mut previous = (0..=right.len()).collect::<Vec<_>>();

    for (left_index, left_char) in left.chars().enumerate() {
        let mut current = Vec::with_capacity(right.len() + 1);
        current.push(left_index + 1);
        for (right_index, right_char) in right.iter().enumerate() {
            let insertion = current[right_index] + 1;
            let deletion = previous[right_index + 1] + 1;
            let substitution = previous[right_index] + usize::from(left_char != *right_char);
            current.push(insertion.min(deletion).min(substitution));
        }
        previous = current;
    }

    previous[right.len()]
}

/// Attach an operation label and target path to a raw `io::Result`.
pub(crate) trait IoResultExt<T> {
    fn io_context(self, op: &'static str, path: impl Into<PathBuf>) -> DaloResult<T>;
}

impl<T> IoResultExt<T> for io::Result<T> {
    fn io_context(self, op: &'static str, path: impl Into<PathBuf>) -> DaloResult<T> {
        self.map_err(|source| DaloError::IoAt {
            op,
            path: path.into(),
            source,
        })
    }
}

/// Public process exit code policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaloExitCode {
    /// Success.
    Success = 0,
    /// Expected actionable failure.
    ExpectedFailure = 1,
    /// Unsafe state blocked the operation.
    UnsafeState = 3,
    /// Dependency or environment problem.
    EnvironmentProblem = 4,
}

impl From<DaloExitCode> for ExitCode {
    fn from(code: DaloExitCode) -> Self {
        Self::from(code as u8)
    }
}

impl DaloExitCode {
    /// Machine-readable exit-code label.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::ExpectedFailure => "expected_failure",
            Self::UnsafeState => "unsafe_state",
            Self::EnvironmentProblem => "environment_problem",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err<T>(result: DaloResult<T>) -> DaloError
    where
        T: std::fmt::Debug,
    {
        result.expect_err("operation should fail")
    }

    #[test]
    fn not_implemented_should_use_expected_failure_exit_code() {
        let error = DaloError::NotImplemented {
            command: "sync".to_owned(),
        };

        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
    }

    #[test]
    fn not_implemented_should_render_command_name() {
        let error = err::<()>(Err(DaloError::NotImplemented {
            command: "sync".to_owned(),
        }));

        assert_eq!(error.to_string(), "command `sync` is not implemented yet");
    }

    #[test]
    fn store_path_should_render_reason() {
        let error = err::<()>(Err(DaloError::StorePath {
            reason: "HOME is not set".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "could not resolve the dalo store path: HOME is not set"
        );
    }

    #[test]
    fn invalid_store_path_should_render_path_and_reason() {
        let error = err::<()>(Err(DaloError::InvalidStorePath {
            path: PathBuf::from("/tmp/store"),
            reason: "path is empty".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "invalid store path `/tmp/store`: path is empty"
        );
    }

    #[test]
    fn store_not_initialized_should_render_path() {
        let error = err::<()>(Err(DaloError::StoreNotInitialized {
            path: PathBuf::from("/tmp/store with $(shell)/it's"),
        }));

        assert_eq!(
            error.to_string(),
            "dalo store is not initialized at `/tmp/store with $(shell)/it's`; run `dalo --store '/tmp/store with $(shell)/it'\"'\"'s' init` first"
        );
    }

    #[test]
    fn unknown_target_should_render_target_id() {
        let error = err::<()>(Err(DaloError::UnknownTarget {
            target: "codex".to_owned(),
            hint: String::new(),
        }));

        assert_eq!(error.to_string(), "unknown target `codex`");
    }

    #[test]
    fn known_id_hints_should_suggest_only_one_nearby_match() {
        let target_hint = known_ids_hint(
            "targets",
            "cluade",
            vec![
                "claude".to_owned(),
                "codex".to_owned(),
                "generic".to_owned(),
                "hermes".to_owned(),
                "opencode".to_owned(),
                "openclaw".to_owned(),
            ],
            "dalo target detect",
        );
        assert!(target_hint.contains("did you mean `claude`?"));
        assert!(target_hint.contains("known targets:"));
        assert!(target_hint.contains("openclaw"));

        let ambiguous_hint = known_ids_hint(
            "sources",
            "teem",
            vec!["team".to_owned(), "term".to_owned()],
            "dalo source list",
        );
        assert!(!ambiguous_hint.contains("did you mean"));
    }

    #[test]
    fn target_path_required_should_render_target_id() {
        let error = err::<()>(Err(DaloError::TargetPathRequired {
            target: "generic".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "target `generic` requires an explicit path"
        );
    }

    #[test]
    fn source_already_exists_should_render_source_id() {
        let error = err::<()>(Err(DaloError::SourceAlreadyExists {
            source_id: "company".to_owned(),
        }));

        assert_eq!(error.to_string(), "source `company` already exists");
    }

    #[test]
    fn invalid_source_id_should_render_id_and_reason() {
        let error = err::<()>(Err(DaloError::InvalidSourceId {
            id: "../../evil".to_owned(),
            reason: "contains `/`".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "invalid source id `../../evil`: contains `/`"
        );
    }

    #[test]
    fn invalid_source_id_should_use_expected_failure_exit_code() {
        let error = DaloError::InvalidSourceId {
            id: "a/b".to_owned(),
            reason: "contains `/`".to_owned(),
        };

        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
    }

    #[test]
    fn unknown_source_should_render_source_id() {
        let error = err::<()>(Err(DaloError::UnknownSource {
            source_id: "company".to_owned(),
            hint: String::new(),
        }));

        assert_eq!(error.to_string(), "unknown source `company`");
    }

    #[test]
    fn dirty_source_should_render_source_id() {
        let error = err::<()>(Err(DaloError::DirtySource {
            source_id: "company".to_owned(),
            path: PathBuf::from("/tmp/store/sources/company/checkout"),
        }));

        assert_eq!(
            error.to_string(),
            "source `company` has local changes at `/tmp/store/sources/company/checkout`; inspect with `git -C '/tmp/store/sources/company/checkout' status`, then resolve or commit them before syncing"
        );
    }

    #[test]
    fn shell_quote_path_should_keep_metacharacters_in_one_literal_word() {
        assert_eq!(
            shell_quote_path(Path::new("/tmp/Jane's $(checkout); rm -rf nope")),
            "'/tmp/Jane'\"'\"'s $(checkout); rm -rf nope'"
        );
    }

    #[test]
    fn shell_quote_argument_should_preserve_safe_ids_and_quote_shell_syntax() {
        assert_eq!(shell_quote_argument("copy-editing"), "copy-editing");
        assert_eq!(
            shell_quote_argument("copy editing; $(touch nope) 'quoted'"),
            "'copy editing; $(touch nope) '\"'\"'quoted'\"'\"''"
        );
    }

    #[test]
    fn skill_not_found_should_render_selector() {
        let error = err::<()>(Err(DaloError::SkillNotFound {
            skill: "review".to_owned(),
            hint: String::new(),
        }));

        assert_eq!(error.to_string(), "skill `review` was not found");
    }

    #[test]
    fn instruction_pack_not_found_should_render_expected_path() {
        let error = err::<()>(Err(DaloError::InstructionPackNotFound {
            pack_id: "house-style".to_owned(),
            path: PathBuf::from("/tmp/store/local/instructions/house-style.md"),
            suggestion: None,
        }));

        assert_eq!(
            error.to_string(),
            "instruction pack `house-style` was not found; create `/tmp/store/local/instructions/house-style.md` before enabling it"
        );
    }

    #[test]
    fn source_instruction_pack_not_found_should_render_state_error_guidance() {
        let error = DaloError::source_instruction_pack_not_found(
            "company:enginering-defaults",
            "enginering-defaults",
            vec!["engineering-defaults".to_owned()],
        );

        assert!(matches!(error, DaloError::StateError { .. }));
        assert_eq!(
            error.to_string(),
            "instruction pack `company:enginering-defaults` was not found; did you mean `engineering-defaults`?; known instruction packs: engineering-defaults; add the pack to the source repository and sync"
        );
    }

    #[test]
    fn instruction_target_changed_should_render_unsafe_state() {
        let error = DaloError::InstructionTargetChanged {
            path: PathBuf::from("/tmp/AGENTS.md"),
        };

        assert_eq!(error.exit_code(), DaloExitCode::UnsafeState);
        assert_eq!(
            error.to_string(),
            "instruction target `/tmp/AGENTS.md` changed on disk; re-run the command"
        );
    }

    #[test]
    fn adoption_destination_exists_should_render_path() {
        let error = err::<()>(Err(DaloError::AdoptionDestinationExists {
            path: PathBuf::from("/tmp/local/review"),
        }));

        assert_eq!(
            error.to_string(),
            "local skill destination `/tmp/local/review` already exists; dalo will not overwrite it"
        );
    }

    #[test]
    fn store_locked_should_render_lock_path() {
        let error = err::<()>(Err(DaloError::StoreLocked {
            path: PathBuf::from("/tmp/store/.lock"),
        }));

        assert_eq!(
            error.to_string(),
            "another dalo operation is running (lock `/tmp/store/.lock`)"
        );
    }

    #[test]
    fn unsupported_schema_should_render_versions_and_use_expected_failure() {
        let error = DaloError::UnsupportedSchema {
            path: PathBuf::from("/tmp/store/state.toml"),
            version: 999,
            supported: 1,
        };

        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
        assert_eq!(
            error.to_string(),
            "unsupported schema version 999 in `/tmp/store/state.toml`; this dalo supports version 1; upgrade dalo"
        );
    }

    #[test]
    fn command_failed_should_render_program_and_status() {
        let error = err::<()>(Err(DaloError::CommandFailed {
            program: "git".to_owned(),
            args: "pull".to_owned(),
            cwd: Path::new("/tmp/checkout").into(),
            status: "exit status: 1".to_owned(),
            stderr: "boom".to_owned(),
            git_said_at: None,
        }));

        assert_eq!(
            error.to_string(),
            "command `git` failed with status exit status: 1: boom"
        );
    }

    #[test]
    fn command_failed_should_keep_the_public_fields_and_error_text() {
        let error = DaloError::CommandFailed {
            program: "git\u{1b}]0;program\u{7}".to_owned(),
            args: "clone".to_owned(),
            cwd: Path::new("/tmp/checkout").into(),
            status: "128".to_owned(),
            stderr:
                "Could not clone repository `team\u{7}`.\n\nGit said: fatal: \u{1b}[2Jbad\noutput"
                    .to_owned(),
            git_said_at: NonZeroU32::new(35),
        };

        assert_eq!(
            error.to_string(),
            "command `git\u{1b}]0;program\u{7}` failed with status 128: Could not clone repository `team\u{7}`.\n\nGit said: fatal: \u{1b}[2Jbad\noutput"
        );
        assert_eq!(
            serde_json::to_value(error.to_string()).expect("error message should serialize"),
            "command `git\u{1b}]0;program\u{7}` failed with status 128: Could not clone repository `team\u{7}`.\n\nGit said: fatal: \u{1b}[2Jbad\noutput"
        );
        assert_eq!(
            error.git_said_parts(),
            Some((
                "command `git\u{1b}]0;program\u{7}` failed with status 128: Could not clone repository `team\u{7}`.".to_owned(),
                "fatal: \u{1b}[2Jbad\noutput"
            ))
        );
    }

    #[test]
    fn command_failed_should_preserve_empty_stderr() {
        let error = DaloError::CommandFailed {
            program: "git".to_owned(),
            args: "clone".to_owned(),
            cwd: Path::new("/tmp/checkout").into(),
            status: "128".to_owned(),
            stderr: String::new(),
            git_said_at: None,
        };

        assert_eq!(error.to_string(), "command `git` failed with status 128: ");
    }

    #[test]
    fn expected_failure_exit_codes_should_cover_actionable_variants() {
        let cases = [
            DaloError::InvalidArgument {
                reason: "invalid value".to_owned(),
            },
            DaloError::NotImplemented {
                command: "sync".to_owned(),
            },
            DaloError::StoreNotInitialized {
                path: PathBuf::from("/tmp/store"),
            },
            DaloError::UnknownTarget {
                target: "codex".to_owned(),
                hint: String::new(),
            },
            DaloError::TargetPathRequired {
                target: "generic".to_owned(),
            },
            DaloError::SourceAlreadyExists {
                source_id: "company".to_owned(),
            },
            DaloError::SourceCheckoutExists {
                path: PathBuf::from("/tmp/store/sources/company/checkout"),
                reason: "move or remove it before retrying".to_owned(),
            },
            DaloError::TrackingSourceNotFastForward {
                source_id: "company".to_owned(),
                path: PathBuf::from("/tmp/store/sources/company/checkout"),
            },
            DaloError::UnknownSource {
                source_id: "company".to_owned(),
                hint: String::new(),
            },
            DaloError::SkillNotFound {
                skill: "review".to_owned(),
                hint: String::new(),
            },
            DaloError::InstructionPackNotFound {
                pack_id: "house-style".to_owned(),
                path: PathBuf::from("/tmp/store/local/instructions/house-style.md"),
                suggestion: None,
            },
            DaloError::AdoptionDestinationExists {
                path: PathBuf::from("/tmp/local/review"),
            },
            DaloError::UnsupportedSchema {
                path: PathBuf::from("/tmp/store/lock.toml"),
                version: 999,
                supported: 1,
            },
            DaloError::StateError {
                reason: "team manifest does not exist".to_owned(),
            },
            DaloError::CatalogNotFastForward {
                catalog_id: "company.marketing".to_owned(),
                upstream: "abc123".to_owned(),
                pinned: "def456".to_owned(),
            },
        ];

        assert!(
            cases
                .iter()
                .all(|error| error.exit_code() == DaloExitCode::ExpectedFailure)
        );
    }

    #[test]
    fn state_error_should_render_without_a_check_prefix() {
        let error = err::<()>(Err(DaloError::StateError {
            reason: "team manifest `/x/dalo.toml` does not exist".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "team manifest `/x/dalo.toml` does not exist"
        );
        assert!(!error.to_string().contains("check failed"));
        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
    }

    #[test]
    fn catalog_not_fast_forward_should_render_revisions() {
        let error = err::<()>(Err(DaloError::CatalogNotFastForward {
            catalog_id: "company.marketing".to_owned(),
            upstream: "abc123".to_owned(),
            pinned: "def456".to_owned(),
        }));

        assert_eq!(
            error.to_string(),
            "catalog `company.marketing` upstream revision abc123 is not a fast-forward from pinned revision def456"
        );
        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
    }

    #[test]
    fn unsafe_state_exit_codes_should_cover_blocking_variants() {
        let cases = [
            DaloError::DirtySource {
                source_id: "company".to_owned(),
                path: PathBuf::from("/tmp/store/sources/company/checkout"),
            },
            DaloError::StoreLocked {
                path: PathBuf::from("/tmp/store/.lock"),
            },
        ];

        assert!(
            cases
                .iter()
                .all(|error| error.exit_code() == DaloExitCode::UnsafeState)
        );
    }

    #[test]
    fn environment_problem_exit_codes_should_cover_dependency_variants() {
        let cases = [
            DaloError::StorePath {
                reason: "HOME is not set".to_owned(),
            },
            DaloError::InvalidStorePath {
                path: PathBuf::from("/tmp/store"),
                reason: "path is empty".to_owned(),
            },
            DaloError::CommandFailed {
                program: "git".to_owned(),
                args: "pull".to_owned(),
                cwd: Path::new("/tmp/checkout").into(),
                status: "exit status: 1".to_owned(),
                stderr: "boom".to_owned(),
                git_said_at: None,
            },
            DaloError::Io(io::Error::other("disk full")),
        ];

        assert!(
            cases
                .iter()
                .all(|error| error.exit_code() == DaloExitCode::EnvironmentProblem)
        );
    }

    #[test]
    fn mcp_errors_should_delegate_exit_class_and_detail_code() {
        let error = DaloError::from(crate::mcp::error::Error::Target(
            crate::mcp::error::TargetError::Unknown,
        ));
        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
        assert_eq!(error.detail_code(), Some("target_unknown"));
        let locked = DaloError::from(crate::mcp::error::Error::StoreLocked {
            path: PathBuf::from("/tmp/store/mcp/.lock"),
        });
        assert_eq!(locked.exit_code(), DaloExitCode::UnsafeState);
        assert_eq!(
            locked.to_string(),
            crate::mcp::error::Error::StoreLocked {
                path: PathBuf::from("/tmp/store/mcp/.lock"),
            }
            .to_string()
        );
    }

    #[test]
    fn core_errors_should_have_no_detail_code() {
        let error = DaloError::StoreLocked {
            path: PathBuf::from("/tmp/store/.lock"),
        };
        assert_eq!(error.detail_code(), None);
    }

    #[test]
    fn output_write_failures_should_use_expected_failure_exit_code() {
        let error = DaloError::OutputWrite(io::Error::from(io::ErrorKind::StorageFull));
        assert_eq!(error.exit_code(), DaloExitCode::ExpectedFailure);
    }

    #[test]
    fn io_at_should_preserve_operation_path_and_exit_code() {
        let result: DaloResult<()> = Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "permission denied",
        ))
        .io_context("read", "/tmp/store/approvals.toml");
        let error = result.unwrap_err();
        assert_eq!(error.exit_code(), DaloExitCode::EnvironmentProblem);
        assert!(
            error
                .to_string()
                .contains("could not read `/tmp/store/approvals.toml`"),
            "{error}"
        );
    }

    #[test]
    fn exit_code_should_convert_to_process_exit_code() {
        let code: ExitCode = DaloExitCode::UnsafeState.into();

        assert_eq!(code, ExitCode::from(3));
    }
}
