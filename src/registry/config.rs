//! Typed registry source configuration, URL normalization, and publisher policy.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::digest::{hash_framed, hex as hex_digest};
use crate::error::{DaloError, DaloResult};
use crate::inventory::is_valid_slot_name;
use crate::registry::artifact::{RegistryMemberKind, RegistryPackageRequest};
use crate::registry::version::SemVer;
use crate::registry::{
    DEFAULT_REGISTRY_URL, PACK_INSTRUCTIONS_FILENAME, SUPPORTED_PACKAGE_SKILL_ROOT,
};

/// Maximum npm package name length per npm naming rules.
pub const MAX_PACKAGE_NAME_LENGTH: usize = 214;

fn default_registry_url() -> String {
    DEFAULT_REGISTRY_URL.to_owned()
}

/// Credential reference for a registry source.
///
/// Auth references live only in `config.toml` and are never persisted in
/// `source-lock.toml`, `lock.toml`, or `approvals.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RegistryAuthConfig {
    /// Read a bearer token from an environment variable at acquisition time.
    Env {
        /// Environment variable name, never the raw token value.
        var: String,
    },
    /// Look up registry credentials from an `.npmrc` file for the normalized registry URL.
    Npmrc {
        /// Optional explicit `.npmrc` path; when omitted, standard resolution applies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
    },
}

impl RegistryAuthConfig {
    /// Validate that the auth reference does not carry malformed names or unsafe values.
    pub fn validate(&self) -> DaloResult<()> {
        match self {
            Self::Env { var } => validate_env_var_name(var),
            Self::Npmrc { path } => {
                if let Some(path) = path
                    && path.as_os_str().is_empty()
                {
                    return Err(DaloError::InvalidArgument {
                        reason: "registry npmrc path must not be empty".to_owned(),
                    });
                }
                Ok(())
            }
        }
    }
}

/// Publisher and provenance verification policy for a registry source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RegistryPublisherPolicy {
    /// Require cryptographically verified provenance before activation or new approval.
    pub require_provenance: bool,
    /// Optional allowlist of verified OIDC issuers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_issuers: Vec<String>,
    /// Optional allowlist of verified source repository identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_repositories: Vec<String>,
    /// Optional allowlist of verified build workflow references.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_workflows: Vec<String>,
    /// Optional allowlist of verified registry publisher identities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_publishers: Vec<String>,
}

impl RegistryPublisherPolicy {
    /// Return whether no publisher constraints or provenance requirement are configured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.require_provenance
            && self.allowed_issuers.is_empty()
            && self.allowed_repositories.is_empty()
            && self.allowed_workflows.is_empty()
            && self.allowed_publishers.is_empty()
    }

    /// Whether any publisher identity constraint is set, which implicitly requires verified provenance.
    #[must_use]
    pub fn has_identity_constraints(&self) -> bool {
        !self.allowed_issuers.is_empty()
            || !self.allowed_repositories.is_empty()
            || !self.allowed_workflows.is_empty()
            || !self.allowed_publishers.is_empty()
    }

    /// Whether this policy requires verified provenance for approval and activation.
    #[must_use]
    pub fn effectively_requires_provenance(&self) -> bool {
        self.require_provenance || self.has_identity_constraints()
    }

    /// Validate all configured policy entries.
    pub fn validate(&self) -> DaloResult<()> {
        validate_policy_entries("allowed_issuers", &self.allowed_issuers)?;
        validate_policy_entries("allowed_repositories", &self.allowed_repositories)?;
        validate_policy_entries("allowed_workflows", &self.allowed_workflows)?;
        validate_policy_entries("allowed_publishers", &self.allowed_publishers)?;
        Ok(())
    }

    /// Canonical SHA-256 digest (`sha256:<hex>`) binding verification receipts to this exact policy.
    #[must_use]
    pub fn policy_digest(&self) -> String {
        let mut hasher = Sha256::new();
        hash_framed(&mut hasher, b"dalo-registry-publisher-policy-v1");
        hasher.update([u8::from(self.require_provenance)]);
        hash_sorted_list(&mut hasher, b"issuers", &self.allowed_issuers);
        hash_sorted_list(&mut hasher, b"repositories", &self.allowed_repositories);
        hash_sorted_list(&mut hasher, b"workflows", &self.allowed_workflows);
        hash_sorted_list(&mut hasher, b"publishers", &self.allowed_publishers);
        format!("sha256:{}", hex_digest(&hasher.finalize()))
    }
}

fn validate_policy_entries(field: &str, entries: &[String]) -> DaloResult<()> {
    let mut seen = BTreeSet::new();
    for entry in entries {
        if entry.trim().is_empty()
            || entry != entry.trim()
            || entry.chars().any(char::is_control)
            || !seen.insert(entry.as_str())
        {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "registry publisher_policy.{field} contains an invalid or duplicate entry `{entry}`"
                ),
            });
        }
    }
    Ok(())
}

fn hash_sorted_list(hasher: &mut Sha256, label: &[u8], values: &[String]) {
    let mut sorted = values.iter().map(String::as_str).collect::<Vec<_>>();
    sorted.sort_unstable();
    sorted.dedup();
    hash_framed(hasher, label);
    hasher.update((sorted.len() as u64).to_le_bytes());
    for value in sorted {
        hash_framed(hasher, value.as_bytes());
    }
}

/// Typed configuration for one `kind = "registry"` source in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistrySourceConfig {
    /// Normalized HTTPS registry base URL (defaults to `https://registry.npmjs.org`).
    #[serde(default = "default_registry_url")]
    pub registry: String,
    /// Optional npm scope (such as `@acme`) that bounds packages from this source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Explicit package allowlist for this source. Required when `scope` is absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<String>,
    /// Optional credential reference (never persisted in lockfiles).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<RegistryAuthConfig>,
    /// Optional dist-tag channel (effective default is `"latest"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Optional publisher and provenance verification policy.
    #[serde(default, skip_serializing_if = "RegistryPublisherPolicy::is_empty")]
    pub publisher_policy: RegistryPublisherPolicy,
    /// Optional explicit package version/member requests configured for this source.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<RegistryPackageRequest>,
}

impl RegistrySourceConfig {
    /// Effective dist-tag channel for metadata lookup when no explicit version pin overrides it.
    #[must_use]
    pub fn effective_channel(&self) -> &str {
        self.channel.as_deref().unwrap_or("latest")
    }

    /// Return whether `package` is allowed by this source's scope and explicit package list.
    #[must_use]
    pub fn allows_package(&self, package: &str) -> bool {
        let scope_ok = self.scope.as_deref().is_none_or(|scope| {
            package
                .strip_prefix(scope)
                .is_some_and(|rest| rest.starts_with('/'))
        });
        if !scope_ok {
            return false;
        }
        if self.packages.is_empty() {
            self.scope.is_some()
        } else {
            self.packages.iter().any(|allowed| allowed == package)
        }
    }

    /// Validate all registry source configuration invariants, failing closed on ambiguity or invalid fields.
    pub fn validate(&self) -> DaloResult<()> {
        let normalized = normalize_registry_url(&self.registry)?;
        if normalized != self.registry {
            return Err(DaloError::InvalidArgument {
                reason: format!(
                    "registry URL `{}` must be normalized as `{normalized}`",
                    self.registry
                ),
            });
        }
        if let Some(scope) = &self.scope {
            validate_scope(scope)?;
        }
        if self.scope.is_none() && self.packages.is_empty() {
            return Err(DaloError::InvalidArgument {
                reason:
                    "registry source must declare a `scope`, an explicit `packages` list, or both"
                        .to_owned(),
            });
        }
        let mut seen_packages = BTreeSet::new();
        for package in &self.packages {
            validate_package_name(package)?;
            if !seen_packages.insert(package.as_str()) {
                return Err(DaloError::InvalidArgument {
                    reason: format!("duplicate package `{package}` in registry source config"),
                });
            }
            if let Some(scope) = &self.scope
                && !package
                    .strip_prefix(scope.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "registry package `{package}` does not belong to configured scope `{scope}`"
                    ),
                });
            }
        }
        if let Some(auth) = &self.auth {
            auth.validate()?;
        }
        if let Some(channel) = &self.channel {
            validate_dist_tag(channel)?;
        }
        self.publisher_policy.validate()?;
        let mut seen_requests = BTreeSet::new();
        for request in &self.requests {
            request.validate()?;
            if !self.allows_package(&request.package) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "registry request for package `{}` is outside the configured scope/packages set",
                        request.package
                    ),
                });
            }
            let key = (
                request.package.as_str(),
                request.constraint.as_str(),
                request.requested_by.as_deref().unwrap_or(""),
            );
            if !seen_requests.insert(key) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "duplicate registry package request for `{}` (`{}`)",
                        request.package, request.constraint
                    ),
                });
            }
        }
        Ok(())
    }
}

/// Normalize and validate an HTTPS registry base URL.
///
/// Enforces HTTPS, forbids embedded credentials, query strings, fragments, and
/// path traversal segments, lowercases scheme and host, removes the default
/// `:443` port, and strips trailing slashes.
pub fn normalize_registry_url(raw: &str) -> DaloResult<String> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw
            .chars()
            .any(|ch| ch.is_control() || ch.is_ascii_whitespace())
    {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry URL `{raw}`: must not be empty or contain whitespace/control characters"
            ),
        });
    }
    let Some(scheme_sep) = raw.find("://") else {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: must start with `https://`"),
        });
    };
    let scheme = &raw[..scheme_sep];
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "unsupported registry URL scheme in `{raw}`: only `https://` registries are allowed"
            ),
        });
    }
    let rest = &raw[scheme_sep + 3..];
    if rest.contains('?') || rest.contains('#') || rest.contains('\\') {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry URL `{raw}`: query strings, fragments, and backslashes are not allowed"
            ),
        });
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: missing host"),
        });
    }
    if authority.contains('@') {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry URL `{raw}`: embedded credentials are not allowed; use `auth` instead"
            ),
        });
    }

    let (host, port) = split_host_port(authority, raw)?;
    if host.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: host must not be empty"),
        });
    }
    let normalized_host = host.to_ascii_lowercase();
    let normalized_authority = match port {
        None | Some("443") => normalized_host,
        Some(port) => format!("{normalized_host}:{port}"),
    };

    let trimmed_path = path.trim_end_matches('/');
    if !trimmed_path.is_empty() {
        for segment in trimmed_path.split('/').skip(1) {
            if segment.is_empty() || segment == "." || segment == ".." {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "invalid registry URL `{raw}`: path must not contain empty, `.`, or `..` segments"
                    ),
                });
            }
        }
    }

    Ok(format!("https://{normalized_authority}{trimmed_path}"))
}

fn split_host_port<'a>(authority: &'a str, raw: &str) -> DaloResult<(&'a str, Option<&'a str>)> {
    if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some(end_bracket) = after_bracket.find(']') else {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid registry URL `{raw}`: unclosed IPv6 host bracket"),
            });
        };
        let host = &authority[..=end_bracket + 1];
        let trailing = &after_bracket[end_bracket + 1..];
        if trailing.is_empty() {
            return Ok((host, None));
        }
        let Some(port) = trailing.strip_prefix(':') else {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid registry URL `{raw}`: unexpected characters after host"),
            });
        };
        validate_port(port, raw)?;
        return Ok((host, Some(port)));
    }

    let mut parts = authority.split(':');
    let host = parts.next().unwrap_or("");
    let port = parts.next();
    if parts.next().is_some() {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: multiple `:` in host authority"),
        });
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.contains("..")
    {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: malformed host `{host}`"),
        });
    }
    if let Some(port) = port {
        validate_port(port, raw)?;
    }
    Ok((host, port))
}

fn validate_port(port: &str, raw: &str) -> DaloResult<()> {
    let parsed = port
        .parse::<u16>()
        .map_err(|_| DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: invalid port `{port}`"),
        })?;
    if parsed == 0 {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry URL `{raw}`: port must be non-zero"),
        });
    }
    Ok(())
}

/// Validate an npm scope (`@scope`).
pub fn validate_scope(scope: &str) -> DaloResult<()> {
    let Some(segment) = scope.strip_prefix('@') else {
        return Err(DaloError::InvalidArgument {
            reason: format!("registry scope `{scope}` must start with `@`"),
        });
    };
    if !is_valid_package_segment(segment) {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry scope `{scope}`: scope must use lowercase ASCII letters, digits, `-`, `_`, or `.`"
            ),
        });
    }
    Ok(())
}

/// Validate an npm-compatible package name (`name` or `@scope/name`).
pub fn validate_package_name(name: &str) -> DaloResult<()> {
    if name.is_empty() || name.len() > MAX_PACKAGE_NAME_LENGTH {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid package name `{name}`: must be between 1 and {MAX_PACKAGE_NAME_LENGTH} characters"
            ),
        });
    }
    if let Some(rest) = name.strip_prefix('@') {
        let mut parts = rest.split('/');
        let (Some(scope), Some(pkg), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid scoped package name `{name}`: expected `@scope/package`"),
            });
        };
        if !is_valid_package_segment(scope) || !is_valid_package_segment(pkg) {
            return Err(DaloError::InvalidArgument {
                reason: format!("invalid scoped package name `{name}`"),
            });
        }
        return Ok(());
    }
    if name.contains('/') || !is_valid_package_segment(name) {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid package name `{name}`"),
        });
    }
    Ok(())
}

fn is_valid_package_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.starts_with('.')
        && !segment.starts_with('_')
        && segment.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || byte == b'-'
                || byte == b'_'
                || byte == b'.'
        })
}

/// Validate a registry dist-tag / channel name (such as `latest` or `next`).
pub fn validate_dist_tag(tag: &str) -> DaloResult<()> {
    if tag.is_empty()
        || tag != tag.trim()
        || tag.chars().any(|ch| {
            ch.is_control()
                || ch.is_ascii_whitespace()
                || matches!(ch, '/' | '\\' | ':' | '@' | '?' | '#')
        })
    {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry dist-tag `{tag}`"),
        });
    }
    if tag.parse::<SemVer>().is_ok() {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry dist-tag `{tag}`: dist-tag names must not be valid SemVer versions"
            ),
        });
    }
    Ok(())
}

/// Validate an environment variable name used for registry auth references.
pub fn validate_env_var_name(var: &str) -> DaloResult<()> {
    let mut bytes = var.bytes();
    let Some(first) = bytes.next() else {
        return Err(DaloError::InvalidArgument {
            reason: "registry auth env var name must not be empty".to_owned(),
        });
    };
    let valid_first = first.is_ascii_uppercase() || first == b'_';
    let valid_rest =
        bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_');
    if !valid_first || !valid_rest {
        return Err(DaloError::InvalidArgument {
            reason: format!(
                "invalid registry auth env var `{var}`: use an uppercase ASCII identifier matching `[A-Z_][A-Z0-9_]*`"
            ),
        });
    }
    Ok(())
}

/// Validate a package-relative member path against the pnpm-compatible skill layout
/// (`skills/<directory>`) or explicit root instruction pack (`INSTRUCTIONS.md`).
pub fn validate_member_relative_path(kind: RegistryMemberKind, path: &str) -> DaloResult<()> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return Err(DaloError::InvalidArgument {
            reason: format!("invalid registry member path `{path}`"),
        });
    }
    match kind {
        RegistryMemberKind::Skill => {
            let mut segments = path.split('/');
            let (Some(root), Some(dir), None) = (segments.next(), segments.next(), segments.next())
            else {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "invalid registry skill path `{path}`: skills must follow the one-level `{SUPPORTED_PACKAGE_SKILL_ROOT}/<directory>` layout"
                    ),
                });
            };
            if root != SUPPORTED_PACKAGE_SKILL_ROOT || !is_valid_slot_name(dir) {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "invalid registry skill path `{path}`: expected `{SUPPORTED_PACKAGE_SKILL_ROOT}/<portable-slot-name>`"
                    ),
                });
            }
            Ok(())
        }
        RegistryMemberKind::InstructionPack => {
            if path != PACK_INSTRUCTIONS_FILENAME {
                return Err(DaloError::InvalidArgument {
                    reason: format!(
                        "invalid registry instruction pack path `{path}`: expected `{PACK_INSTRUCTIONS_FILENAME}` at package root"
                    ),
                });
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_registry_url_should_canonicalize_case_default_port_and_trailing_slash() {
        assert_eq!(
            normalize_registry_url("HTTPS://REGISTRY.NPMJS.ORG:443/").unwrap(),
            "https://registry.npmjs.org"
        );
        assert_eq!(
            normalize_registry_url("https://npm.example.com:8443/team/npm/").unwrap(),
            "https://npm.example.com:8443/team/npm"
        );
    }

    #[test]
    fn normalize_registry_url_should_reject_http_credentials_queries_and_traversal() {
        for bad in [
            "http://registry.npmjs.org",
            "https://user:pass@registry.npmjs.org",
            "https://token@registry.npmjs.org",
            "https://registry.npmjs.org?foo=bar",
            "https://registry.npmjs.org#frag",
            "https://registry.npmjs.org/a/../b",
            "https://registry.npmjs.org//double",
            "https://registry.npmjs.org:0",
            "file:///tmp/registry",
            "",
        ] {
            assert!(
                normalize_registry_url(bad).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
    }

    #[test]
    fn validate_package_name_and_scope_should_enforce_npm_rules() {
        assert!(validate_scope("@acme").is_ok());
        assert!(validate_scope("acme").is_err());
        assert!(validate_scope("@Acme").is_err());
        assert!(validate_scope("@acme/sub").is_err());

        assert!(validate_package_name("agent-skills").is_ok());
        assert!(validate_package_name("@acme/agent-skills").is_ok());
        assert!(validate_package_name("@acme/a/b").is_err());
        assert!(validate_package_name("../escape").is_err());
        assert!(validate_package_name("UpperCase").is_err());
        assert!(validate_package_name(".hidden").is_err());
        assert!(validate_package_name("_private").is_err());
    }

    #[test]
    fn validate_member_relative_path_should_enforce_one_level_skills_and_root_instructions() {
        assert!(
            validate_member_relative_path(RegistryMemberKind::Skill, "skills/review-helper")
                .is_ok()
        );
        assert!(
            validate_member_relative_path(RegistryMemberKind::Skill, "skills/nested/review-helper")
                .is_err()
        );
        assert!(
            validate_member_relative_path(RegistryMemberKind::Skill, "skills/../escape").is_err()
        );
        assert!(
            validate_member_relative_path(RegistryMemberKind::InstructionPack, "INSTRUCTIONS.md")
                .is_ok()
        );
        assert!(
            validate_member_relative_path(
                RegistryMemberKind::InstructionPack,
                "instructions/pack.md"
            )
            .is_err()
        );
    }

    #[test]
    fn registry_source_config_should_require_scope_or_packages_and_reject_mismatched_scope() {
        let empty = RegistrySourceConfig {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            scope: None,
            packages: Vec::new(),
            auth: None,
            channel: None,
            publisher_policy: RegistryPublisherPolicy::default(),
            requests: Vec::new(),
        };
        assert!(empty.validate().is_err());

        let mismatched = RegistrySourceConfig {
            registry: DEFAULT_REGISTRY_URL.to_owned(),
            scope: Some("@acme".to_owned()),
            packages: vec!["@other/skills".to_owned()],
            auth: None,
            channel: None,
            publisher_policy: RegistryPublisherPolicy::default(),
            requests: Vec::new(),
        };
        assert!(mismatched.validate().is_err());
    }

    #[test]
    fn publisher_policy_digest_should_be_order_independent_and_change_on_any_policy_edit() {
        let p1 = RegistryPublisherPolicy {
            require_provenance: true,
            allowed_issuers: vec!["https://b.test".into(), "https://a.test".into()],
            allowed_repositories: vec!["org/repo".into()],
            allowed_workflows: Vec::new(),
            allowed_publishers: Vec::new(),
        };
        let p2 = RegistryPublisherPolicy {
            require_provenance: true,
            allowed_issuers: vec!["https://a.test".into(), "https://b.test".into()],
            allowed_repositories: vec!["org/repo".into()],
            allowed_workflows: Vec::new(),
            allowed_publishers: Vec::new(),
        };
        let mut p3 = p2.clone();
        p3.allowed_repositories.push("org/other".into());

        assert_eq!(p1.policy_digest(), p2.policy_digest());
        assert_ne!(p1.policy_digest(), p3.policy_digest());
        assert!(p1.policy_digest().starts_with("sha256:"));
    }
}
