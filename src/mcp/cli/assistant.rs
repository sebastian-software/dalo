//! `assistant install`, `assistant status` and `assistant uninstall`. The
//! `dalo-mcp` skill lives in the Dalo store's local source
//! (`local/skills/dalo-mcp`), written by Dalo's bundle installer with its
//! receipt and recovery rules, and `dalo sync` links it into every target.
//!
//! `install` and `uninstall` write the Dalo store, so without `--dry-run`
//! they hold its exclusive store lock, the lock core Dalo writers take, for
//! the whole write. The dispatcher then skips the shared parent lock: two
//! handles of one process would conflict. `status` and dry runs keep the
//! shared lock.

use serde_json::json;

use crate::assistant::{
    AssistantInstallAction, MCP_SLOT, install_mcp, mcp_pending_removal, uninstall_mcp,
};
use crate::error::DaloError;
use crate::mcp::error::{Error, Result};
use crate::mcp::next::Recovery;
use crate::mcp::output::{Report, display, escape_field};
use crate::mcp::store::StorePaths;

use super::{AssistantSubcommand, Command};

/// Whether the command writes the `dalo-mcp` skill: `install` or `uninstall`.
fn writes(command: AssistantSubcommand) -> bool {
    matches!(
        command,
        AssistantSubcommand::Install | AssistantSubcommand::Uninstall
    )
}

/// Whether the command takes the exclusive core lock of the Dalo store
/// instead of the dispatcher's shared parent lock.
pub(super) fn takes_core_lock(command: &Command, dry_run: bool) -> bool {
    matches!(command, Command::Assistant { command } if writes(*command)) && !dry_run
}

/// Runs an assistant command against the Dalo store that holds the MCP
/// store. `install` and `uninstall`, their dry runs included, refuse an MCP
/// store that is not the `mcp` directory of that Dalo store, because the lock
/// they take must cover exactly the store they write.
pub(super) fn run(
    paths: &StorePaths,
    recovery: &Recovery,
    command: AssistantSubcommand,
    dry_run: bool,
) -> Result<(Report, Option<Error>)> {
    let parent = crate::store::StorePaths::new(
        paths
            .root
            .parent()
            .expect("the MCP store lies inside the Dalo store")
            .to_path_buf(),
    );
    let blocked = |error: DaloError| Error::AssistantBlocked {
        reason: error.to_string(),
    };
    if !parent.config_file.exists() {
        return Err(Error::AssistantBlocked {
            reason: format!(
                "the Dalo store {} is not initialized; run `dalo init` first",
                display(&parent.root)
            ),
        });
    }
    if writes(command) && paths.parent_dalo_root() != Some(parent.root.as_path()) {
        return Err(Error::AssistantBlocked {
            reason: format!(
                "the MCP store {} is not the `mcp` directory of the Dalo store {}; use that store's own `mcp` directory",
                display(&paths.root),
                display(&parent.root)
            ),
        });
    }
    let _lock = if writes(command) && !dry_run {
        Some(
            crate::store::StoreLock::acquire(&parent).map_err(|error| match error {
                DaloError::StoreLocked { path } => Error::StoreLocked { path },
                DaloError::UnsafeStoreLock { path, reason } => {
                    Error::UnsafeStoreLock { path, reason }
                }
                error => blocked(error),
            })?,
        )
    } else {
        None
    };
    let (name, dry_run) = match command {
        AssistantSubcommand::Install => ("install", dry_run),
        AssistantSubcommand::Status => ("status", true),
        AssistantSubcommand::Uninstall => ("uninstall", dry_run),
    };
    let (state, installed, action) = if command == AssistantSubcommand::Uninstall {
        let installed = uninstall_mcp(&parent, dry_run).map_err(blocked)?;
        let state = if installed.is_some() {
            "installed"
        } else {
            "missing"
        };
        let action = if installed.is_some() {
            "remove"
        } else {
            "none"
        };
        (state, installed, action)
    } else {
        let report = install_mcp(&parent, dry_run).map_err(blocked)?;
        let (state, action) = match report.action {
            AssistantInstallAction::Install => ("missing", "install"),
            AssistantInstallAction::Update => ("update_available", "update"),
            AssistantInstallAction::Existing => ("current", "none"),
        };
        let action = if command == AssistantSubcommand::Status {
            "none"
        } else {
            action
        };
        (state, report.previous_version, action)
    };
    // `status` and dry runs report what an interrupted removal left and leave
    // it; `install` and `uninstall` have deleted it by now.
    let pending_removal = if dry_run {
        mcp_pending_removal(&parent)
            .map_err(blocked)?
            .map(|path| display(&path))
    } else {
        None
    };
    let skill_path = display(&parent.local_skills_dir.join(MCP_SLOT));
    let next = match (command, action, dry_run) {
        (AssistantSubcommand::Status, ..) => matches!(state, "missing" | "update_available")
            .then(|| recovery.command("assistant install"))
            .flatten(),
        (_, "none", _) => None,
        (AssistantSubcommand::Install, _, true) => recovery.command("assistant install"),
        (_, _, true) => recovery.command("assistant uninstall"),
        (_, _, false) => Some("dalo --dry-run sync".to_owned()),
    };
    let data = json!({
        "command": name,
        "dry_run": dry_run,
        "path": skill_path,
        "version": env!("CARGO_PKG_VERSION"),
        "state": state,
        "installed_version": installed,
        "action": action,
        "next_command": next,
        "pending_removal": pending_removal,
    });
    // The paths are escaped as fields: a store path with a line break
    // cannot forge a line such as `next:`.
    let mut text = format!("dalo-mcp skill: {state} at {}", escape_field(&skill_path));
    if let Some(installed) = &installed {
        text.push_str(&format!(" (Dalo {installed})"));
    }
    if let Some(pending_removal) = &pending_removal {
        text.push_str(&format!(
            "\nan interrupted removal left {}; the next install or uninstall deletes it",
            escape_field(pending_removal)
        ));
    }
    if action != "none" {
        let done = match action {
            "install" => "installed",
            "update" => "updated",
            _ => "removed",
        };
        text.push_str(&if dry_run {
            format!("\nwould {action}")
        } else {
            format!("\n{done}")
        });
    }
    if let Some(next) = &next {
        text.push_str(&format!(
            "\nnext: {}",
            crate::term::printable_command(next).unwrap_or(crate::term::UNPRINTABLE_COMMAND)
        ));
    }
    Ok((Report::new(data, text), None))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::Path;

    use clap::Parser;
    use serde_json::Value;

    use crate::mcp::cli::{Cli, run_in_process};
    use crate::mcp::store::Environment;
    use crate::store::{StoreLock, StorePaths, init_store};

    /// An initialized Dalo store whose lock file exists, as after `dalo init`.
    fn dalo_store(temp: &Path) -> StorePaths {
        let paths = StorePaths::new(temp.join("dalo"));
        init_store(paths.root.clone(), false).unwrap();
        drop(StoreLock::acquire(&paths).unwrap());
        paths
    }

    /// Runs `dalo mcp --store <mcp> --json <args>` in this process.
    fn run(mcp: &Path, args: &[&str]) -> (u8, Value) {
        let env = Environment {
            home: Some(OsString::from(mcp.join("home"))),
            ..Environment::default()
        };
        let cli = Cli::try_parse_from(
            ["dalo-mcp", "--store", mcp.to_str().unwrap(), "--json"]
                .into_iter()
                .chain(args.iter().copied()),
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_in_process(&cli, &env, &mut out, &mut err);
        // A failure prints only the error document, on stderr.
        let document = if out.is_empty() { &err } else { &out };
        let report = serde_json::from_slice(document)
            .unwrap_or_else(|_| panic!("{args:?}: {}", String::from_utf8_lossy(&err)));
        (code, report)
    }

    /// A store path with a line break is escaped in the text output, so it
    /// cannot forge a `next:` line, and the command is left out.
    #[test]
    fn a_store_path_with_a_line_break_should_not_forge_a_line() {
        let temp = tempfile::tempdir().unwrap();
        let paths = StorePaths::new(temp.path().join("s\nnext: forged"));
        init_store(paths.root.clone(), false).unwrap();
        drop(StoreLock::acquire(&paths).unwrap());
        let mcp = paths.root.join("mcp");
        let env = Environment {
            home: Some(OsString::from(temp.path().join("home"))),
            ..Environment::default()
        };
        for args in [
            &["assistant", "status"][..],
            &["--dry-run", "assistant", "install"],
        ] {
            let cli = Cli::try_parse_from(
                ["dalo-mcp", "--store", mcp.to_str().unwrap()]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .unwrap();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_in_process(&cli, &env, &mut out, &mut err);
            let out = String::from_utf8(out).unwrap();
            assert_eq!(code, 0, "{args:?}: {out}{}", String::from_utf8_lossy(&err));
            assert!(
                !out.lines().any(|line| line.starts_with("next: forged")),
                "{args:?}: {out}"
            );
            assert!(out.contains("s\\nnext: forged"), "{args:?}: {out}");
            assert!(
                out.contains(crate::term::UNPRINTABLE_COMMAND),
                "{args:?}: {out}"
            );
        }
    }

    #[test]
    fn assistant_should_write_hold_the_exclusive_core_lock_of_the_dalo_store() {
        let temp = tempfile::tempdir().unwrap();
        let paths = dalo_store(temp.path());
        let mcp = paths.root.join("mcp");
        for (command, action) in [("install", "install"), ("uninstall", "remove")] {
            fs::write(&paths.lock_guard_file, "").unwrap();
            let (code, report) = run(&mcp, &["assistant", command]);
            assert_eq!(code, 0, "{report:#}");
            assert_eq!(report["action"], action, "{report:#}");
            // Only the core lock records its holder; the shared parent lock
            // opens the file read-only and would have conflicted with it.
            assert_eq!(
                fs::read_to_string(&paths.lock_guard_file).unwrap(),
                format!("pid={}\n", std::process::id())
            );
        }
    }

    #[test]
    fn a_busy_core_lock_should_fail_with_store_locked() {
        let temp = tempfile::tempdir().unwrap();
        let paths = dalo_store(temp.path());
        let mcp = paths.root.join("mcp");
        let (code, _) = run(&mcp, &["assistant", "install"]);
        assert_eq!(code, 0);
        let skill = paths.local_skills_dir.join("dalo-mcp");
        let _held = StoreLock::acquire(&paths).unwrap();
        for command in ["uninstall", "install"] {
            let (code, report) = run(&mcp, &["assistant", command]);
            assert_eq!(code, 3, "{command}: {report:#}");
            assert_eq!(report["error"]["reason"], "store_locked", "{report:#}");
            assert!(skill.join("SKILL.md").is_file(), "{command}");
        }
    }

    #[test]
    fn writes_and_their_dry_runs_should_refuse_an_mcp_store_with_another_name() {
        let temp = tempfile::tempdir().unwrap();
        let paths = dalo_store(temp.path());
        let custom = paths.root.join("custom");
        for args in [
            &["assistant", "install"][..],
            &["--dry-run", "assistant", "install"],
            &["assistant", "uninstall"],
            &["--dry-run", "assistant", "uninstall"],
        ] {
            let (code, report) = run(&custom, args);
            assert_eq!(code, 1, "{args:?}: {report:#}");
            assert_eq!(report["error"]["reason"], "assistant_blocked", "{report:#}");
            assert!(
                report["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("is not the `mcp` directory of the Dalo store"),
                "{report:#}"
            );
            assert!(!paths.local_skills_dir.join("dalo-mcp").exists());
        }
        assert!(!custom.exists());
        // The read-only status still reports the skill.
        let (code, report) = run(&custom, &["assistant", "status"]);
        assert_eq!(code, 0, "{report:#}");
        assert_eq!(report["state"], "missing");
    }
}
