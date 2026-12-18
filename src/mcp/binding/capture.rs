//! The helper `bind --from-harness` captures from a target's held entry
//! (ADR 0015), and whether that is still the helper a binding stores.

use std::path::Path;

use crate::mcp::adapter::{self, Adapter, DiscoveredScope, NativeHelper};
use crate::mcp::store::{Environment, StorePaths};
use crate::mcp::target::{Registry, Target};

use super::{Binding, HeaderHelper};

/// Where the helper of one target comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapturedFrom {
    /// The user-scope entry.
    User,
    /// A Claude Code local-scope entry.
    Local,
}

impl CapturedFrom {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            CapturedFrom::User => "user",
            CapturedFrom::Local => "local",
        }
    }
}

/// A helper captured from a target's existing entry.
pub(crate) struct Captured {
    /// The helper.
    pub(crate) helper: HeaderHelper,
    /// The entry it comes from.
    pub(crate) from: CapturedFrom,
    /// The projects whose local-scope entry keeps shadowing the user entry.
    pub(crate) shadowing: Vec<std::path::PathBuf>,
}

/// The helper `bind --from-harness` takes from a target's existing
/// same-name entry: the user scope, else the one helper every Claude Code
/// local-scope entry agrees on, never a project's `.mcp.json`. The error
/// says why there is none, for `binding_no_native_helper`.
pub(crate) fn capture(
    adapter: &dyn Adapter,
    target: &Target,
    env: &Environment,
    store_root: &Path,
    server: &str,
) -> std::result::Result<Captured, &'static str> {
    let scoped = target.environment(env);
    // The store root as the repository root: no project scope is read.
    let reads = adapter.discover(&scoped, store_root);
    let keys = adapter.native_helper_keys();
    let user = reads
        .iter()
        .find(|read| read.scope == DiscoveredScope::User)
        .and_then(|read| read.entries.get(server));
    match user.map(|entry| adapter::native_helper(keys, entry)) {
        Some(NativeHelper::Captured(helper)) => {
            return Ok(Captured {
                helper,
                from: CapturedFrom::User,
                shadowing: Vec::new(),
            });
        }
        Some(NativeHelper::Unusable) => {
            return Err(
                "its helper is not one absolute command with literal arguments; bind it explicitly",
            );
        }
        Some(NativeHelper::Absent) | None => {}
    }
    let mut found: Vec<(std::path::PathBuf, NativeHelper)> = reads
        .iter()
        .filter_map(|read| match &read.scope {
            DiscoveredScope::Local { project } => {
                let entry = read.entries.get(server)?;
                entry
                    .local_helper
                    .is_some()
                    .then(|| (project.clone(), adapter::native_helper(keys, entry)))
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    let helpers: Vec<&HeaderHelper> = found
        .iter()
        .filter_map(|(_, helper)| match helper {
            NativeHelper::Captured(helper) => Some(helper),
            _ => None,
        })
        .collect();
    match helpers.split_first() {
        // Every project's helper must be usable and the same one.
        Some((first, rest))
            if helpers.len() == found.len() && rest.iter().all(|other| other == first) =>
        {
            Ok(Captured {
                helper: (*first).clone(),
                from: CapturedFrom::Local,
                shadowing: found.into_iter().map(|(project, _)| project).collect(),
            })
        }
        Some(_) => Err(
            "the local-scope entries of several projects have different or unusable helpers; bind it explicitly",
        ),
        None if !found.is_empty() => Err(
            "its local-scope helper is not one absolute command with literal arguments; bind it explicitly",
        ),
        None if user.is_some() => Err("its entry has no header helper"),
        None => Err("it has no same-name entry"),
    }
}

/// Whether `bind --from-harness` on `target` takes exactly the helper of
/// `binding` (the same command and arguments, still runnable), so it
/// confirms the stored binding and does not replace it. A held entry that
/// carries another helper (one written before a later `bind` without
/// `sync`), an unusable one, or none at all makes it `false`.
pub(crate) fn holds_bound_helper(
    target: &Target,
    env: &Environment,
    store_root: &Path,
    binding: &Binding,
) -> bool {
    let Some(adapter) = adapter::adapter_for(target.harness) else {
        return false;
    };
    capture(adapter, target, env, store_root, &binding.server).is_ok_and(|captured| {
        captured.helper == binding.helper && super::check_command(&captured.helper.command).is_ok()
    })
}

/// [`holds_bound_helper`] for the target `id` of the registry of `paths`;
/// `false` when the registry cannot be read or does not know the target.
pub(crate) fn target_holds_bound_helper(
    paths: &StorePaths,
    env: &Environment,
    id: &str,
    binding: &Binding,
) -> bool {
    Registry::load(paths).is_ok_and(|registry| {
        registry
            .targets
            .get(id)
            .is_some_and(|target| holds_bound_helper(target, env, &paths.root, binding))
    })
}
