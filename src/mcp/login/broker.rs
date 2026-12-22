//! The background process that keeps a harness login alive.
//!
//! The harness has to run on a terminal from the authorization URL to the
//! callback, which is longer than one command of an agent. `dalo mcp login`
//! therefore starts Dalo once more as a broker: in a session of its own and
//! on null standard streams. A shell closes the descriptors the caller left
//! open, so the caller does not wait for the broker: all of them where
//! `/bin/bash` exists, otherwise those below 10. The broker holds the lock of
//! its login, runs the harness on a pseudo-terminal, writes the authorization
//! URL, once the harness has been seen to wait after it, and the outcome into
//! the record, and ends after a fixed time at the latest. It ends the harness
//! at once when its record is removed.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::limits::Limits;
use super::recognize::Recognizer;
use super::record::{Login, Pending, Record, State, now};
use crate::mcp::adapter::{Adapter, LoginCall, adapter_for};
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result};
use crate::mcp::store::Environment;
use crate::process::{Exit, PtyProcess};

/// The hidden first argument that makes Dalo a broker.
const COMMAND: &str = "__mcp-login-broker";
/// Pause between two looks at the harness and the record.
const TICK: Duration = Duration::from_millis(100);
/// The shell that can close every descriptor. `-p` keeps it from reading a
/// start file of the user.
const BASH: &str = "/bin/bash";
/// Closes what the caller may have left open before it becomes the broker.
/// Dalo's own descriptors are close-on-exec; those it inherited are not.
const DETACH_BASH: &str = r#"for fd in /dev/fd/*; do
fd=${fd##*/}
case $fd in 0|1|2|*[!0-9]*) ;; *) eval "exec $fd>&-" ;; esac
done
exec "$0" "$@""#;
/// The same for a POSIX shell, which knows only descriptors of one digit.
const DETACH_SH: &str = r#"exec 3>&- 4>&- 5>&- 6>&- 7>&- 8>&- 9>&-; exec "$0" "$@""#;

/// Starts the broker of a login whose record was written with the state
/// `starting`. It must not lead a process group, or it could not start its
/// own session.
pub(super) fn spawn(
    login: &Login,
    record: &Record,
    harness: Harness,
    server: &str,
    env: &Environment,
) -> Result<Child> {
    let failed = |error: io::Error| Error::io("start", "the background login process", &error);
    let mut command = if Path::new(BASH).is_file() {
        let mut command = Command::new(BASH);
        command.args(["-p", "-c", DETACH_BASH]);
        command
    } else {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", DETACH_SH]);
        command
    };
    command
        .arg(std::env::current_exe().map_err(failed)?)
        .arg(COMMAND)
        .arg(login.dir())
        .args([login.key(), &record.login_id, harness.as_str(), server])
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Relative values would change their meaning with the directory.
    if let Some(dir) = env.claude_config_dir()? {
        command.env("CLAUDE_CONFIG_DIR", dir);
    }
    if env.codex_home.as_ref().is_some_and(|home| !home.is_empty()) {
        command.env("CODEX_HOME", env.codex_home()?);
    }
    command.spawn().map_err(failed)
}

/// Runs the broker when the process arguments ask for it. Returns whether
/// they did.
pub(crate) fn handle(mut args: impl Iterator<Item = OsString>) -> bool {
    if args.next().as_deref() != Some(COMMAND.as_ref()) {
        return false;
    }
    // Whatever goes wrong is in the record, or there is nobody to tell.
    let _ = run(args);
    true
}

fn run(mut args: impl Iterator<Item = OsString>) -> Option<()> {
    let dir = PathBuf::from(args.next()?);
    let mut text = || args.next()?.into_string().ok();
    let login = Login::with_key(dir, text()?)?;
    let id = text()?;
    let harness = text()?;
    let server = text()?;
    let harness = Harness::ALL
        .into_iter()
        .find(|known| known.as_str() == harness)?;
    let adapter = adapter_for(harness)?;
    rustix::process::setsid().ok()?;
    let limits = Limits::current();
    // Held until this process ends.
    let _lock = login.hold(&id, &limits).ok()??;
    let mut record = login.read().ok()??;
    if record.login_id != id || record.state != State::Starting {
        return None;
    }
    record.broker_started = true;
    login.write(&record).ok()?;
    let env = Environment::from_process();
    let (state, failure) = match serve(&login, &mut record, adapter, &env, &server, &limits) {
        Ok(Some(end)) => end,
        Ok(None) => return None,
        Err(error) => (State::Failed, Some(error.message())),
    };
    record.end(state, failure);
    if login.is_current(&id) {
        login.write(&record).ok()?;
    }
    Some(())
}

/// The authorization URL on its way from the output into the record. Every
/// time is counted from the start of the harness.
enum UrlWatch {
    /// The harness has not shown it yet.
    Reading(Recognizer),
    /// Recognized, but the harness may still end at once instead of waiting.
    Grace { pending: Pending, since: Duration },
    /// It is in the record; further output does not matter.
    Published,
}

/// What a look at a [`UrlWatch`] asks for.
#[derive(Debug, PartialEq, Eq)]
enum UrlEvent {
    Nothing,
    /// The harness has outlived the grace: write the URL into the record.
    Publish(Pending),
    /// No URL was recognized in time.
    Late,
}

impl UrlWatch {
    fn new() -> Self {
        UrlWatch::Reading(Recognizer::new())
    }

    fn feed(&mut self, bytes: &[u8], now: Duration) {
        if let UrlWatch::Reading(recognizer) = self
            && let Some(pending) = recognizer.feed(bytes)
        {
            *self = UrlWatch::Grace {
                pending,
                since: now,
            };
        }
    }

    /// Call only while the harness runs. A recognized URL has met the time
    /// limit, however long the grace lasts.
    fn look(&mut self, now: Duration, limits: &Limits) -> UrlEvent {
        match self {
            UrlWatch::Reading(_) if now >= limits.url => UrlEvent::Late,
            UrlWatch::Grace { since, .. } if now.saturating_sub(*since) >= limits.url_grace => {
                match std::mem::replace(self, UrlWatch::Published) {
                    UrlWatch::Grace { pending, .. } => UrlEvent::Publish(pending),
                    _ => UrlEvent::Nothing,
                }
            }
            _ => UrlEvent::Nothing,
        }
    }
}

/// Runs the harness until the login ends and returns how; `None` when the
/// record was removed. The harness never outlives this call.
fn serve(
    login: &Login,
    record: &mut Record,
    adapter: &dyn Adapter,
    env: &Environment,
    server: &str,
    limits: &Limits,
) -> Result<Option<(State, Option<String>)>> {
    // The neutral directory is removed after the harness has ended.
    let Some(LoginCall {
        invocation,
        neutral: _neutral,
    }) = adapter.login_call(env, server)?
    else {
        return Ok(Some((State::Failed, None)));
    };
    let mut process = match PtyProcess::spawn(&invocation, env.path.as_deref()) {
        Ok(process) => process,
        Err(error) => return Ok(Some((State::Failed, Some(error.to_string())))),
    };
    let start = Instant::now();
    let expires_at = now() + limits.expiry.as_secs().max(1);
    record.expires_at = Some(expires_at);
    let output = process.take_output().map(read_output);
    let mut url = UrlWatch::new();
    loop {
        match output.as_ref().map(|output| output.recv_timeout(TICK)) {
            Some(Ok(bytes)) => url.feed(&bytes, start.elapsed()),
            Some(Err(RecvTimeoutError::Timeout)) => {}
            // The harness let go of its terminal, but still runs.
            Some(Err(RecvTimeoutError::Disconnected)) | None => thread::sleep(TICK),
        }
        if process.exited() {
            let exit = process.finish();
            return Ok(Some(match exit {
                Exit::Code(0) => (State::LoggedIn, None),
                _ if now() >= expires_at => (State::Expired, None),
                exit => (
                    State::Failed,
                    Some(format!("`{}` ended with {exit}", adapter.program())),
                ),
            }));
        }
        if !login.is_current(&record.login_id) {
            return Ok(None);
        }
        // The harness still runs, so a URL that is due is worth opening.
        match url.look(start.elapsed(), limits) {
            UrlEvent::Nothing => {}
            UrlEvent::Publish(pending) => {
                record.state = State::Pending;
                record.pending = Some(pending);
                login.write(record)?;
            }
            UrlEvent::Late => {
                return Ok(Some((
                    State::Failed,
                    Some(format!(
                        "`{}` showed no authorization URL in time",
                        adapter.program()
                    )),
                )));
            }
        }
        if start.elapsed() >= limits.safety {
            return Ok(Some((State::Expired, None)));
        }
    }
}

/// Drains the terminal on a thread of its own, so the harness never blocks on
/// its output. The thread is never joined: a process that escaped the group
/// could keep the terminal open.
fn read_output(mut output: std::fs::File) -> Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::sync_channel(64);
    thread::spawn(move || {
        let mut buffer = [0u8; 4096];
        loop {
            match output.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if sender.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                // `EIO` on Linux: no process holds the terminal any more.
                Err(_) => break,
            }
        }
    });
    receiver
}

/// Whether a started broker has ended already; also collects it.
pub(super) fn ended(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(Some(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://auth.example.test/authorize?client_id=c&state=s&redirect_uri=http%3A%2F%2Flocalhost%3A4711%2Fcallback";

    #[test]
    fn a_url_just_before_the_limit_should_still_get_its_grace() {
        let limits = Limits::default();
        let millis = Duration::from_millis;
        let mut url = UrlWatch::new();
        let shown = limits.url - millis(1);
        assert_eq!(url.look(shown, &limits), UrlEvent::Nothing);
        url.feed(format!("{URL}\r\n").as_bytes(), shown);
        // The limit has passed, the grace has not.
        let end = shown + limits.url_grace;
        assert_eq!(url.look(limits.url, &limits), UrlEvent::Nothing);
        assert_eq!(url.look(end - millis(1), &limits), UrlEvent::Nothing);
        // More output neither restarts the grace nor replaces the URL.
        url.feed(b"https://auth.example.test/other\r\n", end - millis(1));
        let UrlEvent::Publish(pending) = url.look(end, &limits) else {
            panic!("the URL is due");
        };
        assert_eq!(pending.authorization_url, URL);
        assert_eq!(url.look(limits.safety, &limits), UrlEvent::Nothing);
    }

    #[test]
    fn a_url_that_never_ends_should_be_late() {
        let limits = Limits::default();
        let mut url = UrlWatch::new();
        url.feed(URL.as_bytes(), Duration::ZERO);
        assert_eq!(
            url.look(limits.url - Duration::from_millis(1), &limits),
            UrlEvent::Nothing
        );
        assert_eq!(url.look(limits.url, &limits), UrlEvent::Late);
    }

    #[test]
    fn only_the_hidden_command_should_start_a_broker() {
        assert!(!handle(["mcp", "login"].map(OsString::from).into_iter()));
        assert!(!handle(std::iter::empty()));
        // Incomplete or malformed arguments end it without any effect.
        assert!(handle([COMMAND].map(OsString::from).into_iter()));
        assert!(handle(
            [COMMAND, "/nonexistent", "../key", "id", "claude", "x"]
                .map(OsString::from)
                .into_iter()
        ));
    }
}
