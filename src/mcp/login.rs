//! `dalo mcp login`: logs a server in to a harness through OAuth when the
//! browser runs on another machine or the caller has no terminal.
//!
//! The harness CLI does the login. It shows an authorization URL and waits on
//! a loopback port for the callback, for at most five minutes. A browser on
//! another machine cannot reach that port, and an agent cannot keep the
//! harness running between two commands, so Dalo holds it in a background
//! process (see [`broker`]) and delivers the callback URL the person copies
//! from the browser:
//!
//! 1. `login <server> --provider <harness>` starts the broker, or joins the
//!    one that runs, and reports the authorization URL.
//! 2. `login … --callback-stdin` reads the callback URL from stdin, checks it
//!    against the waiting login and requests it from the harness.
//! 3. `login … --check` reports where the login stands, with `--wait` once it
//!    has ended; `--cancel` ends it.
//!
//! When the browser can reach the port, step 2 is not needed. Dalo never sees
//! a token; the harness stores it. A command that reports a fresh success
//! also asks the harness about the connection (see [`verify`]). The state
//! between the commands is in `logins/` of the MCP store (see [`record`]). A
//! start and a cancel take the store lock; no command holds the lock of the
//! Dalo store while it waits.

mod broker;
mod callback;
mod limits;
mod recognize;
mod record;
mod url;
mod verify;

use std::fs::File;
use std::path::Path;
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use self::callback::{CallbackUrl, Delivery};
use self::limits::Limits;
use self::record::{Identity, Login, POLL, Record, State};
use self::verify::Verification;
use crate::error::shell_quote_argument;
use crate::mcp::adapter::{Adapter, adapter_for};
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::output::{Report, escape_field};
use crate::mcp::store::{Environment, StoreLock, StorePaths};
use crate::mcp::suggest::suggest;
use crate::mcp::target::{Registry, Target};
use crate::process::find_program;
use crate::store::comparable_path;

pub(crate) use self::broker::handle as handle_broker;

/// What `login` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Start a login or join the running one.
    Start,
    /// Deliver the callback URL from stdin.
    Complete,
    /// Report the state.
    Check,
    /// End the running login.
    Cancel,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Action::Start => "start",
            Action::Complete => "complete",
            Action::Check => "check",
            Action::Cancel => "cancel",
        }
    }
}

/// The options of `login`.
#[derive(Debug, Clone, Copy)]
pub struct LoginOptions<'a> {
    /// The entry name in the harness.
    pub server: &'a str,
    /// What to do.
    pub action: Action,
    /// How long a check waits for a running login to end.
    pub wait: Option<Duration>,
    /// Whether to change nothing.
    pub dry_run: bool,
}

/// One `login` command.
struct Command<'a> {
    paths: &'a StorePaths,
    /// The environment of the target.
    env: Environment,
    target: &'a Target,
    adapter: &'static dyn Adapter,
    server: &'a str,
    action: Action,
    dry_run: bool,
    limits: Limits,
    login: Login,
}

/// Runs `login` for one server in one target. `parent_lock` is the shared
/// lock of the Dalo store; it is released before anything is waited for.
pub fn login(
    paths: &StorePaths,
    env: &Environment,
    target: &Target,
    options: LoginOptions<'_>,
    parent_lock: Option<File>,
    warnings: &mut Vec<String>,
) -> Result<(Report, Option<Error>)> {
    paths.require_initialized()?;
    let LoginOptions {
        server,
        action,
        wait,
        dry_run,
    } = options;
    let adapter = adapter_for(target.harness).expect("every harness has an adapter");
    let command = Command {
        paths,
        env: target.environment(env),
        target,
        adapter,
        server,
        action,
        dry_run,
        limits: Limits::current(),
        login: Login::new(
            &paths.logins,
            Identity {
                target: &target.id,
                harness: target.harness,
                server,
            },
            &target.file(env)?,
        ),
    };
    match action {
        Action::Start => command.start(parent_lock, warnings),
        Action::Complete => command.complete(parent_lock, warnings),
        Action::Check => command.check(parent_lock, wait, warnings),
        Action::Cancel => command.cancel(parent_lock),
    }
}

/// Ends every login of a store that is about to be deleted. Call under the
/// store lock.
pub(crate) fn end_all(dir: &Path) -> Result<()> {
    let limits = Limits::current();
    for login in record::all(dir)? {
        login.end(&limits)?;
    }
    Ok(())
}

/// Whether `logins/` holds only what Dalo created.
pub(crate) fn check_all(dir: &Path) -> Result<()> {
    record::all(dir).map(|_| ())
}

/// The words after `dalo mcp` that log `server` in, for a hint of another
/// command; [`crate::mcp::next::Recovery::login`] puts the command
/// together. A flag-like name stays last, behind `--`.
pub(crate) fn start_words(target: Option<&str>, harness: Harness, server: &str) -> String {
    login_words(target, harness, server, Action::Start)
}

fn arguments(target: Option<&str>, harness: Harness, server: &str, action: Action) -> String {
    format!("mcp {}", login_words(target, harness, server, action))
}

fn login_words(target: Option<&str>, harness: Harness, server: &str, action: Action) -> String {
    let mut text = "login".to_owned();
    // A name that looks like a flag goes last, behind `--`. The shell removes
    // the quotes, so they do not hide the dash.
    let flag_like = server.starts_with('-');
    let server = shell_quote_argument(server);
    if !flag_like {
        text.push_str(&format!(" {server}"));
    }
    text.push_str(&format!(" --provider {}", harness.as_str()));
    if let Some(target) = target {
        text.push_str(&format!(" --target {}", shell_quote_argument(target)));
    }
    text.push_str(match action {
        Action::Start => "",
        Action::Complete => " --callback-stdin",
        Action::Check => " --check",
        Action::Cancel => " --cancel",
    });
    if flag_like {
        text.push_str(&format!(" -- {server}"));
    }
    text
}

impl Command<'_> {
    fn harness(&self) -> Harness {
        self.target.harness
    }

    fn identity(&self) -> Identity<'_> {
        Identity {
            target: &self.target.id,
            harness: self.harness(),
            server: self.server,
        }
    }

    fn observe(&self) -> Result<Option<Record>> {
        self.login.observe(&self.limits)
    }

    /// Checks that the harness has an entry of this name that can log in.
    fn check_entry(&self) -> Result<()> {
        let unsupported = |why| {
            Err(Error::LoginUnsupported {
                server: self.server.to_owned(),
                harness: self.harness().as_str(),
                why,
            })
        };
        let Some(entries) = self.adapter.login_entries(&self.env)? else {
            return unsupported("its CLI has no login command Dalo can drive");
        };
        if self.server.chars().any(char::is_control) {
            return unsupported("its name has control characters");
        }
        match entries.get(self.server) {
            Some(true) => Ok(()),
            Some(false) => unsupported("the entry is not a remote server that logs in with OAuth"),
            None => Err(Error::LoginEntryNotFound {
                server: self.server.to_owned(),
                harness: self.harness().as_str(),
                suggestions: suggest(self.server, entries.keys()),
            }),
        }
    }

    /// Takes the store lock. A store that was deleted meanwhile is reported as
    /// such.
    fn lock_store(&self) -> Result<StoreLock> {
        let lock = self.paths.acquire_lock();
        self.paths.require_initialized()?;
        lock
    }

    fn start(
        &self,
        parent_lock: Option<File>,
        warnings: &mut Vec<String>,
    ) -> Result<(Report, Option<Error>)> {
        self.check_entry()?;
        let program = self.adapter.program();
        if find_program(self.env.path.as_deref(), program.as_ref()).is_none() {
            return Err(Error::HarnessCliNotFound {
                harness: self.harness().as_str(),
                program,
            });
        }
        if self.dry_run {
            return Ok((self.report(self.observe()?.as_ref(), None), None));
        }
        drop(parent_lock);
        let store_lock = self.lock_store()?;
        // A purge or a change of the targets may have gone first.
        let registry = Registry::load(self.paths)?;
        if registry.targets.get(&self.target.id) != Some(self.target) {
            return Err(Error::Target(TargetError::ContextChanged));
        }
        self.check_entry()?;
        self.login.prepare()?;
        let running = self
            .observe()?
            .is_some_and(|record| record.state.live() && !record.past_expiry());
        let child = if running {
            None
        } else {
            let lock = self.login.end(&self.limits)?;
            let record = self.login.new_record(self.identity())?;
            self.login.write(&record)?;
            let child = broker::spawn(&self.login, &record, self.harness(), self.server, &self.env)
                .inspect_err(|_| self.login.discard())?;
            // The broker waits for this lock.
            drop(lock);
            Some((record.login_id, child))
        };
        drop(store_lock);
        let record = self
            .follow(child)?
            .ok_or_else(|| self.not_pending("it was cancelled while it started"))?;
        Ok(self.outcome(&record, warnings))
    }

    /// Waits until a starting login shows its URL or ends.
    fn follow(&self, mut child: Option<(String, Child)>) -> Result<Option<Record>> {
        let start = Instant::now();
        let patience =
            self.limits.handover + self.limits.end + self.limits.url + self.limits.url_grace;
        loop {
            // Before the record: a broker writes it before it ends.
            let broker_ended = child
                .as_mut()
                .is_some_and(|(_, child)| broker::ended(child));
            let Some(mut record) = self.login.read()? else {
                return Ok(None);
            };
            if child.as_ref().is_some_and(|(id, _)| *id == record.login_id) {
                // Our own broker: however slow it is, it starts until it ends.
                if record.state.live() && broker_ended {
                    match self.settle(&record.login_id) {
                        Ok(Some(settled)) => record = settled,
                        Ok(None) => return Ok(None),
                        // Not written, but just as true.
                        Err(_) => {
                            record.end(State::Failed, Some(record::BROKER_GONE.to_owned()));
                        }
                    }
                }
            } else {
                match self.observe()? {
                    Some(observed) => record = observed,
                    None => return Ok(None),
                }
            }
            if record.state != State::Starting || start.elapsed() >= patience {
                return Ok(Some(record));
            }
            thread::sleep(POLL);
        }
    }

    /// Records the failure of the login `id`, whose broker has ended without
    /// an outcome, and returns what is recorded then. Takes the locks a start
    /// takes, so a login that replaced it meanwhile is left alone.
    fn settle(&self, id: &str) -> Result<Option<Record>> {
        let _store_lock = self.lock_store()?;
        let Some(_lock) = self.login.hold(id, &self.limits)? else {
            return self.login.read();
        };
        let Some(mut record) = self.login.read()? else {
            return Ok(None);
        };
        if record.state.live() {
            record.end(State::Failed, Some(record::BROKER_GONE.to_owned()));
            self.login.write(&record)?;
        }
        Ok(Some(record))
    }

    fn check(
        &self,
        parent_lock: Option<File>,
        wait: Option<Duration>,
        warnings: &mut Vec<String>,
    ) -> Result<(Report, Option<Error>)> {
        drop(parent_lock);
        let start = Instant::now();
        let mut record = self.observe()?;
        if record.is_none() {
            self.check_entry()?;
        }
        if let (Some(wait), Some(running)) = (wait, &record) {
            let mut expired = None;
            // A login that was cancelled or replaced meanwhile is reported as
            // it stands now.
            record = self.await_end(&running.login_id, |record| {
                // The broker needs a moment to record how it ended.
                let over = record.past_expiry()
                    && expired.get_or_insert_with(Instant::now).elapsed() >= self.limits.short;
                over || start.elapsed() >= wait
            })?;
            if record.is_none() {
                record = self.await_replacement(wait.saturating_sub(start.elapsed()))?;
            }
        }
        let verification = record
            .as_ref()
            .and_then(|record| self.verify(record, warnings));
        Ok((self.report(record.as_ref(), verification), None))
    }

    fn cancel(&self, parent_lock: Option<File>) -> Result<(Report, Option<Error>)> {
        drop(parent_lock);
        let store_lock = if self.dry_run {
            None
        } else {
            Some(self.lock_store()?)
        };
        // As written: a record whose broker was killed still holds the
        // authorization URL, so it is cancelled like a running login.
        let record = self.login.read()?;
        if !record.as_ref().is_some_and(|record| record.state.live()) {
            self.waiting(record)?;
        }
        if store_lock.is_none() {
            return Ok((self.report(self.observe()?.as_ref(), None), None));
        }
        self.login.end(&self.limits)?;
        Ok((
            self.render("cancelled", None, Some(Action::Start), None, None),
            None,
        ))
    }

    fn complete(
        &self,
        parent_lock: Option<File>,
        warnings: &mut Vec<String>,
    ) -> Result<(Report, Option<Error>)> {
        drop(parent_lock);
        // Before stdin, so nobody is asked for a URL that cannot be used.
        self.completable(self.observe()?)?;
        let mismatch = |why| Error::LoginCallbackMismatch { why };
        let input = callback::read_stdin();
        // Before the input is judged: whatever it is, it is not needed when
        // another command or the browser itself completed the login.
        let record = self.completable(self.observe()?)?;
        let Some(pending) = &record.pending else {
            return Ok(self.outcome(&record, warnings));
        };
        let input = input.map_err(|_| mismatch("stdin could not be read completely"))?;
        let url = CallbackUrl::parse(&input).map_err(mismatch)?;
        drop(input);
        url.check(pending).map_err(mismatch)?;
        if self.dry_run {
            return Ok((self.report(Some(&record), None), None));
        }
        let delivery = callback::deliver(&url, &pending.callback);
        drop(url);
        let refused = match delivery {
            Delivery::Answered(status) if status >= 400 => Some(status),
            _ => None,
        };
        let patience = if refused.is_some() || delivery == Delivery::Unreachable {
            self.limits.short
        } else {
            self.limits.result
        };
        let start = Instant::now();
        let record = self
            .await_end(&record.login_id, |_| start.elapsed() >= patience)?
            .filter(|current| current.login_id == record.login_id)
            .ok_or_else(|| self.not_pending("it was cancelled or started again"))?;
        if record.state != State::Pending {
            return Ok(self.outcome(&record, warnings));
        }
        if delivery == Delivery::Unreachable {
            return Err(Error::LoginCallbackUnreachable {
                server: self.server.to_owned(),
                harness: self.harness().as_str(),
            });
        }
        warnings.push(match refused {
            Some(status) => format!(
                "{} refused the callback (HTTP {status}); the login still waits for another one",
                self.harness().as_str()
            ),
            None => format!(
                "the callback was delivered, but {} has not finished the login yet",
                self.harness().as_str()
            ),
        });
        // A refused callback needs another one, a delivered one only time.
        let next = if refused.is_some() {
            Action::Complete
        } else {
            Action::Check
        };
        Ok((self.report_with_next(&record, next), None))
    }

    /// Waits until the login `id` ends or `give_up` says so and returns what
    /// is recorded then: a live record of that login when it has not ended,
    /// the record of another login that replaced it, or `None` when it was
    /// removed.
    fn await_end(
        &self,
        id: &str,
        mut give_up: impl FnMut(&Record) -> bool,
    ) -> Result<Option<Record>> {
        loop {
            let Some(record) = self.observe()? else {
                return Ok(None);
            };
            if record.login_id != id || !record.state.live() || give_up(&record) {
                return Ok(Some(record));
            }
            thread::sleep(POLL);
        }
    }

    /// Looks for the login that replaces a removed one, for `patience` at
    /// most; `None` when it was only cancelled. A start removes the old record
    /// before it writes its own, and in between it waits for the lock of the
    /// old broker and then holds it. The lock is free for up to one [`POLL`]
    /// when it changes hands, so only several looks in a row at a free lock
    /// mean that nothing follows.
    fn await_replacement(&self, patience: Duration) -> Result<Option<Record>> {
        const FREE_LOOKS: u32 = 5;
        let start = Instant::now();
        let patience = patience.min(self.limits.end);
        let mut free = 0;
        loop {
            let record = self.observe()?;
            if record.is_some() {
                return Ok(record);
            }
            free = if self.login.held()? { 0 } else { free + 1 };
            if free >= FREE_LOOKS || start.elapsed() >= patience {
                return Ok(None);
            }
            thread::sleep(POLL);
        }
    }

    /// A record a callback can be given to. A login that succeeded moments
    /// ago counts, because the browser may have completed it by itself.
    fn completable(&self, record: Option<Record>) -> Result<Record> {
        match record {
            Some(record) if record.state == State::LoggedIn && !record.past_expiry() => Ok(record),
            Some(record) if record.state == State::Starting => {
                Err(self.not_pending("it has not shown its authorization URL yet"))
            }
            record => {
                let record = self.waiting(record)?;
                if record.past_expiry() {
                    return Err(self.not_pending("it has expired"));
                }
                Ok(record)
            }
        }
    }

    /// A live login, or the error that says what became of it.
    fn waiting(&self, record: Option<Record>) -> Result<Record> {
        let Some(record) = record else {
            self.check_entry()?;
            return Err(self.not_pending("none was started, or it was cancelled"));
        };
        match record.state {
            State::Starting | State::Pending => Ok(record),
            State::LoggedIn => Err(self.not_pending("the last one succeeded")),
            State::Expired => Err(self.not_pending("the last one expired")),
            State::Failed => Err(self.not_pending(&format!(
                "the last one failed ({})",
                record.failure.as_deref().unwrap_or("for an unknown reason")
            ))),
        }
    }

    fn not_pending(&self, why: &str) -> Error {
        Error::LoginNotPending {
            server: self.server.to_owned(),
            harness: self.harness().as_str(),
            why: why.to_owned(),
            command: self.dalo(Action::Start),
        }
    }

    /// The arguments of `dalo` for an action on this login.
    fn arguments(&self, action: Action) -> String {
        // A default target is what `--provider` alone selects.
        let target = self
            .target
            .config_dir
            .as_ref()
            .map(|_| self.target.id.as_str());
        arguments(target, self.harness(), self.server, action)
    }

    /// The `dalo` command for an action on this login. It names every store
    /// but the standard one, also one that only `DALO_STORE` selects: the
    /// command may run in a terminal without that variable.
    fn dalo(&self, action: Action) -> String {
        self.dalo_command(&self.arguments(action))
    }

    /// `dalo <arguments>` for this store, as [`Command::dalo`] names it.
    fn dalo_command(&self, arguments: &str) -> String {
        let root = self.paths.root.parent().unwrap_or(&self.paths.root);
        let standard = self
            .env
            .store_root(None)
            .is_ok_and(|standard| comparable_path(&standard) == comparable_path(&self.paths.root));
        if standard {
            crate::store::dalo_command(root, arguments)
        } else {
            format!(
                "dalo --store {} {arguments}",
                shell_quote_argument(&root.to_string_lossy())
            )
        }
    }

    /// The same login without Dalo, for a terminal.
    fn manual(&self) -> String {
        self.harness_command(&format!(
            "mcp login --no-browser -- {}",
            shell_quote_argument(self.server)
        ))
    }

    /// `<harness> <arguments>` for a terminal. It names the configuration
    /// directory whenever this process was given one, because that terminal
    /// may have another.
    fn harness_command(&self, arguments: &str) -> String {
        let variable = match self.harness() {
            Harness::Claude => self
                .env
                .claude_config_dir()
                .ok()
                .flatten()
                .map(|dir| ("CLAUDE_CONFIG_DIR", dir)),
            Harness::Codex => self
                .env
                .codex_home
                .as_ref()
                .filter(|home| !home.is_empty())
                .and_then(|_| self.env.codex_home().ok())
                .map(|dir| ("CODEX_HOME", dir)),
            Harness::Antigravity => None,
        };
        let prefix = variable.map_or_else(String::new, |(name, dir)| {
            format!("{name}={} ", shell_quote_argument(&dir.to_string_lossy()))
        });
        format!("{prefix}{} {arguments}", self.adapter.program())
    }

    /// The report of a login, with an error when it ended without success.
    /// A fresh success is verified, so call it without any lock.
    fn outcome(&self, record: &Record, warnings: &mut Vec<String>) -> (Report, Option<Error>) {
        let why = match record.state {
            State::Failed => record
                .failure
                .clone()
                .unwrap_or_else(|| "unknown reason".to_owned()),
            State::Expired => "nobody signed in before it expired".to_owned(),
            _ => {
                let verification = self.verify(record, warnings);
                return (self.report(Some(record), verification), None);
            }
        };
        let error = Error::LoginFailed {
            server: self.server.to_owned(),
            harness: self.harness().as_str(),
            why,
            command: self.manual(),
        };
        (self.report(Some(record), None), Some(error))
    }

    fn report(&self, record: Option<&Record>, verification: Option<Verification>) -> Report {
        let next = match record.map(|record| record.state) {
            Some(State::LoggedIn) => None,
            Some(State::Pending) if matches!(self.action, Action::Start | Action::Complete) => {
                Some(Action::Complete)
            }
            Some(State::Starting | State::Pending) => Some(Action::Check),
            _ => Some(Action::Start),
        };
        self.render(
            record.map_or("none", |record| record.state.as_str()),
            record,
            next,
            record.and_then(|record| record.failure.as_deref()),
            verification,
        )
    }

    fn report_with_next(&self, record: &Record, next: Action) -> Report {
        self.render(record.state.as_str(), Some(record), Some(next), None, None)
    }

    fn render(
        &self,
        state: &str,
        record: Option<&Record>,
        next: Option<Action>,
        detail: Option<&str>,
        verification: Option<Verification>,
    ) -> Report {
        let url = record
            .and_then(|record| record.pending.as_ref())
            .map(|pending| pending.authorization_url.as_str());
        let expires_at = record
            .filter(|record| record.state.live())
            .and_then(|record| record.expires_at);
        let next_command = next.map(|action| self.dalo(action));
        let harness = self.harness().as_str();
        let data = json!({
            "action": self.action.as_str(),
            "server": self.server,
            "harness": harness,
            "target": self.target.id,
            "state": state,
            "authorization_url": url,
            "expires_at": expires_at,
            "detail": detail,
            "verification": verification,
            "next_command": next_command,
            "dry_run": self.dry_run,
        });
        let mut text = String::new();
        if self.dry_run {
            let live = record.is_some_and(|record| record.state.live());
            match self.action {
                Action::Start if live => text.push_str("Dry run: would join the running login\n"),
                Action::Start => text.push_str("Dry run: would start a login\n"),
                Action::Complete => text.push_str("Dry run: would deliver the callback\n"),
                Action::Cancel => text.push_str("Dry run: would cancel the login\n"),
                Action::Check => {}
            }
        }
        text.push_str(&format!(
            "{} in {harness} ({}): {}\n",
            escape_field(self.server),
            self.target.id,
            match state {
                "none" => "no login was started",
                "starting" => "starting",
                "pending" => "waiting for the browser",
                "logged_in" => "logged in",
                "cancelled" => "login cancelled",
                "expired" => "login expired",
                _ => "login failed",
            }
        ));
        if let Some(verification) = verification {
            text.push_str(&verification.line());
        } else if record
            .is_some_and(|record| record.state == State::LoggedIn && record.past_expiry())
        {
            text.push_str("  not verified: the login window has closed\n");
        }
        if let Some(detail) = detail {
            text.push_str(&format!("  {}\n", escape_field(detail)));
        }
        if let Some(url) = url {
            text.push_str(&format!(
                "\nOpen this URL in a browser and sign in:\n\n{url}\n\n"
            ));
            if let Some(expires_at) = expires_at {
                text.push_str(&format!(
                    "The login expires at {}.\n",
                    crate::status::format_unix_utc(expires_at)
                ));
            }
            text.push_str(
                "When the browser ends on a localhost page it cannot open, copy the full address \
                 from its address bar and pass it on stdin.\n",
            );
        }
        if let Some(command) = &next_command {
            text.push_str(&format!("next: {}\n", escape_field(command)));
        }
        Report::new(data, text)
    }
}

#[cfg(test)]
mod tests;
