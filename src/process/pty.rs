//! A program on a pseudo-terminal, in its own process group.
//!
//! The terminal is never the controlling terminal of either side: both ends
//! are opened with `O_NOCTTY`, and the program only inherits the user side
//! as its standard streams. The parent keeps no copy of that side, so a read
//! of the output ends once every process that holds it is gone.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::process::{Child, Stdio};

use rustix::fs::{Mode, OFlags};
use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, kill_process_group, test_kill_process_group, waitid,
};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

use super::{Exit, Invocation, KillScope, RunError, exit_of, prepare, start_error};

/// Wide enough that a program does not wrap a long URL.
const COLUMNS: u16 = 8192;
const ROWS: u16 = 64;

/// A running program on a pseudo-terminal. Dropping it kills its process
/// group.
pub(crate) struct PtyProcess {
    child: Child,
    output: Option<File>,
    finished: Option<Exit>,
}

impl PtyProcess {
    /// Starts an invocation with all standard streams on a new
    /// pseudo-terminal. `path` is used as by
    /// [`ProcessRunner::run`](super::ProcessRunner::run).
    pub(crate) fn spawn(invocation: &Invocation, path: Option<&OsStr>) -> Result<Self, RunError> {
        let (program, mut command) = prepare(invocation, path)?;
        let failed = |error: io::Error| start_error(&program, &error);
        let (master, user) = open_terminal().map_err(failed)?;
        let output = user.try_clone().map_err(failed)?;
        let error = user.try_clone().map_err(failed)?;
        command
            .stdin(Stdio::from(user))
            .stdout(Stdio::from(output))
            .stderr(Stdio::from(error));
        let child = KillScope::Group.spawn(&mut command).map_err(failed)?;
        // `command` still holds the user side; it must not outlive this call.
        drop(command);
        Ok(Self {
            child,
            output: Some(File::from(master)),
            finished: None,
        })
    }

    /// The terminal side that reads the program's output. A read fails with
    /// `EIO` (Linux) or ends (macOS) once no process holds the other side.
    /// Dropping it hangs the terminal up.
    pub(crate) fn take_output(&mut self) -> Option<File> {
        self.output.take()
    }

    /// Whether the program has exited. It stays unreaped, so its process
    /// group cannot be reused before [`PtyProcess::finish`] ends the rest.
    pub(crate) fn exited(&self) -> bool {
        self.finished.is_some()
            || !matches!(
                waitid(
                    WaitId::Pid(Pid::from_child(&self.child)),
                    WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
                ),
                Ok(None) | Err(rustix::io::Errno::INTR)
            )
    }

    /// Kills what is left of the process group, reaps the program and
    /// returns how it ended.
    pub(crate) fn finish(&mut self) -> Exit {
        if let Some(exit) = self.finished {
            return exit;
        }
        let group = Pid::from_child(&self.child);
        if kill_process_group(group, Signal::KILL).is_err() {
            let _ = self.child.kill();
        }
        let exit = self.child.wait().map_or(Exit::Unknown, exit_of);
        // A descendant that was being forked during the first signal.
        if test_kill_process_group(group).is_ok() {
            let _ = kill_process_group(group, Signal::KILL);
        }
        self.finished = Some(exit);
        exit
    }
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Opens both ends of a pseudo-terminal, close-on-exec.
pub(crate) fn open_terminal() -> io::Result<(OwnedFd, OwnedFd)> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY;
    #[cfg(target_os = "linux")]
    let flags = flags | OpenptFlags::CLOEXEC;
    let master = openpt(flags)?;
    // Only Linux takes the flag at open.
    #[cfg(not(target_os = "linux"))]
    rustix::io::fcntl_setfd(&master, rustix::io::FdFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let user = rustix::fs::open(
        name.as_c_str(),
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    // macOS accepts a size only after the user side was opened.
    tcsetwinsize(
        &user,
        Winsize {
            ws_row: ROWS,
            ws_col: COLUMNS,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )?;
    Ok((master, user))
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::time::{Duration, Instant};

    use super::*;

    fn read_all(mut output: File) -> String {
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 256];
        while let Ok(read @ 1..) = output.read(&mut buffer) {
            bytes.extend_from_slice(&buffer[..read]);
        }
        String::from_utf8(bytes).unwrap()
    }

    fn wait_for_exit(process: &PtyProcess) {
        let start = Instant::now();
        while !process.exited() {
            assert!(start.elapsed() < Duration::from_secs(10), "still running");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_program_should_see_a_terminal_on_every_stream_and_report_its_exit() {
        let script = "[ -t 0 ] && [ -t 1 ] && [ -t 2 ] && echo terminal; exit 3";
        let invocation = Invocation::new("/bin/sh").args(["-c", script]);
        let mut process = PtyProcess::spawn(&invocation, None).unwrap();
        let output = process.take_output().unwrap();
        assert_eq!(read_all(output), "terminal\r\n");
        wait_for_exit(&process);
        assert!(process.exited(), "asking does not reap");
        assert_eq!(process.finish(), Exit::Code(3));
        assert_eq!(process.finish(), Exit::Code(3));
    }

    #[test]
    fn finishing_should_end_descendants_that_hold_the_terminal() {
        let invocation = Invocation::new("/bin/sh").args(["-c", "/bin/sleep 60 & echo up; exit 0"]);
        let mut process = PtyProcess::spawn(&invocation, None).unwrap();
        // Unread output could keep the program from exiting on macOS.
        let output = process.take_output().unwrap();
        let reader = std::thread::spawn(move || read_all(output));
        wait_for_exit(&process);
        assert_eq!(process.finish(), Exit::Code(0));
        // Ends only once the descendant is gone, too.
        assert_eq!(reader.join().unwrap(), "up\r\n");
    }

    #[test]
    fn a_missing_program_should_not_start() {
        let error = PtyProcess::spawn(&Invocation::new("/nonexistent/x"), None).err();
        assert!(matches!(error, Some(RunError::NotFound { .. })));
    }
}
