//! `approvals.toml`: source-qualified approvals, revoked markers and accepted
//! risks. This is the file layer: the data model, a strict parser, the
//! canonical rendering and the atomic write. The approval and audit gate
//! that consumes it runs at resolve time.
//!
//! ```toml
//! schema_version = 1
//!
//! [[approvals]]
//! source = "personal"
//! server = "github"
//! url = "git@github.com:me/mcp.git"
//! hashes = ["<definition_hash>", "<definition_hash>"]
//!
//! [[revoked]]
//! source = "personal"
//! server = "github"
//! url = "git@github.com:me/mcp.git"
//!
//! [[accepted_risks]]
//! source = "personal"
//! server = "github"
//! url = "git@github.com:me/mcp.git"
//! definition_hash = "<definition_hash>"
//! findings_hash = "<findings hash>"
//! reason = "pinned by digest upstream"
//! accepted_at = 1793462400
//! ```
//!
//! - An approval keeps a *set* of approved `definition_hash` values per
//!   (source, server), so a rollback to an earlier approved commit needs no
//!   re-approval. It applies only while the source's URL matches `url`.
//! - **Rollback guard:** a rollback must not silently restore a broader
//!   automatic approval or lose a `deny`. Recording a *new* approved hash
//!   ([`Approvals::approve_guarded`]) drops every earlier hash of that set
//!   whose definition grants `allow` / Codex `approve` (as server default
//!   or for a tool) where the newly approved definition does not
//!   ([`DropReason::BroaderApprove`]), or lacks a `deny` the newly approved
//!   definition has ([`DropReason::LostDeny`]), compared per client on one
//!   effective policy of the neutral and the native form
//!   ([`GuardPolicy`]), so restoring it needs a new review. The file keeps
//!   hashes only, so the caller resolves the earlier definitions (from the
//!   Git source's history, [`crate::mcp::source::history`]); a hash it cannot
//!   resolve is dropped too (fail safe). Every other rollback stays free.
//!   The format is unchanged.
//! - A revoked marker is recorded by `revoke`, which also drops the
//!   approvals and accepted risks of that (source, server); a later approval
//!   clears it. It records the source URL at revoke time, but blocks the
//!   (source, server) whatever the current URL (fail closed: a revoke is
//!   never undone by re-adding the source); a marker whose source is no
//!   longer a registered Git source with that URL is reported as orphaned.
//! - An accepted risk is bound to the source URL, the `definition_hash` and
//!   the findings hash; it does not approve, and it does not clear a revoked
//!   marker (so a revoked server with findings can be accepted, then
//!   approved). An approval under a new URL drops the risks accepted under
//!   another one.
//!
//! The file follows the `config.toml` rules: created on the first write,
//! written atomically under the store lock, parsed strictly. Any deviation
//! makes it corrupt (`approvals-corrupt`, exit 3) and it is never rewritten.
//! URLs are parsed with [`validate_url_syntax`] only: the secret rules run
//! when a URL is entered, so a later, stricter heuristic never turns the
//! file corrupt. [`save`] refuses to write what [`Approvals::parse`] would
//! reject.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Table, value};

use crate::mcp::audit::{Finding, findings_hash};
const SCHEMA_VERSION: i64 = 1;
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::{Error, Result};
use crate::mcp::git::validate_url_syntax;
use crate::mcp::resolver::GateVerdict;
use crate::mcp::spanned::{self, Entry, Node, NodeKind};
use crate::mcp::store::{StoreLock, StorePaths, StoreWarning, write_atomic};

mod guard;

pub use guard::GuardPolicy;

/// Maximum length of a risk-acceptance reason, in characters.
pub const MAX_REASON_CHARS: usize = 500;

/// A (source, server) pair: the unit of approval.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApprovalKey {
    /// The source id.
    pub source: String,
    /// The server name.
    pub server: String,
}

impl ApprovalKey {
    /// A key from its parts.
    #[must_use]
    pub fn new(source: &str, server: &str) -> Self {
        Self {
            source: source.to_owned(),
            server: server.to_owned(),
        }
    }
}

/// The approved definition hashes of a (source, server), bound to a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// The source URL at approval time.
    pub url: String,
    /// The approved `definition_hash` values; never empty.
    pub hashes: BTreeSet<String>,
}

/// An accepted audit risk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedRisk {
    /// The source URL at acceptance time.
    pub url: String,
    /// The `definition_hash` the acceptance is bound to.
    pub definition_hash: String,
    /// The hash of the audit findings (rule ids and matched arguments).
    pub findings_hash: String,
    /// The user's reason, at most [`MAX_REASON_CHARS`] characters.
    pub reason: String,
    /// When it was accepted, in Unix epoch seconds.
    pub accepted_at: u64,
}

/// Why the rollback guard dropped an earlier approved hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DropReason {
    /// Its definition grants `approve` where the newly approved one does
    /// not.
    BroaderApprove,
    /// Its definition could not be resolved (fail safe).
    Unresolved,
    /// Its definition lacks a `deny` the newly approved one has (a native
    /// `enabled_tools` counts as a `deny` of every tool it does not list).
    LostDeny,
}

impl DropReason {
    /// The explanation in text output.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            DropReason::BroaderApprove => "its definition grants `approve` where this one does not",
            DropReason::Unresolved => "its definition could not be read from the source's history",
            DropReason::LostDeny => "its definition lacks a `deny` this one has",
        }
    }
}

/// An earlier approved hash that the rollback guard drops.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct DroppedHash {
    /// The dropped `definition_hash`.
    pub definition_hash: String,
    /// Why it is dropped.
    pub reason: DropReason,
}

/// The parsed `approvals.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Approvals {
    approvals: BTreeMap<ApprovalKey, Approval>,
    /// Revoked markers, with the source URL at revoke time.
    revoked: BTreeMap<ApprovalKey, String>,
    risks: BTreeMap<(ApprovalKey, String), AcceptedRisk>,
}

/// What an orphaned entry of `approvals.toml` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OrphanKind {
    /// An approval or an accepted risk: it applies to nothing.
    Approval,
    /// A revoked marker: it still blocks its (source, server).
    Revoked,
}

/// An entry of `approvals.toml` whose source is not a registered Git
/// source with the recorded URL.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Orphan {
    /// The (source, server).
    pub key: ApprovalKey,
    /// What the entry is.
    pub kind: OrphanKind,
}

/// Whether text is a 64-character lowercase hex hash.
fn is_hash(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Approvals {
    /// Whether `definition_hash` is approved for `key` under `url`.
    #[must_use]
    pub fn is_approved(&self, key: &ApprovalKey, url: &str, definition_hash: &str) -> bool {
        self.approvals.get(key).is_some_and(|approval| {
            approval.url == url && approval.hashes.contains(definition_hash)
        })
    }

    /// The approval record of `key`, whatever its URL.
    #[must_use]
    pub fn approval(&self, key: &ApprovalKey) -> Option<&Approval> {
        self.approvals.get(key)
    }

    /// Approves `definition_hash` for `key` under `url` and clears a revoked
    /// marker. An approval recorded under another URL is replaced, and risks
    /// accepted under another URL are dropped, so a re-added source with a
    /// new URL starts from scratch. Returns whether the hash was newly
    /// approved.
    pub fn approve(&mut self, key: &ApprovalKey, url: &str, definition_hash: &str) -> bool {
        self.revoked.remove(key);
        self.risks
            .retain(|(risk_key, _), risk| risk_key != key || risk.url == url);
        let approval = self
            .approvals
            .entry(key.clone())
            .or_insert_with(|| Approval {
                url: url.to_owned(),
                hashes: BTreeSet::new(),
            });
        if approval.url != url {
            approval.url = url.to_owned();
            approval.hashes.clear();
        }
        approval.hashes.insert(definition_hash.to_owned())
    }

    /// The approved hashes of `key` under `url`, sorted; empty when the
    /// approval is recorded under another URL or not at all.
    #[must_use]
    pub fn approved_hashes(&self, key: &ApprovalKey, url: &str) -> BTreeSet<String> {
        self.approvals
            .get(key)
            .filter(|approval| approval.url == url)
            .map(|approval| approval.hashes.clone())
            .unwrap_or_default()
    }

    /// The earlier approved hashes the rollback guard checks when
    /// `definition_hash` is approved for `key` under `url`: the other
    /// hashes of the set, sorted. Empty when the hash is approved already
    /// (nothing new is recorded) and when the approval starts from scratch
    /// (no record, or one under another URL). They are checked even when
    /// `approved` grants `approve` to every Codex tool and uses no deny
    /// (`GuardPolicy::skips_guard`): nothing can be broader on Codex
    /// then, but an earlier neutral `allow` can still reach Claude Code
    /// ([`Self::rollback_drops`]).
    #[must_use]
    pub fn guarded_hashes(
        &self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
    ) -> BTreeSet<String> {
        match self.approvals.get(key) {
            Some(approval) if approval.url == url && !approval.hashes.contains(definition_hash) => {
                approval.hashes.clone()
            }
            _ => BTreeSet::new(),
        }
    }

    /// The earlier approved hashes the rollback guard drops when
    /// `definition_hash` is approved with the policy `approved`, sorted by
    /// hash. `earlier` holds the policies of the resolved definitions behind
    /// [`Self::guarded_hashes`]; a guarded hash missing from it is dropped as
    /// [`DropReason::Unresolved`] (fail closed), whatever `approved` grants:
    /// a definition the guard cannot read could carry a neutral `allow` for
    /// Claude Code, so restoring it later needs a fresh review. When
    /// `approved` grants `approve` to every Codex tool and uses no deny
    /// (`GuardPolicy::skips_guard`), only the Claude Code side can be
    /// broader: a resolved hash is dropped only when its neutral `allow`
    /// reaches Claude Code beyond `approved`.
    #[must_use]
    pub fn rollback_drops(
        &self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
        approved: &GuardPolicy,
        earlier: &BTreeMap<String, GuardPolicy>,
    ) -> Vec<DroppedHash> {
        self.guarded_hashes(key, url, definition_hash)
            .into_iter()
            .filter_map(|hash| {
                let reason = match earlier.get(&hash) {
                    None => DropReason::Unresolved,
                    Some(policy) => policy.drop_reason(approved)?,
                };
                Some(DroppedHash {
                    definition_hash: hash,
                    reason,
                })
            })
            .collect()
    }

    /// [`Self::approve`] with the rollback guard: also drops the
    /// [`Self::rollback_drops`]. Returns whether the hash was newly
    /// approved, and the dropped hashes.
    pub fn approve_guarded(
        &mut self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
        approved: &GuardPolicy,
        earlier: &BTreeMap<String, GuardPolicy>,
    ) -> (bool, Vec<DroppedHash>) {
        let dropped = self.rollback_drops(key, url, definition_hash, approved, earlier);
        let newly = self.approve(key, url, definition_hash);
        if let Some(approval) = self.approvals.get_mut(key) {
            for item in &dropped {
                approval.hashes.remove(&item.definition_hash);
            }
        }
        (newly, dropped)
    }

    /// Whether `key` carries a revoked marker, whatever its URL.
    #[must_use]
    pub fn is_revoked(&self, key: &ApprovalKey) -> bool {
        self.revoked.contains_key(key)
    }

    /// The servers of `source` that carry a revoked marker, whatever its URL.
    pub fn revoked_servers<'a>(&'a self, source: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.revoked
            .keys()
            .filter(move |key| key.source == source)
            .map(|key| key.server.as_str())
    }

    /// Every (source, server) that carries a revoked marker, whatever its
    /// URL, in (source, server) order.
    pub fn revoked_keys(&self) -> impl Iterator<Item = &ApprovalKey> {
        self.revoked.keys()
    }

    /// Revokes `key` under the source URL `url`: drops its approvals and
    /// accepted risks and records a revoked marker. Returns whether anything
    /// was approved before.
    pub fn revoke(&mut self, key: &ApprovalKey, url: &str) -> bool {
        self.risks.retain(|(risk_key, _), _| risk_key != key);
        self.revoked.insert(key.clone(), url.to_owned());
        self.approvals.remove(key).is_some()
    }

    /// The accepted risk of `key` for `definition_hash` under `url`.
    #[must_use]
    pub fn accepted_risk(
        &self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
    ) -> Option<&AcceptedRisk> {
        self.risks
            .get(&(key.clone(), definition_hash.to_owned()))
            .filter(|risk| risk.url == url)
    }

    /// Whether an accepted risk of `key` matches `definition_hash` under
    /// `url` and the hash of `findings`. No findings need no acceptance.
    #[must_use]
    pub fn risk_accepted(
        &self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
        findings: &[Finding],
    ) -> bool {
        findings.is_empty()
            || self
                .accepted_risk(key, url, definition_hash)
                .is_some_and(|risk| risk.findings_hash == findings_hash(findings))
    }

    /// The gate verdict on a Git-source definition: `revoked` first, then
    /// `pending-approval` unless the hash is approved under `url`, then
    /// `risk-not-accepted` unless the findings are accepted.
    #[must_use]
    pub fn verdict(
        &self,
        key: &ApprovalKey,
        url: &str,
        definition_hash: &str,
        findings: &[Finding],
    ) -> GateVerdict {
        if self.is_revoked(key) {
            GateVerdict::Revoked
        } else if !self.is_approved(key, url, definition_hash) {
            GateVerdict::PendingApproval
        } else if !self.risk_accepted(key, url, definition_hash, findings) {
            GateVerdict::RiskNotAccepted
        } else {
            GateVerdict::Approved
        }
    }

    /// Records an accepted risk, replacing one for the same definition hash.
    pub fn accept_risk(&mut self, key: &ApprovalKey, risk: AcceptedRisk) {
        self.risks
            .insert((key.clone(), risk.definition_hash.clone()), risk);
    }

    /// The approvals, accepted risks and revoked markers whose source is
    /// not a registered Git source with the recorded URL, one per (key,
    /// kind). `url_of` returns the current URL of a registered Git source.
    #[must_use]
    pub fn orphaned<'a>(&self, url_of: impl Fn(&str) -> Option<&'a str>) -> Vec<Orphan> {
        let approvals = self
            .approvals
            .iter()
            .map(|(key, approval)| (key, approval.url.as_str(), OrphanKind::Approval));
        let risks = self
            .risks
            .iter()
            .map(|((key, _), risk)| (key, risk.url.as_str(), OrphanKind::Approval));
        let revoked = self
            .revoked
            .iter()
            .map(|(key, url)| (key, url.as_str(), OrphanKind::Revoked));
        let orphaned: BTreeSet<Orphan> = approvals
            .chain(risks)
            .chain(revoked)
            .filter(|(key, url, _)| url_of(&key.source) != Some(*url))
            .map(|(key, _, kind)| Orphan {
                key: key.clone(),
                kind,
            })
            .collect();
        orphaned.into_iter().collect()
    }

    /// Parses `approvals.toml` text.
    ///
    /// # Errors
    ///
    /// [`Error::ApprovalsCorrupt`] or [`Error::SchemaUnsupported`], naming
    /// `path`.
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        match parse(text) {
            Ok(approvals) => Ok(approvals),
            Err(Ok(found)) => Err(Error::SchemaUnsupported {
                path: path.to_path_buf(),
                found,
            }),
            Err(Err(Corrupt { field, offset })) => {
                let (line, column) = spanned::line_column(text, offset.unwrap_or(0));
                Err(Error::ApprovalsCorrupt {
                    path: path.to_path_buf(),
                    line,
                    column,
                    field,
                })
            }
        }
    }

    /// Renders the canonical text, every list sorted by source and server.
    #[must_use]
    pub fn render(&self) -> String {
        let mut document = DocumentMut::new();
        document["schema_version"] = value(SCHEMA_VERSION);
        let key_table = |key: &ApprovalKey| {
            let mut table = Table::new();
            table["source"] = value(key.source.as_str());
            table["server"] = value(key.server.as_str());
            table
        };
        if !self.approvals.is_empty() {
            let mut array = ArrayOfTables::new();
            for (key, approval) in &self.approvals {
                let mut table = key_table(key);
                table["url"] = value(approval.url.as_str());
                let mut hashes = Array::new();
                for hash in &approval.hashes {
                    hashes.push(hash.as_str());
                }
                table["hashes"] = value(hashes);
                array.push(table);
            }
            document["approvals"] = toml_edit::Item::ArrayOfTables(array);
        }
        if !self.revoked.is_empty() {
            let mut array = ArrayOfTables::new();
            for (key, url) in &self.revoked {
                let mut table = key_table(key);
                table["url"] = value(url.as_str());
                array.push(table);
            }
            document["revoked"] = toml_edit::Item::ArrayOfTables(array);
        }
        if !self.risks.is_empty() {
            let mut array = ArrayOfTables::new();
            for ((key, _), risk) in &self.risks {
                let mut table = key_table(key);
                table["url"] = value(risk.url.as_str());
                table["definition_hash"] = value(risk.definition_hash.as_str());
                table["findings_hash"] = value(risk.findings_hash.as_str());
                table["reason"] = value(risk.reason.as_str());
                table["accepted_at"] = value(i64::try_from(risk.accepted_at).unwrap_or(i64::MAX));
                array.push(table);
            }
            document["accepted_risks"] = toml_edit::Item::ArrayOfTables(array);
        }
        document.to_string()
    }
}

/// A rule break: the field path and the byte offset.
struct Corrupt {
    field: String,
    offset: Option<usize>,
}

type Parse<T> = std::result::Result<T, Corrupt>;

fn corrupt<T>(field: impl Into<String>, offset: Option<usize>) -> Parse<T> {
    Err(Corrupt {
        field: field.into(),
        offset,
    })
}

fn find<'e>(entries: &'e [Entry], key: &str) -> Option<&'e Entry> {
    entries.iter().find(|entry| entry.key == key)
}

/// One table of an array of tables, with its field path.
struct Item<'e> {
    base: String,
    entries: &'e [Entry],
    offset: Option<usize>,
}

impl<'e> Item<'e> {
    fn field(&self, key: &str) -> String {
        format!("{}.{key}", self.base)
    }

    fn check_keys(&self, allowed: &[&str]) -> Parse<()> {
        match self
            .entries
            .iter()
            .find(|entry| !allowed.contains(&entry.key.as_str()))
        {
            Some(entry) => corrupt(self.base.clone(), entry.key_offset()),
            None => Ok(()),
        }
    }

    fn entry(&self, key: &str) -> Parse<&'e Entry> {
        find(self.entries, key).map_or_else(|| corrupt(self.field(key), self.offset), Ok)
    }

    fn string(&self, key: &str, valid: impl Fn(&str) -> bool) -> Parse<&'e str> {
        let entry = self.entry(key)?;
        match &entry.value.kind {
            NodeKind::String(text) if valid(text) => Ok(text),
            _ => corrupt(self.field(key), entry.value_offset()),
        }
    }

    fn key(&self) -> Parse<ApprovalKey> {
        Ok(ApprovalKey::new(
            self.string("source", is_valid_name)?,
            self.string("server", is_valid_name)?,
        ))
    }

    fn url(&self) -> Parse<&'e str> {
        self.string("url", |url| validate_url_syntax(url).is_ok())
    }
}

/// The tables of an optional array of tables.
fn items<'e>(root: &'e [Entry], name: &str) -> Parse<Vec<Item<'e>>> {
    let Some(entry) = find(root, name) else {
        return Ok(Vec::new());
    };
    let NodeKind::Array(nodes) = &entry.value.kind else {
        return corrupt(name, entry.value_offset());
    };
    nodes
        .iter()
        .enumerate()
        .map(|(position, node)| match &node.kind {
            NodeKind::Table(entries) => Ok(Item {
                base: format!("{name}[{position}]"),
                entries,
                offset: node.offset(),
            }),
            _ => corrupt(format!("{name}[{position}]"), node.offset()),
        })
        .collect()
}

/// `Err(Ok(version))` for an unsupported schema version.
fn parse(text: &str) -> std::result::Result<Approvals, std::result::Result<i64, Corrupt>> {
    let root = spanned::parse_document(text).map_err(|offset| {
        Err(Corrupt {
            field: String::new(),
            offset,
        })
    })?;
    let Some(version) = find(&root, "schema_version") else {
        return Err(corrupt("schema_version", None));
    };
    let NodeKind::Integer(found) = version.value.kind else {
        return Err(corrupt("schema_version", version.value_offset()));
    };
    if found != SCHEMA_VERSION {
        return Err(Ok(found));
    }
    parse_tables(&root).map_err(Err)
}

fn parse_tables(root: &[Entry]) -> Parse<Approvals> {
    const TOP: [&str; 4] = ["schema_version", "approvals", "revoked", "accepted_risks"];
    if let Some(entry) = root.iter().find(|entry| !TOP.contains(&entry.key.as_str())) {
        return corrupt("", entry.key_offset());
    }
    let mut approvals = Approvals::default();
    for item in items(root, "approvals")? {
        item.check_keys(&["source", "server", "url", "hashes"])?;
        let key = item.key()?;
        let url = item.url()?;
        let hashes_entry = item.entry("hashes")?;
        let NodeKind::Array(nodes) = &hashes_entry.value.kind else {
            return corrupt(item.field("hashes"), hashes_entry.value_offset());
        };
        let mut hashes = BTreeSet::new();
        for node in nodes {
            match &node.kind {
                NodeKind::String(hash) if is_hash(hash) && hashes.insert(hash.clone()) => {}
                _ => return corrupt(item.field("hashes"), node.offset()),
            }
        }
        if hashes.is_empty() {
            return corrupt(item.field("hashes"), hashes_entry.value_offset());
        }
        let approval = Approval {
            url: url.to_owned(),
            hashes,
        };
        if approvals.approvals.insert(key, approval).is_some() {
            return corrupt(item.base, item.offset);
        }
    }
    for item in items(root, "revoked")? {
        item.check_keys(&["source", "server", "url"])?;
        let key = item.key()?;
        let url = item.url()?.to_owned();
        // A revoked key has no approvals: `revoke` drops them and `approve`
        // clears the marker.
        if approvals.approvals.contains_key(&key) || approvals.revoked.insert(key, url).is_some() {
            return corrupt(item.base, item.offset);
        }
    }
    for item in items(root, "accepted_risks")? {
        item.check_keys(&[
            "source",
            "server",
            "url",
            "definition_hash",
            "findings_hash",
            "reason",
            "accepted_at",
        ])?;
        let key = item.key()?;
        let risk = AcceptedRisk {
            url: item.url()?.to_owned(),
            definition_hash: item.string("definition_hash", is_hash)?.to_owned(),
            findings_hash: item.string("findings_hash", is_hash)?.to_owned(),
            reason: item
                .string("reason", |reason| {
                    !reason.is_empty() && reason.chars().count() <= MAX_REASON_CHARS
                })?
                .to_owned(),
            accepted_at: accepted_at(&item)?,
        };
        let slot = (key, risk.definition_hash.clone());
        if approvals.risks.insert(slot, risk).is_some() {
            return corrupt(item.base, item.offset);
        }
    }
    Ok(approvals)
}

fn accepted_at(item: &Item<'_>) -> Parse<u64> {
    let entry = item.entry("accepted_at")?;
    match &entry.value {
        Node {
            kind: NodeKind::Integer(time),
            ..
        } => u64::try_from(*time).map_or_else(
            |_| corrupt(item.field("accepted_at"), entry.value_offset()),
            Ok,
        ),
        _ => corrupt(item.field("accepted_at"), entry.value_offset()),
    }
}

/// Loads `approvals.toml`; a missing file has no approvals.
///
/// # Errors
///
/// [`Error::ApprovalsCorrupt`] (also for a file that is not UTF-8),
/// [`Error::SchemaUnsupported`] and [`Error::Io`].
pub fn load(paths: &StorePaths) -> Result<Approvals> {
    let bytes = match std::fs::read(&paths.approvals) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Approvals::default());
        }
        Err(error) => return Err(Error::io("read", &paths.approvals, &error)),
    };
    let text = String::from_utf8(bytes).map_err(|_| Error::ApprovalsCorrupt {
        path: paths.approvals.clone(),
        line: 1,
        column: 1,
        field: String::new(),
    })?;
    Approvals::parse(&text, &paths.approvals)
}

/// Writes `approvals.toml` atomically. Call only while holding the lock.
/// The rendered text must parse back to `approvals`: content the parser
/// would reject (such as an invalid name) is never written, so a write can
/// never turn the file corrupt.
///
/// # Errors
///
/// [`Error::ApprovalsCorrupt`] (naming the would-be position) when the
/// rendered text does not round-trip, with nothing written; [`Error::Io`]
/// when the write fails; the old file then stays intact.
pub fn save(
    paths: &StorePaths,
    _lock: &StoreLock,
    approvals: &Approvals,
) -> Result<Option<StoreWarning>> {
    let text = approvals.render();
    match Approvals::parse(&text, &paths.approvals) {
        Ok(parsed) if parsed == *approvals => {}
        Ok(_) => {
            return Err(Error::ApprovalsCorrupt {
                path: paths.approvals.clone(),
                line: 1,
                column: 1,
                field: String::new(),
            });
        }
        Err(error) => return Err(error),
    }
    if paths.is_initialized() {
        crate::mcp::source::inherited::remember(paths, &paths.load_config()?)?;
    }
    write_atomic(&paths.approvals, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "git@github.com:me/mcp.git";

    fn hash(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn risk(definition: char) -> AcceptedRisk {
        AcceptedRisk {
            url: URL.to_owned(),
            definition_hash: hash(definition),
            findings_hash: hash('f'),
            reason: "pinned upstream by digest".to_owned(),
            accepted_at: 1_793_462_400,
        }
    }

    fn field_of(text: &str) -> String {
        match Approvals::parse(text, Path::new("/s/approvals.toml")) {
            Err(Error::ApprovalsCorrupt { field, .. }) => field,
            other => panic!("expected approvals-corrupt, got {other:?}"),
        }
    }

    #[test]
    fn approve_revoke_and_accept() {
        let key = ApprovalKey::new("personal", "github");
        let mut approvals = Approvals::default();
        assert!(!approvals.is_approved(&key, URL, &hash('a')));
        assert!(approvals.approve(&key, URL, &hash('a')));
        assert!(approvals.approve(&key, URL, &hash('b')));
        assert!(!approvals.approve(&key, URL, &hash('b')));
        // A rollback to an earlier approved hash stays approved.
        assert!(approvals.is_approved(&key, URL, &hash('a')));
        // The approval is bound to the URL.
        assert!(!approvals.is_approved(&key, "https://other/x.git", &hash('a')));
        approvals.accept_risk(&key, risk('a'));
        assert!(approvals.accepted_risk(&key, URL, &hash('a')).is_some());
        assert!(
            approvals
                .accepted_risk(&key, "https://other/x.git", &hash('a'))
                .is_none()
        );
        assert!(approvals.accepted_risk(&key, URL, &hash('b')).is_none());
        assert!(approvals.revoke(&key, URL));
        assert!(approvals.is_revoked(&key));
        assert!(approvals.approval(&key).is_none());
        assert!(approvals.accepted_risk(&key, URL, &hash('a')).is_none());
        assert!(!approvals.revoke(&key, URL));
        assert_eq!(
            approvals.revoked_servers("personal").collect::<Vec<_>>(),
            ["github"]
        );
        assert_eq!(approvals.revoked_servers("other").count(), 0);
        // A later approval clears the marker; a new URL starts from scratch.
        approvals.approve(&key, "https://new/x.git", &hash('c'));
        assert!(!approvals.is_revoked(&key));
        assert_eq!(approvals.approval(&key).unwrap().hashes.len(), 1);
        approvals.approve(&key, URL, &hash('d'));
        assert!(!approvals.is_approved(&key, URL, &hash('c')));
    }

    #[test]
    fn the_rollback_guard_drops_earlier_hashes_with_a_broader_approve() {
        use crate::mcp::adapter::codex::policy::ApprovalMode::{Approve, Auto, Prompt};
        let policy =
            |default, tools: &[(&str, crate::mcp::adapter::codex::policy::ApprovalMode)]| {
                GuardPolicy::from_modes(crate::mcp::adapter::codex::policy::ApprovalPolicy {
                    default_mode: default,
                    tools: tools.iter().map(|(t, m)| ((*t).to_owned(), *m)).collect(),
                })
            };
        let key = ApprovalKey::new("personal", "github");
        let mut approvals = Approvals::default();
        let broad = policy(None, &[("web", Approve), ("search", Approve)]);
        let narrow = policy(None, &[("web", Approve)]);
        let none = GuardPolicy::default();
        // The first approval has nothing to guard.
        let earlier = BTreeMap::new();
        assert_eq!(
            approvals.approve_guarded(&key, URL, &hash('a'), &broad, &earlier),
            (true, Vec::new())
        );
        // A definition without a policy is free to come and go.
        approvals.approve(&key, URL, &hash('n'));
        // Approving the narrower `b`: `a` granted `approve` to `search`.
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('a'), broad.clone()), (hash('n'), none.clone())].into();
        assert_eq!(
            approvals.guarded_hashes(&key, URL, &hash('b')),
            [hash('a'), hash('n')].into()
        );
        let (newly, dropped) = approvals.approve_guarded(&key, URL, &hash('b'), &narrow, &earlier);
        assert!(newly);
        assert_eq!(
            dropped,
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::BroaderApprove
            }]
        );
        assert!(!approvals.is_approved(&key, URL, &hash('a')));
        assert!(approvals.is_approved(&key, URL, &hash('n')));
        assert!(approvals.is_approved(&key, URL, &hash('b')));
        // Re-approving `a` later is a fresh review; the narrower `b` stays,
        // because it grants nothing beyond `a`.
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('b'), narrow.clone()), (hash('n'), none.clone())].into();
        let (_, dropped) = approvals.approve_guarded(&key, URL, &hash('a'), &broad, &earlier);
        assert!(dropped.is_empty());
        // An unresolved earlier hash is dropped (fail safe); an already
        // approved hash records nothing new and drops nothing.
        let (newly, dropped) =
            approvals.approve_guarded(&key, URL, &hash('c'), &none, &BTreeMap::new());
        assert!(newly);
        assert_eq!(dropped.len(), 3);
        assert!(
            dropped
                .iter()
                .all(|item| item.reason == DropReason::Unresolved)
        );
        assert_eq!(approvals.approval(&key).unwrap().hashes, [hash('c')].into());
        assert!(approvals.guarded_hashes(&key, URL, &hash('c')).is_empty());
        // A policy that approves every Codex tool still drops an unresolved
        // earlier hash: it could carry a Claude Code `allow` (fail closed).
        let all = policy(Some(Approve), &[("web", Approve)]);
        assert_eq!(
            approvals.rollback_drops(&key, URL, &hash('d'), &all, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('c'),
                reason: DropReason::Unresolved
            }]
        );
        // Another URL starts from scratch.
        assert!(
            approvals
                .guarded_hashes(&key, "https://h/x.git", &hash('d'))
                .is_empty()
        );
        // Changes between the other modes stay free.
        let mut approvals = Approvals::default();
        approvals.approve(&key, URL, &hash('p'));
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('p'), policy(Some(Prompt), &[("web", Auto)]))].into();
        let (_, dropped) =
            approvals.approve_guarded(&key, URL, &hash('q'), &policy(Some(Auto), &[]), &earlier);
        assert!(dropped.is_empty());
        assert_eq!(approvals.approval(&key).unwrap().hashes.len(), 2);
        assert_eq!(
            serde_json::to_value(DropReason::Unresolved).unwrap(),
            "unresolved"
        );
        assert_eq!(
            serde_json::to_value(DropReason::BroaderApprove).unwrap(),
            "broader-approve"
        );
        assert_eq!(
            serde_json::to_value(DropReason::LostDeny).unwrap(),
            "lost-deny"
        );
        assert_eq!(
            serde_json::to_value(DropReason::LostDeny).unwrap(),
            "lost-deny"
        );
    }

    #[test]
    fn denies_bypass_the_approve_everything_shortcut() {
        let definition = |codex: &str| {
            crate::mcp::definition::parse_definition(
                &format!(
                    "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"/usr/bin/web\"\n[harness.codex]\n{codex}"
                ),
                "web",
            )
            .unwrap()
        };
        let key = ApprovalKey::new("personal", "web");
        let mut approvals = Approvals::default();
        approvals.approve(&key, URL, &hash('a'));
        assert_eq!(approvals.approved_hashes(&key, URL), [hash('a')].into());
        assert!(
            approvals
                .approved_hashes(&key, "https://h/x.git")
                .is_empty()
        );
        // `approve` for every tool and no deny: a resolved earlier hash
        // without a Claude Code `allow` is kept, an unresolved one is
        // dropped (fail closed).
        let all = GuardPolicy::of(&definition("default_tools_approval_mode = \"approve\"\n"));
        assert_eq!(
            approvals.guarded_hashes(&key, URL, &hash('b')),
            [hash('a')].into()
        );
        assert_eq!(
            approvals.rollback_drops(&key, URL, &hash('b'), &all, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::Unresolved
            }]
        );
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), GuardPolicy::default())].into();
        assert!(
            approvals
                .rollback_drops(&key, URL, &hash('b'), &all, &earlier)
                .is_empty()
        );
        // A deny bypasses the shortcut: the unresolved earlier hash is
        // dropped (fail safe), a resolved one without the deny as
        // `lost-deny`.
        let denies = GuardPolicy::of(&definition(
            "default_tools_approval_mode = \"approve\"\ndisabled_tools = [\"x\"]\n",
        ));
        assert_eq!(
            approvals.rollback_drops(&key, URL, &hash('b'), &denies, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::Unresolved
            }]
        );
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), all)].into();
        assert_eq!(
            approvals.rollback_drops(&key, URL, &hash('b'), &denies, &earlier),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::BroaderApprove
            }]
        );
        let enabled = GuardPolicy::of(&definition("enabled_tools = [\"a\"]\n"));
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), GuardPolicy::default())].into();
        assert_eq!(
            approvals.rollback_drops(&key, URL, &hash('b'), &enabled, &earlier),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::LostDeny
            }]
        );
    }

    #[test]
    fn approving_every_codex_tool_still_drops_a_claude_code_allow() {
        // `a` allows `x` on both clients; `b` has no `tool_policy` and
        // approves every Codex tool. A rollback to `a` would bring back a
        // Claude Code `allow` that `b` does not grant.
        let definition = |tail: &str| {
            crate::mcp::definition::parse_definition(
                &format!(
                    "name = \"web\"\n[transport]\ntype = \"stdio\"\ncommand = \"/usr/bin/web\"\n{tail}"
                ),
                "web",
            )
            .unwrap()
        };
        let allows = GuardPolicy::of(&definition("[tool_policy.tools]\nx = \"allow\"\n"));
        let all = GuardPolicy::of(&definition(
            "[harness.codex]\ndefault_tools_approval_mode = \"approve\"\n",
        ));
        assert!(all.skips_guard());
        let codex_only = GuardPolicy::of(&definition(
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nx = \"allow\"\n",
        ));
        let key = ApprovalKey::new("personal", "web");
        let mut approvals = Approvals::default();
        approvals.approve(&key, URL, &hash('a'));
        approvals.approve(&key, URL, &hash('c'));
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('a'), allows), (hash('c'), codex_only)].into();
        let (newly, dropped) = approvals.approve_guarded(&key, URL, &hash('b'), &all, &earlier);
        assert!(newly);
        // The Codex-only allow is no broader than `approve` for every tool.
        assert_eq!(
            dropped,
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::BroaderApprove
            }]
        );
        assert!(!approvals.is_approved(&key, URL, &hash('a')));
        assert!(approvals.is_approved(&key, URL, &hash('c')));
    }

    #[test]
    fn verdicts() {
        use crate::mcp::audit::audit_command;
        let key = ApprovalKey::new("personal", "fetch");
        let findings = audit_command("uvx", &["fetch".to_owned()]);
        let other = audit_command("uvx", &["other".to_owned()]);
        let mut approvals = Approvals::default();
        let verdict = |approvals: &Approvals, findings: &[Finding]| {
            approvals.verdict(&key, URL, &hash('a'), findings)
        };
        assert_eq!(verdict(&approvals, &[]), GateVerdict::PendingApproval);
        approvals.approve(&key, URL, &hash('a'));
        assert_eq!(verdict(&approvals, &[]), GateVerdict::Approved);
        assert_eq!(verdict(&approvals, &findings), GateVerdict::RiskNotAccepted);
        approvals.accept_risk(
            &key,
            AcceptedRisk {
                findings_hash: findings_hash(&findings),
                ..risk('a')
            },
        );
        assert_eq!(verdict(&approvals, &findings), GateVerdict::Approved);
        // Changed findings invalidate the acceptance.
        assert_eq!(verdict(&approvals, &other), GateVerdict::RiskNotAccepted);
        assert!(!approvals.risk_accepted(&key, "https://h/x.git", &hash('a'), &findings));
        approvals.revoke(&key, URL);
        assert_eq!(verdict(&approvals, &[]), GateVerdict::Revoked);
        // The marker blocks whatever the current URL (fail closed).
        assert_eq!(
            approvals.verdict(&key, "https://new/x.git", &hash('a'), &[]),
            GateVerdict::Revoked
        );
        // A risk accepted after the revoke keeps the marker until approval.
        approvals.accept_risk(
            &key,
            AcceptedRisk {
                findings_hash: findings_hash(&findings),
                ..risk('a')
            },
        );
        assert!(approvals.is_revoked(&key));
        let parsed = Approvals::parse(&approvals.render(), Path::new("x")).unwrap();
        assert_eq!(parsed, approvals);
        approvals.approve(&key, URL, &hash('a'));
        assert_eq!(verdict(&approvals, &findings), GateVerdict::Approved);
    }

    #[test]
    fn round_trips_and_reports_orphans() {
        let mut approvals = Approvals::default();
        let github = ApprovalKey::new("personal", "github");
        let linear = ApprovalKey::new("team", "linear");
        let gone = ApprovalKey::new("gone", "x");
        approvals.approve(&github, URL, &hash('a'));
        approvals.approve(&github, URL, &hash('b'));
        approvals.approve(&linear, "https://h/team/defs.git", &hash('c'));
        approvals.accept_risk(&gone, risk('e'));
        let slack = ApprovalKey::new("personal", "slack");
        approvals.revoke(&slack, URL);
        let old = ApprovalKey::new("team", "old");
        approvals.revoke(&old, "https://h/team/defs.git");
        let text = approvals.render();
        assert!(text.contains("[[revoked]]\nsource = \"personal\"\nserver = \"slack\"\nurl = "));
        let parsed = Approvals::parse(&text, Path::new("x")).unwrap();
        assert_eq!(parsed, approvals);
        assert_eq!(parsed.render(), text);
        let orphaned = parsed.orphaned(|source| match source {
            "personal" => Some(URL),
            "team" => Some("https://h/team/other.git"),
            _ => None,
        });
        let orphan = |key: &ApprovalKey, kind| Orphan {
            key: key.clone(),
            kind,
        };
        // The marker of `personal` matches its URL; the one of `team` does
        // not and is reported, as a revoked marker.
        assert_eq!(
            orphaned,
            [
                orphan(&gone, OrphanKind::Approval),
                orphan(&linear, OrphanKind::Approval),
                orphan(&old, OrphanKind::Revoked),
            ]
        );
        // A removed source orphans its marker too.
        let orphaned =
            parsed.orphaned(|source| (source == "team").then_some("https://h/team/defs.git"));
        assert!(orphaned.contains(&orphan(&slack, OrphanKind::Revoked)));
        assert!(!orphaned.contains(&orphan(&old, OrphanKind::Revoked)));
        assert_eq!(Approvals::default().render(), "schema_version = 1\n");
    }

    #[test]
    fn strict_parse() {
        let v = "schema_version = 1\n";
        let a = hash('a');
        let approval = format!(
            "[[approvals]]\nsource = \"p\"\nserver = \"g\"\nurl = \"{URL}\"\nhashes = [\"{a}\"]\n"
        );
        assert!(Approvals::parse(&format!("{v}{approval}"), Path::new("x")).is_ok());
        let risk = format!(
            "[[accepted_risks]]\nsource = \"p\"\nserver = \"g\"\nurl = \"{URL}\"\n\
             definition_hash = \"{a}\"\nfindings_hash = \"{a}\"\nreason = \"r\"\naccepted_at = 1\n"
        );
        assert!(Approvals::parse(&format!("{v}{risk}"), Path::new("x")).is_ok());
        let revoked = format!("[[revoked]]\nsource = \"p\"\nserver = \"g\"\nurl = \"{URL}\"\n");
        assert!(Approvals::parse(&format!("{v}{revoked}"), Path::new("x")).is_ok());
        let cases = [
            (format!("{v}x = 1\n"), ""),
            ("approvals = []\n".to_owned(), "schema_version"),
            ("schema_version = true\n".to_owned(), "schema_version"),
            ("[x\n".to_owned(), ""),
            (format!("{v}approvals = 1\n"), "approvals"),
            (format!("{v}revoked = [1]\n"), "revoked[0]"),
            (
                format!("{v}{}", approval.replace("url", "uri")),
                "approvals[0]",
            ),
            (
                format!("{v}{}", approval.replace("\"p\"", "\"P\"")),
                "approvals[0].source",
            ),
            (
                format!("{v}{}", approval.replace(URL, "https://u:p@h/x")),
                "approvals[0].url",
            ),
            (
                format!("{v}{}", approval.replace(&a, "abc")),
                "approvals[0].hashes",
            ),
            (
                format!("{v}{}", approval.replace(&format!("[\"{a}\"]"), "[]")),
                "approvals[0].hashes",
            ),
            (
                format!("{v}{}", approval.replace(&format!("[\"{a}\"]"), "\"x\"")),
                "approvals[0].hashes",
            ),
            (
                format!(
                    "{v}{}",
                    approval.replace(&format!("[\"{a}\"]"), &format!("[\"{a}\", \"{a}\"]"))
                ),
                "approvals[0].hashes",
            ),
            (format!("{v}{approval}{approval}"), "approvals[1]"),
            (
                format!("{v}{}", approval.replace("server = \"g\"\n", "")),
                "approvals[0].server",
            ),
            (format!("{v}{approval}{revoked}"), "revoked[0]"),
            (format!("{v}{revoked}{revoked}"), "revoked[1]"),
            (format!("{v}{revoked}x = 1\n"), "revoked[0]"),
            (
                format!("{v}[[revoked]]\nsource = \"p\"\nserver = \"g\"\n"),
                "revoked[0].url",
            ),
            (
                format!("{v}{}", revoked.replace(URL, "ext::sh")),
                "revoked[0].url",
            ),
            (
                format!("{v}{}", revoked.replace("\"g\"", "\"Bad Name\"")),
                "revoked[0].server",
            ),
            (
                format!("{v}{}", risk.replace("reason = \"r\"", "reason = \"\"")),
                "accepted_risks[0].reason",
            ),
            (
                format!(
                    "{v}{}",
                    risk.replace(
                        "reason = \"r\"",
                        &format!("reason = \"{}\"", "r".repeat(501))
                    )
                ),
                "accepted_risks[0].reason",
            ),
            (
                format!("{v}{}", risk.replace("accepted_at = 1", "accepted_at = -1")),
                "accepted_risks[0].accepted_at",
            ),
            (
                format!(
                    "{v}{}",
                    risk.replace("accepted_at = 1", "accepted_at = \"1\"")
                ),
                "accepted_risks[0].accepted_at",
            ),
            (format!("{v}{risk}{risk}"), "accepted_risks[1]"),
        ];
        // A risk accepted after a revoke keeps the marker.
        assert!(Approvals::parse(&format!("{v}{revoked}{risk}"), Path::new("x")).is_ok());
        // Stored URLs get the syntax check only: a URL the secret rules
        // would now reject on input still parses.
        let secretish = "https://h/ghp_abcdefghijklmnopqrstuvwxyz0123456789/defs.git";
        assert!(crate::mcp::git::validate_url(secretish).is_err());
        assert!(
            Approvals::parse(
                &format!("{v}{}", approval.replace(URL, secretish)),
                Path::new("x")
            )
            .is_ok()
        );
        for (text, field) in cases {
            assert_eq!(field_of(&text), field, "{text}");
        }
        assert!(matches!(
            Approvals::parse("schema_version = 3\n", Path::new("x")),
            Err(Error::SchemaUnsupported { found: 3, .. })
        ));
    }

    #[test]
    fn approving_under_a_new_url_drops_risks_of_the_old_one() {
        let key = ApprovalKey::new("personal", "fetch");
        let mut approvals = Approvals::default();
        approvals.approve(&key, URL, &hash('a'));
        approvals.accept_risk(&key, risk('a'));
        approvals.accept_risk(&key, risk('b'));
        let other = ApprovalKey::new("personal", "other");
        approvals.accept_risk(&other, risk('a'));
        // The same URL keeps them.
        approvals.approve(&key, URL, &hash('b'));
        assert!(approvals.accepted_risk(&key, URL, &hash('a')).is_some());
        // A new URL drops them, so nothing is left to orphan.
        let new = "https://h/new/defs.git";
        approvals.approve(&key, new, &hash('a'));
        assert!(approvals.accepted_risk(&key, URL, &hash('a')).is_none());
        assert!(approvals.accepted_risk(&key, URL, &hash('b')).is_none());
        assert!(approvals.accepted_risk(&other, URL, &hash('a')).is_some());
        let orphaned = approvals.orphaned(|_| Some(new));
        assert_eq!(
            orphaned,
            [Orphan {
                key: other,
                kind: OrphanKind::Approval
            }]
        );
    }

    #[test]
    fn save_refuses_what_parse_would_reject() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        let lock = StoreLock::acquire(&paths).unwrap();
        let mut approvals = Approvals::default();
        approvals.approve(&ApprovalKey::new("p", "g"), URL, &hash('1'));
        save(&paths, &lock, &approvals).unwrap();
        let before = std::fs::read(&paths.approvals).unwrap();
        for bad in [
            ApprovalKey::new("p", "Bad Name"),
            ApprovalKey::new("Bad Source", "g"),
        ] {
            let mut broken = approvals.clone();
            broken.revoke(&bad, URL);
            assert!(matches!(
                save(&paths, &lock, &broken),
                Err(Error::ApprovalsCorrupt { .. })
            ));
            assert_eq!(std::fs::read(&paths.approvals).unwrap(), before);
        }
        let mut broken = approvals.clone();
        broken.approve(&ApprovalKey::new("p", "h"), "ext::sh", &hash('2'));
        assert!(save(&paths, &lock, &broken).is_err());
        let mut broken = approvals.clone();
        broken.accept_risk(
            &ApprovalKey::new("p", "g"),
            AcceptedRisk {
                reason: String::new(),
                ..risk('1')
            },
        );
        assert!(save(&paths, &lock, &broken).is_err());
        assert_eq!(load(&paths).unwrap(), approvals);
    }

    #[test]
    fn load_and_save() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        assert_eq!(load(&paths).unwrap(), Approvals::default());
        let lock = StoreLock::acquire(&paths).unwrap();
        let mut approvals = Approvals::default();
        approvals.approve(&ApprovalKey::new("p", "g"), URL, &hash('1'));
        save(&paths, &lock, &approvals).unwrap();
        assert_eq!(load(&paths).unwrap(), approvals);
        std::fs::write(&paths.approvals, b"\xff").unwrap();
        assert!(matches!(load(&paths), Err(Error::ApprovalsCorrupt { .. })));
        std::fs::remove_file(&paths.approvals).unwrap();
        std::fs::create_dir(&paths.approvals).unwrap();
        assert!(matches!(load(&paths), Err(Error::Io { .. })));
    }
}
