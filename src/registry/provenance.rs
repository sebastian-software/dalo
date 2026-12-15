//! Cryptographic provenance states, trust metadata freshness, and replay policy.
//!
//! Provenance verification and trust metadata freshness are modeled separately:
//! - Reading attestation fields is never verification (`ProvenanceState::Unverified`).
//! - Invalid provenance (`ProvenanceState::Invalid`) always blocks rather than
//!   degrading to `Absent`.
//! - New approvals require fresh current-time TUF authentication
//!   (`TrustMetadataFreshness::Fresh`).
//! - Historical offline replay (`TrustMetadataFreshness::Stale`) is allowed only
//!   for an unchanged, already authorized and successfully verified exact
//!   artifact, member, and publisher-policy tuple.

use serde::{Deserialize, Serialize};

use crate::error::{DaloError, DaloResult};
use crate::registry::artifact::{
    RegistryApprovalBinding, RegistryApprovalRecord, validate_sha256_digest, validate_sri_integrity,
};
use crate::registry::config::{RegistryPublisherPolicy, validate_member_relative_path};

/// Cryptographic provenance verification state for a locked registry artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceState {
    /// Cryptographic provenance attestation verified against the active trust root and publisher policy.
    Verified,
    /// No provenance attestation was published for this artifact.
    Absent,
    /// Attestation or provenance metadata was present but failed cryptographic, digest, or policy checks.
    Invalid,
    /// Attestation metadata was observed or declared, but cryptographic verification has not run.
    Unverified,
}

impl ProvenanceState {
    /// Stable serialized label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Absent => "absent",
            Self::Invalid => "invalid",
            Self::Unverified => "unverified",
        }
    }
}

/// Freshness of the TUF trust metadata backing a provenance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustMetadataFreshness {
    /// Current-time unexpired TUF trust metadata was used.
    Fresh,
    /// TUF metadata was stale/expired or unavailable; valid only for historical offline replay.
    Stale,
}

impl TrustMetadataFreshness {
    /// Stable serialized label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
        }
    }
}

/// TUF trust generation metadata recorded alongside a verification receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustGeneration {
    /// TUF root metadata version number.
    pub root_version: u64,
    /// TUF targets metadata version number, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets_version: Option<u64>,
    /// TUF snapshot metadata version number, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_version: Option<u64>,
    /// TUF timestamp metadata version number, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_version: Option<u64>,
    /// Unix timestamp at which the trust metadata expires.
    pub expires_at_unix: u64,
    /// SHA-256 digest (`sha256:<hex>`) of the trusted root bundle.
    pub trust_root_digest: String,
}

impl TrustGeneration {
    /// Validate trust generation fields.
    pub fn validate(&self) -> DaloResult<()> {
        if self.root_version == 0 {
            return Err(DaloError::InvalidArgument {
                reason: "trust generation root_version must be >= 1".to_owned(),
            });
        }
        validate_sha256_digest("trust_root_digest", &self.trust_root_digest)?;
        Ok(())
    }

    /// Evaluate whether this trust generation is fresh at `now_unix`.
    #[must_use]
    pub const fn freshness_at(&self, now_unix: u64) -> TrustMetadataFreshness {
        if now_unix < self.expires_at_unix {
            TrustMetadataFreshness::Fresh
        } else {
            TrustMetadataFreshness::Stale
        }
    }
}

/// Durable receipt binding a cryptographic provenance verification to its exact inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceVerificationReceipt {
    /// Exact SRI integrity digest of the verified tarball bytes.
    pub artifact_integrity: String,
    /// SHA-256 digest (`sha256:<hex>`) of the verified provenance/attestation bundle.
    pub bundle_digest: String,
    /// Selected member identity (`<source>:<member>`).
    pub member_identity: String,
    /// Selected package-relative member path (`skills/<dir>` or `INSTRUCTIONS.md`).
    pub member_path: String,
    /// Canonical SHA-256 digest (`sha256:<hex>`) of the evaluated [`RegistryPublisherPolicy`].
    pub publisher_policy_digest: String,
    /// Exact TUF trust generation used during verification.
    pub trust_generation: TrustGeneration,
    /// Verifier identifier and version that produced this receipt (for example `dalo-sigstore-v1`).
    pub verifier_id: String,
    /// Unix timestamp when cryptographic verification completed.
    pub verified_at_unix: u64,
}

impl ProvenanceVerificationReceipt {
    /// Validate receipt field shapes and digests.
    pub fn validate(&self, member_kind: crate::registry::RegistryMemberKind) -> DaloResult<()> {
        validate_sri_integrity(&self.artifact_integrity)?;
        validate_sha256_digest("bundle_digest", &self.bundle_digest)?;
        if self.member_identity.trim().is_empty() || !self.member_identity.contains(':') {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "verification receipt member_identity `{}` must be source-qualified",
                    self.member_identity
                ),
            });
        }
        validate_member_relative_path(member_kind, &self.member_path)?;
        validate_sha256_digest("publisher_policy_digest", &self.publisher_policy_digest)?;
        self.trust_generation.validate()?;
        if self.verifier_id.trim().is_empty()
            || self.verifier_id != self.verifier_id.trim()
            || self.verifier_id.chars().any(char::is_control)
        {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "verification receipt verifier_id `{}` must be non-empty",
                    self.verifier_id
                ),
            });
        }
        Ok(())
    }

    /// Return whether this receipt matches the exact artifact, member, policy, trust generation, and verifier tuple.
    #[must_use]
    pub fn matches_replay_tuple(
        &self,
        other: &Self,
        expected_artifact_integrity: &str,
        expected_member_identity: &str,
        expected_member_path: &str,
        expected_policy_digest: &str,
    ) -> bool {
        self.artifact_integrity == expected_artifact_integrity
            && self.member_identity == expected_member_identity
            && self.member_path == expected_member_path
            && self.publisher_policy_digest == expected_policy_digest
            && self.artifact_integrity == other.artifact_integrity
            && self.bundle_digest == other.bundle_digest
            && self.member_identity == other.member_identity
            && self.member_path == other.member_path
            && self.publisher_policy_digest == other.publisher_policy_digest
            && self.trust_generation == other.trust_generation
            && self.verifier_id == other.verifier_id
    }
}

/// Complete provenance and trust-freshness assessment for one registry artifact/member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceAssessment {
    /// Cryptographic provenance outcome (`verified`, `absent`, `invalid`, or `unverified`).
    pub state: ProvenanceState,
    /// Freshness of the TUF trust metadata (`fresh` or `stale`).
    pub freshness: TrustMetadataFreshness,
    /// Trust generation observed during evaluation, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_generation: Option<TrustGeneration>,
    /// Verification receipt present when cryptographic verification succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<ProvenanceVerificationReceipt>,
    /// Verified publisher/workflow/repository subject, authoritative only when `state == Verified`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_identity: Option<String>,
    /// Optional diagnostic detail explaining a warning or verification failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

/// Why a provenance or trust-freshness policy gate blocked approval or replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceGateFailure {
    /// Provenance was invalid; always blocks and never degrades to `absent`.
    InvalidProvenance,
    /// Attestation metadata was observed without cryptographic verification.
    UnverifiedProvenance,
    /// Policy requires verified provenance, but none was present.
    ProvenanceRequiredButAbsent,
    /// Verification succeeded without a complete receipt binding the current policy.
    ReceiptMismatch,
    /// Current-time fresh TUF authentication is required for new approvals or changed tuples.
    FreshTrustMetadataRequired,
    /// Historical offline replay requires an unchanged, already-approved exact tuple and matching receipt.
    OfflineReplayBindingMismatch,
}

/// Enforce provenance and fresh-TUF rules before recording a new registry approval.
pub fn evaluate_new_approval_provenance(
    assessment: &ProvenanceAssessment,
    expected_binding: &RegistryApprovalBinding,
    policy: &RegistryPublisherPolicy,
) -> Result<(), ProvenanceGateFailure> {
    match assessment.state {
        ProvenanceState::Invalid => Err(ProvenanceGateFailure::InvalidProvenance),
        ProvenanceState::Unverified => Err(ProvenanceGateFailure::UnverifiedProvenance),
        ProvenanceState::Absent => {
            if policy.effectively_requires_provenance() {
                Err(ProvenanceGateFailure::ProvenanceRequiredButAbsent)
            } else {
                Ok(())
            }
        }
        ProvenanceState::Verified => {
            if assessment.freshness != TrustMetadataFreshness::Fresh {
                return Err(ProvenanceGateFailure::FreshTrustMetadataRequired);
            }
            let Some(receipt) = assessment.receipt.as_ref() else {
                return Err(ProvenanceGateFailure::ReceiptMismatch);
            };
            let policy_digest = policy.policy_digest();
            if receipt.artifact_integrity != expected_binding.integrity
                || receipt.member_identity != expected_binding.user_ref()
                || receipt.member_path != expected_binding.member_path
                || receipt.publisher_policy_digest != policy_digest
            {
                return Err(ProvenanceGateFailure::ReceiptMismatch);
            }
            Ok(())
        }
    }
}

/// Enforce historical offline replay rules when TUF trust metadata is stale/offline.
///
/// Stale metadata is allowed only when:
/// 1. Provenance is not `Invalid` (invalid provenance always blocks).
/// 2. The exact artifact, member, and registry coordinates match an existing approval.
/// 3. If provenance was verified (or is required by policy), both the existing
///    approval and current assessment carry matching receipts bound to the same
///    artifact bytes, bundle digest, selected member, publisher policy, trust
///    generation, and verifier identity.
pub fn evaluate_offline_replay_provenance(
    assessment: &ProvenanceAssessment,
    existing_approval: &RegistryApprovalRecord,
    expected_binding: &RegistryApprovalBinding,
    policy: &RegistryPublisherPolicy,
) -> Result<(), ProvenanceGateFailure> {
    if assessment.state == ProvenanceState::Invalid {
        return Err(ProvenanceGateFailure::InvalidProvenance);
    }
    if !existing_approval.matches_exact(expected_binding) {
        return Err(ProvenanceGateFailure::OfflineReplayBindingMismatch);
    }
    let policy_digest = policy.policy_digest();
    if existing_approval.publisher_policy_digest.as_deref() != Some(policy_digest.as_str()) {
        return Err(ProvenanceGateFailure::OfflineReplayBindingMismatch);
    }

    match assessment.state {
        ProvenanceState::Invalid => Err(ProvenanceGateFailure::InvalidProvenance),
        ProvenanceState::Unverified => Err(ProvenanceGateFailure::UnverifiedProvenance),
        ProvenanceState::Absent => {
            if policy.effectively_requires_provenance() {
                Err(ProvenanceGateFailure::ProvenanceRequiredButAbsent)
            } else if existing_approval.verification_receipt.is_some() {
                // Previously verified artifact cannot silently downgrade to absent provenance.
                Err(ProvenanceGateFailure::OfflineReplayBindingMismatch)
            } else {
                Ok(())
            }
        }
        ProvenanceState::Verified => {
            let (Some(recorded_receipt), Some(current_receipt)) = (
                existing_approval.verification_receipt.as_ref(),
                assessment.receipt.as_ref(),
            ) else {
                return Err(ProvenanceGateFailure::OfflineReplayBindingMismatch);
            };
            if recorded_receipt.matches_replay_tuple(
                current_receipt,
                &expected_binding.integrity,
                &expected_binding.user_ref(),
                &expected_binding.member_path,
                &policy_digest,
            ) {
                Ok(())
            } else {
                Err(ProvenanceGateFailure::OfflineReplayBindingMismatch)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::DEFAULT_REGISTRY_URL;
    use crate::registry::artifact::RegistryMemberKind;

    fn sample_binding() -> RegistryApprovalBinding {
        RegistryApprovalBinding {
            source_id: "npm-team".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            package: "@acme/skills".to_owned(),
            version: "1.2.3".to_owned(),
            integrity: "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==".to_owned(),
            member_kind: RegistryMemberKind::Skill,
            member_id: "review-helper".to_owned(),
            member_path: "skills/review-helper".to_owned(),
        }
    }

    fn sample_policy(require_provenance: bool) -> RegistryPublisherPolicy {
        RegistryPublisherPolicy {
            require_provenance,
            allowed_issuers: Vec::new(),
            allowed_repositories: Vec::new(),
            allowed_workflows: Vec::new(),
            allowed_publishers: Vec::new(),
        }
    }

    fn sample_receipt(
        binding: &RegistryApprovalBinding,
        policy: &RegistryPublisherPolicy,
    ) -> ProvenanceVerificationReceipt {
        ProvenanceVerificationReceipt {
            artifact_integrity: binding.integrity.clone(),
            bundle_digest: format!("sha256:{}", "a".repeat(64)),
            member_identity: binding.user_ref(),
            member_path: binding.member_path.clone(),
            publisher_policy_digest: policy.policy_digest(),
            trust_generation: TrustGeneration {
                root_version: 10,
                targets_version: Some(4),
                snapshot_version: Some(12),
                timestamp_version: Some(100),
                expires_at_unix: 2_000_000_000,
                trust_root_digest: format!("sha256:{}", "b".repeat(64)),
            },
            verifier_id: "dalo-sigstore-v1".to_owned(),
            verified_at_unix: 1_900_000_000,
        }
    }

    #[test]
    fn invalid_provenance_should_always_block_and_never_degrade_to_absent() {
        let binding = sample_binding();
        let relaxed_policy = sample_policy(false);
        let invalid = ProvenanceAssessment {
            state: ProvenanceState::Invalid,
            freshness: TrustMetadataFreshness::Fresh,
            trust_generation: None,
            receipt: None,
            publisher_identity: None,
            diagnostic: Some("signature verification failed".to_owned()),
        };
        assert_eq!(
            evaluate_new_approval_provenance(&invalid, &binding, &relaxed_policy),
            Err(ProvenanceGateFailure::InvalidProvenance)
        );
    }

    #[test]
    fn unverified_attestation_fields_should_block_new_approvals() {
        let binding = sample_binding();
        let relaxed_policy = sample_policy(false);
        let unverified = ProvenanceAssessment {
            state: ProvenanceState::Unverified,
            freshness: TrustMetadataFreshness::Fresh,
            trust_generation: None,
            receipt: None,
            publisher_identity: None,
            diagnostic: Some("attestation present but not verified".to_owned()),
        };
        assert_eq!(
            evaluate_new_approval_provenance(&unverified, &binding, &relaxed_policy),
            Err(ProvenanceGateFailure::UnverifiedProvenance)
        );
    }

    #[test]
    fn new_approval_should_require_fresh_tuf_when_verified() {
        let binding = sample_binding();
        let policy = sample_policy(true);
        let receipt = sample_receipt(&binding, &policy);

        let stale = ProvenanceAssessment {
            state: ProvenanceState::Verified,
            freshness: TrustMetadataFreshness::Stale,
            trust_generation: Some(receipt.trust_generation.clone()),
            receipt: Some(receipt),
            publisher_identity: Some("https://github.com/acme/skills".to_owned()),
            diagnostic: None,
        };
        assert_eq!(
            evaluate_new_approval_provenance(&stale, &binding, &policy),
            Err(ProvenanceGateFailure::FreshTrustMetadataRequired)
        );

        let fresh = ProvenanceAssessment {
            freshness: TrustMetadataFreshness::Fresh,
            ..stale
        };
        assert!(evaluate_new_approval_provenance(&fresh, &binding, &policy).is_ok());
    }

    #[test]
    fn offline_replay_should_allow_unchanged_verified_tuple_and_reject_any_change() {
        let binding = sample_binding();
        let policy = sample_policy(true);
        let receipt = sample_receipt(&binding, &policy);
        let approval = RegistryApprovalRecord {
            binding: binding.clone(),
            publisher_policy_digest: Some(policy.policy_digest()),
            verification_receipt: Some(receipt.clone()),
            granted_at_unix: Some(1_900_000_000),
        };
        let stale_verified = ProvenanceAssessment {
            state: ProvenanceState::Verified,
            freshness: TrustMetadataFreshness::Stale,
            trust_generation: Some(receipt.trust_generation.clone()),
            receipt: Some(receipt.clone()),
            publisher_identity: Some("https://github.com/acme/skills".to_owned()),
            diagnostic: None,
        };

        assert!(
            evaluate_offline_replay_provenance(&stale_verified, &approval, &binding, &policy)
                .is_ok()
        );

        // Changing publisher policy rejects replay even if artifact bytes are identical.
        let mut stricter = policy.clone();
        stricter.allowed_repositories.push("acme/skills".to_owned());
        assert_eq!(
            evaluate_offline_replay_provenance(&stale_verified, &approval, &binding, &stricter),
            Err(ProvenanceGateFailure::OfflineReplayBindingMismatch)
        );

        // Changing version (even with identical integrity/member) rejects replay.
        let mut bumped = binding.clone();
        bumped.version = "1.2.4".to_owned();
        assert_eq!(
            evaluate_offline_replay_provenance(&stale_verified, &approval, &bumped, &policy),
            Err(ProvenanceGateFailure::OfflineReplayBindingMismatch)
        );

        // Changing trust generation or verifier ID in receipt rejects replay.
        let mut changed_receipt = receipt;
        changed_receipt.verifier_id = "dalo-sigstore-v2".to_owned();
        let changed_assessment = ProvenanceAssessment {
            receipt: Some(changed_receipt),
            ..stale_verified
        };
        assert_eq!(
            evaluate_offline_replay_provenance(&changed_assessment, &approval, &binding, &policy),
            Err(ProvenanceGateFailure::OfflineReplayBindingMismatch)
        );
    }
}
