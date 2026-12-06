//! Permission-rule records: which Claude Code
//! `permissions.allow` / `ask` / `deny` elements of a user `settings.json`
//! dalo mcp owns.
//!
//! A rule record is a `[[records]]` table with `kind = "permission_rule"`,
//! under the current schema, so `schema_version` is unchanged. It is keyed
//! by the recorded settings path, the array and the rule string, within one
//! target (a v1 store implies the compatibility target `default-claude`; a v2
//! store adds `target` like an entry record). It holds no hashes: the
//! element either is in the array or is not.
//!
//! ```toml
//! [[records]]
//! kind = "permission_rule"
//! harness = "claude"
//! settings = "/home/user/.claude/settings.json"
//! array = "deny"
//! rule = "mcp__github__delete_repo"
//! status = "pending"
//! op = "add"
//! prior_count = 0
//! inserted_array = true
//! time = 1767225600
//! version = "0.1.0"
//! ```
//!
//! - `kind` is written as `permission_rule`. The kebab spelling
//!   `permission-rule` of earlier beta builds is still read; the next write
//!   replaces it.
//! - `harness` is always `claude`: rule records are Claude Code only.
//! - `settings` is the absolute user settings path as resolved before
//!   following a symlink.
//! - `status` is `owned` or `pending`; a `pending` record carries
//!   `op = "add"` or `op = "remove"` and is the journal of a write in
//!   flight, written before the settings file is persisted.
//! - `prior_count` is required on a `pending` record and forbidden on an
//!   `owned` one: the number of decoded-equal occurrences of the rule in its
//!   array before the write, as observed when journaling. Settling compares
//!   the current count with it, so a hand-made duplicate of an owned element
//!   is not mistaken for the owned one after a crash.
//! - `inserted_array = true` marks every record of a `(settings, array)`
//!   whose array dalo mcp inserted; all records of that pair must agree.
//! - The canonical order puts every rule record after every entry record,
//!   sorted by settings path, array (`allow` < `ask` < `deny`) and rule. A
//!   rule record out of that order (also before an entry record) or a
//!   duplicate key is corrupt.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use toml_edit::{Table, value};

use super::{Parse, Settled, corrupt, find, non_negative, stamp, string};
use crate::mcp::adapter::claude::RuleArray;
use crate::mcp::definition::is_valid_name;
use crate::mcp::definition::tool_policy::MAX_CLAUDE_FULL_NAME;
use crate::mcp::spanned::{Entry, NodeKind};

/// The value of `kind` that marks a rule record.
pub(crate) const RULE_KIND: &str = "permission_rule";

/// The kebab spelling of [`RULE_KIND`] that earlier beta builds wrote; read
/// only, never written.
const LEGACY_RULE_KIND: &str = "permission-rule";

/// The keys a rule record may have.
const RULE_KEYS: &[&str] = &[
    "kind",
    "harness",
    "settings",
    "array",
    "rule",
    "status",
    "op",
    "prior_count",
    "inserted_array",
    "time",
    "version",
];

/// The key of a rule record within one target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct RuleKey {
    /// The absolute user settings path, as resolved before following a
    /// symlink.
    pub(crate) settings: PathBuf,
    /// The rule array.
    pub(crate) array: RuleArray,
    /// The full rule, `mcp__<server>__<tool>`.
    pub(crate) rule: String,
}

impl RuleKey {
    /// The `<server>` of `mcp__<server>__<tool>`. Parsing validated the
    /// rule, so the first `__` after the prefix ends the server name.
    pub(crate) fn server(&self) -> &str {
        self.rule
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__"))
            .map_or("", |(server, _)| server)
    }

    /// The key as the read-only rule check takes it.
    pub(crate) fn as_check(&self) -> (&Path, RuleArray, &str) {
        (self.settings.as_path(), self.array, self.rule.as_str())
    }
}

/// The rule records `status` and `doctor` verify, grouped by server: the
/// owned `deny` and `ask` records. A lost owned `allow` is drift that sync
/// handles, and a pending record is settled by the next sync.
pub(crate) fn verified_by_server(
    rules: &BTreeMap<RuleKey, RuleRecord>,
) -> BTreeMap<&str, Vec<&RuleKey>> {
    let mut servers: BTreeMap<&str, Vec<&RuleKey>> = BTreeMap::new();
    for (key, record) in rules {
        if record.state == RuleState::Owned && matches!(key.array, RuleArray::Deny | RuleArray::Ask)
        {
            servers.entry(key.server()).or_default().push(key);
        }
    }
    servers
}

/// A write of a rule in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleOp {
    /// The rule is being added.
    Add,
    /// The rule is being removed.
    Remove,
}

impl RuleOp {
    /// The stable string form.
    fn as_str(self) -> &'static str {
        match self {
            RuleOp::Add => "add",
            RuleOp::Remove => "remove",
        }
    }
}

/// The status of a rule record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleState {
    /// dalo mcp owns the element.
    Owned,
    /// A write is in flight.
    Pending {
        /// The write.
        op: RuleOp,
        /// The decoded-equal occurrences of the rule in its array before
        /// the write, as observed when journaling.
        prior_count: u64,
    },
}

/// A rule record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleRecord {
    /// The time of the last change, in Unix epoch seconds.
    pub(crate) time: u64,
    /// The dalo mcp version that wrote the record.
    pub(crate) version: String,
    /// The status.
    pub(crate) state: RuleState,
    /// Whether dalo mcp inserted the array; then the writer removes it once it
    /// is empty.
    pub(crate) inserted_array: bool,
}

/// Whether `rule` is `mcp__<server>__<tool>` with a valid dalo mcp server name,
/// a tool name in Claude Code's normalized form (`[A-Za-z0-9_-]+`) and at
/// most [`MAX_CLAUDE_FULL_NAME`] characters in all. A valid server name has
/// no `__` and does not end with `_`, so the first `__` after the prefix
/// ends it.
pub(crate) fn is_valid_rule(rule: &str) -> bool {
    let Some((server, tool)) = rule
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    else {
        return false;
    };
    rule.len() <= MAX_CLAUDE_FULL_NAME
        && is_valid_name(server)
        && !tool.is_empty()
        && tool
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Parses a rule record (a table with a `kind` key).
pub(super) fn parse_rule(
    entries: &[Entry],
    field: &str,
    offset: Option<usize>,
) -> Parse<(RuleKey, RuleRecord)> {
    if let Some(entry) = entries
        .iter()
        .find(|e| !RULE_KEYS.contains(&e.key.as_str()))
    {
        return corrupt(field, entry.key_offset());
    }
    let position = |key: &str| find(entries, key).and_then(Entry::value_offset);
    let kind = string(entries, "kind", &format!("{field}.kind"), offset)?;
    if kind != RULE_KIND && kind != LEGACY_RULE_KIND {
        return corrupt(format!("{field}.kind"), position("kind"));
    }
    if string(entries, "harness", &format!("{field}.harness"), offset)? != "claude" {
        return corrupt(format!("{field}.harness"), position("harness"));
    }
    let settings = PathBuf::from(string(
        entries,
        "settings",
        &format!("{field}.settings"),
        offset,
    )?);
    if !settings.is_absolute() {
        return corrupt(format!("{field}.settings"), position("settings"));
    }
    let array = string(entries, "array", &format!("{field}.array"), offset)?;
    let Some(array) = RuleArray::ALL.into_iter().find(|a| a.key() == array) else {
        return corrupt(format!("{field}.array"), position("array"));
    };
    let rule = string(entries, "rule", &format!("{field}.rule"), offset)?;
    if !is_valid_rule(rule) {
        return corrupt(format!("{field}.rule"), position("rule"));
    }
    let inserted_array = match find(entries, "inserted_array") {
        None => false,
        // Only `true` is ever written; `false` is the absence.
        Some(entry) if matches!(entry.value.kind, NodeKind::Boolean(true)) => true,
        Some(entry) => {
            return corrupt(format!("{field}.inserted_array"), entry.value_offset());
        }
    };
    let status = string(entries, "status", &format!("{field}.status"), offset)?;
    let op = match find(entries, "op") {
        None => None,
        Some(_) => Some(
            match string(entries, "op", &format!("{field}.op"), offset)? {
                "add" => RuleOp::Add,
                "remove" => RuleOp::Remove,
                _ => return corrupt(format!("{field}.op"), position("op")),
            },
        ),
    };
    let prior_count = non_negative(entries, "prior_count", field)?;
    let state = match (status, op, prior_count) {
        ("owned", None, None) => RuleState::Owned,
        ("owned", None, Some(_)) => {
            return corrupt(format!("{field}.prior_count"), position("prior_count"));
        }
        ("pending", Some(op), Some(prior_count)) => RuleState::Pending { op, prior_count },
        ("pending", Some(_), None) => {
            return corrupt(format!("{field}.prior_count"), offset);
        }
        _ => return corrupt(format!("{field}.status"), position("status")),
    };
    let (time, version) = stamp(entries, field, offset)?;
    Ok((
        RuleKey {
            settings,
            array,
            rule: rule.to_owned(),
        },
        RuleRecord {
            time,
            version,
            state,
            inserted_array,
        },
    ))
}

/// Renders a rule record as its `[[records]]` table.
pub(super) fn render_rule(key: &RuleKey, record: &RuleRecord) -> Table {
    let mut table = Table::new();
    table["kind"] = value(RULE_KIND);
    table["harness"] = value("claude");
    // `save` refuses a non-UTF-8 path, so this is never lossy.
    table["settings"] = value(key.settings.to_string_lossy().as_ref());
    table["array"] = value(key.array.key());
    table["rule"] = value(key.rule.as_str());
    match record.state {
        RuleState::Owned => table["status"] = value("owned"),
        RuleState::Pending { op, prior_count } => {
            table["status"] = value("pending");
            table["op"] = value(op.as_str());
            table["prior_count"] = value(i64::try_from(prior_count).unwrap_or(i64::MAX));
        }
    }
    if record.inserted_array {
        table["inserted_array"] = value(true);
    }
    table["time"] = value(i64::try_from(record.time).unwrap_or(i64::MAX));
    table["version"] = value(record.version.as_str());
    table
}

/// Settles a rule record against `count`, the decoded-equal occurrences of
/// its rule in its array after the settings file was read back, compared
/// with the record's `prior_count`:
///
/// | Record | `count > prior_count` | `count == prior_count` | `count < prior_count` |
/// | --- | --- | --- | --- |
/// | pending add | owned ([`Settled::Promoted`]) | dropped ([`Settled::Dropped`]) | dropped ([`Settled::Dropped`]) |
/// | pending remove | owned again ([`Settled::Reverted`]) | owned again ([`Settled::Reverted`]) | dropped ([`Settled::Dropped`]) |
/// | owned | unchanged | unchanged | unchanged |
///
/// A pending remove with `prior_count = 0` is always dropped: the element
/// was already absent, so nothing of dalo-mcp's remains, and an equal element
/// that appeared since is not dalo-mcp's.
///
/// Comparing counts instead of presence keeps a hand-made duplicate of an
/// owned element from being taken for it: after a crash between the
/// writer's removal and the promotion, the duplicate is still there, but
/// the count fell. An owned record is returned unchanged as
/// [`Settled::Promoted`], like an owned entry record in [`super::settle`];
/// a lost owned element is the sync plan's business, not settlement's.
/// `inserted_array`, `time` and `version` are carried through.
pub(crate) fn settle_rule(record: &RuleRecord, count: usize) -> (Option<RuleRecord>, Settled) {
    let owned = || RuleRecord {
        state: RuleState::Owned,
        ..record.clone()
    };
    let count = u64::try_from(count).unwrap_or(u64::MAX);
    match record.state {
        RuleState::Owned => (Some(record.clone()), Settled::Promoted),
        RuleState::Pending {
            op: RuleOp::Add,
            prior_count,
        } if count > prior_count => (Some(owned()), Settled::Promoted),
        RuleState::Pending {
            op: RuleOp::Remove,
            prior_count,
        } if prior_count > 0 && count >= prior_count => (Some(owned()), Settled::Reverted),
        RuleState::Pending { .. } => (None, Settled::Dropped),
    }
}

#[cfg(test)]
mod tests;
