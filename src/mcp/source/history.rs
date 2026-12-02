//! The definitions behind earlier approved hashes of a Git source, read from
//! the history of its store clone, for the rollback guard of `approve`
//! ([`crate::mcp::approval::Approvals::approve_guarded`]).
//!
//! `approvals.toml` keeps hashes only, so the definition behind an earlier
//! approved `definition_hash` is found again: every version that
//! `servers/<server>.toml` had in any commit reachable from a ref of the
//! clone (`refs/dalo-mcp/pin`, the fetched ref and the cloned refs) is listed
//! with [`Git::file_versions`], newest first, and read and parsed until
//! every wanted hash is found. A blob whose definition hashes to a wanted
//! hash *is* that definition, whichever commit or ref it came from.
//!
//! A hash that is not found (a commit dropped by an accepted rewrite and
//! a re-clone, a missing or broken clone, `git` not on `PATH`, a version over
//! the size cap, more than [`MAX_VERSIONS`] versions) is left out of the
//! result; the guard then drops it (fail safe), so restoring it needs a new
//! approval. Nothing is written and nothing is fetched.

use std::collections::{BTreeMap, BTreeSet};

use crate::mcp::approval::GuardPolicy;
use crate::mcp::definition::parse_definition;
use crate::mcp::git::Git;
use crate::mcp::store::{Environment, StorePaths};

use super::MAX_DEFINITION_BYTES;
use super::git_source::REPO_DIR;

/// The maximum number of file versions read for one lookup.
pub const MAX_VERSIONS: usize = 1000;

/// The guard policies ([`GuardPolicy::resolved`]: the neutral and the
/// native form) of the definitions behind `wanted` (earlier approved
/// `definition_hash` values of `server` in the Git source `id`), by hash. A
/// hash that cannot be resolved, or whose definition carries an invalid
/// policy part, is missing from the result.
#[must_use]
pub fn approved_policies(
    paths: &StorePaths,
    env: &Environment,
    id: &str,
    server: &str,
    wanted: &BTreeSet<String>,
) -> BTreeMap<String, GuardPolicy> {
    let mut found = BTreeMap::new();
    if wanted.is_empty() {
        return found;
    }
    let (git_dir, file) =
        super::inherited::history_location(paths, id, server).unwrap_or_else(|| {
            (
                paths.git_source(id).join(REPO_DIR).join(".git"),
                format!("servers/{server}.toml"),
            )
        });
    if !std::fs::symlink_metadata(&git_dir).is_ok_and(|metadata| metadata.is_dir()) {
        return found;
    }
    let Ok(git) = Git::locate(env) else {
        return found;
    };
    let Ok(versions) = git.file_versions(&git_dir, &file) else {
        return found;
    };
    let max = usize::try_from(MAX_DEFINITION_BYTES).unwrap_or(usize::MAX);
    for oid in versions.iter().take(MAX_VERSIONS) {
        if found.len() == wanted.len() {
            break;
        }
        let Ok(Some(bytes)) = git.read_blob(&git_dir, oid, max) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let Ok(definition) = parse_definition(&text, server) else {
            continue;
        };
        let hash = definition.definition_hash();
        if !wanted.contains(&hash) || found.contains_key(&hash) {
            continue;
        }
        if let Some(policy) = GuardPolicy::resolved(&definition) {
            found.insert(hash, policy);
        }
    }
    found
}
