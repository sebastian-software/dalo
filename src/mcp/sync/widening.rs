//! The `widening` of a sync entry (ADR 0009, "Widening"): a `tool_policy`
//! whose rules (Claude Code) or approval policy (Codex) this run applies,
//! or a dry run would apply, to a (harness, target) pair that holds no
//! records for the server, while the server's `definition_hash` is
//! unchanged since the last applied hash. It reports only; it has no
//! exit-code effect and needs no confirmation.
//!
//! **Baseline.** The records of every target as they are at the start of
//! the run ([`Baseline::load`]), so a pair written earlier in the same run
//! (another harness of a v1 store) is not its own baseline. A pair holds
//! records for a server when it has an entry record (owned or pending) or a
//! permission-rule record of it. The applied hashes of a server are the
//! `definition_hash`es of its owned entry records in every target. The
//! policy widens when the current hash is one of them: it was applied
//! elsewhere and reaches this pair now without a hash change, for example
//! after `select` adds a harness or after `target add`. The first
//! application after an approval or a hash change finds no record with the
//! current hash, and a server without any record finds none at all: both
//! are not widening. Each target of a multi-target sync is its own run, so
//! a target synced earlier in the same command is part of the baseline of a
//! later one.

use std::collections::{BTreeMap, BTreeSet};

use super::rule_changes::Widening;
use crate::mcp::config::Harness;
use crate::mcp::error::Result;
use crate::mcp::state::State;
use crate::mcp::store::StorePaths;
use crate::mcp::target::{Registry, TargetState, default_id};

/// The records of every target at the start of a run.
#[derive(Debug, Default)]
pub(super) struct Baseline {
    /// The (target, harness, server) pairs that hold records.
    held: BTreeSet<(String, Harness, String)>,
    /// The applied `definition_hash`es of each server.
    applied: BTreeMap<String, BTreeSet<String>>,
}

impl Baseline {
    /// The baseline of a store: every target of a target-aware store, the
    /// compatibility targets of the state otherwise.
    ///
    /// # Errors
    ///
    /// A failed read of the target registry or state.
    pub(super) fn load(paths: &StorePaths, state: &State) -> Result<Self> {
        let mut baseline = Self::default();
        if crate::mcp::target::enabled(paths) || paths.target.is_some() {
            let registry = Registry::load(paths)?;
            let full = TargetState::load(paths, &registry)?;
            for (target, state) in full.targets() {
                baseline.add(Some(target), state);
            }
        } else {
            baseline.add(None, state);
        }
        Ok(baseline)
    }

    /// Adds the records of one target; `None` for the compatibility view,
    /// whose records belong to their harness's default target.
    fn add(&mut self, target: Option<&str>, state: &State) {
        for (key, record) in &state.records {
            let target = target.unwrap_or(default_id(key.harness));
            self.held
                .insert((target.to_owned(), key.harness, key.name.clone()));
            if let Some(hashes) = record.hashes()
                && !hashes.definition_hash.is_empty()
            {
                self.applied
                    .entry(key.name.clone())
                    .or_default()
                    .insert(hashes.definition_hash.clone());
            }
        }
        for key in state.rules.keys() {
            let target = target.unwrap_or(default_id(Harness::Claude));
            self.held
                .insert((target.to_owned(), Harness::Claude, key.server().to_owned()));
        }
    }

    /// The widening of `server` to the pair (`harness`, `target`) when its
    /// policy is applied there at `definition_hash`: the pair holds no
    /// records for it, and the hash was applied elsewhere.
    pub(super) fn widening(
        &self,
        harness: Harness,
        target: &str,
        server: &str,
        definition_hash: &str,
    ) -> Option<Widening> {
        let held = self
            .held
            .contains(&(target.to_owned(), harness, server.to_owned()));
        let applied = self
            .applied
            .get(server)
            .is_some_and(|hashes| hashes.contains(definition_hash));
        (!held && applied).then(|| Widening {
            harness,
            target: target.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::adapter::Scope;
    use crate::mcp::state::{Hashes, Record, RecordKey, RecordMeta};

    fn record(definition_hash: &str) -> Record {
        Record::owned_with(
            "/x".into(),
            Hashes {
                sent: "s".to_owned(),
                readback: "r".to_owned(),
                definition_hash: definition_hash.to_owned(),
                written: true,
            },
            RecordMeta::default(),
        )
    }

    fn key(harness: Harness, name: &str) -> RecordKey {
        RecordKey {
            harness,
            scope: Scope::User,
            name: name.to_owned(),
        }
    }

    #[test]
    fn widening_needs_an_empty_pair_and_the_hash_applied_elsewhere() {
        let mut state = State::default();
        state
            .records
            .insert(key(Harness::Codex, "gh"), record("h1"));
        let mut baseline = Baseline::default();
        baseline.add(None, &state);
        // The Claude pair holds nothing, and h1 was applied to Codex.
        assert_eq!(
            baseline.widening(Harness::Claude, "default-claude", "gh", "h1"),
            Some(Widening {
                harness: Harness::Claude,
                target: "default-claude".to_owned()
            })
        );
        // A hash change, or the pair that holds the record: no widening.
        assert_eq!(
            baseline.widening(Harness::Claude, "default-claude", "gh", "h2"),
            None
        );
        assert_eq!(
            baseline.widening(Harness::Codex, "default-codex", "gh", "h1"),
            None
        );
        // No record anywhere: no widening.
        assert_eq!(
            baseline.widening(Harness::Claude, "default-claude", "other", "h1"),
            None
        );
        // A named target is its own pair.
        let mut targets = Baseline::default();
        targets.add(Some("work"), &state);
        assert!(
            targets
                .widening(Harness::Codex, "default-codex", "gh", "h1")
                .is_some()
        );
        assert!(
            targets
                .widening(Harness::Codex, "work", "gh", "h1")
                .is_none()
        );
    }
}
