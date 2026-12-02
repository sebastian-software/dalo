//! The receipt `.dalo-mcp-receipt` of a delivered skill folder: the schema
//! version, the dalo mcp version that wrote it, the skill's name and the
//! SHA-256 of every file it delivered.
//!
//! The receipt is JSON (one object, unknown keys refused) and is written
//! last, so a folder with a valid receipt is complete. "Own and
//! unmodified" means the files on disk equal the receipt's hashes and no
//! other file exists; any receipt that cannot be read, is not version 1,
//! names another skill or lists an unsafe path makes the folder `modified`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::bundle::{BUNDLE_VERSION, BundleFile, SKILL_NAME};
use crate::mcp::canonical::is_digest;

/// The file name of the receipt inside a delivered folder.
pub const RECEIPT_FILE: &str = ".dalo-mcp-receipt";

/// The receipt's schema version.
pub const RECEIPT_SCHEMA_VERSION: u32 = 1;

/// The largest receipt dalo mcp reads, in bytes.
pub const MAX_RECEIPT_LEN: u64 = 64 * 1024;

/// A parsed receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// Always [`RECEIPT_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// The dalo mcp version that wrote the folder.
    pub dalo_version: String,
    /// The skill's name.
    pub skill: String,
    /// The SHA-256 of each delivered file, by its path below the folder
    /// (`/` separators).
    pub files: BTreeMap<String, String>,
}

impl Receipt {
    /// The receipt of the embedded bundle.
    #[must_use]
    pub fn for_bundle(files: &[BundleFile]) -> Self {
        Self {
            schema_version: RECEIPT_SCHEMA_VERSION,
            dalo_version: BUNDLE_VERSION.to_owned(),
            skill: SKILL_NAME.to_owned(),
            files: files
                .iter()
                .map(|file| (file.path.to_owned(), file.hash()))
                .collect(),
        }
    }

    /// The receipt's bytes as written: pretty JSON with a final newline.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut text = serde_json::to_string_pretty(self)
            .unwrap_or_else(|_| unreachable!("a receipt always serializes"));
        text.push('\n');
        text.into_bytes()
    }

    /// Parses and checks a receipt; `None` when it is not a valid receipt
    /// of this skill.
    #[must_use]
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let receipt: Receipt = serde_json::from_slice(bytes).ok()?;
        let valid = receipt.schema_version == RECEIPT_SCHEMA_VERSION
            && receipt.skill == SKILL_NAME
            && is_version(&receipt.dalo_version)
            && !receipt.files.is_empty()
            && receipt
                .files
                .iter()
                .all(|(path, hash)| is_safe_path(path) && is_digest(hash));
        valid.then_some(receipt)
    }

    /// Whether this receipt describes exactly the embedded bundle of this
    /// dalo mcp version.
    #[must_use]
    pub fn matches_bundle(&self, files: &[BundleFile]) -> bool {
        *self == Self::for_bundle(files)
    }
}

/// Whether `text` looks like a version: ASCII letters, digits, `.`, `-` and
/// `+`, starting with a digit, at most 64 characters. Keeps arbitrary text
/// out of the output.
#[must_use]
pub fn is_version(text: &str) -> bool {
    text.len() <= 64
        && text.starts_with(|c: char| c.is_ascii_digit())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+'))
}

/// Whether a receipt path is a plain relative path below the folder: `/`
/// separated, non-empty components, no `.`, `..` or backslash, and not the
/// receipt itself.
fn is_safe_path(path: &str) -> bool {
    path != RECEIPT_FILE
        && path.len() <= 256
        && !path.contains('\\')
        && path.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.chars().any(char::is_control)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::assistant::bundle::FILES;

    #[test]
    fn a_bundle_receipt_round_trips() {
        let receipt = Receipt::for_bundle(FILES);
        let parsed = Receipt::parse(&receipt.to_bytes()).unwrap();
        assert_eq!(parsed, receipt);
        assert!(parsed.matches_bundle(FILES));
        assert_eq!(parsed.files.len(), FILES.len());
    }

    #[test]
    fn invalid_receipts_are_refused() {
        let good = Receipt::for_bundle(FILES);
        let mut cases = Vec::new();
        let mut other = good.clone();
        other.schema_version = 2;
        cases.push(other.to_bytes());
        let mut other = good.clone();
        other.skill = "other".into();
        cases.push(other.to_bytes());
        let mut other = good.clone();
        other.dalo_version = "CANARY version".into();
        cases.push(other.to_bytes());
        let mut other = good.clone();
        other.files.clear();
        cases.push(other.to_bytes());
        for path in ["../x", "/abs", "a//b", "a/./b", RECEIPT_FILE, "a\\b", ""] {
            let mut other = good.clone();
            other.files.insert(path.into(), "0".repeat(64));
            cases.push(other.to_bytes());
        }
        let mut other = good.clone();
        other.files.insert("x.md".into(), "not a hash".into());
        cases.push(other.to_bytes());
        cases.push(b"{}".to_vec());
        cases.push(b"not json".to_vec());
        let mut extra: serde_json::Value = serde_json::from_slice(&good.to_bytes()).unwrap();
        extra["unknown"] = serde_json::json!(1);
        cases.push(serde_json::to_vec(&extra).unwrap());
        for case in cases {
            assert_eq!(
                Receipt::parse(&case),
                None,
                "{}",
                String::from_utf8_lossy(&case)
            );
        }
    }

    #[test]
    fn an_older_receipt_does_not_match_the_bundle() {
        let mut receipt = Receipt::for_bundle(FILES);
        receipt.dalo_version = "0.0.1".into();
        assert!(!receipt.matches_bundle(FILES));
        assert!(is_version("1.10.0-rc.1+build"));
        assert!(!is_version("v1.0"));
        assert!(!is_version(""));
    }
}
