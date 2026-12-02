//! Deadline and termination handling for external commands.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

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
