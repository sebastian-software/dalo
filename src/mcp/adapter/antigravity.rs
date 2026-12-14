//! The Google Antigravity MCP adapter: direct, atomic edits of
//! `~/.gemini/config/mcp_config.json` at user scope.
//!
//! Verified against Antigravity 1.5.26 (`agy-customizations/docs/mcp_servers.md`):
//! - Root JSON object with `"mcpServers": { "<name>": { ... } }`.
//! - Stdio transport: `command`, optional `args`, optional `env`.
//! - Streamable HTTP transport: `url` (legacy `serverUrl` normalized on read/import).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::discovery::{file_mode, is_absent, path_exists};
use super::{
    ActualEntry, Adapter, AdapterTexts, ApplyContext, ApplyMode, ApplyResult, DiscoveredEntry,
    DiscoveredScope, EntryResult, Gap, HarnessPlan, HarnessRead, Hooks, ImportGap, ImportGapReason,
    Imported, Intent, Journal, Location, LoginState, OverrideKey, PrivateRead, RawEntry, Rendered,
    Scope, ScopeRead, WriteKind, tool_policy_gaps,
};
use crate::mcp::canonical::tagged_hash;
use crate::mcp::config::Harness;
use crate::mcp::definition::{Auth, Definition, EnvValue, Transport};
use crate::mcp::error::{Error, Result};
use crate::mcp::store::{self, Environment};
use crate::process::{ProcessRunner, find_program};

/// The Antigravity versions this adapter was verified against.
pub const VERIFIED_VERSIONS: &[&str] = &["1.5.26", "1.5.27"];

/// Program name of the Antigravity CLI, looked up on `PATH`.
pub const PROGRAM: &str = "agy";

/// Semantic entry hash tag for Antigravity MCP entries.
pub const ENTRY_HASH_TAG: &str = "dalo-mcp-antigravity-entry-v1";

/// Report texts for the Antigravity MCP adapter.
pub const TEXTS: AdapterTexts = AdapterTexts {
    unsupported_root: "`mcpServers` in ~/.gemini/config/mcp_config.json is not a JSON object; dalo mcp does not edit it",
    unsupported_entry: "is not a JSON object in mcp_config.json; restore a valid server object",
    relocated_leftover: "the formerly managed mcpServers entries",
    location_variable: "HOME",
};

/// The Google Antigravity MCP adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct AntigravityAdapter;

enum ReadProblem {
    NotRegular,
    Io(std::io::Error),
}

#[derive(Debug, Clone, Copy, Default)]
struct FileMeta {
    mode: Option<u32>,
    owner: Option<(u32, u32)>,
}

fn owner_of(metadata: &fs::Metadata) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.uid(), metadata.gid()))
}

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
    let meta = file.metadata().map_err(ReadProblem::Io)?;
    if !meta.is_file() {
        return Err(ReadProblem::NotRegular);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(ReadProblem::Io)?;
    Ok((
        bytes,
        FileMeta {
            mode: file_mode(&meta),
            owner: owner_of(&meta),
        },
    ))
}

fn invalid(path: &Path, reason: &'static str, position: Option<(usize, usize)>) -> Error {
    Error::HarnessConfigInvalid {
        path: path.to_path_buf(),
        reason,
        position,
    }
}

/// Canonical form of one Antigravity `mcpServers.<name>` entry.
pub fn canonical_entry(value: &Value) -> Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    let mut out = Map::new();
    for (k, v) in object {
        match k.as_str() {
            "serverUrl" if !object.contains_key("url") => {
                out.insert("url".to_owned(), v.clone());
            }
            "args" if v.as_array().is_some_and(Vec::is_empty) => {}
            "env" if v.as_object().is_some_and(Map::is_empty) => {}
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

/// Content hash of one canonical Antigravity MCP entry.
pub fn entry_hash(value: &Value) -> String {
    let canon = canonical_entry(value);
    tagged_hash(ENTRY_HASH_TAG, &canon)
}

fn parse_mcp_config(
    file: &Path,
    bytes: &[u8],
) -> Result<(Map<String, Value>, BTreeMap<String, ActualEntry>)> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok((Map::new(), BTreeMap::new()));
    }
    let root: Value = serde_json::from_slice(bytes)
        .map_err(|error| invalid(file, "invalid JSON", Some((error.line(), error.column()))))?;
    let Some(root_obj) = root.as_object() else {
        return Err(invalid(file, "top-level value must be a JSON object", None));
    };
    let mut entries = BTreeMap::new();
    if let Some(servers_val) = root_obj.get("mcpServers") {
        let Some(servers) = servers_val.as_object() else {
            return Err(invalid(file, TEXTS.unsupported_root, None));
        };
        for (name, val) in servers {
            let supported_style = val.is_object();
            let hash = entry_hash(val);
            entries.insert(
                name.clone(),
                ActualEntry {
                    hash,
                    value: Some(RawEntry::new(val.clone())),
                    preserved: BTreeSet::new(),
                    supported_style,
                },
            );
        }
    }
    Ok((root_obj.clone(), entries))
}

fn read_target(
    display_path: &Path,
    target_path: &Path,
) -> Result<(Vec<u8>, FileMeta, BTreeMap<String, ActualEntry>)> {
    let (bytes, meta) = read_regular(target_path).map_err(|problem| match problem {
        ReadProblem::NotRegular => invalid(display_path, "not a regular file", None),
        ReadProblem::Io(error) => Error::io("read", display_path, &error),
    })?;
    let (_, entries) = parse_mcp_config(display_path, &bytes)?;
    Ok((bytes, meta, entries))
}

fn restore(target: &Path, read: &HarnessRead) -> Result<()> {
    if read.private.target.is_some() {
        store::write_atomic_file(target, &read.private.bytes, read.private.mode, |_| Ok(()))?;
    } else if fs::symlink_metadata(target).is_ok() {
        let _ = fs::remove_file(target);
    }
    Ok(())
}

impl Adapter for AntigravityAdapter {
    fn harness(&self) -> Harness {
        Harness::Antigravity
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
        &[]
    }

    fn excluded_override_keys(&self) -> &'static [&'static str] {
        &["env"]
    }

    fn foreign_security_keys(&self) -> &'static [(Harness, &'static str)] {
        &[
            (Harness::Codex, "enabled_tools"),
            (Harness::Codex, "disabled_tools"),
            (Harness::Codex, "default_tools_approval_mode"),
            (Harness::Codex, "tools"),
        ]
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
        let Scope::User = scope;
        let file = env.antigravity_config_file()?;
        let file_exists = path_exists(&file)?;
        let binary_found = find_program(env.path.as_deref(), PROGRAM.as_ref()).is_some();
        Ok(Location {
            scope,
            file,
            file_exists,
            binary_found,
        })
    }

    fn read(&self, location: &Location) -> Result<HarnessRead> {
        let file = &location.file;
        let target = match fs::canonicalize(file) {
            Ok(path) => path,
            Err(error) if is_absent(&error) => {
                return Ok(HarnessRead {
                    location: location.clone(),
                    entries: BTreeMap::new(),
                    root_supported: true,
                    shadowed: BTreeMap::new(),
                    private: PrivateRead::default(),
                });
            }
            Err(error) => {
                return Err(Error::io("resolve", file, &error));
            }
        };
        let (bytes, meta, entries) = read_target(file, &target)?;
        Ok(HarnessRead {
            location: location.clone(),
            entries,
            root_supported: true,
            shadowed: BTreeMap::new(),
            private: PrivateRead {
                target: Some(target),
                bytes,
                mode: meta.mode,
                owner: meta.owner,
            },
        })
    }

    fn render(
        &self,
        definition: &Definition,
        helper: Option<&crate::mcp::binding::HeaderHelper>,
    ) -> Rendered {
        let mut entry = Vec::new();
        let mut gaps = tool_policy_gaps(Harness::Antigravity, definition);
        // Antigravity has no header helper key: a bound target keeps the
        // definition's environment-based auth.
        if helper.is_some() && matches!(definition.transport, Transport::Http { .. }) {
            gaps.push(Gap::note(
                crate::mcp::binding::GAP_FIELD,
                format!(
                    "`{}`: Antigravity has no header helper setting; the entry keeps the definition's environment-based auth",
                    crate::mcp::binding::UNSUPPORTED
                ),
            ));
        }

        match &definition.transport {
            Transport::Stdio { command, args, env } => {
                entry.push(("command".to_owned(), json!(command)));
                if !args.is_empty() {
                    entry.push(("args".to_owned(), json!(args)));
                }
                if !env.is_empty() {
                    let mut env_obj = Map::new();
                    for (key, value) in env {
                        match value {
                            EnvValue::Literal(v) => {
                                env_obj.insert(key.clone(), json!(v));
                            }
                            EnvValue::Forward => {
                                env_obj.insert(key.clone(), json!(format!("${{{key}}}")));
                                gaps.push(Gap::note(
                                    format!("env.{key}"),
                                    "Antigravity reads literal env values in mcp_config.json; verify `${VAR}` expansion for your version",
                                ));
                            }
                        }
                    }
                    entry.push(("env".to_owned(), Value::Object(env_obj)));
                }
            }
            Transport::Http { url, auth, .. } => {
                entry.push(("url".to_owned(), json!(url)));
                match auth {
                    Auth::None => {}
                    Auth::OAuth {
                        client_id: None,
                        scopes,
                        client_secret_env: None,
                    } if scopes.is_empty() => {}
                    Auth::OAuth { .. } => {
                        gaps.push(Gap::important(
                            "auth",
                            "Antigravity mcp_config.json has no portable fields for custom OAuth client_id, scopes, or client_secret_env",
                        ));
                    }
                    Auth::BearerEnv { .. } | Auth::HeaderEnv { .. } => {
                        gaps.push(Gap::important(
                            "auth",
                            "Antigravity mcp_config.json has no verified portable environment-backed auth header expansion",
                        ));
                    }
                }
            }
        }

        let value = Value::Object(entry.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        let sent_hash = entry_hash(&value);
        Rendered {
            entry,
            sent_hash,
            gaps,
            secret_env: None,
            local_policy: None,
            neutral_denies: Vec::new(),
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
        let (mut root_obj, _) = if read.private.target.is_some() {
            parse_mcp_config(file, &read.private.bytes)?
        } else {
            (Map::new(), BTreeMap::new())
        };
        let servers = root_obj
            .entry("mcpServers".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(servers_obj) = servers.as_object_mut() else {
            return Err(invalid(file, TEXTS.unsupported_root, None));
        };

        let mut expected_hashes = BTreeMap::<String, Option<String>>::new();
        let mut intents = Vec::with_capacity(plan.ops.len());
        for op in &plan.ops {
            let expected_readback = match op.kind {
                WriteKind::Add | WriteKind::Update => {
                    let rendered = op.rendered.as_ref().expect("add/update has rendered entry");
                    let value = Value::Object(
                        rendered
                            .entry
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    );
                    let hash = entry_hash(&value);
                    servers_obj.insert(op.name.clone(), value);
                    Some(hash)
                }
                WriteKind::Remove => {
                    servers_obj.remove(&op.name);
                    None
                }
            };
            expected_hashes.insert(op.name.clone(), expected_readback.clone());
            intents.push(Intent {
                name: op.name.clone(),
                kind: op.kind,
                expected_readback,
            });
        }
        journal.intend(&intents)?;

        let mut updated = serde_json::to_string_pretty(&Value::Object(root_obj))
            .map_err(|_| Error::HarnessEditFailed { path: file.clone() })?;
        updated.push('\n');
        if let Some(after_splice) = hooks.after_splice {
            updated = after_splice(&updated);
        }

        let mut result = ApplyResult {
            entries: Vec::new(),
            created: false,
            warnings: Vec::new(),
        };
        let target = match &read.private.target {
            Some(existing) => existing.clone(),
            None => {
                if let Some(parent) = file.parent() {
                    store::create_dir_all(parent, &mut Vec::new())?;
                }
                result.created = true;
                file.clone()
            }
        };

        let recheck = |_temp: &Path| -> Result<()> {
            if let Some(hook) = hooks.before_persist {
                hook()?;
            }
            let changed = || Error::HarnessFileChanged { path: file.clone() };
            match &read.private.target {
                Some(target_path) => {
                    if fs::canonicalize(file).ok().as_ref() != Some(target_path) {
                        return Err(changed());
                    }
                    match read_regular(target_path) {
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
            store::write_atomic_new_file(&target, updated.as_bytes(), read.private.mode, recheck)
                .map_err(|error| match error {
                    Error::Io {
                        kind: std::io::ErrorKind::AlreadyExists,
                        ..
                    } => Error::HarnessFileChanged { path: file.clone() },
                    other => other,
                })?
        };
        result.warnings.extend(warning);
        if let Some(hook) = hooks.after_persist {
            hook()?;
        }

        let verified = read_target(file, &target).ok().map(|(bytes, _, actual)| {
            let entries = plan
                .ops
                .iter()
                .map(|op| {
                    let readback = actual.get(&op.name).map(|e| e.hash.clone());
                    let wanted = expected_hashes.get(&op.name).cloned().flatten();
                    (readback == wanted).then(|| EntryResult::applied(&op.name, readback))
                })
                .collect::<Option<Vec<_>>>();
            (bytes, entries)
        });
        match verified {
            Some((_, Some(entries))) if !hooks.force_verify_failure => {
                result.entries = entries;
                Ok(result)
            }
            other => {
                let ours = other.is_some_and(|(bytes, _)| bytes == updated.as_bytes());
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
        _env: &Environment,
        _runner: &ProcessRunner,
        names: &[String],
    ) -> BTreeMap<String, LoginState> {
        names
            .iter()
            .map(|name| (name.clone(), LoginState::Unknown))
            .collect()
    }

    fn discover(&self, env: &Environment, _repo_root: &Path) -> Vec<ScopeRead> {
        let user_read = match self.locate(env, Scope::User) {
            Ok(location) => {
                let mut scope_read = ScopeRead::new(DiscoveredScope::User, location.file.clone());
                scope_read.present = location.present();
                match self.read(&location) {
                    Ok(read) => {
                        for (name, actual) in &read.entries {
                            scope_read.entries.insert(
                                name.clone(),
                                DiscoveredEntry {
                                    raw: actual.value.clone(),
                                    hash: Some(actual.hash.clone()),
                                    supported_style: actual.supported_style,
                                    preserved: actual.preserved.clone(),
                                    approval: None,
                                    local_helper: None,
                                },
                            );
                        }
                        scope_read.read = Some(read);
                        scope_read
                    }
                    Err(error) => scope_read.failed(error),
                }
            }
            Err(error) => ScopeRead::new(DiscoveredScope::User, PathBuf::new()).failed(error),
        };
        vec![user_read]
    }

    fn import(
        &self,
        read: &ScopeRead,
        name: &str,
    ) -> std::result::Result<Imported, Vec<ImportGap>> {
        if let Some(gaps) = ImportGap::for_scope(read, name) {
            return Err(gaps);
        }
        let entry = &read.entries[name];
        let Some(raw) = &entry.raw else {
            return Err(vec![ImportGap::new("", ImportGapReason::LocalScope)]);
        };
        let Some(object) = raw.value().as_object() else {
            return Err(vec![ImportGap::new("", ImportGapReason::UnsupportedStyle)]);
        };
        let transport = if let Some(command) = object.get("command").and_then(Value::as_str) {
            let args = object
                .get("args")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let mut env = BTreeMap::new();
            if let Some(env_obj) = object.get("env").and_then(Value::as_object) {
                for (k, v) in env_obj {
                    if let Some(s) = v.as_str() {
                        env.insert(k.clone(), EnvValue::Literal(s.to_owned()));
                    }
                }
            }
            Transport::Stdio {
                command: command.to_owned(),
                args,
                env,
            }
        } else if let Some(url) = object
            .get("url")
            .or_else(|| object.get("serverUrl"))
            .and_then(Value::as_str)
        {
            Transport::Http {
                url: url.to_owned(),
                auth: Auth::None,
                allow_insecure_http: url.starts_with("http://"),
            }
        } else {
            return Err(vec![ImportGap::new("", ImportGapReason::MissingTransport)]);
        };

        Ok(Imported {
            definition: Definition {
                name: name.to_owned(),
                description: None,
                transport,
                overrides: BTreeMap::new(),
                tool_policy: None,
            },
            replacements: Vec::new(),
            normalizations: Vec::new(),
            helper: None,
        })
    }

    fn canonical_entry(&self, value: &Value) -> Value {
        canonical_entry(value)
    }

    fn entry_hash(&self, value: &Value) -> String {
        entry_hash(value)
    }

    fn normalized_entry(&self, raw: &RawEntry, _imported: &Imported) -> Value {
        canonical_entry(raw.value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::adapter::{WriteOp, adapter_for};
    use tempfile::TempDir;

    struct NullJournal;
    impl Journal for NullJournal {
        fn intend(&mut self, _intents: &[Intent]) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn antigravity_adapter_renders_applies_preserves_unmanaged_and_imports() {
        let temp = TempDir::new().unwrap();
        let home = temp.path().join("home");
        let config_dir = home.join(".gemini/config");
        fs::create_dir_all(&config_dir).unwrap();
        let mcp_file = config_dir.join("mcp_config.json");
        fs::write(
            &mcp_file,
            r#"{"mcpServers":{"existing-local":{"command":"python3","args":["-m","srv"]}}}"#,
        )
        .unwrap();

        let env = Environment {
            home: Some(home.as_os_str().to_owned()),
            ..Environment::default()
        };
        let adapter = adapter_for(Harness::Antigravity).expect("antigravity adapter registered");
        let location = adapter.locate(&env, Scope::User).unwrap();
        assert_eq!(location.file, mcp_file);
        assert!(location.file_exists);

        let read = adapter.read(&location).unwrap();
        assert!(read.entries.contains_key("existing-local"));

        let def = Definition {
            name: "sqlite-helper".to_owned(),
            description: None,
            transport: Transport::Stdio {
                command: "sqlite-mcp-server".to_owned(),
                args: vec!["/tmp/db.sqlite".to_owned()],
                env: BTreeMap::from([(
                    "DB_READONLY".to_owned(),
                    EnvValue::Literal("true".to_owned()),
                )]),
            },
            overrides: BTreeMap::new(),
            tool_policy: None,
        };
        let rendered = adapter.render(&def, None);
        assert!(rendered.gaps.is_empty());
        let helper = crate::mcp::binding::HeaderHelper {
            command: "/opt/h".to_owned(),
            args: Vec::new(),
        };
        // A stdio entry carries no binding note; an HTTP one keeps its env
        // rendering and gets the `binding_unsupported` note.
        assert_eq!(adapter.render(&def, Some(&helper)), rendered);
        let http = crate::mcp::definition::parse_definition(
            "name = \"h\"\n[transport]\ntype = \"http\"\nurl = \"https://x.test/mcp\"\n\
             [auth]\ntype = \"bearer_env\"\nvar = \"T\"\n",
            "h",
        )
        .unwrap();
        let unbound = adapter.render(&http, None);
        let bound = adapter.render(&http, Some(&helper));
        assert_eq!(bound.entry, unbound.entry);
        assert_eq!(bound.sent_hash, unbound.sent_hash);
        let note = bound
            .gaps
            .iter()
            .find(|gap| gap.field == crate::mcp::binding::GAP_FIELD)
            .unwrap();
        assert_eq!(note.field, crate::mcp::binding::GAP_FIELD);
        assert!(note.reason.starts_with("`binding_unsupported`"));
        assert_eq!(adapter.headers_helper_key(), None);

        let plan = HarnessPlan {
            ops: vec![WriteOp {
                name: "sqlite-helper".to_owned(),
                kind: WriteKind::Add,
                rendered: Some(rendered.clone()),
                rollback: false,
            }],
        };
        let runner = ProcessRunner::default();
        let var = |_: &str| None;
        let ctx = ApplyContext {
            env: &env,
            runner: &runner,
            neutral_dir: temp.path(),
            var: &var,
        };
        let mut journal = NullJournal;
        let apply = adapter
            .apply(&ctx, &read, &plan, &mut journal, &Hooks::default())
            .unwrap();
        assert_eq!(apply.entries.len(), 1);

        let after_read = adapter.read(&location).unwrap();
        assert!(after_read.entries.contains_key("existing-local"));
        assert!(after_read.entries.contains_key("sqlite-helper"));
        assert_eq!(after_read.entries["sqlite-helper"].hash, rendered.sent_hash);

        let scopes = adapter.discover(&env, temp.path());
        let imported = adapter.import(&scopes[0], "sqlite-helper").unwrap();
        assert_eq!(imported.definition.name, "sqlite-helper");
    }
}
