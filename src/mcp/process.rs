//! The shared external-program runner.
//!
//! Programs run without a shell, with stdin connected to null and an explicit
//! environment: the inherited one minus the variables the caller removes, plus
//! the variables the caller sets (for example the resolved `CODEX_HOME`, or
//! the Claude Code adapter's `HOME`, `CLAUDE_CONFIG_DIR` and
//! `MCP_CLIENT_SECRET`). The child's `PATH` is always the `PATH` value dalo-mcp
//! was given (`Environment.path`), not the process's own, and an invocation
//! can name the child's working directory.
//! stdout and stderr are drained on reader threads with a size cap; the
//! timeout polls `try_wait`.
//!
//! **Child output is never printed.** stdout is returned in memory for
//! parsing only, and stderr is drained and dropped, because a harness CLI can
//! echo foreign secrets from a broken config line. Errors name only the
//! program, the exit status or signal, and `timeout` or `not-found`.
//!
//! An invocation can carry its own timeout ([`Invocation::timeout`]).
//!
//! Git runs in a separate process group, which is terminated on timeout.
//! Other invocations terminate only the direct child on a process timeout;
//! a descendant that keeps a pipe open can outlive the deadline.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::process::KillScope;

/// Default timeout of a run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// Default cap on the captured stdout, in bytes.
pub const DEFAULT_MAX_OUTPUT: usize = 1024 * 1024;
/// Interval of the `try_wait` polling.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// One program invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// The program: an absolute path, or a bare name looked up on `PATH`.
    pub program: PathBuf,
    /// The arguments.
    pub args: Vec<OsString>,
    /// Variables set on top of the inherited environment.
    pub env: Vec<(OsString, OsString)>,
    /// Inherited variables removed from the child environment; a variable
    /// that is also set is set.
    pub remove: Vec<OsString>,
    /// The child's working directory; `None` inherits dalo-mcp's.
    pub cwd: Option<PathBuf>,
    /// The timeout of this invocation; `None` uses the runner's.
    pub timeout: Option<Duration>,
}

impl Invocation {
    /// An invocation without arguments or extra variables.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            remove: Vec::new(),
            cwd: None,
            timeout: None,
        }
    }

    /// Adds one argument.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets a variable in the child environment (for example the Claude Code adapter's `MCP_CLIENT_SECRET`).
    pub fn env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// Removes an inherited variable from the child environment, unless it
    /// is also set with [`Invocation::env`].
    pub fn env_remove(mut self, name: impl Into<OsString>) -> Self {
        self.remove.push(name.into());
        self
    }

    /// Sets the child's working directory.
    pub fn current_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// Sets the timeout of this invocation.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

/// How a finished program ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    /// It exited with a code.
    Code(i32),
    /// It was terminated by a signal (Unix).
    Signal(i32),
    /// Neither is known.
    Unknown,
}

/// The output of a finished program. Only stdout is kept.
#[derive(Clone, PartialEq, Eq)]
pub struct Output {
    /// How it ended.
    pub exit: Exit,
    /// stdout, up to the cap. For parsing only; never print it.
    pub stdout: Vec<u8>,
    /// Whether stdout exceeded the cap and was cut.
    pub truncated: bool,
}

impl Output {
    /// Whether the program exited with code 0.
    pub fn success(&self) -> bool {
        self.exit == Exit::Code(0)
    }
}

impl fmt::Debug for Output {
    /// Child output can hold secrets; only its size is shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Output")
            .field("exit", &self.exit)
            .field("stdout", &format_args!("<{} bytes>", self.stdout.len()))
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Why a program could not be run to completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program was not found.
    NotFound {
        /// The program.
        program: PathBuf,
    },
    /// The program did not finish, or did not close its output, in time.
    Timeout {
        /// The program.
        program: PathBuf,
    },
    /// The program could not be started.
    Spawn {
        /// The program.
        program: PathBuf,
        /// The I/O error kind (the OS message is not kept).
        kind: std::io::ErrorKind,
    },
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::NotFound { program } => write!(f, "{}: not-found", program.display()),
            RunError::Timeout { program } => write!(f, "{}: timeout", program.display()),
            RunError::Spawn { program, kind } => write!(
                f,
                "{}: cannot start: {}",
                program.display(),
                std::io::Error::from(*kind)
            ),
        }
    }
}

impl std::error::Error for RunError {}

/// Runs external programs with a timeout and an output cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessRunner {
    /// The timeout of a run, output included.
    pub timeout: Duration,
    /// The stdout cap, in bytes.
    pub max_output: usize,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            max_output: DEFAULT_MAX_OUTPUT,
        }
    }
}

/// Drains a pipe, keeping at most `cap` bytes, and reports the kept bytes and
/// whether more were seen.
fn drain(mut pipe: impl Read, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let room = cap.saturating_sub(kept.len());
                if read > room {
                    truncated = true;
                }
                kept.extend_from_slice(&buffer[..read.min(room)]);
            }
        }
    }
    (kept, truncated)
}

impl ProcessRunner {
    /// Runs an invocation. A bare program name is looked up in `path`
    /// (the `PATH` value dalo mcp was given), never through a shell. The child
    /// gets `path` as its `PATH`, or no `PATH` when it is `None`.
    pub fn run(&self, invocation: &Invocation, path: Option<&OsStr>) -> Result<Output, RunError> {
        self.run_inner(invocation, path, None)
    }

    pub(crate) fn run_git(
        &self,
        invocation: &Invocation,
        path: Option<&OsStr>,
        protocols: &str,
    ) -> Result<Output, RunError> {
        self.run_inner(invocation, path, Some(protocols))
    }

    fn run_inner(
        &self,
        invocation: &Invocation,
        path: Option<&OsStr>,
        git_protocols: Option<&str>,
    ) -> Result<Output, RunError> {
        let program = if invocation.program.is_absolute() {
            invocation.program.clone()
        } else {
            find_program(path, invocation.program.as_os_str()).ok_or_else(|| {
                RunError::NotFound {
                    program: invocation.program.clone(),
                }
            })?
        };
        let mut command = Command::new(&program);
        command
            .args(&invocation.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match path {
            Some(path) => command.env("PATH", path),
            None => command.env_remove("PATH"),
        };
        for name in &invocation.remove {
            command.env_remove(name);
        }
        for (name, value) in &invocation.env {
            command.env(name, value);
        }
        if let Some(cwd) = &invocation.cwd {
            command.current_dir(cwd);
        }
        let scope = if let Some(protocols) = git_protocols {
            crate::git::configure_command(&mut command, protocols);
            KillScope::Group
        } else {
            KillScope::Child
        };
        let mut child = scope.spawn(&mut command).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                RunError::NotFound {
                    program: program.clone(),
                }
            } else {
                RunError::Spawn {
                    program: program.clone(),
                    kind: error.kind(),
                }
            }
        })?;
        let deadline = Instant::now() + invocation.timeout.unwrap_or(self.timeout);
        let (sender, receiver) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            let cap = self.max_output;
            thread::spawn(move || {
                let _ = sender.send(drain(stdout, cap));
            });
        }
        let (stderr_sender, stderr_receiver) = mpsc::channel();
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                drain(stderr, 0);
                let _ = stderr_sender.send(());
            });
        }
        let timeout = || RunError::Timeout {
            program: program.clone(),
        };
        let read_stdout = || {
            receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| timeout())
        };
        let read_stderr = || {
            stderr_receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| timeout())
        };
        // For Git, collect both pipes before reaping the child. If a helper
        // keeps a pipe open, the group can still be signalled safely.
        let git_output = if git_protocols.is_some() {
            match read_stdout().and_then(|stdout| Ok((stdout, read_stderr()?))) {
                Ok(output) => Some(output),
                Err(error) => {
                    scope.terminate(&mut child);
                    return Err(error);
                }
            }
        } else {
            None
        };
        let status = scope
            .wait(
                &mut child,
                deadline.saturating_duration_since(Instant::now()),
                POLL_INTERVAL,
            )
            .map_err(|error| RunError::Spawn {
                program: program.clone(),
                kind: error.kind(),
            })?
            .ok_or_else(timeout)?;
        let exit = exit_of(status);
        let (stdout, truncated) = match git_output {
            Some((stdout, ())) => stdout,
            None => read_stdout()?,
        };
        Ok(Output {
            exit,
            stdout,
            truncated,
        })
    }
}

fn exit_of(status: std::process::ExitStatus) -> Exit {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(code), _) => Exit::Code(code),
        (None, Some(signal)) => Exit::Signal(signal),
        (None, None) => Exit::Unknown,
    }
}

/// Looks a bare program name up in a `PATH` value without running it.
/// Relative `PATH` entries are skipped, and the file must be executable.
pub fn find_program(path: Option<&OsStr>, name: &OsStr) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drain_caps_and_flags_truncation() {
        let (kept, truncated) = drain(&b"abcdef"[..], 4);
        assert_eq!(kept, b"abcd");
        assert!(truncated);
        let (kept, truncated) = drain(&b"ab"[..], 4);
        assert_eq!(kept, b"ab");
        assert!(!truncated);
    }

    #[test]
    fn errors_name_program_and_reason_only() {
        let program = PathBuf::from("/bin/codex");
        assert_eq!(
            RunError::NotFound {
                program: program.clone()
            }
            .to_string(),
            "/bin/codex: not-found"
        );
        assert_eq!(
            RunError::Timeout {
                program: program.clone()
            }
            .to_string(),
            "/bin/codex: timeout"
        );
        assert!(
            RunError::Spawn {
                program,
                kind: std::io::ErrorKind::PermissionDenied
            }
            .to_string()
            .starts_with("/bin/codex: cannot start")
        );
        let output = Output {
            exit: Exit::Code(0),
            stdout: b"ghp_secret".to_vec(),
            truncated: false,
        };
        assert!(output.success());
        assert!(!format!("{output:?}").contains("ghp_secret"));
    }

    #[test]
    fn missing_programs_are_not_found() {
        let runner = ProcessRunner::default();
        let error = runner
            .run(
                &Invocation::new("dalo-mcp-no-such-program"),
                Some(OsStr::new("/nonexistent")),
            )
            .unwrap_err();
        assert!(matches!(error, RunError::NotFound { .. }));
        assert!(matches!(
            runner.run(&Invocation::new("x"), None).unwrap_err(),
            RunError::NotFound { .. }
        ));
        let error = runner
            .run(&Invocation::new("/nonexistent/dalo-mcp-prog"), None)
            .unwrap_err();
        assert!(matches!(error, RunError::NotFound { .. }));
        assert_eq!(
            find_program(Some(OsStr::new("relative:dir")), OsStr::new("sh")),
            None
        );
    }

    #[test]
    fn runs_without_a_shell_and_reports_exit() {
        let runner = ProcessRunner::default();
        let path = std::env::var_os("PATH");
        let output = runner
            .run(
                &Invocation::new("sh")
                    .args(["-c", "printf \"$DALO_MCP_TEST_VAR\"; echo err >&2; exit 3"])
                    .env("DALO_MCP_TEST_VAR", "value"),
                path.as_deref(),
            )
            .unwrap();
        assert_eq!(output.stdout, b"value");
        assert_eq!(output.exit, Exit::Code(3));
        assert!(!output.success());
        let output = runner
            .run(
                &Invocation::new("sh").args(["-c", "kill -9 $$"]),
                path.as_deref(),
            )
            .unwrap();
        assert_eq!(output.exit, Exit::Signal(9));
    }

    #[test]
    fn sets_path_cwd_and_removes_variables() {
        let runner = ProcessRunner::default();
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let script = "printf '%s|%s|%s|%s' \"$PATH\" \"$(pwd -P)\" \"${HOME-unset}\" \"${DALO_MCP_KEEP-unset}\"";
        let output = runner
            .run(
                &Invocation::new("/bin/sh")
                    .args(["-c", script])
                    .env_remove("HOME")
                    .env_remove("DALO_MCP_KEEP")
                    .env("DALO_MCP_KEEP", "kept")
                    .current_dir(&dir),
                Some(OsStr::new("/dalo-mcp/test-path")),
            )
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(
            text,
            format!("/dalo-mcp/test-path|{}|unset|kept", dir.display())
        );
        // A shell would set a default `PATH`; `env` shows the real one.
        let output = runner.run(&Invocation::new("/usr/bin/env"), None).unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(
            !text.lines().any(|line| line.starts_with("PATH=")),
            "{text}"
        );
    }

    #[test]
    fn git_timeout_terminates_a_helper_that_keeps_stderr_open() {
        let temp = tempfile::tempdir().unwrap();
        let invocation = Invocation::new("/bin/sh")
            .current_dir(temp.path())
            .args([
                "-c",
                "(: > started; /bin/sleep 2; : > survived) >/dev/null & exit 0",
            ])
            .timeout(Duration::from_secs(1));
        let result = ProcessRunner::default().run_git(&invocation, None, "file");

        assert!(matches!(result, Err(RunError::Timeout { .. })));
        assert!(temp.path().join("started").is_file());
        thread::sleep(Duration::from_millis(1_250));
        assert!(!temp.path().join("survived").exists());
    }

    #[test]
    fn timeouts_are_per_invocation() {
        let runner = ProcessRunner::default();
        let path = std::env::var_os("PATH");
        let error = runner
            .run(
                &Invocation::new("sh")
                    .args(["-c", "/bin/sleep 5"])
                    .timeout(Duration::from_millis(100)),
                path.as_deref(),
            )
            .unwrap_err();
        assert!(matches!(error, RunError::Timeout { .. }));
    }
}
