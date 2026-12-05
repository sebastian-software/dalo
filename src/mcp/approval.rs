//! `approvals.toml`: source-qualified approvals, revoked markers and accepted
//! risks. This is the file layer: the data model, a strict parser, the
//! canonical rendering and the atomic write. The approval and audit gate
//! that consumes it runs at resolve time.
//!
//! ```toml
//! schema_version = 2
//!
//! [[approvals]]
//! source = "dalo-0123456789abcdef0123456789a"
//! server = "github"
//! hashes = ["<definition_hash>"]
//!
//! [[revoked]]
//! source = "dalo-0123456789abcdef0123456789a"
//! server = "github"
//!
//! [[accepted_risks]]
//! source = "dalo-0123456789abcdef0123456789a"
//! server = "github"
//! definition_hash = "<definition_hash>"
//! findings_hash = "<findings hash>"
//! reason = "pinned by digest upstream"
//! accepted_at = 1793462400
//! ```
//!
//! - Every entry is keyed by (source id, server name) alone. The id of an
//!   inherited source is its location binding: it hashes the parent store,
//!   the registration, the URL and the subpath
//!   ([`crate::mcp::source::inherited`]), so a source re-added with another
//!   URL gets a new id that has no approvals. The file stores no URL.
//! - Only the last explicitly approved definition hash is active per source
//!   and server. An approval replaces every earlier hash in that record.
//!   The schema 2 array is retained for compatibility. Older arrays with
//!   multiple hashes have no order and require a new explicit approval.
//! - Approval previews and reports list the replaced hashes. They use the
//!   source history to identify broader grants or missing denies and report
//!   when an earlier definition cannot be resolved.
//! - A revoked marker is recorded by `revoke`, which also drops the
//!   approvals and accepted risks of that (source, server); a later approval
//!   clears it. It blocks the (source, server) as long as it exists (fail
//!   closed); a marker whose source id is no longer a configured source that
//!   needs approval is reported as orphaned.
//! - An accepted risk is bound to the `definition_hash` and the findings
//!   hash; it does not approve, and it does not clear a revoked marker (so a
//!   revoked server with findings can be accepted, then approved).
//!
//! The file follows the `config.toml` rules: created on the first write,
//! written atomically under the store lock, parsed strictly. The schema
//! version is checked before anything else: version 1, which still bound
//! entries to a stored URL, is `schema-unsupported` and has no reader. Any
//! other deviation, a `url` key included, makes it corrupt
//! (`approvals-corrupt`, exit 3) and it is never rewritten. [`save`]
//! refuses to write what [`Approvals::parse`] would reject.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Table, value};

use crate::mcp::audit::{Finding, findings_hash};
const SCHEMA_VERSION: i64 = 2;
use crate::mcp::definition::is_valid_name;
use crate::mcp::error::{Error, Result};
use crate::mcp::resolver::GateVerdict;
use crate::mcp::spanned::{self, Corrupt, Entry, Node, NodeKind, Parse, corrupt, find};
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
    pub fn new(source: &str, server: &str) -> Self {
        Self {
            source: source.to_owned(),
            server: server.to_owned(),
        }
    }
}

/// The approval record of a (source, server).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// One active hash, or an unordered set from an earlier beta.
    pub hashes: BTreeSet<String>,
}

/// An accepted audit risk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedRisk {
    /// The `definition_hash` the acceptance is bound to.
    pub definition_hash: String,
    /// The hash of the audit findings (rule ids and matched arguments).
    pub findings_hash: String,
    /// The user's reason, at most [`MAX_REASON_CHARS`] characters.
    pub reason: String,
    /// When it was accepted, in Unix epoch seconds.
    pub accepted_at: u64,
}

/// Why an earlier definition hash lost its approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DropReason {
    /// Its definition grants `approve` where the newly approved one does
    /// not.
    BroaderApprove,
    /// Its definition could not be resolved (fail safe).
    Unresolved,
    /// Its definition lacks a `deny` the newly approved one has (a native
    /// `enabled_tools` counts as a `deny` of every tool it does not list).
    LostDeny,
    /// A different definition was approved for the same source and server.
    Superseded,
}

impl DropReason {
    /// The explanation in text output.
    pub fn describe(self) -> &'static str {
        match self {
            DropReason::BroaderApprove => "its definition grants `approve` where this one does not",
            DropReason::Unresolved => "its definition could not be read from the source's history",
            DropReason::LostDeny => "its definition lacks a `deny` this one has",
            DropReason::Superseded => "this approval replaces it",
        }
    }
}

/// An earlier hash replaced by a new approval.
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
    /// Revoked markers.
    revoked: BTreeSet<ApprovalKey>,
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

/// An entry of `approvals.toml` whose source id is not a configured source
/// that needs approval.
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
    /// Whether `definition_hash` is approved for `key`.
    pub fn is_approved(&self, key: &ApprovalKey, definition_hash: &str) -> bool {
        self.approvals.get(key).is_some_and(|approval| {
            approval.hashes.len() == 1 && approval.hashes.contains(definition_hash)
        })
    }

    /// The approval record of `key`.
    pub fn approval(&self, key: &ApprovalKey) -> Option<&Approval> {
        self.approvals.get(key)
    }

    /// Whether the file holds an approval, an accepted risk or a revoked
    /// marker for `key`.
    pub fn has_entry(&self, key: &ApprovalKey) -> bool {
        self.approvals.contains_key(key)
            || self.revoked.contains(key)
            || self.risks.keys().any(|(risk_key, _)| risk_key == key)
    }

    /// Replaces the approval for `key` and clears any revoked marker.
    /// Returns whether this definition was newly approved.
    pub fn approve(&mut self, key: &ApprovalKey, definition_hash: &str) -> bool {
        let newly = !self.is_approved(key, definition_hash);
        self.revoked.remove(key);
        if newly {
            self.approvals.insert(
                key.clone(),
                Approval {
                    hashes: [definition_hash.to_owned()].into(),
                },
            );
        }
        newly
    }

    /// The other hashes that this approval will replace, including any
    /// legacy hashes that are no longer active.
    pub fn guarded_hashes(&self, key: &ApprovalKey, definition_hash: &str) -> BTreeSet<String> {
        let mut hashes = self
            .approvals
            .get(key)
            .map(|approval| approval.hashes.clone())
            .unwrap_or_default();
        hashes.remove(definition_hash);
        hashes
    }

    /// Reports each replaced hash and the result of comparing its policy
    /// to the current definition, when its history is available.
    pub fn rollback_drops(
        &self,
        key: &ApprovalKey,
        definition_hash: &str,
        approved: &GuardPolicy,
        earlier: &BTreeMap<String, GuardPolicy>,
    ) -> Vec<DroppedHash> {
        self.guarded_hashes(key, definition_hash)
            .into_iter()
            .map(|hash| {
                let reason = match earlier.get(&hash) {
                    None => DropReason::Unresolved,
                    Some(policy) => policy
                        .drop_reason(approved)
                        .unwrap_or(DropReason::Superseded),
                };
                DroppedHash {
                    definition_hash: hash,
                    reason,
                }
            })
            .collect()
    }

    /// Applies [`Self::approve`] and reports the replaced hashes.
    pub fn approve_guarded(
        &mut self,
        key: &ApprovalKey,
        definition_hash: &str,
        approved: &GuardPolicy,
        earlier: &BTreeMap<String, GuardPolicy>,
    ) -> (bool, Vec<DroppedHash>) {
        let dropped = self.rollback_drops(key, definition_hash, approved, earlier);
        let newly = self.approve(key, definition_hash);
        (newly, dropped)
    }

    /// Whether `key` carries a revoked marker.
    pub fn is_revoked(&self, key: &ApprovalKey) -> bool {
        self.revoked.contains(key)
    }

    /// The servers of `source` that carry a revoked marker.
    pub fn revoked_servers<'a>(&'a self, source: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.revoked
            .iter()
            .filter(move |key| key.source == source)
            .map(|key| key.server.as_str())
    }

    /// Every (source, server) that carries a revoked marker, in (source,
    /// server) order.
    pub fn revoked_keys(&self) -> impl Iterator<Item = &ApprovalKey> {
        self.revoked.iter()
    }

    /// Revokes `key`: drops its approvals and accepted risks and records a
    /// revoked marker. Returns whether anything was approved before.
    pub fn revoke(&mut self, key: &ApprovalKey) -> bool {
        self.risks.retain(|(risk_key, _), _| risk_key != key);
        self.revoked.insert(key.clone());
        self.approvals.remove(key).is_some()
    }

    /// The accepted risk of `key` for `definition_hash`.
    pub fn accepted_risk(&self, key: &ApprovalKey, definition_hash: &str) -> Option<&AcceptedRisk> {
        self.risks.get(&(key.clone(), definition_hash.to_owned()))
    }

    /// Whether an accepted risk of `key` matches `definition_hash` and the
    /// hash of `findings`. No findings need no acceptance.
    pub fn risk_accepted(
        &self,
        key: &ApprovalKey,
        definition_hash: &str,
        findings: &[Finding],
    ) -> bool {
        findings.is_empty()
            || self
                .accepted_risk(key, definition_hash)
                .is_some_and(|risk| risk.findings_hash == findings_hash(findings))
    }

    /// The gate verdict on a definition of a source that needs approval:
    /// `revoked` first, then `pending_approval` unless the hash is approved,
    /// then `risk_not_accepted` unless the findings are accepted.
    pub fn verdict(
        &self,
        key: &ApprovalKey,
        definition_hash: &str,
        findings: &[Finding],
    ) -> GateVerdict {
        if self.is_revoked(key) {
            GateVerdict::Revoked
        } else if !self.is_approved(key, definition_hash) {
            GateVerdict::PendingApproval
        } else if !self.risk_accepted(key, definition_hash, findings) {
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

    /// The approvals, accepted risks and revoked markers whose source id is
    /// not a configured source that needs approval, one per (key, kind).
    /// `needs_approval` says whether a source id is one.
    pub fn orphaned(&self, needs_approval: impl Fn(&str) -> bool) -> Vec<Orphan> {
        let approvals = self.approvals.keys().map(|key| (key, OrphanKind::Approval));
        let risks = self
            .risks
            .keys()
            .map(|(key, _)| (key, OrphanKind::Approval));
        let revoked = self.revoked.iter().map(|key| (key, OrphanKind::Revoked));
        let orphaned: BTreeSet<Orphan> = approvals
            .chain(risks)
            .chain(revoked)
            .filter(|(key, _)| !needs_approval(&key.source))
            .map(|(key, kind)| Orphan {
                key: key.clone(),
                kind,
            })
            .collect();
        orphaned.into_iter().collect()
    }

    /// Parses `approvals.toml` text.
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        parse(text)
            .map_err(|failure| spanned::versioned_error(text, path, failure, approvals_corrupt))
    }

    /// Renders the canonical text, every list sorted by source and server.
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
            for key in &self.revoked {
                array.push(key_table(key));
            }
            document["revoked"] = toml_edit::Item::ArrayOfTables(array);
        }
        if !self.risks.is_empty() {
            let mut array = ArrayOfTables::new();
            for ((key, _), risk) in &self.risks {
                let mut table = key_table(key);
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
    let root = spanned::parse_versioned(text, SCHEMA_VERSION)?;
    parse_tables(&root).map_err(Err)
}

fn approvals_corrupt(path: std::path::PathBuf, line: usize, column: usize, field: String) -> Error {
    Error::ApprovalsCorrupt {
        path,
        line,
        column,
        field,
    }
}

fn parse_tables(root: &[Entry]) -> Parse<Approvals> {
    const TOP: [&str; 4] = ["schema_version", "approvals", "revoked", "accepted_risks"];
    if let Some(entry) = root.iter().find(|entry| !TOP.contains(&entry.key.as_str())) {
        return corrupt("", entry.key_offset());
    }
    let mut approvals = Approvals::default();
    for item in items(root, "approvals")? {
        item.check_keys(&["source", "server", "hashes"])?;
        let key = item.key()?;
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
        let approval = Approval { hashes };
        if approvals.approvals.insert(key, approval).is_some() {
            return corrupt(item.base, item.offset);
        }
    }
    for item in items(root, "revoked")? {
        item.check_keys(&["source", "server"])?;
        let key = item.key()?;
        // A revoked key has no approvals: `revoke` drops them and `approve`
        // clears the marker.
        if approvals.approvals.contains_key(&key) || !approvals.revoked.insert(key) {
            return corrupt(item.base, item.offset);
        }
    }
    for item in items(root, "accepted_risks")? {
        item.check_keys(&[
            "source",
            "server",
            "definition_hash",
            "findings_hash",
            "reason",
            "accepted_at",
        ])?;
        let key = item.key()?;
        let risk = AcceptedRisk {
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
pub fn load(paths: &StorePaths) -> Result<Approvals> {
    match spanned::read_store_file(&paths.approvals, approvals_corrupt)? {
        Some(text) => Approvals::parse(&text, &paths.approvals),
        None => Ok(Approvals::default()),
    }
}

/// Writes `approvals.toml` atomically. Call only while holding the lock.
/// The rendered text must parse back to `approvals`: content the parser
/// would reject (such as an invalid name) is never written, so a write can
/// never turn the file corrupt.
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
    write_atomic(&paths.approvals, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn risk(definition: char) -> AcceptedRisk {
        AcceptedRisk {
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
    fn approvals_should_record_approval_revocation_and_risk_acceptance() {
        let key = ApprovalKey::new("personal", "github");
        let mut approvals = Approvals::default();
        assert!(!approvals.is_approved(&key, &hash('a')));
        assert!(approvals.approve(&key, &hash('a')));
        assert!(approvals.approve(&key, &hash('b')));
        assert!(!approvals.approve(&key, &hash('b')));
        assert!(!approvals.is_approved(&key, &hash('a')));
        assert!(approvals.is_approved(&key, &hash('b')));
        // The approval is bound to the (source, server) alone.
        assert!(!approvals.is_approved(&ApprovalKey::new("other", "github"), &hash('a')));
        approvals.accept_risk(&key, risk('a'));
        assert!(approvals.accepted_risk(&key, &hash('a')).is_some());
        assert!(approvals.accepted_risk(&key, &hash('b')).is_none());
        assert!(approvals.revoke(&key));
        assert!(approvals.is_revoked(&key));
        assert!(approvals.approval(&key).is_none());
        assert!(approvals.accepted_risk(&key, &hash('a')).is_none());
        assert!(!approvals.revoke(&key));
        assert_eq!(
            approvals.revoked_servers("personal").collect::<Vec<_>>(),
            ["github"]
        );
        assert_eq!(approvals.revoked_servers("other").count(), 0);
        // A later approval clears the marker and starts from scratch.
        approvals.approve(&key, &hash('c'));
        assert!(!approvals.is_revoked(&key));
        assert_eq!(approvals.approval(&key).unwrap().hashes, [hash('c')].into());
    }

    #[test]
    fn the_rollback_guard_should_drop_earlier_hashes_with_a_broader_approve() {
        use crate::mcp::adapter::codex::policy::ApprovalMode::{self, Approve};
        // A definition with native Codex approval modes only.
        let policy = |default: Option<ApprovalMode>, tools: &[(&str, ApprovalMode)]| {
            let mut text = "name = \"web\"\n[transport]\ntype = \"stdio\"\n\
                            command = \"/usr/bin/web\"\n[harness.codex]\n"
                .to_owned();
            if let Some(mode) = default {
                text += &format!("default_tools_approval_mode = \"{}\"\n", mode.as_str());
            }
            for (tool, mode) in tools {
                text += &format!(
                    "[harness.codex.tools.{tool}]\napproval_mode = \"{}\"\n",
                    mode.as_str()
                );
            }
            GuardPolicy::of(&crate::mcp::definition::parse_definition(&text, "web").unwrap())
        };
        let key = ApprovalKey::new("personal", "github");
        let mut approvals = Approvals::default();
        let broad = policy(None, &[("web", Approve), ("search", Approve)]);
        let narrow = policy(None, &[("web", Approve)]);
        let none = GuardPolicy::default();
        // The first approval has nothing to guard.
        let earlier = BTreeMap::new();
        assert_eq!(
            approvals.approve_guarded(&key, &hash('a'), &broad, &earlier),
            (true, Vec::new())
        );
        // An older beta could store both hashes as an unordered set.
        approvals
            .approvals
            .get_mut(&key)
            .unwrap()
            .hashes
            .insert(hash('n'));
        // Approving the narrower `b`: `a` granted `approve` to `search`.
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('a'), broad.clone()), (hash('n'), none.clone())].into();
        assert_eq!(
            approvals.guarded_hashes(&key, &hash('b')),
            [hash('a'), hash('n')].into()
        );
        let (newly, dropped) = approvals.approve_guarded(&key, &hash('b'), &narrow, &earlier);
        assert!(newly);
        assert_eq!(
            dropped,
            [
                DroppedHash {
                    definition_hash: hash('a'),
                    reason: DropReason::BroaderApprove,
                },
                DroppedHash {
                    definition_hash: hash('n'),
                    reason: DropReason::Superseded,
                },
            ]
        );
        assert!(!approvals.is_approved(&key, &hash('a')));
        assert!(!approvals.is_approved(&key, &hash('n')));
        assert!(approvals.is_approved(&key, &hash('b')));
        // A fresh approval of the broader version replaces the narrower one.
        let earlier = [(hash('b'), narrow)].into();
        let (_, dropped) = approvals.approve_guarded(&key, &hash('a'), &broad, &earlier);
        assert_eq!(
            dropped,
            [DroppedHash {
                definition_hash: hash('b'),
                reason: DropReason::Superseded,
            }]
        );
        assert!(!approvals.is_approved(&key, &hash('b')));
        // An unresolved earlier hash is dropped (fail safe); an already
        // approved hash records nothing new and drops nothing.
        let (newly, dropped) = approvals.approve_guarded(&key, &hash('c'), &none, &BTreeMap::new());
        assert!(newly);
        assert_eq!(dropped.len(), 1);
        assert!(
            dropped
                .iter()
                .all(|item| item.reason == DropReason::Unresolved)
        );
        assert_eq!(approvals.approval(&key).unwrap().hashes, [hash('c')].into());
        assert!(approvals.guarded_hashes(&key, &hash('c')).is_empty());
        // A policy that approves every Codex tool still drops an unresolved
        // earlier hash: it could carry a Claude Code `allow` (fail closed).
        let all = policy(Some(Approve), &[("web", Approve)]);
        assert_eq!(
            approvals.rollback_drops(&key, &hash('d'), &all, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('c'),
                reason: DropReason::Unresolved
            }]
        );
        // Another source id starts from scratch.
        assert!(
            approvals
                .guarded_hashes(&ApprovalKey::new("other", "github"), &hash('d'))
                .is_empty()
        );
        assert_eq!(
            serde_json::to_value(DropReason::Unresolved).unwrap(),
            "unresolved"
        );
        assert_eq!(
            serde_json::to_value(DropReason::BroaderApprove).unwrap(),
            "broader_approve"
        );
        assert_eq!(
            serde_json::to_value(DropReason::LostDeny).unwrap(),
            "lost_deny"
        );
        assert_eq!(
            serde_json::to_value(DropReason::LostDeny).unwrap(),
            "lost_deny"
        );
    }

    #[test]
    fn a_new_deny_should_compare_the_codex_grants_of_earlier_hashes() {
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
        approvals.approve(&key, &hash('a'));
        assert!(approvals.is_approved(&key, &hash('a')));
        // Resolved hashes without broader grants are still superseded.
        let all = GuardPolicy::of(&definition("default_tools_approval_mode = \"approve\"\n"));
        assert_eq!(
            approvals.guarded_hashes(&key, &hash('b')),
            [hash('a')].into()
        );
        assert_eq!(
            approvals.rollback_drops(&key, &hash('b'), &all, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::Unresolved
            }]
        );
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), GuardPolicy::default())].into();
        assert_eq!(
            approvals.rollback_drops(&key, &hash('b'), &all, &earlier),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::Superseded,
            }]
        );
        // With a deny the Codex grants are compared: the unresolved earlier
        // hash is dropped (fail safe), a resolved one that approves the
        // denied tool as `broader_approve`, one without the deny as
        // `lost_deny`.
        let denies = GuardPolicy::of(&definition(
            "default_tools_approval_mode = \"approve\"\ndisabled_tools = [\"x\"]\n",
        ));
        assert_eq!(
            approvals.rollback_drops(&key, &hash('b'), &denies, &BTreeMap::new()),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::Unresolved
            }]
        );
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), all)].into();
        assert_eq!(
            approvals.rollback_drops(&key, &hash('b'), &denies, &earlier),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::BroaderApprove
            }]
        );
        let enabled = GuardPolicy::of(&definition("enabled_tools = [\"a\"]\n"));
        let earlier: BTreeMap<String, GuardPolicy> = [(hash('a'), GuardPolicy::default())].into();
        assert_eq!(
            approvals.rollback_drops(&key, &hash('b'), &enabled, &earlier),
            [DroppedHash {
                definition_hash: hash('a'),
                reason: DropReason::LostDeny
            }]
        );
    }

    #[test]
    fn approving_every_codex_tool_still_should_drop_a_claude_code_allow() {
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
        let codex_only = GuardPolicy::of(&definition(
            "[tool_policy]\nlimit_to = [\"codex\"]\n[tool_policy.tools]\nx = \"allow\"\n",
        ));
        let key = ApprovalKey::new("personal", "web");
        let mut approvals = Approvals::default();
        approvals.approve(&key, &hash('a'));
        approvals
            .approvals
            .get_mut(&key)
            .unwrap()
            .hashes
            .insert(hash('c'));
        let earlier: BTreeMap<String, GuardPolicy> =
            [(hash('a'), allows), (hash('c'), codex_only)].into();
        let (newly, dropped) = approvals.approve_guarded(&key, &hash('b'), &all, &earlier);
        assert!(newly);
        assert_eq!(
            dropped,
            [
                DroppedHash {
                    definition_hash: hash('a'),
                    reason: DropReason::BroaderApprove,
                },
                DroppedHash {
                    definition_hash: hash('c'),
                    reason: DropReason::Superseded,
                },
            ]
        );
        assert!(!approvals.is_approved(&key, &hash('a')));
        assert!(!approvals.is_approved(&key, &hash('c')));
    }

    #[test]
    fn approvals_should_classify_trust_verdicts() {
        use crate::mcp::audit::audit_command;
        let key = ApprovalKey::new("personal", "fetch");
        let findings = audit_command("uvx", &["fetch".to_owned()]);
        let other = audit_command("uvx", &["other".to_owned()]);
        let mut approvals = Approvals::default();
        let verdict = |approvals: &Approvals, findings: &[Finding]| {
            approvals.verdict(&key, &hash('a'), findings)
        };
        assert_eq!(verdict(&approvals, &[]), GateVerdict::PendingApproval);
        approvals.approve(&key, &hash('a'));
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
        assert!(!approvals.risk_accepted(&key, &hash('b'), &findings));
        approvals.revoke(&key);
        assert_eq!(verdict(&approvals, &[]), GateVerdict::Revoked);
        // The marker blocks every hash (fail closed).
        assert_eq!(
            approvals.verdict(&key, &hash('b'), &[]),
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
        approvals.approve(&key, &hash('a'));
        assert_eq!(verdict(&approvals, &findings), GateVerdict::Approved);
    }

    #[test]
    fn approval_file_should_round_trip_and_report_orphans_by_id() {
        let mut approvals = Approvals::default();
        let github = ApprovalKey::new("personal", "github");
        let linear = ApprovalKey::new("team", "linear");
        let gone = ApprovalKey::new("gone", "x");
        approvals.approve(&github, &hash('a'));
        approvals
            .approvals
            .get_mut(&github)
            .unwrap()
            .hashes
            .insert(hash('b'));
        approvals.approve(&linear, &hash('c'));
        approvals.accept_risk(&gone, risk('e'));
        let slack = ApprovalKey::new("personal", "slack");
        approvals.revoke(&slack);
        let old = ApprovalKey::new("removed", "old");
        approvals.revoke(&old);
        let text = approvals.render();
        assert!(text.starts_with("schema_version = 2\n"), "{text}");
        assert!(text.contains("[[revoked]]\nsource = \"personal\"\nserver = \"slack\"\n"));
        // The file stores no URL.
        assert!(!text.contains("url"), "{text}");
        let parsed = Approvals::parse(&text, Path::new("x")).unwrap();
        assert_eq!(parsed, approvals);
        assert_eq!(parsed.render(), text);
        assert!(!parsed.is_approved(&github, &hash('a')));
        assert!(!parsed.is_approved(&github, &hash('b')));
        assert!(parsed.is_approved(&linear, &hash('c')));

        let mut reapproved = parsed.clone();
        let (newly, dropped) = reapproved.approve_guarded(
            &github,
            &hash('a'),
            &GuardPolicy::default(),
            &BTreeMap::new(),
        );
        assert!(newly);
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0].definition_hash, hash('b'));
        assert!(reapproved.is_approved(&github, &hash('a')));
        assert!(!reapproved.is_approved(&github, &hash('b')));
        assert!(reapproved.is_approved(&linear, &hash('c')));
        let orphan = |key: &ApprovalKey, kind| Orphan {
            key: key.clone(),
            kind,
        };
        // An entry is orphaned exactly when its source id is not a
        // configured source that needs approval.
        let orphaned = parsed.orphaned(|source| matches!(source, "personal" | "team"));
        assert_eq!(
            orphaned,
            [
                orphan(&gone, OrphanKind::Approval),
                orphan(&old, OrphanKind::Revoked),
            ]
        );
        // A removed source orphans its approvals and its marker too.
        let orphaned = parsed.orphaned(|source| source == "team");
        assert!(orphaned.contains(&orphan(&slack, OrphanKind::Revoked)));
        assert!(orphaned.contains(&orphan(&github, OrphanKind::Approval)));
        assert!(!orphaned.contains(&orphan(&linear, OrphanKind::Approval)));
        assert_eq!(Approvals::default().render(), "schema_version = 2\n");
    }

    #[test]
    fn has_entry_should_cover_approvals_risks_and_revoked_markers() {
        let mut approvals = Approvals::default();
        let approved = ApprovalKey::new("p", "approved");
        let accepted = ApprovalKey::new("p", "accepted");
        let revoked = ApprovalKey::new("p", "revoked");
        approvals.approve(&approved, &hash('a'));
        approvals.accept_risk(&accepted, risk('a'));
        approvals.revoke(&revoked);
        for key in [&approved, &accepted, &revoked] {
            assert!(approvals.has_entry(key), "{key:?}");
        }
        assert!(!approvals.has_entry(&ApprovalKey::new("p", "other")));
        assert!(!approvals.has_entry(&ApprovalKey::new("q", "approved")));
    }

    #[test]
    fn approvals_should_parse_strictly() {
        let v = "schema_version = 2\n";
        let a = hash('a');
        let approval =
            format!("[[approvals]]\nsource = \"p\"\nserver = \"g\"\nhashes = [\"{a}\"]\n");
        assert!(Approvals::parse(&format!("{v}{approval}"), Path::new("x")).is_ok());
        let risk = format!(
            "[[accepted_risks]]\nsource = \"p\"\nserver = \"g\"\n\
             definition_hash = \"{a}\"\nfindings_hash = \"{a}\"\nreason = \"r\"\naccepted_at = 1\n"
        );
        assert!(Approvals::parse(&format!("{v}{risk}"), Path::new("x")).is_ok());
        let revoked = "[[revoked]]\nsource = \"p\"\nserver = \"g\"\n".to_owned();
        assert!(Approvals::parse(&format!("{v}{revoked}"), Path::new("x")).is_ok());
        let with_url = |table: &str| {
            table.replacen(
                "server = \"g\"\n",
                "server = \"g\"\nurl = \"/srv/team\"\n",
                1,
            )
        };
        let cases = [
            (format!("{v}x = 1\n"), ""),
            ("approvals = []\n".to_owned(), "schema_version"),
            ("schema_version = true\n".to_owned(), "schema_version"),
            ("[x\n".to_owned(), ""),
            (format!("{v}approvals = 1\n"), "approvals"),
            (format!("{v}revoked = [1]\n"), "revoked[0]"),
            (
                format!("{v}{}", approval.replace("hashes", "hashez")),
                "approvals[0]",
            ),
            // A version-2 file never carries a URL.
            (format!("{v}{}", with_url(&approval)), "approvals[0]"),
            (format!("{v}{}", with_url(&revoked)), "revoked[0]"),
            (format!("{v}{}", with_url(&risk)), "accepted_risks[0]"),
            (
                format!("{v}{}", approval.replace("\"p\"", "\"P\"")),
                "approvals[0].source",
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
                format!("{v}[[revoked]]\nsource = \"p\"\n"),
                "revoked[0].server",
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
        for (text, field) in cases {
            assert_eq!(field_of(&text), field, "{text}");
        }
        // The version is checked before any entry: a version-1 file, which
        // bound entries to a URL, is unsupported, not corrupt.
        let version_1 = format!("schema_version = 1\n{}", with_url(&approval));
        assert!(matches!(
            Approvals::parse(&version_1, Path::new("x")),
            Err(Error::SchemaUnsupported { found: 1, .. })
        ));
        assert!(matches!(
            Approvals::parse("schema_version = 3\n", Path::new("x")),
            Err(Error::SchemaUnsupported { found: 3, .. })
        ));
    }

    #[test]
    fn save_should_refuse_what_parse_would_reject() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        let lock = paths.acquire_lock().unwrap();
        let mut approvals = Approvals::default();
        approvals.approve(&ApprovalKey::new("p", "g"), &hash('1'));
        save(&paths, &lock, &approvals).unwrap();
        let before = std::fs::read(&paths.approvals).unwrap();
        for bad in [
            ApprovalKey::new("p", "Bad Name"),
            ApprovalKey::new("Bad Source", "g"),
        ] {
            let mut broken = approvals.clone();
            broken.revoke(&bad);
            assert!(matches!(
                save(&paths, &lock, &broken),
                Err(Error::ApprovalsCorrupt { .. })
            ));
            assert_eq!(std::fs::read(&paths.approvals).unwrap(), before);
        }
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
    fn approval_should_load_and_save() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().to_path_buf());
        assert_eq!(load(&paths).unwrap(), Approvals::default());
        let lock = paths.acquire_lock().unwrap();
        let mut approvals = Approvals::default();
        approvals.approve(&ApprovalKey::new("p", "g"), &hash('1'));
        save(&paths, &lock, &approvals).unwrap();
        assert_eq!(load(&paths).unwrap(), approvals);
        let written = std::fs::read_to_string(&paths.approvals).unwrap();
        assert!(written.starts_with("schema_version = 2\n"), "{written}");
        assert!(!written.contains("url"), "{written}");
        std::fs::write(&paths.approvals, b"\xff").unwrap();
        assert!(matches!(load(&paths), Err(Error::ApprovalsCorrupt { .. })));
        std::fs::remove_file(&paths.approvals).unwrap();
        std::fs::create_dir(&paths.approvals).unwrap();
        assert!(matches!(load(&paths), Err(Error::Io { .. })));
    }
}
