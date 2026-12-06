//! Whole-file `state.toml` parsing and rendering for tests. Production code
//! reads and writes state through the target-aware [`TargetState`].
//!
//! [`TargetState`]: crate::mcp::target::TargetState

use std::path::Path;

use toml_edit::{DocumentMut, value};

use super::{Parse, Record, RecordKey, State, corrupt, parse_parts};
use crate::mcp::config::{Harness, SCHEMA_VERSION};
use crate::mcp::error::{Error, Result};
use crate::mcp::spanned::{self, Entry, NodeKind, find};

impl State {
    /// Parses `state.toml` text.
    pub fn parse(text: &str, path: &Path) -> Result<Self> {
        let root = spanned::parse_versioned(text, SCHEMA_VERSION).map_err(|failure| {
            spanned::versioned_error(text, path, failure, |path, line, column, field| {
                Error::StateCorrupt {
                    path,
                    line,
                    column,
                    field,
                }
            })
        })?;
        Self::map_parse(parse_root(&root), text, path)
    }

    /// Renders the canonical text: entry records sorted by harness, scope
    /// and name, then rule records sorted by settings path, array and rule.
    pub fn render(&self) -> String {
        let mut document = DocumentMut::new();
        document["schema_version"] = value(SCHEMA_VERSION);
        if !self.releases.is_empty() {
            document["pending_releases"] = value(
                serde_json::to_string(&self.releases).expect("release metadata is serializable"),
            );
        }
        let records = self.record_tables();
        if !records.is_empty() {
            document["records"] = toml_edit::Item::ArrayOfTables(records);
        }
        document.to_string()
    }

    /// The records of one harness.
    pub fn of(&self, harness: Harness) -> impl Iterator<Item = (&RecordKey, &Record)> {
        self.records
            .iter()
            .filter(move |(key, _)| key.harness == harness)
    }
}

fn parse_root(root: &[Entry]) -> Parse<State> {
    if let Some(entry) = root.iter().find(|entry| {
        !["schema_version", "records", "pending_releases"].contains(&entry.key.as_str())
    }) {
        return corrupt("", entry.key_offset());
    }
    let records = match find(root, "records") {
        None => &[][..],
        Some(records) => match &records.value.kind {
            NodeKind::Array(items) => items.as_slice(),
            _ => return corrupt("records", records.value_offset()),
        },
    };
    parse_parts(records.iter().enumerate(), find(root, "pending_releases"))
}
