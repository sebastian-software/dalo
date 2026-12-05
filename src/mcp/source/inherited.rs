//! Read-only projection of registered Dalo team checkouts into MCP sources.
//! IDs bind the canonical parent store, registration, remote and scoped root.
use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{MAX_DEFINITION_BYTES, MAX_ENTRIES, SourceSpec};
use crate::git::read_only::{CommitId, Git};
use crate::mcp::approval;
use crate::mcp::config::{Config, SourceEntry, SourceOrigin};
use crate::mcp::definition::{OverrideSites, is_valid_name, parse_definition_with_sites};
use crate::mcp::error::{Error, Result};
use crate::mcp::resolver::{FileEntry, FileProblem, SourceSnapshot, Unavailable};
use crate::mcp::rule::Rule;
use crate::mcp::store::{
    CappedReadError, Environment, StorePaths, read_regular_capped, write_atomic,
};

/// Read cap of the per-source record `inherited.json`, as for the other
/// small store files. The record holds the identity, the commit and one
/// short entry per definition file, far below this.
const MAX_RECORD_BYTES: u64 = 10 * 1024 * 1024;

/// Identity and checkout of a Dalo team source, taken from the current Dalo
/// registration on every load and never stored on its own. Its serialized
/// form is the `identity` of the per-source record `inherited.json` and of
/// its snapshot diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Registration {
    parent: PathBuf,
    registration: String,
    /// The URL; `None` for a team source registered without one, which is
    /// always unavailable.
    pub(crate) url: Option<String>,
    subpath: String,
    pub(crate) checkout: PathBuf,
    enabled: bool,
}

/// The source id of a Dalo team source, and the identity binding of
/// everything `approvals.toml` records for it: a hash of the canonical
/// parent store, the registration id, the URL and the normalized subpath.
/// A change to any of them yields a new id, which has no approvals, so
/// `approvals.toml` stores no URL of its own. A team source without a URL
/// hashes a JSON `null`, which no URL can produce; such a source is always
/// unavailable, so its id offers nothing to approve and binds no location.
fn stable_id(
    parent: &Path,
    registration: &str,
    url: Option<&str>,
    subpath: &str,
) -> Result<String> {
    // Serializing a path fails only when it is not UTF-8.
    let identity = serde_json::to_vec(&(parent, registration, url, subpath))
        .map_err(|_| unavailable(registration, "the parent Dalo store path is not UTF-8"))?;
    let hash: String = Sha256::digest(identity)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("dalo-{}", &hash[..27]))
}

pub fn is_inherited(source: &SourceEntry) -> bool {
    source.inherited().is_some()
}

/// The fixed reasons for which the scan of an inherited source finds it
/// unavailable (see [`usable_head`] and [`read_tree`]).
const NO_URL: &str = "team source has no URL";
const DISABLED: &str = "the Dalo source is disabled";
const DIRTY: &str = "the Dalo checkout is dirty";
const NO_COMMIT: &str = "the Dalo checkout has no commit";
const ROOT_MISSING: &str = "its scoped root is missing";
const NOT_A_TREE: &str = "its servers path is not a regular Git tree";
const TOO_MANY_ENTRIES: &str = "its servers tree has too many entries";
const SCAN_REASONS: &[&str] = &[
    NO_URL,
    DISABLED,
    DIRTY,
    NO_COMMIT,
    ROOT_MISSING,
    NOT_A_TREE,
    TOO_MANY_ENTRIES,
];
/// The reason for a scan that failed otherwise (a Git or I/O error), whose
/// text is not a fixed reason.
const NOT_INSPECTABLE: &str = "its checkout cannot be inspected; `dalo mcp source list` shows why";

fn unavailable(id: &str, reason: &'static str) -> Error {
    Error::InheritedSourceUnavailable {
        id: id.to_owned(),
        reason,
        path: None,
    }
}

/// The same kernel lock as ordinary Dalo writers, taken shared. It never
/// creates a parent store or lock file in a read-only flow. A core Dalo
/// command that holds it is waited for with the core retry ladder (about
/// four seconds), then the command fails with `store_locked`.
pub fn parent_lock(paths: &StorePaths) -> Result<Option<File>> {
    let Some(parent) = paths.parent_dalo_root() else {
        return Ok(None);
    };
    let parent_paths = crate::store::StorePaths::new(parent.to_owned());
    let lock = &parent_paths.lock_guard_file;
    let file = crate::store_io::open_store_lock(lock, false)
        .map_err(|error| crate::mcp::store::map_lock_error(lock, error))?;
    let locked =
        crate::store_io::retry_lock(&crate::store::STORE_LOCK_RETRY_DELAYS, || {
            match file.try_lock_shared() {
                Ok(()) => Ok(Some(())),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(error)) => Err(Error::io("lock", lock, &error)),
            }
        })?;
    match locked {
        Some(()) => Ok(Some(file)),
        None => Err(Error::StoreLocked { path: lock.clone() }),
    }
}

/// Add ephemeral entries; only Dalo remains the owner of their registration.
/// An unreadable Dalo configuration, an unsafe subpath and an id collision
/// fail every command; a team source without a URL is added and stays
/// unavailable on its own.
pub fn extend(paths: &StorePaths, config: &mut Config) -> Result<()> {
    let Some(parent) = paths.parent_dalo_root() else {
        return Ok(());
    };
    let parent = fs::canonicalize(parent).map_err(|e| Error::io("canonicalize", parent, &e))?;
    let parent_paths = crate::store::StorePaths::new(parent.clone());
    // The parser text is never shown: it can quote a line of the file.
    let dalo = crate::store::read_config(&parent_paths).map_err(|_| {
        Error::InheritedSourceUnavailable {
            id: String::new(),
            reason: "the Dalo configuration cannot be read",
            path: Some(parent_paths.config_file.clone()),
        }
    })?;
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
                _ => return Err(unavailable(&source.id, "its subpath is unsafe")),
            }
        }
        let subpath = normalized
            .to_str()
            .ok_or_else(|| unavailable(&source.id, "its subpath is not UTF-8"))?
            .replace('\\', "/");
        // Without a URL the source is still listed, so it can be named, but
        // every inspection refuses it (see `usable_head`).
        let url = source.url.clone().filter(|url| !url.is_empty());
        let id = stable_id(&parent, &source.id, url.as_deref(), &subpath)?;
        if config.source(&id).is_some() {
            return Err(unavailable(
                &source.id,
                "its source id collides with another source",
            ));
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
/// last published, inside the MCP store of the registration's parent. Its
/// `commit` is the hold anchor; every publish advances it.
pub fn record(spec: &SourceSpec, r: &Registration) -> PathBuf {
    r.parent
        .join("mcp/sources")
        .join(&spec.id)
        .join("inherited.json")
}

/// Why `source refresh` is needed before a source can be used again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    /// The checkout's HEAD does not descend from the commit dalo mcp last
    /// saw: someone moved the checkout back or onto another history (core
    /// Dalo fast-forwards a team checkout, or detaches it at a pinned
    /// commit).
    Moved {
        /// The commit dalo mcp last saw.
        from: CommitId,
    },
    /// The record is unreadable or corrupt, so the last seen commit is
    /// unknown.
    Record {
        /// The record.
        path: PathBuf,
    },
}

impl Hold {
    fn error(&self, id: &str) -> Error {
        Error::SourceHeld {
            id: id.to_owned(),
            record: match self {
                Hold::Moved { .. } => None,
                Hold::Record { path } => Some(path.clone()),
            },
        }
    }
}

/// Whether `head` is held against the record. No record means no hold: a
/// source seen for the first time, or after its record was removed, is not
/// compared with anything.
fn hold(git: &Git, spec: &SourceSpec, r: &Registration, head: &CommitId) -> Result<Option<Hold>> {
    let path = record(spec, r);
    let bytes = match read_regular_capped(&path, MAX_RECORD_BYTES) {
        Ok(bytes) => bytes,
        Err(CappedReadError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(_) => return Ok(Some(Hold::Record { path })),
    };
    #[derive(Deserialize)]
    struct Seen {
        commit: String,
    }
    let Some(seen) = serde_json::from_slice::<Seen>(&bytes)
        .ok()
        .and_then(|seen| CommitId::parse(&seen.commit))
    else {
        return Ok(Some(Hold::Record { path }));
    };
    if seen == *head || git.is_ancestor(&r.checkout.join(".git"), &seen, head)? {
        Ok(None)
    } else {
        Ok(Some(Hold::Moved { from: seen }))
    }
}

/// The checks every use of the source needs, before any record is read: a
/// URL, an enabled registration, a clean checkout and a commit. Returns the
/// checkout's HEAD.
fn usable_head(spec: &SourceSpec, r: &Registration) -> Result<(Git, CommitId)> {
    if r.url.is_none() {
        return Err(unavailable(&spec.id, NO_URL));
    }
    if !r.enabled {
        return Err(unavailable(&spec.id, DISABLED));
    }
    let git = Git::locate(&Environment::from_process())?;
    if git.checkout_dirty(&r.checkout)? {
        return Err(unavailable(&spec.id, DIRTY));
    }
    let commit = git
        .rev_parse_commit(&r.checkout.join(".git"), "HEAD")?
        .ok_or_else(|| unavailable(&spec.id, NO_COMMIT))?;
    Ok((git, commit))
}

/// A snapshot of `spec` without files: available at `commit`, or
/// unavailable for `unavailable`.
fn empty_snapshot(
    spec: &SourceSpec,
    commit: Option<CommitId>,
    unavailable: Option<Unavailable>,
) -> SourceSnapshot {
    SourceSnapshot {
        inherited: true,
        id: spec.id.clone(),
        priority: 1,
        available: unavailable.is_none(),
        unavailable,
        commit,
        files: Vec::new(),
        notices: Vec::new(),
        revoked: BTreeSet::new(),
    }
}

/// Reads the definitions at `commit`.
fn read_tree(
    git: &Git,
    spec: &SourceSpec,
    r: &Registration,
    commit: &CommitId,
) -> Result<SourceSnapshot> {
    let dir = r.checkout.join(".git");
    let mut snapshot = empty_snapshot(spec, Some(commit.clone()), None);
    let mut tree = String::new();
    let components: Vec<_> = r
        .subpath
        .split('/')
        .filter(|p| !p.is_empty())
        .chain(["servers"])
        .collect();
    for (index, component) in components.iter().enumerate() {
        let entries = git.ls_tree(&dir, commit, &tree)?;
        let Some(entry) = entries.iter().find(|e| e.name == component.as_bytes()) else {
            if index + 1 == components.len() {
                return Ok(snapshot);
            }
            return Err(unavailable(&spec.id, ROOT_MISSING));
        };
        if entry.kind != "tree" || entry.mode != "040000" {
            return Err(unavailable(&spec.id, NOT_A_TREE));
        }
        if !tree.is_empty() {
            tree.push('/')
        }
        tree.push_str(component);
    }
    let entries = git.ls_tree(&dir, commit, &tree)?;
    if entries.len() > MAX_ENTRIES {
        return Err(unavailable(&spec.id, TOO_MANY_ENTRIES));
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
    Ok(snapshot)
}

/// Reads the definitions at the checkout's HEAD. A HEAD held against the
/// record makes the source unavailable until `source refresh` accepts it.
fn inspect(spec: &SourceSpec, r: &Registration) -> Result<(SourceSnapshot, CommitId)> {
    let (git, commit) = usable_head(spec, r)?;
    if let Some(hold) = hold(&git, spec, r, &commit)? {
        return Err(hold.error(&spec.id));
    }
    Ok((read_tree(&git, spec, r, &commit)?, commit))
}

pub(super) fn scan(spec: &SourceSpec, registration: &Registration) -> SourceSnapshot {
    inspect(spec, registration)
        .map(|(snapshot, _)| snapshot)
        .unwrap_or_else(|error| {
            let unavailable = match error {
                Error::SourceHeld { record, .. } => Unavailable::Held { record },
                Error::InheritedSourceUnavailable { reason, .. } => {
                    Unavailable::Other(reason.to_owned())
                }
                other => Unavailable::Other(other.message()),
            };
            empty_snapshot(spec, None, Some(unavailable))
        })
}

/// An invalid definition at the published commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDefinition {
    /// The file, such as `servers/demo.toml`.
    pub file: String,
    /// The broken rule.
    pub rule: Rule,
}

/// What a publish found and wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    /// Why the source was held before this publish; `source refresh`
    /// releases it.
    pub released: Option<Hold>,
    /// The invalid definitions at the published commit. They are recorded
    /// with a null hash and do not stop the publish.
    pub invalid: Vec<InvalidDefinition>,
}

/// Inspects the checkout's HEAD, validated as resolution validates it,
/// and with `write` replaces the record (the caller holds the store lock).
/// A HEAD held against the record is accepted, and the hold reported in
/// [`Published::released`]. Invalid definitions do not stop it, so the
/// anchor always advances. A failed inspection (an unavailable source, a
/// Git error) writes nothing and preserves the old record.
fn publish_head(
    paths: &StorePaths,
    spec: &SourceSpec,
    config: &Config,
    write: bool,
) -> Result<Published> {
    let r = registration(spec)?;
    let (git, commit) = usable_head(spec, r)?;
    let released = hold(&git, spec, r, &commit)?;
    let mut snapshot = read_tree(&git, spec, r, &commit)?;
    super::prepare_snapshots(
        std::slice::from_mut(&mut snapshot),
        config,
        &approval::load(paths)?,
    );
    if write {
        write_record(paths, spec, r, &commit, &snapshot)?;
    }
    let invalid = snapshot
        .files
        .iter()
        .filter_map(|file| {
            file.outcome
                .as_ref()
                .err()
                .map(|problem| InvalidDefinition {
                    file: file.file.clone(),
                    rule: problem.rule,
                })
        })
        .collect();
    Ok(Published { released, invalid })
}

/// `source refresh`: accepts the checkout's current HEAD and, unless
/// `dry_run`, records it (the caller holds the store lock). The dry run
/// reports the same without writing.
pub fn refresh(
    paths: &StorePaths,
    spec: &SourceSpec,
    config: &Config,
    dry_run: bool,
) -> Result<Published> {
    publish_head(paths, spec, config, !dry_run)
}

/// The regular publish of `sync`, under the store lock the caller holds. It
/// records `scanned`, the commit the scan read, and does not read the
/// checkout's HEAD again; it checks that `scanned` descends from the
/// record's commit, the check `source refresh` skips. A commit outside the
/// anchor's history is not published, and the source counts as held
/// (`source_held`).
pub fn publish(
    paths: &StorePaths,
    spec: &SourceSpec,
    config: &Config,
    scanned: &CommitId,
) -> Result<()> {
    let r = registration(spec)?;
    let git = Git::locate(&Environment::from_process())?;
    if let Some(hold) = hold(&git, spec, r, scanned)? {
        return Err(hold.error(&spec.id));
    }
    let mut snapshot = read_tree(&git, spec, r, scanned)?;
    super::prepare_snapshots(
        std::slice::from_mut(&mut snapshot),
        config,
        &approval::load(paths)?,
    );
    write_record(paths, spec, r, scanned, &snapshot)
}

/// The registration of an inherited source; a directory source has none.
fn registration(spec: &SourceSpec) -> Result<&Registration> {
    spec.inherited().ok_or_else(|| Error::Io {
        operation: "read the registration of inherited source",
        path: spec.root().to_path_buf(),
        kind: std::io::ErrorKind::InvalidInput,
    })
}

/// Writes the record of a fully inspected commit; files with an invalid
/// definition get a null hash.
fn write_record(
    paths: &StorePaths,
    spec: &SourceSpec,
    identity: &Registration,
    commit: &CommitId,
    snapshot: &SourceSnapshot,
) -> Result<()> {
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
    let root = paths.source_dir(&spec.id);
    let bytes = serde_json::to_vec(
        &serde_json::json!({"identity":identity,"commit":commit.to_string(),"files":files}),
    )
    .map_err(|_| Error::Io {
        operation: "encode",
        path: root.join("inherited.json"),
        kind: std::io::ErrorKind::InvalidData,
    })?;
    ensure_dir(&paths.sources)?;
    ensure_dir(&root)?;
    write_atomic(&root.join("inherited.json"), &bytes)?;
    Ok(())
}

/// Creates a store directory (`sources/` or a source's record directory,
/// mode `0700`) when it is missing. Refuses an entry that is not a
/// directory, a symlink included, so nothing is ever written outside the
/// store.
fn ensure_dir(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(Error::StorePathInvalid {
            path: path.to_path_buf(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::mcp::store::create_dir(path).or_else(|error| {
                // Another process may have created it meanwhile.
                if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                    Ok(())
                } else {
                    Err(error)
                }
            })
        }
        Err(error) => Err(Error::io("read", path, &error)),
    }
}

/// The error for a command that needs `snapshot`, an unavailable inherited
/// source: `source_held` for a held source, otherwise
/// `inherited_source_unavailable` with the fixed reason its scan found.
/// `None` when the source is available or a directory source.
pub fn unavailable_error(snapshot: &SourceSnapshot) -> Option<Error> {
    Some(match snapshot.unavailable.as_ref()? {
        Unavailable::Held { record } => Error::SourceHeld {
            id: snapshot.id.clone(),
            record: record.clone(),
        },
        Unavailable::Other(text) => Error::InheritedSourceUnavailable {
            id: snapshot.id.clone(),
            reason: SCAN_REASONS
                .iter()
                .copied()
                .find(|reason| reason == text)
                .unwrap_or(NOT_INSPECTABLE),
            path: None,
        },
    })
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
            if let Some(error) = snapshots
                .iter()
                .find(|s| s.id == id)
                .and_then(unavailable_error)
            {
                return Err(error);
            }
            return Err(Error::ServerNotOffered {
                server: server.to_owned(),
                source_id: id.to_owned(),
            });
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
            return Err(Error::SourceSelectionRequired {
                server: server.to_owned(),
                offers: offers.iter().map(|s| s.id.clone()).collect(),
                select_first: false,
            });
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
    let current = inspect(spec, r).map(|(_, commit)| commit.to_string());
    let last = if current.is_err() {
        // The fields `publish` writes; anything else is skipped unread.
        #[derive(Deserialize, Serialize)]
        struct DiagnosticSnapshot {
            identity: serde_json::Value,
            commit: serde_json::Value,
            files: serde_json::Value,
        }
        let snapshot = record(spec, r);
        read_regular_capped(&snapshot, MAX_RECORD_BYTES)
            .ok()
            .and_then(|b| serde_json::from_slice::<DiagnosticSnapshot>(&b).ok())
    } else {
        None
    };
    Some((
        current.is_ok(),
        serde_json::json!({
            "kind": "dalo_team",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::source::{SpecOrigin, source_specs};

    #[test]
    fn registration_should_serialize_as_the_record_identity() {
        let registration = Registration {
            parent: PathBuf::from("/dalo"),
            registration: "team".to_owned(),
            url: Some("https://example.test/team.git".to_owned()),
            subpath: "team".to_owned(),
            checkout: PathBuf::from("/dalo/checkout"),
            enabled: true,
        };
        assert_eq!(
            serde_json::to_string(&registration).unwrap(),
            r#"{"parent":"/dalo","registration":"team","url":"https://example.test/team.git","subpath":"team","checkout":"/dalo/checkout","enabled":true}"#
        );
        let entry = SourceEntry {
            id: "dalo-team".to_owned(),
            priority: 1,
            origin: SourceOrigin::Inherited(registration.clone()),
        };
        assert!(entry.needs_approval());
        assert_eq!(entry.url(), Some("https://example.test/team.git"));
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
    fn the_id_should_bind_every_part_of_the_identity() {
        let parent = Path::new("/dalo");
        let url = Some("/srv/team repo");
        let id = stable_id(parent, "team", url, "team").unwrap();
        assert_eq!(id, "dalo-c4089f239e66a28ae4cbffbc425");
        assert_eq!(
            stable_id(parent, "team", None, "team").unwrap(),
            "dalo-07681c5bfc6b3da024d802e4300"
        );
        for other in [
            stable_id(Path::new("/other"), "team", url, "team"),
            stable_id(parent, "other", url, "team"),
            stable_id(parent, "team", Some("/srv/team@repo"), "team"),
            stable_id(parent, "team", url, ""),
            // No URL hashes `null`, which differs from every URL, the empty
            // one included.
            stable_id(parent, "team", None, "team"),
            stable_id(parent, "team", Some(""), "team"),
        ] {
            assert_ne!(other.unwrap(), id);
        }
    }

    /// Runs git in `dir` with an isolated configuration, or `None` without
    /// git on `PATH`.
    fn git_in(dir: &Path, home: &Path, args: &[&str]) -> Option<String> {
        let output = std::process::Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH")?)
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .ok()?;
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Some(String::from_utf8(output.stdout).unwrap().trim().to_owned())
    }

    #[test]
    fn publish_for_sync_should_refuse_a_commit_outside_the_anchor_history() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let checkout = temp.path().join("checkout");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(checkout.join("servers")).unwrap();
        fs::write(
            checkout.join("servers/demo.toml"),
            "name = \"demo\"\n[transport]\ntype = \"stdio\"\ncommand = \"one\"\n",
        )
        .unwrap();
        let git = |args: &[&str]| git_in(&checkout, &home, args);
        if git(&["init", "-q"]).is_none() {
            return;
        }
        git(&["symbolic-ref", "HEAD", "refs/heads/main"]).unwrap();
        let commit_all = |message: &str| {
            git(&["add", "-A"]).unwrap();
            git(&["commit", "-q", "-m", message]).unwrap();
            CommitId::parse(&git(&["rev-parse", "HEAD"]).unwrap()).unwrap()
        };
        let first = commit_all("first");
        fs::write(checkout.join("README"), "second").unwrap();
        let second = commit_all("second");
        // A sibling of `second`: it does not descend from it.
        git(&["checkout", "-q", "-b", "other", first.to_string().as_str()]).unwrap();
        fs::write(checkout.join("README"), "other").unwrap();
        let other = commit_all("other");
        git(&["checkout", "-q", "main"]).unwrap();

        let parent = temp.path().join("dalo");
        fs::create_dir_all(parent.join("mcp")).unwrap();
        let paths = StorePaths::new(parent.join("mcp"));
        let spec = SourceSpec {
            id: "dalo-team".to_owned(),
            priority: 1,
            builtin: false,
            origin: crate::mcp::source::SpecOrigin::Inherited(Registration {
                parent,
                registration: "team".to_owned(),
                url: Some("/srv/team".to_owned()),
                subpath: String::new(),
                checkout: checkout.clone(),
                enabled: true,
            }),
        };
        let config = Config::default();
        let commit_of = || {
            let bytes = fs::read(paths.source_dir("dalo-team").join("inherited.json")).unwrap();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["commit"].clone()
        };
        // The first publish records the scanned commit, not HEAD.
        publish(&paths, &spec, &config, &first).unwrap();
        assert_eq!(commit_of(), first.to_string());
        publish(&paths, &spec, &config, &second).unwrap();
        assert_eq!(commit_of(), second.to_string());
        let error = publish(&paths, &spec, &config, &other).unwrap_err();
        assert!(
            matches!(&error, Error::SourceHeld { id, record: None } if id == "dalo-team"),
            "{error:?}"
        );
        assert_eq!(commit_of(), second.to_string());
        // `source refresh` skips the check and accepts HEAD.
        git(&["checkout", "-q", "other"]).unwrap();
        let refreshed = refresh(&paths, &spec, &config, false).unwrap();
        assert_eq!(refreshed.released, Some(Hold::Moved { from: second }));
        assert_eq!(commit_of(), other.to_string());
    }

    #[test]
    fn definition_stems_should_strip_exactly_one_suffix() {
        assert_eq!(definition_stem("github.toml"), Some("github"));
        assert_eq!(definition_stem("github.toml.toml"), Some("github.toml"));
        assert!(!is_valid_name("github.toml"));
        assert_eq!(definition_stem(".hidden.toml"), None);
        assert_eq!(definition_stem("README.md"), None);
        assert_eq!(definition_stem("github.TOML"), None);
    }
}
