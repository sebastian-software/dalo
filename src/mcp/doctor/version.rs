//! The harness version probe of `doctor`: `<program> --version` through
//! [`ProcessRunner`], with the normal timeout, from a fresh temporary
//! directory (neutral: no project configuration of dalo-mcp's working
//! directory), with `DISABLE_AUTOUPDATER=1` and the harness environment
//! dalo mcp resolved (`HOME`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR`).
//!
//! Child output is parsed only. A version is shown only when it has the
//! shape of a verified version (the same text around a numeric version
//! token, such as `2.1.312 (Claude Code)` next to `2.1.310 (Claude Code)`);
//! any other output is reported as unrecognized and never printed.
//!
//! [`newer_patch`] narrows the leniency for a release right after the newest
//! verified one: only a token of exactly three numeric parts without a
//! suffix and without a leading zero in a part, on the same major.minor line
//! as the newest verified version and with a higher patch number, counts; a
//! part that overflows `u64` does not.

use crate::mcp::adapter::Adapter;
use crate::mcp::store::Environment;
use crate::process::{Exit, Invocation, ProcessRunner, RunError, find_program};

/// The longest version line dalo mcp shows.
const MAX_VERSION_LEN: usize = 64;

/// What `<program> --version` reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Probe {
    /// The program is not on `PATH`.
    NotFound,
    /// A version line with the shape of a verified version.
    Version(String),
    /// The program ran, but its output has no recognizable version.
    Unrecognized,
    /// The program failed: the exit status, `timeout`, or `could not be
    /// started`; never its output.
    Failed(String),
}

/// Whether `token` is a numeric version: digits and dots, starting and
/// ending with a digit, optionally followed by `-` or `+` and ASCII
/// letters, digits and dots.
fn is_version_token(token: &str) -> bool {
    let (core, rest) = match token.split_once(['-', '+']) {
        Some((_, "")) => return false,
        Some((core, rest)) => (core, rest),
        None => (token, ""),
    };
    core.split('.').count() >= 2
        && core
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && rest
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.')
}

/// The version line, when it has the shape of one of the `verified`
/// versions: the same prefix and suffix around a version token.
pub(super) fn recognize(line: &str, verified: &[&str]) -> Option<String> {
    if line.len() > MAX_VERSION_LEN {
        return None;
    }
    verified.iter().find_map(|known| {
        let token = known.split(' ').find(|word| is_version_token(word))?;
        let start = known.find(token)?;
        let (prefix, suffix) = (&known[..start], &known[start + token.len()..]);
        let middle = line.strip_prefix(prefix)?.strip_suffix(suffix)?;
        is_version_token(middle).then(|| line.to_owned())
    })
}

/// The version token of a version line: its first word that is a numeric
/// version.
fn version_token(line: &str) -> Option<&str> {
    line.split(' ').find(|word| is_version_token(word))
}

/// A strict `X.Y.Z` version: exactly three parts of ASCII digits, no
/// suffix, and no part with a leading zero (`0` itself is fine, `0317` is
/// not); `None` when a part overflows `u64`.
fn strict_version(token: &str) -> Option<(u64, u64, u64)> {
    let mut parts = token.split('.').map(|part| {
        if part.is_empty()
            || !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        part.parse::<u64>().ok()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// When the recognized line `found` is a strict `X.Y.Z` version on the
/// same major.minor line as the newest strict verified version, with a
/// higher patch number: that newest verified version token.
pub(super) fn newer_patch(found: &str, verified: &[&str]) -> Option<String> {
    let found = strict_version(version_token(found)?)?;
    let (newest, token) = verified
        .iter()
        .filter_map(|known| {
            let token = version_token(known)?;
            strict_version(token).map(|version| (version, token))
        })
        .max_by_key(|(version, _)| *version)?;
    (found.0 == newest.0 && found.1 == newest.1 && found.2 > newest.2).then(|| token.to_owned())
}

/// Runs `<program> --version` for an adapter.
pub(super) fn probe(adapter: &dyn Adapter, env: &Environment, runner: &ProcessRunner) -> Probe {
    let Some(program) = find_program(env.path.as_deref(), adapter.program().as_ref()) else {
        return Probe::NotFound;
    };
    let Ok(dir) = tempfile::Builder::new().prefix("dalo-mcp-").tempdir() else {
        return Probe::Failed("no temporary directory".to_owned());
    };
    let mut invocation = Invocation::new(program)
        .args(["--version"])
        .current_dir(dir.path())
        .env("DISABLE_AUTOUPDATER", "1");
    if let Ok(home) = env.home() {
        invocation = invocation.env("HOME", home);
    }
    if let Ok(codex_home) = env.codex_home() {
        invocation = invocation.env("CODEX_HOME", codex_home);
    }
    invocation = match env.claude_config_dir() {
        Ok(Some(config_dir)) => invocation.env("CLAUDE_CONFIG_DIR", config_dir),
        _ if env.claude_config_dir_empty() => invocation.env("CLAUDE_CONFIG_DIR", ""),
        _ => invocation.env_remove("CLAUDE_CONFIG_DIR"),
    };
    match runner.run(&invocation, env.path.as_deref()) {
        Ok(output) if output.success() && !output.truncated => {
            let text = String::from_utf8_lossy(&output.stdout);
            let line = text.lines().next().unwrap_or_default().trim();
            recognize(line, adapter.verified_versions()).map_or(Probe::Unrecognized, Probe::Version)
        }
        Ok(output) => Probe::Failed(match output.exit {
            _ if output.truncated => "oversized output".to_owned(),
            Exit::Code(code) => format!("exit status {code}"),
            Exit::Signal(signal) => format!("terminated by signal {signal}"),
            Exit::Unknown => "unknown exit status".to_owned(),
        }),
        Err(RunError::NotFound { .. }) => Probe::NotFound,
        Err(RunError::Timeout { .. }) => Probe::Failed("timeout".to_owned()),
        Err(RunError::Spawn { .. }) => Probe::Failed("could not be started".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &[&str] = &["2.1.310 (Claude Code)"];
    const CODEX: &[&str] = &["codex-cli 0.165.0"];

    #[test]
    fn only_version_shaped_lines_should_be_recognized() {
        assert_eq!(
            recognize("2.1.312 (Claude Code)", CLAUDE).as_deref(),
            Some("2.1.312 (Claude Code)")
        );
        assert_eq!(
            recognize("codex-cli 0.166.0-alpha.1", CODEX).as_deref(),
            Some("codex-cli 0.166.0-alpha.1")
        );
        assert_eq!(
            recognize("codex-cli 0.165.0", CODEX).as_deref(),
            Some("codex-cli 0.165.0")
        );
        for line in [
            "CANARY_FAKE (Claude Code)",
            "2.1 secret (Claude Code)",
            "codex-cli ghp_secret",
            "codex-cli 1.",
            "codex-cli .1.2",
            "codex-cli 1.2-",
            "2.1.312",
            "",
        ] {
            assert_eq!(recognize(line, CLAUDE), None, "{line}");
            assert_eq!(recognize(line, CODEX), None, "{line}");
        }
        assert_eq!(
            recognize(&format!("codex-cli 1.{}", "1".repeat(80)), CODEX),
            None
        );
    }

    #[test]
    fn only_a_newer_strict_patch_on_the_newest_line_should_be_lenient() {
        let claude = crate::mcp::adapter::claude::VERIFIED_VERSIONS;
        let codex = crate::mcp::adapter::codex::VERIFIED_VERSIONS;
        let newest = |line: &str, verified: &[&str]| newer_patch(line, verified);
        assert_eq!(
            newest("2.1.317 (Claude Code)", claude).as_deref(),
            Some("2.1.316")
        );
        assert_eq!(
            newest("codex-cli 0.166.1", codex).as_deref(),
            Some("0.166.0")
        );
        for (line, verified) in [
            ("2.1.316 (Claude Code)", claude),
            ("2.1.291 (Claude Code)", claude),
            ("2.1.300 (Claude Code)", claude),
            ("2.2.0 (Claude Code)", claude),
            ("3.1.317 (Claude Code)", claude),
            ("2.1 (Claude Code)", claude),
            ("2.1.317.1 (Claude Code)", claude),
            ("2.1.99999999999999999999 (Claude Code)", claude),
            ("2.1.0317 (Claude Code)", claude),
            ("02.1.317 (Claude Code)", claude),
            ("2.01.317 (Claude Code)", claude),
            ("codex-cli 0.166.1-alpha.1", codex),
            ("codex-cli 0.166.1+build", codex),
            ("codex-cli 0.167.0", codex),
            ("codex-cli 0.165.9", codex),
            ("codex-cli", codex),
        ] {
            assert_eq!(newest(line, verified), None, "{line}");
        }
        // The newest verified version is chosen numerically, not by order.
        assert_eq!(
            newest("codex-cli 0.10.3", &["codex-cli 0.10.2", "codex-cli 0.9.9"]).as_deref(),
            Some("0.10.2")
        );
        // A verified list without a strict version allows nothing.
        assert_eq!(newest("codex-cli 0.1.1", &["codex-cli 0.1"]), None);
        assert_eq!(strict_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(strict_version("1.2.+3"), None);
        assert_eq!(strict_version("1..3"), None);
        assert_eq!(strict_version("0.10.0"), Some((0, 10, 0)));
        assert_eq!(strict_version("2.1.0317"), None, "a leading zero");
        assert_eq!(strict_version("2.1.00"), None);
    }

    #[test]
    fn a_missing_program_should_be_not_found() {
        let env = Environment::default();
        assert_eq!(
            probe(
                &crate::mcp::adapter::codex::CodexAdapter,
                &env,
                &ProcessRunner::default()
            ),
            Probe::NotFound
        );
    }
}
