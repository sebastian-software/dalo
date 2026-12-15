//! Registry package requests, locked artifacts, exact approval bindings, and `package.json` metadata contract.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::error::{DaloError, DaloResult};
use crate::inventory::is_valid_slot_name;
use crate::registry::config::{
    normalize_registry_url, validate_dist_tag, validate_member_relative_path, validate_package_name,
};
use crate::registry::provenance::{ProvenanceAssessment, ProvenanceVerificationReceipt};
use crate::registry::version::{SemVer, VersionConstraint};
use crate::registry::{DALO_PACKAGE_METADATA_SCHEMA_VERSION, FORBIDDEN_LIFECYCLE_SCRIPTS};
use crate::source::is_valid_source_id;

/// Kind of Dalo member delivered from a registry package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryMemberKind {
    /// Skill located at `skills/<directory>/SKILL.md` (pnpm-compatible one-level layout).
    Skill,
    /// Instruction pack located at package root `INSTRUCTIONS.md`.
    InstructionPack,
}

impl RegistryMemberKind {
    /// Stable serialized label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::InstructionPack => "instruction_pack",
        }
    }
}

/// Typed package request inside a registry source configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryPackageRequest {
    /// npm-compatible package name (`pkg` or `@scope/pkg`).
    pub package: String,
    /// SemVer constraint (such as `^1.2.0`, `>=1.0.0 <2.0.0`, or `=1.2.3`).
    pub constraint: String,
    /// Optional member names selected from this package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    /// Optional requester label (such as a skill ref) for constraint-conflict diagnostics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
}

impl RegistryPackageRequest {
    /// Validate package name, SemVer constraint, and optional member selectors.
    pub fn validate(&self) -> DaloResult<()> {
        validate_package_name(&self.package)?;
        let _: VersionConstraint = self.constraint.parse()?;
        let mut seen = BTreeSet::new();
        for member in &self.members {
            if !is_valid_slot_name(member) || !seen.insert(member.as_str()) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "invalid or duplicate member selector `{member}` in registry request for `{}`",
                        self.package
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Selected registry member bound to its source, owning package, and relative path.
///
/// User-facing references remain `<source_id>:<member_id>`, while the lock preserves
/// which package within the source owns each selected member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedRegistryMember {
    /// Dalo source ID.
    pub source_id: String,
    /// Owning npm package name within the source.
    pub package: String,
    /// Member kind (`skill` or `instruction_pack`).
    pub kind: RegistryMemberKind,
    /// Skill slot name / stable identity or instruction pack ID.
    pub member_id: String,
    /// Validated package-relative path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub relative_path: String,
}

impl SelectedRegistryMember {
    /// Canonical user-facing reference `<source_id>:<member_id>`.
    #[must_use]
    pub fn user_ref(&self) -> String {
        format!("{}:{}", self.source_id, self.member_id)
    }

    /// Validate all identity and path invariants.
    pub fn validate(&self) -> DaloResult<()> {
        if !is_valid_source_id(&self.source_id) {
            return Err(DaloError::InvalidSourceId {
                id: self.source_id.clone(),
                reason: crate::source::SOURCE_ID_REQUIREMENTS.to_owned(),
            });
        }
        validate_package_name(&self.package)?;
        if !is_valid_slot_name(&self.member_id) {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid registry member_id `{}`", self.member_id),
            });
        }
        validate_member_relative_path(self.kind, &self.relative_path)
    }
}

/// One discovered member recorded inside a locked registry package artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedRegistryMember {
    /// Member kind (`skill` or `instruction_pack`).
    pub kind: RegistryMemberKind,
    /// Skill slot name / stable identity or instruction pack ID.
    pub member_id: String,
    /// Validated package-relative path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub relative_path: String,
    /// Canonical content hash over the member files (`sha256:<hex>`).
    pub content_hash: String,
}

impl LockedRegistryMember {
    /// Validate member identity, layout path, and digest.
    pub fn validate(&self) -> DaloResult<()> {
        if !is_valid_slot_name(&self.member_id) {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid locked registry member_id `{}`", self.member_id),
            });
        }
        validate_member_relative_path(self.kind, &self.relative_path)?;
        validate_sha256_digest("content_hash", &self.content_hash)
    }
}

/// One exact locked package tarball artifact within a registry source.
///
/// Tarball artifacts carry exact SemVer version, registry URL, tarball URL, and
/// SRI integrity; they intentionally never carry a synthetic Git commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedRegistryPackage {
    /// Validated npm package name.
    pub package: String,
    /// Exact SemVer 2.0.0 version (never a moving range or dist-tag).
    pub version: String,
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Validated HTTPS tarball download URL without embedded credentials.
    pub tarball_url: String,
    /// Exact Subresource Integrity digest (for example `sha512-...`).
    pub integrity: String,
    /// Optional unpacked canonical package digest (`sha256:<hex>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_digest: Option<String>,
    /// Optional structured provenance and freshness assessment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ProvenanceAssessment>,
    /// Discovered members contained in this exact package artifact.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<LockedRegistryMember>,
}

impl LockedRegistryPackage {
    /// Validate exact version, normalized registry URL, tarball URL, integrity, and members.
    pub fn validate(&self) -> DaloResult<()> {
        validate_package_name(&self.package)?;
        let _: SemVer = self.version.parse()?;
        let normalized_registry = normalize_registry_url(&self.registry)?;
        if normalized_registry != self.registry {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "locked registry URL `{}` must be normalized as `{normalized_registry}`",
                    self.registry
                ),
            });
        }
        let normalized_tarball = normalize_registry_url(&self.tarball_url)?;
        if normalized_tarball != self.tarball_url {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "locked tarball URL `{}` must be normalized as `{normalized_tarball}`",
                    self.tarball_url
                ),
            });
        }
        validate_sri_integrity(&self.integrity)?;
        if let Some(content_digest) = &self.content_digest {
            validate_sha256_digest("content_digest", content_digest)?;
        }
        if let Some(provenance) = &self.provenance
            && let Some(trust_gen) = &provenance.trust_generation
        {
            trust_gen.validate()?;
        }
        let mut seen_members = BTreeSet::new();
        for member in &self.members {
            member.validate()?;
            if !seen_members.insert((member.kind, member.member_id.as_str())) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "duplicate {} `{}` inside locked package `{}@{}`",
                        member.kind.as_str(),
                        member.member_id,
                        self.package,
                        self.version
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Locked state for one registry source persisted in `source-lock.toml` (schema v4).
///
/// One registry source may contain multiple package artifacts, at most one active
/// version per package, and preserves package-to-skill identity for every selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrySourceLock {
    /// Configured Dalo source ID.
    pub source_id: String,
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Optional dist-tag channel used when resolving this source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Locked package artifacts (at most one active version per package name).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<LockedRegistryPackage>,
    /// Selected members bound to their owning package and relative path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<SelectedRegistryMember>,
}

impl RegistrySourceLock {
    /// Validate single-version-per-package, package membership, and duplicate-identity invariants.
    pub fn validate(&self) -> DaloResult<()> {
        if !is_valid_source_id(&self.source_id) {
            return Err(DaloError::InvalidSourceId {
                id: self.source_id.clone(),
                reason: crate::source::SOURCE_ID_REQUIREMENTS.to_owned(),
            });
        }
        let normalized = normalize_registry_url(&self.registry)?;
        if normalized != self.registry {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "source-lock registry URL `{}` must be normalized as `{normalized}`",
                    self.registry
                ),
            });
        }
        if let Some(channel) = &self.channel {
            validate_dist_tag(channel)?;
        }

        let mut packages_by_name = BTreeMap::new();
        let mut member_identities = BTreeMap::new();
        for package in &self.packages {
            package.validate()?;
            if package.registry != self.registry {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "locked package `{}` registry `{}` does not match source `{}` registry `{}`",
                        package.package, package.registry, self.source_id, self.registry
                    ),
                });
            }
            if packages_by_name
                .insert(package.package.as_str(), package)
                .is_some()
            {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "registry source `{}` locks multiple active versions for package `{}`; only one active version per package per source is allowed",
                        self.source_id, package.package
                    ),
                });
            }
            for member in &package.members {
                if let Some(other_pkg) = member_identities.insert(
                    (member.kind, member.member_id.as_str()),
                    package.package.as_str(),
                ) {
                    return Err(DaloError::InvalidArgument {
                        reason: format!(
                            "duplicate {} identity `{}:{}` across packages `{other_pkg}` and `{}` in source `{}`",
                            member.kind.as_str(),
                            self.source_id,
                            member.member_id,
                            package.package,
                            self.source_id
                        ),
                    });
                }
            }
        }

        let mut seen_selected = BTreeSet::new();
        for selected in &self.selected {
            selected.validate()?;
            if selected.source_id != self.source_id {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "selected registry member `{}` has source_id `{}` instead of `{}`",
                        selected.user_ref(),
                        selected.source_id,
                        self.source_id
                    ),
                });
            }
            let Some(package) = packages_by_name.get(selected.package.as_str()) else {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "selected registry member `{}` references unlocked package `{}`",
                        selected.user_ref(),
                        selected.package
                    ),
                });
            };
            if !package.members.is_empty()
                && !package.members.iter().any(|member| {
                    member.kind == selected.kind
                        && member.member_id == selected.member_id
                        && member.relative_path == selected.relative_path
                })
            {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "selected registry member `{}` at `{}` is not present in locked package `{}@{}`",
                        selected.user_ref(),
                        selected.relative_path,
                        package.package,
                        package.version
                    ),
                });
            }
            if !seen_selected.insert((selected.kind, selected.member_id.as_str())) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "duplicate selected {} identity `{}` in registry source `{}`",
                        selected.kind.as_str(),
                        selected.user_ref(),
                        self.source_id
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Compact registry source coordinate summary stored on `LockedSource` in `lock.toml` (schema v7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedRegistrySourceSummary {
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Exact locked package artifacts active in this source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<LockedRegistryArtifactRef>,
}

/// Compact package artifact reference inside `lock.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedRegistryArtifactRef {
    /// Validated npm package name.
    pub package: String,
    /// Exact SemVer 2.0.0 version.
    pub version: String,
    /// Exact SRI integrity digest.
    pub integrity: String,
}

/// Exact registry artifact and member coordinates stored on `LockedSkill` / `LockedInstructionPack` in `lock.toml` (schema v7).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedRegistryMemberRef {
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Owning npm package name.
    pub package: String,
    /// Exact SemVer 2.0.0 version.
    pub version: String,
    /// Exact SRI integrity digest.
    pub integrity: String,
    /// Member kind (`skill` or `instruction_pack`).
    pub member_kind: RegistryMemberKind,
    /// Selected member identity (`member_id`).
    pub member_id: String,
    /// Selected package-relative path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub member_path: String,
}

/// Exact approval binding tuple for one registry skill or instruction pack.
///
/// Content equality across versions does not transfer approval: all fields in
/// this binding must match identically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryApprovalBinding {
    /// Configured Dalo source ID.
    pub source_id: String,
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Exact npm package name.
    pub package: String,
    /// Exact SemVer 2.0.0 version.
    pub version: String,
    /// Exact SRI integrity digest of the tarball artifact.
    pub integrity: String,
    /// Selected member kind (`skill` or `instruction_pack`).
    pub member_kind: RegistryMemberKind,
    /// Selected member identity.
    pub member_id: String,
    /// Selected package-relative member path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub member_path: String,
}

impl RegistryApprovalBinding {
    /// User-facing reference `<source_id>:<member_id>`.
    #[must_use]
    pub fn user_ref(&self) -> String {
        format!("{}:{}", self.source_id, self.member_id)
    }

    /// Validate every field of the exact approval binding.
    pub fn validate(&self) -> DaloResult<()> {
        if !is_valid_source_id(&self.source_id) {
            return Err(DaloError::InvalidSourceId {
                id: self.source_id.clone(),
                reason: crate::source::SOURCE_ID_REQUIREMENTS.to_owned(),
            });
        }
        let normalized = normalize_registry_url(&self.registry)?;
        if normalized != self.registry {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "registry approval URL `{}` must be normalized as `{normalized}`",
                    self.registry
                ),
            });
        }
        validate_package_name(&self.package)?;
        let _: SemVer = self.version.parse()?;
        validate_sri_integrity(&self.integrity)?;
        if !is_valid_slot_name(&self.member_id) {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid registry approval member_id `{}`", self.member_id),
            });
        }
        validate_member_relative_path(self.member_kind, &self.member_path)
    }
}

/// Persisted exact approval record for one registry skill or instruction pack in `approvals.toml` (schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryApprovalRecord {
    /// Exact source, registry, package, version, integrity, and member binding.
    #[serde(flatten)]
    pub binding: RegistryApprovalBinding,
    /// Canonical SHA-256 digest of the publisher policy evaluated at approval time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_policy_digest: Option<String>,
    /// Durable provenance verification receipt captured when provenance was verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_receipt: Option<ProvenanceVerificationReceipt>,
    /// Unix timestamp recorded when Dalo granted this approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_at_unix: Option<u64>,
}

impl RegistryApprovalRecord {
    /// Return whether this record authorizes the exact `binding` tuple.
    ///
    /// Any difference in source ID, normalized registry URL, package name,
    /// exact version, integrity, member kind, member identity, or relative path
    /// returns `false`.
    #[must_use]
    pub fn matches_exact(&self, binding: &RegistryApprovalBinding) -> bool {
        self.binding == *binding
    }

    /// Validate the approval binding, optional policy digest, and optional verification receipt.
    pub fn validate(&self) -> DaloResult<()> {
        self.binding.validate()?;
        if let Some(policy_digest) = &self.publisher_policy_digest {
            validate_sha256_digest("publisher_policy_digest", policy_digest)?;
        }
        if let Some(receipt) = &self.verification_receipt {
            receipt.validate(self.binding.member_kind)?;
            if receipt.artifact_integrity != self.binding.integrity
                || receipt.member_identity != self.binding.user_ref()
                || receipt.member_path != self.binding.member_path
            {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "verification receipt does not match registry approval binding for `{}`",
                        self.binding.user_ref()
                    ),
                });
            }
            if let Some(policy_digest) = &self.publisher_policy_digest
                && receipt.publisher_policy_digest != *policy_digest
            {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "verification receipt policy digest does not match approval record for `{}`",
                        self.binding.user_ref()
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Optional versioned `package.json` `dalo` metadata block (ADR 0016, `schema_version = 1`).
///
/// A plain pnpm-compatible skills package (`skills/<directory>/SKILL.md`) needs
/// no `dalo` field at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaloPackageMetadata {
    /// Schema version of the `dalo` metadata object; currently only `1` is accepted.
    pub schema_version: u32,
    /// Optional explicit metadata for a root `INSTRUCTIONS.md` pack extension.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<DaloPackageInstructionsMetadata>,
    /// Optional explicit metadata annotations for one-level `skills/<dir>` entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<DaloPackageSkillEntry>,
}

/// Optional `package.json` `dalo.instructions` metadata for root `INSTRUCTIONS.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaloPackageInstructionsMetadata {
    /// Stable pack ID for the root `INSTRUCTIONS.md` file.
    pub id: String,
    /// Optional short description of the instruction pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Optional `package.json` `dalo.skills[]` entry referencing a one-level skill directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaloPackageSkillEntry {
    /// Package-relative path (`skills/<directory>`).
    pub path: String,
    /// Optional stable skill ID overriding the folder name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Validated `package.json` metadata relevant to Dalo registry artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedPackageManifest {
    /// Validated package name.
    pub name: String,
    /// Exact SemVer 2.0.0 package version.
    pub version: SemVer,
    /// Optional versioned `dalo` metadata extension (absent for plain skills packages).
    pub dalo: Option<DaloPackageMetadata>,
}

#[derive(Debug, Deserialize)]
struct RawPackageJson {
    name: String,
    version: String,
    #[serde(default)]
    scripts: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    dalo: Option<serde_json::Value>,
}

/// Parse and validate a `package.json` manifest for a registry skill/instruction package.
///
/// Enforces:
/// - valid package name and exact SemVer 2.0.0 version;
/// - unconditional rejection of `preinstall`, `install`, and `postinstall` scripts;
/// - optional `dalo` block (plain skills packages need none);
/// - fail-closed schema version and field validation when `dalo` is present.
pub fn parse_package_manifest(json_bytes: &[u8]) -> DaloResult<ValidatedPackageManifest> {
    let raw: RawPackageJson =
        serde_json::from_slice(json_bytes).map_err(|error| DaloError::InvalidArgument {
            reason: format!("invalid package.json: {error}"),
        })?;
    validate_package_name(&raw.name)?;
    let version: SemVer = raw.version.parse()?;

    for forbidden in FORBIDDEN_LIFECYCLE_SCRIPTS {
        if raw.scripts.contains_key(forbidden) {
            return Err(DaloError::CheckFailed {
                reason: format!(
                    "registry package `{}@{version}` defines forbidden lifecycle script `{forbidden}`; packages with install scripts are rejected",
                    raw.name
                ),
            });
        }
    }

    let dalo = match raw.dalo {
        None => None,
        Some(value) => {
            let schema_version = value
                .get("schema_version")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| DaloError::InvalidArgument {
                    reason: format!(
                        "package.json `dalo` metadata in `{}@{version}` must include integer `schema_version`",
                        raw.name
                    ),
                })?;
            if schema_version != u64::from(DALO_PACKAGE_METADATA_SCHEMA_VERSION) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "unsupported package.json `dalo.schema_version` {schema_version} in `{}@{version}`; supported version is {DALO_PACKAGE_METADATA_SCHEMA_VERSION}",
                        raw.name
                    ),
                });
            }
            let parsed: DaloPackageMetadata =
                serde_json::from_value(value).map_err(|error| DaloError::InvalidArgument {
                    reason: format!(
                        "invalid package.json `dalo` metadata in `{}@{version}`: {error}",
                        raw.name
                    ),
                })?;
            validate_dalo_package_metadata(&raw.name, &parsed)?;
            Some(parsed)
        }
    };

    Ok(ValidatedPackageManifest {
        name: raw.name,
        version,
        dalo,
    })
}

fn validate_dalo_package_metadata(package: &str, meta: &DaloPackageMetadata) -> DaloResult<()> {
    if let Some(instructions) = &meta.instructions
        && !is_valid_slot_name(&instructions.id)
    {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid `dalo.instructions.id` `{}` in package `{package}`",
                instructions.id
            ),
        });
    }
    let mut seen_paths = BTreeSet::new();
    let mut seen_ids = BTreeSet::new();
    for entry in &meta.skills {
        validate_member_relative_path(RegistryMemberKind::Skill, &entry.path)?;
        if !seen_paths.insert(entry.path.as_str()) {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "duplicate `dalo.skills` path `{}` in package `{package}`",
                    entry.path
                ),
            });
        }
        if let Some(id) = &entry.id {
            if !is_valid_slot_name(id) {
                return Err(DaloError::InvalidArgument {
                    reason: format!("invalid `dalo.skills` id `{id}` in package `{package}`"),
                });
            }
            if !seen_ids.insert(id.as_str()) {
                return Err(DaloError::InvalidArgument {
                    reason: format!("duplicate `dalo.skills` id `{id}` in package `{package}`"),
                });
            }
        }
    }
    Ok(())
}

/// Validate a Subresource Integrity digest (`sha512-...`, `sha384-...`, or `sha256-...`).
///
/// Rejects weak algorithms (`sha1`, `md5`), whitespace, invalid base64 characters,
/// and wrong digest lengths.
pub fn validate_sri_integrity(value: &str) -> DaloResult<()> {
    let Some((algorithm, encoded)) = value.split_once('-') else {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid SRI integrity digest `{value}`: expected `<alg>-<base64>`"),
        });
    };
    let expected_bytes = match algorithm {
        "sha512" => 64usize,
        "sha384" => 48usize,
        "sha256" => 32usize,
        _ => {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "unsupported SRI algorithm `{algorithm}` in `{value}`; expected sha512, sha384, or sha256"
                ),
            });
        }
    };
    let decoded_len = base64_decoded_len(encoded).ok_or_else(|| DaloError::InvalidArgument {
        reason: format!("invalid base64 payload in SRI integrity digest `{value}`"),
    })?;
    if decoded_len != expected_bytes {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "SRI integrity digest `{value}` decoded to {decoded_len} bytes; expected {expected_bytes} bytes for {algorithm}"
            ),
        });
    }
    Ok(())
}

fn base64_decoded_len(encoded: &str) -> Option<usize> {
    if encoded.is_empty() || !encoded.len().is_multiple_of(4) {
        return None;
    }
    let bytes = encoded.as_bytes();
    let padding = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if padding > 2 {
        return None;
    }
    let body = &bytes[..bytes.len() - padding];
    if !body
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/')
    {
        return None;
    }
    Some((bytes.len() / 4) * 3 - padding)
}

/// Validate a `sha256:<64 lowercase hex>` digest.
pub fn validate_sha256_digest(label: &str, value: &str) -> DaloResult<()> {
    let Some(hex) = value.strip_prefix("sha256:") else {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid {label} `{value}`: must start with `sha256:`"),
        });
    };
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid {label} `{value}`: expected 64 lowercase hexadecimal characters after `sha256:`"
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::DEFAULT_REGISTRY_URL;

    const VALID_SHA512_SRI: &str = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";

    #[test]
    fn exact_approval_binding_should_not_transfer_across_versions_even_with_identical_content() {
        let binding_v1 = RegistryApprovalBinding {
            source_id: "npm".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            package: "@acme/skills".to_owned(),
            version: "1.0.0".to_owned(),
            integrity: VALID_SHA512_SRI.to_owned(),
            member_kind: RegistryMemberKind::Skill,
            member_id: "review".to_owned(),
            member_path: "skills/review".to_owned(),
        };
        let approval = RegistryApprovalRecord {
            binding: binding_v1.clone(),
            publisher_policy_digest: None,
            verification_receipt: None,
            granted_at_unix: Some(1_700_000_000),
        };
        assert!(approval.matches_exact(&binding_v1));

        // Same content/integrity/member, different version -> MUST NOT match!
        let mut binding_v2 = binding_v1.clone();
        binding_v2.version = "1.0.1".to_owned();
        assert!(!approval.matches_exact(&binding_v2));

        // Different registry URL -> MUST NOT match!
        let mut other_registry = binding_v1.clone();
        other_registry.registry = "https://npm.example.com".to_owned();
        assert!(!approval.matches_exact(&other_registry));

        // Different package -> MUST NOT match!
        let mut other_package = binding_v1.clone();
        other_package.package = "@acme/other".to_owned();
        assert!(!approval.matches_exact(&other_package));

        // Different source ID -> MUST NOT match!
        let mut other_source = binding_v1.clone();
        other_source.source_id = "other".to_owned();
        assert!(!approval.matches_exact(&other_source));

        // Different member path -> MUST NOT match!
        let mut other_path = binding_v1;
        other_path.member_path = "skills/review-v2".to_owned();
        assert!(!approval.matches_exact(&other_path));
    }

    #[test]
    fn parse_package_manifest_should_accept_plain_package_and_reject_lifecycle_scripts() {
        let plain = br#"{"name":"@acme/skills","version":"1.2.3"}"#;
        let parsed = parse_package_manifest(plain).unwrap();
        assert_eq!(parsed.name, "@acme/skills");
        assert_eq!(parsed.version, SemVer::new(1, 2, 3));
        assert!(parsed.dalo.is_none());

        for script in ["preinstall", "install", "postinstall"] {
            let body = format!(
                r#"{{"name":"@acme/skills","version":"1.2.3","scripts":{{"{script}":"echo pwn"}}}}"#
            );
            assert!(
                parse_package_manifest(body.as_bytes()).is_err(),
                "expected `{script}` to be rejected"
            );
        }

        // Non-lifecycle scripts such as `test` or `lint` are harmless metadata and allowed.
        let with_test = br#"{"name":"@acme/skills","version":"1.2.3","scripts":{"test":"vitest"}}"#;
        assert!(parse_package_manifest(with_test).is_ok());
    }

    #[test]
    fn parse_package_manifest_should_validate_dalo_v1_and_fail_closed_on_future_schema() {
        let valid = br#"{
            "name": "@acme/skills",
            "version": "1.0.0",
            "dalo": {
                "schema_version": 1,
                "instructions": { "id": "team-rules", "description": "Core guidance" },
                "skills": [{ "path": "skills/review", "id": "review" }]
            }
        }"#;
        let parsed = parse_package_manifest(valid).unwrap();
        assert!(parsed.dalo.is_some());

        // Unknown future dalo metadata schema must fail closed.
        let future = br#"{"name":"@acme/skills","version":"1.0.0","dalo":{"schema_version":2}}"#;
        assert!(parse_package_manifest(future).is_err());

        // Unknown fields inside dalo v1 must fail closed.
        let unknown_field = br#"{"name":"@acme/skills","version":"1.0.0","dalo":{"schema_version":1,"extra":true}}"#;
        assert!(parse_package_manifest(unknown_field).is_err());

        // Nested skills path outside one-level layout must fail closed.
        let nested_skill = br#"{"name":"@acme/skills","version":"1.0.0","dalo":{"schema_version":1,"skills":[{"path":"skills/a/b"}]}}"#;
        assert!(parse_package_manifest(nested_skill).is_err());
    }

    #[test]
    fn source_lock_should_block_duplicate_packages_and_duplicate_skill_identities() {
        let pkg = |name: &str, skill: &str| LockedRegistryPackage {
            package: name.to_owned(),
            version: "1.0.0".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            tarball_url: format!("{DEFAULT_REGISTRY_URL}/{name}/-/pkg-1.0.0.tgz"),
            integrity: VALID_SHA512_SRI.to_owned(),
            content_digest: None,
            provenance: None,
            members: vec![LockedRegistryMember {
                kind: RegistryMemberKind::Skill,
                member_id: skill.to_owned(),
                relative_path: format!("skills/{skill}"),
                content_hash: format!("sha256:{}", "a".repeat(64)),
            }],
        };

        // Multiple packages with distinct skills in one source succeed and keep package-to-skill identity.
        let valid_multi = RegistrySourceLock {
            source_id: "npm".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            channel: Some("latest".to_owned()),
            packages: vec![pkg("@acme/a", "review"), pkg("@acme/b", "lint")],
            selected: vec![
                SelectedRegistryMember {
                    source_id: "npm".to_owned(),
                    package: "@acme/a".to_owned(),
                    kind: RegistryMemberKind::Skill,
                    member_id: "review".to_owned(),
                    relative_path: "skills/review".to_owned(),
                },
                SelectedRegistryMember {
                    source_id: "npm".to_owned(),
                    package: "@acme/b".to_owned(),
                    kind: RegistryMemberKind::Skill,
                    member_id: "lint".to_owned(),
                    relative_path: "skills/lint".to_owned(),
                },
            ],
        };
        assert!(valid_multi.validate().is_ok());

        // Two versions of the same package in one source -> blocked.
        let mut dup_pkg = valid_multi;
        dup_pkg.packages = vec![pkg("@acme/a", "review"), pkg("@acme/a", "lint")];
        assert!(dup_pkg.validate().is_err());

        // Two packages declaring the same skill identity in one source -> blocked.
        let dup_skill = RegistrySourceLock {
            source_id: "npm".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            channel: None,
            packages: vec![pkg("@acme/a", "review"), pkg("@acme/b", "review")],
            selected: Vec::new(),
        };
        assert!(dup_skill.validate().is_err());
    }

    #[test]
    fn validate_sri_integrity_should_accept_valid_digests_and_reject_weak_or_malformed() {
        assert!(validate_sri_integrity(VALID_SHA512_SRI).is_ok());
        assert!(validate_sri_integrity("sha1-AAAAAAAAAAAAAAAAAAAAAAAAAAA=").is_err());
        assert!(validate_sri_integrity("sha512-short").is_err());
        assert!(validate_sri_integrity("not-an-sri").is_err());
    }
}
