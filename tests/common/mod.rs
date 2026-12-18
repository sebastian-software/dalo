#![allow(dead_code)]

pub mod scenario;

use assert_cmd::Command;
use dalo::catalog::{self, SourceLock};
use dalo::config::UserConfig;
use dalo::lockfile::UserLock;
use dalo::store::{self, ApprovalRecord, StorePaths};
use dalo::{source, target};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

macro_rules! apply_test_environment {
    ($command:expr, $environment:expr) => {
        $command
            .env_remove("DALO_STORE")
            .env_remove("DALO_GENERATOR_TIMEOUT_SECS")
            .env_remove("DALO_SERVICE_METRICS")
            .env_remove("DALO_TELEMETRY_CI_STATE")
            .env_remove("APP_TRACKING_STATE_DIR")
            .env_remove("APP_TRACKING_CI_STATE_DIR")
            .env_remove("APP_TRACKING_TELEMETRY")
            .env_remove("APP_TRACKING_SERVICE_STATISTICS")
            .env_remove("APP_TRACKING_CI")
            .env_remove("APP_TRACKING_NPM_NODE_MAJOR")
            .env_remove("DO_NOT_TRACK")
            .env("DALO_UPDATE_CHECK", "never")
            .env("DALO_ASSISTANT_CHECK", "never")
            .env("DALO_TELEMETRY", "off")
            .env("HOME", &$environment.home)
            .env("CODEX_HOME", &$environment.codex_home)
            .env("CLAUDE_CONFIG_DIR", &$environment.claude_config_dir)
            .env("OPENCODE_CONFIG_DIR", &$environment.opencode_config_dir)
            .env("XDG_CONFIG_HOME", $environment.xdg_config_home())
            .env("XDG_DATA_HOME", $environment.xdg_data_home())
            .env("XDG_CACHE_HOME", $environment.xdg_cache_home())
            .env(
                "XDG_STATE_HOME",
                $environment._root.path().join("xdg/state"),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("PATH", &$environment.path)
    };
}

/// A command whose provider-related environment is private to this invocation.
///
/// `TempDir` is retained for as long as the command exists, so parallel tests
/// never share mutable provider configuration and cleanup remains automatic.
pub struct DaloCommand {
    command: Command,
    environment: TestEnvironment,
}

impl Deref for DaloCommand {
    type Target = Command;

    fn deref(&self) -> &Self::Target {
        &self.command
    }
}

impl DerefMut for DaloCommand {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.command
    }
}

impl DaloCommand {
    pub fn test_environment(&self) -> &TestEnvironment {
        &self.environment
    }
}

/// Paths which isolate a test command from provider configuration on the host.
pub struct TestEnvironment {
    _root: tempfile::TempDir,
    pub home: PathBuf,
    pub codex_home: PathBuf,
    pub claude_config_dir: PathBuf,
    pub opencode_config_dir: PathBuf,
    pub path: PathBuf,
}

impl TestEnvironment {
    fn create() -> Self {
        let search_path = std::env::var_os("PATH").unwrap_or_default();
        Self::create_with_git_search_path(&search_path)
    }

    fn create_with_git_search_path(git_search_path: &OsStr) -> Self {
        let root = tempfile::Builder::new()
            .prefix("dalo-test-env-")
            .tempdir()
            .expect("test environment should be created");
        let home = root.path().join("home");
        let codex_home = root.path().join("codex");
        let claude_config_dir = root.path().join("claude");
        let opencode_config_dir = root.path().join("opencode");
        let path = root.path().join("bin");
        for directory in [
            &home,
            &codex_home,
            &claude_config_dir,
            &opencode_config_dir,
            &path,
            &root.path().join("xdg/config"),
            &root.path().join("xdg/data"),
            &root.path().join("xdg/cache"),
        ] {
            std::fs::create_dir_all(directory)
                .expect("test environment directory should be created");
        }
        let programs = [
            ("bash", executable_from_path("bash")),
            ("sh", executable_from_path("sh")),
        ];
        for (name, program) in programs {
            std::os::unix::fs::symlink(program, path.join(name))
                .expect("controlled test program should be linked");
        }
        link_working_git(git_search_path, &path);
        Self {
            _root: root,
            home,
            codex_home,
            claude_config_dir,
            opencode_config_dir,
            path,
        }
    }

    fn xdg_config_home(&self) -> PathBuf {
        self.home
            .parent()
            .expect("test home has a parent")
            .join("xdg/config")
    }

    fn xdg_data_home(&self) -> PathBuf {
        self.home
            .parent()
            .expect("test home has a parent")
            .join("xdg/data")
    }

    fn xdg_cache_home(&self) -> PathBuf {
        self.home
            .parent()
            .expect("test home has a parent")
            .join("xdg/cache")
    }

    /// Applies the isolated environment to a command which cannot use
    /// [`dalo_command`], such as a command running Dalo under a PTY wrapper.
    pub fn apply_to(&self, command: &mut std::process::Command) {
        apply_test_environment!(command, self);
    }

    /// Builds another Dalo command inside this already-created environment.
    ///
    /// [`dalo_command`] creates a fresh environment per invocation, which is
    /// what most tests want. Measurements need many commands to observe the
    /// same `HOME` and provider directories, so the environment is built once
    /// and reused here.
    pub fn command(&self) -> Command {
        let mut command = Command::cargo_bin("dalo").expect("binary should build");
        apply_test_environment!(&mut command, self);
        command
    }
}

fn executable_from_path(program: &str) -> PathBuf {
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&search_path)
        .map(|directory| directory.join(program))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{program} should be available for test fixtures"))
}

fn link_working_git(search_path: &OsStr, controlled_path: &Path) {
    let link = controlled_path.join("git");
    for candidate in std::env::split_paths(search_path)
        .map(|directory| directory.join("git"))
        .filter(|candidate| candidate.is_file() && !uses_path_selected_interpreter(candidate))
    {
        std::os::unix::fs::symlink(&candidate, &link)
            .expect("controlled git fixture should be linked");
        let works = std::process::Command::new(&link)
            .arg("--version")
            .env_clear()
            .env("PATH", controlled_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if works {
            return;
        }
        std::fs::remove_file(&link).expect("unusable git fixture should be removed");
    }
    panic!("a git executable that works with the controlled PATH should be available");
}

fn uses_path_selected_interpreter(candidate: &Path) -> bool {
    let mut prefix = [0; 128];
    std::fs::File::open(candidate)
        .and_then(|mut file| file.read(&mut prefix))
        .is_ok_and(|read| {
            let contents = &prefix[..read];
            let shebang = contents
                .split(|byte| *byte == b'\n')
                .next()
                .and_then(|line| line.strip_prefix(b"#!"))
                .map(|line| line.trim_ascii());
            shebang.is_some_and(|interpreter| interpreter.starts_with(b"/usr/bin/env"))
        })
}

pub fn dalo_command() -> DaloCommand {
    let environment = TestEnvironment::create();
    dalo_command_with_environment(environment)
}

pub fn dalo_command_with_git_search_path(git_search_path: &OsStr) -> DaloCommand {
    let environment = TestEnvironment::create_with_git_search_path(git_search_path);
    dalo_command_with_environment(environment)
}

fn dalo_command_with_environment(environment: TestEnvironment) -> DaloCommand {
    let mut command = Command::cargo_bin("dalo").expect("binary should build");
    apply_test_environment!(&mut command, &environment);
    DaloCommand {
        command,
        environment,
    }
}

/// A Dalo command that starts under a lowered open-file limit.
///
/// `sh` lowers the soft and hard `RLIMIT_NOFILE` and then execs Dalo, so the
/// whole Dalo process, and every Git subprocess it starts, runs within it.
/// Arguments added to the returned command reach Dalo unchanged.
pub fn dalo_command_with_open_file_limit(limit: u32) -> DaloCommand {
    let environment = TestEnvironment::create();
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            "ulimit -n \"$1\" || exit 125; shift; exec \"$0\" \"$@\"",
            env!("CARGO_BIN_EXE_dalo"),
        ])
        .arg(limit.to_string());
    apply_test_environment!(&mut command, &environment);
    DaloCommand {
        command,
        environment,
    }
}

pub fn setup_store_with_target(store: &Path, target: &Path) {
    init_store(store);
    link_target(store, target);
}

pub fn setup_store_with_skill_and_target(store: &Path, target: &Path) {
    setup_store_with_target(store, target);
    create_local_skill(store, "review", "# Review\n");
}

pub fn init_store(store: &Path) {
    store::init_store(store.to_path_buf(), false).expect("store should initialize");
}

pub fn link_target(store: &Path, target: &Path) {
    target::link_target(store, "generic", Some(target), false).expect("target should link");
}

pub fn add_source(store: &Path, source: &str, repo: &Path) {
    source::add_team_source(
        &StorePaths::new(store.to_path_buf()),
        source,
        repo.to_str().expect("repo path should be utf8"),
        None,
        false,
    )
    .expect("source should be added");
}

pub fn create_local_skill(store: &Path, slot_name: &str, body: &str) {
    let skill_dir = store.join("local/skills").join(slot_name);
    std::fs::create_dir_all(&skill_dir).expect("local skill dir should be created");
    std::fs::write(skill_dir.join("SKILL.md"), body).expect("local skill should be written");
}

pub fn create_unmanaged_skill(target: &Path, slot_name: &str) {
    create_unmanaged_skill_with_body(target, slot_name, &format!("# {slot_name}\n"));
}

pub fn create_unmanaged_skill_with_body(target: &Path, slot_name: &str, body: &str) {
    let skill_dir = target.join(slot_name);
    std::fs::create_dir_all(&skill_dir).expect("unmanaged skill dir should be created");
    std::fs::write(skill_dir.join("SKILL.md"), body).expect("unmanaged skill should be written");
}

pub fn create_git_skill_repo(repo: &Path) {
    create_git_skill_repo_with_skill(repo, "team", "# Team\n");
}

pub fn create_git_repo_without_skills(repo: &Path) {
    std::fs::create_dir_all(repo).expect("repo should be created");
    std::fs::write(repo.join("README.md"), "# Empty skill repository\n")
        .expect("repo readme should be written");
    init_git_repo(repo);
}

pub fn create_git_skill_repo_with_skill(repo: &Path, slot_name: &str, body: &str) {
    let skill_dir = repo.join("skills").join(slot_name);
    std::fs::create_dir_all(&skill_dir).expect("repo skill dir should be created");
    std::fs::write(skill_dir.join("SKILL.md"), body).expect("repo skill should be written");
    init_git_repo(repo);
}

pub fn create_git_skill_repo_with_required_pair(repo: &Path) {
    for (slot_name, body) in [
        (
            "alpha",
            "---\nname: alpha\nrequires:\n  - beta\n---\n# Alpha\n",
        ),
        ("beta", "---\nname: beta\n---\n# Beta\n"),
    ] {
        let skill_dir = repo.join("skills").join(slot_name);
        std::fs::create_dir_all(&skill_dir).expect("repo skill dir should be created");
        std::fs::write(skill_dir.join("SKILL.md"), body).expect("repo skill should be written");
    }
    init_git_repo(repo);
}

/// A Git repository with one skill per `(slot, SKILL.md body)` pair.
pub fn create_git_skill_repo_with_skills(repo: &Path, skills: &[(&str, &str)]) {
    for (slot_name, body) in skills {
        let skill_dir = repo.join("skills").join(slot_name);
        std::fs::create_dir_all(&skill_dir).expect("repo skill dir should be created");
        std::fs::write(skill_dir.join("SKILL.md"), body).expect("repo skill should be written");
    }
    init_git_repo(repo);
}

pub fn create_git_catalog_repo(repo: &Path) {
    for slot in ["copy-editing", "launch-copy"] {
        let skill_dir = repo.join("skills").join(slot);
        std::fs::create_dir_all(&skill_dir).expect("repo dirs created");
        std::fs::write(skill_dir.join("SKILL.md"), format!("# {slot}\n")).expect("skill written");
    }
    init_git_repo(repo);
}

pub fn create_git_catalog_repo_with_duplicate_slots(repo: &Path) {
    for folder in ["a", "b"] {
        let skill_dir = repo.join("skills").join(folder);
        std::fs::create_dir_all(&skill_dir).expect("repo dirs created");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: shared\n---\n# Shared\n",
        )
        .expect("skill written");
    }
    init_git_repo(repo);
}

fn init_git_repo(repo: &Path) {
    run_git(repo, &["-c", "init.defaultBranch=main", "init", "-q"]);
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=Test User",
            "commit",
            "-m",
            "initial",
            "-q",
        ],
    );
}

pub fn approve_source(store: &Path, source: &str) {
    let paths = StorePaths::new(store.to_path_buf());
    let mut approvals = store::read_approvals(&paths).expect("approvals should be readable");
    approvals.approvals.push(ApprovalRecord {
        scope: "source".to_owned(),
        value: source.to_owned(),
        granted_at_unix: None,
    });
    store::write_approvals(&paths, &approvals).expect("source approval should be written");
}

pub fn set_source_untrusted(store: &Path, source_id: &str) {
    update_config(store, |config| {
        let source = config
            .sources
            .iter_mut()
            .find(|source| source.id == source_id)
            .expect("source should exist");
        source.trusted = false;
    });
}

pub fn remove_source_update_policy(store: &Path, source_id: &str) {
    update_config(store, |config| {
        let source = config
            .sources
            .iter_mut()
            .find(|source| source.id == source_id)
            .expect("source should exist");
        source.update_policy = None;
    });
}

pub fn write_local_only_config(store: &Path) {
    let paths = StorePaths::new(store.to_path_buf());
    let config = UserConfig::default_for_store(store);
    store::write_config(&paths, &config).expect("config should be written");
}

fn update_config(store: &Path, update: impl FnOnce(&mut UserConfig)) {
    let paths = StorePaths::new(store.to_path_buf());
    let mut config = store::read_config(&paths).expect("config should be readable");
    update(&mut config);
    store::write_config(&paths, &config).expect("config should be written");
}

pub fn read_user_lock(store: &Path) -> UserLock {
    store::read_user_lock(&StorePaths::new(store.to_path_buf()))
        .expect("user lock should be readable")
}

pub fn read_source_lock(store: &Path) -> SourceLock {
    catalog::read_source_lock(&StorePaths::new(store.to_path_buf()))
        .expect("source lock should be readable")
}

pub fn write_source_lock(store: &Path, lock: &SourceLock) {
    catalog::write_source_lock(&StorePaths::new(store.to_path_buf()), lock)
        .expect("source lock should be writable");
}

pub fn run_git(repo: &Path, args: &[&str]) {
    let status = hermetic_git_command(repo)
        .args(args)
        .status()
        .expect("git should run");
    assert!(status.success(), "git {args:?} should succeed");
}

pub fn git_command_succeeds(repo: &Path, args: &[&str]) -> bool {
    hermetic_git_command(repo)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git should run")
        .success()
}

pub fn git_stdout(repo: &Path, args: &[&str]) -> String {
    let output = hermetic_git_command(repo)
        .args(args)
        .output()
        .expect("git should run");
    assert!(output.status.success(), "git {args:?} should succeed");
    String::from_utf8(output.stdout).expect("git output should be utf8")
}

fn hermetic_git_command(repo: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .current_dir(repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_CONFIG_COUNT")
        .env_remove("GIT_CONFIG_PARAMETERS");
    command
}

pub struct GitRevParseLogger {
    pub path_env: OsString,
    pub log: PathBuf,
    pub real_git: String,
}

pub fn git_rev_parse_logger(temp_dir: &Path) -> GitRevParseLogger {
    let (path_env, real_git) = install_git_wrapper(
        temp_dir,
        "git-wrapper-bin",
        "#!/bin/sh\n\
         if [ \"$1\" = \"rev-parse\" ] && [ \"$2\" = \"HEAD\" ]; then\n\
         \tprintf '%s\\n' \"$PWD\" >> \"$DALO_GIT_REV_PARSE_LOG\"\n\
         fi\n\
         exec \"$DALO_REAL_GIT\" \"$@\"\n",
    );
    GitRevParseLogger {
        path_env,
        log: temp_dir.join("git-rev-parse.log"),
        real_git,
    }
}

/// A `git` wrapper which records every invocation, not only `rev-parse HEAD`.
///
/// The performance smoke test uses it to bound how many Git subprocesses a
/// no-op `sync` spawns, which is the shape a hot-path regression takes.
pub struct GitInvocationLogger {
    pub path_env: OsString,
    pub log: PathBuf,
    pub real_git: String,
}

impl GitInvocationLogger {
    /// Returns the argument line of every recorded `git` invocation.
    pub fn invocations(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

pub fn git_invocation_logger(temp_dir: &Path) -> GitInvocationLogger {
    let (path_env, real_git) = install_git_wrapper(
        temp_dir,
        "git-invocation-bin",
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"$DALO_GIT_INVOCATION_LOG\"\n\
         exec \"$DALO_REAL_GIT\" \"$@\"\n",
    );
    GitInvocationLogger {
        path_env,
        log: temp_dir.join("git-invocations.log"),
        real_git,
    }
}

/// A `git` wrapper that injects deterministic checkout read failures.
///
/// With [`GitReadFaults::apply_first_head_read_failure`], the first
/// `rev-parse HEAD` in each checkout fails at once with a non-zero exit, as a
/// transient Git failure would, and every later attempt there runs real Git.
/// Each checkout claims its one failure through a marker directory, and every
/// attempt is logged, so a test can prove that the failed reads were retried.
/// With [`GitReadFaults::apply_status_failure`], `status` in one physical
/// checkout always fails, as a broken checkout would.
pub struct GitReadFaults {
    pub path_env: OsString,
    pub real_git: String,
    root: PathBuf,
    runs: std::cell::Cell<usize>,
}

/// What the wrapper recorded during one run with first-read failures.
pub struct FirstHeadReadFailures {
    failed: PathBuf,
    attempts: PathBuf,
}

impl FirstHeadReadFailures {
    /// Physical checkout paths whose first `rev-parse HEAD` failed.
    pub fn failed_checkouts(&self) -> Vec<String> {
        let mut checkouts = std::fs::read_dir(&self.failed)
            .map(|entries| {
                entries
                    .map(|entry| {
                        let marker = entry.expect("marker should be readable").path();
                        std::fs::read_to_string(marker.join("checkout"))
                            .expect("marker should name its checkout")
                            .trim_end()
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        checkouts.sort();
        checkouts
    }

    /// Number of `rev-parse HEAD` attempts in the physical `checkout`.
    pub fn attempts_in(&self, checkout: &Path) -> usize {
        let checkout = checkout
            .canonicalize()
            .expect("checkout should resolve")
            .display()
            .to_string();
        std::fs::read_to_string(&self.attempts)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == checkout)
            .count()
    }
}

impl GitReadFaults {
    /// Point `command` at the wrapper so the first `rev-parse HEAD` in each
    /// checkout fails. Every call starts from fresh markers.
    pub fn apply_first_head_read_failure(
        &self,
        command: &mut DaloCommand,
    ) -> FirstHeadReadFailures {
        let run = self.runs.get();
        self.runs.set(run + 1);
        let state = self.root.join(format!("run-{run}"));
        let failed = state.join("failed");
        std::fs::create_dir_all(&failed).expect("marker directory should be created");
        command
            .env("PATH", &self.path_env)
            .env("DALO_REAL_GIT", &self.real_git)
            .env("DALO_TEST_FAIL_FIRST_HEAD_READ_IN", &state);
        FirstHeadReadFailures {
            failed,
            attempts: state.join("attempts.log"),
        }
    }

    /// Point `command` at the wrapper so `status` fails only in `checkout`, a
    /// physical path.
    pub fn apply_status_failure(&self, command: &mut DaloCommand, checkout: &Path) {
        command
            .env("PATH", &self.path_env)
            .env("DALO_REAL_GIT", &self.real_git)
            .env("DALO_TEST_FAIL_GIT_STATUS_IN", checkout);
    }
}

pub fn git_read_faults(temp_dir: &Path) -> GitReadFaults {
    let (path_env, real_git) = install_git_wrapper(
        temp_dir,
        "git-read-faults-bin",
        "#!/bin/sh\n\
         case \" $* \" in\n\
         *' status --porcelain=v2 '*)\n\
         \tif [ -n \"$DALO_TEST_FAIL_GIT_STATUS_IN\" ] && [ \"$(pwd -P)\" = \"$DALO_TEST_FAIL_GIT_STATUS_IN\" ]; then\n\
         \t\techo 'fatal: simulated unreadable index' >&2\n\
         \t\texit 128\n\
         \tfi ;;\n\
         *' rev-parse HEAD '*)\n\
         \tstate=\"$DALO_TEST_FAIL_FIRST_HEAD_READ_IN\"\n\
         \tif [ -n \"$state\" ]; then\n\
         \t\tcheckout=\"$(pwd -P)\"\n\
         \t\tprintf '%s\\n' \"$checkout\" >> \"$state/attempts.log\"\n\
         \t\tmarker=\"$state/failed/$(printf '%s' \"$checkout\" | /usr/bin/cksum | /usr/bin/tr ' ' '-')\"\n\
         \t\tif /bin/mkdir \"$marker\" 2>/dev/null; then\n\
         \t\t\tprintf '%s\\n' \"$checkout\" > \"$marker/checkout\"\n\
         \t\t\techo 'fatal: simulated transient failure' >&2\n\
         \t\t\texit 128\n\
         \t\tfi\n\
         \tfi ;;\n\
         esac\n\
         exec \"$DALO_REAL_GIT\" \"$@\"\n",
    );
    GitReadFaults {
        path_env,
        real_git,
        root: temp_dir.join("git-read-faults"),
        runs: std::cell::Cell::new(0),
    }
}

fn install_git_wrapper(temp_dir: &Path, directory: &str, script: &str) -> (OsString, String) {
    let real_git_output = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .expect("real git should be discoverable");
    assert!(
        real_git_output.status.success(),
        "real git should be discoverable"
    );
    let real_git = String::from_utf8(real_git_output.stdout)
        .expect("git path should be utf8")
        .trim()
        .to_owned();

    let bin = temp_dir.join(directory);
    std::fs::create_dir_all(&bin).expect("wrapper bin should be created");
    let wrapper = bin.join("git");
    std::fs::write(&wrapper, script).expect("git wrapper should be written");
    let mut permissions = std::fs::metadata(&wrapper)
        .expect("git wrapper metadata should be readable")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&wrapper, permissions).expect("git wrapper should be executable");

    (bin.into_os_string(), real_git)
}
