//! Dalo: whether it is installed, and the commands that make it deliver the
//! skill.
//!
//! dalo mcp only runs `dalo --version` (read-only, through the process runner,
//! from a fresh temporary directory, its output parsed and never printed).
//! While a `dalo` binary is on `PATH`, dalo mcp writes no skill folder; when
//! `dalo --version` fails or prints no version, the state is unknown and
//! dalo mcp writes nothing either (fail closed). Whether Dalo already delivers
//! the skill is decided from the filesystem alone
//! ([`super::target::is_dalo_link`]).

use std::path::Path;

use crate::mcp::process::{Invocation, ProcessRunner, find_program};
use crate::mcp::store::Environment;

use super::bundle::SKILL_NAME;
use super::receipt::is_version;

/// The repository the printed `dalo source add` points to.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The release tag the binary was built from, set by a release build
/// through `DALO_MCP_RELEASE_TAG`; `None` for any other build.
pub const RELEASE_TAG: Option<&str> = option_env!("DALO_MCP_RELEASE_TAG");

/// What dalo mcp knows about Dalo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dalo {
    /// This Dalo binary includes and owns the MCP skill bundle.
    Bundled,
    /// No `dalo` on `PATH`.
    Absent,
    /// `dalo --version` reported this version.
    Present(String),
    /// `dalo` is on `PATH`, but `dalo --version` failed, timed out or
    /// printed no version.
    Unknown,
}

impl Dalo {
    /// The stable string form of the state.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Dalo::Absent => "absent",
            Dalo::Bundled | Dalo::Present(_) => "present",
            Dalo::Unknown => "unknown",
        }
    }

    /// The reported version.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        match self {
            Dalo::Bundled => Some(env!("CARGO_PKG_VERSION")),
            Dalo::Present(version) => Some(version),
            Dalo::Absent | Dalo::Unknown => None,
        }
    }
}

/// Looks `dalo` up on dalo-mcp's `PATH` and runs `dalo --version`.
#[must_use]
pub fn detect(env: &Environment, runner: &ProcessRunner) -> Dalo {
    let Some(program) = find_program(env.path.as_deref(), "dalo".as_ref()) else {
        return Dalo::Absent;
    };
    let Ok(dir) = tempfile::Builder::new().prefix("dalo-mcp-").tempdir() else {
        return Dalo::Unknown;
    };
    let invocation = Invocation::new(program)
        .arg("--version")
        .current_dir(dir.path());
    match runner.run(&invocation, env.path.as_deref()) {
        Ok(output) if output.success() && !output.truncated => {
            parse_version(&String::from_utf8_lossy(&output.stdout))
                .map_or(Dalo::Unknown, Dalo::Present)
        }
        _ => Dalo::Unknown,
    }
}

/// The version of `dalo --version` output: exactly one line `dalo
/// <version>`.
fn parse_version(stdout: &str) -> Option<String> {
    let line = stdout.strip_suffix('\n').unwrap_or(stdout);
    let version = line.strip_prefix("dalo ")?;
    is_version(version).then(|| version.to_owned())
}

/// The commands that make Dalo deliver the skill: `dalo source add` for
/// this repository's `skills/` directory (pinned with `--ref` only when the
/// binary was built from a release tag), `dalo target link claude` for the
/// Claude Code `skills` folder `claude_skills` when it is given (Dalo's own
/// Claude Code target ignores `CLAUDE_CONFIG_DIR`), and `dalo sync`.
#[must_use]
pub fn commands(claude_skills: Option<&Path>) -> Vec<String> {
    let mut add = format!("dalo source add {SKILL_NAME} {REPOSITORY} --subpath skills");
    if let Some(tag) = RELEASE_TAG.filter(|tag| is_ref(tag)) {
        add.push_str(&format!(" --ref {tag}"));
    }
    let mut commands = vec![add];
    if let Some(dir) = claude_skills {
        commands.push(format!(
            "dalo target link claude {}",
            shell_quote(&dir.to_string_lossy())
        ));
    }
    commands.push("dalo sync".to_owned());
    commands
}

/// Whether a release tag is a plain Git ref name worth printing.
fn is_ref(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && !tag.starts_with('-')
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'/'))
}

/// Quotes a word for a POSIX shell when it needs it.
#[must_use]
pub fn shell_quote(word: &str) -> String {
    let plain = !word.is_empty()
        && word.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'/' | b'.' | b'_' | b'-' | b'+' | b',' | b':' | b'@' | b'%' | b'='
                )
        });
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_version_line_is_a_version() {
        assert_eq!(parse_version("dalo 1.10.0\n").as_deref(), Some("1.10.0"));
        assert_eq!(parse_version("dalo 1.10.0").as_deref(), Some("1.10.0"));
        for garbage in [
            "dalo CANARY\n",
            "dalo 1.10.0\nmore\n",
            "1.10.0\n",
            "",
            "dalo \n",
        ] {
            assert_eq!(parse_version(garbage), None, "{garbage:?}");
        }
    }

    #[test]
    fn commands_and_quoting() {
        assert_eq!(shell_quote("/a/b"), "/a/b");
        assert_eq!(shell_quote("/a b/it's"), r"'/a b/it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert!(is_ref("v0.1.0"));
        assert!(!is_ref("-x"));
        assert!(!is_ref("a b"));
        let listed = commands(Some(Path::new("/w/cfg/skills")));
        assert!(listed[0].starts_with(&format!(
            "dalo source add dalo-mcp {REPOSITORY} --subpath skills"
        )));
        assert_eq!(listed[1], "dalo target link claude /w/cfg/skills");
        assert_eq!(listed[2], "dalo sync");
        assert_eq!(commands(None).len(), 2);
        assert_eq!(Dalo::Unknown.as_str(), "unknown");
        assert_eq!(Dalo::Present("1.0.0".into()).version(), Some("1.0.0"));
        assert_eq!(Dalo::Absent.version(), None);
    }
}
