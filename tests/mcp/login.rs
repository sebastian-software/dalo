//! `dalo mcp login` against fakes that hold a real loopback listener on a
//! real terminal, as the harnesses do.
//!
//! The broker of a login outlives the command that starts it. It ends by
//! itself when its store disappears, so a failed test leaves nothing behind.

use super::common;

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use common::{TestEnv, error_code, snapshot};

const LIMITS: &str = "DALO_MCP_LOGIN_LIMITS";
/// The authorization code of every callback in these tests.
const CODE: &str = "CANARY_CODE";

/// An isolated store with one OAuth server `linear` in each harness.
struct Setup {
    env: TestEnv,
    limits: String,
}

impl Setup {
    fn new(directives: &[&str]) -> Self {
        let env = TestEnv::new();
        let path = [env.fake_claude_dir(), env.fake_codex_login_dir()];
        let env = env.with_path(&path);
        env.init();
        fs::write(
            env.claude_config(),
            r#"{"mcpServers":{"linear":{"type":"http","url":"https://mcp.example.test"},"local":{"type":"stdio","command":"x","args":[]}}}"#,
        )
        .unwrap();
        fs::write(
            env.codex_config(),
            "[mcp_servers.linear]\nurl = \"https://mcp.example.test\"\n\n[mcp_servers.local]\ncommand = \"x\"\n",
        )
        .unwrap();
        let setup = Self {
            env,
            limits: "short=1500".to_owned(),
        };
        setup.mode(directives);
        setup
    }

    fn limits(mut self, limits: &str) -> Self {
        self.limits = limits.to_owned();
        self
    }

    fn mode(&self, directives: &[&str]) {
        fs::write(
            self.env.root().join("fake-login-mode"),
            directives.join("\n"),
        )
        .unwrap();
    }

    /// `dalo mcp --json login <args>` with `input` on stdin.
    fn command(&self, args: &[&str]) -> Command {
        let dalo = self.env.cmd();
        let mut command = Command::new(dalo.get_program());
        command.env_clear();
        for (name, value) in dalo.get_envs() {
            if let Some(value) = value {
                command.env(name, value);
            }
        }
        command
            .current_dir(self.env.work())
            .env(LIMITS, &self.limits)
            .args(["mcp", "--json", "login"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Runs `login` and checks that no canary is shown.
    fn run(&self, args: &[&str]) -> (i32, Value) {
        check(args, self.command(args).output().unwrap())
    }

    fn complete(&self, harness: &str, url: &str) -> (i32, Value) {
        self.complete_bytes(
            &["linear", "--harness", harness, "--callback-stdin"],
            format!("{url}\n").as_bytes(),
        )
    }

    /// `--callback-stdin` with exactly these bytes on stdin.
    fn complete_bytes(&self, args: &[&str], input: &[u8]) -> (i32, Value) {
        let mut child = self.command(args).stdin(Stdio::piped()).spawn().unwrap();
        // The command may end without reading, so the pipe may be closed.
        let _ = child.stdin.take().unwrap().write_all(input);
        check(args, child.wait_with_output().unwrap())
    }

    fn start(&self, harness: &str) -> Value {
        let (code, report) = self.run(&["linear", "--harness", harness]);
        assert_eq!(code, 0, "{report:#}");
        assert_eq!(report["state"], "pending", "{report:#}");
        report
    }

    fn check_state(&self, harness: &str) -> Value {
        let (code, report) = self.run(&["linear", "--harness", harness, "--check"]);
        assert_eq!(code, 0, "{report:#}");
        report["state"].clone()
    }

    fn logins(&self) -> PathBuf {
        self.env.default_store().join("logins")
    }

    /// The only record in `logins/`.
    fn record(&self) -> Value {
        let path = fs::read_dir(self.logins())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .expect("a record");
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn log(&self, event: &str) -> Vec<Value> {
        fs::read_to_string(self.env.root().join("fake-login.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["event"] == event)
            .collect()
    }

    /// Every fake process and every broker that was started.
    fn processes(&self) -> Vec<u64> {
        let mut pids: Vec<u64> = self
            .log("start")
            .iter()
            .flat_map(|line| [line["pid"].as_u64(), line["parent"].as_u64()])
            .chain(self.log("linger").iter().map(|line| line["pid"].as_u64()))
            .flatten()
            .collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    fn assert_nothing_runs(&self) {
        let pids = self.processes();
        assert!(!pids.is_empty(), "nothing was started");
        wait_until("every process has ended", || {
            !pids.iter().any(|pid| runs(*pid))
        });
    }
}

fn check(args: &[&str], output: Output) -> (i32, Value) {
    for stream in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(stream);
        assert!(!text.contains(common::CANARY), "{args:?}: {text}");
    }
    let (code, report, _) = common::checked_json(args, output);
    if report.get("error").is_none() {
        assert_contract(&report);
    }
    (code, report)
}

fn assert_contract(report: &Value) {
    let contract: Value =
        serde_json::from_str(include_str!("fixtures/json-contract.json")).unwrap();
    let mut fields = report.as_object().unwrap().clone();
    fields.remove("schema_version");
    fields.remove("problems");
    assert_eq!(
        fields.keys().collect::<Vec<_>>(),
        contract["examples"]["login"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
    let assert_allowed = |field: &str, value: &Value| {
        assert!(
            contract["allowed_values"][format!("login.{field}")]
                .as_array()
                .unwrap()
                .contains(value),
            "{field}: {value}"
        );
    };
    for field in ["state", "action"] {
        assert_allowed(field, &fields[field]);
    }
    let verification = &fields["verification"];
    if !verification.is_null() {
        assert_eq!(fields["state"], "logged_in");
        assert_allowed("verification.state", &verification["state"]);
        assert_eq!(
            verification.as_object().unwrap().keys().collect::<Vec<_>>(),
            contract["examples"]["login"]["verification"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>()
        );
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out: {what}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Whether a process runs; one that nobody collected yet does not count.
fn runs(pid: u64) -> bool {
    let state = if cfg!(target_os = "linux") {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| Some(stat.rsplit_once(") ")?.1.to_owned()))
    } else {
        Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .ok()
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    state.is_some_and(|state| !state.trim().is_empty() && !state.starts_with('Z'))
}

/// The value of a query parameter as it is written, still encoded.
fn raw<'a>(url: &'a str, name: &str) -> &'a str {
    url.split(['?', '&'])
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or_else(|| panic!("no `{name}` in {url}"))
}

/// The address a browser ends on after the sign-in of `report`, up to the
/// query.
fn redirect(report: &Value) -> String {
    raw(
        report["authorization_url"].as_str().unwrap(),
        "redirect_uri",
    )
    .replace("%3A", ":")
    .replace("%2F", "/")
}

fn callback(report: &Value) -> String {
    let state = raw(report["authorization_url"].as_str().unwrap(), "state");
    format!("{}?code={CODE}%2F1&state={state}", redirect(report))
}

/// What a browser on the same machine does.
fn browse(url: &str) {
    let rest = url.strip_prefix("http://").unwrap();
    let (authority, _) = rest.split_once('/').unwrap();
    let port = authority.rsplit_once(':').unwrap().1;
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    let target = &rest[authority.len()..];
    write!(stream, "GET {target} HTTP/1.1\r\nHost: {authority}\r\n\r\n").unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

fn assert_store_is_clean(setup: &Setup) {
    assert_store_holds_no_code(setup);
    for (path, bytes) in snapshot(&setup.env.default_store()) {
        let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
        assert!(!text.contains("authorize?"), "{}: {text}", path.display());
    }
}

/// While a login waits, its record holds the URL, but never a code.
fn assert_store_holds_no_code(setup: &Setup) {
    for (path, bytes) in snapshot(&setup.env.default_store()) {
        let text = String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned();
        assert!(!text.contains(common::CANARY), "{}", path.display());
    }
}

#[test]
fn a_login_should_survive_the_command_and_complete_with_a_pasted_callback() {
    for (harness, host) in [("claude", "localhost"), ("codex", "127.0.0.1")] {
        let setup = Setup::new(&[]);
        let report = setup.start(harness);
        assert_eq!(report["action"], "start");
        assert_eq!(report["target"], format!("default-{harness}"));
        assert_eq!(
            report["next_command"],
            format!("dalo mcp login linear --provider {harness} --callback-stdin")
        );
        assert!(report["expires_at"].as_u64().is_some());
        let mode = |path: &PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&setup.logins()), 0o700);
        for entry in fs::read_dir(setup.logins()).unwrap() {
            assert_eq!(mode(&entry.unwrap().path()), 0o600);
        }

        // A second start joins the running login.
        let again = setup.start(harness);
        assert_eq!(again["authorization_url"], report["authorization_url"]);
        assert_eq!(setup.log("start").len(), 1);
        assert_eq!(setup.check_state(harness), "pending");

        let url = callback(&report);
        let (code, done) = setup.complete(harness, &url);
        assert_eq!(code, 0, "{done:#}");
        assert_eq!(done["action"], "complete");
        assert_eq!(done["state"], "logged_in");
        for field in ["authorization_url", "expires_at", "detail", "next_command"] {
            assert_eq!(done[field], Value::Null, "{field}");
        }
        assert_eq!(setup.check_state(harness), "logged_in");

        let [request] = setup.log("request").try_into().expect("one request");
        let (_, target) = url
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        assert_eq!(request["target"], format!("/{target}"));
        assert!(
            request["host"]
                .as_str()
                .unwrap()
                .starts_with(&format!("{host}:"))
        );
        let record = setup.record();
        assert_eq!(record["state"], "logged_in");
        assert_eq!(record["pending"], Value::Null);
        assert_store_is_clean(&setup);
        setup.assert_nothing_runs();
    }
}

#[test]
fn a_local_browser_should_complete_the_login_without_a_callback_on_stdin() {
    let setup = Setup::new(&[]);
    let report = setup.start("codex");
    let url = callback(&report);
    browse(&url);
    wait_until("the login is recorded", || {
        setup.check_state("codex") == "logged_in"
    });
    // Pasting the address afterwards is no error, and nothing is sent.
    // Not even a malformed paste claims that the login still waits.
    for pasted in [url.as_str(), CODE, ""] {
        let (code, done) = setup.complete("codex", pasted);
        assert_eq!((code, &done["state"]), (0, &json!("logged_in")));
    }
    assert_eq!(setup.log("connection").len(), 1);
}

#[test]
fn a_foreign_callback_should_be_refused_without_sending_it() {
    let setup = Setup::new(&[]);
    let report = setup.start("claude");
    let url = callback(&report);
    for wrong in [
        String::new(),
        CODE.to_owned(),
        url.replace("state=st", "state=xt"),
        url.replace("/callback", "/other"),
        url.replace("localhost", "evil.example.test"),
        format!("{url}&state=again"),
        url.replace("http://", "https://"),
    ] {
        let (code, error) = setup.complete("claude", &wrong);
        assert_eq!((code, error_code(&error)), (1, "login_callback_mismatch"));
    }
    assert!(setup.log("connection").is_empty());
    let (code, done) = setup.complete("claude", &url);
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")));
}

#[test]
fn cancelling_should_end_the_harness_and_its_children() {
    let setup = Setup::new(&["wrapper", "linger"]);
    let url = callback(&setup.start("claude"));
    assert!(setup.processes().len() >= 3, "{:?}", setup.processes());
    let cancel = ["linear", "--harness", "claude", "--cancel"];
    let (code, report) = setup.run(&cancel);
    assert_eq!((code, &report["state"]), (0, &json!("cancelled")));
    assert_eq!(
        report["next_command"],
        "dalo mcp login linear --provider claude"
    );
    setup.assert_nothing_runs();
    assert_eq!(setup.check_state("claude"), "none");
    assert_store_is_clean(&setup);

    let (code, error) = setup.complete("claude", &url);
    assert_eq!((code, error_code(&error)), (1, "login_not_pending"));
    let (code, error) = setup.run(&cancel);
    assert_eq!((code, error_code(&error)), (1, "login_not_pending"));
    // The same login can be started again.
    setup.start("claude");
}

#[test]
fn a_surviving_process_on_the_terminal_should_not_keep_the_login_open() {
    let setup = Setup::new(&["linger"]);
    let (code, done) = setup.complete("codex", &callback(&setup.start("codex")));
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")));
    setup.assert_nothing_runs();
}

#[test]
fn a_login_that_ends_before_the_url_should_say_so() {
    let start = ["linear", "--harness", "claude"];
    for (directive, limits, why) in [
        ("fail", "", "exit status 1"),
        ("no-url", "url=3000", "showed no authorization URL in time"),
    ] {
        let setup = Setup::new(&[directive]).limits(limits);
        let (code, report) = setup.run(&start);
        assert_eq!(code, 4, "{report:#}");
        assert_eq!(report["state"], "failed");
        assert_eq!(
            report["next_command"],
            "dalo mcp login linear --provider claude"
        );
        assert!(
            report["detail"].as_str().unwrap().contains(why),
            "{report:#}"
        );
        let problem = &report["problems"][0];
        assert_eq!(problem["reason"], "login_failed");
        let message = problem["message"].as_str().unwrap();
        assert!(
            message.contains(&format!(
                "`CLAUDE_CONFIG_DIR={} claude mcp login --no-browser -- linear`",
                setup.env.claude_dir().display()
            )),
            "{message}"
        );
        setup.assert_nothing_runs();
        assert_eq!(setup.check_state("claude"), "failed");
        // The next start begins anew.
        let setup = setup.limits("");
        setup.mode(&[]);
        setup.start("claude");
    }
    let setup = Setup::new(&["exit-zero"]);
    let (code, report) = setup.run(&start);
    assert_eq!((code, &report["state"]), (0, &json!("logged_in")));
}

#[test]
fn a_login_nobody_completes_should_expire() {
    // The harness gives up by itself, or the broker ends it.
    thread::scope(|scope| {
        for (directives, limits) in [
            (&["give-up 5000"][..], "expiry=5000"),
            (&[], "safety=10000"),
        ] {
            scope.spawn(move || {
                let setup = Setup::new(directives).limits(limits);
                setup.start("codex");
                wait_until("the login expires", || {
                    setup.check_state("codex") == "expired"
                });
                setup.assert_nothing_runs();
                assert_store_is_clean(&setup);
            });
        }
    });
}

#[test]
fn the_answer_of_the_harness_should_decide_the_outcome() {
    let setup = Setup::new(&["reject"]).limits("short=500");
    let (code, report) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &report["state"]), (0, &json!("pending")));
    let warning = report["problems"][0]["message"].as_str().unwrap();
    assert!(warning.contains("HTTP 400"), "{warning}");

    let setup = Setup::new(&["fail-after-callback"]);
    let (code, report) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &report["state"]), (4, &json!("failed")));
    assert_eq!(report["problems"][0]["reason"], "login_failed");

    let setup = Setup::new(&["redirect"]);
    let (code, report) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &report["state"]), (0, &json!("logged_in")));
    assert_eq!(setup.log("request").len(), 1);
    assert_eq!(setup.log("connection").len(), 1, "no redirect is followed");

    let setup = Setup::new(&["close-listener"]).limits("short=500");
    let url = callback(&setup.start("claude"));
    wait_until("the listener is closed", || {
        let port = url.split(['/', ':']).nth(4).unwrap();
        TcpStream::connect(format!("127.0.0.1:{port}")).is_err()
    });
    let (code, error) = setup.complete("claude", &url);
    assert_eq!(
        (code, error_code(&error)),
        (4, "login_callback_unreachable")
    );
    // The harness lives, so the login still waits for another callback.
    assert_eq!(setup.check_state("claude"), "pending");

    let setup = Setup::new(&["hang"]).limits("result=500");
    let (code, report) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &report["state"]), (0, &json!("pending")));
    assert_eq!(
        report["next_command"],
        "dalo mcp login linear --provider claude --check"
    );
}

#[test]
fn a_killed_broker_should_not_leave_a_waiting_login() {
    let setup = Setup::new(&[]);
    let url = callback(&setup.start("claude"));
    let broker = setup.log("start")[0]["parent"].as_u64().unwrap();
    let harness = setup.log("start")[0]["pid"].as_u64().unwrap();
    kill(broker);
    wait_until("the broker is gone", || !runs(broker));
    assert_eq!(setup.check_state("claude"), "failed");
    let (code, error) = setup.complete("claude", &url);
    assert_eq!((code, error_code(&error)), (1, "login_not_pending"));
    let renewed = setup.start("claude");
    assert_ne!(callback(&renewed), url);
    kill(harness);

    // Cancelling clears what the killed broker left in the record.
    let broker = setup.log("start")[1]["parent"].as_u64().unwrap();
    let harness = setup.log("start")[1]["pid"].as_u64().unwrap();
    kill(broker);
    wait_until("the broker is gone", || !runs(broker));
    assert_ne!(setup.record()["pending"], Value::Null);
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--cancel"]);
    assert_eq!((code, &report["state"]), (0, &json!("cancelled")));
    assert_store_is_clean(&setup);
    kill(harness);
}

fn kill(pid: u64) {
    let status = Command::new("/bin/sh")
        .args(["-c", "kill -9 \"$1\"", "kill", &pid.to_string()])
        .status();
    assert!(status.unwrap().success());
}

#[test]
fn a_broker_that_dies_while_starting_should_not_block_the_next_start() {
    let args = ["linear", "--harness", "claude"];
    for orphaned in [false, true] {
        let setup = Setup::new(&["no-url"]);
        let mut start = setup.command(&args).spawn().unwrap();
        wait_until("the harness runs", || !setup.log("start").is_empty());
        let broker = setup.log("start")[0]["parent"].as_u64().unwrap();
        let harness = setup.log("start")[0]["pid"].as_u64().unwrap();
        if orphaned {
            // Nobody is left to record the failure.
            start.kill().unwrap();
            start.wait().unwrap();
            kill(broker);
            wait_until("the broker is gone", || !runs(broker));
            assert_eq!(setup.record()["state"], "starting");
        } else {
            kill(broker);
            let (code, report) = check(&args, start.wait_with_output().unwrap());
            assert_eq!((code, &report["state"]), (4, &json!("failed")));
            assert_eq!(setup.record()["state"], "failed");
        }
        assert_eq!(setup.check_state("claude"), "failed");
        setup.mode(&[]);
        let again = Instant::now();
        setup.start("claude");
        assert!(again.elapsed() < Duration::from_secs(15), "it joined");
        kill(harness);
    }
}

#[test]
fn the_next_command_should_name_a_store_that_only_the_variable_selects() {
    let setup = Setup::new(&[]);
    let store = setup.env.root().join("other");
    fs::create_dir(&store).unwrap();
    for (harness, variable, dir) in [
        ("claude", "CLAUDE_CONFIG_DIR", setup.env.claude_dir()),
        ("codex", "CODEX_HOME", setup.env.codex_home()),
    ] {
        let run = |args: &[&str]| {
            let output = setup.command(args).env("DALO_STORE", &store).output();
            check(args, output.unwrap())
        };
        let mut init = setup.env.cmd();
        init.env("DALO_STORE", &store)
            .arg("init")
            .assert()
            .success();
        let (code, report) = run(&["linear", "--harness", harness]);
        assert_eq!(code, 0, "{report:#}");
        assert_eq!(
            report["next_command"],
            format!(
                "dalo --store {} mcp login linear --provider {harness} --callback-stdin",
                store.display()
            )
        );
        let (code, _) = run(&["linear", "--harness", harness, "--cancel"]);
        assert_eq!(code, 0);
        setup.mode(&["fail"]);
        let (code, report) = run(&["linear", "--harness", harness]);
        assert_eq!(code, 4);
        let message = report["problems"][0]["message"].as_str().unwrap();
        let manual = format!("`{variable}={} {harness} mcp login", dir.display());
        assert!(message.contains(&manual), "{message}");
        setup.mode(&[]);
    }
}

#[test]
fn concurrent_commands_should_share_one_login() {
    let setup = Setup::new(&[]);
    let urls = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let url = setup.start("claude")["authorization_url"].clone();
                urls.lock().unwrap().push(url);
            });
        }
    });
    let urls = urls.into_inner().unwrap();
    assert_eq!(urls.len(), 4);
    assert!(urls.iter().all(|url| *url == urls[0]), "{urls:?}");
    assert_eq!(setup.log("start").len(), 1);

    let url = callback(&json!({"authorization_url": urls[0]}));
    thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                let (code, report) = setup.complete("claude", &url);
                assert_eq!((code, &report["state"]), (0, &json!("logged_in")));
            });
        }
    });
}

#[test]
fn the_broker_should_keep_no_descriptor_of_its_caller() {
    // Only bash opens and closes descriptors of two digits.
    let mut shells = vec![("/bin/sh", 7)];
    if Path::new("/bin/bash").is_file() {
        shells.push(("/bin/bash", 12));
    }
    for (shell, descriptor) in shells {
        keeps_no_descriptor(shell, descriptor);
    }
}

fn keeps_no_descriptor(shell: &str, descriptor: u32) {
    let setup = Setup::new(&[]);
    let mut login = setup.command(&["linear", "--harness", "claude"]);
    let program = login.get_program().to_owned();
    let args: Vec<_> = login.get_args().map(ToOwned::to_owned).collect();
    let mut shell = Command::new(shell);
    shell.env_clear();
    for (name, value) in login.get_envs() {
        shell.env(name, value.unwrap());
    }
    // `output` waits until nobody holds the pipe behind the descriptor.
    let start = Instant::now();
    let output = shell
        .arg("-c")
        .arg(format!(
            "exec {descriptor}>&1 >/dev/null 2>&1; \"$0\" \"$@\""
        ))
        .arg(program)
        .args(args)
        .current_dir(setup.env.work())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!(setup.check_state("claude"), "pending");
    let _ = login.arg("--cancel").output();
}

#[test]
fn a_start_should_name_what_is_missing() {
    let setup = Setup::new(&[]);
    for (args, exit, reason) in [
        (
            &["linear", "--harness", "antigravity"][..],
            1,
            "login_unsupported",
        ),
        (&["local", "--harness", "claude"], 1, "login_unsupported"),
        (&["local", "--harness", "codex"], 1, "login_unsupported"),
        (
            &["linaer", "--harness", "claude"],
            1,
            "login_entry_not_found",
        ),
        (
            &["linaer", "--harness", "codex", "--check"],
            1,
            "login_entry_not_found",
        ),
        (
            &["linear", "--harness", "claude", "--all-targets"],
            1,
            "login_target_invalid",
        ),
        (
            &[
                "linear",
                "--harness",
                "claude",
                "--target",
                "a",
                "--target",
                "b",
            ],
            1,
            "login_target_invalid",
        ),
        (
            &["linear", "--harness", "claude", "--target", "nope"],
            1,
            "target_unknown",
        ),
        (
            &["linear", "--harness", "claude", "--target", "default-codex"],
            1,
            "target_filter_incompatible",
        ),
        (
            &["linear", "--harness", "claude", "--cancel"],
            1,
            "login_not_pending",
        ),
    ] {
        let (code, error) = setup.run(args);
        assert_eq!((code, error_code(&error)), (exit, reason), "{args:?}");
        if reason == "login_entry_not_found" {
            assert!(
                error.to_string().contains("did you mean `linear`"),
                "{error}"
            );
        }
    }
    let usage = setup
        .command(&["linear", "--harness", "claude", "--check", "--cancel"])
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(!setup.logins().exists(), "nothing was written");

    let env = setup.env.without_codex();
    let (code, error, _) = env.json(&["login", "linear", "--harness", "claude"]);
    assert_eq!((code, error_code(&error)), (4, "harness_cli_not_found"));
    let env = TestEnv::new();
    let (code, error, _) = env.json(&["login", "linear", "--harness", "claude"]);
    assert_eq!((code, error_code(&error)), (1, "store_not_initialized"));
}

#[test]
fn a_dry_run_should_change_nothing() {
    let setup = Setup::new(&[]);
    let before = snapshot(setup.env.root());
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--dry-run"]);
    assert_eq!((code, &report["state"]), (0, &json!("none")));
    assert_eq!(report["dry_run"], true);
    assert_eq!(snapshot(setup.env.root()), before);
    assert!(setup.log("start").is_empty(), "a dry run started a process");
    assert!(!setup.logins().exists());

    let url = callback(&setup.start("claude"));
    let before = snapshot(&setup.env.default_store());
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--dry-run", "--cancel"]);
    assert_eq!((code, &report["state"]), (0, &json!("pending")));
    let mut dry = setup
        .command(&[
            "linear",
            "--harness",
            "claude",
            "--dry-run",
            "--callback-stdin",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(dry.stdin.take().unwrap(), "{url}").unwrap();
    let (code, report) = check(&["dry run"], dry.wait_with_output().unwrap());
    assert_eq!((code, &report["state"]), (0, &json!("pending")));
    assert!(setup.log("connection").is_empty());
    assert_eq!(snapshot(&setup.env.default_store()), before);
}

#[test]
fn a_named_target_should_log_in_to_its_own_root() {
    let setup = Setup::new(&[]);
    let root = common::targets::add(&setup.env, "work", "claude");
    fs::copy(setup.env.claude_config(), root.join(".claude.json")).unwrap();
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--target", "work"]);
    assert_eq!(code, 0, "{report:#}");
    assert_eq!(report["target"], "work");
    assert_eq!(
        report["next_command"],
        "dalo mcp login linear --provider claude --target work --callback-stdin"
    );
    assert_eq!(
        setup.log("start")[0]["claude_config_dir"],
        root.to_str().unwrap()
    );
    // The default target has a login of its own.
    assert_eq!(setup.check_state("claude"), "none");
}

#[test]
fn foreign_login_state_should_be_refused() {
    let setup = Setup::new(&[]);
    let outside = setup.env.root().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(&outside, setup.logins()).unwrap();
    for action in [&[][..], &["--check"], &["--cancel"], &["--callback-stdin"]] {
        let mut args = vec!["linear", "--harness", "claude"];
        args.extend(action);
        let (code, error) = setup.run(&args);
        assert_eq!((code, error_code(&error)), (3, "login_state_unsafe"));
    }
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
    assert!(setup.log("start").is_empty());
}

#[test]
fn a_purge_should_end_running_logins_and_keep_foreign_files() {
    let purge = ["uninstall", "--apply", "--purge"];
    let setup = Setup::new(&[]);
    setup.start("claude");
    let foreign = setup.logins().join("notes.txt");
    fs::write(&foreign, "mine").unwrap();
    let (code, error, _) = setup.env.json(&purge);
    assert_eq!((code, error_code(&error)), (3, "login_state_unsafe"));
    assert_eq!(setup.check_state("claude"), "pending");
    fs::remove_file(&foreign).unwrap();
    let (code, report, _) = setup.env.json(&purge);
    assert_eq!(code, 0, "{report:#}");
    setup.assert_nothing_runs();
    assert!(!setup.env.default_store().exists());
}

#[test]
fn text_output_should_show_the_url_and_the_next_command() {
    let setup = Setup::new(&[]);
    let report = setup.start("claude");
    let (code, text, _) = setup.env.text(&["login", "linear", "--harness", "claude"]);
    assert_eq!(code, 0);
    let url = report["authorization_url"].as_str().unwrap();
    assert!(text.lines().any(|line| line == url), "{text}");
    assert!(
        text.contains("next: dalo mcp login linear --provider claude --callback-stdin"),
        "{text}"
    );
    assert!(text.contains(" UTC."), "{text}");
}

#[test]
fn every_query_parameter_should_reach_the_harness_unchanged() {
    for harness in ["claude", "codex"] {
        let setup = Setup::new(&[]);
        let report = setup.start(harness);
        let state = raw(report["authorization_url"].as_str().unwrap(), "state");
        // `iss` and every other parameter, in an order of their own and with
        // encodings a re-encoding would change.
        let query = format!(
            "iss=https%3A%2F%2Fauth.example.test%2Ftenant%2F1&code={CODE}%2F1\
             &extra=a%2Bb+c%3D%7e&empty=&utf8=%E2%9C%93&state={state}&z=1&z=2"
        );
        let url = format!("{}?{query}", redirect(&report));
        let (code, done) = setup.complete(harness, &url);
        assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
        let [request] = setup.log("request").try_into().expect("one request");
        let (_, target) = url
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        assert_eq!(request["target"], format!("/{target}"), "{harness}");
        setup.assert_nothing_runs();
    }
}

#[test]
fn a_malformed_callback_should_be_refused_without_a_connection() {
    let setup = Setup::new(&[]);
    let report = setup.start("claude");
    let url = callback(&report);
    let state = raw(report["authorization_url"].as_str().unwrap(), "state");
    let port = redirect(&report)
        .strip_prefix("http://localhost:")
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let refused: Vec<(&str, String)> = vec![
        ("port", url.replace(&format!(":{port}/"), ":1/")),
        ("user information", url.replace("http://", "http://me:pw@")),
        ("fragment", format!("{url}#fragment")),
        ("no code", url.replace(&format!("code={CODE}%2F1&"), "")),
        ("code and error", format!("{url}&error=access_denied")),
        ("duplicate state", format!("{url}&state={state}")),
        ("line break", format!("{url}\nGET / HTTP/1.1")),
        (
            "carriage return",
            format!("{url}\r\nHost: evil.example.test"),
        ),
        ("space", format!("{url}&a=b c")),
        ("non-ASCII", format!("{url}&a=\u{e9}")),
        ("8 KiB", format!("{url}&pad={}", "x".repeat(8 * 1024))),
        (
            "far over 8 KiB",
            format!("{url}&pad={}", "x".repeat(100_000)),
        ),
    ];
    for (what, input) in &refused {
        let args = ["linear", "--harness", "claude", "--callback-stdin"];
        let (code, error) = setup.complete_bytes(&args, format!("{input}\n").as_bytes());
        assert_eq!(
            (code, error_code(&error)),
            (1, "login_callback_mismatch"),
            "{what}"
        );
    }
    assert!(setup.log("connection").is_empty(), "something was sent");
    assert_eq!(setup.check_state("claude"), "pending");
    assert_store_holds_no_code(&setup);
    // A correct callback still works afterwards.
    let (code, done) = setup.complete("claude", &url);
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
    assert_eq!(setup.log("request").len(), 1);
}

#[test]
fn proxy_variables_should_not_divert_the_callback() {
    for harness in ["claude", "codex"] {
        let setup = Setup::new(&[]);
        let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
        proxy.set_nonblocking(true).unwrap();
        let address = format!("http://127.0.0.1:{}", proxy.local_addr().unwrap().port());
        let url = callback(&setup.start(harness));
        let args = ["linear", "--harness", harness, "--callback-stdin"];
        let mut command = setup.command(&args);
        for name in [
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
        ] {
            command.env(name, &address);
        }
        let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
        writeln!(child.stdin.take().unwrap(), "{url}").unwrap();
        let (code, done) = check(&args, child.wait_with_output().unwrap());
        assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
        assert_eq!(setup.log("request").len(), 1, "{harness}");
        let seen = proxy.accept().map(|_| ()).map_err(|error| error.kind());
        assert_eq!(seen, Err(std::io::ErrorKind::WouldBlock), "{harness}");
    }
}

fn init_core_store(setup: &Setup) {
    let output = setup
        .env
        .dalo()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .arg("init")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn a_core_store_write_should_succeed_while_a_login_is_pending() {
    let setup = Setup::new(&[]);
    init_core_store(&setup);
    let url = callback(&setup.start("codex"));
    let started = Instant::now();
    common::targets::add(&setup.env, "other", "claude");
    setup
        .env
        .write_local("pol", &common::stdio("pol", "local-pol"));
    common::select_codex(&setup.env, "pol");
    let output = setup.env.dalo().args(["status"]).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let output = setup
        .env
        .dalo()
        .args(["target", "link", "generic"])
        .arg(setup.env.root().join("side"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let output = setup.env.dalo().arg("sync").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    // The writers wait about four seconds for a lock at most.
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(setup.check_state("codex"), "pending");
    let (code, done) = setup.complete("codex", &url);
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
}

/// What a core command that changes the Dalo store does.
fn write_core_store(setup: &Setup) {
    let side = setup.env.root().join("side");
    let started = Instant::now();
    for args in [
        &["target", "link", "generic", side.to_str().unwrap()][..],
        &["sync"],
    ] {
        let output = setup.env.dalo().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_core_store_write_should_not_wait_for_a_login_command() {
    // While a start waits for the URL.
    let setup = Setup::new(&["no-url"]);
    init_core_store(&setup);
    let start = ["linear", "--harness", "codex"];
    let running = setup.command(&start).spawn().unwrap();
    wait_until("the harness runs", || !setup.log("start").is_empty());
    write_core_store(&setup);
    let (code, _) = setup.run(&["linear", "--harness", "codex", "--cancel"]);
    assert_eq!(code, 0);
    let (code, error) = check(&start, running.wait_with_output().unwrap());
    assert_eq!((code, error_code(&error)), (1, "login_not_pending"));
    setup.assert_nothing_runs();

    // While a completion waits for stdin.
    let setup = Setup::new(&[]);
    init_core_store(&setup);
    let url = callback(&setup.start("codex"));
    let args = ["linear", "--harness", "codex", "--callback-stdin"];
    let mut waiting = setup.command(&args).stdin(Stdio::piped()).spawn().unwrap();
    thread::sleep(Duration::from_millis(500));
    write_core_store(&setup);
    assert!(waiting.try_wait().unwrap().is_none(), "it still waits");
    writeln!(waiting.stdin.take().unwrap(), "{url}").unwrap();
    let (code, done) = check(&args, waiting.wait_with_output().unwrap());
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")));
}

#[test]
fn a_start_that_waited_for_the_store_should_check_again() {
    type Change = fn(&Setup);
    let args = ["linear", "--harness", "claude", "--target", "work"];
    // What happens while the start waits for the store lock.
    let changes: [(Change, &str); 3] = [
        (
            |setup| {
                // Gone at once, as a purge leaves it.
                let store = setup.env.default_store();
                fs::rename(&store, setup.env.root().join("purged")).unwrap();
            },
            "store_not_initialized",
        ),
        (
            |setup| {
                let config = setup.env.default_store().join("config.toml");
                fs::write(config, "schema_version = 2\n").unwrap();
            },
            "target_context_changed",
        ),
        (
            |setup| {
                let entry = setup.env.root().join("work/.claude.json");
                fs::write(entry, "{}").unwrap();
            },
            "login_entry_not_found",
        ),
    ];
    for (change, reason) in changes {
        let setup = Setup::new(&[]);
        let root = common::targets::add(&setup.env, "work", "claude");
        fs::copy(setup.env.claude_config(), root.join(".claude.json")).unwrap();
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .open(setup.env.default_store().join(".lock"))
            .unwrap();
        lock.lock().unwrap();
        let mut waiting = setup.command(&args).spawn().unwrap();
        // Nothing shows from outside that the start has reached the lock. It
        // tries for almost four seconds, so this is half of that to get there.
        thread::sleep(Duration::from_secs(2));
        assert!(waiting.try_wait().unwrap().is_none(), "it waits");
        change(&setup);
        drop(lock);
        let (code, error) = check(&args, waiting.wait_with_output().unwrap());
        assert_ne!(code, 0);
        assert_eq!(error_code(&error), reason);
        assert!(!setup.logins().exists());
        assert!(setup.log("start").is_empty());
        if reason == "store_not_initialized" {
            assert!(!setup.env.default_store().exists(), "nothing came back");
        }
    }
}

#[test]
fn a_start_and_a_purge_at_once_should_leave_no_login_behind() {
    for delay in [0, 20, 60] {
        let setup = Setup::new(&[]);
        let args = ["linear", "--harness", "claude"];
        let start = setup.command(&args).spawn().unwrap();
        thread::sleep(Duration::from_millis(delay));
        let (code, report, _) = setup.env.json(&["uninstall", "--apply", "--purge"]);
        assert_eq!(code, 0, "{report:#}");
        check(&args, start.wait_with_output().unwrap());
        assert!(!setup.logins().exists());
        let pids = setup.processes();
        wait_until("every process has ended", || {
            !pids.iter().any(|pid| runs(*pid))
        });
    }
}

#[test]
fn a_denied_sign_in_should_fail_the_login() {
    for harness in ["claude", "codex"] {
        let setup = Setup::new(&[]);
        let url = callback(&setup.start(harness));
        let url = url.replace(&format!("code={CODE}%2F1"), "error=access_denied");
        let (code, report) = setup.complete(harness, &url);
        assert_eq!(
            (code, &report["state"]),
            (4, &json!("failed")),
            "{report:#}"
        );
        assert_eq!(report["problems"][0]["reason"], "login_failed");
        assert_eq!(setup.log("request").len(), 1);
        assert_store_is_clean(&setup);
        setup.assert_nothing_runs();
    }
}

/// The command lines of every process that holds `needle`.
#[cfg(target_os = "linux")]
fn command_lines_with(needle: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let name = entry.file_name();
        if !name
            .to_string_lossy()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
        {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if bytes
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
        {
            found.push(String::from_utf8_lossy(&bytes).replace('\0', " "));
        }
    }
    found
}

#[cfg(target_os = "linux")]
#[test]
fn the_authorization_code_should_be_in_no_process_argument() {
    use std::sync::atomic::{AtomicBool, Ordering};

    // The harness takes the callback and never answers, so every process of
    // the login is alive while the code is in the system.
    let setup = Setup::new(&["hang"]).limits("result=1500");
    let url = callback(&setup.start("claude"));
    let stop = AtomicBool::new(false);
    let seen = Mutex::new(Vec::new());
    let (code, report) = thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                seen.lock().unwrap().extend(command_lines_with(CODE));
                thread::sleep(Duration::from_millis(2));
            }
        });
        let result = setup.complete("claude", &url);
        stop.store(true, Ordering::Relaxed);
        result
    });
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("pending")),
        "{report:#}"
    );
    assert_eq!(setup.log("request").len(), 1, "the callback was delivered");
    assert_eq!(seen.into_inner().unwrap(), Vec::<String>::new());
    // The scan sees the processes of the login.
    for pid in setup.processes() {
        let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap();
        assert!(!line.is_empty(), "{pid}");
    }
    assert_eq!(command_lines_with(CODE), Vec::<String>::new());
    assert_store_holds_no_code(&setup);
    let (code, _) = setup.run(&["linear", "--harness", "claude", "--cancel"]);
    assert_eq!(code, 0);
    setup.assert_nothing_runs();
}

#[test]
fn a_wrapped_harness_should_leave_no_process_behind_however_the_login_ends() {
    let wrapped = ["wrapper", "linger"];
    // Success.
    let setup = Setup::new(&wrapped);
    let (code, done) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
    assert!(setup.processes().len() >= 3, "{:?}", setup.processes());
    setup.assert_nothing_runs();

    // Failure after the callback.
    let setup = Setup::new(&["wrapper", "linger", "fail-after-callback"]);
    let (code, done) = setup.complete("claude", &callback(&setup.start("claude")));
    assert_eq!((code, &done["state"]), (4, &json!("failed")), "{done:#}");
    setup.assert_nothing_runs();

    // Failure before the URL.
    let setup = Setup::new(&["wrapper", "linger", "fail"]);
    let (code, report) = setup.run(&["linear", "--harness", "codex"]);
    assert_eq!(
        (code, &report["state"]),
        (4, &json!("failed")),
        "{report:#}"
    );
    assert!(setup.processes().len() >= 3, "{:?}", setup.processes());
    setup.assert_nothing_runs();

    // Expiry.
    let setup = Setup::new(&wrapped).limits("safety=10000");
    setup.start("codex");
    wait_until("the login expires", || {
        setup.check_state("codex") == "expired"
    });
    assert!(setup.processes().len() >= 3, "{:?}", setup.processes());
    setup.assert_nothing_runs();

    // Purge.
    let setup = Setup::new(&wrapped);
    setup.start("claude");
    assert!(setup.processes().len() >= 3, "{:?}", setup.processes());
    let (code, report, _) = setup.env.json(&["uninstall", "--apply", "--purge"]);
    assert_eq!(code, 0, "{report:#}");
    setup.assert_nothing_runs();
}

/// Entries of a harness file that are not Dalo's, so their names are
/// untrusted.
fn write_entries(setup: &Setup, names: &[&str]) {
    let mut claude = serde_json::Map::new();
    let mut codex = String::new();
    for name in names {
        claude.insert(
            (*name).to_owned(),
            json!({"type": "http", "url": "https://mcp.example.test"}),
        );
        codex.push_str(&format!(
            "[mcp_servers.{}]\nurl = \"https://mcp.example.test\"\n\n",
            serde_json::to_string(name).unwrap()
        ));
    }
    fs::write(
        setup.env.claude_config(),
        json!({"mcpServers": claude}).to_string(),
    )
    .unwrap();
    fs::write(setup.env.codex_config(), codex).unwrap();
}

#[test]
fn names_of_unmanaged_entries_should_not_leave_logins_or_act_as_flags() {
    let names = ["a/b", "..", "-dash", "--help", "../../escape", "-"];
    for harness in ["claude", "codex"] {
        for name in names {
            let setup = Setup::new(&[]);
            write_entries(&setup, &names);
            let top = |setup: &Setup| {
                let mut names: Vec<_> = fs::read_dir(setup.env.root())
                    .unwrap()
                    .map(|entry| entry.unwrap().file_name())
                    .filter(|name| !name.to_string_lossy().ends_with(".log"))
                    .collect();
                names.sort();
                names
            };
            let before = top(&setup);
            // A name behind `--` can never be read as a flag.
            let start = ["--harness", harness, "--", name];
            let (code, report) = setup.run(&start);
            assert_eq!((code, &report["state"]), (0, &json!("pending")), "{name}");
            assert_eq!(report["server"], name);
            let [fake] = setup.log("start").try_into().expect("one start");
            let args: Vec<_> = fake["args"].as_array().unwrap().iter().collect();
            assert_eq!(
                args[..],
                [
                    &json!("mcp"),
                    &json!("login"),
                    &json!("--no-browser"),
                    &json!("--"),
                    &json!(name)
                ],
                "{harness}"
            );
            // Everything of the login is in `logins/`, under hashed names.
            assert_eq!(top(&setup), before);
            let files: Vec<_> = fs::read_dir(setup.logins())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect();
            assert!(!files.is_empty());
            for file in files {
                let stem = file.file_stem().unwrap().to_str().unwrap();
                assert!(
                    stem.len() == 64 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()),
                    "{}",
                    file.display()
                );
            }
            assert!(!setup.env.root().join("escape").exists());
            assert!(!setup.env.default_store().join("logins/b").exists());

            let url = callback(&report);
            let complete = ["--harness", harness, "--callback-stdin", "--", name];
            let (code, done) = setup.complete_bytes(&complete, format!("{url}\n").as_bytes());
            assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{name}");
            let cancel = ["--harness", harness, "--cancel", "--", name];
            let (code, error) = setup.run(&cancel);
            assert_eq!((code, error_code(&error)), (1, "login_not_pending"));
            setup.assert_nothing_runs();
        }
    }
}

#[test]
fn a_flag_like_name_should_come_back_behind_the_double_dash_in_the_next_command() {
    let setup = Setup::new(&[]);
    write_entries(&setup, &["-dash"]);
    let (code, report) = setup.run(&["--harness", "claude", "--", "-dash"]);
    assert_eq!(code, 0, "{report:#}");
    assert_eq!(
        report["next_command"],
        "dalo mcp login --provider claude --callback-stdin -- -dash"
    );
    setup.run(&["--harness", "claude", "--cancel", "--", "-dash"]);
}

#[test]
fn a_quoted_flag_like_name_should_give_a_next_command_that_runs_in_a_shell() {
    let setup = Setup::new(&[]);
    write_entries(&setup, &["-x y"]);
    let (code, report) = setup.run(&["--harness", "claude", "--", "-x y"]);
    assert_eq!(code, 0, "{report:#}");
    let next = report["next_command"].as_str().unwrap();
    assert_eq!(
        next,
        "dalo mcp login --provider claude --callback-stdin -- '-x y'"
    );

    let dalo = setup.command(&[]);
    let mut shell = Command::new("/bin/sh");
    shell.env_clear();
    for (name, value) in dalo.get_envs() {
        shell.env(name, value.unwrap());
    }
    let mut child = shell
        .arg("-c")
        .arg(format!("dalo() {{ \"$0\" \"$@\"; }}\n{next}"))
        .arg(dalo.get_program())
        .current_dir(setup.env.work())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command may end without reading, so the pipe may be closed.
    let _ = writeln!(child.stdin.take().unwrap(), "{}", callback(&report));
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("logged in"), "{stdout}");
}

#[test]
fn a_name_with_control_characters_should_start_nothing() {
    let setup = Setup::new(&[]);
    let name = "bad\nname";
    write_entries(&setup, &[name, "bad\u{1b}[2Jname"]);
    for harness in ["claude", "codex"] {
        for action in [&[][..], &["--check"]] {
            for name in [name, "bad\u{1b}[2Jname"] {
                let mut args = vec!["--harness", harness];
                args.extend(action);
                args.extend(["--", name]);
                let (code, error) = setup.run(&args);
                assert_eq!(
                    (code, error_code(&error)),
                    (1, "login_unsupported"),
                    "{args:?}"
                );
            }
        }
    }
    assert!(setup.log("start").is_empty());
    assert!(!setup.logins().exists());
}

#[path = "login_verify.rs"]
mod verify;
