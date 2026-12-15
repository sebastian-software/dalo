//! Integration tests for Issue #962: registry artifact, selection, schema migration,
//! provenance/freshness, and fail-closed activation contracts.

use std::collections::BTreeMap;
use std::fs;

use dalo::approval;
use dalo::catalog::{self, SOURCE_LOCK_SCHEMA_VERSION, SourceLock};
use dalo::config::{CONFIG_VERSION, DECLARATIVE_CONFIG_VERSION};
use dalo::error::DaloError;
use dalo::inventory::{SkillDelivery, SkillRecord, SourceInventory};
use dalo::lockfile::{
    LockDriftCode, LockedSkill, LockedSource, USER_LOCK_SCHEMA_VERSION, UserLock, build_user_lock,
    compare_user_lock,
};
use dalo::project;
use dalo::registry::{
    DEFAULT_REGISTRY_URL, DiscoveredRegistryMember, LockedRegistryArtifactRef,
    LockedRegistryMember, LockedRegistryMemberRef, LockedRegistryPackage,
    LockedRegistrySourceSummary, MetadataAcquisition, PackageVersionCandidate,
    ProvenanceAssessment, ProvenanceGateFailure, ProvenanceState, ProvenanceVerificationInput,
    ProvenanceVerificationReceipt, ProvenanceVerifier, RegistryApprovalBinding,
    RegistryApprovalRecord, RegistryAuthConfig, RegistryConstraintRequest, RegistryDiagnosticCode,
    RegistryMemberKind, RegistryPackageMetadata, RegistryPackageRequest, RegistryPublisherPolicy,
    RegistrySourceConfig, RegistrySourceLock, RegistryVersionMetadata, SelectedRegistryMember,
    TrustGeneration, TrustMetadataFreshness, UnavailableRegistryPipeline,
    evaluate_new_approval_provenance, evaluate_offline_replay_provenance, parse_package_manifest,
    resolve_source_package_versions,
};
use dalo::resolver::{ResolutionDiagnosticCode, ResolutionInput, resolve, resolve_from_config};
use dalo::source::{SourceConfig, SourceKind, source_provenance};
use dalo::store::{
    APPROVALS_SCHEMA_VERSION, ApprovalRecord, ApprovalsFile, StorePaths, init_store,
    read_approvals, read_config, read_user_lock, write_approvals, write_config, write_user_lock,
};
use dalo::store_migration;

const VALID_INTEGRITY_A: &str = "sha512-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
const VALID_INTEGRITY_B: &str = "sha512-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB==";

fn init_test_store() -> (tempfile::TempDir, StorePaths) {
    let temp = tempfile::tempdir().expect("tempdir should be created");
    let root = temp.path().join("store");
    init_store(root.clone(), false).expect("store should initialize");
    (temp, StorePaths::new(root))
}

fn sample_registry_source_config() -> RegistrySourceConfig {
    RegistrySourceConfig {
        registry: DEFAULT_REGISTRY_URL.to_owned(),
        scope: Some("@acme".to_owned()),
        packages: vec!["@acme/review".to_owned(), "@acme/lint".to_owned()],
        auth: Some(RegistryAuthConfig::Env {
            var: "NPM_TOKEN".to_owned(),
        }),
        channel: Some("latest".to_owned()),
        publisher_policy: RegistryPublisherPolicy {
            require_provenance: true,
            allowed_issuers: vec!["https://token.actions.githubusercontent.com".to_owned()],
            allowed_repositories: vec!["acme/agent-skills".to_owned()],
            allowed_workflows: Vec::new(),
            allowed_publishers: Vec::new(),
        },
        requests: vec![
            RegistryPackageRequest {
                package: "@acme/review".to_owned(),
                constraint: "^1.2.0".to_owned(),
                members: vec!["review-helper".to_owned()],
                requested_by: Some("user".to_owned()),
            },
            RegistryPackageRequest {
                package: "@acme/lint".to_owned(),
                constraint: "^2.0.0".to_owned(),
                members: vec!["lint-check".to_owned()],
                requested_by: Some("user".to_owned()),
            },
        ],
    }
}

fn sample_registry_source(paths: &StorePaths, id: &str, trusted: bool) -> SourceConfig {
    SourceConfig {
        id: id.to_owned(),
        kind: SourceKind::Registry,
        path: paths.sources_dir.join(id).join("registry"),
        subpath: None,
        priority: 20,
        namespace: None,
        enabled: true,
        trusted,
        url: None,
        branch: None,
        update_policy: None,
        selection: Vec::new(),
        declared_by: None,
        declared_ref: None,
        registry: Some(sample_registry_source_config()),
    }
}

#[test]
fn v3_declarative_config_reads_cleanly_without_triggering_v2_migration_and_future_schemas_fail_closed()
 {
    let (_temp, paths) = init_test_store();

    // Downgrade config.toml to Dalo 2.0 schema v3 (no registry sources).
    let mut cfg = read_config(&paths).unwrap();
    cfg.version = DECLARATIVE_CONFIG_VERSION;
    write_config(&paths, &cfg).unwrap();

    // v3 is accepted and keeps Dalo 2.0 declarative behavior without requiring `migrate-v2`.
    let read_back = read_config(&paths).unwrap();
    assert_eq!(read_back.version, DECLARATIVE_CONFIG_VERSION);
    let plan = store_migration::plan_v2_migration(&paths, None).unwrap();
    assert!(!plan.needs_migration);

    // Doctor reports the automatic v3 -> v4 upgrade rather than migrate-v2.
    let doctor = dalo::doctor::run_doctor(&paths.root);
    assert!(doctor.findings.iter().any(|f| {
        f.message
            .contains("`config.toml` is at schema version 3 and is read as 4")
    }));

    // Future schema versions fail closed across all four persisted files.
    fs::write(
        &paths.config_file,
        format!(
            "version = {}\nsources = []\n[settings]\nautosync = false\n",
            CONFIG_VERSION + 1
        ),
    )
    .unwrap();
    assert!(matches!(
        read_config(&paths),
        Err(DaloError::UnsupportedSchema {
            version: 5,
            supported: 4,
            ..
        })
    ));

    fs::write(
        &paths.source_lock_file,
        format!(
            "schema_version = {}\ncatalogs = []\n",
            SOURCE_LOCK_SCHEMA_VERSION + 1
        ),
    )
    .unwrap();
    assert!(matches!(
        catalog::read_source_lock(&paths),
        Err(DaloError::UnsupportedSchema {
            version: 5,
            supported: 4,
            ..
        })
    ));

    fs::write(
        &paths.lock_file,
        format!("schema_version = {}\n", USER_LOCK_SCHEMA_VERSION + 1),
    )
    .unwrap();
    assert!(matches!(
        read_user_lock(&paths),
        Err(DaloError::UnsupportedSchema {
            version: 8,
            supported: 7,
            ..
        })
    ));

    fs::write(
        &paths.approvals_file,
        format!(
            "schema_version = {}\napprovals = []\n",
            APPROVALS_SCHEMA_VERSION + 1
        ),
    )
    .unwrap();
    assert!(matches!(
        read_approvals(&paths),
        Err(DaloError::UnsupportedSchema {
            version: 3,
            supported: 2,
            ..
        })
    ));
}

#[test]
fn legacy_schema_versions_reject_registry_fields_fail_closed() {
    let (_temp, paths) = init_test_store();

    // config.toml v3 with kind = "registry" must fail closed.
    let mut cfg = read_config(&paths).unwrap();
    cfg.version = 3;
    cfg.sources
        .push(sample_registry_source(&paths, "npm", false));
    write_config(&paths, &cfg).unwrap();
    let err = read_config(&paths).unwrap_err();
    assert!(err.to_string().contains("requires `config.toml` version 4"));

    // config.toml v4 with trusted = true on registry source must fail closed.
    cfg.version = CONFIG_VERSION;
    cfg.sources.last_mut().unwrap().trusted = true;
    write_config(&paths, &cfg).unwrap();
    let err = read_config(&paths).unwrap_err();
    assert!(err.to_string().contains("cannot set `trusted = true`"));

    // source-lock.toml v3 with [[registries]] must fail closed.
    let lock = SourceLock {
        schema_version: 3,
        catalogs: Vec::new(),
        registries: vec![RegistrySourceLock {
            source_id: "npm".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            channel: None,
            packages: Vec::new(),
            selected: Vec::new(),
        }],
    };
    catalog::write_source_lock(&paths, &lock).unwrap();
    assert!(catalog::read_source_lock(&paths).is_err());

    // lock.toml v6 with kind = "registry" must fail closed.
    let mut user_lock = UserLock::empty();
    user_lock.schema_version = 6;
    user_lock.sources.push(LockedSource {
        id: "npm".to_owned(),
        kind: SourceKind::Registry,
        path: paths.sources_dir.join("npm/registry"),
        subpath: None,
        commit: None,
        registry: Some(LockedRegistrySourceSummary {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            packages: Vec::new(),
        }),
    });
    write_user_lock(&paths, &user_lock).unwrap();
    assert!(read_user_lock(&paths).is_err());

    // approvals.toml v1 with [[registry_approvals]] must fail closed.
    let approvals = ApprovalsFile {
        schema_version: 1,
        approvals: Vec::new(),
        registry_approvals: vec![RegistryApprovalRecord {
            binding: RegistryApprovalBinding {
                source_id: "npm".to_owned(),
                registry: DEFAULT_REGISTRY_URL.to_owned(),
                package: "@acme/review".to_owned(),
                version: "1.2.0".to_owned(),
                integrity: VALID_INTEGRITY_A.to_owned(),
                member_kind: RegistryMemberKind::Skill,
                member_id: "review-helper".to_owned(),
                member_path: "skills/review-helper".to_owned(),
            },
            publisher_policy_digest: None,
            verification_receipt: None,
            granted_at_unix: Some(1_700_000_000),
        }],
    };
    write_approvals(&paths, &approvals).unwrap();
    assert!(read_approvals(&paths).is_err());
}

#[test]
fn multi_package_registry_source_round_trips_without_git_commits_and_preserves_package_identity() {
    let (_temp, paths) = init_test_store();

    // Write valid v4 config with a multi-package registry source.
    let mut cfg = read_config(&paths).unwrap();
    cfg.sources
        .push(sample_registry_source(&paths, "acme-npm", false));
    write_config(&paths, &cfg).unwrap();
    let parsed_cfg = read_config(&paths).unwrap();
    let reg_source = parsed_cfg
        .sources
        .iter()
        .find(|s| s.id == "acme-npm")
        .unwrap();
    assert_eq!(reg_source.kind, SourceKind::Registry);
    assert!(!reg_source.trusted);
    assert_eq!(
        reg_source.registry.as_ref().unwrap().effective_channel(),
        "latest"
    );

    // Provenance never invents a Git commit for a registry source.
    let source_lock = SourceLock {
        schema_version: SOURCE_LOCK_SCHEMA_VERSION,
        catalogs: Vec::new(),
        registries: vec![RegistrySourceLock {
            source_id: "acme-npm".to_owned(),
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            channel: Some("latest".to_owned()),
            packages: vec![
                LockedRegistryPackage {
                    package: "@acme/review".to_owned(),
                    version: "1.2.3".to_owned(),
                    registry: DEFAULT_REGISTRY_URL.to_owned(),
                    tarball_url: format!("{DEFAULT_REGISTRY_URL}/@acme/review/-/review-1.2.3.tgz"),
                    integrity: VALID_INTEGRITY_A.to_owned(),
                    content_digest: Some(format!("sha256:{}", "1".repeat(64))),
                    provenance: Some(ProvenanceAssessment {
                        state: ProvenanceState::Unverified,
                        freshness: TrustMetadataFreshness::Stale,
                        trust_generation: None,
                        receipt: None,
                        publisher_identity: None,
                        diagnostic: Some("attestation not yet verified".to_owned()),
                    }),
                    members: vec![LockedRegistryMember {
                        kind: RegistryMemberKind::Skill,
                        member_id: "review-helper".to_owned(),
                        relative_path: "skills/review-helper".to_owned(),
                        content_hash: format!("sha256:{}", "2".repeat(64)),
                    }],
                },
                LockedRegistryPackage {
                    package: "@acme/lint".to_owned(),
                    version: "2.0.1".to_owned(),
                    registry: DEFAULT_REGISTRY_URL.to_owned(),
                    tarball_url: format!("{DEFAULT_REGISTRY_URL}/@acme/lint/-/lint-2.0.1.tgz"),
                    integrity: VALID_INTEGRITY_B.to_owned(),
                    content_digest: None,
                    provenance: Some(ProvenanceAssessment {
                        state: ProvenanceState::Absent,
                        freshness: TrustMetadataFreshness::Fresh,
                        trust_generation: None,
                        receipt: None,
                        publisher_identity: None,
                        diagnostic: None,
                    }),
                    members: vec![
                        LockedRegistryMember {
                            kind: RegistryMemberKind::Skill,
                            member_id: "lint-check".to_owned(),
                            relative_path: "skills/lint-check".to_owned(),
                            content_hash: format!("sha256:{}", "3".repeat(64)),
                        },
                        LockedRegistryMember {
                            kind: RegistryMemberKind::InstructionPack,
                            member_id: "lint-rules".to_owned(),
                            relative_path: "INSTRUCTIONS.md".to_owned(),
                            content_hash: format!("sha256:{}", "4".repeat(64)),
                        },
                    ],
                },
            ],
            selected: vec![
                SelectedRegistryMember {
                    source_id: "acme-npm".to_owned(),
                    package: "@acme/review".to_owned(),
                    kind: RegistryMemberKind::Skill,
                    member_id: "review-helper".to_owned(),
                    relative_path: "skills/review-helper".to_owned(),
                },
                SelectedRegistryMember {
                    source_id: "acme-npm".to_owned(),
                    package: "@acme/lint".to_owned(),
                    kind: RegistryMemberKind::Skill,
                    member_id: "lint-check".to_owned(),
                    relative_path: "skills/lint-check".to_owned(),
                },
            ],
        }],
    };
    catalog::write_source_lock(&paths, &source_lock).unwrap();
    let round_tripped = catalog::read_source_lock(&paths).unwrap();
    assert_eq!(round_tripped, source_lock);

    // Ensure auth tokens/references are NEVER serialized into source-lock.toml.
    let raw_source_lock = fs::read_to_string(&paths.source_lock_file).unwrap();
    assert!(!raw_source_lock.contains("NPM_TOKEN"));
    assert!(!raw_source_lock.contains("commit"));

    let prov = source_provenance(reg_source, Some(&round_tripped));
    assert_eq!(prov.resolved_commit, None);
    assert_eq!(prov.checkout_commit, None);
    assert_eq!(prov.origin_url.as_deref(), Some(DEFAULT_REGISTRY_URL));

    // UserLock records registry source coordinates without inventing a Git commit,
    // and drift detection flags registry artifact changes cleanly.
    let live = resolve_from_config(&parsed_cfg, Vec::new());
    let built_lock = build_user_lock(&parsed_cfg.sources, &live.resolution, None, None);
    let locked_reg = built_lock
        .sources
        .iter()
        .find(|s| s.id == "acme-npm")
        .unwrap();
    assert_eq!(locked_reg.commit, None);
    assert!(locked_reg.registry.is_some());

    let mut modified_lock = built_lock.clone();
    modified_lock
        .sources
        .iter_mut()
        .find(|s| s.id == "acme-npm")
        .unwrap()
        .registry
        .as_mut()
        .unwrap()
        .packages
        .push(LockedRegistryArtifactRef {
            package: "@acme/review".to_owned(),
            version: "1.2.3".to_owned(),
            integrity: VALID_INTEGRITY_A.to_owned(),
        });
    modified_lock.active_skills.push(LockedSkill {
        source_ref: "acme-npm:review-helper".to_owned(),
        slot_name: "review-helper".to_owned(),
        id: None,
        source_id: "acme-npm".to_owned(),
        source_kind: SourceKind::Registry,
        delivery: None,
        registry: Some(LockedRegistryMemberRef {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            package: "@acme/review".to_owned(),
            version: "1.2.3".to_owned(),
            integrity: VALID_INTEGRITY_A.to_owned(),
            member_kind: RegistryMemberKind::Skill,
            member_id: "review-helper".to_owned(),
            member_path: "skills/review-helper".to_owned(),
        }),
        reason: None,
    });
    let drift = compare_user_lock(&built_lock, &modified_lock);
    assert!(drift.iter().any(|entry| {
        entry.code == LockDriftCode::RegistryArtifactChanged && entry.subject == "acme-npm"
    }));
}

#[test]
fn unsupported_registry_paths_cannot_activate_through_trusted_source_or_broad_approval_shortcuts() {
    let (_temp, paths) = init_test_store();

    // Even if a caller builds an in-memory SourceConfig with `trusted: true` and passes
    // broad `source`, `author`, `org`, and `skill` approvals, pure `resolve()` MUST NOT
    // activate any registry skill.
    let reg_source = sample_registry_source(&paths, "npm", true);
    let inventory = SourceInventory {
        source_id: "npm".to_owned(),
        skills: vec![SkillRecord {
            source_id: "npm".to_owned(),
            source_ref: "npm:review-helper".to_owned(),
            slot_name: "review-helper".to_owned(),
            id: Some("review-helper".to_owned()),
            description: Some("Review".to_owned()),
            compatibility: None,
            path: paths.sources_dir.join("npm/registry/skills/review-helper"),
            skill_file: paths
                .sources_dir
                .join("npm/registry/skills/review-helper/SKILL.md"),
            owners: vec!["acme".to_owned()],
            tags: Vec::new(),
            requires: Vec::new(),
            delivery: SkillDelivery::Direct,
            metadata: BTreeMap::new(),
            binaries: Vec::new(),
        }],
        agents: Vec::new(),
        plugins: Vec::new(),
        warnings: Vec::new(),
        agent_warnings: Vec::new(),
        plugin_warnings: Vec::new(),
    };

    let resolution = resolve(&ResolutionInput {
        sources: &[reg_source],
        inventories: vec![inventory],
        approvals: vec![
            ApprovalRecord::granted("source".to_owned(), "npm".to_owned()),
            ApprovalRecord::granted("author".to_owned(), "npm:acme".to_owned()),
            ApprovalRecord::granted("org".to_owned(), "npm:acme".to_owned()),
            ApprovalRecord::granted("skill".to_owned(), "npm:review-helper".to_owned()),
        ],
    });
    assert!(
        resolution.active_skills.is_empty(),
        "registry skills must never activate via trusted-source or broad approval shortcuts"
    );
    assert!(resolution.diagnostics.iter().any(|diag| {
        diag.code == ResolutionDiagnosticCode::RegistryActivationBlocked
            && diag.code.requires_review()
    }));

    // CLI approval operations must explicitly reject broad source/author/org approvals on registry sources.
    let mut cfg = read_config(&paths).unwrap();
    cfg.sources
        .push(sample_registry_source(&paths, "npm", false));
    write_config(&paths, &cfg).unwrap();

    assert!(approval::grant(&paths, "source", "npm", false).is_err());
    assert!(approval::grant(&paths, "author", "npm:acme", false).is_err());
    assert!(approval::grant(&paths, "org", "npm:acme", false).is_err());
    assert!(approval::grant(&paths, "skill", "npm:review-helper", false).is_err());

    // Live resolve_from_config and doctor must both surface registry activation as blocked.
    let live = resolve_from_config(&cfg, Vec::new());
    assert!(live.resolution.active_skills.is_empty());
    assert!(live.scans.iter().any(|scan| {
        scan.source.id == "npm"
            && scan
                .error
                .as_deref()
                .is_some_and(|msg| msg.contains("not enabled in this build"))
    }));

    let doctor = dalo::doctor::run_doctor(&paths.root);
    assert!(doctor.summary.errors > 0);
    assert!(
        doctor
            .findings
            .iter()
            .any(|finding| { finding.message.contains("registry source `npm` is blocked") })
    );

    // Project declarations remain governed by ADR 0010 and reject registry fields fail-closed.
    let project_temp = tempfile::tempdir().unwrap();
    fs::write(
        project_temp.path().join(project::MANIFEST),
        r#"schema_version = 3
approval = "declaration"
targets = ["claude"]

[[source]]
id = "npm"
kind = "registry"
registry = "https://registry.npmjs.org"
packages = ["@acme/review"]
skills = ["review-helper"]
"#,
    )
    .unwrap();
    assert!(
        project::Project::new(project_temp.path())
            .unwrap()
            .manifest()
            .is_err()
    );
}

#[test]
fn downstream_narrow_seams_work_end_to_end_with_stub_implementations() {
    struct StubMetadata;
    impl MetadataAcquisition for StubMetadata {
        fn fetch_package_metadata(
            &self,
            source: &RegistrySourceConfig,
            package: &str,
        ) -> dalo::DaloResult<RegistryPackageMetadata> {
            Ok(RegistryPackageMetadata {
                registry: source.registry.clone(),
                package: package.to_owned(),
                dist_tags: BTreeMap::from([("latest".to_owned(), "1.3.0".to_owned())]),
                versions: BTreeMap::from([(
                    "1.3.0".to_owned(),
                    RegistryVersionMetadata {
                        version: "1.3.0".to_owned(),
                        tarball_url: format!("{}/{package}/-/pkg-1.3.0.tgz", source.registry),
                        integrity: VALID_INTEGRITY_A.to_owned(),
                        has_attestations_hint: true,
                        deprecated: None,
                    },
                )]),
            })
        }
    }

    struct StubVerifier;
    impl ProvenanceVerifier for StubVerifier {
        fn verify(&self, input: &ProvenanceVerificationInput<'_>) -> ProvenanceAssessment {
            match (input.attestation_bundle, input.trust_generation) {
                (None, _) => ProvenanceAssessment {
                    state: ProvenanceState::Absent,
                    freshness: TrustMetadataFreshness::Fresh,
                    trust_generation: None,
                    receipt: None,
                    publisher_identity: None,
                    diagnostic: None,
                },
                (Some(bundle), Some(trust_gen)) if bundle == b"valid-sigstore-bundle" => {
                    let freshness = trust_gen.freshness_at(input.now_unix);
                    ProvenanceAssessment {
                        state: ProvenanceState::Verified,
                        freshness,
                        trust_generation: Some(trust_gen.clone()),
                        receipt: Some(ProvenanceVerificationReceipt {
                            artifact_integrity: input.binding.integrity.clone(),
                            bundle_digest: format!("sha256:{}", "c".repeat(64)),
                            member_identity: input.binding.user_ref(),
                            member_path: input.binding.member_path.clone(),
                            publisher_policy_digest: input.policy.policy_digest(),
                            trust_generation: trust_gen.clone(),
                            verifier_id: "stub-sigstore-v1".to_owned(),
                            verified_at_unix: input.now_unix,
                        }),
                        publisher_identity: Some("acme/agent-skills".to_owned()),
                        diagnostic: None,
                    }
                }
                (Some(_), _) => ProvenanceAssessment {
                    state: ProvenanceState::Invalid,
                    freshness: TrustMetadataFreshness::Fresh,
                    trust_generation: input.trust_generation.cloned(),
                    receipt: None,
                    publisher_identity: None,
                    diagnostic: Some("invalid signature".to_owned()),
                },
            }
        }
    }

    // Default pipeline fails closed until #967 lands.
    let cfg = sample_registry_source_config();
    assert!(
        UnavailableRegistryPipeline
            .fetch_package_metadata(&cfg, "@acme/review")
            .is_err()
    );

    // Downstream #963 metadata seam + #965 manifest contract + selection + #964 verification seam compose cleanly.
    let meta = StubMetadata
        .fetch_package_metadata(&cfg, "@acme/review")
        .unwrap();
    let version_meta = &meta.versions["1.3.0"];
    assert!(version_meta.has_attestations_hint);

    let manifest = parse_package_manifest(br#"{"name":"@acme/review","version":"1.3.0"}"#).unwrap();
    assert!(manifest.dalo.is_none());

    let available = BTreeMap::from([(
        "@acme/review".to_owned(),
        vec![PackageVersionCandidate {
            package: "@acme/review".to_owned(),
            version: manifest.version,
            integrity: version_meta.integrity.clone(),
            tarball_url: version_meta.tarball_url.clone(),
            members: vec![DiscoveredRegistryMember {
                kind: RegistryMemberKind::Skill,
                member_id: "review-helper".to_owned(),
                relative_path: "skills/review-helper".to_owned(),
                content_hash: format!("sha256:{}", "d".repeat(64)),
            }],
        }],
    )]);
    let resolved = resolve_source_package_versions(
        "acme-npm",
        &cfg,
        &[RegistryConstraintRequest {
            package: "@acme/review".to_owned(),
            constraint: "^1.2.0".parse().unwrap(),
            members: vec!["review-helper".to_owned()],
            requested_by: "user".to_owned(),
        }],
        &available,
    )
    .unwrap();
    assert_eq!(
        resolved.packages["@acme/review"].version.to_string(),
        "1.3.0"
    );

    let binding = RegistryApprovalBinding {
        source_id: "acme-npm".to_owned(),
        registry: cfg.registry.clone(),
        package: "@acme/review".to_owned(),
        version: "1.3.0".to_owned(),
        integrity: version_meta.integrity.clone(),
        member_kind: RegistryMemberKind::Skill,
        member_id: "review-helper".to_owned(),
        member_path: "skills/review-helper".to_owned(),
    };
    let trust_gen = TrustGeneration {
        root_version: 5,
        targets_version: Some(2),
        snapshot_version: Some(9),
        timestamp_version: Some(40),
        expires_at_unix: 2_000_000_000,
        trust_root_digest: format!("sha256:{}", "e".repeat(64)),
    };

    // Fresh verification permits new approval.
    let fresh = StubVerifier.verify(&ProvenanceVerificationInput {
        binding: &binding,
        artifact_bytes: b"tarball-bytes",
        attestation_bundle: Some(b"valid-sigstore-bundle"),
        trust_generation: Some(&trust_gen),
        policy: &cfg.publisher_policy,
        now_unix: 1_900_000_000,
    });
    assert!(evaluate_new_approval_provenance(&fresh, &binding, &cfg.publisher_policy).is_ok());

    // Record exact approval in approvals.toml v2 and round-trip.
    let (_temp, paths) = init_test_store();
    let record = RegistryApprovalRecord {
        binding: binding.clone(),
        publisher_policy_digest: Some(cfg.publisher_policy.policy_digest()),
        verification_receipt: fresh.receipt,
        granted_at_unix: Some(1_900_000_000),
    };
    let mut approvals = read_approvals(&paths).unwrap();
    approvals.registry_approvals.push(record.clone());
    write_approvals(&paths, &approvals).unwrap();
    let reloaded = read_approvals(&paths).unwrap();
    assert_eq!(reloaded.schema_version, APPROVALS_SCHEMA_VERSION);
    assert_eq!(reloaded.registry_approvals, vec![record.clone()]);

    // ApprovalListReport stays at JSON schema version 1 while surfacing registry_approvals additively.
    let list_report = approval::list(&paths).unwrap();
    assert_eq!(list_report.schema_version, 1);
    assert_eq!(list_report.registry_approvals.len(), 1);

    // After TUF expiry: new approval is blocked, but historical offline replay of the exact
    // already-approved tuple succeeds!
    let stale = StubVerifier.verify(&ProvenanceVerificationInput {
        binding: &binding,
        artifact_bytes: b"tarball-bytes",
        attestation_bundle: Some(b"valid-sigstore-bundle"),
        trust_generation: Some(&trust_gen),
        policy: &cfg.publisher_policy,
        now_unix: 2_100_000_000,
    });
    assert_eq!(stale.freshness, TrustMetadataFreshness::Stale);
    assert_eq!(
        evaluate_new_approval_provenance(&stale, &binding, &cfg.publisher_policy),
        Err(ProvenanceGateFailure::FreshTrustMetadataRequired)
    );
    assert!(
        evaluate_offline_replay_provenance(&stale, &record, &binding, &cfg.publisher_policy)
            .is_ok()
    );

    // Tampered bundle produces Invalid provenance and blocks even offline replay.
    let invalid = StubVerifier.verify(&ProvenanceVerificationInput {
        binding: &binding,
        artifact_bytes: b"tarball-bytes",
        attestation_bundle: Some(b"tampered-bundle"),
        trust_generation: Some(&trust_gen),
        policy: &cfg.publisher_policy,
        now_unix: 2_100_000_000,
    });
    assert_eq!(invalid.state, ProvenanceState::Invalid);
    assert_eq!(
        evaluate_offline_replay_provenance(&invalid, &record, &binding, &cfg.publisher_policy),
        Err(ProvenanceGateFailure::InvalidProvenance)
    );

    // Empty version intersection diagnostic check.
    let conflict = resolve_source_package_versions(
        "acme-npm",
        &cfg,
        &[
            RegistryConstraintRequest {
                package: "@acme/review".to_owned(),
                constraint: "^1.0.0".parse().unwrap(),
                members: vec!["review-helper".to_owned()],
                requested_by: "a".to_owned(),
            },
            RegistryConstraintRequest {
                package: "@acme/review".to_owned(),
                constraint: "^2.0.0".parse().unwrap(),
                members: vec!["review-helper".to_owned()],
                requested_by: "b".to_owned(),
            },
        ],
        &available,
    )
    .unwrap_err();
    assert_eq!(
        conflict[0].code,
        RegistryDiagnosticCode::EmptyVersionIntersection
    );
}
