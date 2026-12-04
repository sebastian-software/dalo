//! Read-only projection of registered Dalo team checkouts into MCP sources.
//! IDs bind the canonical parent store, registration, remote and scoped root.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{MAX_DEFINITION_BYTES, MAX_ENTRIES, SourceSpec};
use crate::mcp::config::{Config, SourceEntry, SourceOrigin};
use crate::mcp::definition::{OverrideSites, is_valid_name, parse_definition_with_sites};
use crate::mcp::error::{Error, Result};
use crate::mcp::git::{CommitId, Git};
use crate::mcp::resolver::{FileEntry, FileProblem, SourceSnapshot};
use crate::mcp::rule::Rule;
use crate::mcp::store::{
    CappedReadError, Environment, StorePaths, read_regular_capped, write_atomic,
};

const REGISTRY_FILE: &str = "inherited-sources.json";
const REGISTRY_SCHEMA_VERSION: u32 = 2;
const MAX_REGISTRY_BYTES: u64 = 10 * 1024 * 1024;

/// Identity and checkout of a Dalo team source. Its serialized form is
/// shared by the inherited identity registry and snapshot diagnostics.
/// Unknown fields are refused (fail closed), like every other persisted MCP
/// format: a field this version does not know would be dropped on the next
/// write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    parent: PathBuf,
    registration: String,
    pub(crate) url: String,
    subpath: String,
    pub(crate) checkout: PathBuf,
    enabled: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    schema_version: u32,
    sources: BTreeMap<String, Registration>,
}

fn read_registry(path: &Path) -> Result<Registry> {
    let bytes = match read_regular_capped(path, MAX_REGISTRY_BYTES) {
        Ok(bytes) => bytes,
        Err(CappedReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Registry {
                schema_version: REGISTRY_SCHEMA_VERSION,
                sources: BTreeMap::new(),
            });
        }
        Err(_) => return Err(invalid("cannot read inherited source registry")),
    };
    let registry: Registry = serde_json::from_slice(&bytes)
        .map_err(|_| invalid("inherited source registry is corrupt"))?;
    if registry.schema_version != REGISTRY_SCHEMA_VERSION {
        return Err(invalid("unsupported inherited source registry schema"));
    }
    Ok(registry)
}

fn stable_id(parent: &Path, registration: &str, url: &str, subpath: &str) -> Result<String> {
    let identity = serde_json::to_vec(&(parent, registration, url, subpath))
        .map_err(|_| invalid("source identity"))?;
    let hash: String = Sha256::digest(identity)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("dalo-{}", &hash[..27]))
}

pub fn is_inherited(source: &SourceEntry) -> bool {
    source.inherited().is_some()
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
    let Some(parent) = paths.parent_dalo_root() else {
        return Ok(None);
    };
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
    let Some(parent) = paths.parent_dalo_root() else {
        return Ok(());
    };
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
        let id = stable_id(&parent, &source.id, &url, &subpath)?;
        if config.source(&id).is_some() {
            return Err(invalid("inherited/native source ID collision"));
        }
        let r = Registration {
            parent: parent.clone(),
            registration: source.id.clone(),
            url,
            subpath,
            checkout: source.path.clone(),
            enabled: source.enabled,
        };
        config.sources.push(SourceEntry {
            id,
            priority: 1,
            origin: SourceOrigin::Inherited(r),
        });
    }
    Ok(())
}

/// The stem of a server definition file name, or `None` for a hidden file
/// or one without the `.toml` suffix. Exactly one suffix is stripped, as for
/// a directory source: `github.toml.toml` has the stem `github.toml`, which
/// fails the name rule instead of offering `github`.
fn definition_stem(name: &str) -> Option<&str> {
    if name.starts_with('.') {
        return None;
    }
    name.strip_suffix(".toml")
}

/// `inherited.json` of a source: the definitions and the commit dalo mcp
/// last published, inside the MCP store of the registration's parent.
fn record(spec: &SourceSpec, r: &Registration) -> PathBuf {
    r.parent
        .join("mcp/sources")
        .join(&spec.id)
        .join("inherited.json")
}

/// The commit dalo mcp last published for this source, when `head` does not
/// descend from it: someone moved the checkout back or onto another
/// history. Dalo itself only fast-forwards a team checkout.
fn moved_from(
    git: &Git,
    spec: &SourceSpec,
    r: &Registration,
    head: &CommitId,
) -> Result<Option<CommitId>> {
    let path = record(spec, r);
    let bytes = match read_regular_capped(&path, 96 * 1024 * 1024) {
        Ok(bytes) => bytes,
        Err(CappedReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(_) => return Err(invalid("inherited.json is unreadable")),
    };
    #[derive(Deserialize)]
    struct Seen {
        commit: String,
    }
    let seen = serde_json::from_slice::<Seen>(&bytes)
        .ok()
        .and_then(|seen| CommitId::parse(&seen.commit))
        .ok_or_else(|| invalid("inherited.json is corrupt"))?;
    if seen == *head || git.is_ancestor(&r.checkout.join(".git"), &seen, head)? {
        Ok(None)
    } else {
        Ok(Some(seen))
    }
}

/// The last published commit of an inherited source whose checkout no
/// longer descends from it; `source refresh` accepts the new HEAD.
pub fn moved(spec: &SourceSpec) -> Result<Option<String>> {
    let Some(r) = spec.inherited() else {
        return Ok(None);
    };
    let git = Git::locate(&Environment::from_process())?;
    let head = git
        .rev_parse_commit(&r.checkout.join(".git"), "HEAD")?
        .ok_or_else(|| invalid("Dalo checkout has no commit"))?;
    Ok(moved_from(&git, spec, r, &head)?.map(|commit| commit.to_string()))
}

/// Reads the definitions at the checkout's HEAD. Unless `accept_moved`, a
/// HEAD that does not descend from the last published commit makes the
/// source unavailable until `source refresh` accepts it.
fn inspect(
    spec: &SourceSpec,
    r: &Registration,
    accept_moved: bool,
) -> Result<(SourceSnapshot, String)> {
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
    if !accept_moved && moved_from(&git, spec, r, &commit)?.is_some() {
        return Err(invalid(&format!(
            "the checkout's HEAD does not descend from the commit dalo mcp last saw; review it, then accept it with `dalo mcp source refresh {}`",
            spec.id
        )));
    }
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
    let components: Vec<_> = r
        .subpath
        .split('/')
        .filter(|p| !p.is_empty())
        .chain(["servers"])
        .collect();
    for (index, component) in components.iter().enumerate() {
        let entries = git.ls_tree(&dir, &commit, &tree)?;
        let Some(entry) = entries.iter().find(|e| e.name == component.as_bytes()) else {
            if index + 1 == components.len() {
                return Ok((snapshot, commit.to_string()));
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
        let Some(stem) = definition_stem(name) else {
            continue;
        };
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
    Ok((snapshot, commit.to_string()))
}

pub(super) fn scan(spec: &SourceSpec, registration: &Registration) -> SourceSnapshot {
    inspect(spec, registration, false)
        .map(|(snapshot, _)| snapshot)
        .unwrap_or_else(|_| SourceSnapshot {
            inherited: true,
            id: spec.id.clone(),
            priority: 1,
            available: false,
            files: Vec::new(),
            notices: Vec::new(),
            revoked: BTreeSet::new(),
        })
}

fn validated_snapshot<'a>(
    paths: &StorePaths,
    spec: &'a SourceSpec,
    config: &Config,
) -> Result<(SourceSnapshot, String, &'a Registration)> {
    let identity = spec
        .inherited()
        .ok_or_else(|| invalid("missing inherited identity"))?;
    let (mut snapshot, commit) = inspect(spec, identity, true)?;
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
    let files: Vec<_> = snapshot
        .files
        .iter()
        .map(|file| {
            serde_json::json!({
                "file": file.file,
                "key": file.key,
                "hash": file.outcome.as_ref().ok().map(|definition| definition.definition_hash()),
            })
        })
        .collect();
    let bytes =
        serde_json::to_vec(&serde_json::json!({"identity":identity,"commit":commit,"files":files}))
            .map_err(|_| invalid("snapshot encoding"))?;
    remember(paths, &config)?;
    let root = paths.source_dir(&spec.id);
    ensure_sources_dir(paths)?;
    match fs::symlink_metadata(&root) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(Error::StorePathInvalid { path: root }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => crate::mcp::store::create_dir(&root)?,
        Err(e) => return Err(Error::io("read", &root, &e)),
    }
    write_atomic(&root.join("inherited.json"), &bytes)?;
    Ok(())
}

/// Creates `sources/` (mode `0700`) when it is missing. Refuses a
/// `sources` entry that is not a directory, a symlink included, so nothing
/// is ever written outside the store.
fn ensure_sources_dir(paths: &StorePaths) -> Result<()> {
    match fs::symlink_metadata(&paths.sources) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(Error::StorePathInvalid {
            path: paths.sources.clone(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::mcp::store::create_dir(&paths.sources).or_else(|error| {
                // Another process may have created it meanwhile.
                if fs::symlink_metadata(&paths.sources).is_ok_and(|m| m.is_dir()) {
                    Ok(())
                } else {
                    Err(error)
                }
            })
        }
        Err(error) => Err(Error::io("read", &paths.sources, &error)),
    }
}

pub fn choose(
    paths: &StorePaths,
    config: &Config,
    snapshots: &[SourceSnapshot],
    server: &str,
    explicit: Option<&str>,
) -> Result<Option<String>> {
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
    let r = config.source(id)?.inherited()?;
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

/// Availability and provenance from the same inspection, with stale diagnostics.
pub fn inspect_provenance(spec: &SourceSpec) -> Option<(bool, serde_json::Value)> {
    let r = spec.inherited()?;
    let current = inspect(spec, r, false).map(|(_, commit)| commit);
    let last = if current.is_err() {
        #[derive(Deserialize, Serialize)]
        struct DiagnosticSnapshot {
            // Legacy snapshots contain raw blobs; skip them during parsing,
            // before they can allocate a JSON value for each byte.
            #[serde(rename = "blobs", skip_serializing)]
            _blobs: Option<serde::de::IgnoredAny>,
            #[serde(flatten)]
            metadata: std::collections::BTreeMap<String, serde_json::Value>,
        }
        let snapshot = record(spec, r);
        crate::mcp::store::read_regular_capped(&snapshot, 96 * 1024 * 1024)
            .ok()
            .and_then(|b| serde_json::from_slice::<DiagnosticSnapshot>(&b).ok())
    } else {
        None
    };
    Some((
        current.is_ok(),
        serde_json::json!({
            "kind": "dalo-team",
            "parent_store": r.parent,
            "registration": r.registration,
            "url": r.url,
            "subpath": r.subpath,
            "commit": current.as_ref().ok(),
            "unavailable_reason": current.as_ref().err().map(ToString::to_string),
            "stale_snapshot": last,
        }),
    ))
}

/// Retain complete source identities independently of the current Dalo config.
/// Called only under the MCP lock, before persisting dependent selections or trust.
pub fn remember(paths: &StorePaths, config: &Config) -> Result<()> {
    let mut entries = config
        .sources
        .iter()
        .filter_map(|source| {
            source
                .inherited()
                .map(|registration| (&source.id, registration))
        })
        .peekable();
    if entries.peek().is_none() {
        return Ok(());
    }
    let path = paths.root.join(REGISTRY_FILE);
    let mut registry = read_registry(&path)?;
    for (id, registration) in entries {
        registry.sources.insert(id.clone(), registration.clone());
    }
    let bytes = serde_json::to_vec(&registry).map_err(|_| invalid("source registry encoding"))?;
    write_atomic(&path, &bytes)?;
    Ok(())
}

/// Resolve a lost identity for revocation only. Never used to authorize a new
/// approval or to load definitions from a stale checkout or snapshot.
pub fn remembered_url(paths: &StorePaths, id: &str) -> Result<Option<String>> {
    let registry = read_registry(&paths.root.join(REGISTRY_FILE))?;
    let Some(r) = registry.sources.get(id) else {
        return Ok(None);
    };
    let parent = paths
        .root
        .parent()
        .ok_or_else(|| invalid("missing parent store"))?;
    let parent = fs::canonicalize(parent).map_err(|_| invalid("missing parent store"))?;
    let expected_id = stable_id(&parent, &r.registration, &r.url, &r.subpath)?;
    if r.parent != parent || id != expected_id {
        return Err(invalid("inherited source identity mismatch"));
    }
    Ok(Some(r.url.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::source::{SpecOrigin, source_specs};

    #[test]
    fn registration_wire_format() {
        let wire = r#"{"schema_version":2,"sources":{"dalo-team":{"parent":"/dalo","registration":"team","url":"https://example.test/team.git","subpath":"team","checkout":"/dalo/checkout","enabled":true}}}"#;
        let mut registry: Registry = serde_json::from_str(wire).unwrap();
        assert_eq!(serde_json::to_string(&registry).unwrap(), wire);
        let id = "dalo-team";
        let registration = registry.sources.remove(id).unwrap();
        let entry = SourceEntry {
            id: id.to_owned(),
            priority: 1,
            origin: SourceOrigin::Inherited(registration.clone()),
        };
        assert_eq!(entry.approval_url(), Some("https://example.test/team.git"));
        let config = Config {
            sources: vec![entry],
            selections: Vec::new(),
        };
        let mut stored = crate::mcp::target::Registry::parse("schema_version = 2\n").unwrap();
        stored.update(None, &config).unwrap();
        assert_eq!(stored.render(), "schema_version = 2\n");

        let specs = source_specs(&StorePaths::new(PathBuf::from("/dalo/mcp")), &config);
        assert_eq!(specs[1].origin, SpecOrigin::Inherited(registration));
    }

    #[test]
    fn definition_stems_strip_exactly_one_suffix() {
        assert_eq!(definition_stem("github.toml"), Some("github"));
        assert_eq!(definition_stem("github.toml.toml"), Some("github.toml"));
        assert!(!is_valid_name("github.toml"));
        assert_eq!(definition_stem(".hidden.toml"), None);
        assert_eq!(definition_stem("README.md"), None);
        assert_eq!(definition_stem("github.TOML"), None);
    }

    #[test]
    fn registry_with_unknown_fields_is_refused() {
        let registration = r#"{"parent":"/dalo","registration":"team","url":"https://example.test/team.git","subpath":"team","checkout":"/dalo/checkout","enabled":true,"future":1}"#;
        assert!(serde_json::from_str::<Registration>(registration).is_err());
        let wire = format!(r#"{{"schema_version":2,"sources":{{"dalo-team":{registration}}}}}"#);
        assert!(serde_json::from_str::<Registry>(&wire).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(REGISTRY_FILE);
        fs::write(&path, &wire).unwrap();
        assert!(read_registry(&path).is_err());
    }
}
