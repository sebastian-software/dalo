//! The Codex adapter: direct, format-preserving edits of
//! `$CODEX_HOME/config.toml` at user scope.
//!
//! Rendering (see `docs/reference.md`, "MCP adapters, named targets, and sync flags"):
//!
//! - stdio: `command`, `args` (omitted when empty); forwards go into
//!   `env_vars`, non-secret literals into the `env` sub-table; `cwd` comes
//!   from `harness.codex`.
//! - http: `url`; `bearer_env` becomes `bearer_token_env_var`, `header_env`
//!   becomes `env_http_headers`; OAuth's `client_id` goes to
//!   `oauth.client_id`, `scopes` to `scopes`, and `auth` is omitted (Codex's
//!   default). A machine-local credential binding becomes
//!   `http_headers_helper` (the shell-quoted command and arguments, a
//!   string) in place of `bearer_token_env_var` or `env_http_headers`
//!   ([`HEADERS_HELPER_KEY`]).
//! - `oauth.client_secret` is a harness-local preserved key: Codex has no
//!   environment form for it, so dalo mcp never writes, reads, hashes or shows
//!   it and keeps it on Update. A missing one is a manual step (`note` gap).
//!   `oauth.callback_url` and `oauth.callback_port` are preserved the same
//!   way. An Update keeps a preserved key only while it fits the new
//!   rendering (`document::preserved_key_fits`) and, for the client secret,
//!   while the entry's `url` and `oauth.client_id` stay the same
//!   (`document::preserved_key_drop`); otherwise it is removed and reported
//!   as a `note` gap naming the key.
//! - The allowed `harness.codex` keys are copied in, except default values
//!   (`enabled = true`, `required = false`, `disabled_tools = []`): Codex
//!   drops them when it re-saves its file, so dalo mcp never writes them.
//! - The tool approval policy (see [`policy`]): `default_tools_approval_mode`
//!   is a scalar of the entry table, an explicit `auto` included; `tools` is
//!   written as one `[mcp_servers.<name>.tools.<tool>]` header table per
//!   tool, sorted by name and after the other sub-tables, as Codex itself
//!   re-saves it (verified against Codex 0.166.0).
//! - A neutral `tool_policy` that reaches Codex is rendered as the native
//!   override keys it is equivalent to ([`policy::neutral_overrides`]), in
//!   the same order and form as those keys written by hand.

mod discover;
mod document;
mod import;
pub mod ownership;
pub mod policy;

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::discovery::file_mode;
use super::{
    ActualEntry, Adapter, AdapterTexts, ApplyContext, ApplyMode, ApplyResult, EntryResult, Gap,
    HarnessPlan, HarnessRead, Hooks, ImportGap, Imported, Intent, Journal, Location, LoginCall,
    LoginState, OverrideKey, OverrideType, PrivateRead, RawEntry, Rendered, Scope, ScopeRead,
    WriteKind,
};
use crate::mcp::binding::HeaderHelper;
use crate::mcp::config::Harness;
use crate::mcp::definition::{Auth, Definition, EnvValue, Transport};
use crate::mcp::error::{Error, Result};
use crate::mcp::store::{self, Environment, StoreWarning};
use crate::process::{Invocation, ProcessRunner, find_program};

pub use document::{ENTRY_HASH_TAG, PRESERVED_CLIENT_SECRET, canonical_entry, entry_hash};

/// The Codex versions this adapter was verified against in manual checks
/// with real installations, most recently 0.166.0 in the internal test
/// (2026-11-02).
pub const VERIFIED_VERSIONS: &[&str] = &["codex-cli 0.165.0", "codex-cli 0.166.0"];

/// The program name of the Codex CLI, looked up on `PATH`.
pub const PROGRAM: &str = "codex";

/// The allowed `harness.codex` override keys, in writing order.
///
/// `cwd` is stdio-only: Codex refuses to load a configuration with `cwd` on
/// a streamable HTTP entry. `enabled_tools = []` is rejected because Codex
/// drops an empty `enabled_tools` when it re-saves its file, which turns
/// "allow no tool" into "allow every tool".
pub const OVERRIDE_KEYS: &[OverrideKey] = &[
    OverrideKey {
        key: "cwd",
        kind: OverrideType::AbsolutePath,
        stdio_only: true,
    },
    OverrideKey {
        key: "enabled",
        kind: OverrideType::Boolean,
        stdio_only: false,
    },
    OverrideKey {
        key: "required",
        kind: OverrideType::Boolean,
        stdio_only: false,
    },
    OverrideKey {
        key: "startup_timeout_sec",
        kind: OverrideType::Seconds,
        stdio_only: false,
    },
    OverrideKey {
        key: "tool_timeout_sec",
        kind: OverrideType::Seconds,
        stdio_only: false,
    },
    OverrideKey {
        key: "enabled_tools",
        kind: OverrideType::NonEmptyStringArray,
        stdio_only: false,
    },
    OverrideKey {
        key: "disabled_tools",
        kind: OverrideType::StringArray,
        stdio_only: false,
    },
    OverrideKey {
        key: policy::DEFAULT_MODE_KEY,
        kind: OverrideType::ApprovalMode,
        stdio_only: false,
    },
    OverrideKey {
        key: policy::TOOLS_KEY,
        kind: OverrideType::ToolPolicies,
        stdio_only: false,
    },
];

/// Codex keys deliberately excluded from the override allow-list for
/// security reasons: `http_headers_helper` (it runs a local command) and
/// `experimental_environment`.
pub const EXCLUDED_OVERRIDE_KEYS: &[&str] = &["http_headers_helper", "experimental_environment"];

/// The native header helper key Dalo writes for a machine-local credential
/// binding ([`crate::mcp::binding`], ADR 0015), never from a definition.
/// Verified with codex-cli 0.177.4 (2026-12-14): the value must be a string
/// (an array makes Codex refuse to load its whole configuration); Codex runs
/// it as a shell string once per connection, with no stdin and no extra
/// environment, and expects one JSON object of string headers on stdout. It
/// gives the helper a fixed 10 s that `startup_timeout_sec` does not cover; a
/// failed or slow helper makes it skip the server. A static or env
/// `Authorization` silently wins over the helper, so a bound entry keeps
/// neither.
pub const HEADERS_HELPER_KEY: &str = "http_headers_helper";

/// The Codex adapter's report texts.
pub const TEXTS: AdapterTexts = AdapterTexts {
    unsupported_root: "`mcp_servers` is an inline table or uses dotted keys; dalo mcp does not edit it",
    unsupported_entry: "written in an inline or dotted style dalo mcp does not edit; restore the standard table",
    relocated_leftover: "the formerly managed tables",
    location_variable: "CODEX_HOME",
};

/// The Codex adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodexAdapter;

/// Why a harness file cannot be read as a regular file.
enum ReadProblem {
    NotRegular,
    Io(std::io::Error),
}

/// The permission bits and the owner of a file.
#[derive(Debug, Clone, Copy, Default)]
struct FileMeta {
    mode: Option<u32>,
    owner: Option<(u32, u32)>,
}

/// Reads a file without following a final symlink and without blocking on a
/// FIFO; it must be a regular file. Returns the bytes, the mode and the
/// owner. The file is opened for reading only.
fn read_regular(path: &Path) -> std::result::Result<(Vec<u8>, FileMeta), ReadProblem> {
    let mut options = OpenOptions::new();
    options.read(true);
    store::no_follow(&mut options, true);
    let mut file = options.open(path).map_err(|error| {
        if fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_file()) {
            ReadProblem::NotRegular
        } else {
            ReadProblem::Io(error)
        }
    })?;
    let metadata = file.metadata().map_err(ReadProblem::Io)?;
    if !metadata.is_file() {
        return Err(ReadProblem::NotRegular);
    }
    let cap = super::MAX_HARNESS_FILE_BYTES;
    let mut bytes = Vec::new();
    (&mut file)
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(ReadProblem::Io)?;
    if bytes.len() as u64 > cap {
        return Err(ReadProblem::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file exceeds maximum supported size",
        )));
    }
    Ok((
        bytes,
        FileMeta {
            mode: file_mode(&metadata),
            owner: owner_of(&metadata),
        },
    ))
}

fn owner_of(metadata: &fs::Metadata) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.uid(), metadata.gid()))
}

/// Whether an atomic replace would change the file's owner or group: the
/// temporary file, created by this process, has the process's owner and
/// group (std has no `getuid`, so the temp file stands in for it).
fn owner_changes(original: Option<(u32, u32)>, temp: &Path) -> bool {
    let Some(original) = original else {
        return false;
    };
    fs::metadata(temp)
        .ok()
        .and_then(|metadata| owner_of(&metadata))
        .is_some_and(|current| current != original)
}

fn invalid(path: &Path, reason: &'static str, position: Option<(usize, usize)>) -> Error {
    Error::HarnessConfigInvalid {
        path: path.to_path_buf(),
        reason,
        position,
    }
}

/// Reads and parses the target of the config file.
fn read_target(file: &Path, target: &Path) -> Result<(String, FileMeta, document::Parsed)> {
    let (bytes, meta) = read_regular(target).map_err(|problem| match problem {
        ReadProblem::NotRegular => invalid(file, "not a regular file", None),
        ReadProblem::Io(error) => Error::io("read", file, &error),
    })?;
    let text = String::from_utf8(bytes).map_err(|_| invalid(file, "not UTF-8", None))?;
    let parsed = document::parse(&text)
        .map_err(|position| invalid(file, "not valid TOML", Some(position)))?;
    Ok((text, meta, parsed))
}

/// Whether a spliced document keeps everything the plan does not touch:
/// the root stays editable, every entry outside the plan keeps its hash,
/// and every planned entry is present exactly unless it is removed. A
/// failure means the splice itself is wrong, so nothing may be written.
fn splice_keeps_the_rest(
    original: &document::Parsed,
    updated: &document::Parsed,
    plan: &HarnessPlan,
) -> bool {
    let planned = |name: &str| plan.ops.iter().find(|op| op.name == name);
    let untouched = original
        .entries
        .iter()
        .filter(|(name, _)| planned(name).is_none())
        .all(|(name, entry)| {
            updated
                .entries
                .get(name)
                .is_some_and(|after| after.hash == entry.hash)
        });
    let no_strangers = updated.entries.keys().all(|name| {
        original.entries.contains_key(name)
            || planned(name).is_some_and(|op| op.kind == WriteKind::Add)
    });
    let ops = plan
        .ops
        .iter()
        .all(|op| (op.kind == WriteKind::Remove) != updated.entries.contains_key(&op.name));
    updated.root_supported && untouched && no_strangers && ops
}

/// Maps a `codex mcp list --json` `auth_status` value.
fn login_state_of(status: &str) -> LoginState {
    match status {
        "o_auth" | "oauth" | "logged_in" => LoginState::LoggedIn,
        "not_logged_in" => LoginState::NeedsLogin,
        "unsupported" | "bearer_token" => LoginState::NotApplicable,
        _ => LoginState::Unknown,
    }
}

/// Parses `codex mcp list --json`: an array of `{name, auth_status, ...}`.
fn parse_listing(stdout: &[u8]) -> Option<BTreeMap<String, LoginState>> {
    let listing: Vec<Value> = serde_json::from_slice(stdout).ok()?;
    Some(
        listing
            .iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?;
                let status = item
                    .get("auth_status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                Some((name.to_owned(), login_state_of(status)))
            })
            .collect(),
    )
}

/// Whether Codex loads no project configuration when it runs in `dir`: an
/// absolute directory without a `.codex/config.toml` in it or in any
/// ancestor up to its project root (the nearest ancestor with `.git`, or
/// `dir` itself). Codex 0.165.0 loads every such file from a trusted project
/// root down to its working directory.
fn is_neutral(dir: &Path) -> bool {
    if !dir.is_absolute() || !dir.is_dir() {
        return false;
    }
    let root = super::repository_root(dir);
    super::ancestors_lack_marker(dir, Some(&root), Path::new(".codex/config.toml"))
}

/// A neutral working directory for `codex`: `preferred` (the store root)
/// when it is neutral, otherwise a fresh temporary directory, kept alive by
/// the returned guard. `None` when not even that is neutral.
fn neutral_dir(preferred: Option<&Path>) -> Option<(PathBuf, Option<tempfile::TempDir>)> {
    if let Some(dir) = preferred.filter(|dir| is_neutral(dir)) {
        return Some((dir.to_path_buf(), None));
    }
    let temp = tempfile::Builder::new()
        .prefix("dalo-mcp-")
        .tempdir()
        .ok()?;
    let path = temp.path().to_path_buf();
    is_neutral(&path).then_some((path, Some(temp)))
}

impl CodexAdapter {
    /// Reads the user configuration: the [`HarnessRead`] for planning and
    /// the parsed entries with their values, from one read of the file.
    fn read_document(
        location: &Location,
    ) -> Result<(HarnessRead, BTreeMap<String, document::ParsedEntry>)> {
        let mut read = HarnessRead {
            location: location.clone(),
            entries: BTreeMap::new(),
            root_supported: true,
            private: PrivateRead::default(),
            shadowed: BTreeMap::new(),
        };
        if !location.file_exists {
            return Ok((read, BTreeMap::new()));
        }
        let file = &location.file;
        // A symlinked config is resolved to its target first; the link
        // itself is kept.
        let target = fs::canonicalize(file).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                invalid(file, "not a regular file", None)
            } else {
                Error::io("resolve", file, &error)
            }
        })?;
        let (text, meta, parsed) = read_target(file, &target)?;
        read.root_supported = parsed.root_supported;
        read.entries = parsed
            .entries
            .iter()
            .map(|(name, entry)| {
                (
                    name.clone(),
                    ActualEntry {
                        hash: entry.hash.clone(),
                        supported_style: entry.region.is_some(),
                        preserved: entry.preserved.clone(),
                        value: Some(entry.value.clone()),
                    },
                )
            })
            .collect();
        read.private = PrivateRead {
            target: Some(target),
            bytes: text.into_bytes(),
            mode: meta.mode,
            owner: meta.owner,
        };
        Ok((read, parsed.entries))
    }

    fn render_entry(
        definition: &Definition,
        helper: Option<&HeaderHelper>,
    ) -> (Vec<(String, Value)>, Vec<Gap>) {
        let mut entry: Vec<(String, Value)> = Vec::new();
        let mut tables: Vec<(String, Value)> = Vec::new();
        let mut gaps = Vec::new();
        match &definition.transport {
            Transport::Stdio { command, args, env } => {
                entry.push(("command".to_owned(), json!(command)));
                if !args.is_empty() {
                    entry.push(("args".to_owned(), json!(args)));
                }
                let forwards: Vec<&String> = env
                    .iter()
                    .filter(|(_, value)| matches!(value, EnvValue::Forward))
                    .map(|(name, _)| name)
                    .collect();
                if !forwards.is_empty() {
                    entry.push(("env_vars".to_owned(), json!(forwards)));
                }
                let literals: Map<String, Value> = env
                    .iter()
                    .filter_map(|(name, value)| match value {
                        EnvValue::Literal(literal) => Some((name.clone(), json!(literal))),
                        EnvValue::Forward => None,
                    })
                    .collect();
                if !literals.is_empty() {
                    tables.push(("env".to_owned(), Value::Object(literals)));
                }
            }
            Transport::Http { url, auth, .. } => {
                entry.push(("url".to_owned(), json!(url)));
                // A bound entry carries only the helper: Codex lets a static
                // or env `Authorization` win over it silently, so neither
                // `bearer_token_env_var` nor `env_http_headers` is written.
                // OAuth is never bound (sync blocks it first).
                let helper = helper.filter(|_| !matches!(auth, Auth::OAuth { .. }));
                if let Some(helper) = helper {
                    entry.push((HEADERS_HELPER_KEY.to_owned(), json!(helper.shell_command())));
                } else {
                    match auth {
                    Auth::OAuth {
                        client_id,
                        scopes,
                        client_secret_env,
                    } => {
                        if !scopes.is_empty() {
                            entry.push(("scopes".to_owned(), json!(scopes)));
                        }
                        if let Some(client_id) = client_id {
                            tables.push(("oauth".to_owned(), json!({ "client_id": client_id })));
                        }
                        if client_secret_env.is_some() {
                            gaps.push(Gap {
                                unless_present: Some(PRESERVED_CLIENT_SECRET),
                                ..Gap::note(
                                    "auth.client_secret_env",
                                    format!(
                                        "manual step: Codex has no environment form for the \
                                         client secret; enter it once as `oauth.client_secret` \
                                         in the `mcp_servers.{}` table",
                                        definition.name
                                    ),
                                )
                            });
                        }
                    }
                    Auth::BearerEnv {
                        var,
                        oauth_supported,
                    } => {
                        entry.push(("bearer_token_env_var".to_owned(), json!(var)));
                        if *oauth_supported {
                            gaps.push(Gap::note(
                                "auth.oauth_supported",
                                "Codex ignores `oauth_supported`; it sends the bearer token",
                            ));
                        }
                    }
                    Auth::HeaderEnv { header, var } => {
                        let mut headers = Map::new();
                        headers.insert(header.clone(), json!(var));
                        tables.push(("env_http_headers".to_owned(), Value::Object(headers)));
                    }
                    Auth::None => gaps.push(Gap::note(
                        "auth",
                        "Codex has no explicit no-auth setting; it falls back to OAuth discovery",
                    )),
                }
                }
            }
        }
        // A neutral `tool_policy` goes through the native override path
        // (`policy::rendered_overrides`), so it renders byte-identically.
        if let Some(overrides) = policy::rendered_overrides(definition) {
            for key in OVERRIDE_KEYS {
                if let Some(value) = overrides.get(key.key)
                    && !document::is_default(key.key, value)
                {
                    // The tool tables follow every other sub-table.
                    if key.key == policy::TOOLS_KEY {
                        tables.push((key.key.to_owned(), value.clone()));
                    } else {
                        entry.push((key.key.to_owned(), value.clone()));
                    }
                }
            }
        }
        entry.extend(tables);
        gaps.extend(super::tool_policy_gaps(Harness::Codex, definition));
        (entry, gaps)
    }
}

/// The `disabled_tools` a neutral `deny` renders for a definition under
/// managed policy ownership (see [`Rendered::neutral_denies`]).
fn neutral_denies(definition: &Definition) -> Vec<String> {
    let Some(neutral) = &definition.tool_policy else {
        return Vec::new();
    };
    if ownership::PolicyOwnership::of(definition) == ownership::PolicyOwnership::Local {
        return Vec::new();
    }
    policy::neutral_overrides(neutral)
        .get(policy::DISABLED_TOOLS_KEY)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.as_str().map(str::to_owned))
        .collect()
}

impl Adapter for CodexAdapter {
    fn harness(&self) -> Harness {
        Harness::Codex
    }

    fn apply_mode(&self) -> ApplyMode {
        ApplyMode::DirectEdit
    }

    fn write_scopes(&self) -> &'static [Scope] {
        &[Scope::User]
    }

    fn hashes_comparable(&self) -> bool {
        true
    }

    fn override_keys(&self) -> &'static [OverrideKey] {
        OVERRIDE_KEYS
    }

    fn excluded_override_keys(&self) -> &'static [&'static str] {
        EXCLUDED_OVERRIDE_KEYS
    }

    fn foreign_security_keys(&self) -> &'static [(Harness, &'static str)] {
        // No `harness.claude` key is security-relevant for Codex: the Claude
        // Code allow-list holds only `timeout` and `oauth_callback_port`.
        &[]
    }

    fn reserved_names(&self) -> &'static [&'static str] {
        &[]
    }

    fn verified_versions(&self) -> &'static [&'static str] {
        VERIFIED_VERSIONS
    }

    fn program(&self) -> &'static str {
        PROGRAM
    }

    fn texts(&self) -> &'static AdapterTexts {
        &TEXTS
    }

    fn locate(&self, env: &Environment, scope: Scope) -> Result<Location> {
        let file = env.codex_home()?.join("config.toml");
        // The write state stores the path as text; it is never stored lossily.
        if file.to_str().is_none() {
            return Err(Error::HarnessPathNotUtf8 {
                harness: Harness::Codex.as_str(),
            });
        }
        Ok(Location {
            scope,
            file_exists: fs::symlink_metadata(&file).is_ok(),
            binary_found: find_program(env.path.as_deref(), PROGRAM.as_ref()).is_some(),
            file,
        })
    }

    fn read(&self, location: &Location) -> Result<HarnessRead> {
        Self::read_document(location).map(|(read, _)| read)
    }

    fn discover(&self, env: &Environment, repo_root: &Path) -> Vec<ScopeRead> {
        discover::discover(self, env, repo_root)
    }

    fn import(
        &self,
        read: &ScopeRead,
        name: &str,
    ) -> std::result::Result<Imported, Vec<ImportGap>> {
        import::import(read, name)
    }

    fn dropped_preserved(
        &self,
        rendered: &Rendered,
        actual: &ActualEntry,
    ) -> Vec<(&'static str, &'static str)> {
        let existing = actual.value.as_ref().map(RawEntry::value);
        actual
            .preserved
            .iter()
            .filter_map(|key| {
                document::preserved_key_drop(key, &rendered.entry, existing)
                    .map(|why| (*key, why.reason()))
            })
            .collect()
    }

    fn canonical_entry(&self, value: &Value) -> Value {
        canonical_entry(value)
    }

    fn entry_hash(&self, value: &Value) -> String {
        entry_hash(value)
    }

    fn normalized_entry(&self, raw: &RawEntry, imported: &Imported) -> Value {
        import::normalized(raw.value(), imported)
    }

    fn headers_helper_key(&self) -> Option<&'static str> {
        Some(HEADERS_HELPER_KEY)
    }

    fn native_helper_keys(&self) -> &'static [&'static str] {
        &[HEADERS_HELPER_KEY]
    }

    fn render(&self, definition: &Definition, helper: Option<&HeaderHelper>) -> Rendered {
        let (entry, gaps) = Self::render_entry(definition, helper);
        let object: Map<String, Value> = entry.iter().cloned().collect();
        Rendered {
            local_policy: (ownership::PolicyOwnership::of(definition)
                == ownership::PolicyOwnership::Local)
                .then_some(ownership::LocalPolicyWrite::Connection),
            sent_hash: if ownership::PolicyOwnership::of(definition)
                == ownership::PolicyOwnership::Local
            {
                ownership::connection_hash(&Value::Object(object)).unwrap_or_default()
            } else {
                entry_hash(&Value::Object(object))
            },
            entry,
            gaps,
            // Codex has no environment form for the client secret.
            secret_env: None,
            neutral_denies: neutral_denies(definition),
        }
    }

    fn apply(
        &self,
        _ctx: &ApplyContext<'_>,
        read: &HarnessRead,
        plan: &HarnessPlan,
        journal: &mut dyn Journal,
        hooks: &Hooks<'_>,
    ) -> Result<ApplyResult> {
        let file = &read.location.file;
        let original = String::from_utf8(read.private.bytes.clone())
            .map_err(|_| invalid(file, "not UTF-8", None))?;
        let parsed = document::parse(&original)
            .map_err(|position| invalid(file, "not valid TOML", Some(position)))?;
        let mut edits = Vec::new();
        for op in &plan.ops {
            if op.rendered.as_ref().is_some_and(|rendered| {
                rendered.local_policy == Some(ownership::LocalPolicyWrite::Disable)
            }) {
                let text = document::disabled_entry(&original, &parsed, &op.name)
                    .ok_or_else(|| Error::HarnessEditFailed { path: file.clone() })?;
                edits.push((op.name.clone(), document::Edit::Replace(text)));
                continue;
            }
            let edit = match (op.kind, &op.rendered) {
                (WriteKind::Remove, _) => document::Edit::Remove,
                (kind, Some(rendered)) => {
                    // Only preserved keys that still fit the new rendering
                    // are carried over; `dropped_preserved` reports the rest.
                    let preserved = if kind == WriteKind::Update {
                        let existing = parsed
                            .entries
                            .get(&op.name)
                            .map(|entry| entry.value.value());
                        document::preserved_values(&original, &op.name)
                            .into_iter()
                            .filter(|(key, _)| {
                                document::preserved_key_drop(key, &rendered.entry, existing)
                                    .is_none()
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let local_entry;
                    let fields = if rendered.local_policy.is_some() && kind == WriteKind::Update {
                        let native = parsed
                            .entries
                            .get(&op.name)
                            .ok_or_else(|| Error::HarnessEditFailed { path: file.clone() })?;
                        let merged = ownership::with_local_policy(
                            crate::mcp::adapter::rendered_value(rendered),
                            native.value.value(),
                        )
                        .ok_or_else(|| Error::HarnessEditFailed { path: file.clone() })?;
                        local_entry = merged
                            .as_object()
                            .into_iter()
                            .flatten()
                            .map(|(key, value)| (key.clone(), value.clone()))
                            .collect::<Vec<_>>();
                        &local_entry
                    } else {
                        &rendered.entry
                    };
                    let text = document::entry_text(&op.name, fields, preserved, parsed.eol);
                    if kind == WriteKind::Add {
                        document::Edit::Add(text)
                    } else {
                        document::Edit::Replace(text)
                    }
                }
                (_, None) => continue,
            };
            edits.push((op.name.clone(), edit));
        }
        let mut updated = document::apply_edits(&original, &parsed, &edits);
        if let Some(hook) = hooks.after_splice {
            updated = hook(&updated);
        }
        // Nothing has been written yet: a splice that does not parse, or that
        // changes anything outside the plan, aborts before the journal.
        let not_spliced = || Error::HarnessEditFailed { path: file.clone() };
        let expected = document::parse(&updated).map_err(|_| not_spliced())?;
        if !splice_keeps_the_rest(&parsed, &expected, plan) {
            return Err(not_spliced());
        }
        let mut intents = Vec::new();
        for op in &plan.ops {
            let expected_readback = if op
                .rendered
                .as_ref()
                .is_some_and(|rendered| rendered.local_policy.is_some())
            {
                let entry = expected.entries.get(&op.name).ok_or_else(not_spliced)?;
                Some(ownership::connection_hash(entry.value.value()).ok_or_else(not_spliced)?)
            } else {
                expected
                    .entries
                    .get(&op.name)
                    .map(|entry| entry.hash.clone())
            };
            intents.push(Intent {
                name: op.name.clone(),
                kind: op.kind,
                expected_readback,
            });
        }
        journal.intend(&intents)?;

        let mut result = ApplyResult::default();
        let target = match &read.private.target {
            Some(target) => target.clone(),
            None => {
                // The binary is present but the file is missing: create it
                // (and its directory with mode 0700).
                if let Some(parent) = file.parent()
                    && fs::symlink_metadata(parent).is_err()
                {
                    store::create_dir_all(parent, &mut Vec::new())?;
                }
                result.created = true;
                file.clone()
            }
        };
        let mut owner_changed = false;
        let recheck = |temp: &Path| -> Result<()> {
            owner_changed = owner_changes(read.private.owner, temp);
            if let Some(hook) = hooks.before_persist {
                hook()?;
            }
            let changed = || Error::HarnessFileChanged { path: file.clone() };
            match &read.private.target {
                Some(target) => {
                    if fs::canonicalize(file).ok().as_ref() != Some(target) {
                        return Err(changed());
                    }
                    match read_regular(target) {
                        Ok((bytes, _)) if bytes == read.private.bytes => Ok(()),
                        _ => Err(changed()),
                    }
                }
                None if fs::symlink_metadata(file).is_ok() => Err(changed()),
                None => Ok(()),
            }
        };
        let warning = if read.private.target.is_some() {
            store::write_atomic_file(&target, updated.as_bytes(), read.private.mode, recheck)?
        } else {
            // A new file is persisted without replacing anything: a file that
            // appears after the re-check is kept and reported as a change.
            store::write_atomic_new_file(&target, updated.as_bytes(), read.private.mode, recheck)
                .map_err(|error| match error {
                    Error::Io {
                        kind: std::io::ErrorKind::AlreadyExists,
                        ..
                    } => Error::HarnessFileChanged { path: file.clone() },
                    other => other,
                })?
        };
        if owner_changed {
            result
                .warnings
                .push(StoreWarning::OwnerNotKept { path: file.clone() });
        }
        result.warnings.extend(warning);
        if let Some(hook) = hooks.after_persist {
            hook()?;
        }
        let verified = read_target(file, &target).ok().map(|(text, _, actual)| {
            let entries =
                plan.ops
                    .iter()
                    .map(|op| {
                        let readback = actual.entries.get(&op.name).map(|e| e.hash.clone());
                        let wanted = expected.entries.get(&op.name).map(|e| e.hash.clone());
                        (readback == wanted).then(|| {
                            let readback = if op
                                .rendered
                                .as_ref()
                                .is_some_and(|rendered| rendered.local_policy.is_some())
                            {
                                actual.entries.get(&op.name).and_then(|entry| {
                                    ownership::connection_hash(entry.value.value())
                                })
                            } else {
                                readback
                            };
                            EntryResult::applied(&op.name, readback)
                        })
                    })
                    .collect::<Option<Vec<_>>>();
            (text, entries)
        });
        match verified {
            Some((_, Some(entries))) if !hooks.force_verify_failure => {
                result.entries = entries;
                Ok(result)
            }
            other => {
                // Restore only when the file still holds what dalo mcp wrote.
                let ours = other.is_some_and(|(text, _)| text == updated);
                let restored = ours && restore(&target, read).is_ok();
                Err(Error::HarnessVerifyFailed {
                    path: file.clone(),
                    restored: Some(restored),
                })
            }
        }
    }

    fn login_state(
        &self,
        env: &Environment,
        runner: &ProcessRunner,
        names: &[String],
    ) -> BTreeMap<String, LoginState> {
        let unknown = || {
            names
                .iter()
                .map(|name| (name.clone(), LoginState::Unknown))
                .collect()
        };
        let Some(program) = find_program(env.path.as_deref(), PROGRAM.as_ref()) else {
            return unknown();
        };
        let Ok(codex_home) = env.codex_home() else {
            return unknown();
        };
        // From a neutral directory, so no project configuration of dalo-mcp's
        // own working directory is listed or trusted.
        let store = env.store_root(None).ok();
        let Some((cwd, _temp)) = neutral_dir(store.as_deref()) else {
            return unknown();
        };
        let invocation = Invocation::new(program)
            .args(["mcp", "list", "--json"])
            .current_dir(cwd)
            .env("CODEX_HOME", codex_home);
        let listing = match runner.run(&invocation, env.path.as_deref()) {
            Ok(output) if output.success() && !output.truncated => parse_listing(&output.stdout),
            _ => None,
        };
        let Some(listing) = listing else {
            return unknown();
        };
        names
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    listing.get(name).copied().unwrap_or(LoginState::Unknown),
                )
            })
            .collect()
    }

    fn login_entries(&self, env: &Environment) -> Result<Option<BTreeMap<String, bool>>> {
        let read = self.read(&self.locate(env, Scope::User)?)?;
        Ok(Some(
            read.entries
                .into_iter()
                .map(|(name, entry)| {
                    let oauth = entry.value.is_some_and(|value| uses_oauth(value.value()));
                    (name, oauth)
                })
                .collect(),
        ))
    }

    fn login_call(&self, env: &Environment, name: &str) -> Result<Option<LoginCall>> {
        let program = find_program(env.path.as_deref(), PROGRAM.as_ref()).ok_or(
            Error::HarnessCliNotFound {
                harness: Harness::Codex.as_str(),
                program: PROGRAM,
            },
        )?;
        let (cwd, neutral) = neutral_dir(None).ok_or_else(|| Error::HarnessNoNeutralDir {
            harness: Harness::Codex.as_str(),
            program: PROGRAM,
            path: std::env::temp_dir(),
        })?;
        Ok(Some(LoginCall {
            invocation: Invocation::new(program)
                .args(["mcp", "login", "--no-browser", "--", name])
                .current_dir(cwd)
                .env("CODEX_HOME", env.codex_home()?),
            neutral,
        }))
    }
}

/// Whether an entry can log in through OAuth: a remote entry that sends no
/// static credential. Other static headers do not rule a login out.
fn uses_oauth(entry: &Value) -> bool {
    let authorization = ["http_headers", "env_http_headers"].iter().any(|key| {
        entry
            .get(key)
            .and_then(Value::as_object)
            .is_some_and(|headers| {
                headers
                    .keys()
                    .any(|name| name.eq_ignore_ascii_case("authorization"))
            })
    });
    entry.get("url").is_some_and(Value::is_string)
        && entry.get("bearer_token_env_var").is_none()
        && entry.get(HEADERS_HELPER_KEY).is_none()
        && !authorization
}

/// Restores the original bytes atomically, or removes a file dalo mcp created.
fn restore(target: &Path, read: &HarnessRead) -> Result<()> {
    if read.private.target.is_some() {
        store::write_atomic_file(target, &read.private.bytes, read.private.mode, |_| Ok(()))
            .map(|_| ())
    } else {
        fs::remove_file(target).map_err(|error| Error::io("remove", target, &error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::adapter::WriteOp;

    fn op(name: &str, kind: WriteKind) -> WriteOp {
        WriteOp {
            name: name.to_owned(),
            kind,
            rendered: None,
            rollback: false,
        }
    }

    #[test]
    fn a_splice_should_keep_everything_outside_the_plan() {
        let original =
            document::parse("[mcp_servers.a]\ncommand = \"a\"\n[mcp_servers.b]\ncommand = \"b\"\n")
                .unwrap();
        let plan = HarnessPlan {
            ops: vec![op("a", WriteKind::Update), op("n", WriteKind::Add)],
        };
        let good = document::parse(
            "[mcp_servers.a]\ncommand = \"x\"\n[mcp_servers.b]\ncommand = \"b\"\n\
             [mcp_servers.n]\ncommand = \"n\"\n",
        )
        .unwrap();
        assert!(splice_keeps_the_rest(&original, &good, &plan));
        for bad in [
            // A foreign entry changed.
            "[mcp_servers.a]\ncommand = \"x\"\n[mcp_servers.b]\ncommand = \"c\"\n[mcp_servers.n]\ncommand = \"n\"\n",
            // A foreign entry vanished.
            "[mcp_servers.a]\ncommand = \"x\"\n[mcp_servers.n]\ncommand = \"n\"\n",
            // A planned Add is missing.
            "[mcp_servers.a]\ncommand = \"x\"\n[mcp_servers.b]\ncommand = \"b\"\n",
            // An entry nobody planned appeared.
            "[mcp_servers.a]\ncommand = \"x\"\n[mcp_servers.b]\ncommand = \"b\"\n[mcp_servers.n]\ncommand = \"n\"\n[mcp_servers.z]\ncommand = \"z\"\n",
            // The root is no longer editable.
            "mcp_servers = { a = { command = \"x\" } }\n",
        ] {
            let updated = document::parse(bad).unwrap();
            assert!(!splice_keeps_the_rest(&original, &updated, &plan), "{bad}");
        }
        let remove = HarnessPlan {
            ops: vec![op("a", WriteKind::Remove)],
        };
        let removed = document::parse("[mcp_servers.b]\ncommand = \"b\"\n").unwrap();
        assert!(splice_keeps_the_rest(&original, &removed, &remove));
        assert!(!splice_keeps_the_rest(&original, &original, &remove));
    }

    #[test]
    fn an_owner_change_should_be_detected_against_the_temp_file() {
        let temp = tempfile::NamedTempFile::new().unwrap();
        let own = owner_of(&fs::metadata(temp.path()).unwrap()).unwrap();
        assert!(!owner_changes(Some(own), temp.path()));
        assert!(owner_changes(
            Some((own.0.wrapping_add(1), own.1)),
            temp.path()
        ));
        assert!(owner_changes(
            Some((own.0, own.1.wrapping_add(1))),
            temp.path()
        ));
        assert!(!owner_changes(None, temp.path()));
        assert!(!owner_changes(
            Some(own),
            Path::new("/nonexistent/dalo-mcp")
        ));
        let warning = StoreWarning::OwnerNotKept {
            path: "/c/config.toml".into(),
        };
        assert!(
            warning
                .to_string()
                .contains("owned by another user or group")
        );
    }

    #[test]
    fn codex_login_should_identify_oauth_capable_entries() {
        for (entry, expected) in [
            (json!({"url": "u"}), true),
            (json!({"url": "u", "http_headers": {"X-Org": "a"}}), true),
            (json!({"url": "u", "bearer_token_env_var": "T"}), false),
            (
                json!({"url": "u", "http_headers": {"authorization": "x"}}),
                false,
            ),
            (
                json!({"url": "u", "env_http_headers": {"Authorization": "T"}}),
                false,
            ),
            (json!({"command": "x"}), false),
            (json!({"url": "u", "http_headers_helper": "/opt/h"}), false),
        ] {
            assert_eq!(uses_oauth(&entry), expected, "{entry}");
        }
    }

    #[test]
    fn bound_rendering_should_write_only_the_helper_string() {
        let helper = crate::mcp::binding::HeaderHelper {
            command: "/opt/helper".to_owned(),
            args: vec!["$alias".to_owned()],
        };
        let parse = |auth: &str| {
            crate::mcp::definition::parse_definition(
                &format!(
                    "name = \"s\"\n[transport]\ntype = \"http\"\nurl = \"https://x.test/mcp\"\n{auth}\
                     [harness.codex]\ntool_timeout_sec = 5\n"
                ),
                "s",
            )
            .unwrap()
        };
        for auth in [
            "[auth]\ntype = \"bearer_env\"\nvar = \"T\"\n",
            "[auth]\ntype = \"header_env\"\nheader = \"Authorization\"\nvar = \"T\"\n",
            "[auth]\ntype = \"none\"\n",
        ] {
            let definition = parse(auth);
            let (bound, text) = {
                let rendered = CodexAdapter.render(&definition, Some(&helper));
                let text = document::entry_text("s", &rendered.entry, Vec::new(), "\n");
                (rendered, text)
            };
            assert_eq!(
                text,
                "[mcp_servers.s]\nurl = \"https://x.test/mcp\"\n\
                 http_headers_helper = \"/opt/helper '$alias'\"\ntool_timeout_sec = 5\n",
                "{auth}"
            );
            assert!(bound.gaps.is_empty(), "{auth}");
            assert!(!text.contains("bearer_token_env_var") && !text.contains("env_http_headers"));
            let parsed = document::parse(&text).unwrap();
            assert_eq!(parsed.entries["s"].hash, bound.sent_hash, "{auth}");
            assert!(!document::preserved_key_fits(
                "oauth.callback_url",
                &bound.entry
            ));
            let unbound = CodexAdapter.render(&definition, None);
            assert!(
                unbound
                    .entry
                    .iter()
                    .all(|(key, _)| key != HEADERS_HELPER_KEY)
            );
        }
        let oauth = crate::mcp::definition::parse_definition(
            "name = \"s\"\n[transport]\ntype = \"http\"\nurl = \"https://x.test/mcp\"\n",
            "s",
        )
        .unwrap();
        assert_eq!(
            CodexAdapter.render(&oauth, Some(&helper)),
            CodexAdapter.render(&oauth, None)
        );
    }

    #[test]
    fn rendering_should_omit_values_codex_drops() {
        let definition = crate::mcp::definition::parse_definition(
            "name = \"a\"\n[transport]\ntype = \"stdio\"\ncommand = \"x\"\nargs = []\n\
             [harness.codex]\nenabled = true\nrequired = false\ndisabled_tools = []\n\
             tool_timeout_sec = 5\n",
            "a",
        )
        .unwrap();
        let rendered = CodexAdapter.render(&definition, None);
        let keys: Vec<&str> = rendered.entry.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["command", "tool_timeout_sec"]);
        let explicit = crate::mcp::definition::parse_definition(
            "name = \"a\"\n[transport]\ntype = \"stdio\"\ncommand = \"x\"\n\
             [harness.codex]\nenabled = false\nrequired = true\ndisabled_tools = [\"w\"]\n",
            "a",
        )
        .unwrap();
        let keys: Vec<String> = CodexAdapter
            .render(&explicit, None)
            .entry
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(keys, ["command", "enabled", "required", "disabled_tools"]);
    }

    #[test]
    fn neutral_directories_should_have_no_project_layer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let store = root.join("home/.dalo-mcp");
        fs::create_dir_all(&store).unwrap();
        assert!(is_neutral(&store));
        assert!(!is_neutral(Path::new("relative")));
        assert!(!is_neutral(&root.join("missing")));
        // Without a `.git`, only the directory itself is the project.
        fs::create_dir_all(root.join("home/.codex")).unwrap();
        fs::write(root.join("home/.codex/config.toml"), "").unwrap();
        assert!(is_neutral(&store));
        // A home directory under version control makes it a project layer.
        fs::create_dir(root.join("home/.git")).unwrap();
        assert!(!is_neutral(&store));
        let (dir, guard) = neutral_dir(Some(&store)).unwrap();
        assert_ne!(dir, store);
        assert!(guard.is_some());
        fs::remove_dir(root.join("home/.git")).unwrap();
        assert_eq!(neutral_dir(Some(&store)).unwrap().0, store);
    }

    #[test]
    fn listing_should_map_auth_status() {
        let listing = parse_listing(
            br#"[{"name":"a","auth_status":"o_auth"},{"name":"b","auth_status":"not_logged_in"},
                {"name":"c","auth_status":"unsupported"},{"name":"d","auth_status":"bearer_token"},
                {"name":"e","auth_status":"unknown"},{"name":"f"},{"auth_status":"o_auth"}]"#,
        )
        .unwrap();
        assert_eq!(listing["a"], LoginState::LoggedIn);
        assert_eq!(listing["b"], LoginState::NeedsLogin);
        assert_eq!(listing["c"], LoginState::NotApplicable);
        assert_eq!(listing["d"], LoginState::NotApplicable);
        assert_eq!(listing["e"], LoginState::Unknown);
        assert_eq!(listing["f"], LoginState::Unknown);
        assert_eq!(listing.len(), 6);
        assert!(parse_listing(b"not json").is_none());
        assert_eq!(login_state_of("logged_in"), LoginState::LoggedIn);
    }

    #[test]
    fn codex_should_declare_its_adapter_capabilities() {
        let adapter = CodexAdapter;
        assert_eq!(adapter.harness(), Harness::Codex);
        assert_eq!(adapter.apply_mode(), ApplyMode::DirectEdit);
        assert_eq!(adapter.write_scopes(), [Scope::User]);
        assert!(adapter.hashes_comparable());
        assert!(adapter.reserved_names().is_empty());
        assert!(adapter.foreign_security_keys().is_empty());
        assert_eq!(
            adapter.verified_versions(),
            ["codex-cli 0.165.0", "codex-cli 0.166.0"]
        );
        assert_eq!(adapter.texts().location_variable, "CODEX_HOME");
        assert_eq!(adapter.override_keys().len(), 9);
        assert_eq!(
            adapter.excluded_override_keys(),
            ["http_headers_helper", "experimental_environment"]
        );
        for key in [policy::DEFAULT_MODE_KEY, policy::TOOLS_KEY] {
            assert!(
                adapter
                    .override_keys()
                    .iter()
                    .any(|known| known.key == key && !known.stdio_only),
                "{key}"
            );
        }
    }

    /// The entry and its TOML text, as the adapter writes it.
    fn rendered_text(definition: &Definition) -> (Rendered, String) {
        let rendered = CodexAdapter.render(definition, None);
        let text = document::entry_text(&definition.name, &rendered.entry, Vec::new(), "\n");
        (rendered, text)
    }

    #[test]
    fn a_neutral_policy_should_render_byte_identically_to_the_native_override() {
        let base = "name = \"gh\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n\
                    [env]\nLOG = { value = \"info\" }\n[harness.codex]\ntool_timeout_sec = 30\n";
        let neutral = crate::mcp::definition::parse_definition(
            &format!(
                "{base}[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\n\
                 zap = \"deny\"\nread = \"allow\"\n\"get.user\" = \"allow\"\n\
                 write = \"ask\"\n\"a.drop\" = \"deny\"\n"
            ),
            "gh",
        )
        .unwrap();
        let native = crate::mcp::definition::parse_definition(
            &format!(
                "{base}disabled_tools = [\"a.drop\", \"zap\"]\n\
                 [harness.codex.tools.write]\napproval_mode = \"prompt\"\n\
                 [harness.codex.tools.read]\napproval_mode = \"approve\"\n\
                 [harness.codex.tools.\"get.user\"]\napproval_mode = \"approve\"\n"
            ),
            "gh",
        )
        .unwrap();
        // `tool_policy` is rendered, never merged into the definition.
        assert!(!neutral.overrides["codex"].contains_key(policy::TOOLS_KEY));
        let (neutral_rendered, neutral_text) = rendered_text(&neutral);
        let (native_rendered, native_text) = rendered_text(&native);
        assert_eq!(neutral_text, native_text);
        assert_eq!(neutral_rendered.entry, native_rendered.entry);
        assert_eq!(neutral_rendered.sent_hash, native_rendered.sent_hash);
        assert!(neutral_rendered.local_policy.is_none());
        assert!(
            neutral_text
                .contains("tool_timeout_sec = 30\ndisabled_tools = [\"a.drop\", \"zap\"]\n"),
            "{neutral_text}"
        );
        assert!(
            neutral_text
                .contains("[mcp_servers.gh.tools.\"get.user\"]\napproval_mode = \"approve\"\n"),
            "{neutral_text}"
        );
        assert!(
            !neutral_text.contains("[mcp_servers.gh.tools.zap]"),
            "{neutral_text}"
        );
    }

    #[test]
    fn a_policy_limited_to_claude_should_render_no_codex_approval_rules() {
        let base = "name = \"gh\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n";
        let plain = crate::mcp::definition::parse_definition(base, "gh").unwrap();
        let claude_only = crate::mcp::definition::parse_definition(
            &format!(
                "{base}[tool_policy]\nlimit_to = [\"claude\"]\n[tool_policy.tools]\n\
                 read = \"allow\"\nzap = \"deny\"\n"
            ),
            "gh",
        )
        .unwrap();
        assert_eq!(rendered_text(&claude_only).1, rendered_text(&plain).1);
        assert_eq!(
            CodexAdapter.render(&claude_only, None).sent_hash,
            CodexAdapter.render(&plain, None).sent_hash
        );
        // Without `limit_to`, the policy reaches Codex too; only `deny`
        // rules here, so only `disabled_tools`.
        let every = crate::mcp::definition::parse_definition(
            &format!("{base}[tool_policy.tools]\nzap = \"deny\"\n"),
            "gh",
        )
        .unwrap();
        let keys: Vec<String> = CodexAdapter
            .render(&every, None)
            .entry
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(keys, ["command", "disabled_tools"]);
    }
}
