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
