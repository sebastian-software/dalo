//! Deterministic single-version-per-package selection and duplicate-identity blocking.
//!
//! Enforces:
//! - One active version per package per source.
//! - Intersection of version constraints from all selected skills; empty intersections block.
//! - No npm dependency installation.
//! - Duplicate skill or instruction-pack identities across packages in one source are
//!   blocked rather than resolved by discovery order.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::registry::artifact::{RegistryMemberKind, SelectedRegistryMember};
use crate::registry::config::RegistrySourceConfig;
use crate::registry::version::{SemVer, VersionConstraint, intersect_constraints};

/// Diagnostic code emitted by registry selection, verification, or gating boundaries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryDiagnosticCode {
    /// Selected skills impose incompatible version constraints on the same package.
    EmptyVersionIntersection,
    /// No available published version satisfies the intersected constraints.
    NoMatchingVersion,
    /// Two packages or entries in one source declare the same skill or pack identity.
    DuplicateSkillIdentity,
    /// A registry selector is ambiguous and fails closed.
    AmbiguousSelection,
    /// Requested package is outside the configured source scope or explicit package list.
    PackageNotAllowed,
    /// Package defines a forbidden npm lifecycle script (`preinstall`, `install`, `postinstall`).
    LifecycleScriptRejected,
    /// Provenance attestation failed verification and blocks rather than degrading to absent.
    ProvenanceInvalid,
    /// Publisher policy requires verified provenance, but artifact provenance is absent or unverified.
    ProvenanceRequired,
    /// TUF trust metadata is stale/expired and cannot authorize a new approval or changed tuple.
    TrustMetadataStale,
    /// Registry source acquisition and activation remain explicitly blocked until delivery gates land.
    RegistryActivationBlocked,
    /// Registry project activation remains explicitly blocked.
    RegistryProjectActivationBlocked,
}

impl RegistryDiagnosticCode {
    /// Stable serialized label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyVersionIntersection => "empty_version_intersection",
            Self::NoMatchingVersion => "no_matching_version",
            Self::DuplicateSkillIdentity => "duplicate_skill_identity",
            Self::AmbiguousSelection => "ambiguous_selection",
            Self::PackageNotAllowed => "package_not_allowed",
            Self::LifecycleScriptRejected => "lifecycle_script_rejected",
            Self::ProvenanceInvalid => "provenance_invalid",
            Self::ProvenanceRequired => "provenance_required",
            Self::TrustMetadataStale => "trust_metadata_stale",
            Self::RegistryActivationBlocked => "registry_activation_blocked",
            Self::RegistryProjectActivationBlocked => "registry_project_activation_blocked",
        }
    }
}

/// Typed diagnostic emitted during registry selection or validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistrySelectionDiagnostic {
    /// Machine-readable diagnostic code.
    pub code: RegistryDiagnosticCode,
    /// Source ID where the diagnostic occurred.
    pub source_id: String,
    /// Optional package name involved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    /// Optional user-facing `<source>:<member>` reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    /// Human-readable explanation.
    pub message: String,
}

/// One member discovered inside an available candidate package version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredRegistryMember {
    /// Member kind (`skill` or `instruction_pack`).
    pub kind: RegistryMemberKind,
    /// Canonical skill slot name / stable identity or instruction pack ID.
    pub member_id: String,
    /// Validated package-relative path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub relative_path: String,
    /// Canonical content hash (`sha256:<hex>`).
    pub content_hash: String,
}

/// One published candidate version of a package available for selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageVersionCandidate {
    /// Validated npm package name.
    pub package: String,
    /// Exact SemVer 2.0.0 version.
    pub version: SemVer,
    /// Exact SRI integrity digest.
    pub integrity: String,
    /// Validated HTTPS tarball URL.
    pub tarball_url: String,
    /// Members discovered in this package version.
    pub members: Vec<DiscoveredRegistryMember>,
}

/// One version constraint imposed by a selected skill or user request on a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryConstraintRequest {
    /// Target npm package name.
    pub package: String,
    /// Parsed SemVer version constraint.
    pub constraint: VersionConstraint,
    /// Optional member names selected from this package.
    pub members: Vec<String>,
    /// Label identifying who imposed this constraint (for diagnostics).
    pub requested_by: String,
}

/// One active package version selected for a registry source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRegistryPackage {
    /// Validated npm package name.
    pub package: String,
    /// Exact selected SemVer 2.0.0 version.
    pub version: SemVer,
    /// Exact SRI integrity digest.
    pub integrity: String,
    /// Validated HTTPS tarball URL.
    pub tarball_url: String,
    /// Selected members owned by this exact package version.
    pub selected_members: Vec<SelectedRegistryMember>,
}

/// Deterministic package-version and member selection for one registry source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRegistryPackageSet {
    /// Configured source ID.
    pub source_id: String,
    /// Active locked package versions keyed deterministically by package name.
    pub packages: BTreeMap<String, ResolvedRegistryPackage>,
    /// Flattened deterministic map of `<source>:<member>` to its owning package and path.
    pub members_by_ref: BTreeMap<String, SelectedRegistryMember>,
}

/// Resolve one active version per requested package within a single registry source.
///
/// Pure function: performs no network or filesystem I/O and produces deterministic
/// results independent of request or candidate ordering.
pub fn resolve_source_package_versions(
    source_id: &str,
    config: &RegistrySourceConfig,
    requests: &[RegistryConstraintRequest],
    available: &BTreeMap<String, Vec<PackageVersionCandidate>>,
) -> Result<ResolvedRegistryPackageSet, Vec<RegistrySelectionDiagnostic>> {
    let mut diagnostics = Vec::new();
    let mut constraints_by_package: BTreeMap<&str, Vec<&RegistryConstraintRequest>> =
        BTreeMap::new();

    for request in requests {
        if !config.allows_package(&request.package) {
            diagnostics.push(RegistrySelectionDiagnostic {
                code: RegistryDiagnosticCode::PackageNotAllowed,
                source_id: source_id.to_owned(),
                package: Some(request.package.clone()),
                source_ref: None,
                message: format!(
                    "package `{}` requested by `{}` is outside source `{source_id}` scope/packages policy",
                    request.package, request.requested_by
                ),
            });
            continue;
        }
        constraints_by_package
            .entry(request.package.as_str())
            .or_default()
            .push(request);
    }

    let mut chosen_packages = BTreeMap::new();

    for (package, pkg_requests) in constraints_by_package {
        let constraints = pkg_requests
            .iter()
            .map(|request| request.constraint.clone())
            .collect::<Vec<_>>();
        let intersection = match intersect_constraints(&constraints) {
            Ok(set) => set,
            Err(error) => {
                let requesters = pkg_requests
                    .iter()
                    .map(|r| format!("{} ({})", r.requested_by, r.constraint))
                    .collect::<Vec<_>>()
                    .join(", ");
                diagnostics.push(RegistrySelectionDiagnostic {
                    code: RegistryDiagnosticCode::EmptyVersionIntersection,
                    source_id: source_id.to_owned(),
                    package: Some(package.to_owned()),
                    source_ref: None,
                    message: format!(
                        "conflicting version constraints for `{package}` in source `{source_id}`: {error} [{requesters}]"
                    ),
                });
                continue;
            }
        };

        let candidates = available.get(package).map_or(&[][..], Vec::as_slice);
        let mut matching = candidates
            .iter()
            .filter(|candidate| intersection.matches(&candidate.version))
            .collect::<Vec<_>>();
        // Deterministic selection: highest matching SemVer wins; break any identical-precedence
        // build-metadata tie lexically by version string and integrity.
        matching.sort_by(|left, right| {
            left.version
                .cmp(&right.version)
                .then_with(|| left.version.to_string().cmp(&right.version.to_string()))
                .then_with(|| left.integrity.cmp(&right.integrity))
        });

        let Some(winner) = matching.pop() else {
            diagnostics.push(RegistrySelectionDiagnostic {
                code: RegistryDiagnosticCode::NoMatchingVersion,
                source_id: source_id.to_owned(),
                package: Some(package.to_owned()),
                source_ref: None,
                message: format!(
                    "no published version of `{package}` in source `{source_id}` satisfies the intersected constraints"
                ),
            });
            continue;
        };

        // Determine selected members for this package: if any request names explicit members,
        // take the union of requested members; otherwise take all discovered members.
        let mut requested_member_names = Vec::new();
        for request in &pkg_requests {
            requested_member_names.extend(request.members.iter().cloned());
        }
        requested_member_names.sort();
        requested_member_names.dedup();

        let mut selected_members = Vec::new();
        if requested_member_names.is_empty() {
            for member in &winner.members {
                selected_members.push(SelectedRegistryMember {
                    source_id: source_id.to_owned(),
                    package: package.to_owned(),
                    kind: member.kind,
                    member_id: member.member_id.clone(),
                    relative_path: member.relative_path.clone(),
                });
            }
        } else {
            for requested_name in &requested_member_names {
                let matched = winner
                    .members
                    .iter()
                    .filter(|member| member.member_id == *requested_name)
                    .collect::<Vec<_>>();
                match matched.as_slice() {
                    [] => {
                        diagnostics.push(RegistrySelectionDiagnostic {
                            code: RegistryDiagnosticCode::AmbiguousSelection,
                            source_id: source_id.to_owned(),
                            package: Some(package.to_owned()),
                            source_ref: Some(format!("{source_id}:{requested_name}")),
                            message: format!(
                                "selected member `{source_id}:{requested_name}` was not found in `{}@{}`",
                                package, winner.version
                            ),
                        });
                    }
                    [single] => {
                        selected_members.push(SelectedRegistryMember {
                            source_id: source_id.to_owned(),
                            package: package.to_owned(),
                            kind: single.kind,
                            member_id: single.member_id.clone(),
                            relative_path: single.relative_path.clone(),
                        });
                    }
                    _ => {
                        diagnostics.push(RegistrySelectionDiagnostic {
                            code: RegistryDiagnosticCode::AmbiguousSelection,
                            source_id: source_id.to_owned(),
                            package: Some(package.to_owned()),
                            source_ref: Some(format!("{source_id}:{requested_name}")),
                            message: format!(
                                "selected member `{source_id}:{requested_name}` matches multiple entries in `{}@{}`",
                                package, winner.version
                            ),
                        });
                    }
                }
            }
        }

        selected_members.sort_by(|left, right| {
            left.kind
                .cmp(&right.kind)
                .then_with(|| left.member_id.cmp(&right.member_id))
                .then_with(|| left.relative_path.cmp(&right.relative_path))
        });

        chosen_packages.insert(
            package.to_owned(),
            ResolvedRegistryPackage {
                package: package.to_owned(),
                version: winner.version.clone(),
                integrity: winner.integrity.clone(),
                tarball_url: winner.tarball_url.clone(),
                selected_members,
            },
        );
    }

    // Block duplicate skill / instruction-pack identities across packages within the same source.
    // Never resolve duplicates by discovery order!
    let mut owners_by_identity: BTreeMap<(RegistryMemberKind, String), Vec<(String, String)>> =
        BTreeMap::new();
    for resolved in chosen_packages.values() {
        for member in &resolved.selected_members {
            owners_by_identity
                .entry((member.kind, member.member_id.clone()))
                .or_default()
                .push((resolved.package.clone(), member.relative_path.clone()));
        }
    }

    for ((kind, member_id), owners) in &owners_by_identity {
        if owners.len() > 1 {
            let formatted = owners
                .iter()
                .map(|(pkg, path)| format!("{pkg} ({path})"))
                .collect::<Vec<_>>()
                .join(", ");
            diagnostics.push(RegistrySelectionDiagnostic {
                code: RegistryDiagnosticCode::DuplicateSkillIdentity,
                source_id: source_id.to_owned(),
                package: None,
                source_ref: Some(format!("{source_id}:{member_id}")),
                message: format!(
                    "duplicate {} identity `{source_id}:{member_id}` in registry source `{source_id}` across {formatted}; duplicate identities within a source are blocked rather than resolved by discovery order",
                    kind.as_str()
                ),
            });
        }
    }

    if !diagnostics.is_empty() {
        diagnostics.sort_by(|left, right| {
            left.code
                .cmp(&right.code)
                .then_with(|| left.package.cmp(&right.package))
                .then_with(|| left.source_ref.cmp(&right.source_ref))
        });
        return Err(diagnostics);
    }

    let mut members_by_ref = BTreeMap::new();
    for resolved in chosen_packages.values() {
        for member in &resolved.selected_members {
            members_by_ref.insert(member.user_ref(), member.clone());
        }
    }

    Ok(ResolvedRegistryPackageSet {
        source_id: source_id.to_owned(),
        packages: chosen_packages,
        members_by_ref,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DEFAULT_REGISTRY_URL, RegistryPublisherPolicy};

    const INTEGRITY: &str = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";

    fn sample_config() -> RegistrySourceConfig {
        RegistrySourceConfig {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            scope: Some("@acme".to_owned()),
            packages: Vec::new(),
            auth: None,
            channel: None,
            publisher_policy: RegistryPublisherPolicy::default(),
            requests: Vec::new(),
        }
    }

    fn candidate(package: &str, version: &str, skills: &[&str]) -> PackageVersionCandidate {
        PackageVersionCandidate {
            package: package.to_owned(),
            version: version.parse().unwrap(),
            integrity: INTEGRITY.to_owned(),
            tarball_url: format!("{DEFAULT_REGISTRY_URL}/{package}/-/pkg-{version}.tgz"),
            members: skills
                .iter()
                .map(|skill| DiscoveredRegistryMember {
                    kind: RegistryMemberKind::Skill,
                    member_id: (*skill).to_owned(),
                    relative_path: format!("skills/{skill}"),
                    content_hash: format!("sha256:{}", "a".repeat(64)),
                })
                .collect(),
        }
    }

    #[test]
    fn resolve_should_pick_one_active_version_per_package_and_preserve_package_to_skill_identity() {
        let config = sample_config();
        let mut available = BTreeMap::new();
        available.insert(
            "@acme/a".to_owned(),
            vec![
                candidate("@acme/a", "1.0.0", &["review"]),
                candidate("@acme/a", "1.4.0", &["review"]),
                candidate("@acme/a", "1.9.0", &["review"]),
                candidate("@acme/a", "2.0.0", &["review"]),
            ],
        );
        available.insert(
            "@acme/b".to_owned(),
            vec![candidate("@acme/b", "3.1.0", &["lint"])],
        );

        let requests = vec![
            RegistryConstraintRequest {
                package: "@acme/a".to_owned(),
                constraint: "^1.0.0".parse().unwrap(),
                members: vec!["review".to_owned()],
                requested_by: "skill-x".to_owned(),
            },
            RegistryConstraintRequest {
                package: "@acme/a".to_owned(),
                constraint: ">=1.2.0 <1.8.0".parse().unwrap(),
                members: vec!["review".to_owned()],
                requested_by: "skill-y".to_owned(),
            },
            RegistryConstraintRequest {
                package: "@acme/b".to_owned(),
                constraint: "^3.0.0".parse().unwrap(),
                members: vec!["lint".to_owned()],
                requested_by: "user".to_owned(),
            },
        ];

        let resolved =
            resolve_source_package_versions("acme", &config, &requests, &available).unwrap();
        assert_eq!(resolved.packages.len(), 2);
        assert_eq!(resolved.packages["@acme/a"].version, SemVer::new(1, 4, 0));
        assert_eq!(resolved.packages["@acme/b"].version, SemVer::new(3, 1, 0));
        assert_eq!(resolved.members_by_ref["acme:review"].package, "@acme/a");
        assert_eq!(
            resolved.members_by_ref["acme:review"].relative_path,
            "skills/review"
        );
        assert_eq!(resolved.members_by_ref["acme:lint"].package, "@acme/b");
    }

    #[test]
    fn resolve_should_block_empty_version_intersection() {
        let config = sample_config();
        let mut available = BTreeMap::new();
        available.insert(
            "@acme/a".to_owned(),
            vec![
                candidate("@acme/a", "1.0.0", &["review"]),
                candidate("@acme/a", "2.0.0", &["review"]),
            ],
        );

        let requests = vec![
            RegistryConstraintRequest {
                package: "@acme/a".to_owned(),
                constraint: "^1.0.0".parse().unwrap(),
                members: vec!["review".to_owned()],
                requested_by: "skill-x".to_owned(),
            },
            RegistryConstraintRequest {
                package: "@acme/a".to_owned(),
                constraint: "^2.0.0".parse().unwrap(),
                members: vec!["review".to_owned()],
                requested_by: "skill-y".to_owned(),
            },
        ];

        let errors =
            resolve_source_package_versions("acme", &config, &requests, &available).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0].code,
            RegistryDiagnosticCode::EmptyVersionIntersection
        );
    }

    #[test]
    fn resolve_should_block_duplicate_skill_identities_across_packages_in_one_source() {
        let config = sample_config();
        let mut available = BTreeMap::new();
        available.insert(
            "@acme/a".to_owned(),
            vec![candidate("@acme/a", "1.0.0", &["shared-skill"])],
        );
        available.insert(
            "@acme/b".to_owned(),
            vec![candidate("@acme/b", "1.0.0", &["shared-skill"])],
        );

        let requests = vec![
            RegistryConstraintRequest {
                package: "@acme/a".to_owned(),
                constraint: "=1.0.0".parse().unwrap(),
                members: Vec::new(),
                requested_by: "a".to_owned(),
            },
            RegistryConstraintRequest {
                package: "@acme/b".to_owned(),
                constraint: "=1.0.0".parse().unwrap(),
                members: Vec::new(),
                requested_by: "b".to_owned(),
            },
        ];

        let errors =
            resolve_source_package_versions("acme", &config, &requests, &available).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(
            errors[0].code,
            RegistryDiagnosticCode::DuplicateSkillIdentity
        );
        assert_eq!(errors[0].source_ref.as_deref(), Some("acme:shared-skill"));
    }
}
