//! Narrow architectural seams between metadata acquisition, artifact preparation,
//! pure cryptographic provenance verification, and resolver inputs.
//!
//! No general source-backend framework is introduced. Each seam carries only
//! the typed inputs and outputs required by downstream registry increments
//! (#963 metadata acquisition, #964 provenance verification, #965 tarball
//! preparation, and #966 resolver integration).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{DaloError, DaloResult};
use crate::registry::REGISTRY_ACTIVATION_UNAVAILABLE_REASON;
use crate::registry::artifact::{
    LockedRegistryPackage, RegistryApprovalBinding, RegistryApprovalRecord, RegistryMemberKind,
    ValidatedPackageManifest,
};
use crate::registry::config::{RegistryPublisherPolicy, RegistrySourceConfig};
use crate::registry::provenance::{ProvenanceAssessment, TrustGeneration};
use crate::registry::selection::DiscoveredRegistryMember;

/// Metadata for one published version returned by a registry packument lookup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryVersionMetadata {
    /// Exact SemVer 2.0.0 version string.
    pub version: String,
    /// Validated HTTPS tarball download URL.
    pub tarball_url: String,
    /// Exact SRI integrity digest (for example `sha512-...`).
    pub integrity: String,
    /// Whether the registry metadata advertises an attestation bundle endpoint.
    ///
    /// Reading this field is never cryptographic verification: until a
    /// [`ProvenanceVerifier`] checks the bundle, provenance remains `Unverified`.
    pub has_attestations_hint: bool,
    /// Optional deprecation message from the registry metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
}

/// Packument summary returned by the metadata acquisition seam (#963).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryPackageMetadata {
    /// Normalized HTTPS registry base URL.
    pub registry: String,
    /// Validated npm package name.
    pub package: String,
    /// Dist-tag map (for example `latest -> 1.2.3`).
    pub dist_tags: BTreeMap<String, String>,
    /// Available published versions keyed by exact SemVer string.
    pub versions: BTreeMap<String, RegistryVersionMetadata>,
}

/// Narrow seam for fetching registry package metadata (#963).
pub trait MetadataAcquisition {
    /// Fetch package metadata from the configured registry without running any package code.
    fn fetch_package_metadata(
        &self,
        source: &RegistrySourceConfig,
        package: &str,
    ) -> DaloResult<RegistryPackageMetadata>;
}

/// Immutable prepared package artifact produced by tarball staging (#965).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRegistryArtifact {
    /// Exact locked package coordinates that were verified and staged.
    pub locked: LockedRegistryPackage,
    /// Immutable content-addressed staged root directory inside the store.
    pub staged_root: PathBuf,
    /// Parsed and validated `package.json` manifest (with lifecycle scripts already rejected).
    pub manifest: ValidatedPackageManifest,
    /// Discovered pnpm-compatible `skills/<dir>/SKILL.md` and root `INSTRUCTIONS.md` members.
    pub members: Vec<DiscoveredRegistryMember>,
}

/// Narrow seam for downloading, verifying integrity, and safely staging a tarball (#965).
pub trait ArtifactPreparation {
    /// Prepare one locked package artifact into an immutable staged directory without running scripts or installing npm dependencies.
    fn prepare_artifact(
        &self,
        source: &RegistrySourceConfig,
        artifact: &LockedRegistryPackage,
    ) -> DaloResult<PreparedRegistryArtifact>;
}

/// Pure input bundle for cryptographic provenance verification (#964).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceVerificationInput<'a> {
    /// Exact artifact and member binding being verified.
    pub binding: &'a RegistryApprovalBinding,
    /// Verified tarball bytes whose digest matches `binding.integrity`.
    pub artifact_bytes: &'a [u8],
    /// Raw provenance/attestation bundle bytes, when present.
    pub attestation_bundle: Option<&'a [u8]>,
    /// Trust generation snapshot available to the verifier, when present.
    pub trust_generation: Option<&'a TrustGeneration>,
    /// Publisher policy governing this verification.
    pub policy: &'a RegistryPublisherPolicy,
    /// Explicit verification timestamp (Unix seconds) so verification remains pure and deterministic.
    pub now_unix: u64,
}

/// Narrow pure seam for cryptographic provenance verification (#964).
pub trait ProvenanceVerifier {
    /// Verify provenance purely from bytes, trust metadata, policy, and explicit clock.
    fn verify(&self, input: &ProvenanceVerificationInput<'_>) -> ProvenanceAssessment;
}

/// Pure resolver input seam bridging prepared, verified registry artifacts into resolution (#966).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryResolverInput {
    /// Configured Dalo source ID.
    pub source_id: String,
    /// Registry source configuration.
    pub config: RegistrySourceConfig,
    /// Prepared and verified artifacts keyed by package name (at most one version per package).
    pub artifacts: BTreeMap<String, PreparedRegistryArtifact>,
    /// Provenance assessments keyed by `(package, member_kind, member_id)`.
    pub provenance: BTreeMap<(String, RegistryMemberKind, String), ProvenanceAssessment>,
    /// Exact persisted registry approvals available for this source.
    pub approvals: Vec<RegistryApprovalRecord>,
}

/// Default delivery-boundary guard confirming registry activation is gated until #967 lands.
pub fn ensure_registry_activation_supported() -> DaloResult<()> {
    Err(DaloError::StateError {
        reason: REGISTRY_ACTIVATION_UNAVAILABLE_REASON.to_owned(),
    })
}

/// Placeholder implementation of the narrow registry seams that fails closed until #963-#967 land.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableRegistryPipeline;

impl MetadataAcquisition for UnavailableRegistryPipeline {
    fn fetch_package_metadata(
        &self,
        _source: &RegistrySourceConfig,
        _package: &str,
    ) -> DaloResult<RegistryPackageMetadata> {
        ensure_registry_activation_supported()?;
        unreachable!("registry activation guard always returns an error")
    }
}

impl ArtifactPreparation for UnavailableRegistryPipeline {
    fn prepare_artifact(
        &self,
        _source: &RegistrySourceConfig,
        _artifact: &LockedRegistryPackage,
    ) -> DaloResult<PreparedRegistryArtifact> {
        ensure_registry_activation_supported()?;
        unreachable!("registry activation guard always returns an error")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DEFAULT_REGISTRY_URL, RegistryPublisherPolicy};

    #[test]
    fn unavailable_pipeline_should_fail_closed_explicitly() {
        let pipeline = UnavailableRegistryPipeline;
        let config = RegistrySourceConfig {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            scope: Some("@acme".to_owned()),
            packages: Vec::new(),
            auth: None,
            channel: None,
            publisher_policy: RegistryPublisherPolicy::default(),
            requests: Vec::new(),
        };
        let err = pipeline
            .fetch_package_metadata(&config, "@acme/skills")
            .unwrap_err();
        assert!(err.to_string().contains("not enabled in this build"));
    }
}
