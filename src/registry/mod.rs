//! Shared registry source, artifact, selection, provenance, and approval contracts.
//!
//! This module defines the foundational data model and narrow seams that let
//! downstream registry work proceed independently while preserving existing Git
//! source semantics. Registry acquisition and activation remain explicitly
//! blocked until the end-to-end delivery gates land.

pub mod artifact;
pub mod config;
pub mod provenance;
pub mod seams;
pub mod selection;
pub mod version;

pub use artifact::{
    DaloPackageInstructionsMetadata, DaloPackageMetadata, DaloPackageSkillEntry,
    LockedRegistryArtifactRef, LockedRegistryMember, LockedRegistryMemberRef,
    LockedRegistryPackage, LockedRegistrySourceSummary, RegistryApprovalBinding,
    RegistryApprovalRecord, RegistryMemberKind, RegistryPackageRequest, RegistrySourceLock,
    SelectedRegistryMember, ValidatedPackageManifest, parse_package_manifest,
    validate_sha256_digest, validate_sri_integrity,
};
pub use config::{
    RegistryAuthConfig, RegistryPublisherPolicy, RegistrySourceConfig, normalize_registry_url,
    validate_dist_tag, validate_env_var_name, validate_member_relative_path, validate_package_name,
    validate_scope,
};
pub use provenance::{
    ProvenanceAssessment, ProvenanceGateFailure, ProvenanceState, ProvenanceVerificationReceipt,
    TrustGeneration, TrustMetadataFreshness, evaluate_new_approval_provenance,
    evaluate_offline_replay_provenance,
};
pub use seams::{
    ArtifactPreparation, MetadataAcquisition, PreparedRegistryArtifact,
    ProvenanceVerificationInput, ProvenanceVerifier, RegistryPackageMetadata,
    RegistryResolverInput, RegistryVersionMetadata, UnavailableRegistryPipeline,
    ensure_registry_activation_supported,
};
pub use selection::{
    DiscoveredRegistryMember, PackageVersionCandidate, RegistryConstraintRequest,
    RegistryDiagnosticCode, RegistrySelectionDiagnostic, ResolvedRegistryPackage,
    ResolvedRegistryPackageSet, resolve_source_package_versions,
};
pub use version::{
    PrereleaseIdent, SemVer, VersionComparator, VersionConstraint, VersionConstraintSet, VersionOp,
    intersect_constraints,
};

/// Default normalized npm-compatible registry base URL.
pub const DEFAULT_REGISTRY_URL: &str = "https://registry.npmjs.org";

/// Supported schema version for the optional `package.json` `dalo` metadata block.
pub const DALO_PACKAGE_METADATA_SCHEMA_VERSION: u32 = 1;

/// Package-relative directory holding pnpm-compatible one-level skill folders.
pub const SUPPORTED_PACKAGE_SKILL_ROOT: &str = "skills";

/// Explicit package-root filename for an instruction pack extension.
pub const PACK_INSTRUCTIONS_FILENAME: &str = "INSTRUCTIONS.md";

/// Package lifecycle scripts that Dalo rejects unconditionally.
pub const FORBIDDEN_LIFECYCLE_SCRIPTS: [&str; 3] = ["preinstall", "install", "postinstall"];

/// Explicit error detail reported while registry acquisition and activation remain gated.
pub const REGISTRY_ACTIVATION_UNAVAILABLE_REASON: &str = "registry source acquisition and activation are not enabled in this build; this store contract is foundational until registry delivery gates land";

/// Explicit error detail reported when registry activation is attempted in project scope.
pub const REGISTRY_PROJECT_ACTIVATION_UNAVAILABLE_REASON: &str = "registry sources are not supported in project declarations yet; project activation remains explicitly blocked";
