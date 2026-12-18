//! Target-aware hook sidecar planning and reconciliation.

use std::env;
use std::fmt;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tempfile::NamedTempFile;

#[cfg(unix)]
use rustix::process::{Pid, Signal, kill_process_group};

use crate::error::{DaloError, DaloResult};
use crate::hook::{
    HookFallback, HookProvider, HookRequirement, HookStatusReport, HookTrustState,
    NativeHookProjection, ProviderVersionSupport, compile_native_projection,
};
use crate::hook_sidecar::{self, HookSidecarAction};
use crate::store::{StateFile, StorePaths};

/// One provider hook reconciliation result retained by sync/status JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HookTargetReport {
    /// Logical provider target.
    pub target: String,
    /// Native sidecar path.
    pub path: PathBuf,
    /// Exact observed provider version, when available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_version: Option<String>,
    /// Stable target result.
    pub state: HookTargetState,
    /// Planned or completed sidecar action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<HookSidecarAction>,
    /// Number of ready portable hooks in the desired native projection.
    pub projected_hooks: usize,
    /// Whether no mutation was attempted.
    pub dry_run: bool,
    /// Actionable explanation.
    pub diagnostic: String,
    /// Non-fatal conditions of the applied write, such as a native file
    /// written without its destination lock. Omitted from JSON when empty;
    /// they never change `state`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

const NO_SELECTED_PORTABLE_HOOKS: &str =
    "no selected portable hooks; prior owned entries are removed";
const PROVIDER_VERSION_TIMEOUT: Duration = Duration::from_secs(5);
// Version probes usually exit within a few milliseconds; a short poll keeps
// the wait from adding a fixed latency floor to every probed `status`.
const PROVIDER_VERSION_POLL_INTERVAL: Duration = Duration::from_millis(1);
const MAX_PROVIDER_VERSION_OUTPUT: u64 = 64 * 1024;

/// Distinct provider hook states required by #501.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookTargetState {
    /// Exact desired sidecar already exists.
    Ready,
    /// Dry-run operation is ready to apply.
    Planned,
    /// Provider hooks are disabled by user or managed configuration.
    Disabled,
    /// Codex admits managed hooks only.
    ManagedOnly,
    /// Provider executable is absent.
    RuntimeMissing,
    /// Provider version differs from the executable fixture baseline.
    UnverifiedVersion,
    /// Required hook trust, tool readiness, or adapter semantics are unavailable.
    Blocked,
    /// Native content or ownership state conflicts with Dalo's exact prior entry.
    Conflict,
}

impl fmt::Display for HookTargetState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Ready => "ready",
            Self::Planned => "planned",
            Self::Disabled => "disabled",
            Self::ManagedOnly => "managed_only",
            Self::RuntimeMissing => "runtime_missing",
            Self::UnverifiedVersion => "unverified_version",
            Self::Blocked => "blocked",
            Self::Conflict => "conflict",
        })
    }
}

#[derive(Debug, Clone)]
struct ProviderFacts {
    target: String,
    provider: HookProvider,
    sidecar: PathBuf,
    version: Option<String>,
    /// Why the version probe could not run in this process, as opposed to a
    /// provider that ran and reported no usable version.
    version_probe_failure: Option<String>,
    runtime_available: bool,
    hooks_enabled: bool,
    plugin_hooks_allowed: bool,
}

/// Reconcile selected plugin hooks independently for every linked native target.
///
/// A project store has no native hook targets and returns an empty list
/// without reading provider configuration.
pub fn reconcile(
    paths: &StorePaths,
    state: &StateFile,
    selected_plugins: &[String],
    dry_run: bool,
) -> DaloResult<Vec<HookTargetReport>> {
    let hooks = crate::hook::list(paths)?.hooks;
    reconcile_with_loaded_hooks(paths, state, selected_plugins, &hooks, dry_run)
}

/// Reconcile native hook sidecars from a hook report already built by the
/// command's shared plugin inventory pass.
///
/// Like [`reconcile`], this returns no targets for a project store.
pub fn reconcile_with_hooks(
    paths: &StorePaths,
    state: &StateFile,
    selected_plugins: &[String],
    hooks: &[HookStatusReport],
    dry_run: bool,
) -> DaloResult<Vec<HookTargetReport>> {
    reconcile_with_loaded_hooks(paths, state, selected_plugins, hooks, dry_run)
}

fn reconcile_with_loaded_hooks(
    paths: &StorePaths,
    state: &StateFile,
    selected_plugins: &[String],
    hooks: &[HookStatusReport],
    dry_run: bool,
) -> DaloResult<Vec<HookTargetReport>> {
    // Native hook sidecars are HOME-level provider files that only the global
    // store reconciles. A project store must neither read them nor fail on
    // entries that another store owns, so it has no hook targets.
    if crate::project::is_project_store(&paths.root) {
        return Ok(Vec::new());
    }
    let mut reports = Vec::new();
    let mut active_sidecars = Vec::new();
    let mut resolved_executable: Option<Result<PathBuf, String>> = None;
    let hook_targets = state
        .targets
        .iter()
        .filter(|target| matches!(target.provider_id(), "codex" | "claude" | "antigravity"))
        .map(|target| {
            let selected = if target.enabled {
                hooks
                    .iter()
                    .filter(|status| {
                        selected_plugins.iter().any(|plugin| {
                            status
                                .hook
                                .source_ref
                                .starts_with(&format!("{plugin}#hook:"))
                        })
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let needs_runtime_probe = target.enabled
                && selected
                    .iter()
                    .any(|status| status.state == HookTrustState::Ready);
            (target, selected, needs_runtime_probe)
        })
        .collect::<Vec<_>>();
    // Learn which provider CLIs the loop below would ask for `--version`, then
    // run those probes at the same time instead of one after another. Errors
    // are ignored here; the loop reports them in target order.
    let mut versions = ProviderVersions::planning();
    for (target, _, needs_runtime_probe) in &hook_targets {
        let _ = provider_facts(target, *needs_runtime_probe, &mut versions);
    }
    versions.probe_planned();
    for (target, selected, needs_runtime_probe) in hook_targets {
        let facts = provider_facts(target, needs_runtime_probe, &mut versions)?;
        active_sidecars.push(facts.sidecar.clone());
        if !target.enabled {
            continue;
        }
        let executable = if needs_runtime_probe && facts.hooks_enabled && facts.plugin_hooks_allowed
        {
            resolved_executable
                .get_or_insert_with(|| {
                    crate::autosync::resolve_stable_executable("hook sidecars")
                        .map_err(|error| error.to_string())
                })
                .as_deref()
                .map_err(String::as_str)
        } else {
            Ok(Path::new("dalo"))
        };
        reports.push(reconcile_target_resolved(
            paths, &facts, executable, &selected, dry_run,
        ));
    }
    for (provider, sidecar) in hook_sidecar::owned_sidecars(paths)? {
        if !sidecar.is_absolute()
            || active_sidecars
                .iter()
                .any(|active| hook_sidecar::same_sidecar(active, &sidecar))
        {
            continue;
        }
        let facts = ProviderFacts {
            target: match provider {
                HookProvider::Codex => "codex",
                HookProvider::Claude => "claude",
                HookProvider::Antigravity => "antigravity",
            }
            .to_owned(),
            provider,
            sidecar,
            version: None,
            version_probe_failure: None,
            runtime_available: false,
            hooks_enabled: true,
            plugin_hooks_allowed: true,
        };
        let mut warnings = Vec::new();
        let result =
            remove_owned_projection(paths, &facts, Path::new("dalo"), dry_run, &mut warnings);
        let mut target = match result {
            Ok(action) => report(
                &facts,
                if dry_run && action != HookSidecarAction::Noop {
                    HookTargetState::Planned
                } else {
                    HookTargetState::Ready
                },
                Some(action),
                0,
                dry_run,
                "stale owned hook entries removed",
            ),
            Err(error) => report(&facts, HookTargetState::Conflict, None, 0, dry_run, &error),
        };
        target.warnings = warnings;
        reports.push(target);
    }
    reports.sort_by(|left, right| left.target.cmp(&right.target));
    Ok(reports)
}

#[cfg(test)]
fn reconcile_target(
    paths: &StorePaths,
    facts: &ProviderFacts,
    executable: &Path,
    selected: &[HookStatusReport],
    dry_run: bool,
) -> HookTargetReport {
    reconcile_target_resolved(paths, facts, Ok(executable), selected, dry_run)
}

fn reconcile_target_resolved(
    paths: &StorePaths,
    facts: &ProviderFacts,
    executable: Result<&Path, &str>,
    selected: &[HookStatusReport],
    dry_run: bool,
) -> HookTargetReport {
    let mut warnings = Vec::new();
    let mut target =
        reconcile_target_with(paths, facts, executable, selected, dry_run, &mut warnings);
    target.warnings = warnings;
    target
}

/// [`reconcile_target_resolved`], collecting the warnings of the applied writes.
fn reconcile_target_with(
    paths: &StorePaths,
    facts: &ProviderFacts,
    executable: Result<&Path, &str>,
    selected: &[HookStatusReport],
    dry_run: bool,
    warnings: &mut Vec<String>,
) -> HookTargetReport {
    let fallback_exe = Path::new("dalo");
    let unavailable_required = selected.iter().find(|status| {
        status.hook.descriptor.requirement == HookRequirement::Required
            && status.state != HookTrustState::Ready
    });
    let ready = if facts.hooks_enabled && facts.plugin_hooks_allowed {
        selected
            .iter()
            .filter(|status| status.state == HookTrustState::Ready)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if ready.is_empty() {
        let empty = compile_native_projection(
            paths,
            facts.provider,
            facts.provider.baseline(),
            fallback_exe,
            &[],
        )
        .expect("empty baseline projection is always representable");
        let action = match reconcile_projection(paths, facts, &empty, dry_run, warnings) {
            Ok(action) => Some(action),
            Err(error) => {
                return report(facts, HookTargetState::Conflict, None, 0, dry_run, &error);
            }
        };
        if !facts.hooks_enabled {
            return report(
                facts,
                HookTargetState::Disabled,
                action,
                0,
                dry_run,
                "provider hooks are disabled; Dalo-owned entries are removed",
            );
        }
        if !facts.plugin_hooks_allowed {
            return report(
                facts,
                HookTargetState::ManagedOnly,
                action,
                0,
                dry_run,
                "provider policy admits managed hooks only; Dalo-owned entries are removed",
            );
        }
        if let Some(status) = unavailable_required {
            return report(
                facts,
                HookTargetState::Blocked,
                action,
                0,
                dry_run,
                &format!(
                    "required hook `{}`: {}",
                    status.hook.source_ref, status.diagnostic
                ),
            );
        }
        let state = if dry_run && action != Some(HookSidecarAction::Noop) {
            HookTargetState::Planned
        } else {
            HookTargetState::Ready
        };
        return report(
            facts,
            state,
            action,
            0,
            dry_run,
            if selected.is_empty() {
                NO_SELECTED_PORTABLE_HOOKS
            } else {
                "unavailable optional hooks are explicitly omitted"
            },
        );
    }
    let executable = match executable {
        Ok(executable) => executable,
        Err(reason) => {
            return report(facts, HookTargetState::Blocked, None, 0, dry_run, reason);
        }
    };
    if !facts.runtime_available {
        let action = match remove_owned_projection(paths, facts, fallback_exe, dry_run, warnings) {
            Ok(action) => Some(action),
            Err(error) => {
                return report(facts, HookTargetState::Conflict, None, 0, dry_run, &error);
            }
        };
        return report(
            facts,
            HookTargetState::RuntimeMissing,
            action,
            0,
            dry_run,
            "provider executable is absent from PATH",
        );
    }
    if facts.version.is_none()
        && let Some(failure) = &facts.version_probe_failure
    {
        // The probe never reached the provider, so nothing is known about its
        // version. Keep whatever Dalo projected before instead of removing
        // hooks the provider may still support, and say why.
        return report(
            facts,
            HookTargetState::UnverifiedVersion,
            None,
            0,
            dry_run,
            &format!(
                "provider version could not be probed ({failure}); existing Dalo-owned entries are kept"
            ),
        );
    }
    let Some(version) = facts.version.as_deref() else {
        let action = match remove_owned_projection(paths, facts, fallback_exe, dry_run, warnings) {
            Ok(action) => Some(action),
            Err(error) => {
                return report(facts, HookTargetState::Conflict, None, 0, dry_run, &error);
            }
        };
        return report(
            facts,
            HookTargetState::UnverifiedVersion,
            action,
            0,
            dry_run,
            "provider version could not be determined",
        );
    };
    let version_support = facts.provider.check_version(version);
    if version_support == ProviderVersionSupport::Unsupported {
        let action = match remove_owned_projection(paths, facts, fallback_exe, dry_run, warnings) {
            Ok(action) => Some(action),
            Err(error) => {
                return report(facts, HookTargetState::Conflict, None, 0, dry_run, &error);
            }
        };
        return report(
            facts,
            HookTargetState::UnverifiedVersion,
            action,
            0,
            dry_run,
            &format!(
                "provider version `{version}` is outside supported range for verified baseline `{}` (requires >= baseline within the same major version)",
                facts.provider.baseline()
            ),
        );
    }
    let projection =
        match compile_native_projection(paths, facts.provider, version, executable, &ready) {
            Ok(projection) => projection,
            Err(error) => {
                return report(
                    facts,
                    HookTargetState::Blocked,
                    None,
                    0,
                    dry_run,
                    &error.to_string(),
                );
            }
        };
    let action = match reconcile_projection(paths, facts, &projection, dry_run, warnings) {
        Ok(action) => Some(action),
        Err(error) => {
            return report(
                facts,
                HookTargetState::Conflict,
                None,
                ready.len(),
                dry_run,
                &error,
            );
        }
    };
    if let Some(status) = unavailable_required {
        return report(
            facts,
            HookTargetState::Blocked,
            action,
            ready.len(),
            dry_run,
            &format!(
                "required hook `{}`: {}",
                status.hook.source_ref, status.diagnostic
            ),
        );
    }
    let omitted_optional = selected.iter().any(|status| {
        status.hook.descriptor.requirement == HookRequirement::Optional
            && status.state != HookTrustState::Ready
            && status.hook.descriptor.fallback == Some(HookFallback::Omit)
    });
    let base_diagnostic = if omitted_optional {
        "ready hooks projected; unavailable optional hooks explicitly omitted"
    } else {
        "native hook sidecar matches the approved portable projection"
    };
    let diagnostic = if version_support == ProviderVersionSupport::CompatibleNewer {
        format!(
            "{base_diagnostic} (provider version `{version}` is newer than verified baseline `{}`)",
            facts.provider.baseline()
        )
    } else {
        base_diagnostic.to_owned()
    };
    report(
        facts,
        if dry_run && action != Some(HookSidecarAction::Noop) {
            HookTargetState::Planned
        } else {
            HookTargetState::Ready
        },
        action,
        ready.len(),
        dry_run,
        &diagnostic,
    )
}

fn reconcile_projection(
    paths: &StorePaths,
    facts: &ProviderFacts,
    projection: &NativeHookProjection,
    dry_run: bool,
    warnings: &mut Vec<String>,
) -> Result<HookSidecarAction, String> {
    let plan = hook_sidecar::plan_sidecar(paths, facts.provider, &facts.sidecar, projection)
        .map_err(|error| error.to_string())?;
    let action = plan.action;
    let applied = hook_sidecar::apply_sidecar(paths, projection, plan, dry_run)
        .map_err(|error| error.to_string())?;
    warnings.extend(applied.lock_warning().map(str::to_owned));
    Ok(action)
}

fn remove_owned_projection(
    paths: &StorePaths,
    facts: &ProviderFacts,
    executable: &Path,
    dry_run: bool,
    warnings: &mut Vec<String>,
) -> Result<HookSidecarAction, String> {
    let empty = compile_native_projection(
        paths,
        facts.provider,
        facts.provider.baseline(),
        executable,
        &[],
    )
    .expect("empty baseline projection is always representable");
    reconcile_projection(paths, facts, &empty, dry_run, warnings)
}

fn report(
    facts: &ProviderFacts,
    state: HookTargetState,
    action: Option<HookSidecarAction>,
    projected_hooks: usize,
    dry_run: bool,
    diagnostic: &str,
) -> HookTargetReport {
    HookTargetReport {
        target: facts.target.to_owned(),
        path: facts.sidecar.clone(),
        provider_version: facts.version.clone(),
        state,
        action,
        projected_hooks,
        dry_run,
        diagnostic: diagnostic.to_owned(),
        warnings: Vec::new(),
    }
}

/// Whether an empty no-op report has no user-facing effect to describe.
pub(crate) fn is_human_output_inert(target: &HookTargetReport) -> bool {
    target.state == HookTargetState::Ready
        && target.action == Some(HookSidecarAction::Noop)
        && target.projected_hooks == 0
        && target.diagnostic == NO_SELECTED_PORTABLE_HOOKS
        && target.warnings.is_empty()
}

/// The text lines of a target's warnings, one `warning:` line each, for
/// the human `sync` report below the target's line. `status` plans only, so
/// its targets have none.
pub(crate) fn warning_lines(target: &HookTargetReport) -> impl Iterator<Item = String> + '_ {
    target
        .warnings
        .iter()
        .map(|warning| format!("warning: {}", crate::term::terminal_safe_text(warning)))
}

/// What one provider `--version` probe found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ProviderVersion {
    /// The provider executable is on `PATH`.
    available: bool,
    /// The version the provider reported.
    version: Option<String>,
    /// Why the probe could not run in this process (no capture file, no
    /// child process, unreadable output).
    local_failure: Option<String>,
}

impl ProviderVersion {
    /// Whether the probe produced a version, the only outcome that is never
    /// re-probed.
    fn has_version(&self) -> bool {
        self.available && self.version.is_some()
    }
}

/// Provider CLI version probes for one reconciliation.
///
/// A planning pass records which probes the targets need; [`probe_planned`]
/// then runs them concurrently. Each provider is probed once, plus once more
/// on its own when a concurrent probe produced no version.
///
/// [`probe_planned`]: ProviderVersions::probe_planned
#[derive(Debug, Default)]
struct ProviderVersions {
    planning: bool,
    planned: std::collections::BTreeMap<&'static str, (&'static str, &'static str)>,
    known: std::collections::BTreeMap<&'static str, ProviderVersion>,
}

impl ProviderVersions {
    fn planning() -> Self {
        Self {
            planning: true,
            ..Self::default()
        }
    }

    fn get(
        &mut self,
        provider: &'static str,
        program: &'static str,
        prefix: &'static str,
    ) -> ProviderVersion {
        if self.planning {
            self.planned.insert(provider, (program, prefix));
            return ProviderVersion::default();
        }
        self.known
            .entry(provider)
            .or_insert_with(|| provider_version(program, prefix))
            .clone()
    }

    fn probe_planned(&mut self) {
        // Probe serially when the open-file limit cannot hold every probe at
        // once.
        let concurrent = self.planned.len() >= 2
            && crate::process::descriptor_bounded_concurrency(self.planned.len())
                >= self.planned.len();
        self.probe_planned_with(concurrent, provider_version);
    }

    /// Run the planned probes, concurrently when `concurrent`. A concurrent
    /// probe that produced no version, for whatever reason, runs again alone
    /// before its result is kept, so the outcome is that of a serial probe.
    fn probe_planned_with<P>(&mut self, concurrent: bool, probe: P)
    where
        P: Fn(&'static str, &'static str) -> ProviderVersion + Sync,
    {
        self.planning = false;
        let planned = std::mem::take(&mut self.planned);
        if !concurrent || planned.len() < 2 {
            for (provider, (program, prefix)) in planned {
                self.known.insert(provider, probe(program, prefix));
            }
            return;
        }
        let probe = &probe;
        let probed = thread::scope(|scope| {
            // Start every probe before waiting for any of them.
            let mut handles = Vec::with_capacity(planned.len());
            for (provider, (program, prefix)) in &planned {
                let (program, prefix) = (*program, *prefix);
                handles.push((
                    *provider,
                    crate::process::spawn_scoped_worker(scope, move || probe(program, prefix)),
                ));
            }
            handles
                .into_iter()
                .map(|(provider, handle)| {
                    // A probe without a thread waits for the serial pass.
                    let version = handle
                        .map(|handle| {
                            handle
                                .join()
                                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                        })
                        .unwrap_or_default();
                    (provider, version)
                })
                .collect::<Vec<_>>()
        });
        for (provider, version) in probed {
            let version = if version.has_version() {
                version
            } else {
                let (program, prefix) = planned[provider];
                probe(program, prefix)
            };
            self.known.insert(provider, version);
        }
    }
}

fn provider_facts(
    target: &crate::store::TargetState,
    needs_runtime_probe: bool,
    versions: &mut ProviderVersions,
) -> DaloResult<ProviderFacts> {
    let root = target
        .configured_hook_root()
        .map(Path::to_path_buf)
        .or_else(|| crate::target::default_hook_root(target.provider_id()))
        .ok_or_else(|| DaloError::StateError {
            reason: "HOME is required to resolve native provider hook files".to_owned(),
        })?;
    let root = crate::store::comparable_path(&crate::store::absolute_path(&root)?);
    match target.provider_id() {
        "codex" => {
            let config = read_toml(&root.join("config.toml"));
            let hooks_enabled = config
                .as_ref()
                .and_then(|value| value.get("features"))
                .and_then(|value| value.get("hooks"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(true);
            let managed_only = config
                .as_ref()
                .and_then(|value| value.get("allow_managed_hooks_only"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            let probe = if needs_runtime_probe && hooks_enabled && !managed_only {
                versions.get("codex", "codex", "codex-cli ")
            } else {
                ProviderVersion::default()
            };
            Ok(ProviderFacts {
                target: target.id.clone(),
                provider: HookProvider::Codex,
                sidecar: root.join("hooks.json"),
                version: probe.version,
                version_probe_failure: probe.local_failure,
                runtime_available: probe.available,
                hooks_enabled,
                plugin_hooks_allowed: !managed_only,
            })
        }
        "claude" => {
            let settings = read_json(&root.join("settings.json"));
            let hooks_enabled = settings
                .as_ref()
                .and_then(|value| value.get("disableAllHooks"))
                .and_then(serde_json::Value::as_bool)
                != Some(true);
            let probe = if needs_runtime_probe && hooks_enabled {
                versions.get("claude", "claude", "")
            } else {
                ProviderVersion::default()
            };
            Ok(ProviderFacts {
                target: target.id.clone(),
                provider: HookProvider::Claude,
                sidecar: root.join("settings.json"),
                version: probe.version,
                version_probe_failure: probe.local_failure,
                runtime_available: probe.available,
                hooks_enabled,
                plugin_hooks_allowed: true,
            })
        }
        "antigravity" => {
            let probe = if needs_runtime_probe {
                versions.get("antigravity", "agy", "agy ")
            } else {
                ProviderVersion::default()
            };
            Ok(ProviderFacts {
                target: target.id.clone(),
                provider: HookProvider::Antigravity,
                sidecar: root.join("hooks.json"),
                version: probe.version,
                version_probe_failure: probe.local_failure,
                runtime_available: probe.available,
                hooks_enabled: true,
                plugin_hooks_allowed: true,
            })
        }
        _ => unreachable!("caller filters native hook targets"),
    }
}

fn provider_version(program: &str, prefix: &str) -> ProviderVersion {
    if !executable_on_path(program) {
        return ProviderVersion::default();
    }
    match probe_provider_version(program, prefix, PROVIDER_VERSION_TIMEOUT) {
        Ok(version) => ProviderVersion {
            available: true,
            version,
            local_failure: None,
        },
        Err(failure) => ProviderVersion {
            available: true,
            version: None,
            local_failure: Some(failure),
        },
    }
}

/// Ask a provider CLI for its version.
///
/// `Ok(None)` means the provider ran but gave no usable version (it failed,
/// hung, or printed something else). `Err` means the probe could not run in
/// this process, so nothing was learned about the provider.
fn probe_provider_version(
    program: &str,
    prefix: &str,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let local = |step: &str, error: std::io::Error| format!("{step}: {error}");
    let stdout = NamedTempFile::new().map_err(|error| local("capture file", error))?;
    let stderr = NamedTempFile::new().map_err(|error| local("capture file", error))?;
    let mut command = Command::new(program);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            stdout
                .reopen()
                .map_err(|error| local("capture file", error))?,
        ))
        .stderr(Stdio::from(
            stderr
                .reopen()
                .map_err(|error| local("capture file", error))?,
        ));
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| local(&format!("cannot start `{program}`"), error))?;
    drop(command);
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(error) => {
                terminate_provider_process(&mut child);
                return Err(local(&format!("cannot wait for `{program}`"), error));
            }
        }

        let elapsed = start.elapsed();
        if elapsed >= timeout {
            terminate_provider_process(&mut child);
            return Ok(None);
        }
        thread::sleep(PROVIDER_VERSION_POLL_INTERVAL.min(timeout - elapsed));
    };
    terminate_provider_descendants(&child);
    if !status.success() {
        return Ok(None);
    }
    let output = |file| read_provider_output(file).map_err(|error| local("read output", error));
    let stdout = output(&stdout)?;
    let bytes = if stdout.is_empty() {
        output(&stderr)?
    } else {
        stdout
    };
    let Ok(output) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    Ok(output
        .trim()
        .strip_prefix(prefix)
        .unwrap_or(output.trim())
        .split_whitespace()
        .next()
        .map(str::to_owned))
}

fn read_provider_output(file: &NamedTempFile) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    file.reopen()?
        .take(MAX_PROVIDER_VERSION_OUTPUT)
        .read_to_end(&mut output)?;
    Ok(output)
}

fn terminate_provider_process(child: &mut Child) {
    terminate_provider_descendants(child);
    let _ = child.kill();
    let _ = child.wait();
}

fn terminate_provider_descendants(child: &Child) {
    #[cfg(unix)]
    {
        let _ = kill_process_group(Pid::from_child(child), Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = child;
}

fn executable_on_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|directory| fs_metadata_file(&directory.join(program)))
    })
}

fn fs_metadata_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn read_toml(path: &Path) -> Option<toml::Value> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|content| toml::from_str(&content).ok())
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    std::fs::read(path)
        .ok()
        .and_then(|content| serde_json::from_slice(&content).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::{
        HookBlockingScope, HookDescriptorV1, HookEffect, HookErrorVisibility, HookFailurePolicy,
        HookMatcherV1, HookPhase, HookRetryPolicy, HookSubject,
    };
    use crate::plugin::{HookRecord, ToolAvailability, ToolCwd, ToolRecord, ToolRuntime};
    use crate::source::{SourceManagement, SourceProvenance};
    use crate::tool::ToolState;

    #[cfg(unix)]
    fn write_executable(directory: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;

        let path = directory.join(name);
        std::fs::write(&path, body).expect("provider fixture should be written");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .expect("provider fixture should be executable");
        path
    }

    fn fixture() -> (tempfile::TempDir, StorePaths) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("store");
        crate::store::init_store(root.clone(), false).unwrap();
        (temp, StorePaths::new(root))
    }

    fn facts(sidecar: PathBuf, runtime_available: bool, version: Option<&str>) -> ProviderFacts {
        ProviderFacts {
            target: "codex".to_owned(),
            provider: HookProvider::Codex,
            sidecar,
            version: version.map(str::to_owned),
            version_probe_failure: None,
            runtime_available,
            hooks_enabled: true,
            plugin_hooks_allowed: true,
        }
    }

    fn status(state: HookTrustState) -> HookStatusReport {
        HookStatusReport {
            hook: HookRecord {
                source_ref: "local:policy#hook:protect-shell".to_owned(),
                descriptor: HookDescriptorV1 {
                    schema_version: 1,
                    id: "protect-shell".to_owned(),
                    tool: "check".to_owned(),
                    subject: HookSubject::ToolCall,
                    phase: HookPhase::Before,
                    effect: HookEffect::AllowDeny,
                    requirement: HookRequirement::Required,
                    timeout_ms: 2_000,
                    failure_policy: HookFailurePolicy::FailClosed,
                    retry: HookRetryPolicy::Never,
                    error_visibility: HookErrorVisibility::ModelAndUser,
                    matcher: HookMatcherV1 {
                        tool_names: vec!["Bash".to_owned()],
                    },
                    bindings: Vec::new(),
                    blocking_scope: HookBlockingScope::MatchedEvent,
                    fallback: None,
                },
                tool_source_ref: "local:policy#tool:check".to_owned(),
                tool_contract_hash: "11".repeat(32),
                contract_hash: "22".repeat(32),
            },
            plugin_package_hash: "33".repeat(32),
            source_provenance: SourceProvenance {
                management: SourceManagement::Direct,
                declared_by: None,
                origin_url: None,
                requested_ref: None,
                resolved_commit: None,
                checkout_commit: None,
            },
            approval_value: "approved".to_owned(),
            tool_state: ToolState::Ready,
            tool: ToolRecord {
                schema_version: 1,
                id: "check".to_owned(),
                source_ref: "local:policy#tool:check".to_owned(),
                entry: "bin/check".to_owned(),
                runtime: ToolRuntime::Executable,
                runtime_version: None,
                platforms: Vec::new(),
                inputs: Vec::new(),
                argv: Vec::new(),
                cwd: ToolCwd::ToolRoot,
                env: Vec::new(),
                capabilities: Vec::new(),
                availability: ToolAvailability::Required,
                files: Vec::new(),
                contract_hash: "11".repeat(32),
            },
            state,
            diagnostic: "fixture hook status".to_owned(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn provider_versions_should_probe_each_planned_provider_once() {
        let absent = ProviderVersion::default();
        let mut versions = ProviderVersions::planning();
        // Planning records the request without running anything.
        assert_eq!(
            versions.get("codex", "dalo-test-missing-codex", "codex-cli "),
            absent
        );
        assert_eq!(
            versions.get("claude", "dalo-test-missing-claude", ""),
            absent
        );
        assert_eq!(
            versions.get("codex", "dalo-test-missing-codex", "codex-cli "),
            absent
        );
        assert!(versions.known.is_empty());
        assert_eq!(versions.planned.len(), 2);

        versions.probe_planned();

        assert!(versions.planned.is_empty());
        assert_eq!(versions.known.len(), 2);
        assert_eq!(
            versions.get("codex", "dalo-test-missing-codex", "codex-cli "),
            absent
        );
        assert_eq!(
            versions.get("claude", "dalo-test-missing-claude", ""),
            absent
        );
        // An unplanned provider is still probed lazily after planning ends.
        assert_eq!(
            versions.get("antigravity", "dalo-test-missing-agy", "agy "),
            absent
        );
        assert_eq!(versions.known.len(), 3);
    }

    fn planned_versions() -> ProviderVersions {
        let mut versions = ProviderVersions::planning();
        versions.get("codex", "codex", "codex-cli ");
        versions.get("claude", "claude", "");
        versions.get("antigravity", "agy", "agy ");
        versions
    }

    fn found(version: &str) -> ProviderVersion {
        ProviderVersion {
            available: true,
            version: Some(version.to_owned()),
            local_failure: None,
        }
    }

    #[test]
    fn concurrent_provider_probes_should_retry_every_failure_alone() {
        use std::sync::Mutex;
        let attempts = Mutex::new(Vec::<&str>::new());
        let mut versions = planned_versions();
        versions.probe_planned_with(true, |program, _| {
            let attempt = {
                let mut attempts = attempts.lock().unwrap();
                attempts.push(program);
                attempts.iter().filter(|seen| **seen == program).count()
            };
            match (program, attempt) {
                // Could not start while the other probes held descriptors.
                ("codex", 1) => ProviderVersion {
                    available: true,
                    version: None,
                    local_failure: Some("cannot start `codex`: Too many open files".to_owned()),
                },
                // Ran, but answered nothing while competing for resources.
                ("claude", 1) => ProviderVersion {
                    available: true,
                    version: None,
                    local_failure: None,
                },
                ("codex", _) => found("0.147.0"),
                ("claude", _) => found("2.1.0"),
                _ => found("1.0.0"),
            }
        });

        assert_eq!(versions.known["codex"], found("0.147.0"));
        assert_eq!(versions.known["claude"], found("2.1.0"));
        assert_eq!(versions.known["antigravity"], found("1.0.0"));
        let attempts = attempts.into_inner().unwrap();
        let count = |program| attempts.iter().filter(|seen| **seen == program).count();
        assert_eq!((count("codex"), count("claude"), count("agy")), (2, 2, 1));
    }

    #[test]
    fn serial_provider_probes_should_run_once_each() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = AtomicUsize::new(0);
        let mut versions = planned_versions();
        versions.probe_planned_with(false, |_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            ProviderVersion::default()
        });
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(
            versions
                .known
                .values()
                .all(|version| !version.has_version())
        );
    }

    #[test]
    fn provider_probes_should_run_on_this_thread_when_no_worker_can_start() {
        let caller = thread::current().id();
        let threads = std::sync::Mutex::new(Vec::new());
        let mut versions = planned_versions();
        crate::process::with_worker_threads_refused(|| {
            versions.probe_planned_with(true, |program, _| {
                threads.lock().unwrap().push(thread::current().id());
                found(program)
            });
        });
        assert_eq!(versions.known["codex"], found("codex"));
        assert_eq!(versions.known["claude"], found("claude"));
        assert_eq!(versions.known["antigravity"], found("agy"));
        let threads = threads.into_inner().unwrap();
        assert_eq!(threads.len(), 3);
        assert!(threads.iter().all(|thread| *thread == caller));
    }

    #[cfg(unix)]
    #[test]
    fn provider_version_probe_should_report_a_start_failure_as_local() {
        let temporary = tempfile::tempdir().expect("tempdir should be created");
        // The interpreter does not exist, so the process never starts.
        let provider = write_executable(
            temporary.path(),
            "provider",
            "#!/dalo-test-missing-interpreter\n",
        );
        let failure = probe_provider_version(
            provider.to_str().expect("provider path should be UTF-8"),
            "",
            PROVIDER_VERSION_TIMEOUT,
        )
        .expect_err("a provider that cannot start is a local probe failure");
        assert!(failure.starts_with("cannot start `"), "{failure}");

        // A provider that runs and fails answered; it is not a local failure.
        let failing = write_executable(temporary.path(), "failing", "#!/bin/sh\nexit 3\n");
        assert_eq!(
            probe_provider_version(
                failing.to_str().expect("provider path should be UTF-8"),
                "",
                PROVIDER_VERSION_TIMEOUT,
            ),
            Ok(None)
        );
    }

    #[test]
    fn a_local_probe_failure_should_keep_the_existing_projection() {
        let (temp, paths) = fixture();
        let executable = std::env::current_exe().unwrap();
        let ready = status(HookTrustState::Ready);
        let sidecar = temp.path().join("codex/hooks.json");
        let verified = facts(sidecar.clone(), true, Some(HookProvider::Codex.baseline()));
        let created = reconcile_target(
            &paths,
            &verified,
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(created.action, Some(HookSidecarAction::Create));
        let projected = std::fs::read(&sidecar).expect("projection should be written");

        let mut unprobed = facts(sidecar.clone(), true, None);
        unprobed.version_probe_failure =
            Some("cannot start `codex`: Too many open files (os error 24)".to_owned());
        for dry_run in [true, false] {
            let report = reconcile_target(
                &paths,
                &unprobed,
                &executable,
                std::slice::from_ref(&ready),
                dry_run,
            );
            assert_eq!(report.state, HookTargetState::UnverifiedVersion);
            assert_eq!(report.action, None, "{report:?}");
            assert!(
                report.diagnostic.contains("Too many open files")
                    && report.diagnostic.contains("are kept"),
                "{report:?}"
            );
            assert_eq!(
                std::fs::read(&sidecar).expect("projection should remain"),
                projected
            );
        }

        // A provider that answered without a version still loses its entries.
        let unanswered = reconcile_target(
            &paths,
            &facts(sidecar.clone(), true, None),
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(unanswered.state, HookTargetState::UnverifiedVersion);
        assert!(
            matches!(
                unanswered.action,
                Some(HookSidecarAction::Update | HookSidecarAction::Remove)
            ),
            "{unanswered:?}"
        );
        assert_ne!(std::fs::read(&sidecar).unwrap_or_default(), projected);
    }

    #[test]
    fn provider_version_probe_should_parse_prefixed_stdout() {
        let temporary = tempfile::tempdir().expect("tempdir should be created");
        let provider = write_executable(
            temporary.path(),
            "provider",
            "#!/bin/sh\nprintf 'codex-cli 0.147.0\\n'\n",
        );

        assert_eq!(
            probe_provider_version(
                provider.to_str().expect("provider path should be UTF-8"),
                "codex-cli ",
                PROVIDER_VERSION_TIMEOUT,
            ),
            Ok(Some("0.147.0".to_owned()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn provider_version_probe_should_timeout_a_hung_process() {
        let temporary = tempfile::tempdir().expect("tempdir should be created");
        let provider = write_executable(
            temporary.path(),
            "provider",
            "#!/bin/sh\nwhile :; do :; done\n",
        );
        let started = Instant::now();

        assert_eq!(
            probe_provider_version(
                provider.to_str().expect("provider path should be UTF-8"),
                "",
                Duration::from_millis(500),
            ),
            Ok(None)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn terminate_provider_process_should_stop_helper_processes() {
        let temporary = tempfile::tempdir().expect("tempdir should be created");
        let activity = temporary.path().join("activity");
        let provider = write_executable(
            temporary.path(),
            "provider",
            &format!(
                "#!/bin/sh\nwhile :; do printf . >> {activity}; /bin/sleep 0.01; done &\nwait\n",
                activity = crate::error::shell_quote_path(&activity)
            ),
        );
        let mut command = Command::new(&provider);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = command.spawn().expect("provider fixture should start");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !activity.metadata().is_ok_and(|metadata| metadata.len() > 0) {
            if Instant::now() >= deadline {
                terminate_provider_process(&mut child);
                panic!("helper should record activity before the test deadline");
            }
            thread::sleep(Duration::from_millis(10));
        }

        terminate_provider_process(&mut child);
        let activity_after_timeout =
            std::fs::read(&activity).expect("helper should record activity before timeout");
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            std::fs::read(&activity).expect("activity should remain readable"),
            activity_after_timeout,
            "timeout should terminate provider helper processes"
        );
    }

    #[test]
    fn reconcile_target_reports_runtime_unverified_and_blocked_states() {
        let (temp, paths) = fixture();
        let executable = std::env::current_exe().unwrap();
        let ready = status(HookTrustState::Ready);

        let runtime_missing = reconcile_target(
            &paths,
            &facts(temp.path().join("runtime-missing/hooks.json"), false, None),
            &executable,
            std::slice::from_ref(&ready),
            true,
        );
        assert_eq!(runtime_missing.state, HookTargetState::RuntimeMissing);
        assert_eq!(runtime_missing.action, Some(HookSidecarAction::Noop));

        let unverified = reconcile_target(
            &paths,
            &facts(
                temp.path().join("unverified/hooks.json"),
                true,
                Some("0.148.0"),
            ),
            &executable,
            std::slice::from_ref(&ready),
            true,
        );
        assert_eq!(unverified.state, HookTargetState::UnverifiedVersion);
        assert_eq!(unverified.action, Some(HookSidecarAction::Noop));

        let blocked = reconcile_target(
            &paths,
            &facts(
                temp.path().join("blocked/hooks.json"),
                true,
                Some(HookProvider::Codex.baseline()),
            ),
            &executable,
            &[status(HookTrustState::PendingApproval)],
            true,
        );
        assert_eq!(blocked.state, HookTargetState::Blocked);
        assert_eq!(blocked.action, Some(HookSidecarAction::Noop));
        assert_eq!(blocked.projected_hooks, 0);
    }

    #[test]
    fn an_unlocked_write_stays_ready_and_reports_one_warning_in_json_and_text() {
        let (temp, paths) = fixture();
        let executable = std::env::current_exe().unwrap();
        let ready = status(HookTrustState::Ready);
        let sidecar = temp.path().join("codex/hooks.json");
        let facts = facts(sidecar.clone(), true, Some(HookProvider::Codex.baseline()));
        let _forced = crate::destination_lock::force_lock_error(rustix::io::Errno::OPNOTSUPP);

        let report = reconcile_target(
            &paths,
            &facts,
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(report.state, HookTargetState::Ready, "{report:?}");
        assert_eq!(report.action, Some(HookSidecarAction::Create));
        assert!(sidecar.is_file());
        assert_eq!(report.warnings.len(), 1, "{report:?}");
        let path = sidecar.display().to_string();
        assert!(report.warnings[0].contains(&path), "{report:?}");
        assert!(!is_human_output_inert(&report));

        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["state"], "ready");
        assert_eq!(json["warnings"].as_array().unwrap().len(), 1);
        assert!(json["warnings"][0].as_str().unwrap().contains(&path));
        let lines = warning_lines(&report).collect::<Vec<_>>();
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("warning: native settings file `"),
            "{lines:?}"
        );
        assert!(lines[0].contains(&path), "{lines:?}");

        // A no-op writes nothing, so it has no warning and no JSON field.
        let noop = reconcile_target(
            &paths,
            &facts,
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(noop.action, Some(HookSidecarAction::Noop));
        assert!(noop.warnings.is_empty());
        assert!(
            serde_json::to_value(&noop)
                .unwrap()
                .get("warnings")
                .is_none()
        );
    }

    #[test]
    fn reconcile_target_reports_conflict_without_changing_foreign_or_tampered_sidecars() {
        let (temp, paths) = fixture();
        let executable = std::env::current_exe().unwrap();
        let ready = status(HookTrustState::Ready);

        let foreign_sidecar = temp.path().join("foreign/hooks.json");
        std::fs::create_dir_all(foreign_sidecar.parent().unwrap()).unwrap();
        let foreign = br#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"dalo hook dispatch --projection foreign"}]}]}}"#;
        std::fs::write(&foreign_sidecar, foreign).unwrap();
        let foreign_report = reconcile_target(
            &paths,
            &facts(
                foreign_sidecar.clone(),
                true,
                Some(HookProvider::Codex.baseline()),
            ),
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(foreign_report.state, HookTargetState::Conflict);
        assert_eq!(std::fs::read(&foreign_sidecar).unwrap(), foreign);

        let tampered_sidecar = temp.path().join("tampered/hooks.json");
        let projection = compile_native_projection(
            &paths,
            HookProvider::Codex,
            HookProvider::Codex.baseline(),
            &executable,
            std::slice::from_ref(&ready),
        )
        .unwrap();
        let plan =
            hook_sidecar::plan_sidecar(&paths, HookProvider::Codex, &tampered_sidecar, &projection)
                .unwrap();
        hook_sidecar::apply_sidecar(&paths, &projection, plan, false).unwrap();
        let tampered = String::from_utf8(std::fs::read(&tampered_sidecar).unwrap())
            .unwrap()
            .replace("^(?:Bash)$", "^(?:foreign)$");
        std::fs::write(&tampered_sidecar, &tampered).unwrap();

        let tampered_report = reconcile_target(
            &paths,
            &facts(
                tampered_sidecar.clone(),
                true,
                Some(HookProvider::Codex.baseline()),
            ),
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(tampered_report.state, HookTargetState::Conflict);
        assert_eq!(
            std::fs::read(&tampered_sidecar).unwrap(),
            tampered.as_bytes()
        );
    }

    #[test]
    fn reconcile_target_accepts_newer_same_major_version_with_note() {
        let (temp, paths) = fixture();
        let executable = std::env::current_exe().unwrap();
        let ready = status(HookTrustState::Ready);
        let sidecar = temp.path().join("codex/hooks.json");

        let newer = reconcile_target(
            &paths,
            &facts(sidecar.clone(), true, Some("0.176.1")),
            &executable,
            std::slice::from_ref(&ready),
            false,
        );
        assert_eq!(newer.state, HookTargetState::Ready, "{newer:?}");
        assert_eq!(newer.action, Some(HookSidecarAction::Create));
        assert!(newer.diagnostic.contains("newer than verified baseline"));
        assert!(sidecar.is_file());

        let major_jump = reconcile_target(
            &paths,
            &facts(temp.path().join("major/hooks.json"), true, Some("1.0.0")),
            &executable,
            std::slice::from_ref(&ready),
            true,
        );
        assert_eq!(major_jump.state, HookTargetState::UnverifiedVersion);
    }
}
