//! Structurally owned provider hook sidecars with compare-and-swap updates.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{DaloError, DaloResult, IoResultExt};
use crate::hook::{HookProvider, NativeHookProjection};
use crate::store::StorePaths;
use crate::store_io::{self, Persist};

const SIDECAR_STATE_SCHEMA_VERSION: u32 = 1;

/// Planned or completed sidecar operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookSidecarAction {
    /// A missing native file will be created.
    Create,
    /// Existing owned entries will be replaced structurally.
    Update,
    /// Native content already equals the desired projection.
    Noop,
    /// The last Dalo-owned entries will be removed.
    Remove,
}

impl std::fmt::Display for HookSidecarAction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Noop => "noop",
            Self::Remove => "remove",
        })
    }
}

/// Exact read-only operation plan used unchanged by dry-run and apply.
#[derive(Debug, Clone, Serialize)]
pub struct HookSidecarPlan {
    /// Provider receiving the projection.
    pub provider: HookProvider,
    /// Native settings or hooks file.
    pub path: PathBuf,
    /// Planned operation.
    pub action: HookSidecarAction,
    /// Projection contract fingerprint.
    pub projection_fingerprint: String,
    /// Hash observed while planning, used for compare-and-swap.
    pub observed_hash: String,
    /// Number of portable hooks represented.
    pub portable_hooks: usize,
    /// Whether application is suppressed.
    pub dry_run: bool,
    #[serde(skip)]
    desired_bytes: Option<Vec<u8>>,
    #[serde(skip)]
    observed_bytes: Option<Vec<u8>>,
    #[serde(skip)]
    created_file: bool,
    #[serde(skip)]
    owned_hooks: BTreeMap<String, Vec<Value>>,
    #[serde(skip)]
    lock_warning: Option<String>,
}

impl HookSidecarPlan {
    /// The warning of a write that proceeded without the destination lock,
    /// because the lock was still busy after the retries or the file system
    /// does not support it. Only an applied create, update or removal has
    /// one.
    pub(crate) fn lock_warning(&self) -> Option<&str> {
        self.lock_warning.as_deref()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HookSidecarStateFile {
    schema_version: u32,
    entries: Vec<HookSidecarState>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HookSidecarState {
    provider: HookProvider,
    path: PathBuf,
    projection_fingerprint: String,
    applied_file_hash: String,
    created_file: bool,
    owned_hooks: BTreeMap<String, Vec<Value>>,
}

pub(crate) fn same_sidecar(left: &Path, right: &Path) -> bool {
    fn physical(path: &Path) -> PathBuf {
        path.parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .and_then(|parent| path.file_name().map(|name| parent.join(name)))
            .unwrap_or_else(|| path.to_path_buf())
    }
    physical(left) == physical(right)
}

pub(crate) fn owned_sidecars(paths: &StorePaths) -> DaloResult<Vec<(HookProvider, PathBuf)>> {
    Ok(read_state(paths)?
        .entries
        .into_iter()
        .map(|entry| (entry.provider, entry.path))
        .collect())
}

/// Return `(provider, sidecar_path, dispatcher_executable)` for every distinct
/// dispatcher executable currently recorded in owned hook sidecar state.
pub(crate) fn recorded_dispatcher_executables(
    paths: &StorePaths,
) -> DaloResult<Vec<(HookProvider, PathBuf, PathBuf)>> {
    let state = read_state(paths)?;
    let mut found = Vec::new();
    for entry in state.entries {
        let mut seen_in_entry = std::collections::BTreeSet::new();
        for groups in entry.owned_hooks.values() {
            for group in groups {
                for handler in iter_handlers(group) {
                    if let Some(command) = handler.get("command").and_then(Value::as_str)
                        && let Some(exe) = extract_command_executable(entry.provider, command)
                        && seen_in_entry.insert(exe.clone())
                    {
                        found.push((entry.provider, entry.path.clone(), exe));
                    }
                }
            }
        }
    }
    Ok(found)
}

fn iter_handlers<'a>(group: &'a Value) -> Vec<&'a Value> {
    if let Some(hooks) = group.get("hooks").and_then(Value::as_array) {
        hooks.iter().collect()
    } else if group.get("command").is_some() {
        vec![group]
    } else {
        Vec::new()
    }
}

fn extract_command_executable(provider: HookProvider, command: &str) -> Option<PathBuf> {
    if provider == HookProvider::Claude {
        return (!command.is_empty()).then(|| PathBuf::from(command));
    }
    parse_first_posix_token(command).map(PathBuf::from)
}

fn parse_first_posix_token(command: &str) -> Option<String> {
    let mut chars = command.trim_start().chars().peekable();
    let mut token = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut saw_any = false;
    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                token.push(ch);
            }
            saw_any = true;
        } else if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\' {
                if let Some(escaped) = chars.next() {
                    token.push(escaped);
                }
            } else {
                token.push(ch);
            }
            saw_any = true;
        } else if ch == '\'' {
            in_single = true;
            saw_any = true;
        } else if ch == '"' {
            in_double = true;
            saw_any = true;
        } else if ch == '\\' {
            if let Some(escaped) = chars.next() {
                token.push(escaped);
                saw_any = true;
            }
        } else if ch.is_ascii_whitespace() {
            break;
        } else {
            token.push(ch);
            saw_any = true;
        }
    }
    (saw_any && !token.is_empty()).then_some(token)
}

/// Build the exact reconcile plan without changing provider or store state.
pub fn plan_sidecar(
    paths: &StorePaths,
    provider: HookProvider,
    path: &Path,
    projection: &NativeHookProjection,
) -> DaloResult<HookSidecarPlan> {
    if projection.provider != provider {
        return Err(DaloError::InvalidArgument {
            reason: "hook projection provider does not match sidecar provider".to_owned(),
        });
    }
    let state = read_state(paths)?;
    let previous = state
        .entries
        .iter()
        .find(|entry| entry.provider == provider && same_sidecar(&entry.path, path));
    reject_sidecar_symlink(path)?;
    let observed_bytes = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let observed_hash = hash_optional(observed_bytes.as_deref());
    let mut root = match observed_bytes.as_deref() {
        Some(bytes) => {
            serde_json::from_slice::<Value>(bytes).map_err(|error| DaloError::StateError {
                reason: format!(
                    "malformed {provider:?} hook sidecar `{}`: {error}",
                    path.display()
                ),
            })?
        }
        None => Value::Object(serde_json::Map::new()),
    };
    if !root.is_object() {
        return Err(DaloError::StateError {
            reason: format!(
                "native {provider:?} hook sidecar `{}` must contain a JSON object",
                path.display()
            ),
        });
    }
    if let Some(previous) = previous {
        remove_owned_groups(&mut root, provider, &previous.owned_hooks, path)?;
    } else if contains_untracked_dalo_dispatcher(&root) {
        return Err(DaloError::StateError {
            reason: format!(
                "native hook conflict in `{}`: Dalo dispatcher entries exist without ownership state",
                path.display()
            ),
        });
    }
    append_owned_groups(&mut root, provider, &projection.hooks)?;
    let preserve_unowned = previous.is_none() && projection.hooks.is_empty();
    let section_key = sidecar_section_key(provider);
    let desired_bytes = if preserve_unowned {
        observed_bytes.clone()
    } else if root.as_object().is_some_and(|object| object.is_empty()) {
        if previous.is_some_and(|entry| !entry.created_file) {
            // The file existed before Dalo adopted it. State does not retain
            // its exact bytes, so restore the safe empty JSON object rather
            // than deleting a user-owned sidecar.
            Some(b"{}".to_vec())
        } else {
            None
        }
    } else if let Some(original_bytes) = observed_bytes.as_deref()
        && let Ok(original_text) = std::str::from_utf8(original_bytes)
        && let Some(spliced) = splice_top_level_section(
            original_text,
            section_key,
            root.as_object().and_then(|object| object.get(section_key)),
            &root,
        )
    {
        Some(spliced)
    } else {
        let mut bytes = serde_json::to_vec_pretty(&root)?;
        bytes.push(b'\n');
        Some(bytes)
    };
    let action = if desired_bytes == observed_bytes {
        HookSidecarAction::Noop
    } else if desired_bytes.is_none() {
        HookSidecarAction::Remove
    } else if observed_bytes.is_none() {
        HookSidecarAction::Create
    } else {
        HookSidecarAction::Update
    };
    let created_file = previous.is_some_and(|entry| entry.created_file) || observed_bytes.is_none();
    Ok(HookSidecarPlan {
        provider,
        path: path.to_path_buf(),
        action,
        projection_fingerprint: projection.fingerprint.clone(),
        observed_hash,
        portable_hooks: projection.portable_hooks,
        dry_run: true,
        desired_bytes,
        observed_bytes,
        created_file,
        owned_hooks: projection.hooks.clone(),
        lock_warning: None,
    })
}

/// Apply the exact plan with native-file CAS and rollback if state persistence fails.
///
/// The rollback restores the planned bytes only while the native file still
/// holds the bytes this run wrote; a file changed since is left as it is,
/// and the returned error names it.
///
/// A create, update or removal holds the destination lock (see
/// `crate::destination_lock`) and compares the native file with the planned
/// hash right before it replaces or removes it. A no-op writes no native
/// file, so it takes no lock: it compares the file and updates the state.
pub fn apply_sidecar(
    paths: &StorePaths,
    projection: &NativeHookProjection,
    mut plan: HookSidecarPlan,
    dry_run: bool,
) -> DaloResult<HookSidecarPlan> {
    plan.dry_run = dry_run;
    if dry_run {
        return Ok(plan);
    }
    reject_sidecar_symlink(&plan.path)?;
    let destination_lock = if plan.action == HookSidecarAction::Noop {
        None
    } else {
        let mut destination_lock = crate::destination_lock::acquire(&plan.path)?;
        #[cfg(test)]
        AFTER_ACQUIRE.with(|hook| {
            if let Some(hook) = hook.borrow_mut().take() {
                hook();
            }
        });
        // A write replaces or creates the file, so its parent must exist and
        // be locked before the comparisons below; a removal creates nothing.
        // The lock may sit on a farther ancestor while the parent was
        // missing, also when another writer created the parent meanwhile.
        if plan.desired_bytes.is_some()
            && let Some(parent) = plan.path.parent()
        {
            fs::create_dir_all(parent)?;
        }
        destination_lock.lock_parent()?;
        Some(destination_lock)
    };
    fs::create_dir_all(&paths.hooks_dir)?;
    let manifest_path = paths
        .hooks_dir
        .join("projections")
        .join(format!("{}.json", projection.fingerprint));
    if !manifest_path.exists() {
        let mut manifest = serde_json::to_vec_pretty(&projection.dispatcher_manifest)?;
        manifest.push(b'\n');
        write_atomic(&manifest_path, &manifest, || Ok(()))?;
    }
    // Compared once before the write work, so a stale plan writes no
    // temporary file, and again right before the replace or removal.
    ensure_unchanged(&plan.path, &plan.observed_hash)?;
    if let Some(destination_lock) = &destination_lock {
        plan.lock_warning = destination_lock
            .warning()
            .map(|warning| warning.to_string());
        write_or_remove(&plan.path, plan.desired_bytes.as_deref(), || {
            ensure_unchanged(&plan.path, &plan.observed_hash)
        })?;
    }
    let wrote = destination_lock.is_some();
    let applied_hash = hash_optional(plan.desired_bytes.as_deref());
    // Only a write is rolled back; a no-op wrote nothing. The rollback
    // compares the native file with the bytes this run wrote right before
    // it restores the planned bytes: a file another program changed since
    // is left as it is, and the error says so.
    let roll_back = |plan: &HookSidecarPlan, error: DaloError| -> DaloError {
        if !wrote {
            return error;
        }
        match write_or_remove(&plan.path, plan.observed_bytes.as_deref(), || {
            ensure_unchanged(&plan.path, &applied_hash)
        }) {
            Ok(()) => error,
            Err(rollback) => DaloError::StateError {
                reason: format!(
                    "{error}; native hook sidecar `{}` was not rolled back: {rollback}",
                    plan.path.display()
                ),
            },
        }
    };
    let mut state = match read_state(paths) {
        Ok(state) => state,
        Err(error) => return Err(roll_back(&plan, error)),
    };
    state.entries.retain(|entry| {
        !(entry.provider == plan.provider && same_sidecar(&entry.path, &plan.path))
    });
    if !plan.owned_hooks.is_empty() {
        state.entries.push(HookSidecarState {
            provider: plan.provider,
            path: plan.path.clone(),
            projection_fingerprint: plan.projection_fingerprint.clone(),
            applied_file_hash: applied_hash.clone(),
            created_file: plan.created_file,
            owned_hooks: plan.owned_hooks.clone(),
        });
        state.entries.sort_by(|left, right| {
            format!("{:?}", left.provider)
                .cmp(&format!("{:?}", right.provider))
                .then(left.path.cmp(&right.path))
        });
    }
    if let Err(error) = write_state(paths, &state) {
        return Err(roll_back(&plan, error));
    }
    Ok(plan)
}

/// Refuses when the native file at `path` no longer hashes to `observed`,
/// the hash the plan read.
fn ensure_unchanged(path: &Path, observed: &str) -> DaloResult<()> {
    #[cfg(test)]
    BEFORE_COMPARE.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook();
        }
    });
    reject_sidecar_symlink(path)?;
    let current = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if hash_optional(current.as_deref()) != observed {
        return Err(DaloError::StateError {
            reason: format!(
                "concurrent edit detected for native hook sidecar `{}`; refusing to overwrite",
                path.display()
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Runs once on this thread right after [`apply_sidecar`] took the
    /// destination lock, so a test can create the parent and a file there.
    static AFTER_ACQUIRE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
    /// Runs on this thread right before each comparison of the native file
    /// with the planned hash reads the file.
    static BEFORE_COMPARE: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

fn read_state(paths: &StorePaths) -> DaloResult<HookSidecarStateFile> {
    match fs::read(&paths.hook_state_file) {
        Ok(bytes) => {
            let state: HookSidecarStateFile =
                serde_json::from_slice(&bytes).map_err(|error| DaloError::StateError {
                    reason: format!("malformed hook ownership state: {error}"),
                })?;
            if state.schema_version != SIDECAR_STATE_SCHEMA_VERSION {
                return Err(DaloError::StateError {
                    reason: format!(
                        "unsupported hook ownership schema {} (supported: {})",
                        state.schema_version, SIDECAR_STATE_SCHEMA_VERSION
                    ),
                });
            }
            Ok(state)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(HookSidecarStateFile {
            schema_version: SIDECAR_STATE_SCHEMA_VERSION,
            entries: Vec::new(),
        }),
        Err(error) => Err(DaloError::IoAt {
            op: "read",
            path: paths.hook_state_file.clone(),
            source: error,
        }),
    }
}

fn write_state(paths: &StorePaths, state: &HookSidecarStateFile) -> DaloResult<()> {
    let mut bytes = serde_json::to_vec_pretty(state)?;
    bytes.push(b'\n');
    if fs::read(&paths.hook_state_file).is_ok_and(|existing| existing == bytes) {
        return Ok(());
    }
    write_atomic(&paths.hook_state_file, &bytes, || Ok(()))
}

fn sidecar_section_key(provider: HookProvider) -> &'static str {
    match provider {
        HookProvider::Codex | HookProvider::Claude => "hooks",
        HookProvider::Antigravity => "dalo",
    }
}

fn remove_owned_groups(
    root: &mut Value,
    provider: HookProvider,
    owned: &BTreeMap<String, Vec<Value>>,
    path: &Path,
) -> DaloResult<()> {
    let section_key = sidecar_section_key(provider);
    let Some(root_object) = root.as_object_mut() else {
        unreachable!("caller validates root object");
    };
    let Some(hooks) = root_object
        .get_mut(section_key)
        .and_then(Value::as_object_mut)
    else {
        return Err(native_drift(path, "owned hooks section is missing"));
    };
    for (event, groups) in owned {
        let Some(native_groups) = hooks.get_mut(event).and_then(Value::as_array_mut) else {
            return Err(native_drift(
                path,
                &format!("owned event `{event}` is missing"),
            ));
        };
        for group in groups {
            let matches = native_groups
                .iter()
                .enumerate()
                .filter_map(|(index, candidate)| (candidate == group).then_some(index))
                .collect::<Vec<_>>();
            if matches.len() != 1 {
                return Err(native_drift(
                    path,
                    &format!("owned event `{event}` was externally changed"),
                ));
            }
            native_groups.remove(matches[0]);
        }
    }
    for event in owned.keys() {
        if hooks
            .get(event)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            hooks.remove(event);
        }
    }
    if hooks.is_empty() && !owned.is_empty() {
        root_object.remove(section_key);
    }
    Ok(())
}

/// Splice only the top-level `section_key` member in `original` so every
/// user-authored key outside Dalo's section keeps its original order,
/// whitespace, and formatting byte-for-byte. Returns `None` if `original`
/// cannot be spliced safely or does not round-trip to `expected_root`.
fn splice_top_level_section(
    original: &str,
    section_key: &str,
    desired_section: Option<&Value>,
    expected_root: &Value,
) -> Option<Vec<u8>> {
    let obj = scan_top_level_object(original)?;
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let indent = detect_top_level_indent(original, &obj);
    let existing_indices = obj
        .members
        .iter()
        .enumerate()
        .filter_map(|(index, member)| (member.key == section_key).then_some(index))
        .collect::<Vec<_>>();
    // Refuse to splice duplicate top-level keys; fall back to full rewrite.
    if existing_indices.len() > 1 {
        return None;
    }

    let spliced = match (existing_indices.first().copied(), desired_section) {
        (Some(index), Some(value)) => {
            let member = &obj.members[index];
            let formatted_value = format_indented_json(value, &indent, newline)?;
            let mut out = String::with_capacity(original.len() + formatted_value.len());
            out.push_str(&original[..member.value_start]);
            out.push_str(&formatted_value);
            out.push_str(&original[member.value_end..]);
            out
        }
        (Some(index), None) => {
            if obj.members.len() == 1 {
                return None;
            }
            let member = &obj.members[index];
            let mut out = String::with_capacity(original.len());
            if index + 1 < obj.members.len() {
                let next = &obj.members[index + 1];
                let cut_start = line_indent_start(original, member.key_start);
                let cut_end = line_indent_start(original, next.key_start);
                out.push_str(&original[..cut_start]);
                out.push_str(&original[cut_end..]);
            } else {
                let prev = &obj.members[index - 1];
                out.push_str(&original[..prev.value_end]);
                out.push_str(&original[member.value_end..]);
            }
            out
        }
        (None, Some(value)) => {
            let key_json = serde_json::to_string(section_key).ok()?;
            let formatted_value = format_indented_json(value, &indent, newline)?;
            if let Some(last) = obj.members.last() {
                let mut out = String::with_capacity(original.len() + formatted_value.len() + 32);
                out.push_str(&original[..last.value_end]);
                out.push(',');
                out.push_str(newline);
                out.push_str(&indent);
                out.push_str(&key_json);
                out.push_str(": ");
                out.push_str(&formatted_value);
                out.push_str(&original[last.value_end..]);
                out
            } else {
                let mut out = String::with_capacity(formatted_value.len() + 32);
                out.push_str(&original[..obj.open_brace]);
                out.push('{');
                out.push_str(newline);
                out.push_str(&indent);
                out.push_str(&key_json);
                out.push_str(": ");
                out.push_str(&formatted_value);
                out.push_str(newline);
                out.push('}');
                out.push_str(&original[obj.close_brace + 1..]);
                out
            }
        }
        (None, None) => original.to_owned(),
    };

    let parsed: Value = serde_json::from_str(&spliced).ok()?;
    if &parsed == expected_root {
        Some(spliced.into_bytes())
    } else {
        None
    }
}

struct TopLevelObject {
    open_brace: usize,
    close_brace: usize,
    members: Vec<TopLevelMember>,
}

struct TopLevelMember {
    key: String,
    key_start: usize,
    value_start: usize,
    value_end: usize,
}

fn line_indent_start(text: &str, position: usize) -> usize {
    let bytes = text.as_bytes();
    let mut cursor = position;
    while cursor > 0 && matches!(bytes[cursor - 1], b' ' | b'\t') {
        cursor -= 1;
    }
    cursor
}

fn detect_top_level_indent(original: &str, obj: &TopLevelObject) -> String {
    if let Some(first) = obj.members.first() {
        let start = line_indent_start(original, first.key_start);
        if start < first.key_start
            && (start == 0 || matches!(original.as_bytes()[start - 1], b'\n' | b'\r'))
        {
            return original[start..first.key_start].to_owned();
        }
    }
    "  ".to_owned()
}

fn format_indented_json(value: &Value, indent: &str, newline: &str) -> Option<String> {
    let pretty = serde_json::to_string_pretty(value).ok()?;
    let mut lines = pretty.split('\n');
    let mut out = String::with_capacity(pretty.len() + indent.len() * 8);
    if let Some(first) = lines.next() {
        out.push_str(first);
    }
    for line in lines {
        out.push_str(newline);
        out.push_str(indent);
        out.push_str(line);
    }
    Some(out)
}

fn scan_top_level_object(source: &str) -> Option<TopLevelObject> {
    let bytes = source.as_bytes();
    let mut cursor = skip_json_ws(bytes, 0);
    if bytes.get(cursor) != Some(&b'{') {
        return None;
    }
    let open_brace = cursor;
    cursor = skip_json_ws(bytes, cursor + 1);
    let mut members = Vec::new();
    if bytes.get(cursor) == Some(&b'}') {
        return Some(TopLevelObject {
            open_brace,
            close_brace: cursor,
            members,
        });
    }
    loop {
        let key_start = cursor;
        let key_end = scan_json_string(bytes, key_start)?;
        let key: String = serde_json::from_str(&source[key_start..key_end]).ok()?;
        cursor = skip_json_ws(bytes, key_end);
        if bytes.get(cursor) != Some(&b':') {
            return None;
        }
        let value_start = skip_json_ws(bytes, cursor + 1);
        let value_end = scan_json_value(bytes, value_start)?;
        members.push(TopLevelMember {
            key,
            key_start,
            value_start,
            value_end,
        });
        cursor = skip_json_ws(bytes, value_end);
        match bytes.get(cursor) {
            Some(b',') => {
                cursor = skip_json_ws(bytes, cursor + 1);
            }
            Some(b'}') => {
                return Some(TopLevelObject {
                    open_brace,
                    close_brace: cursor,
                    members,
                });
            }
            _ => return None,
        }
    }
}

fn skip_json_ws(bytes: &[u8], mut cursor: usize) -> usize {
    while matches!(bytes.get(cursor), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        cursor += 1;
    }
    cursor
}

fn scan_json_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut cursor = start + 1;
    while let Some(&byte) = bytes.get(cursor) {
        match byte {
            b'"' => return Some(cursor + 1),
            b'\\' => {
                cursor += 2;
            }
            _ => cursor += 1,
        }
    }
    None
}

fn scan_json_value(bytes: &[u8], start: usize) -> Option<usize> {
    match bytes.get(start)? {
        b'"' => scan_json_string(bytes, start),
        b'{' => {
            let mut cursor = skip_json_ws(bytes, start + 1);
            if bytes.get(cursor) == Some(&b'}') {
                return Some(cursor + 1);
            }
            loop {
                let key_end = scan_json_string(bytes, cursor)?;
                cursor = skip_json_ws(bytes, key_end);
                if bytes.get(cursor) != Some(&b':') {
                    return None;
                }
                cursor = skip_json_ws(bytes, cursor + 1);
                cursor = scan_json_value(bytes, cursor)?;
                cursor = skip_json_ws(bytes, cursor);
                match bytes.get(cursor) {
                    Some(b',') => cursor = skip_json_ws(bytes, cursor + 1),
                    Some(b'}') => return Some(cursor + 1),
                    _ => return None,
                }
            }
        }
        b'[' => {
            let mut cursor = skip_json_ws(bytes, start + 1);
            if bytes.get(cursor) == Some(&b']') {
                return Some(cursor + 1);
            }
            loop {
                cursor = scan_json_value(bytes, cursor)?;
                cursor = skip_json_ws(bytes, cursor);
                match bytes.get(cursor) {
                    Some(b',') => cursor = skip_json_ws(bytes, cursor + 1),
                    Some(b']') => return Some(cursor + 1),
                    _ => return None,
                }
            }
        }
        b't' => bytes
            .get(start..start + 4)
            .filter(|s| *s == b"true")
            .map(|_| start + 4),
        b'f' => bytes
            .get(start..start + 5)
            .filter(|s| *s == b"false")
            .map(|_| start + 5),
        b'n' => bytes
            .get(start..start + 4)
            .filter(|s| *s == b"null")
            .map(|_| start + 4),
        b'-' | b'0'..=b'9' => {
            let mut cursor = start;
            while matches!(
                bytes.get(cursor),
                Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            ) {
                cursor += 1;
            }
            Some(cursor)
        }
        _ => None,
    }
}

fn append_owned_groups(
    root: &mut Value,
    provider: HookProvider,
    owned: &BTreeMap<String, Vec<Value>>,
) -> DaloResult<()> {
    if owned.is_empty() {
        return Ok(());
    }
    let section_key = sidecar_section_key(provider);
    let root_object = root.as_object_mut().expect("caller validates root object");
    let hooks = root_object
        .entry(section_key)
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| DaloError::StateError {
            reason: "native `hooks` key exists but is not a JSON object".to_owned(),
        })?;
    for (event, groups) in owned {
        let native_groups = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or_else(|| DaloError::StateError {
                reason: format!("native hook event `{event}` exists but is not an array"),
            })?;
        native_groups.extend(groups.iter().cloned());
    }
    Ok(())
}

fn contains_untracked_dalo_dispatcher(root: &Value) -> bool {
    serde_json::to_string(root).is_ok_and(|content| {
        content.contains("--projection") && content.contains("dispatch") && content.contains("hook")
    })
}

fn native_drift(path: &Path, detail: &str) -> DaloError {
    DaloError::StateError {
        reason: format!(
            "native hook drift in `{}`: {detail}; refusing implicit overwrite",
            path.display()
        ),
    }
}

fn hash_optional(bytes: Option<&[u8]>) -> String {
    match bytes {
        Some(bytes) => Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        None => "missing".to_owned(),
    }
}

fn reject_sidecar_symlink(path: &Path) -> DaloResult<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(DaloError::StateError {
            reason: format!(
                "native hook sidecar `{}` is a symlink; refusing to replace it",
                path.display()
            ),
        }),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Writes `bytes` to `path`, or removes it for `None`. `before_replace` runs
/// right before the rename over `path` or the removal; its error leaves
/// `path` untouched.
fn write_or_remove(
    path: &Path,
    bytes: Option<&[u8]>,
    before_replace: impl FnOnce() -> DaloResult<()>,
) -> DaloResult<()> {
    reject_sidecar_symlink(path)?;
    match bytes {
        Some(bytes) => write_atomic(path, bytes, before_replace),
        None => {
            before_replace()?;
            match fs::remove_file(path) {
                Ok(()) => {
                    sync_parent(path)?;
                    Ok(())
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            }
        }
    }
}

/// Publishes `bytes` at `path` through a synced temporary file in the same
/// directory; `before_persist` runs right before the rename, and its error
/// leaves `path` untouched.
fn write_atomic(
    path: &Path,
    bytes: &[u8],
    before_persist: impl FnOnce() -> DaloResult<()>,
) -> DaloResult<()> {
    let parent = path.parent().ok_or_else(|| DaloError::InvalidArgument {
        reason: format!("sidecar path `{}` has no parent", path.display()),
    })?;
    fs::create_dir_all(parent).io_context("create directory", parent)?;
    store_io::write_atomic(
        path,
        bytes,
        None,
        Persist::Replace,
        |_| before_persist(),
        |source| DaloError::IoAt {
            op: "write",
            path: path.to_path_buf(),
            source,
        },
    )??;
    Ok(())
}

fn sync_parent(path: &Path) -> DaloResult<()> {
    if let Some(parent) = path.parent() {
        fs::File::open(parent)
            .io_context("open directory", parent)?
            .sync_all()
            .io_context("sync directory", parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (tempfile::TempDir, StorePaths) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        crate::store::init_store(root.clone(), false).unwrap();
        (temp, StorePaths::new(root))
    }

    fn projection(provider: HookProvider, fingerprint: &str, marker: &str) -> NativeHookProjection {
        let mut hooks = BTreeMap::new();
        if !marker.is_empty() {
            hooks.insert(
                "PreToolUse".to_owned(),
                vec![json!({
                    "matcher": "^(?:Bash)$",
                    "hooks": [{
                        "type": "command",
                        "command": "/dalo",
                        "args": ["hook", "dispatch", "--projection", marker]
                    }]
                })],
            );
        }
        NativeHookProjection {
            provider,
            provider_version: provider.baseline().to_owned(),
            fingerprint: fingerprint.to_owned(),
            portable_hooks: usize::from(!marker.is_empty()),
            hooks,
            dispatcher_manifest: json!({"schema_version": 1, "hooks": []}),
        }
    }

    #[cfg(unix)]
    #[test]
    fn final_symlinks_are_rejected_before_plan_and_after_swap() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("hooks.json");
        let foreign = temp.path().join("foreign.json");
        fs::write(&foreign, "{}").unwrap();
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        std::os::unix::fs::symlink(&foreign, &sidecar).unwrap();
        assert!(plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).is_err());
        fs::remove_file(&sidecar).unwrap();
        fs::write(&sidecar, "{}").unwrap();
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        fs::remove_file(&sidecar).unwrap();
        std::os::unix::fs::symlink(&foreign, &sidecar).unwrap();
        assert!(apply_sidecar(&paths, &desired, plan, false).is_err());
        assert!(
            fs::symlink_metadata(&sidecar)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&foreign).unwrap(), "{}");
    }

    #[cfg(unix)]
    #[test]
    fn aliased_directories_share_ownership() {
        let (temp, paths) = fixture();
        let root = temp.path().join("real");
        fs::create_dir(&root).unwrap();
        let alias = temp.path().join("alias");
        std::os::unix::fs::symlink(&root, &alias).unwrap();
        let sidecar = root.join("hooks.json");
        let aliased_sidecar = alias.join("hooks.json");
        let first = projection(HookProvider::Codex, &"11".repeat(32), "one");
        apply_sidecar(
            &paths,
            &first,
            plan_sidecar(&paths, HookProvider::Codex, &sidecar, &first).unwrap(),
            false,
        )
        .unwrap();
        let second = projection(HookProvider::Codex, &"22".repeat(32), "two");
        apply_sidecar(
            &paths,
            &second,
            plan_sidecar(&paths, HookProvider::Codex, &aliased_sidecar, &second).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(owned_sidecars(&paths).unwrap().len(), 1);
        assert!(same_sidecar(&sidecar, &aliased_sidecar));
    }

    #[test]
    fn create_update_and_uninstall_remove_a_dalo_created_sidecar() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let dry_run = apply_sidecar(
            &paths,
            &desired,
            plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap(),
            true,
        )
        .unwrap();
        assert_eq!(dry_run.action, HookSidecarAction::Create);
        assert!(!sidecar.exists());

        let created = apply_sidecar(
            &paths,
            &desired,
            plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(created.action, HookSidecarAction::Create);
        let initial = fs::read(&sidecar).unwrap();
        let noop = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        assert_eq!(noop.action, HookSidecarAction::Noop);

        let updated = projection(HookProvider::Codex, &"22".repeat(32), "two");
        apply_sidecar(
            &paths,
            &updated,
            plan_sidecar(&paths, HookProvider::Codex, &sidecar, &updated).unwrap(),
            false,
        )
        .unwrap();

        let empty = projection(HookProvider::Codex, &"33".repeat(32), "");
        let removed = apply_sidecar(
            &paths,
            &empty,
            plan_sidecar(&paths, HookProvider::Codex, &sidecar, &empty).unwrap(),
            false,
        )
        .unwrap();
        assert_eq!(removed.action, HookSidecarAction::Remove);
        assert!(!sidecar.exists());
        assert!(!initial.is_empty());
    }

    #[test]
    fn empty_projection_preserves_an_unowned_empty_sidecar() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("claude/settings.json");
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        fs::write(&sidecar, "{}").unwrap();
        let empty = projection(HookProvider::Claude, &"11".repeat(32), "");

        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &empty).unwrap();
        assert_eq!(plan.action, HookSidecarAction::Noop);

        apply_sidecar(&paths, &empty, plan, false).unwrap();
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "{}");
    }

    #[test]
    fn adopted_empty_sidecar_is_restored_after_the_last_hook_is_removed() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("claude/settings.json");
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        fs::write(&sidecar, "{}").unwrap();
        let first = projection(HookProvider::Claude, &"11".repeat(32), "one");
        apply_sidecar(
            &paths,
            &first,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &first).unwrap(),
            false,
        )
        .unwrap();

        let updated = projection(HookProvider::Claude, &"22".repeat(32), "two");
        apply_sidecar(
            &paths,
            &updated,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &updated).unwrap(),
            false,
        )
        .unwrap();

        let empty = projection(HookProvider::Claude, &"33".repeat(32), "");
        let removed = apply_sidecar(
            &paths,
            &empty,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &empty).unwrap(),
            false,
        )
        .unwrap();

        assert_eq!(removed.action, HookSidecarAction::Update);
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "{}");
    }

    #[test]
    fn update_preserves_foreign_settings_and_new_concurrent_edits() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("claude/settings.json");
        fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        fs::write(
            &sidecar,
            br#"{"permissions":{"allow":["Read"]},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"foreign"}]}]}}"#,
        )
        .unwrap();
        let first = projection(HookProvider::Claude, &"11".repeat(32), "one");
        apply_sidecar(
            &paths,
            &first,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &first).unwrap(),
            false,
        )
        .unwrap();

        let mut externally_edited: Value =
            serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        externally_edited["theme"] = json!("dark");
        fs::write(
            &sidecar,
            serde_json::to_vec_pretty(&externally_edited).unwrap(),
        )
        .unwrap();
        let second = projection(HookProvider::Claude, &"22".repeat(32), "two");
        apply_sidecar(
            &paths,
            &second,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &second).unwrap(),
            false,
        )
        .unwrap();
        let result: Value = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(result["permissions"]["allow"][0], "Read");
        assert_eq!(result["theme"], "dark");
        assert_eq!(result["hooks"]["Stop"][0]["hooks"][0]["command"], "foreign");
        assert_eq!(
            result["hooks"]["PreToolUse"][0]["hooks"][0]["args"][3],
            "two"
        );
    }

    #[test]
    fn malformed_sidecar_owned_drift_and_untracked_dispatcher_block() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, "not json").unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        assert!(plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).is_err());

        fs::write(
            &sidecar,
            br#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"dalo hook dispatch --projection orphan"}]}]}}"#,
        )
        .unwrap();
        assert!(plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).is_err());

        fs::remove_file(&sidecar).unwrap();
        apply_sidecar(
            &paths,
            &desired,
            plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap(),
            false,
        )
        .unwrap();
        let mut changed: Value = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        changed["hooks"]["PreToolUse"][0]["matcher"] = json!("changed");
        fs::write(&sidecar, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).is_err());
    }

    #[test]
    fn compare_and_swap_rejects_a_post_plan_edit() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, "{}").unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap();
        fs::write(&sidecar, r#"{"external":true}"#).unwrap();
        assert!(apply_sidecar(&paths, &desired, plan, false).is_err());
        assert_eq!(
            fs::read_to_string(&sidecar).unwrap(),
            r#"{"external":true}"#
        );
    }

    #[test]
    fn state_write_failure_rolls_native_file_back() {
        let (temp, mut paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, r#"{"foreign":true}"#).unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap();
        let original = fs::read(&sidecar).unwrap();
        paths.hook_state_file = temp.path().join("state-as-directory");
        fs::create_dir(&paths.hook_state_file).unwrap();

        assert!(apply_sidecar(&paths, &desired, plan, false).is_err());
        assert_eq!(fs::read(&sidecar).unwrap(), original);
    }

    #[test]
    fn a_rollback_leaves_a_file_changed_after_the_write() {
        use std::cell::Cell;

        let (temp, mut paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, r#"{"foreign":true}"#).unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap();
        paths.hook_state_file = temp.path().join("state-as-directory");
        fs::create_dir(&paths.hook_state_file).unwrap();
        // The first two comparisons guard the write; the third guards the
        // rollback, after another program changed the written file.
        let calls = Cell::new(0);
        let late = sidecar.clone();
        let _hook = before_compare(move || {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                fs::write(&late, r#"{"user":true}"#).unwrap();
            }
        });
        let error = apply_sidecar(&paths, &desired, plan, false).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("was not rolled back"), "{message}");
        assert!(message.contains("concurrent edit"), "{message}");
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), r#"{"user":true}"#);
    }

    #[test]
    fn a_rollback_of_a_create_leaves_a_file_changed_after_the_write() {
        use std::cell::Cell;

        let (temp, mut paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        assert_eq!(plan.action, HookSidecarAction::Create);
        paths.hook_state_file = temp.path().join("state-as-directory");
        fs::create_dir(&paths.hook_state_file).unwrap();
        let calls = Cell::new(0);
        let late = sidecar.clone();
        let _hook = before_compare(move || {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                fs::write(&late, r#"{"user":true}"#).unwrap();
            }
        });
        let error = apply_sidecar(&paths, &desired, plan, false).unwrap_err();
        assert!(error.to_string().contains("was not rolled back"), "{error}");
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), r#"{"user":true}"#);
    }

    fn after_acquire(hook: impl FnOnce() + 'static) {
        AFTER_ACQUIRE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    #[test]
    fn a_parent_created_by_a_concurrent_writer_is_compared_before_writing() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        assert_eq!(plan.action, HookSidecarAction::Create);
        let concurrent = sidecar.clone();
        after_acquire(move || {
            // The lock sits on the ancestor; the parent appears now.
            assert!(crate::destination_lock::parent_is_locked(
                concurrent.parent().unwrap()
            ));
            fs::create_dir(concurrent.parent().unwrap()).unwrap();
            fs::write(&concurrent, r#"{"concurrent":true}"#).unwrap();
        });
        let error = apply_sidecar(&paths, &desired, plan, false).unwrap_err();
        assert!(error.to_string().contains("concurrent edit"), "{error}");
        assert_eq!(
            fs::read_to_string(&sidecar).unwrap(),
            r#"{"concurrent":true}"#
        );
    }

    /// Runs `hook` right before each comparison of [`apply_sidecar`] reads
    /// the native file, until the returned value is dropped.
    fn before_compare(hook: impl FnMut() + 'static) -> impl Drop {
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                BEFORE_COMPARE.with(|slot| *slot.borrow_mut() = None);
            }
        }
        BEFORE_COMPARE.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        Clear
    }

    #[test]
    fn every_comparison_of_a_write_runs_under_the_parent_lock() {
        use std::cell::Cell;
        use std::rc::Rc;

        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let comparisons = Rc::new(Cell::new(0));
        let _hook = {
            let comparisons = Rc::clone(&comparisons);
            let sidecar = sidecar.clone();
            before_compare(move || {
                assert!(
                    crate::destination_lock::parent_is_locked(&sidecar),
                    "the parent is locked when the file is compared"
                );
                comparisons.set(comparisons.get() + 1);
            })
        };
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let empty = projection(HookProvider::Codex, &"22".repeat(32), "");
        // A create in a missing parent, an update and a removal each compare
        // before the write work and right before the replace or removal.
        for (wanted, action) in [
            (&desired, HookSidecarAction::Create),
            (
                &projection(HookProvider::Codex, &"33".repeat(32), "two"),
                HookSidecarAction::Update,
            ),
            (&empty, HookSidecarAction::Remove),
        ] {
            comparisons.set(0);
            let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, wanted).unwrap();
            assert_eq!(plan.action, action);
            apply_sidecar(&paths, wanted, plan, false).unwrap();
            assert_eq!(comparisons.get(), 2, "{action}");
        }
        assert!(!sidecar.exists());
    }

    #[test]
    fn a_change_right_before_the_replace_is_refused() {
        use std::cell::Cell;

        let (temp, paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, "{}").unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap();
        // The second comparison runs after the temporary file is synced,
        // right before the rename: another program writes the file there.
        let calls = Cell::new(0);
        let late = sidecar.clone();
        let _hook = before_compare(move || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                fs::write(&late, r#"{"late":true}"#).unwrap();
            }
        });
        let error = apply_sidecar(&paths, &desired, plan, false).unwrap_err();
        assert!(error.to_string().contains("concurrent edit"), "{error}");
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), r#"{"late":true}"#);
        // The temporary file is gone and the state records nothing.
        let names: Vec<_> = fs::read_dir(temp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|name| !name.to_string_lossy().starts_with(".tmp")),
            "{names:?}"
        );
        assert!(owned_sidecars(&paths).unwrap().is_empty());
    }

    #[test]
    fn a_noop_takes_no_destination_lock_and_still_compares() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        apply_sidecar(&paths, &desired, plan, false).unwrap();
        let written = fs::read(&sidecar).unwrap();

        // Every lock call would fail, and another writer holds the lock: a
        // no-op neither waits nor fails, and compares unlocked.
        let _holder = crate::destination_lock::acquire(&sidecar).unwrap();
        let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::IO);
        let noop = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        assert_eq!(noop.action, HookSidecarAction::Noop);
        let started = std::time::Instant::now();
        let applied = apply_sidecar(&paths, &desired, noop, false).unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert!(applied.lock_warning().is_none());
        assert_eq!(fs::read(&sidecar).unwrap(), written);

        // A change after planning is still refused, and nothing is rolled
        // back over it.
        let noop = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        fs::write(&sidecar, r#"{"external":true}"#).unwrap();
        let error = apply_sidecar(&paths, &desired, noop, false).unwrap_err();
        assert!(error.to_string().contains("concurrent edit"), "{error}");
        assert_eq!(
            fs::read_to_string(&sidecar).unwrap(),
            r#"{"external":true}"#
        );
    }

    #[test]
    fn a_noop_whose_state_write_fails_writes_no_native_file() {
        use std::os::unix::fs::MetadataExt;

        let (temp, paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, "{}").unwrap();
        let empty = projection(HookProvider::Claude, &"11".repeat(32), "");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &empty).unwrap();
        assert_eq!(plan.action, HookSidecarAction::Noop);
        let mut broken = paths;
        broken.hook_state_file = temp.path().join("state-as-directory");
        fs::create_dir(&broken.hook_state_file).unwrap();
        let before = fs::metadata(&sidecar).unwrap();
        assert!(apply_sidecar(&broken, &empty, plan, false).is_err());
        let after = fs::metadata(&sidecar).unwrap();
        assert_eq!(before.ino(), after.ino(), "the file was not replaced");
    }

    #[cfg(unix)]
    #[test]
    fn a_noop_in_a_directory_that_cannot_be_opened_succeeds() {
        use std::os::unix::fs::PermissionsExt;
        let (temp, paths) = fixture();
        let closed = temp.path().join("closed");
        fs::create_dir(&closed).unwrap();
        let sidecar = closed.join("settings.json");
        fs::write(&sidecar, "{}").unwrap();
        let empty = projection(HookProvider::Claude, &"11".repeat(32), "");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &empty).unwrap();
        assert_eq!(plan.action, HookSidecarAction::Noop);
        // Searchable but not readable: a write could not lock it.
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o300)).unwrap();
        let result = apply_sidecar(&paths, &empty, plan, false);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.unwrap().lock_warning().is_none());
    }

    #[test]
    fn a_write_creates_the_parent_and_a_noop_creates_nothing() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        let mut broken = paths.clone();
        // The state write fails after the file was written: the rollback
        // removes the created file and keeps the created parent.
        broken.hook_state_file = temp.path().join("state-as-directory");
        fs::create_dir(&broken.hook_state_file).unwrap();
        assert!(apply_sidecar(&broken, &desired, plan, false).is_err());
        assert!(sidecar.parent().unwrap().is_dir());
        assert!(!sidecar.exists(), "the created file is rolled back");

        // A removal of a missing file creates nothing.
        let empty = projection(HookProvider::Codex, &"22".repeat(32), "");
        let missing = temp.path().join("never/hooks.json");
        let noop = plan_sidecar(&paths, HookProvider::Codex, &missing, &empty).unwrap();
        assert_eq!(noop.action, HookSidecarAction::Noop);
        apply_sidecar(&paths, &empty, noop, false).unwrap();
        assert!(!missing.parent().unwrap().exists());
    }

    #[test]
    fn an_unsupported_lock_writes_with_one_warning_and_still_compares() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("codex/hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::OPNOTSUPP);
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        let applied = apply_sidecar(&paths, &desired, plan, false).unwrap();
        let warning = applied.lock_warning().unwrap();
        assert!(
            warning.contains(&sidecar.display().to_string()),
            "{warning}"
        );
        assert!(warning.contains("does not support"), "{warning}");
        assert!(sidecar.is_file());

        // A no-op writes nothing and warns about nothing.
        let noop = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        assert_eq!(noop.action, HookSidecarAction::Noop);
        assert!(
            apply_sidecar(&paths, &desired, noop, false)
                .unwrap()
                .lock_warning()
                .is_none()
        );

        // A concurrent change is still refused by the comparison.
        let updated = projection(HookProvider::Codex, &"22".repeat(32), "two");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &updated).unwrap();
        fs::write(&sidecar, r#"{"external":true}"#).unwrap();
        let error = apply_sidecar(&paths, &updated, plan, false).unwrap_err();
        assert!(error.to_string().contains("concurrent edit"), "{error}");
        assert_eq!(
            fs::read_to_string(&sidecar).unwrap(),
            r#"{"external":true}"#
        );
    }

    #[test]
    fn a_lock_busy_after_the_retries_writes_with_one_warning() {
        let (temp, paths) = fixture();
        let sidecar = temp.path().join("settings.json");
        fs::write(&sidecar, "{}").unwrap();
        let desired = projection(HookProvider::Claude, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Claude, &sidecar, &desired).unwrap();
        let _holder = crate::destination_lock::acquire(&sidecar).unwrap();
        let applied = apply_sidecar(&paths, &desired, plan, false).unwrap();
        let warning = applied.lock_warning().unwrap();
        assert!(
            warning.contains(&sidecar.display().to_string()),
            "{warning}"
        );
        assert!(warning.contains("still busy"), "{warning}");
        assert!(fs::read_to_string(&sidecar).unwrap().contains("PreToolUse"));
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_error_names_the_destination() {
        use std::os::unix::fs::PermissionsExt;
        let (temp, paths) = fixture();
        let closed = temp.path().join("closed");
        fs::create_dir(&closed).unwrap();
        let sidecar = closed.join("hooks.json");
        let desired = projection(HookProvider::Codex, &"11".repeat(32), "one");
        let plan = plan_sidecar(&paths, HookProvider::Codex, &sidecar, &desired).unwrap();
        // Searchable but not readable: the directory cannot be opened to lock.
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o300)).unwrap();
        let readable = fs::File::open(&closed).is_ok();
        let result = apply_sidecar(&paths, &desired, plan, false);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        if readable {
            return; // a privileged user opens the directory anyway
        }
        let error = result.unwrap_err();
        assert!(
            error.to_string().contains(&sidecar.display().to_string()),
            "{error}"
        );
        assert!(!sidecar.exists());
    }

    #[test]
    fn one_provider_conflict_does_not_corrupt_the_other_projection() {
        let (temp, paths) = fixture();
        let codex_path = temp.path().join("codex/hooks.json");
        let claude_path = temp.path().join("claude/settings.json");
        let codex = projection(HookProvider::Codex, &"11".repeat(32), "codex");
        apply_sidecar(
            &paths,
            &codex,
            plan_sidecar(&paths, HookProvider::Codex, &codex_path, &codex).unwrap(),
            false,
        )
        .unwrap();
        let codex_bytes = fs::read(&codex_path).unwrap();

        fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
        fs::write(&claude_path, "malformed").unwrap();
        let claude = projection(HookProvider::Claude, &"22".repeat(32), "claude");
        assert!(plan_sidecar(&paths, HookProvider::Claude, &claude_path, &claude).is_err());
        assert_eq!(fs::read(&codex_path).unwrap(), codex_bytes);
        assert_eq!(fs::read_to_string(&claude_path).unwrap(), "malformed");
    }

    #[test]
    fn sidecar_updates_preserve_user_key_order_and_empty_user_events() {
        let (temp, paths) = fixture();
        let settings_path = temp.path().join("claude/settings.json");
        fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
        let original = concat!(
            "{\n",
            "  \"permissions\": {\"allow\": [\"Read\"]},\n",
            "  \"model\": \"sonnet\",\n",
            "  \"env\": {\n",
            "    \"ZED\": \"1\",\n",
            "    \"ALPHA\": \"2\"\n",
            "  },\n",
            "  \"hooks\": {\n",
            "    \"Notification\": []\n",
            "  },\n",
            "  \"cleanupPeriodDays\": 30\n",
            "}\n"
        );
        fs::write(&settings_path, original).unwrap();

        let desired = projection(HookProvider::Claude, &"11".repeat(32), "first");
        apply_sidecar(
            &paths,
            &desired,
            plan_sidecar(&paths, HookProvider::Claude, &settings_path, &desired).unwrap(),
            false,
        )
        .unwrap();
        let after_add = fs::read_to_string(&settings_path).unwrap();
        let perm_pos = after_add.find("\"permissions\"").unwrap();
        let model_pos = after_add.find("\"model\"").unwrap();
        let zed_pos = after_add.find("\"ZED\"").unwrap();
        let alpha_pos = after_add.find("\"ALPHA\"").unwrap();
        let cleanup_pos = after_add.find("\"cleanupPeriodDays\"").unwrap();
        assert!(perm_pos < model_pos && model_pos < zed_pos && zed_pos < alpha_pos);
        assert!(alpha_pos < cleanup_pos);
        assert!(after_add.contains("\"Notification\": []"));

        let empty = NativeHookProjection {
            provider: HookProvider::Claude,
            provider_version: HookProvider::Claude.baseline().to_owned(),
            fingerprint: "22".repeat(32),
            portable_hooks: 0,
            hooks: BTreeMap::new(),
            dispatcher_manifest: serde_json::json!({"schema_version": 1, "hooks": [], "groups": []}),
        };
        apply_sidecar(
            &paths,
            &empty,
            plan_sidecar(&paths, HookProvider::Claude, &settings_path, &empty).unwrap(),
            false,
        )
        .unwrap();
        let after_remove = fs::read_to_string(&settings_path).unwrap();
        assert!(after_remove.contains("\"Notification\": []"));
        assert!(after_remove.find("\"ZED\"").unwrap() < after_remove.find("\"ALPHA\"").unwrap());
        assert!(
            after_remove.find("\"permissions\"").unwrap()
                < after_remove.find("\"cleanupPeriodDays\"").unwrap()
        );
    }
}
