//! Checks of a header helper path and its arguments. Dalo never runs the
//! helper: it checks only that the path is absolute, exists and is an
//! executable regular file, and warns when the helper or its directory is
//! writable by group or others.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::mcp::error::{Error, Result};

fn invalid(why: &'static str) -> Error {
    Error::BindingCommandInvalid { why }
}

/// Whether a command is syntactically acceptable: non-empty, absolute and
/// free of control characters. The persisted file is checked with this rule.
pub(crate) fn valid_syntax(command: &str) -> bool {
    command.starts_with('/') && !command.chars().any(char::is_control)
}

/// Whether an argument is acceptable: free of control characters.
pub(crate) fn valid_arg(arg: &str) -> bool {
    !arg.chars().any(char::is_control)
}

/// Why a helper on disk cannot run, without its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperProblem {
    /// The file does not exist.
    Missing,
    /// The file exists but cannot be inspected.
    Uninspectable,
    /// The path is not a regular file.
    NotRegular,
    /// The file is not executable.
    NotExecutable,
}

impl HelperProblem {
    /// The stable code.
    pub fn as_str(self) -> &'static str {
        match self {
            HelperProblem::Missing => "helper_missing",
            HelperProblem::Uninspectable => "helper_uninspectable",
            HelperProblem::NotRegular => "helper_not_regular",
            HelperProblem::NotExecutable => "helper_not_executable",
        }
    }

    /// Why, in words, without the path.
    pub fn why(self) -> &'static str {
        match self {
            HelperProblem::Missing => "the file does not exist",
            HelperProblem::Uninspectable => "the file cannot be inspected",
            HelperProblem::NotRegular => "the path is not a regular file",
            HelperProblem::NotExecutable => "the file is not executable",
        }
    }
}

/// Unsafe permissions of a helper, without its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperRisk {
    /// The helper is writable by group or others.
    Writable,
    /// Its directory is writable by group or others and not sticky.
    DirectoryWritable,
}

impl HelperRisk {
    /// The stable code.
    pub fn as_str(self) -> &'static str {
        match self {
            HelperRisk::Writable => "helper_writable",
            HelperRisk::DirectoryWritable => "helper_directory_writable",
        }
    }

    /// The warning, without the path.
    pub fn warning(self) -> &'static str {
        match self {
            HelperRisk::Writable => {
                "the header helper is writable by group or others; anyone who can change it can read the credentials it prints"
            }
            HelperRisk::DirectoryWritable => {
                "the directory of the header helper is writable by group or others; anyone who can replace the helper can read the credentials it prints"
            }
        }
    }
}

/// What a look at an absolute helper path on disk found: whether it can run,
/// and its unsafe permissions. Nothing is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// Why it cannot run; `None` when it is an executable regular file.
    pub problem: Option<HelperProblem>,
    /// Its unsafe permissions.
    pub risks: Vec<HelperRisk>,
}

/// Inspects an absolute helper path on disk (`stat` only, nothing runs).
pub fn inspect(command: &str) -> Health {
    let path = Path::new(command);
    let failed = |problem| Health {
        problem: Some(problem),
        risks: Vec::new(),
    };
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failed(HelperProblem::Missing);
        }
        Err(_) => return failed(HelperProblem::Uninspectable),
    };
    if !metadata.is_file() {
        return failed(HelperProblem::NotRegular);
    }
    let mode = metadata.permissions().mode();
    if mode & 0o111 == 0 {
        return failed(HelperProblem::NotExecutable);
    }
    let mut risks = Vec::new();
    if mode & 0o022 != 0 {
        risks.push(HelperRisk::Writable);
    }
    // Both the directory of the configured path (where a symlink can be
    // replaced) and the directory of the file it resolves to.
    let configured = path.parent().map(Path::to_path_buf);
    let resolved = std::fs::canonicalize(path)
        .ok()
        .and_then(|target| target.parent().map(Path::to_path_buf));
    let writable = [configured, resolved]
        .into_iter()
        .flatten()
        .any(|directory| {
            std::fs::metadata(&directory).is_ok_and(|metadata| {
                let mode = metadata.permissions().mode();
                // A sticky directory (such as /tmp) still lets others create
                // files, but not replace one they do not own.
                mode & 0o022 != 0 && mode & 0o1000 == 0
            })
        });
    if writable {
        risks.push(HelperRisk::DirectoryWritable);
    }
    Health {
        problem: None,
        risks,
    }
}

/// Checks the helper path on disk. Returns the warnings to show; the path
/// itself is never part of an error or a warning.
pub fn check_command(command: &str) -> Result<Vec<String>> {
    if command.chars().any(char::is_control) {
        return Err(invalid("the path contains a control character"));
    }
    if !command.starts_with('/') {
        return Err(invalid(
            "the path is not absolute (desktop-launched clients do not have the terminal PATH)",
        ));
    }
    let health = inspect(command);
    if let Some(problem) = health.problem {
        return Err(invalid(problem.why()));
    }
    Ok(health
        .risks
        .iter()
        .map(|risk| risk.warning().to_owned())
        .collect())
}

/// Checks the helper arguments.
pub fn check_args(args: &[String]) -> Result<()> {
    if args.iter().all(|arg| valid_arg(arg)) {
        Ok(())
    } else {
        Err(invalid("an argument contains a control character"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, mode: u32) {
        std::fs::write(path, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn why(result: Result<Vec<String>>) -> &'static str {
        match result {
            Err(Error::BindingCommandInvalid { why }) => why,
            other => panic!("expected binding_command_invalid, got {other:?}"),
        }
    }

    #[test]
    fn command_should_be_an_absolute_executable_file() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("bin");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let helper = dir.join("helper");
        write(&helper, 0o700);
        let text = helper.to_str().unwrap();
        assert_eq!(check_command(text).unwrap(), Vec::<String>::new());
        assert!(why(check_command("bin/helper")).contains("not absolute"));
        assert!(why(check_command(&format!("{text}-missing"))).contains("does not exist"));
        assert!(why(check_command(dir.to_str().unwrap())).contains("regular file"));
        assert!(why(check_command("/opt/a\nb")).contains("control"));
        write(&helper, 0o600);
        assert!(why(check_command(text)).contains("not executable"));
        write(&helper, 0o722);
        assert_eq!(check_command(text).unwrap().len(), 1);
        write(&helper, 0o700);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        let warnings = check_command(text).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("directory"));
        assert!(warnings.iter().all(|warning| !warning.contains(text)));
        assert_eq!(inspect(text).risks, [HelperRisk::DirectoryWritable]);
        assert_eq!(
            inspect(&format!("{text}-missing")).problem,
            Some(HelperProblem::Missing)
        );
        assert_eq!(
            HelperProblem::NotExecutable.as_str(),
            "helper_not_executable"
        );
    }

    #[test]
    fn a_symlink_in_a_writable_directory_should_warn() {
        let temp = tempfile::tempdir().unwrap();
        let private = temp.path().join("private");
        let shared = temp.path().join("shared");
        for dir in [&private, &shared] {
            std::fs::create_dir(dir).unwrap();
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let helper = private.join("helper");
        write(&helper, 0o700);
        let link = shared.join("helper");
        std::os::unix::fs::symlink(&helper, &link).unwrap();
        let text = link.to_str().unwrap();
        assert_eq!(inspect(text).risks, []);
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(inspect(text).risks, [HelperRisk::DirectoryWritable]);
        // A sticky shared directory does not let others replace the link.
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(inspect(text).risks, []);
        // The resolved file's directory still counts on its own.
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(inspect(text).risks, [HelperRisk::DirectoryWritable]);
    }

    #[test]
    fn args_should_reject_control_characters() {
        assert!(check_args(&["--alias".to_owned(), "a b $c".to_owned()]).is_ok());
        assert!(check_args(&["a\tb".to_owned()]).is_err());
        assert!(valid_syntax("/opt/h"));
        assert!(!valid_syntax("opt/h"));
        assert!(!valid_syntax(""));
    }
}
