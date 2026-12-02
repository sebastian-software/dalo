//! Recovery and interlocks for `unmanage`; called under the shared store lock.
use std::collections::BTreeSet;

use crate::mcp::config::{Config, Harness};
use crate::mcp::error::{Error, Result};
use crate::mcp::state::release::{Release, ReleaseRule, ReleaseStep};
use crate::mcp::state::{self, State};
use crate::mcp::store::StorePaths;

pub(crate) fn scope(paths: &StorePaths, harnesses: &BTreeSet<Harness>) -> Vec<String> {
    if !paths.release_targets.is_empty() {
        return paths.release_targets.clone();
    }
    if let Some(target) = &paths.target {
        return vec![target.id.clone()];
    }
    Harness::ALL
        .into_iter()
        .filter(|h| harnesses.is_empty() || harnesses.contains(h))
        .map(|h| crate::mcp::target::default_id(h).to_owned())
        .collect()
}

pub(crate) fn retry(paths: &StorePaths, release: &Release) -> String {
    let targets = release
        .scope
        .iter()
        .map(|id| format!(" --target {id}"))
        .collect::<String>();
    let Some(parent) = paths.root.parent().and_then(std::path::Path::to_str) else {
        return "Run dalo mcp unmanage again for the same store and targets".to_owned();
    };
    format!(
        "dalo --store {} mcp unmanage {}{targets}",
        crate::mcp::assistant::dalo::shell_quote(parent),
        release.server,
    )
}

pub(crate) fn error(paths: &StorePaths, release: &Release, phase: &'static str) -> Error {
    Error::ReleaseIncomplete {
        phase,
        retry: retry(paths, release),
    }
}

/// Refuse only commands whose server and target scope overlaps an unfinished
/// release. Call before any native side effects or selection mutation.
pub(crate) fn guard(
    paths: &StorePaths,
    servers: &BTreeSet<String>,
    harnesses: &BTreeSet<Harness>,
) -> Result<()> {
    let state = state::load(paths)?;
    let scope = scope(paths, harnesses);
    if let Some(release) = state.releases.iter().find(|r| {
        (servers.is_empty() || servers.contains(&r.server))
            && r.scope.iter().any(|id| scope.contains(id))
    }) {
        return Err(error(
            paths,
            release,
            "conflicting operation blocked by pending release",
        ));
    }
    Ok(())
}

pub(crate) fn selection(config: &Config, server: &str) -> Option<Vec<String>> {
    config
        .selection(server)
        .map(|s| s.harnesses.names().into_iter().map(str::to_owned).collect())
}

/// Migration projects legacy `all` into the known compatibility targets.
/// Compare its meaning while keeping the original spelling for disclosure.
pub(crate) fn same_selection(
    left: &Option<Vec<String>>,
    right: &Option<Vec<String>>,
    affected: &[String],
) -> bool {
    let selected = |value: &Option<Vec<String>>, harness: &String| {
        value
            .as_ref()
            .is_some_and(|names| names == &["all"] || names.contains(harness))
    };
    affected
        .iter()
        .all(|harness| selected(left, harness) == selected(right, harness))
}

pub(crate) fn step(
    paths: &StorePaths,
    config: &Config,
    state: &State,
    server: &str,
    harnesses: &BTreeSet<Harness>,
) -> ReleaseStep {
    let mut removed: BTreeSet<Harness> = state
        .records
        .keys()
        .filter(|k| k.name == server && (harnesses.is_empty() || harnesses.contains(&k.harness)))
        .map(|k| k.harness)
        .collect();
    let rules: Vec<_> = state
        .rules
        .keys()
        .filter(|k| {
            k.server() == server && (harnesses.is_empty() || harnesses.contains(&Harness::Claude))
        })
        .map(|k| ReleaseRule {
            settings: k.settings.clone(),
            array: k.array.key().to_owned(),
            rule: k.rule.clone(),
        })
        .collect();
    if !rules.is_empty() {
        removed.insert(Harness::Claude);
    }
    let local_policy = state.records.iter().any(|(k, r)| {
        k.name == server
            && removed.contains(&k.harness)
            && r.meta.policy_ownership
                == crate::mcp::adapter::codex::ownership::PolicyOwnership::Local
    });
    let mut after = config.clone();
    super::unmanage::drop_from_selection(&mut after, server, &removed);
    ReleaseStep {
        target: paths.target.as_ref().map(|t| t.id.clone()),
        harnesses: removed.iter().map(|h| h.as_str().to_owned()).collect(),
        before: selection(config, server),
        after: selection(&after, server),
        local_policy,
        rules,
        released: false,
        completed: removed.is_empty(),
    }
}

pub(crate) fn plan(
    paths: &StorePaths,
    config: &Config,
    state: &State,
    server: &str,
    harnesses: &BTreeSet<Harness>,
) -> Result<Release> {
    let mut steps = Vec::new();
    if paths.target.is_some() && paths.release_targets.len() > 1 {
        let registry = crate::mcp::target::Registry::load(paths)?;
        let full = crate::mcp::target::TargetState::load(paths, &registry)?;
        for id in &paths.release_targets {
            let mut scoped = paths.clone();
            scoped.target = registry.targets.get(id).cloned();
            steps.push(step(
                &scoped,
                &registry.view(Some(id))?,
                &full.view(Some(id)),
                server,
                harnesses,
            ));
        }
    } else {
        steps.push(step(paths, config, state, server, harnesses));
    }
    Ok(Release {
        server: server.to_owned(),
        scope: scope(paths, harnesses),
        steps,
    })
}
