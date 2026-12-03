//! The approval of Claude Code project-scope (`.mcp.json`) entries.
//!
//! Verified against Claude Code 2.1.312 (isolated `HOME` and
//! `CLAUDE_CONFIG_DIR`, `claude mcp list` in a temporary project with a
//! `.mcp.json` stdio server): an entry is loaded only when it is approved.
//! The keys are `enabledMcpjsonServers` and `disabledMcpjsonServers` (arrays
//! of names) and `enableAllProjectMcpServers` (a boolean), read from
//!
//! - the user settings, `$CLAUDE_CONFIG_DIR/settings.json` (or
//!   `$HOME/.claude/settings.json`), which always count;
//! - the project's `.claude/settings.json` and `.claude/settings.local.json`,
//!   and the legacy keys of the project entry in `.claude.json`, which count
//!   only once the workspace is trusted (`hasTrustDialogAccepted = true` in
//!   that project entry). Claude Code moves the legacy keys into
//!   `.claude/settings.local.json` on its next run.
//!
//! A disabled name wins over an enabled one; an entry that is neither is
//! "pending approval". The project is Claude Code's working directory, so
//! dalo mcp uses its own. Managed settings are not read; they can change the
//! outcome without dalo mcp seeing it.
//!
//! Only the three keys are deserialized; every other key of a settings file
//! (which can hold `env` values) is skipped unread.
//!
//! **The user settings file** is read through the permissions writer's own
//! read (`permissions::read_bytes`): a symlinked `settings.json` is followed
//! one hop, with the writer's refusals and size cap (d-mcp ADR 0009, question 10),
//! so a symlinked file no longer makes every approval `unknown`. The project
//! settings files stay no-follow (`read_repository_file`).
//!
//! **Project permission rules** ([`ProjectRules`]): for the conflict report
//! of sync, the working directory's `.claude/settings.json` and
//! `.claude/settings.local.json` are read, under the same trust gate as the
//! approvals (`hasTrustDialogAccepted` of the working directory's project
//! entry), no-follow and capped. Only `permissions.allow`, `ask` and `deny`
//! are deserialized; of their string elements only the forms dalo mcp derives
//! for a managed server leave the read ([`RuleTally`]), every other element
//! of that server is only counted. The project settings of other
//! repositories and managed settings are never read.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::file::{self, Approvals, Flag, NameList, ProjectFlags};
use super::permissions::{RuleArray, RuleTally, SettingsLocation, read_bytes, tally};
use crate::mcp::adapter::{Approval, Trust, read_repository_file};
use crate::mcp::store::Environment;

/// The approval keys of one settings file; every other key is skipped.
#[derive(Deserialize, Default)]
struct SettingsFile {
    #[serde(rename = "enabledMcpjsonServers", default)]
    enabled: NameList,
    #[serde(rename = "disabledMcpjsonServers", default)]
    disabled: NameList,
    #[serde(rename = "enableAllProjectMcpServers", default)]
    enable_all: Flag,
}

/// Whether `bytes` start with a JSON object; serde would also accept a
/// top-level array as a struct.
fn is_object(bytes: &[u8]) -> bool {
    bytes.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{')
}

/// Parses the approval keys of settings file bytes: `Some(empty)` for a
/// missing file, `None` when they cannot be parsed.
fn parse_settings(bytes: Option<Vec<u8>>) -> Option<Approvals> {
    let Some(bytes) = bytes else {
        return Some(Approvals::default());
    };
    if !is_object(&bytes) {
        return None;
    }
    let file: SettingsFile = serde_json::from_slice(&bytes).ok()?;
    Some(Approvals {
        enabled: file.enabled.0,
        disabled: file.disabled.0,
        enable_all: file.enable_all.0,
    })
}

/// Reads the approval keys of a project settings file (no-follow):
/// `Some(empty)` when it does not exist, `None` when it cannot be read or
/// parsed.
fn read_settings(path: &Path) -> Option<Approvals> {
    parse_settings(read_repository_file(path).ok()?)
}

/// Reads the approval keys of the user settings file through the
/// permissions writer's read, which follows a symlink one hop; `None` when
/// its location is unknown or it is refused or cannot be parsed.
fn read_user_settings(env: &Environment) -> Option<Approvals> {
    let location = SettingsLocation::resolve(env).ok()?;
    parse_settings(read_bytes(&location).ok()?)
}

/// The user settings file; `None` when its location is unknown (an empty
/// `CLAUDE_CONFIG_DIR` makes it relative to Claude Code's working directory,
/// and an unset `HOME` leaves no default). Shared with the permissions
/// writer, so both resolve the same file.
pub(super) fn user_settings_file(env: &Environment) -> Option<PathBuf> {
    if env.claude_config_dir_empty() {
        return None;
    }
    match env.claude_config_dir().ok()? {
        Some(dir) => Some(dir.join("settings.json")),
        None => Some(env.home().ok()?.join(".claude").join("settings.json")),
    }
}

/// Every source of approvals for the project at `cwd`, and its trust.
pub(super) struct ProjectApprovals {
    /// The workspace trust of the project.
    pub trust: Trust,
    /// The sources that count, in reading order; `None` for one that could
    /// not be read.
    sources: Vec<Option<Approvals>>,
}

impl ProjectApprovals {
    /// Reads the sources. `flags` is the project's entry in `.claude.json`;
    /// `None` when that file could not be read.
    pub(super) fn read(
        env: &Environment,
        cwd: Option<&Path>,
        flags: Option<Option<&ProjectFlags>>,
    ) -> Self {
        let user = read_user_settings(env);
        let (Some(cwd), Some(flags)) = (cwd, flags) else {
            return Self {
                trust: Trust::UnknownTrust,
                sources: vec![user],
            };
        };
        let flags = flags.cloned().unwrap_or_default();
        let mut sources = vec![user];
        let trust = if flags.trusted {
            sources.push(Some(flags.approvals));
            for file in ["settings.json", "settings.local.json"] {
                sources.push(read_settings(&cwd.join(".claude").join(file)));
            }
            Trust::Trusted
        } else {
            Trust::Untrusted
        };
        Self { trust, sources }
    }

    /// The approval of one `.mcp.json` entry.
    pub(super) fn approval(&self, name: &str) -> Approval {
        if self.trust == Trust::UnknownTrust || self.sources.iter().any(Option::is_none) {
            return Approval::Unknown;
        }
        let sources = || self.sources.iter().flatten();
        if sources().any(|source| source.disabled.contains(name)) {
            Approval::Disabled
        } else if sources().any(|source| source.enable_all || source.enabled.contains(name)) {
            Approval::Approved
        } else {
            Approval::Pending
        }
    }
}

/// The rule arrays of a project settings file; every other key is skipped.
#[derive(Deserialize, Default)]
struct PermissionsFile {
    #[serde(default)]
    permissions: Option<RuleLists>,
}

/// `permissions.allow` / `ask` / `deny`, read as sets of strings; every
/// other item is skipped.
#[derive(Deserialize, Default)]
struct RuleLists {
    #[serde(default)]
    allow: NameList,
    #[serde(default)]
    ask: NameList,
    #[serde(default)]
    deny: NameList,
}

/// The project settings file names, in reading order.
const PROJECT_SETTINGS: [&str; 2] = ["settings.json", "settings.local.json"];

/// The permission rules of the working directory's trusted project settings
/// (see the module documentation). Its contents are never exposed, only
/// [`ProjectRules::tally`] (no `Debug` either).
#[derive(Default)]
pub(crate) struct ProjectRules {
    /// The rule arrays of each readable file.
    files: Vec<[std::collections::BTreeSet<String>; 3]>,
    /// The project settings files that exist but could not be read.
    unreadable: Vec<PathBuf>,
}

impl ProjectRules {
    /// Reads the project settings of `env`'s working directory, when its
    /// workspace is trusted. An untrusted workspace, an unknown trust (the
    /// configuration file cannot be read) and a missing working directory
    /// give no rules. A project settings file that is the user settings file
    /// (the working directory is the home directory) is skipped.
    #[must_use]
    pub(crate) fn read(env: &Environment) -> Self {
        let Some(cwd) = env.cwd.as_deref() else {
            return Self::default();
        };
        let trusted = env.claude_config_file().ok().is_some_and(|config| {
            file::read(&config).is_ok_and(|parsed| {
                parsed
                    .flags
                    .get(cwd.to_string_lossy().as_ref())
                    .is_some_and(|flags| flags.trusted)
            })
        });
        if !trusted {
            return Self::default();
        }
        let user = user_settings_file(env).and_then(|file| std::fs::canonicalize(file).ok());
        let mut rules = Self::default();
        for name in PROJECT_SETTINGS {
            let path = cwd.join(".claude").join(name);
            if user.is_some() && std::fs::canonicalize(&path).ok() == user {
                continue;
            }
            match read_repository_file(&path) {
                Ok(None) => {}
                Ok(Some(bytes)) => match parse_rules(&bytes) {
                    Some(arrays) => rules.files.push(arrays),
                    None => rules.unreadable.push(path),
                },
                Err(_) => rules.unreadable.push(path),
            }
        }
        rules
    }

    /// The rules of `server` in every file (see [`RuleTally`]); the counts
    /// of the files add up.
    #[must_use]
    pub(crate) fn tally(
        &self,
        server: &str,
        shown: &std::collections::BTreeSet<String>,
    ) -> RuleTally {
        let mut result = RuleTally::default();
        for arrays in &self.files {
            let one = tally(
                RuleArray::ALL.into_iter().flat_map(|array| {
                    arrays[array as usize]
                        .iter()
                        .map(move |rule| (array, rule.as_str()))
                }),
                server,
                shown,
            );
            result.found.extend(one.found);
            result.other += one.other;
        }
        result
    }

    /// The project settings files that exist but could not be read.
    #[must_use]
    pub(crate) fn unreadable(&self) -> &[PathBuf] {
        &self.unreadable
    }
}

/// The rule arrays of project settings bytes; `None` when they are not a
/// JSON object with an object `permissions`.
fn parse_rules(bytes: &[u8]) -> Option<[std::collections::BTreeSet<String>; 3]> {
    if !is_object(bytes) {
        return None;
    }
    let file: PermissionsFile = serde_json::from_slice(bytes).ok()?;
    let lists = file.permissions.unwrap_or_default();
    Some([lists.allow.0, lists.ask.0, lists.deny.0])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::fs;

    fn env(root: &Path) -> Environment {
        Environment {
            home: Some(OsString::from(root.join("home"))),
            claude_config_dir: Some(OsString::from(root.join("claude"))),
            cwd: Some(root.join("proj")),
            ..Environment::default()
        }
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn project_settings_count_only_in_a_trusted_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("claude")).unwrap();
        fs::create_dir_all(root.join("proj/.claude")).unwrap();
        let env = env(root);
        let cwd = root.join("proj");
        fs::write(
            root.join("proj/.claude/settings.local.json"),
            r#"{"enabledMcpjsonServers":["a"],"env":{"T":"CANARY"}}"#,
        )
        .unwrap();
        let untrusted = ProjectApprovals::read(&env, Some(&cwd), Some(None));
        assert_eq!(untrusted.trust, Trust::Untrusted);
        assert_eq!(untrusted.approval("a"), Approval::Pending);
        let trusted_flags = ProjectFlags {
            trusted: true,
            approvals: Approvals {
                disabled: names(&["b"]),
                ..Approvals::default()
            },
        };
        let trusted = ProjectApprovals::read(&env, Some(&cwd), Some(Some(&trusted_flags)));
        assert_eq!(trusted.trust, Trust::Trusted);
        assert_eq!(trusted.approval("a"), Approval::Approved);
        assert_eq!(trusted.approval("b"), Approval::Disabled);
        assert_eq!(trusted.approval("c"), Approval::Pending);
        // The user settings count without trust, and disabled wins.
        fs::write(
            root.join("claude/settings.json"),
            r#"{"enableAllProjectMcpServers":true,"disabledMcpjsonServers":["c"]}"#,
        )
        .unwrap();
        let user = ProjectApprovals::read(&env, Some(&cwd), Some(None));
        assert_eq!(user.approval("a"), Approval::Approved);
        assert_eq!(user.approval("c"), Approval::Disabled);
    }

    #[test]
    fn unreadable_sources_make_the_approval_unknown() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("claude")).unwrap();
        let env = env(root);
        let cwd = root.join("proj");
        assert_eq!(
            ProjectApprovals::read(&env, None, Some(None)).approval("a"),
            Approval::Unknown
        );
        assert_eq!(
            ProjectApprovals::read(&env, Some(&cwd), None).trust,
            Trust::UnknownTrust
        );
        for broken in ["{", "[]", "{\"enabledMcpjsonServers\":"] {
            fs::write(root.join("claude/settings.json"), broken).unwrap();
            assert_eq!(
                ProjectApprovals::read(&env, Some(&cwd), Some(None)).approval("a"),
                Approval::Unknown,
                "{broken}"
            );
        }
        let mut empty = env.clone();
        empty.claude_config_dir = Some(OsString::new());
        assert_eq!(
            ProjectApprovals::read(&empty, Some(&cwd), Some(None)).approval("a"),
            Approval::Unknown
        );
        let mut default = env;
        default.claude_config_dir = None;
        fs::create_dir_all(root.join("home/.claude")).unwrap();
        fs::write(
            root.join("home/.claude/settings.json"),
            r#"{"enabledMcpjsonServers":["a"]}"#,
        )
        .unwrap();
        assert_eq!(
            ProjectApprovals::read(&default, Some(&cwd), Some(None)).approval("a"),
            Approval::Approved
        );
    }
}

#[cfg(all(test, unix))]
mod symlink_tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn env(root: &Path) -> Environment {
        Environment {
            home: Some(OsString::from(root.join("home"))),
            claude_config_dir: Some(OsString::from(root.join("claude"))),
            cwd: Some(root.join("proj")),
            ..Environment::default()
        }
    }

    fn trusted() -> ProjectFlags {
        ProjectFlags {
            trusted: true,
            approvals: Approvals::default(),
        }
    }

    #[test]
    fn a_symlinked_user_settings_file_is_followed_like_the_writer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for dir in ["claude", "dotfiles", "proj/.claude"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(
            root.join("dotfiles/settings.json"),
            r#"{"enabledMcpjsonServers":["a"],"env":{"T":"CANARY"}}"#,
        )
        .unwrap();
        symlink(
            root.join("dotfiles/settings.json"),
            root.join("claude/settings.json"),
        )
        .unwrap();
        let env = env(root);
        let cwd = root.join("proj");
        // Followed one hop: no longer `unknown`.
        let approvals = ProjectApprovals::read(&env, Some(&cwd), Some(None));
        assert_eq!(approvals.approval("a"), Approval::Approved);
        assert_eq!(approvals.approval("b"), Approval::Pending);
        // A chain is refused as the writer refuses it.
        fs::remove_file(root.join("claude/settings.json")).unwrap();
        symlink(
            root.join("dotfiles/link.json"),
            root.join("claude/settings.json"),
        )
        .unwrap();
        symlink(
            root.join("dotfiles/settings.json"),
            root.join("dotfiles/link.json"),
        )
        .unwrap();
        assert_eq!(
            ProjectApprovals::read(&env, Some(&cwd), Some(None)).approval("a"),
            Approval::Unknown
        );
        // A symlinked project settings file stays no-follow: unknown.
        fs::remove_file(root.join("claude/settings.json")).unwrap();
        symlink(
            root.join("dotfiles/settings.json"),
            root.join("proj/.claude/settings.local.json"),
        )
        .unwrap();
        let flags = trusted();
        assert_eq!(
            ProjectApprovals::read(&env, Some(&cwd), Some(Some(&flags))).approval("a"),
            Approval::Unknown
        );
    }

    fn shown(forms: &[&str]) -> BTreeSet<String> {
        forms.iter().map(|form| (*form).to_owned()).collect()
    }

    fn write_config(root: &Path, trusted: bool) {
        let cwd = root.join("proj");
        fs::write(
            root.join("claude/.claude.json"),
            serde_json::json!({
                "projects": { cwd.to_string_lossy(): { "hasTrustDialogAccepted": trusted } }
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn project_rules_are_read_only_in_a_trusted_workspace_and_only_tallied() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for dir in ["claude", "proj/.claude", "dotfiles"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(
            root.join("proj/.claude/settings.json"),
            r#"{"permissions":{"allow":["mcp__gh__read","mcp__gh__CANARY",1],"deny":["mcp__gh__*","mcp__other__x"]},"env":{"T":"CANARY"}}"#,
        )
        .unwrap();
        let env = env(root);
        let forms = shown(&["mcp__gh__read", "mcp__gh", "mcp__gh__*"]);
        // No configuration file: unknown trust, nothing is read.
        assert_eq!(
            ProjectRules::read(&env).tally("gh", &forms),
            RuleTally::default()
        );
        write_config(root, false);
        assert_eq!(
            ProjectRules::read(&env).tally("gh", &forms),
            RuleTally::default()
        );
        write_config(root, true);
        let rules = ProjectRules::read(&env);
        let tally = rules.tally("gh", &forms);
        assert_eq!(
            tally.found,
            [
                (RuleArray::Allow, "mcp__gh__read".to_owned()),
                (RuleArray::Deny, "mcp__gh__*".to_owned()),
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(tally.other, 1);
        assert!(rules.unreadable().is_empty());
        // A symlinked or invalid project file is not read, only named.
        symlink(
            root.join("dotfiles/x.json"),
            root.join("proj/.claude/settings.local.json"),
        )
        .unwrap();
        fs::write(root.join("dotfiles/x.json"), "{}").unwrap();
        fs::write(
            root.join("proj/.claude/settings.json"),
            "{\"permissions\": [CANARY",
        )
        .unwrap();
        let rules = ProjectRules::read(&env);
        assert_eq!(rules.unreadable().len(), 2);
        assert_eq!(rules.tally("gh", &forms), RuleTally::default());
        // A working directory whose project settings file is the user
        // settings file is not read twice.
        let mut home = env;
        home.claude_config_dir = Some(OsString::from(root.join("proj/.claude")));
        fs::remove_file(root.join("proj/.claude/settings.local.json")).unwrap();
        fs::write(
            root.join("proj/.claude/settings.json"),
            r#"{"permissions":{"allow":["mcp__gh__read"]}}"#,
        )
        .unwrap();
        fs::write(
            root.join("proj/.claude/.claude.json"),
            fs::read(root.join("claude/.claude.json")).unwrap(),
        )
        .unwrap();
        let rules = ProjectRules::read(&home);
        assert!(rules.unreadable().is_empty());
        assert_eq!(rules.tally("gh", &forms), RuleTally::default());
    }
}
