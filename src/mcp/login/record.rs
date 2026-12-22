//! The state of one login in `logins/` of the MCP store.
//!
//! Each login has two files named after a hash of its target, harness file,
//! harness and server: a lock file the broker holds while it runs, and a JSON
//! record. The lock file is created once and never replaced, so the record
//! can be, atomically. Only the broker that a record names by its login ID
//! may write it after the start; everyone else ends a login by removing the
//! record.
//!
//! A record holds the authorization URL and the OAuth `state` while the login
//! is pending and loses them when it ends. It never holds a callback URL.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::limits::Limits;
use super::recognize::authorization;
use crate::mcp::canonical::{hex, is_digest, tagged_hash};
use crate::mcp::config::Harness;
use crate::mcp::error::{Error, Result};
use crate::mcp::store::{self, CappedReadError, map_lock_error, no_follow, read_regular_capped};
use crate::store_io;

/// Schema version of a login record.
const SCHEMA_VERSION: u32 = 1;
/// The largest record read.
const MAX_RECORD: u64 = 64 * 1024;
/// Pause between two looks at a record or a lock.
pub(super) const POLL: Duration = Duration::from_millis(50);
/// Attempts before a lock counts as held: a probe of another process takes
/// it for an instant.
const PROBES: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(10),
    Duration::from_millis(10),
    Duration::from_millis(20),
    Duration::from_millis(20),
];
/// What a login whose broker is gone reports.
pub(super) const BROKER_GONE: &str = "the background login process stopped unexpectedly";

/// Where a login stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    /// The harness has not shown its authorization URL yet.
    Starting,
    /// The harness waits for the browser.
    Pending,
    /// The harness reported success.
    LoggedIn,
    /// The harness or its broker failed.
    Failed,
    /// Nobody signed in before the harness gave up.
    Expired,
}

impl State {
    /// Whether a broker is expected to run.
    pub(super) fn live(self) -> bool {
        matches!(self, State::Starting | State::Pending)
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Pending => "pending",
            State::LoggedIn => "logged_in",
            State::Failed => "failed",
            State::Expired => "expired",
        }
    }
}

/// The loopback address a harness waits on for the callback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CallbackAddress {
    /// The host as it was registered, in lowercase.
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// What only a pending login needs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pending {
    pub authorization_url: String,
    /// The OAuth `state` the callback has to carry.
    pub oauth_state: String,
    pub callback: CallbackAddress,
}

impl fmt::Debug for Pending {
    /// The URL and the `state` belong to a running login.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pending")
            .field("callback", &self.callback)
            .finish_non_exhaustive()
    }
}

/// The record of one login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    schema_version: u32,
    /// Random; tells this login from a later one of the same server.
    pub login_id: String,
    target: String,
    harness: String,
    server: String,
    pub state: State,
    /// Unix seconds.
    pub started_at: u64,
    /// Whether the broker has taken the lock. From then on a free lock means
    /// that it is gone, also while the login is starting.
    pub broker_started: bool,
    /// Unix seconds, once the harness runs.
    pub expires_at: Option<u64>,
    pub pending: Option<Pending>,
    /// Why the login failed.
    pub failure: Option<String>,
}

impl Record {
    /// Ends the login; the authorization URL and the `state` are dropped.
    pub(super) fn end(&mut self, state: State, failure: Option<String>) {
        self.state = state;
        self.failure = failure;
        self.pending = None;
    }

    /// Whether the harness has given up by now.
    pub(super) fn past_expiry(&self) -> bool {
        self.expires_at.is_some_and(|expiry| now() >= expiry)
    }
}

/// The current time in Unix seconds.
pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The files of one login.
#[derive(Debug, Clone)]
pub(super) struct Login {
    dir: PathBuf,
    key: String,
}

/// Whose login it is.
#[derive(Debug, Clone, Copy)]
pub(super) struct Identity<'a> {
    pub target: &'a str,
    pub harness: Harness,
    pub server: &'a str,
}

impl Login {
    /// The login of a server in the harness file `file`. The file is part of
    /// the name, because an environment-based target follows its variable.
    pub(super) fn new(dir: &Path, identity: Identity<'_>, file: &Path) -> Self {
        let key = tagged_hash(
            "dalo-mcp-login-v1",
            &json!([
                identity.target,
                hex(file.as_os_str().as_encoded_bytes()),
                identity.harness.as_str(),
                identity.server
            ]),
        );
        Self {
            dir: dir.to_path_buf(),
            key,
        }
    }

    /// The login with a known key, as the broker gets it.
    pub(super) fn with_key(dir: PathBuf, key: String) -> Option<Self> {
        is_digest(&key).then_some(Self { dir, key })
    }

    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    fn record_path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.key))
    }

    fn lock_path(&self) -> PathBuf {
        self.dir.join(format!("{}.lock", self.key))
    }

    /// Creates `logins/` when it is missing. Call under the store lock.
    pub(super) fn prepare(&self) -> Result<()> {
        if !check_dir(&self.dir)? {
            store::create_dir(&self.dir)?;
        }
        Ok(())
    }

    /// A new record that waits for its broker.
    pub(super) fn new_record(&self, identity: Identity<'_>) -> Result<Record> {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|_| Error::Io {
            operation: "draw a random login ID for",
            path: self.record_path(),
            kind: io::ErrorKind::Other,
        })?;
        Ok(Record {
            schema_version: SCHEMA_VERSION,
            login_id: hex(&id),
            target: identity.target.to_owned(),
            harness: identity.harness.as_str().to_owned(),
            server: identity.server.to_owned(),
            state: State::Starting,
            started_at: now(),
            broker_started: false,
            expires_at: None,
            pending: None,
            failure: None,
        })
    }

    /// Reads the record as it was written; `None` when there is none.
    pub(super) fn read(&self) -> Result<Option<Record>> {
        if !check_dir(&self.dir)? {
            return Ok(None);
        }
        let path = self.record_path();
        let unsafe_state = |reason| Err(unsafe_state(&path, reason));
        let bytes = match read_regular_capped(&path, MAX_RECORD) {
            Ok(bytes) => bytes,
            Err(CappedReadError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(CappedReadError::Io(error)) => return Err(Error::io("read", path, &error)),
            Err(CappedReadError::NotRegular) => return unsafe_state("expected a regular file"),
            Err(CappedReadError::TooLarge) => return unsafe_state("the file is too large"),
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return unsafe_state("the file is not a login record");
        };
        if value["schema_version"]
            .as_u64()
            .is_some_and(|version| version != u64::from(SCHEMA_VERSION))
        {
            return unsafe_state("the schema version is not supported");
        }
        let Ok(record) = serde_json::from_value::<Record>(value) else {
            return unsafe_state("the file is not a login record");
        };
        // The URL is printed, so it has to be one that a harness could have
        // shown, with the `state` and the callback address stored next to it.
        let consistent = match &record.pending {
            Some(pending) => {
                record.state == State::Pending
                    && record.expires_at.is_some()
                    && authorization(&pending.authorization_url).as_ref() == Some(pending)
            }
            None => record.state != State::Pending,
        };
        if !consistent {
            return unsafe_state("the file is not a login record");
        }
        Ok(Some(record))
    }

    /// The record as it has to be understood: a live login whose broker is
    /// gone has failed. Never writes.
    pub(super) fn observe(&self, limits: &Limits) -> Result<Option<Record>> {
        let Some(record) = self.read()? else {
            return Ok(None);
        };
        if !record.state.live() || self.held()? {
            return Ok(Some(record));
        }
        // The broker may have ended between the two looks.
        let Some(mut record) = self.read()? else {
            return Ok(None);
        };
        // Either side of now, because the clock may have been set.
        let age = Duration::from_secs(now().abs_diff(record.started_at));
        let fresh =
            record.state == State::Starting && !record.broker_started && age <= limits.handover;
        if record.state.live() && !fresh && !self.held()? {
            record.end(State::Failed, Some(BROKER_GONE.to_owned()));
        }
        Ok(Some(record))
    }

    /// Writes the record atomically with mode `0600`.
    pub(super) fn write(&self, record: &Record) -> Result<()> {
        let path = self.record_path();
        let mut text = serde_json::to_vec_pretty(record).expect("a login record is valid JSON");
        text.push(b'\n');
        // A lost directory sync only loses a login that a crash ended.
        store::write_atomic(&path, &text).map(|_| ())
    }

    fn remove(&self) -> Result<()> {
        let path = self.record_path();
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Error::io("remove", path, &error)),
        }
    }

    /// Removes the record of a broker that was never started.
    pub(super) fn discard(&self) {
        let _ = self.remove();
    }

    /// Whether a broker holds the lock.
    pub(super) fn held(&self) -> Result<bool> {
        let path = self.lock_path();
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            _ => {}
        }
        let file = store_io::open_store_lock(&path, false)
            .map_err(|error| map_lock_error(&path, error))?;
        let free = store_io::retry_lock(&PROBES, || match file.try_lock_shared() {
            Ok(()) => Ok(Some(())),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(Error::io("lock", &path, &error)),
        })?;
        Ok(free.is_none())
    }

    /// Ends whatever runs: removes the record, which the broker takes as the
    /// order to stop, and returns the broker's lock once it is free. Call
    /// under the store lock.
    pub(super) fn end(&self, limits: &Limits) -> Result<File> {
        let path = self.lock_path();
        let file =
            store_io::open_store_lock(&path, true).map_err(|error| map_lock_error(&path, error))?;
        let start = Instant::now();
        loop {
            // A broker may write once more after it looked at its record.
            self.remove()?;
            if store_io::try_lock(&file).map_err(|error| Error::io("lock", &path, &error))? {
                self.remove()?;
                return Ok(file);
            }
            if start.elapsed() >= limits.end {
                return Err(Error::StoreLocked { path });
            }
            thread::sleep(POLL);
        }
    }

    /// Takes the lock for the broker of the login `id`, or to settle it after
    /// that broker, without creating it; `None` when the login was replaced or ended first.
    pub(super) fn hold(&self, id: &str, limits: &Limits) -> Result<Option<File>> {
        let path = self.lock_path();
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        no_follow(&mut options, true);
        let file = options
            .open(&path)
            .map_err(|error| Error::io("use lock", &path, &error))?;
        let metadata = file
            .metadata()
            .map_err(|error| Error::io("use lock", &path, &error))?;
        store_io::verify_store_lock(&path, &metadata, rustix::process::geteuid().as_raw())
            .map_err(|error| map_lock_error(&path, error))?;
        let start = Instant::now();
        while self.is_current(id) {
            if store_io::try_lock(&file).map_err(|error| Error::io("lock", &path, &error))? {
                return Ok(self.is_current(id).then_some(file));
            }
            if start.elapsed() >= limits.end {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(None)
    }

    /// Whether the record still names the login `id`. An unreadable record
    /// ends the login as a removed one does.
    pub(super) fn is_current(&self, id: &str) -> bool {
        self.read()
            .is_ok_and(|record| record.is_some_and(|record| record.login_id == id))
    }
}

fn unsafe_state(path: &Path, reason: &'static str) -> Error {
    Error::LoginStateUnsafe {
        path: path.to_path_buf(),
        reason,
    }
}

/// Whether `logins/` exists; refuses one that is not a private directory of
/// this user.
fn check_dir(dir: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(Error::io("read", dir, &error)),
    };
    let reason = if !metadata.is_dir() {
        "expected a directory"
    } else if metadata.uid() != rustix::process::geteuid().as_raw() {
        "the directory is owned by another user"
    } else if metadata.mode() & 0o077 != 0 {
        "the directory is accessible by group or others"
    } else {
        return Ok(true);
    };
    Err(unsafe_state(dir, reason))
}

/// Every login in `logins/`, without following a symlinked directory, which
/// counts as empty. An entry Dalo did not create is refused.
pub(super) fn all(dir: &Path) -> Result<Vec<Login>> {
    if fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.file_type().is_symlink())
        || !check_dir(dir)?
    {
        return Ok(Vec::new());
    }
    let failed = |error: io::Error| Error::io("read", dir, &error);
    let mut keys = std::collections::BTreeSet::new();
    for entry in fs::read_dir(dir).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let name = name.to_str().unwrap_or_default();
        let key = name
            .strip_suffix(".json")
            .or_else(|| name.strip_suffix(".lock"))
            .filter(|key| is_digest(key));
        // A temporary file is left by an interrupted atomic write.
        if (key.is_none() && !name.starts_with(".tmp"))
            || !entry.file_type().map_err(failed)?.is_file()
        {
            return Err(unsafe_state(
                &entry.path(),
                "dalo mcp did not create this entry",
            ));
        }
        keys.extend(key.map(str::to_owned));
    }
    Ok(keys
        .into_iter()
        .map(|key| Login {
            dir: dir.to_path_buf(),
            key,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    const IDENTITY: Identity<'static> = Identity {
        target: "default-claude",
        harness: Harness::Claude,
        server: "linear",
    };

    fn limits() -> Limits {
        Limits {
            handover: Duration::from_secs(5),
            end: Duration::from_millis(200),
            ..Limits::default()
        }
    }

    fn login(root: &Path) -> Login {
        let login = Login::new(&root.join("logins"), IDENTITY, Path::new("/h/.claude.json"));
        login.prepare().unwrap();
        login
    }

    fn pending(login: &Login) -> Record {
        let mut record = login.new_record(IDENTITY).unwrap();
        record.state = State::Pending;
        record.expires_at = Some(now() + 300);
        record.pending = Some(Pending {
            authorization_url:
                "https://a.test/?state=CANARY-state&redirect_uri=http%3A%2F%2Flocalhost%3A1%2Fcb"
                    .into(),
            oauth_state: "CANARY-state".into(),
            callback: CallbackAddress {
                host: "localhost".into(),
                port: 1,
                path: "/cb".into(),
            },
        });
        record
    }

    fn reason(error: Error) -> &'static str {
        match error {
            Error::LoginStateUnsafe { reason, .. } => reason,
            other => panic!("unexpected: {other}"),
        }
    }

    #[test]
    fn a_login_should_be_named_after_everything_that_tells_it_apart() {
        let dir = Path::new("/s/logins");
        let file = Path::new("/h/.claude.json");
        let base = Login::new(dir, IDENTITY, file);
        assert!(is_digest(base.key()));
        for other in [
            Login::new(
                dir,
                Identity {
                    target: "work",
                    ..IDENTITY
                },
                file,
            ),
            Login::new(
                dir,
                Identity {
                    harness: Harness::Codex,
                    ..IDENTITY
                },
                file,
            ),
            Login::new(
                dir,
                Identity {
                    server: "sentry",
                    ..IDENTITY
                },
                file,
            ),
            Login::new(dir, IDENTITY, Path::new("/x/.claude.json")),
        ] {
            assert_ne!(base.key(), other.key());
        }
        assert!(Login::with_key(dir.into(), "../x".into()).is_none());
    }

    #[test]
    fn a_record_should_be_private_and_lose_its_secrets_at_the_end() {
        let root = tempfile::tempdir().unwrap();
        let login = login(root.path());
        let mut record = pending(&login);
        assert!(!format!("{record:?}").contains("CANARY"));
        login.write(&record).unwrap();
        assert_eq!(login.read().unwrap().as_ref(), Some(&record));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(login.dir()), 0o700);
        assert_eq!(mode(&login.record_path()), 0o600);
        record.end(State::LoggedIn, None);
        login.write(&record).unwrap();
        let text = fs::read_to_string(login.record_path()).unwrap();
        assert!(!text.contains("CANARY"), "{text}");
    }

    #[test]
    fn a_live_record_without_a_broker_should_count_as_failed() {
        let root = tempfile::tempdir().unwrap();
        let login = login(root.path());
        let record = pending(&login);
        login.write(&record).unwrap();
        let seen = login.observe(&limits()).unwrap().unwrap();
        assert_eq!(seen.state, State::Failed);
        assert!(seen.pending.is_none());

        // With the broker's lock held it is what it says.
        let held = login.hold(&record.login_id, &limits()).unwrap_or(None);
        assert!(held.is_none(), "the broker never creates the lock");
        drop(login.end(&limits()).unwrap());
        login.write(&record).unwrap();
        let held = login.hold(&record.login_id, &limits()).unwrap().unwrap();
        assert_eq!(login.observe(&limits()).unwrap(), Some(record.clone()));
        assert!(matches!(
            login.end(&limits()),
            Err(Error::StoreLocked { .. })
        ));
        assert!(!login.is_current(&record.login_id), "told to stop");
        drop(held);

        // A start that has not handed over to its broker yet is no failure.
        let mut starting = login.new_record(IDENTITY).unwrap();
        login.write(&starting).unwrap();
        let state = |login: &Login| login.observe(&limits()).unwrap().unwrap().state;
        assert_eq!(state(&login), State::Starting);
        starting.broker_started = true;
        login.write(&starting).unwrap();
        assert_eq!(state(&login), State::Failed, "its broker is gone");
        starting.broker_started = false;
        for started_at in [starting.started_at - 60, 0, u64::MAX] {
            starting.started_at = started_at;
            login.write(&starting).unwrap();
            assert_eq!(state(&login), State::Failed, "{started_at}");
        }
        assert!(login.hold("other", &limits()).unwrap().is_none());
    }

    #[test]
    fn foreign_state_should_be_refused() {
        let root = tempfile::tempdir().unwrap();
        let login = login(root.path());
        let path = login.record_path();
        let target = root.path().join("foreign");
        fs::write(&target, "{}").unwrap();
        symlink(&target, &path).unwrap();
        assert_eq!(reason(login.read().unwrap_err()), "expected a regular file");
        fs::remove_file(&path).unwrap();
        for (text, expected) in [
            ("no json", "the file is not a login record"),
            ("{}", "the file is not a login record"),
            (
                r#"{"schema_version":2}"#,
                "the schema version is not supported",
            ),
        ] {
            fs::write(&path, text).unwrap();
            assert_eq!(reason(login.read().unwrap_err()), expected);
        }
        let edits: [fn(&mut Record); 5] = [
            |record| record.pending = None,
            |record| record.expires_at = None,
            |record| {
                let pending = record.pending.as_mut().unwrap();
                pending.authorization_url.push_str("\u{1b}]0;x\u{7}");
            },
            |record| record.pending.as_mut().unwrap().callback.port = 2,
            |record| record.pending.as_mut().unwrap().oauth_state = "other".into(),
        ];
        for edit in edits {
            let mut record = pending(&login);
            edit(&mut record);
            login.write(&record).unwrap();
            assert_eq!(
                reason(login.read().unwrap_err()),
                "the file is not a login record"
            );
        }

        fs::set_permissions(login.dir(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(reason(login.read().unwrap_err()).contains("group or others"));
        fs::remove_dir_all(login.dir()).unwrap();
        symlink(root.path(), login.dir()).unwrap();
        assert_eq!(reason(login.read().unwrap_err()), "expected a directory");
        assert_eq!(reason(login.prepare().unwrap_err()), "expected a directory");
        assert!(all(login.dir()).unwrap().is_empty(), "never followed");
    }

    #[test]
    fn listing_should_find_every_login_and_refuse_foreign_entries() {
        let root = tempfile::tempdir().unwrap();
        let login = login(root.path());
        drop(login.end(&limits()).unwrap());
        login.write(&pending(&login)).unwrap();
        fs::write(login.dir().join(".tmpAbC"), "").unwrap();
        let found = all(login.dir()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key(), login.key());
        fs::write(login.dir().join("notes.txt"), "").unwrap();
        assert_eq!(
            reason(all(login.dir()).unwrap_err()),
            "dalo mcp did not create this entry"
        );
        assert!(all(&root.path().join("missing")).unwrap().is_empty());
    }
}
