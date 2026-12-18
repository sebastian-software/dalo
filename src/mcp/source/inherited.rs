//! Read-only projection of registered Dalo team checkouts into MCP sources.
//! IDs bind the canonical parent store, registration, remote and scoped root.
use std::collections::BTreeSet;
use std::fs::{self, File, TryLockError};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{MAX_DEFINITION_BYTES, MAX_ENTRIES, SourceSpec};
use crate::git::read_only::{CommitId, Git};
use crate::mcp::config::{Config, SourceEntry, SourceOrigin};
use crate::mcp::definition::{OverrideSites, is_valid_name, parse_definition_with_sites};
use crate::mcp::error::{Error, Result};
use crate::mcp::resolver::{FileEntry, FileProblem, SourceSnapshot};
use crate::mcp::rule::Rule;
use crate::mcp::store::{Environment, StorePaths};

/// Identity and checkout of a Dalo team source, taken from the current Dalo
/// registration on every load.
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

impl Registration {
    /// Whether this registration can offer definitions after a checkout inspection.
    pub(crate) fn can_offer(&self) -> bool {
        self.enabled && self.url.is_some()
    }
}

/// The source `id` names: itself when a source has that ID, otherwise the
/// inherited source of the Dalo team source registered as `id`. The hashed
/// ID stays what approvals and selections bind; the team source ID is only
/// a way to type it.
///
/// A hash-shaped ID (`dalo-` and 27 hex digits) is never expanded, even when
/// no source has it: it may name a detached identity that `approvals.toml`
/// still holds, and a team source registered under that text must not
/// redirect it to its own, new identity.
pub fn resolve_alias(config: &Config, id: &str) -> String {
    if id == crate::mcp::config::LOCAL_SOURCE_ID || config.source(id).is_some() || !is_alias(id) {
        return id.to_owned();
    }
    let mut matching = config.sources.iter().filter(|source| {
        source
            .inherited()
            .is_some_and(|registration| registration.registration == id)
    });
    match (matching.next(), matching.next()) {
        (Some(source), None) => source.id.clone(),
        _ => id.to_owned(),
    }
}

/// Whether `id` has the shape of an inherited source ID (see [`stable_id`]).
pub(crate) fn is_hash_id(id: &str) -> bool {
    id.strip_prefix("dalo-").is_some_and(|hash| {
        hash.len() == STABLE_ID_HASH_LEN
            && hash
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether a Dalo team source ID can stand for its inherited source: a valid
/// core source ID that is not hash-shaped. A hand-edited Dalo configuration
/// can hold any text, which is never offered, shown or expanded as an alias.
pub(crate) fn is_alias(id: &str) -> bool {
    crate::source::is_valid_source_id(id) && !is_hash_id(id)
}

/// The Dalo team source IDs that name inherited sources, as candidates of a
/// "did you mean" hint next to the source IDs. Only IDs that
/// [`resolve_alias`] expands are offered: not one a source of that ID
/// shadows, which would select that source instead.
pub fn aliases(config: &Config) -> impl Iterator<Item = &str> {
    config
        .sources
        .iter()
        .filter_map(|source| source.inherited())
        .map(|registration| registration.registration.as_str())
        .filter(|id| resolve_alias(config, id) != *id)
}

/// A text for people to read with every quoted inherited source ID, such
/// as `` `dalo-74762911378e93edf5863fad071` ``, shown as its team source ID
/// and the start of the hash: `` `company` (dalo-7476…) ``. Use it on prose
/// only: a command keeps the full ID, which binds approvals exactly. A team
/// source ID that is no alias keeps the hashed ID as it is.
pub fn humanize(config: &Config, text: &str) -> String {
    let mut text = text.to_owned();
    for source in &config.sources {
        if let Some(registration) = source.inherited()
            && is_alias(&registration.registration)
        {
            text = text.replace(
                &format!("`{}`", source.id),
                &format!(
                    "`{}` ({}…)",
                    crate::mcp::output::escape_field(&registration.registration),
                    source.id.get(..9).unwrap_or(&source.id)
                ),
            );
        }
    }
    text
}

/// Hex digits of the hash in an inherited source ID.
const STABLE_ID_HASH_LEN: usize = 27;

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
    Ok(format!("dalo-{}", &hash[..STABLE_ID_HASH_LEN]))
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

/// The checks every use of the source needs: a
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

/// A snapshot of `spec` without files: available or
/// unavailable for `unavailable`.
fn empty_snapshot(spec: &SourceSpec, unavailable: Option<String>) -> SourceSnapshot {
    SourceSnapshot {
        inherited: true,
        id: spec.id.clone(),
        priority: 1,
        available: unavailable.is_none(),
        unavailable,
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
    let mut snapshot = empty_snapshot(spec, None);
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

/// Reads the definitions at the checkout's current commit.
fn inspect(spec: &SourceSpec, r: &Registration) -> Result<(SourceSnapshot, CommitId)> {
    let (git, commit) = usable_head(spec, r)?;
    Ok((read_tree(&git, spec, r, &commit)?, commit))
}

pub(super) fn scan(spec: &SourceSpec, registration: &Registration) -> SourceSnapshot {
    inspect(spec, registration)
        .map(|(snapshot, _)| snapshot)
        .unwrap_or_else(|error| {
            let unavailable = match error {
                Error::InheritedSourceUnavailable { reason, .. } => reason.to_owned(),
                other => other.message(),
            };
            empty_snapshot(spec, Some(unavailable))
        })
}

/// The error for a command that needs `snapshot`, an unavailable inherited
/// source: `inherited_source_unavailable` with the fixed reason its scan found.
/// `None` when the source is available or a directory source.
pub fn unavailable_error(snapshot: &SourceSnapshot) -> Option<Error> {
    let text = snapshot.unavailable.as_deref()?;
    Some(Error::InheritedSourceUnavailable {
        id: snapshot.id.clone(),
        reason: SCAN_REASONS
            .iter()
            .copied()
            .find(|reason| *reason == text)
            .unwrap_or(NOT_INSPECTABLE),
        path: None,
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
    let registry = crate::mcp::target::Registry::load(paths)?;
    let (source, native_source) = registry.affiliation(server)?;
    if source.is_some() {
        return Ok(source);
    }
    if offers
        .iter()
        .any(|s| config.source(&s.id).is_some_and(is_inherited))
    {
        let full = crate::mcp::target::TargetState::load(paths, &registry)?;
        let mut recorded = full.recorded_sources(server);
        if recorded.len() > 1 {
            return Err(Error::SourceSelectionRequired {
                server: server.to_owned(),
                offers: recorded.into_iter().collect(),
                select_first: true,
            });
        }
        if let Some(source) = recorded.pop_first().or(native_source) {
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

/// Availability and provenance from the same checkout inspection.
pub fn inspect_provenance(spec: &SourceSpec) -> Option<(bool, serde_json::Value)> {
    let r = spec.inherited()?;
    let current = inspect(spec, r).map(|(_, commit)| commit.to_string());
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
            source_conflicts: Default::default(),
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

    fn inherited_config(registrations: &[(&str, &str)]) -> Config {
        Config {
            sources: registrations
                .iter()
                .map(|(id, registration)| SourceEntry {
                    id: (*id).to_owned(),
                    priority: 1,
                    origin: SourceOrigin::Inherited(Registration {
                        parent: PathBuf::from("/dalo"),
                        registration: (*registration).to_owned(),
                        url: Some("https://example.test/team.git".to_owned()),
                        subpath: String::new(),
                        checkout: PathBuf::from("/dalo/checkout"),
                        enabled: true,
                    }),
                })
                .collect(),
            selections: Vec::new(),
            source_conflicts: Default::default(),
        }
    }

    #[test]
    fn only_valid_team_ids_should_stand_for_their_inherited_source() {
        let old = "dalo-c4089f239e66a28ae4cbffbc425";
        let new = "dalo-07681c5bfc6b3da024d802e4300";
        let forged = "team\nnext: dalo mcp approve x";
        let config = inherited_config(&[
            // A team source registered under the hash of an earlier
            // identity, which `approvals.toml` may still hold.
            (new, old),
            ("dalo-aaaaaaaaaaaaaaaaaaaaaaaaaaa", "dalo-other"),
            (
                "dalo-bbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "team\nnext: dalo mcp approve x",
            ),
        ]);
        assert!(is_hash_id(old));
        assert!(!is_hash_id("dalo-other"));
        assert_eq!(resolve_alias(&config, old), old);
        assert_eq!(resolve_alias(&config, forged), forged);
        assert_eq!(
            resolve_alias(&config, "dalo-other"),
            "dalo-aaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(aliases(&config).collect::<Vec<_>>(), ["dalo-other"]);
        // A source of the alias's own ID shadows it: typing the alias selects
        // that source, so it is never suggested.
        let mut shadowed = inherited_config(&[("dalo-aaaaaaaaaaaaaaaaaaaaaaaaaaa", "team")]);
        let mut native = shadowed.sources[0].clone();
        native.id = "team".to_owned();
        native.origin = SourceOrigin::Directory {
            path: PathBuf::from("/team-mcp"),
        };
        shadowed.sources.push(native);
        assert_eq!(resolve_alias(&shadowed, "team"), "team");
        assert_eq!(aliases(&shadowed).count(), 0);
        let prose = humanize(
            &config,
            &format!("`{new}` and `dalo-bbbbbbbbbbbbbbbbbbbbbbbbbbb`"),
        );
        assert_eq!(
            prose,
            format!("`{new}` and `dalo-bbbbbbbbbbbbbbbbbbbbbbbbbbb`")
        );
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
