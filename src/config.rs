//! User configuration schema and validation.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::source::{SourceConfig, SourceKind};

/// Current persisted config schema version (Dalo 2.0 declarative store model).
pub const CONFIG_VERSION: u32 = 3;

/// User-authored dalo configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserConfig {
    /// Persisted schema version.
    pub version: u32,
    /// User-level settings.
    pub settings: Settings,
    /// Configured sources in priority order.
    pub sources: Vec<SourceConfig>,
    /// Declaratively linked agent targets (canonical source of truth for
    /// target materialization in Dalo 2.0; mirrored into `state.toml`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<ConfiguredTarget>,
    /// Globally enabled instruction packs applied across all linked targets
    /// with a verified native global instruction file.
    #[serde(default, skip_serializing_if = "InstructionConfig::is_empty")]
    pub instructions: InstructionConfig,
    /// Direct user plugin selections.
    #[serde(default)]
    pub plugins: PluginConfig,
    /// Explicit local plugin policy decisions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_policy: Vec<PluginPolicy>,
    /// Declared skill selectors of the project this store belongs to, keyed by
    /// source ID. `Some` marks a project store, identified by its ownership
    /// receipt when the store is read; the selectors come from the adjacent
    /// `dalo-project.toml`. Never persisted.
    ///
    /// Project resolution ignores every plugin selection and delivers no
    /// catalog skill beyond these selectors and their required closure,
    /// whatever approvals or source trust exist in that store.
    #[serde(skip)]
    pub project_selections: Option<BTreeMap<String, ProjectSelection>>,
}

fn default_true() -> bool {
    true
}

/// Declarative target entry persisted in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfiguredTarget {
    /// Logical target ID (for example `claude`, `codex`, `antigravity`, or a named instance).
    pub id: String,
    /// Target skill directory path.
    pub path: PathBuf,
    /// Underlying provider ID when `id` is a distinct named instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Pinned native configuration root for hook/plugin projections, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_root: Option<PathBuf>,
    /// Whether this target is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Declarative global instruction pack selections persisted in `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InstructionConfig {
    /// Sorted canonical `<source>:<pack>` references enabled globally across
    /// all linked targets with a verified native global instruction file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub global: Vec<String>,
    /// Optional versioned exceptions for global packs, keyed by canonical reference.
    #[serde(skip_serializing_if = "InstructionExclusions::is_empty")]
    pub exclusions: InstructionExclusions,
}

/// Versioned extension of config v3. Stores without exceptions keep their original shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstructionExclusions {
    /// Format version of this table.
    pub version: u32,
    /// Logical target IDs excluded per source-qualified instruction pack.
    pub packs: BTreeMap<String, BTreeSet<String>>,
}

impl Default for InstructionExclusions {
    fn default() -> Self {
        Self {
            version: 1,
            packs: BTreeMap::new(),
        }
    }
}

impl InstructionExclusions {
    fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    pub(crate) fn excludes(
        &self,
        canonical: &str,
        ids: &[String],
    ) -> crate::error::DaloResult<bool> {
        let Some(targets) = self.packs.get(canonical) else {
            return Ok(false);
        };
        let count = ids.iter().filter(|id| targets.contains(*id)).count();
        if count > 0 && count < ids.len() {
            return Err(crate::error::DaloError::InvalidArgument {
                reason: format!(
                    "{} share one instruction file for `{canonical}`. Specify {} together or give the agents separate files",
                    ids.join(", "),
                    ids.iter()
                        .map(|id| format!("--target {id}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            });
        }
        Ok(count > 0)
    }
}

impl InstructionConfig {
    /// Return whether no global instruction packs are declared.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.global.is_empty() && self.exclusions.is_empty()
    }

    pub(crate) fn is_global(&self, canonical: &str) -> bool {
        self.global.iter().any(|entry| {
            entry == canonical || canonical.strip_prefix("local:") == Some(entry.as_str())
        })
    }
}

/// One source's selectors and optional path root from a project declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSelection {
    /// Selectors exactly as written in the declaration.
    pub skills: Vec<String>,
    /// Explicit repository-relative root for path selectors.
    pub path: Option<String>,
}

/// Local plugin selection settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginConfig {
    /// Sorted set of canonical `<source-id>:<selector>` references.
    pub direct: Vec<String>,
}

/// Explicit user-local plugin policy decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginPolicy {
    /// Policy layer; version 2 accepts only `user_local`.
    pub layer: PluginPolicyLayer,
    /// Stable lower-kebab rule identity.
    pub rule_id: String,
    /// Canonical source-qualified plugin reference.
    pub plugin: String,
    /// Version 2 accepts only decline.
    pub decision: PluginPolicyDecision,
    /// Required human audit context.
    pub reason: String,
}

/// Supported plugin policy layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPolicyLayer {
    /// Policy authored in the local user config.
    UserLocal,
}

/// Supported plugin policy decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginPolicyDecision {
    /// Keep intent and origins visible but suppress plugin activation.
    Decline,
}

/// User-level settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Whether scheduled autosync is enabled.
    pub autosync: bool,
    /// Optional sync interval label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_interval: Option<String>,
}

impl UserConfig {
    /// Build the default config for a newly initialized store.
    #[must_use]
    pub fn default_for_store(store_root: &Path) -> Self {
        let local_path = store_root.join("local");

        Self {
            version: CONFIG_VERSION,
            settings: Settings {
                autosync: false,
                sync_interval: None,
            },
            sources: vec![SourceConfig {
                id: "local".to_owned(),
                kind: SourceKind::Local,
                path: local_path,
                subpath: None,
                priority: 0,
                namespace: None,
                enabled: true,
                trusted: true,
                url: None,
                branch: None,
                update_policy: None,
                selection: Vec::new(),
                declared_by: None,
                declared_ref: None,
            }],
            targets: Vec::new(),
            instructions: InstructionConfig::default(),
            plugins: PluginConfig::default(),
            plugin_policy: Vec::new(),
            project_selections: None,
        }
    }

    /// Whether this configuration was read from a project store.
    #[must_use]
    pub const fn is_project_store(&self) -> bool {
        self.project_selections.is_some()
    }
}
