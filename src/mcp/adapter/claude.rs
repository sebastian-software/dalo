//! The Claude Code adapter: user-scope entries written through the `claude`
//! CLI, read from Claude Code's configuration file (`~/.claude.json`), which
//! dalo mcp never writes.
//!
//! Rendering (see `docs/reference.md`, "MCP adapters, named targets, and sync flags"):
//!
//! - stdio: `command`, `args` (omitted when empty); a forward becomes an
//!   `env` value `${VAR:-}` (an unset variable reads as empty; a bare
//!   `${VAR}` would reach the server as the literal text), a literal passes
//!   through.
//! - http: `type = "http"`, `url`; `bearer_env` becomes the header
//!   `Authorization: Bearer ${VAR}`, `header_env` the named header with
//!   `${VAR}`; OAuth's `client_id` becomes `oauth.clientId`, `scopes` the
//!   space-joined `oauth.scopes`, and `harness.claude.oauth_callback_port`
//!   `oauth.callbackPort`.
//! - `client_secret_env`: the variable's value is passed to `add-json
//!   --client-secret` through `MCP_CLIENT_SECRET` in the child environment
//!   only, on Add and Update.
//! - `harness.claude.timeout` becomes `timeout` (milliseconds).
//! - A machine-local credential binding of an http entry becomes
//!   `headersHelper` (the shell-quoted command and arguments) in place of
//!   the `headers` of `bearer_env` or `header_env` ([`HEADERS_HELPER_KEY`]).
//!
//! The entry hash (`dalo-mcp-claude-entry-v1`) is semantic and applied alike to
//! the rendering and the read-back entry (see [`file::canonical_entry`]), so
//! the two are comparable.

mod cli;
mod discover;
mod file;
mod import;
mod permissions;
mod settings;
mod verify;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use std::path::Path;

use super::{
    ActualEntry, Adapter, AdapterTexts, ApplyContext, ApplyMode, ApplyResult, Gap, HarnessPlan,
    HarnessRead, Hooks, ImportGap, Imported, Journal, Location, LoginCall, LoginState, OverrideKey,
    OverrideType, PrivateRead, RawEntry, Rendered, Scope, ScopeRead,
};
use crate::mcp::binding::HeaderHelper;
use crate::mcp::config::Harness;
use crate::mcp::definition::{Auth, Definition, EnvValue, Transport};
use crate::mcp::error::{Error, Result};
use crate::mcp::store::Environment;
use crate::process::{ProcessRunner, find_program};

pub use cli::{PROGRAM, RELOGIN, uses_oauth};
pub use file::{Parsed, canonical_entry, entry_hash};
/// The rule arrays, keyed in the write state's rule records.
pub(crate) use permissions::RuleArray;
/// The settings writer's crate-visible face for sync:
/// the resolved location, the presence read and the only write. The module
/// itself stays private, so nothing else can name another path.
pub(crate) use permissions::{
    EditSet, PermissionsError, Presence, Refusal, SettingsLocation, apply as apply_rules,
    read_presence,
};
/// The trust-gated read of the working directory's project permission rules,
/// for the conflict report of sync.
pub(crate) use settings::ProjectRules;
/// The read-only check of owned permission rules, for `status` and `doctor`.
pub(crate) use verify::{LOCATION_CHANGED, RuleCheck, SettingsView};

/// The Claude Code versions this adapter was verified against in manual
/// checks with real installations, most recently 2.1.292 in the internal test
/// (2026-11-02).
pub const VERIFIED_VERSIONS: &[&str] = &[
    "2.1.292 (Claude Code)",
    "2.1.310 (Claude Code)",
    "2.1.312 (Claude Code)",
    "2.1.316 (Claude Code)",
];

/// Entry names Claude Code reserves; `claude mcp add` rejects them
/// (code.claude.com/docs/en/mcp; `workspace` verified against 2.1.310). The
/// neutral name rule already excludes the last two.
pub const RESERVED_NAMES: &[&str] = &[
    "workspace",
    "claude-in-chrome",
    "computer-use",
    "Claude Preview",
    "Claude Browser",
];

/// The allowed `harness.claude` override keys.
pub const OVERRIDE_KEYS: &[OverrideKey] = &[
    OverrideKey {
        key: "timeout",
        kind: OverrideType::Milliseconds,
        stdio_only: false,
    },
    OverrideKey {
        key: "oauth_callback_port",
        kind: OverrideType::Port,
        stdio_only: false,
    },
];

/// Claude Code keys deliberately excluded from the override allow-list:
/// `headersHelper` runs a local command (like Codex's
/// `http_headers_helper`), and `env` belongs to the neutral definition.
pub const EXCLUDED_OVERRIDE_KEYS: &[&str] = &["headersHelper", "headers_helper", "env"];

/// The native header helper key Dalo writes for a machine-local credential
/// binding ([`crate::mcp::binding`], ADR 0015), never from a definition.
/// Verified with Claude Code 2.1.346 (2026-12-14): `add-json` keeps the key
/// verbatim; Claude Code runs the value as a shell string once per
/// connection, with no stdin, and expects one JSON object of string headers
/// on stdout. It gives the helper a fixed 10 s, which neither `MCP_TIMEOUT`
/// nor the entry's `timeout` changes; a failed or slow helper makes it
/// connect without the headers and show no error. It passes
/// `CLAUDE_CODE_MCP_SERVER_NAME` and `CLAUDE_CODE_MCP_SERVER_URL` to the
/// helper. Claude Code also reads the alias `headers_helper`.
pub const HEADERS_HELPER_KEY: &str = "headersHelper";

/// Variable names Claude Code reads as empty in a remote server's `url` and
/// `headers`, ignoring a `:-default` (code.claude.com/docs/en/mcp, and
/// observed with Claude Code 2.1.310 through a local HTTP endpoint). The
/// list can be incomplete.
pub const CREDENTIAL_NAMES: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "AWS_BEARER_TOKEN_BEDROCK",
    "AWS_SECRET_ACCESS_KEY",
    "CODEARTIFACT_AUTH_TOKEN",
    "HTTPS_PROXY",
    "NPM_TOKEN",
];

/// Prefixes treated as credential names (decision: conservative, because
/// Claude Code's own credentials live there).
pub const CREDENTIAL_PREFIXES: &[&str] = &["ANTHROPIC_", "AWS_"];

/// A name under a credential prefix that is not a credential.
pub const CREDENTIAL_EXCEPTIONS: &[&str] = &["ANTHROPIC_BASE_URL"];

/// Suffixes treated as credential names (proxy settings).
pub const CREDENTIAL_SUFFIXES: &[&str] = &["_PROXY"];

/// Whether Claude Code may read a variable as empty in a remote server's
/// headers. Case-insensitive.
pub fn is_credential_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if CREDENTIAL_EXCEPTIONS.contains(&upper.as_str()) {
        return false;
    }
    CREDENTIAL_NAMES.contains(&upper.as_str())
        || CREDENTIAL_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        || CREDENTIAL_SUFFIXES
            .iter()
            .any(|suffix| upper.ends_with(suffix))
}

/// The Claude Code adapter's report texts.
pub const TEXTS: AdapterTexts = AdapterTexts {
    unsupported_root: "`mcpServers` in the Claude Code configuration is not a JSON object; dalo mcp does not edit it",
    unsupported_entry: "not a JSON object, so dalo mcp does not edit it; restore the entry",
    relocated_leftover: "the formerly managed entries",
    location_variable: "CLAUDE_CONFIG_DIR",
};

/// The Claude Code adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeAdapter;

fn credential_gap(var: &str) -> Gap {
    Gap::important(
        "auth.var",
        format!(
            "Claude Code reads `{var}` as empty in a remote server's headers (it is one of Claude \
             Code's own credential or proxy variables); use another variable name"
        ),
    )
}

/// The [`HarnessRead`] of the user scope from a parsed configuration file.
fn harness_read(location: &Location, parsed: &Parsed) -> HarnessRead {
    HarnessRead {
        location: location.clone(),
        entries: parsed
            .entries
            .iter()
            .map(|(name, value)| {
                (
                    name.clone(),
                    ActualEntry {
                        hash: entry_hash(value),
                        supported_style: value.is_object(),
                        preserved: BTreeSet::new(),
                        value: None,
                    },
                )
            })
            .collect(),
        root_supported: parsed.root_supported,
        // No file bytes are kept.
        private: PrivateRead::default(),
        shadowed: parsed.local.clone(),
    }
}

impl ClaudeAdapter {
    fn render_entry(
        definition: &Definition,
        helper: Option<&HeaderHelper>,
    ) -> (Vec<(String, Value)>, Vec<Gap>, Option<String>) {
        let mut entry: Vec<(String, Value)> = Vec::new();
        let mut gaps = Vec::new();
        let mut secret_env = None;
        let overrides = definition.overrides.get(Harness::Claude.as_str());
        let port = overrides.and_then(|table| table.get("oauth_callback_port"));
        let mut port_used = false;
        match &definition.transport {
            Transport::Stdio { command, args, env } => {
                entry.push(("command".to_owned(), json!(command)));
                if !args.is_empty() {
                    entry.push(("args".to_owned(), json!(args)));
                }
                let env: Map<String, Value> = env
                    .iter()
                    .map(|(name, value)| {
                        let value = match value {
                            EnvValue::Forward => format!("${{{name}:-}}"),
                            EnvValue::Literal(literal) => literal.clone(),
                        };
                        (name.clone(), Value::String(value))
                    })
                    .collect();
                if !env.is_empty() {
                    entry.push(("env".to_owned(), Value::Object(env)));
                }
            }
            Transport::Http { url, auth, .. } => {
                entry.push(("type".to_owned(), json!("http")));
                entry.push(("url".to_owned(), json!(url)));
                // A bound entry sends only the helper's headers: no env
                // header, so no credential-name gap either. OAuth is never
                // bound (sync blocks it first); it keeps its rendering here.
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
                            let mut oauth = Map::new();
                            if let Some(client_id) = client_id {
                                oauth.insert("clientId".to_owned(), json!(client_id));
                            }
                            if !scopes.is_empty() {
                                oauth.insert("scopes".to_owned(), json!(scopes.join(" ")));
                            }
                            if let Some(port) = port {
                                oauth.insert("callbackPort".to_owned(), port.clone());
                                port_used = true;
                            }
                            if !oauth.is_empty() {
                                entry.push(("oauth".to_owned(), Value::Object(oauth)));
                            }
                            secret_env.clone_from(client_secret_env);
                        }
                        Auth::BearerEnv {
                            var,
                            oauth_supported,
                        } => {
                            entry.push((
                                "headers".to_owned(),
                                json!({ "Authorization": format!("Bearer ${{{var}}}") }),
                            ));
                            if is_credential_name(var) {
                                gaps.push(credential_gap(var));
                            }
                            if *oauth_supported {
                                gaps.push(Gap::note(
                                "auth.oauth_supported",
                                "Claude Code ignores `oauth_supported`; it sends the bearer token",
                            ));
                            }
                        }
                        Auth::HeaderEnv { header, var } => {
                            let mut headers = Map::new();
                            headers.insert(header.clone(), Value::String(format!("${{{var}}}")));
                            entry.push(("headers".to_owned(), Value::Object(headers)));
                            if is_credential_name(var) {
                                gaps.push(credential_gap(var));
                            }
                        }
                        Auth::None => gaps.push(Gap::note(
                            "auth",
                            "Claude Code has no explicit no-auth setting; it falls back to OAuth \
                         discovery",
                        )),
                    }
                }
            }
        }
        if port.is_some() && !port_used {
            gaps.push(Gap::note(
                "harness.claude.oauth_callback_port",
                "ignored: the server does not authenticate through OAuth",
            ));
        }
        if let Some(timeout) = overrides.and_then(|table| table.get("timeout")) {
            entry.push(("timeout".to_owned(), timeout.clone()));
        }
        if definition
            .overrides
            .get(Harness::Codex.as_str())
            .is_some_and(|table| table.contains_key("cwd"))
        {
            gaps.push(Gap::note(
                "harness.codex.cwd",
                "Claude Code has no working-directory setting; the server starts in Claude \
                 Code's working directory",
            ));
        }
        gaps.extend(codex_policy_gaps(definition));
        gaps.extend(super::tool_policy_gaps(Harness::Claude, definition));
        (entry, gaps, secret_env)
    }
}

/// The text of the Codex approval policy gap.
pub const CODEX_POLICY_GAP: &str = "Codex tool approval policy is not applied in Claude Code; \
                                    Claude Code's own permission settings govern these tools.";

/// The `note` gaps for a Codex tool approval policy: one for
/// `harness.codex.default_tools_approval_mode` and one for
/// `harness.codex.tools` when that key carries a mode. The policy is never
/// rendered into the Claude Code entry and is not a foreign security key:
/// dalo mcp writes Claude Code permission rules only from an opted-in neutral
/// `tool_policy`, never from a native Codex policy, and Claude
/// Code's own permission prompts govern the other tool calls, so no tool
/// becomes reachable without a check (unlike a lost
/// `enabled_tools`/`disabled_tools` filter).
fn codex_policy_gaps(definition: &Definition) -> Vec<Gap> {
    use super::codex::policy::{DEFAULT_MODE_KEY, MODE_KEY, TOOLS_KEY};
    let Some(codex) = definition.overrides.get(Harness::Codex.as_str()) else {
        return Vec::new();
    };
    let mut gaps = Vec::new();
    if codex.contains_key(DEFAULT_MODE_KEY) {
        gaps.push(format!("harness.codex.{DEFAULT_MODE_KEY}"));
    }
    let tool_mode = codex
        .get(TOOLS_KEY)
        .and_then(Value::as_object)
        .is_some_and(|tools| {
            tools
                .values()
                .any(|tool| tool.as_object().is_some_and(|t| t.contains_key(MODE_KEY)))
        });
    if tool_mode {
        gaps.push(format!("harness.codex.{TOOLS_KEY}"));
    }
    gaps.into_iter()
        .map(|field| Gap::note(field, CODEX_POLICY_GAP))
        .collect()
}

impl Adapter for ClaudeAdapter {
    fn harness(&self) -> Harness {
        Harness::Claude
    }

    fn apply_mode(&self) -> ApplyMode {
        ApplyMode::HarnessCli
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
        // Claude Code has no per-server tool filter, so it cannot enforce
        // Codex's: such definitions are not written to Claude Code.
        &[
            (Harness::Codex, "enabled_tools"),
            (Harness::Codex, "disabled_tools"),
        ]
    }

    fn reserved_names(&self) -> &'static [&'static str] {
        RESERVED_NAMES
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
        let file = env.claude_config_file()?;
        if file.to_str().is_none() {
            return Err(Error::HarnessPathNotUtf8 {
                harness: Harness::Claude.as_str(),
            });
        }
        Ok(Location {
            scope,
            file_exists: std::fs::symlink_metadata(&file).is_ok(),
            binary_found: find_program(env.path.as_deref(), PROGRAM.as_ref()).is_some(),
            file,
        })
    }

    fn read(&self, location: &Location) -> Result<HarnessRead> {
        let parsed = file::read(&location.file)?;
        Ok(harness_read(location, &parsed))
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
        &[HEADERS_HELPER_KEY, "headers_helper"]
    }

    fn render(&self, definition: &Definition, helper: Option<&HeaderHelper>) -> Rendered {
        let (entry, gaps, secret_env) = Self::render_entry(definition, helper);
        Rendered {
            local_policy: None,
            sent_hash: entry_hash(&cli::entry_object(&entry)),
            entry,
            gaps,
            secret_env,
            neutral_denies: Vec::new(),
        }
    }

    fn apply(
        &self,
        ctx: &ApplyContext<'_>,
        read: &HarnessRead,
        plan: &HarnessPlan,
        journal: &mut dyn Journal,
        hooks: &Hooks<'_>,
    ) -> Result<ApplyResult> {
        cli::apply(ctx, read, plan, journal, hooks)
    }

    fn login_state(
        &self,
        env: &Environment,
        runner: &ProcessRunner,
        names: &[String],
    ) -> BTreeMap<String, LoginState> {
        cli::login_state(env, runner, names)
    }

    fn login_entries(&self, env: &Environment) -> Result<Option<BTreeMap<String, bool>>> {
        cli::login_entries(env).map(Some)
    }

    fn login_call(&self, env: &Environment, name: &str) -> Result<Option<LoginCall>> {
        cli::login_call(env, name).map(Some)
    }
}

#[cfg(test)]
mod tests;
