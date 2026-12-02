//! Read-only projection of registered Dalo team checkouts into MCP sources.
//! IDs bind the canonical parent store, registration, remote and scoped root.
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::path::{Component, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{MAX_DEFINITION_BYTES, SourceSpec, snapshot::MAX_ENTRIES};
use crate::mcp::config::{Config, GitOrigin, SourceEntry, SourceOrigin};
use crate::mcp::definition::{OverrideSites, is_valid_name, parse_definition_with_sites};
use crate::mcp::error::{Error, Result};
use crate::mcp::git::Git;
use crate::mcp::resolver::{FileEntry, FileProblem, SourceSnapshot};
use crate::mcp::rule::Rule;
use crate::mcp::store::{Environment, StorePaths, write_atomic};

const MARKER: &str = "dalo-inherited:";
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Registration {
    parent: PathBuf,
    registration: String,
    url: String,
    subpath: String,
    checkout: PathBuf,
    enabled: bool,
}

pub fn is_inherited(source: &SourceEntry) -> bool {
    source
        .git()
        .is_some_and(|git| git.reference.starts_with(MARKER))
}
fn registration(spec: &SourceSpec) -> Option<Registration> {
    serde_json::from_str(spec.git.as_ref()?.reference.strip_prefix(MARKER)?).ok()
}
fn invalid(reason: &str) -> Error {
    Error::GitFailed {
        operation: "inherited-source",
        status: reason.to_owned(),
    }
}

/// The same kernel lock as ordinary Dalo writers. Never creates a parent
/// store or lock in a read-only flow; contention is observable, before MCP locks.
pub fn parent_lock(paths: &StorePaths) -> Result<Option<File>> {
    let Some(parent) = paths
        .root
        .parent()
        .filter(|_| paths.root.file_name().is_some_and(|n| n == "mcp"))
    else {
        return Ok(None);
    };
    if !parent.join("config.toml").exists() {
        return Ok(None);
    }
    let parent_paths = crate::store::StorePaths::new(parent.to_owned());
    let file = OpenOptions::new()
        .read(true)
        .open(&parent_paths.lock_guard_file)
        .map_err(|e| Error::io("open parent lock", &parent_paths.lock_guard_file, &e))?;
    file.try_lock_shared().map_err(|_| {
        invalid("parent Dalo store is locked; retry after its source operation completes")
    })?;
    Ok(Some(file))
}

/// Add ephemeral entries; only Dalo remains the owner of their registration.
pub fn extend(paths: &StorePaths, config: &mut Config) -> Result<()> {
    let Some(parent) = paths
        .root
        .parent()
        .filter(|_| paths.root.file_name().is_some_and(|n| n == "mcp"))
    else {
        return Ok(());
    };
    if !parent.join("config.toml").exists() {
        return Ok(());
    }
    let parent = fs::canonicalize(parent).map_err(|e| Error::io("canonicalize", parent, &e))?;
    let dalo = crate::store::read_config(&crate::store::StorePaths::new(parent.clone()))
        .map_err(|e| invalid(&e.to_string()))?;
    for source in dalo
        .sources
        .iter()
        .filter(|s| s.kind == crate::source::SourceKind::Team)
    {
        let mut normalized = PathBuf::new();
        for part in source
            .subpath
            .as_deref()
            .unwrap_or_else(|| std::path::Path::new(""))
            .components()
        {
            match part {
                Component::Normal(p) => normalized.push(p),
                Component::CurDir => {}
                _ => return Err(invalid("unsafe inherited source subpath")),
            }
        }
        let subpath = normalized
            .to_str()
            .ok_or_else(|| invalid("non-UTF-8 inherited subpath"))?
            .replace('\\', "/");
        let url = source.url.clone().unwrap_or_default();
        let identity = serde_json::to_vec(&(&parent, &source.id, &url, &subpath))
            .map_err(|_| invalid("source identity"))?;
        let hash: String = Sha256::digest(identity)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let id = format!("dalo-{}", &hash[..27]);
        if config.source(&id).is_some() {
            return Err(invalid("inherited/native source ID collision"));
        }
        let r = Registration {
            parent: parent.clone(),
            registration: source.id.clone(),
            url: url.clone(),
            subpath,
            checkout: source.path.clone(),
            enabled: source.enabled,
        };
        config.sources.push(SourceEntry {
            id,
            priority: 1,
            origin: SourceOrigin::Git(GitOrigin {
                url,
                reference: format!(
                    "{MARKER}{}",
                    serde_json::to_string(&r).map_err(|_| invalid("source identity"))?
                ),
                trusted: false,
            }),
        });
    }
    Ok(())
}

pub fn root(source: &SourceEntry) -> Option<PathBuf> {
    let r: Registration =
        serde_json::from_str(source.git()?.reference.strip_prefix(MARKER)?).ok()?;
    Some(r.checkout)
}

fn inspect(spec: &SourceSpec) -> Result<(SourceSnapshot, String, Registration)> {
    let r = registration(spec).ok_or_else(|| invalid("missing inherited identity"))?;
    if !r.enabled {
        return Err(invalid("Dalo source is disabled"));
    }
    let git = Git::locate(&Environment::from_process())?;
    if git.checkout_dirty(&r.checkout)? {
        return Err(invalid("Dalo checkout is dirty"));
    }
    let dir = r.checkout.join(".git");
    let commit = git
        .rev_parse_commit(&dir, "HEAD")?
        .ok_or_else(|| invalid("Dalo checkout has no commit"))?;
    let mut snapshot = SourceSnapshot {
        inherited: true,
        id: spec.id.clone(),
        priority: 1,
        available: true,
        files: Vec::new(),
        notices: Vec::new(),
        revoked: BTreeSet::new(),
    };
    let mut tree = String::new();
    let subpath = r.subpath.clone();
    let components: Vec<_> = subpath
        .split('/')
        .filter(|p| !p.is_empty())
        .chain(["servers"])
        .collect();
    for (index, component) in components.iter().enumerate() {
        let entries = git.ls_tree(&dir, &commit, &tree)?;
        let Some(entry) = entries.iter().find(|e| e.name == component.as_bytes()) else {
            if index + 1 == components.len() {
                return Ok((snapshot, commit.to_string(), r));
            }
            return Err(invalid("scoped Dalo source root is missing"));
        };
        if entry.kind != "tree" || entry.mode != "040000" {
            return Err(invalid("scoped servers path is not a regular Git tree"));
        }
        if !tree.is_empty() {
            tree.push('/')
        }
        tree.push_str(component);
    }
    let entries = git.ls_tree(&dir, &commit, &tree)?;
    if entries.len() > MAX_ENTRIES {
        return Err(invalid("too many inherited server entries"));
    }
    for entry in entries {
        let Ok(name) = std::str::from_utf8(&entry.name) else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with(".toml") {
            continue;
        }
        let stem = name.trim_end_matches(".toml");
        let key = is_valid_name(stem).then(|| stem.to_owned());
        let parsed = if key.is_none() {
            Err(FileProblem::file(Rule::InvalidStem))
        } else if !matches!(entry.mode.as_str(), "100644" | "100755") || entry.kind != "blob" {
            Err(FileProblem::file(Rule::NotRegularFile))
        } else if entry.size.is_none_or(|s| s > MAX_DEFINITION_BYTES) {
            Err(FileProblem::file(Rule::FileTooLarge))
        } else {
            match git.read_blob(&dir, &entry.oid, MAX_DEFINITION_BYTES as usize)? {
                None => Err(FileProblem::file(Rule::FileTooLarge)),
                Some(bytes) => match String::from_utf8(bytes) {
                    Err(_) => Err(FileProblem::file(Rule::NotUtf8)),
                    Ok(text) => parse_definition_with_sites(&text, stem).map_err(FileProblem::from),
                },
            }
        };
        let (outcome, override_sites) = match parsed {
            Ok((d, s)) => (Ok(d), s),
            Err(p) => (Err(p), OverrideSites::default()),
        };
        snapshot.files.push(FileEntry {
            file: format!("servers/{name}"),
            key,
            outcome,
            override_sites,
            findings: Vec::new(),
            gate: None,
        });
    }
    Ok((snapshot, commit.to_string(), r))
}

pub fn scan(spec: &SourceSpec) -> Option<SourceSnapshot> {
    registration(spec)?;
    Some(
        inspect(spec)
            .map(|(s, _, _)| s)
            .unwrap_or_else(|_| SourceSnapshot {
                inherited: true,
                id: spec.id.clone(),
                priority: 1,
                available: false,
                files: Vec::new(),
                notices: Vec::new(),
                revoked: BTreeSet::new(),
            }),
    )
}

fn validated_snapshot(
    paths: &StorePaths,
    spec: &SourceSpec,
    config: &Config,
) -> Result<(SourceSnapshot, String, Registration)> {
    let (mut snapshot, commit, identity) = inspect(spec)?;
    super::prepare_snapshots(
        std::slice::from_mut(&mut snapshot),
        config,
        &super::ReadInputs::load(paths)?,
    );
    if snapshot.files.iter().any(|file| file.outcome.is_err()) {
        return Err(invalid("inherited snapshot contains invalid definitions"));
    }
    Ok((snapshot, commit, identity))
}

/// Validate the same input as publication without touching the store.
pub fn validate(paths: &StorePaths, spec: &SourceSpec, config: &Config) -> Result<()> {
    validated_snapshot(paths, spec, config).map(|_| ())
}

/// Publish only fully inspected data. A failed inspection preserves the old file.
pub fn publish(paths: &StorePaths, spec: &SourceSpec) -> Result<()> {
    let config = paths.load_config()?;
    let (snapshot, commit, identity) = validated_snapshot(paths, spec, &config)?;
    let git = Git::locate(&Environment::from_process())?;
    let pin = crate::mcp::git::CommitId::parse(&commit).ok_or_else(|| invalid("invalid commit"))?;
    let tree = if identity.subpath.is_empty() {
        "servers".to_owned()
    } else {
        format!("{}/servers", identity.subpath)
    };
    let mut blobs = std::collections::BTreeMap::new();
    if !snapshot.files.is_empty() {
        for entry in git.ls_tree(&identity.checkout.join(".git"), &pin, &tree)? {
            if entry.kind == "blob"
                && matches!(entry.mode.as_str(), "100644" | "100755")
                && entry.size.is_some_and(|s| s <= MAX_DEFINITION_BYTES)
                && let Some(bytes) = git.read_blob(
                    &identity.checkout.join(".git"),
                    &entry.oid,
                    MAX_DEFINITION_BYTES as usize,
                )?
            {
                blobs.insert(String::from_utf8_lossy(&entry.name).into_owned(), bytes);
            }
        }
    }
    let files: Vec<_> = snapshot.files.iter().map(|f| serde_json::json!({"file": f.file, "key": f.key, "hash": f.outcome.as_ref().ok().map(|d| d.definition_hash())})).collect();
    let bytes = serde_json::to_vec(
        &serde_json::json!({"identity":identity,"commit":commit,"files":files,"blobs":blobs}),
    )
    .map_err(|_| invalid("snapshot encoding"))?;
    remember(paths, &config)?;
    let root = paths.git_source(&spec.id);
    super::git_source::ensure_sources_dir(paths)?;
    match fs::symlink_metadata(&root) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(Error::StorePathInvalid { path: root }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => crate::mcp::store::create_dir(&root)?,
        Err(e) => return Err(Error::io("read", &root, &e)),
    }
    write_atomic(&root.join("inherited.json"), &bytes)?;
    Ok(())
}

pub fn choose(
    paths: &StorePaths,
    config: &Config,
    server: &str,
    explicit: Option<&str>,
) -> Result<Option<String>> {
    let inputs = super::ReadInputs::load(paths)?;
    let snapshots = super::load_snapshots(paths, config, &inputs);
    let offers: Vec<_> = snapshots
        .iter()
        .filter(|s| s.files.iter().any(|f| f.key.as_deref() == Some(server)))
        .collect();
    if let Some(id) = explicit {
        if !offers.iter().any(|s| s.id == id) {
            return Err(invalid("selected source does not offer this server"));
        }
        return Ok(Some(id.to_owned()));
    }
    if let Some(old) = config.selection(server).and_then(|s| s.source.clone()) {
        return Ok(Some(old));
    }
    if offers
        .iter()
        .any(|s| config.source(&s.id).is_some_and(is_inherited))
    {
        if let Some(source) = crate::mcp::state::load(paths)?
            .records
            .iter()
            .find(|(key, record)| key.name == server && record.meta.source.is_some())
            .and_then(|(_, record)| record.meta.source.clone())
        {
            return Ok(Some(source));
        }
        if let Some(source) = config
            .selection(server)
            .and_then(|s| s.native_source.clone())
        {
            return Ok(Some(source));
        }
        if offers.len() > 1 {
            return Err(invalid(&format!(
                "explicit --source required; offers: {}",
                offers
                    .iter()
                    .map(|s| s.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        return Ok(offers.first().map(|s| s.id.clone()));
    }
    Ok(None)
}

pub fn history_location(paths: &StorePaths, id: &str, server: &str) -> Option<(PathBuf, String)> {
    let config = paths.load_config().ok()?;
    let source = config.source(id)?;
    let r: Registration =
        serde_json::from_str(source.git()?.reference.strip_prefix(MARKER)?).ok()?;
    let prefix = if r.subpath.is_empty() {
        String::new()
    } else {
        format!("{}/", r.subpath)
    };
    Some((
        r.checkout.join(".git"),
        format!("{prefix}servers/{server}.toml"),
    ))
}

/// Current provenance and explicitly labeled stale snapshot diagnostics.
pub fn provenance(spec: &SourceSpec) -> Option<serde_json::Value> {
    let r = registration(spec)?;
    let current = inspect(spec);
    let snapshot = r
        .parent
        .join("mcp/sources")
        .join(&spec.id)
        .join("inherited.json");
    let mut last = crate::mcp::store::read_regular_capped(&snapshot, 96 * 1024 * 1024)
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    if let Some(value) = last.as_mut().and_then(serde_json::Value::as_object_mut) {
        value.remove("blobs");
    }
    Some(
        serde_json::json!({"kind":"dalo-team", "parent_store":r.parent, "registration":r.registration, "url":r.url, "subpath":r.subpath, "commit":current.as_ref().ok().map(|(_,c,_)|c), "unavailable_reason":current.as_ref().err().map(|e|e.to_string()), "stale_snapshot": if current.is_err() { last } else { None }}),
    )
}

/// Retain complete source identities independently of the current Dalo config.
/// Called only under the MCP lock, before persisting dependent selections or trust.
pub fn remember(paths: &StorePaths, config: &Config) -> Result<()> {
    let entries: Vec<_> = config.sources.iter().filter(|s| is_inherited(s)).collect();
    if entries.is_empty() {
        return Ok(());
    }
    let path = paths.root.join("inherited-sources.json");
    let mut identities: std::collections::BTreeMap<String, Registration> =
        match crate::mcp::store::read_regular_capped(&path, 10 * 1024 * 1024) {
            Ok(bytes) => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Registry {
                    schema_version: u32,
                    sources: std::collections::BTreeMap<String, Registration>,
                }
                let registry: Registry = serde_json::from_slice(&bytes)
                    .map_err(|_| invalid("inherited source registry is corrupt"))?;
                if registry.schema_version != 2 {
                    return Err(invalid("unsupported inherited source registry schema"));
                }
                registry.sources
            }
            Err(crate::mcp::store::CappedReadError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                Default::default()
            }
            Err(_) => return Err(invalid("cannot read inherited source registry")),
        };
    for source in entries {
        let r: Registration = serde_json::from_str(
            source
                .git()
                .ok_or_else(|| invalid("source identity"))?
                .reference
                .strip_prefix(MARKER)
                .ok_or_else(|| invalid("source identity"))?,
        )
        .map_err(|_| invalid("source identity"))?;
        identities.insert(source.id.clone(), r);
    }
    let bytes = serde_json::to_vec(&serde_json::json!({"schema_version":2,"sources":identities}))
        .map_err(|_| invalid("source registry encoding"))?;
    write_atomic(&path, &bytes)?;
    Ok(())
}

/// Remember the native priority winner without pinning native-only resolution.
pub fn native_winner(paths: &StorePaths, config: &Config, server: &str) -> Result<Option<String>> {
    let inputs = super::ReadInputs::load(paths)?;
    let snapshots = super::load_snapshots(paths, config, &inputs);
    Ok(snapshots
        .iter()
        .filter(|s| {
            !s.inherited && s.available && s.files.iter().any(|f| f.key.as_deref() == Some(server))
        })
        .min_by_key(|s| (std::cmp::Reverse(s.priority), s.id.as_str()))
        .map(|s| s.id.clone()))
}

/// Resolve a lost identity for revocation only. Never used to authorize a new
/// approval or to load definitions from a stale checkout or snapshot.
pub fn remembered_url(paths: &StorePaths, id: &str) -> Result<Option<String>> {
    let path = paths.root.join("inherited-sources.json");
    let bytes = match crate::mcp::store::read_regular_capped(&path, 10 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(crate::mcp::store::CappedReadError::Io(e))
            if e.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(_) => return Err(invalid("cannot read inherited source registry")),
    };
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Registry {
        schema_version: u32,
        sources: std::collections::BTreeMap<String, Registration>,
    }
    let registry: Registry = serde_json::from_slice(&bytes)
        .map_err(|_| invalid("inherited source registry is corrupt"))?;
    if registry.schema_version != 2 {
        return Err(invalid("unsupported inherited source registry schema"));
    }
    let Some(r) = registry.sources.get(id) else {
        return Ok(None);
    };
    let parent = paths
        .root
        .parent()
        .ok_or_else(|| invalid("missing parent store"))?;
    let parent = fs::canonicalize(parent).map_err(|_| invalid("missing parent store"))?;
    let identity = serde_json::to_vec(&(&parent, &r.registration, &r.url, &r.subpath))
        .map_err(|_| invalid("source identity"))?;
    let hash: String = Sha256::digest(identity)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if r.parent != parent || id != format!("dalo-{}", &hash[..27]) {
        return Err(invalid("inherited source identity mismatch"));
    }
    Ok(Some(r.url.clone()))
}
