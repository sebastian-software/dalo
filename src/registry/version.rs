//! SemVer 2.0.0 parsing, version constraints, and deterministic constraint intersection.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{DaloError, DaloResult};

/// One prerelease identifier in a SemVer 2.0.0 version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PrereleaseIdent {
    /// Numeric prerelease identifier (compared numerically).
    Numeric(u64),
    /// Alphanumeric prerelease identifier (compared lexically in ASCII sort order).
    AlphaNumeric(String),
}

impl Ord for PrereleaseIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(left), Self::Numeric(right)) => left.cmp(right),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(left), Self::AlphaNumeric(right)) => left.cmp(right),
        }
    }
}

impl PartialOrd for PrereleaseIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for PrereleaseIdent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numeric(value) => write!(formatter, "{value}"),
            Self::AlphaNumeric(value) => formatter.write_str(value),
        }
    }
}

/// Exact SemVer 2.0.0 version.
///
/// Build metadata is preserved for display and exact equality, while ordering
/// follows SemVer 2.0.0 precedence rules (ignoring build metadata).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SemVer {
    /// Major version component.
    pub major: u64,
    /// Minor version component.
    pub minor: u64,
    /// Patch version component.
    pub patch: u64,
    /// Optional prerelease identifiers.
    pub pre: Vec<PrereleaseIdent>,
    /// Optional build metadata identifiers.
    pub build: Vec<String>,
}

impl SemVer {
    /// Construct a release version with no prerelease or build metadata.
    #[must_use]
    pub const fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
            pre: Vec::new(),
            build: Vec::new(),
        }
    }

    /// Return whether this version carries prerelease identifiers.
    #[must_use]
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    /// Compare two versions using SemVer 2.0.0 precedence (ignoring build metadata).
    #[must_use]
    pub fn cmp_precedence(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }

    fn same_base_tuple(&self, other: &Self) -> bool {
        self.major == other.major && self.minor == other.minor && self.patch == other.patch
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cmp_precedence(other)
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            formatter.write_str("-")?;
            for (index, ident) in self.pre.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(".")?;
                }
                write!(formatter, "{ident}")?;
            }
        }
        if !self.build.is_empty() {
            formatter.write_str("+")?;
            for (index, ident) in self.build.iter().enumerate() {
                if index > 0 {
                    formatter.write_str(".")?;
                }
                formatter.write_str(ident)?;
            }
        }
        Ok(())
    }
}

impl FromStr for SemVer {
    type Err = DaloError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw.is_empty() || raw != raw.trim() {
            return Err(invalid_semver(raw));
        }
        let (without_build, build) = match raw.split_once('+') {
            Some((left, right)) => {
                if right.is_empty() {
                    return Err(invalid_semver(raw));
                }
                let mut parts = Vec::new();
                for ident in right.split('.') {
                    if ident.is_empty()
                        || !ident
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        return Err(invalid_semver(raw));
                    }
                    parts.push(ident.to_owned());
                }
                (left, parts)
            }
            None => (raw, Vec::new()),
        };

        let (core, pre) = match without_build.split_once('-') {
            Some((left, right)) => {
                if right.is_empty() {
                    return Err(invalid_semver(raw));
                }
                let mut parts = Vec::new();
                for ident in right.split('.') {
                    if ident.is_empty()
                        || !ident
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        return Err(invalid_semver(raw));
                    }
                    if ident.bytes().all(|b| b.is_ascii_digit()) {
                        if ident.len() > 1 && ident.starts_with('0') {
                            return Err(invalid_semver(raw));
                        }
                        let numeric = ident.parse::<u64>().map_err(|_| invalid_semver(raw))?;
                        parts.push(PrereleaseIdent::Numeric(numeric));
                    } else {
                        parts.push(PrereleaseIdent::AlphaNumeric(ident.to_owned()));
                    }
                }
                (left, parts)
            }
            None => (without_build, Vec::new()),
        };

        let mut core_parts = core.split('.');
        let (Some(major), Some(minor), Some(patch), None) = (
            core_parts.next(),
            core_parts.next(),
            core_parts.next(),
            core_parts.next(),
        ) else {
            return Err(invalid_semver(raw));
        };

        Ok(Self {
            major: parse_numeric_component(major, raw)?,
            minor: parse_numeric_component(minor, raw)?,
            patch: parse_numeric_component(patch, raw)?,
            pre,
            build,
        })
    }
}

impl Serialize for SemVer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for SemVer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

fn parse_numeric_component(component: &str, raw: &str) -> DaloResult<u64> {
    if component.is_empty()
        || !component.bytes().all(|b| b.is_ascii_digit())
        || (component.len() > 1 && component.starts_with('0'))
    {
        return Err(invalid_semver(raw));
    }
    component.parse::<u64>().map_err(|_| invalid_semver(raw))
}

fn invalid_semver(raw: &str) -> DaloError {
    DaloError::InvalidArgument {
        reason: format!("invalid SemVer 2.0.0 version `{raw}`"),
    }
}

/// Comparison operator inside a normalized version constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOp {
    /// Exact equality (`=`).
    Exact,
    /// Strictly greater (`>`).
    Greater,
    /// Greater than or equal (`>=`).
    GreaterEq,
    /// Strictly less (`<`).
    Less,
    /// Less than or equal (`<=`).
    LessEq,
}

impl fmt::Display for VersionOp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Exact => "=",
            Self::Greater => ">",
            Self::GreaterEq => ">=",
            Self::Less => "<",
            Self::LessEq => "<=",
        })
    }
}

/// One primitive comparator (`>=1.2.0`, `<2.0.0`, `=1.2.3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionComparator {
    /// Comparison operator.
    pub op: VersionOp,
    /// Target version.
    pub version: SemVer,
}

impl VersionComparator {
    /// Return whether `candidate` satisfies this comparator.
    #[must_use]
    pub fn matches(&self, candidate: &SemVer) -> bool {
        match self.op {
            VersionOp::Exact => candidate.cmp_precedence(&self.version) == Ordering::Equal,
            VersionOp::Greater => candidate.cmp_precedence(&self.version) == Ordering::Greater,
            VersionOp::GreaterEq => candidate.cmp_precedence(&self.version) != Ordering::Less,
            VersionOp::Less => candidate.cmp_precedence(&self.version) == Ordering::Less,
            VersionOp::LessEq => candidate.cmp_precedence(&self.version) != Ordering::Greater,
        }
    }
}

impl fmt::Display for VersionComparator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{}", self.op, self.version)
    }
}

/// Parsed conjunctive SemVer version constraint (such as `^1.2.0`, `~1.2.0`, `>=1.0.0 <2.0.0`, or `1.2.3`).
///
/// Disjunctive `||` expressions are intentionally rejected so every skill
/// constraint forms one unambiguous convex interval for deterministic
/// intersection across a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionConstraint {
    raw: String,
    comparators: Vec<VersionComparator>,
}

impl VersionConstraint {
    /// Original constraint string as authored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// Normalized primitive comparators backing this constraint.
    #[must_use]
    pub fn comparators(&self) -> &[VersionComparator] {
        &self.comparators
    }

    /// Return whether `candidate` satisfies this constraint.
    ///
    /// Following npm/semver prerelease semantics, a prerelease candidate matches
    /// only when at least one comparator in the constraint targets a prerelease
    /// on the same `[major, minor, patch]` tuple.
    #[must_use]
    pub fn matches(&self, candidate: &SemVer) -> bool {
        if !self.comparators.iter().all(|cmp| cmp.matches(candidate)) {
            return false;
        }
        if candidate.is_prerelease() {
            return self
                .comparators
                .iter()
                .any(|cmp| cmp.version.is_prerelease() && cmp.version.same_base_tuple(candidate));
        }
        true
    }
}

impl fmt::Display for VersionConstraint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.raw)
    }
}

impl FromStr for VersionConstraint {
    type Err = DaloError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(invalid_constraint(raw, "constraint must not be empty"));
        }
        if trimmed.contains("||") {
            return Err(invalid_constraint(
                raw,
                "disjunctive `||` constraints are not supported; specify one unambiguous range",
            ));
        }
        if trimmed == "*" {
            return Ok(Self {
                raw: trimmed.to_owned(),
                comparators: vec![VersionComparator {
                    op: VersionOp::GreaterEq,
                    version: SemVer::new(0, 0, 0),
                }],
            });
        }

        let tokens = trimmed
            .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
            .filter(|token| !token.is_empty())
            .collect::<Vec<_>>();
        if tokens.is_empty() {
            return Err(invalid_constraint(raw, "constraint must not be empty"));
        }

        let mut comparators = Vec::new();
        for token in tokens {
            parse_constraint_token(token, raw, &mut comparators)?;
        }

        Ok(Self {
            raw: trimmed.to_owned(),
            comparators,
        })
    }
}

impl Serialize for VersionConstraint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.raw)
    }
}

impl<'de> Deserialize<'de> for VersionConstraint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

fn parse_constraint_token(
    token: &str,
    raw: &str,
    out: &mut Vec<VersionComparator>,
) -> DaloResult<()> {
    if let Some(rest) = token.strip_prefix('^') {
        let base: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        let upper = if base.major > 0 {
            SemVer::new(base.major.saturating_add(1), 0, 0)
        } else if base.minor > 0 {
            SemVer::new(0, base.minor.saturating_add(1), 0)
        } else {
            SemVer::new(0, 0, base.patch.saturating_add(1))
        };
        out.push(VersionComparator {
            op: VersionOp::GreaterEq,
            version: base,
        });
        out.push(VersionComparator {
            op: VersionOp::Less,
            version: upper,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('~') {
        let base: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        let upper = SemVer::new(base.major, base.minor.saturating_add(1), 0);
        out.push(VersionComparator {
            op: VersionOp::GreaterEq,
            version: base,
        });
        out.push(VersionComparator {
            op: VersionOp::Less,
            version: upper,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix(">=") {
        let version: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        out.push(VersionComparator {
            op: VersionOp::GreaterEq,
            version,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix("<=") {
        let version: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        out.push(VersionComparator {
            op: VersionOp::LessEq,
            version,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('>') {
        let version: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        out.push(VersionComparator {
            op: VersionOp::Greater,
            version,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('<') {
        let version: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        out.push(VersionComparator {
            op: VersionOp::Less,
            version,
        });
        return Ok(());
    }
    if let Some(rest) = token.strip_prefix('=') {
        let version: SemVer = rest.parse().map_err(|_| invalid_constraint(raw, token))?;
        out.push(VersionComparator {
            op: VersionOp::Exact,
            version,
        });
        return Ok(());
    }

    // Wildcard shorthands such as `1.x` or `1.2.x`.
    if let Some((major_str, rest)) = token.split_once('.') {
        if rest == "x" || rest == "X" || rest == "*" {
            let major = parse_numeric_component(major_str, raw)?;
            out.push(VersionComparator {
                op: VersionOp::GreaterEq,
                version: SemVer::new(major, 0, 0),
            });
            out.push(VersionComparator {
                op: VersionOp::Less,
                version: SemVer::new(major.saturating_add(1), 0, 0),
            });
            return Ok(());
        }
        if let Some((minor_str, patch_str)) = rest.split_once('.')
            && (patch_str == "x" || patch_str == "X" || patch_str == "*")
        {
            let major = parse_numeric_component(major_str, raw)?;
            let minor = parse_numeric_component(minor_str, raw)?;
            out.push(VersionComparator {
                op: VersionOp::GreaterEq,
                version: SemVer::new(major, minor, 0),
            });
            out.push(VersionComparator {
                op: VersionOp::Less,
                version: SemVer::new(major, minor.saturating_add(1), 0),
            });
            return Ok(());
        }
    }

    let exact: SemVer = token.parse().map_err(|_| invalid_constraint(raw, token))?;
    out.push(VersionComparator {
        op: VersionOp::Exact,
        version: exact,
    });
    Ok(())
}

fn invalid_constraint(raw: &str, detail: &str) -> DaloError {
    DaloError::InvalidArgument {
        reason: format!("invalid version constraint `{raw}`: {detail}"),
    }
}

/// Intersection of one or more version constraints for a single package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionConstraintSet {
    constraints: Vec<VersionConstraint>,
    lower: Option<(SemVer, bool)>,
    upper: Option<(SemVer, bool)>,
}

impl VersionConstraintSet {
    /// Return whether `candidate` satisfies every intersected constraint.
    #[must_use]
    pub fn matches(&self, candidate: &SemVer) -> bool {
        self.constraints
            .iter()
            .all(|constraint| constraint.matches(candidate))
    }

    /// Return whether the computed interval is statically empty (cannot match any SemVer).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let (Some((lower, lower_inc)), Some((upper, upper_inc))) = (&self.lower, &self.upper)
        else {
            return false;
        };
        match lower.cmp_precedence(upper) {
            Ordering::Greater => true,
            Ordering::Equal => !(*lower_inc && *upper_inc),
            Ordering::Less => {
                // If lower is exact or both bounds are inclusive on a single prerelease tuple,
                // verify that at least one constraint actually permits prereleases when the
                // only point(s) in the interval would be prereleases.
                if *lower_inc && *upper_inc && lower == upper {
                    !self.matches(lower)
                } else {
                    false
                }
            }
        }
    }

    /// Return the underlying intersected constraints.
    #[must_use]
    pub fn constraints(&self) -> &[VersionConstraint] {
        &self.constraints
    }
}

/// Intersect all version constraints imposed on one package within a source.
///
/// Fails closed if `constraints` is empty or if the intersection cannot match
/// any version.
pub fn intersect_constraints(
    constraints: &[VersionConstraint],
) -> DaloResult<VersionConstraintSet> {
    if constraints.is_empty() {
        return Err(DaloError::InvalidArgument {
            reason: "at least one version constraint is required to intersect".to_owned(),
        });
    }

    let mut lower: Option<(SemVer, bool)> = None;
    let mut upper: Option<(SemVer, bool)> = None;

    for constraint in constraints {
        for comparator in &constraint.comparators {
            match comparator.op {
                VersionOp::Exact => {
                    tighten_lower(&mut lower, &comparator.version, true);
                    tighten_upper(&mut upper, &comparator.version, true);
                }
                VersionOp::Greater => tighten_lower(&mut lower, &comparator.version, false),
                VersionOp::GreaterEq => tighten_lower(&mut lower, &comparator.version, true),
                VersionOp::Less => tighten_upper(&mut upper, &comparator.version, false),
                VersionOp::LessEq => tighten_upper(&mut upper, &comparator.version, true),
            }
        }
    }

    let set = VersionConstraintSet {
        constraints: constraints.to_vec(),
        lower,
        upper,
    };

    if set.is_empty() {
        let summary = constraints
            .iter()
            .map(VersionConstraint::as_str)
            .collect::<Vec<_>>()
            .join(" ∩ ");
        return Err(DaloError::CheckFailed {
            reason: format!("empty version constraint intersection: {summary}"),
        });
    }

    // If an exact version was pinned, also confirm it satisfies prerelease rules across all constraints.
    if let (Some((lower, true)), Some((upper, true))) = (&set.lower, &set.upper)
        && lower.cmp_precedence(upper) == Ordering::Equal
        && !set.matches(lower)
    {
        let summary = constraints
            .iter()
            .map(VersionConstraint::as_str)
            .collect::<Vec<_>>()
            .join(" ∩ ");
        return Err(DaloError::CheckFailed {
            reason: format!("empty version constraint intersection: {summary}"),
        });
    }

    Ok(set)
}

fn tighten_lower(current: &mut Option<(SemVer, bool)>, candidate: &SemVer, inclusive: bool) {
    match current {
        None => *current = Some((candidate.clone(), inclusive)),
        Some((existing, existing_inc)) => match candidate.cmp_precedence(existing) {
            Ordering::Greater => *current = Some((candidate.clone(), inclusive)),
            Ordering::Equal => {
                if !inclusive {
                    *existing_inc = false;
                }
            }
            Ordering::Less => {}
        },
    }
}

fn tighten_upper(current: &mut Option<(SemVer, bool)>, candidate: &SemVer, inclusive: bool) {
    match current {
        None => *current = Some((candidate.clone(), inclusive)),
        Some((existing, existing_inc)) => match candidate.cmp_precedence(existing) {
            Ordering::Less => *current = Some((candidate.clone(), inclusive)),
            Ordering::Equal => {
                if !inclusive {
                    *existing_inc = false;
                }
            }
            Ordering::Greater => {}
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_should_parse_and_order_per_semver_2_0_0() {
        let versions: Vec<SemVer> = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ]
        .into_iter()
        .map(|s| s.parse().unwrap())
        .collect();

        for window in versions.windows(2) {
            assert!(
                window[0] < window[1],
                "expected {} < {}",
                window[0],
                window[1]
            );
        }

        // Reject malformed versions.
        for bad in ["1.0", "01.0.0", "1.0.0-", "1.0.0+", "v1.0.0", "1.0.0-01"] {
            assert!(bad.parse::<SemVer>().is_err(), "expected `{bad}` to fail");
        }
    }

    #[test]
    fn intersect_constraints_should_succeed_on_overlapping_ranges_and_block_empty_intersection() {
        let c1: VersionConstraint = "^1.2.0".parse().unwrap();
        let c2: VersionConstraint = ">=1.4.0 <1.8.0".parse().unwrap();
        let set = intersect_constraints(&[c1, c2]).unwrap();
        assert!(set.matches(&"1.5.0".parse().unwrap()));
        assert!(!set.matches(&"1.3.0".parse().unwrap()));
        assert!(!set.matches(&"1.8.0".parse().unwrap()));

        let disjoint_a: VersionConstraint = "^1.0.0".parse().unwrap();
        let disjoint_b: VersionConstraint = "^2.0.0".parse().unwrap();
        assert!(intersect_constraints(&[disjoint_a, disjoint_b]).is_err());

        let exact_a: VersionConstraint = "=1.2.3".parse().unwrap();
        let exact_b: VersionConstraint = "=1.2.4".parse().unwrap();
        assert!(intersect_constraints(&[exact_a, exact_b]).is_err());

        let boundary_a: VersionConstraint = ">=2.0.0".parse().unwrap();
        let boundary_b: VersionConstraint = "<2.0.0".parse().unwrap();
        assert!(intersect_constraints(&[boundary_a, boundary_b]).is_err());
    }

    #[test]
    fn constraint_should_reject_disjunctive_or_expressions() {
        assert!("^1.0.0 || ^2.0.0".parse::<VersionConstraint>().is_err());
    }
}
