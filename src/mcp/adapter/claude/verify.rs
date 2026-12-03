//! Read-only verification of owned permission rules for `status` and
//! `doctor` (d-mcp ADR 0009, phase 3 of #28): whether the `deny` and `ask` rules
//! dalo mcp owns are still in one target's user `settings.json`.
//!
//! This is the narrow, crate-visible face of the private `permissions`
//! module: it resolves the location with [`SettingsLocation::resolve`] and
//! reads through [`read_presence`], so the one-hop symlink rule, the read
//! cap and every refusal are the writer's. It answers only for the rule
//! strings a caller asks about and exposes no other element, key or value of
//! the file. A refusal is "cannot verify" with its stable code, never
//! "missing". A rule recorded for another settings path than the one the
//! target resolves to now (for example after `target set-path`) is "cannot
//! verify" with [`LOCATION_CHANGED`]; that other path is never read.

use std::cell::OnceCell;
use std::path::Path;

use super::permissions::{
    PermissionsError, Presence, Refusal, RuleArray, SettingsLocation, read_presence,
};
use crate::mcp::store::Environment;

/// The reason code when a rule is recorded for another settings file than
/// the target's current one.
pub(crate) const LOCATION_CHANGED: &str = "location-changed";

/// The result of checking a set of owned rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RuleCheck {
    /// Every checked rule is an element of its array.
    Present,
    /// The rules that are not, sorted by array and rule, each once.
    Missing(Vec<(RuleArray, String)>),
    /// The file could not be verified; the stable reason code (a refusal
    /// code, [`LOCATION_CHANGED`], or the error code of an I/O failure).
    CannotVerify(&'static str),
}

/// One target's user settings file, read at most once and only on the
/// first [`SettingsView::check`].
pub(crate) struct SettingsView {
    location: Result<SettingsLocation, Refusal>,
    presence: OnceCell<Result<Presence, &'static str>>,
}

fn reason(error: &PermissionsError) -> &'static str {
    match error {
        PermissionsError::Refused(refusal) => refusal.code(),
        PermissionsError::Failed(error) => error.code(),
        // Only a write verifies a read-back; kept total for the type.
        PermissionsError::NotVerified { .. } => "not-verified",
    }
}

impl SettingsView {
    /// The user settings file of the Claude Code target environment `env`;
    /// nothing is read yet.
    #[must_use]
    pub(crate) fn new(env: &Environment) -> Self {
        Self {
            location: SettingsLocation::resolve(env),
            presence: OnceCell::new(),
        }
    }

    /// Checks owned rules, each as `(recorded settings path, array, rule)`.
    /// A missing settings file holds no rule, so its rules are missing.
    #[must_use]
    pub(crate) fn check<'a>(
        &self,
        rules: impl IntoIterator<Item = (&'a Path, RuleArray, &'a str)>,
    ) -> RuleCheck {
        let location = match &self.location {
            Ok(location) => location,
            Err(refusal) => return RuleCheck::CannotVerify(refusal.code()),
        };
        let rules: Vec<_> = rules.into_iter().collect();
        if rules
            .iter()
            .any(|(settings, _, _)| *settings != location.file())
        {
            return RuleCheck::CannotVerify(LOCATION_CHANGED);
        }
        let presence = match self
            .presence
            .get_or_init(|| read_presence(location).map_err(|error| reason(&error)))
        {
            Ok(presence) => presence,
            Err(code) => return RuleCheck::CannotVerify(code),
        };
        let mut missing: Vec<(RuleArray, String)> = rules
            .into_iter()
            .filter(|(_, array, rule)| !presence.contains(*array, rule))
            .map(|(_, array, rule)| (array, rule.to_owned()))
            .collect();
        missing.sort();
        missing.dedup();
        if missing.is_empty() {
            RuleCheck::Present
        } else {
            RuleCheck::Missing(missing)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn env(root: &Path) -> Environment {
        Environment {
            home: Some(root.join("home").into_os_string()),
            claude_config_dir: Some(root.join("claude").into_os_string()),
            ..Environment::default()
        }
    }

    #[test]
    fn checks_present_missing_and_refused_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("claude")).unwrap();
        let settings = root.join("claude").join("settings.json");
        let rules = [
            (settings.as_path(), RuleArray::Deny, "mcp__s__b"),
            (settings.as_path(), RuleArray::Ask, "mcp__s__a"),
            (settings.as_path(), RuleArray::Deny, "mcp__s__b"),
        ];
        // A missing file holds no rule.
        assert_eq!(
            SettingsView::new(&env(root)).check(rules),
            RuleCheck::Missing(vec![
                (RuleArray::Ask, "mcp__s__a".to_owned()),
                (RuleArray::Deny, "mcp__s__b".to_owned()),
            ])
        );
        fs::write(
            &settings,
            r#"{"permissions":{"deny":["mcp__s__b"],"ask":["mcp__s__a"]}}"#,
        )
        .unwrap();
        assert_eq!(
            SettingsView::new(&env(root)).check(rules),
            RuleCheck::Present
        );
        fs::write(&settings, "{ // comment\n}").unwrap();
        assert_eq!(
            SettingsView::new(&env(root)).check(rules),
            RuleCheck::CannotVerify("invalid-json")
        );
        let other = root.join("other").join("settings.json");
        assert_eq!(
            SettingsView::new(&env(root)).check([(other.as_path(), RuleArray::Deny, "mcp__s__b")]),
            RuleCheck::CannotVerify(LOCATION_CHANGED)
        );
        let unknown = Environment {
            claude_config_dir: Some(std::ffi::OsString::new()),
            ..env(root)
        };
        assert_eq!(
            SettingsView::new(&unknown).check(rules),
            RuleCheck::CannotVerify("unknown-location")
        );
    }

    #[test]
    fn an_io_failure_cannot_be_verified_and_names_only_its_code() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        // The config root is a file, so the settings path cannot be read.
        fs::write(root.join("claude"), "CANARY").unwrap();
        let settings = root.join("claude").join("settings.json");
        let view = SettingsView::new(&env(root));
        let rules = [(settings.as_path(), RuleArray::Deny, "mcp__s__b")];
        assert_eq!(view.check(rules), RuleCheck::CannotVerify("io-error"));
        // The first result is kept for later checks of the same view.
        assert_eq!(view.check(rules), RuleCheck::CannotVerify("io-error"));
        assert_eq!(
            reason(&PermissionsError::NotVerified { restored: true }),
            "not-verified"
        );
    }
}
