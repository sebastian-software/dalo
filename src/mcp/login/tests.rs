use super::*;

#[test]
fn commands_should_name_the_login_and_survive_a_shell() {
    let command = |target, server, action| arguments(target, Harness::Claude, server, action);
    assert_eq!(
        command(None, "linear", Action::Complete),
        "mcp login linear --provider claude --callback-stdin"
    );
    assert_eq!(
        command(Some("work"), "a b;c", Action::Cancel),
        "mcp login 'a b;c' --provider claude --target work --cancel"
    );
    assert_eq!(
        command(None, "--check", Action::Check),
        "mcp login --provider claude --check -- --check"
    );
    assert_eq!(
        command(None, "-x y", Action::Complete),
        "mcp login --provider claude --callback-stdin -- '-x y'"
    );
    assert_eq!(
        start_words(None, Harness::Codex, "linear"),
        "login linear --provider codex"
    );
    assert_eq!(
        start_words(Some("work"), Harness::Claude, "-x"),
        "login --provider claude --target work -- -x"
    );
}

/// An initialized store below `root` and the command that starts `linear`.
fn with_command(root: &Path, limits: Limits, test: impl FnOnce(&Command<'_>)) {
    let paths = StorePaths::new(root.join(".dalo/mcp"));
    std::fs::create_dir(root.join(".dalo")).unwrap();
    crate::mcp::store::init(&paths, false).unwrap();
    let registry = Registry::load(&paths).unwrap();
    let target = &registry.targets["default-claude"];
    let env = Environment {
        home: Some(root.as_os_str().to_owned()),
        ..Environment::default()
    };
    let login = Login::new(
        &paths.logins,
        Identity {
            target: &target.id,
            harness: target.harness,
            server: "linear",
        },
        &target.file(&env).unwrap(),
    );
    login.prepare().unwrap();
    test(&Command {
        paths: &paths,
        env,
        target,
        adapter: adapter_for(target.harness).unwrap(),
        server: "linear",
        action: Action::Start,
        dry_run: false,
        limits,
        login,
    });
}

#[test]
fn an_own_start_should_last_as_long_as_its_broker() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        handover: Duration::ZERO,
        end: Duration::from_millis(100),
        url: Duration::from_millis(200),
        ..Limits::default()
    };
    with_command(root.path(), limits, |command| {
        drop(command.login.end(&command.limits).unwrap());
        let mut record = command.login.new_record(command.identity()).unwrap();
        record.started_at -= 60;
        command.login.write(&record).unwrap();
        // Everybody else takes it for dead by now.
        let observed = command.observe().unwrap().unwrap();
        assert_eq!(observed.state, State::Failed);

        // A broker that is slow to take the lock, then one that has died.
        let broker = |program: &str, argument: &str| {
            let child = std::process::Command::new(program).arg(argument).spawn();
            Some((record.login_id.clone(), child.unwrap()))
        };
        let followed = command.follow(broker("/bin/sleep", "2")).unwrap().unwrap();
        assert_eq!(followed.state, State::Starting);
        assert_eq!(command.login.read().unwrap(), Some(record.clone()));

        let mut child = broker("/bin/sleep", "0");
        child.as_mut().unwrap().1.wait().unwrap();
        let followed = command.follow(child).unwrap().unwrap();
        assert_eq!(followed.state, State::Failed);
        assert_eq!(command.login.read().unwrap(), Some(followed), "recorded");
        assert!(command.settle("other").unwrap().is_some(), "left alone");
    });
}

#[test]
fn a_wait_should_end_with_the_login_its_removal_or_the_patience() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        short: Duration::ZERO,
        ..Limits::default()
    };
    with_command(root.path(), limits, |command| {
        let wait = |wait| {
            let (report, error) = command
                .check(None, Some(wait), &mut Vec::new())
                .expect("a report");
            assert!(error.is_none());
            report.data
        };
        // Held like by a broker, so the login counts as running.
        let _broker = command.login.end(&command.limits).unwrap();
        let mut record = command.login.new_record(command.identity()).unwrap();
        command.login.write(&record).unwrap();
        let start = Instant::now();
        let report = wait(Duration::from_millis(200));
        assert!(start.elapsed() >= Duration::from_millis(200));
        assert_eq!(report["state"], "starting");
        assert!(
            report["next_command"]
                .as_str()
                .unwrap()
                .ends_with("--check")
        );

        // The end of the login window ends a longer wait.
        record.expires_at = Some(record::now());
        command.login.write(&record).unwrap();
        assert_eq!(wait(Duration::from_secs(300))["state"], "starting");

        let id = record.login_id;
        let other = command.login.new_record(command.identity()).unwrap();
        let replaced = command
            .await_end(&id, |_| {
                command.login.write(&other).unwrap();
                false
            })
            .unwrap();
        assert_eq!(replaced, Some(other.clone()));
        let removed = command
            .await_end(&other.login_id, |_| {
                command.login.discard();
                false
            })
            .unwrap();
        assert_eq!(removed, None);
        assert_eq!(command.report(None, None).data["state"], "none");
    });
}

#[test]
fn a_wait_should_tell_a_replaced_login_from_a_removed_one() {
    let root = tempfile::tempdir().unwrap();
    with_command(root.path(), Limits::default(), |command| {
        let state = || {
            let (report, error) = command
                .check(None, Some(Duration::from_secs(60)), &mut Vec::new())
                .unwrap();
            assert!(error.is_none());
            report.data["state"].clone()
        };
        let pause = Duration::from_millis(400);
        // The lock a start holds from the removal to its own record.
        let lock = command.login.end(&command.limits).unwrap();
        let old = command.login.new_record(command.identity()).unwrap();
        command.login.write(&old).unwrap();
        let mut new = command.login.new_record(command.identity()).unwrap();
        new.end(State::Failed, None);
        thread::scope(|scope| {
            let login = command.login.clone();
            let new = &new;
            scope.spawn(move || {
                thread::sleep(pause);
                login.discard();
                thread::sleep(pause);
                login.write(new).unwrap();
            });
            assert_eq!(state(), "failed");
        });
        let found = command.await_replacement(Duration::ZERO).unwrap();
        assert_eq!(found, Some(new));

        // A held lock does not outlast the patience.
        command.login.discard();
        let start = Instant::now();
        assert_eq!(command.await_replacement(pause).unwrap(), None);
        assert!(start.elapsed() >= pause);

        // A cancel frees the lock, and nothing follows.
        command.login.write(&old).unwrap();
        thread::scope(|scope| {
            let login = command.login.clone();
            scope.spawn(move || {
                thread::sleep(pause);
                login.discard();
                drop(lock);
            });
            let start = Instant::now();
            assert_eq!(state(), "none");
            assert!(start.elapsed() < command.limits.end, "not promptly");
        });
    });
}

#[test]
fn only_a_fresh_success_should_be_verified() {
    let root = tempfile::tempdir().unwrap();
    with_command(root.path(), Limits::default(), |command| {
        let mut record = command.login.new_record(command.identity()).unwrap();
        record.end(State::LoggedIn, None);
        record.expires_at = Some(record::now() + 60);
        let verify = |record: &Record, dry_run, action| {
            let mut warnings = Vec::new();
            let command = Command {
                env: command.env.clone(),
                login: command.login.clone(),
                dry_run,
                action,
                ..*command
            };
            let verification = command.verify(record, &mut warnings);
            let report = command.report(Some(record), verification);
            assert_eq!(
                report.data["verification"].is_null(),
                warnings.is_empty(),
                "{warnings:?}"
            );
            (report, warnings)
        };
        // The entry is unknown to Dalo, and there is no harness to ask.
        let (report, warnings) = verify(&record, false, Action::Start);
        assert_eq!(report.data["verification"]["state"], "unknown");
        assert_eq!(report.data["state"], "logged_in");
        assert!(
            report
                .text
                .contains("\n  verified: unknown (claude mcp get): ")
        );
        assert!(
            warnings[0].ends_with("run `claude mcp get -- linear` in a terminal"),
            "{warnings:?}"
        );
        let (report, _) = verify(&record, true, Action::Check);
        assert_eq!(report.data["verification"]["state"], "unknown");

        for action in [Action::Start, Action::Complete] {
            let (report, _) = verify(&record, true, action);
            assert!(report.data["verification"].is_null());
            assert!(!report.text.contains("verified"), "{}", report.text);
        }
        record.expires_at = Some(record::now());
        let (report, _) = verify(&record, false, Action::Check);
        assert!(report.data["verification"].is_null());
        assert!(
            report
                .text
                .contains("\n  not verified: the login window has closed\n")
        );
        record.expires_at = Some(record::now() + 60);
        record.end(State::Failed, None);
        let (report, _) = verify(&record, false, Action::Check);
        assert!(report.data["verification"].is_null());
    });
}

#[test]
fn a_managed_entry_should_be_followed_up_by_the_doctor() {
    use crate::mcp::adapter::Scope;
    use crate::mcp::state::{self, Hashes, RecordKey};
    let root = tempfile::tempdir().unwrap();
    with_command(root.path(), Limits::default(), |command| {
        let own = |file: std::path::PathBuf| {
            let hash = "0".repeat(64);
            let mut state = state::State::default();
            state.records.insert(
                RecordKey {
                    harness: Harness::Claude,
                    scope: Scope::User,
                    name: "linear".to_owned(),
                },
                state::Record::owned(
                    file,
                    Hashes {
                        sent: hash.clone(),
                        readback: hash.clone(),
                        definition_hash: hash,
                        written: true,
                    },
                ),
            );
            let lock = command.paths.acquire_lock().unwrap();
            state::save(command.paths, &lock, &state).unwrap();
        };
        let warning = || {
            let mut record = command.login.new_record(command.identity()).unwrap();
            record.end(State::LoggedIn, None);
            let mut warnings = Vec::new();
            command.verify(&record, &mut warnings).unwrap();
            warnings.remove(0)
        };
        own(command.target.file(&command.env).unwrap());
        let doctor = "mcp doctor --auth --target default-claude`";
        assert!(warning().ends_with(doctor), "{}", warning());
        // Dalo manages the name in another file.
        own("/elsewhere/.claude.json".into());
        assert!(warning().contains("claude mcp get"), "{}", warning());
        // A state that cannot be read does not fail the report.
        std::fs::write(&command.paths.state, "broken").unwrap();
        assert!(warning().contains("claude mcp get"), "{}", warning());

        // A name that would reorder the line is not offered to paste, and
        // the store path is not to blame.
        let mut record = command.login.new_record(command.identity()).unwrap();
        record.end(State::LoggedIn, None);
        let mut warnings = Vec::new();
        let odd = Command {
            server: "a\u{202e}b",
            env: command.env.clone(),
            login: command.login.clone(),
            ..*command
        };
        odd.verify(&record, &mut warnings).unwrap();
        assert!(
            warnings[0].ends_with("; (no copyable command for this entry)"),
            "{warnings:?}"
        );
    });
}

#[test]
fn commands_for_another_terminal_should_name_the_store_and_the_profile() {
    let root = tempfile::tempdir().unwrap();
    with_command(root.path(), Limits::default(), |command| {
        let manual = "claude mcp login --no-browser -- linear";
        assert_eq!(command.manual(), manual);
        assert!(
            command
                .dalo(Action::Check)
                .ends_with(&command.arguments(Action::Check))
        );
        let mut env = command.env.clone();
        env.home = Some("/elsewhere".into());
        env.claude_config_dir = Some("/a b/claude".into());
        env.codex_home = Some("/codex".into());
        let other = Command {
            env,
            login: command.login.clone(),
            ..*command
        };
        assert_eq!(
            other.manual(),
            format!("CLAUDE_CONFIG_DIR='/a b/claude' {manual}")
        );
        let store = root.path().join(".dalo");
        assert_eq!(
            other.dalo(Action::Check),
            format!(
                "dalo --store {} mcp login linear --provider claude --check",
                shell_quote_argument(store.to_str().unwrap())
            )
        );
    });
}
