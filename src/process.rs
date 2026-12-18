//! The shared external-program runner.
//!
//! Programs run without a shell, with stdin connected to null and an explicit
//! environment: the inherited one minus the variables the caller removes, plus
//! the variables the caller sets (for example the resolved `CODEX_HOME`, or
//! the Claude Code adapter's `HOME`, `CLAUDE_CONFIG_DIR` and
//! `MCP_CLIENT_SECRET`). The child's `PATH` is always the `PATH` value dalo-mcp
//! was given (`Environment.path`), not the process's own, and an invocation
//! can name the child's working directory.
//! Capped stdout and discarded stderr are drained on reader threads. Core
//! Git captures output in uncapped temporary files. Both use a deadline.
//!
//! **Child output is never printed.** stdout is returned in memory for
//! parsing only, and stderr is drained and dropped, because a harness CLI can
//! echo foreign secrets from a broken config line. Errors name only the
//! program, the exit status or signal, and `timeout` or `not_found`.
//!
//! Git runs in a separate process group, which is terminated on timeout.
//! Other invocations terminate only the direct child on a process timeout;
//! a descendant that keeps a pipe open can outlive the deadline.
//!
//! The MCP login broker runs a harness CLI on a pseudo-terminal in its own
//! process group instead ([`PtyProcess`]); its output is not printed either.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

mod pty;

pub(crate) use pty::PtyProcess;
#[cfg(test)]
pub(crate) use pty::open_terminal;

#[derive(Clone, Copy)]
pub(crate) enum KillScope {
    Child,
    Group,
}

impl KillScope {
    pub(crate) fn spawn(self, command: &mut Command) -> io::Result<Child> {
        if let Self::Group = self {
            command.process_group(0);
        }
        command.spawn()
    }

    /// The caller still owns the unreaped child, so its PID cannot be reused.
    pub(crate) fn terminate(self, child: &mut Child) {
        if !matches!(self, Self::Group)
            || kill_process_group(Pid::from_child(child), Signal::KILL).is_err()
        {
            let _ = child.kill();
        }
        let _ = child.wait();
    }

    /// Wait until the deadline, cleaning up on timeout or a wait error.
    pub(crate) fn wait(
        self,
        child: &mut Child,
        timeout: Duration,
        poll_interval: Duration,
    ) -> io::Result<Option<ExitStatus>> {
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(Some(status)),
                Ok(None) => {}
                Err(error) => {
                    self.terminate(child);
                    return Err(error);
                }
            }

            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                self.terminate(child);
                return Ok(None);
            }
            thread::sleep(poll_interval.min(remaining));
        }
    }
}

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

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "exit status {code}"),
            Exit::Signal(signal) => write!(f, "terminated by signal {signal}"),
            Exit::Unknown => f.write_str("unknown exit status"),
        }
    }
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

/// Resolves the program of an invocation in `path` and builds its command:
/// arguments, environment and working directory, without standard streams.
fn prepare(invocation: &Invocation, path: Option<&OsStr>) -> Result<(PathBuf, Command), RunError> {
    let program = if invocation.program.is_absolute() {
        invocation.program.clone()
    } else {
        find_program(path, invocation.program.as_os_str()).ok_or_else(|| RunError::NotFound {
            program: invocation.program.clone(),
        })?
    };
    let mut command = Command::new(&program);
    command.args(&invocation.args);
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
    Ok((program, command))
}

fn start_error(program: &Path, error: &io::Error) -> RunError {
    if error.kind() == io::ErrorKind::NotFound {
        RunError::NotFound {
            program: program.to_path_buf(),
        }
    } else {
        RunError::Spawn {
            program: program.to_path_buf(),
            kind: error.kind(),
        }
    }
}

impl ProcessRunner {
    /// Runs an invocation. A bare program name is looked up in `path`
    /// (the `PATH` value dalo mcp was given), never through a shell. The child
    /// gets `path` as its `PATH`, or no `PATH` when it is `None`.
    pub fn run(&self, invocation: &Invocation, path: Option<&OsStr>) -> Result<Output, RunError> {
        self.run_inner(invocation, path, KillScope::Child, |_| {})
    }

    pub(crate) fn run_in_group(
        &self,
        invocation: &Invocation,
        path: Option<&OsStr>,
        configure: impl FnOnce(&mut Command),
    ) -> Result<Output, RunError> {
        self.run_inner(invocation, path, KillScope::Group, configure)
    }

    fn run_inner(
        &self,
        invocation: &Invocation,
        path: Option<&OsStr>,
        scope: KillScope,
        configure: impl FnOnce(&mut Command),
    ) -> Result<Output, RunError> {
        let (program, mut command) = prepare(invocation, path)?;
        command.stdin(Stdio::null());
        configure(&mut command);
        let completed = run_command(
            &mut command,
            scope,
            self.timeout,
            POLL_INTERVAL,
            Capture::Capped(self.max_output),
        )
        .map_err(|error| start_error(&program, &error))?
        .ok_or(RunError::Timeout { program })?;
        Ok(Output {
            exit: exit_of(completed.status),
            stdout: completed.stdout,
            truncated: completed.truncated,
        })
    }
}

/// Descriptors one concurrent captured subprocess can hold in this process:
/// two capture files, the duplicates handed to the child, its null stdin, and
/// the pipe that reports a failed exec.
const DESCRIPTORS_PER_SUBPROCESS: u64 = 8;

/// How many captured subprocesses may run at once without exhausting the
/// open-file limit, capped at `max` and never below one.
///
/// Half of the soft `RLIMIT_NOFILE` stays with the rest of the process, so a
/// low limit (for example `ulimit -n 32`) degrades to serial work instead of
/// failing reads with `EMFILE`.
pub(crate) fn descriptor_bounded_concurrency(max: usize) -> usize {
    concurrency_within_descriptor_limit(open_file_soft_limit(), max)
}

fn concurrency_within_descriptor_limit(soft_limit: Option<u64>, max: usize) -> usize {
    let max = max.max(1);
    let Some(limit) = soft_limit else {
        return max;
    };
    usize::try_from(limit / 2 / DESCRIPTORS_PER_SUBPROCESS)
        .map_or(max, |budget| budget.clamp(1, max))
}

/// The soft open-file limit, or `None` when it is unlimited.
fn open_file_soft_limit() -> Option<u64> {
    rustix::process::getrlimit(rustix::process::Resource::Nofile).current
}

/// Start a scoped worker thread, reporting failure instead of panicking.
///
/// `std::thread::Scope::spawn` panics when the operating system refuses a
/// new thread. Callers fall back to doing the work on the current thread.
pub(crate) fn spawn_scoped_worker<'scope, 'env, F, T>(
    scope: &'scope std::thread::Scope<'scope, 'env>,
    work: F,
) -> io::Result<std::thread::ScopedJoinHandle<'scope, T>>
where
    F: FnOnce() -> T + Send + 'scope,
    T: Send + 'scope,
{
    #[cfg(test)]
    if REFUSE_WORKER_THREADS.with(std::cell::Cell::get) {
        return Err(io::Error::from(io::ErrorKind::WouldBlock));
    }
    std::thread::Builder::new().spawn_scoped(scope, work)
}

#[cfg(test)]
thread_local! {
    /// Makes [`spawn_scoped_worker`] fail on this thread, as under thread
    /// exhaustion.
    static REFUSE_WORKER_THREADS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `body` while [`spawn_scoped_worker`] refuses every thread started from
/// the current thread.
#[cfg(test)]
pub(crate) fn with_worker_threads_refused<R>(body: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            REFUSE_WORKER_THREADS.with(|refuse| refuse.set(false));
        }
    }
    REFUSE_WORKER_THREADS.with(|refuse| refuse.set(true));
    let _reset = Reset;
    body()
}

/// Core Git reads its temporary files even on timeout, so their handles
/// are owned by the caller.
pub(crate) enum Capture<'a> {
    Files { stdout: &'a File, stderr: &'a File },
    Capped(usize),
}

pub(crate) struct Completed {
    pub(crate) status: ExitStatus,
    stdout: Vec<u8>,
    truncated: bool,
}

pub(crate) fn run_command(
    command: &mut Command,
    scope: KillScope,
    timeout: Duration,
    poll_interval: Duration,
    capture: Capture<'_>,
) -> io::Result<Option<Completed>> {
    let cap = match capture {
        Capture::Files { stdout, stderr } => {
            command
                .stdout(Stdio::from(stdout.try_clone()?))
                .stderr(Stdio::from(stderr.try_clone()?));
            None
        }
        Capture::Capped(cap) => {
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            Some(cap)
        }
    };
    let mut child = scope.spawn(command)?;
    let start = Instant::now();
    let remaining = || timeout.saturating_sub(start.elapsed());
    let Some(cap) = cap else {
        return scope
            .wait(&mut child, remaining(), poll_interval)
            .map(|status| {
                status.map(|status| Completed {
                    status,
                    stdout: Vec::new(),
                    truncated: false,
                })
            });
    };
    let (sender, receiver) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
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
    // A Git helper can hold a pipe open after Git exits. Collect both pipes
    // while the group leader is still unreaped so the group can be killed.
    let output = if matches!(scope, KillScope::Group) {
        match receiver
            .recv_timeout(remaining())
            .and_then(|output| stderr_receiver.recv_timeout(remaining()).map(|()| output))
        {
            Ok(output) => Some(output),
            Err(_) => {
                scope.terminate(&mut child);
                return Ok(None);
            }
        }
    } else {
        None
    };
    let Some(status) = scope.wait(&mut child, remaining(), poll_interval)? else {
        return Ok(None);
    };
    let Some((stdout, truncated)) = output.or_else(|| receiver.recv_timeout(remaining()).ok())
    else {
        return Ok(None);
    };
    Ok(Some(Completed {
        status,
        stdout,
        truncated,
    }))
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
    fn subprocess_concurrency_should_fit_the_open_file_limit() {
        // `ulimit -n 32` leaves room for two captured subprocesses at a time.
        assert_eq!(concurrency_within_descriptor_limit(Some(32), 8), 2);
        assert_eq!(concurrency_within_descriptor_limit(Some(8), 8), 1);
        assert_eq!(concurrency_within_descriptor_limit(Some(0), 8), 1);
        assert_eq!(concurrency_within_descriptor_limit(Some(256), 8), 8);
        assert_eq!(concurrency_within_descriptor_limit(None, 8), 8);
        assert_eq!(concurrency_within_descriptor_limit(None, 0), 1);
        assert!(descriptor_bounded_concurrency(8) >= 1);
    }

    #[test]
    fn exits_should_be_named_in_messages() {
        assert_eq!(Exit::Code(3).to_string(), "exit status 3");
        assert_eq!(Exit::Signal(9).to_string(), "terminated by signal 9");
        assert_eq!(Exit::Unknown.to_string(), "unknown exit status");
    }

    #[test]
    fn process_output_should_cap_output_and_flag_truncation() {
        let (kept, truncated) = drain(&b"abcdef"[..], 4);
        assert_eq!(kept, b"abcd");
        assert!(truncated);
        let (kept, truncated) = drain(&b"ab"[..], 4);
        assert_eq!(kept, b"ab");
        assert!(!truncated);
    }

    #[test]
    fn process_should_cover_errors_name_program_and_reason_only() {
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
    fn missing_programs_should_be_not_found() {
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
    fn runs_without_a_shell_and_should_report_exit() {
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
    fn sets_path_cwd_and_should_remove_variables() {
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
    fn git_timeout_should_terminate_a_helper_that_keeps_stderr_open() {
        let temp = tempfile::tempdir().unwrap();
        let invocation = Invocation::new("/bin/sh").current_dir(temp.path()).args([
            "-c",
            "(: > started; /bin/sleep 2; : > survived) >/dev/null & exit 0",
        ]);
        let runner = ProcessRunner {
            timeout: Duration::from_secs(1),
            ..ProcessRunner::default()
        };
        let result = runner.run_in_group(&invocation, None, |_| {});

        assert!(matches!(result, Err(RunError::Timeout { .. })));
        assert!(temp.path().join("started").is_file());
        thread::sleep(Duration::from_millis(1_250));
        assert!(!temp.path().join("survived").exists());
    }

    #[test]
    fn a_should_run_ends_at_the_runner_timeout() {
        let runner = ProcessRunner {
            timeout: Duration::from_millis(100),
            ..ProcessRunner::default()
        };
        let path = std::env::var_os("PATH");
        let error = runner
            .run(
                &Invocation::new("sh").args(["-c", "/bin/sleep 5"]),
                path.as_deref(),
            )
            .unwrap_err();
        assert!(matches!(error, RunError::Timeout { .. }));
    }
}
