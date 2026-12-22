//! What `dalo mcp login` reports about the connection after a login, how it
//! waits for the end of a login, and that nothing but `login` starts one.
//!
//! The fake harnesses log every call, so a test can tell that the harness was
//! asked about the connection, or that it was not.

use super::*;

const HTTP: &str =
    "name = \"linear\"\n[transport]\ntype = \"http\"\nurl = \"https://mcp.example.test\"\n";
const NEEDS_LOGIN: &str = "the harness reports that the server still needs a login";
const UNKNOWN: &str = "the login state could not be determined";
const NOT_APPLICABLE: &str = "Dalo cannot read a login state for this entry";

/// Makes `linear` an entry that Dalo manages in both harnesses.
fn managed(setup: &Setup) {
    fs::write(setup.env.claude_config(), "{}").unwrap();
    fs::write(setup.env.codex_config(), "").unwrap();
    setup.env.write_local("linear", HTTP);
    let (code, value, err) = setup.env.json(&[
        "select",
        "linear",
        "--harness",
        "claude",
        "--harness",
        "codex",
    ]);
    assert_eq!(code, 0, "{value:#}{err}");
    let (code, value, err) = setup.env.json(&["sync"]);
    assert_eq!(code, 0, "{value:#}{err}");
}

/// What `claude mcp get` prints: `connected`, `needs-authentication` or
/// `unrecognized`.
fn claude_prints(setup: &Setup, output: &str) {
    setup.env.claude_mode(&[&format!("status get * {output}")]);
}

/// The `auth_status` of `codex mcp list --json`.
fn codex_reports(setup: &Setup, status: &str) {
    fs::write(setup.env.root().join("fake-codex-auth"), status).unwrap();
}

/// How often the fake of `harness` ran `subcommand`.
fn calls(setup: &Setup, harness: &str, subcommand: &str) -> usize {
    let lines = match harness {
        "claude" => setup
            .env
            .claude_calls()
            .into_iter()
            .map(|call| call["args"].clone())
            .collect(),
        _ => fs::read_to_string(setup.env.root().join("fake-codex.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["args"].clone())
            .collect::<Vec<_>>(),
    };
    lines
        .iter()
        .filter(|args| args[1] == subcommand && args[0] == "mcp")
        .count()
}

/// How often a harness was asked about a connection.
fn probes(setup: &Setup) -> usize {
    calls(setup, "claude", "get") + calls(setup, "codex", "list")
}

/// How often a harness was asked to log in.
fn logins(setup: &Setup) -> usize {
    calls(setup, "claude", "login") + calls(setup, "codex", "login")
}

fn warnings(report: &Value) -> Vec<String> {
    report["problems"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|problem| problem["code"] == "warning")
        .map(|problem| problem["message"].as_str().unwrap().to_owned())
        .collect()
}

/// `dalo mcp login <args>` in text mode: exit code, stdout and stderr.
fn text(setup: &Setup, args: &[&str]) -> (i32, String, String) {
    let output = setup
        .env
        .cmd()
        .env(LIMITS, &setup.limits)
        .arg("login")
        .args(args)
        .output()
        .unwrap();
    (
        output.status.code().unwrap(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// What a login that succeeded looks like in the report.
fn verified(state: &str, check: &str, detail: Value) -> Value {
    json!({"state": state, "check": check, "detail": detail})
}

/// Starts a login and signs in with the pasted callback.
fn log_in(setup: &Setup, harness: &str) -> (i32, Value) {
    let report = setup.start(harness);
    setup.complete(harness, &callback(&report))
}

/// A login that a browser on the same machine completed, so Dalo has not
/// looked at it yet. Returns the callback address.
fn signed_in_by_browser(setup: &Setup, harness: &str) -> String {
    let url = callback(&setup.start(harness));
    browse(&url);
    wait_until("the login is recorded", || {
        setup.record()["state"] == "logged_in"
    });
    url
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn a_fresh_login_should_report_a_verified_connection() {
    for entry_is_managed in [false, true] {
        for (harness, state, check) in [
            ("claude", "connected", "claude mcp get"),
            ("codex", "authenticated", "codex mcp list"),
        ] {
            let setup = Setup::new(&[]);
            if entry_is_managed {
                managed(&setup);
            }
            claude_prints(&setup, "connected");
            codex_reports(&setup, "o_auth");
            let expected = verified(state, check, Value::Null);
            let label = format!("{harness}, managed: {entry_is_managed}");

            let (code, done) = log_in(&setup, harness);
            assert_eq!(code, 0, "{label}: {done:#}");
            assert_eq!(done["state"], "logged_in", "{label}");
            assert_eq!(done["verification"], expected, "{label}");
            assert!(warnings(&done).is_empty(), "{label}: {done:#}");
            assert_eq!(probes(&setup), 1, "{label}");

            let (code, again) = setup.run(&["linear", "--harness", harness, "--check"]);
            assert_eq!(code, 0, "{label}");
            assert_eq!(again["verification"], expected, "{label}");
            assert_eq!(probes(&setup), 2, "{label}");

            let (_, shown, _) = text(&setup, &["linear", "--harness", harness, "--check"]);
            assert!(
                shown.contains(&format!("  verified: {state} ({check})\n")),
                "{label}: {shown}"
            );
        }
    }
}

#[test]
fn a_login_that_a_browser_completed_should_be_verified_too() {
    let setup = Setup::new(&[]);
    claude_prints(&setup, "connected");
    let url = signed_in_by_browser(&setup, "claude");
    assert_eq!(probes(&setup), 0, "the browser needs no check by Dalo");
    // Pasting the address afterwards reports the same fresh success.
    let (code, done) = setup.complete("claude", &url);
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")));
    assert_eq!(
        done["verification"],
        verified("connected", "claude mcp get", Value::Null)
    );
    assert_eq!(probes(&setup), 1);
}

#[test]
fn an_answer_that_cannot_be_read_should_be_reported_as_unknown_with_a_warning() {
    for (harness, check, answer) in [
        ("claude", "claude mcp get", "unrecognized"),
        ("codex", "codex mcp list", "something_new"),
        ("codex", "codex mcp list", "garbage"),
    ] {
        let setup = Setup::new(&[]);
        claude_prints(&setup, answer);
        codex_reports(&setup, answer);
        let (code, done) = log_in(&setup, harness);
        let label = format!("{harness}: {answer}");
        assert_eq!(code, 0, "{label}: {done:#}");
        assert_eq!(done["state"], "logged_in", "{label}");
        assert_eq!(
            done["verification"],
            verified("unknown", check, json!(UNKNOWN)),
            "{label}"
        );
        let warnings = warnings(&done);
        assert_eq!(warnings.len(), 1, "{label}: {done:#}");
        assert!(warnings[0].contains("not verified"), "{label}");
        assert!(warnings[0].contains(UNKNOWN), "{label}");
        assert_eq!(probes(&setup), 1, "{label}");
    }
}

#[test]
fn an_entry_that_has_no_readable_login_state_should_not_be_asked_or_followed_up() {
    // A static header other than `Authorization` leaves a Claude Code entry
    // without a login state Dalo could read, and Codex says so for a bearer
    // token.
    for (harness, check) in [("claude", "claude mcp get"), ("codex", "codex mcp list")] {
        let setup = Setup::new(&[]);
        fs::write(
            setup.env.claude_config(),
            r#"{"mcpServers":{"linear":{"type":"http","url":"https://mcp.example.test","headers":{"X-Org":"a"}}}}"#,
        )
        .unwrap();
        codex_reports(&setup, "bearer_token");
        claude_prints(&setup, "connected");
        let (code, done) = log_in(&setup, harness);
        assert_eq!(code, 0, "{harness}: {done:#}");
        assert_eq!(done["state"], "logged_in", "{harness}");
        assert_eq!(
            done["verification"],
            verified("unknown", check, json!(NOT_APPLICABLE)),
            "{harness}"
        );
        let warnings = warnings(&done);
        assert_eq!(warnings.len(), 1, "{harness}: {done:#}");
        assert!(warnings[0].contains(NOT_APPLICABLE), "{harness}");
        for follow_up in ["run `", "doctor", "mcp get", "mcp list"] {
            assert!(
                !warnings[0].contains(follow_up),
                "{harness}: {}",
                warnings[0]
            );
        }
        if harness == "claude" {
            assert_eq!(probes(&setup), 0, "no call for such an entry");
        }
    }
}

#[test]
fn a_login_that_is_still_needed_should_point_to_the_check_that_fits_the_entry() {
    for entry_is_managed in [false, true] {
        for (harness, check, own) in [
            ("claude", "claude mcp get", "claude mcp get -- linear"),
            ("codex", "codex mcp list", "codex mcp list"),
        ] {
            let setup = Setup::new(&[]);
            if entry_is_managed {
                managed(&setup);
            }
            claude_prints(&setup, "needs-authentication");
            codex_reports(&setup, "not_logged_in");
            let label = format!("{harness}, managed: {entry_is_managed}");
            let (code, done) = log_in(&setup, harness);
            assert_eq!(code, 0, "{label}: {done:#}");
            assert_eq!(done["state"], "logged_in", "{label}");
            assert_eq!(
                done["verification"],
                verified("needs_login", check, json!(NEEDS_LOGIN)),
                "{label}"
            );
            let warnings = warnings(&done);
            assert_eq!(warnings.len(), 1, "{label}: {done:#}");
            let doctor = format!("dalo mcp doctor --auth --target default-{harness}");
            if entry_is_managed {
                assert!(warnings[0].contains(&doctor), "{label}: {}", warnings[0]);
                assert!(!warnings[0].contains(own), "{label}: {}", warnings[0]);
            } else {
                assert!(warnings[0].contains(own), "{label}: {}", warnings[0]);
                assert!(!warnings[0].contains("doctor"), "{label}: {}", warnings[0]);
            }

            let (code, shown, warned) = text(&setup, &["linear", "--harness", harness, "--check"]);
            assert_eq!(code, 0, "{label}");
            assert!(
                shown.contains(&format!(
                    "  verified: needs_login ({check}): {NEEDS_LOGIN}\n"
                )),
                "{label}: {shown}"
            );
            assert!(warned.contains("not verified"), "{label}: {warned}");
        }
    }
}

#[test]
fn a_flag_like_name_should_be_verified_as_a_name() {
    for (name, quoted) in [("-dash", "-dash"), ("-x y", "'-x y'")] {
        let setup = Setup::new(&[]);
        write_entries(&setup, &[name]);
        claude_prints(&setup, "connected");
        let (code, report) = setup.run(&["--harness", "claude", "--", name]);
        assert_eq!(code, 0, "{report:#}");
        let (code, done) = setup.complete_bytes(
            &["--harness", "claude", "--callback-stdin", "--", name],
            format!("{}\n", callback(&report)).as_bytes(),
        );
        assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{name}");
        assert_eq!(
            done["verification"],
            verified("connected", "claude mcp get", Value::Null),
            "{name}"
        );
        assert!(warnings(&done).is_empty(), "{done:#}");

        claude_prints(&setup, "needs-authentication");
        let (code, again) = setup.run(&["--harness", "claude", "--check", "--", name]);
        assert_eq!(code, 0, "{again:#}");
        assert_eq!(
            again["verification"],
            verified("needs_login", "claude mcp get", json!(NEEDS_LOGIN)),
            "{name}"
        );
        let warnings = warnings(&again);
        assert!(
            warnings[0].contains(&format!("claude mcp get -- {quoted}` in a terminal")),
            "{warnings:?}"
        );
    }
}

#[test]
fn a_report_that_is_no_fresh_success_should_hold_no_verification_and_ask_nothing() {
    // Every answer of a fake would show up in the log, and `connected` would
    // show up in the report.
    let new = |directives: &[&str], limits: &str| {
        let setup = Setup::new(directives).limits(limits);
        claude_prints(&setup, "connected");
        setup
    };
    let check = ["linear", "--harness", "claude", "--check"];
    let null = |report: &Value, state: &str| {
        assert_eq!(report["state"], state, "{report:#}");
        assert_eq!(report["verification"], Value::Null, "{report:#}");
    };

    // None, pending.
    let setup = new(&[], "");
    let (code, none) = setup.run(&check);
    assert_eq!(code, 0);
    null(&none, "none");
    null(&setup.start("claude"), "pending");
    null(&setup.run(&check).1, "pending");
    assert_eq!(probes(&setup), 0);

    // Failed: after the callback, and without a URL.
    let setup = new(&["fail-after-callback"], "");
    let (code, failed) = log_in(&setup, "claude");
    assert_eq!(code, 4, "{failed:#}");
    null(&failed, "failed");
    null(&setup.run(&check).1, "failed");
    assert_eq!(probes(&setup), 0);
    let setup = new(&["fail"], "");
    let (code, failed) = setup.run(&["linear", "--harness", "claude"]);
    assert_eq!(code, 4, "{failed:#}");
    null(&failed, "failed");
    assert_eq!(probes(&setup), 0);

    // Expired.
    let setup = new(&["give-up 2000"], "expiry=2000");
    setup.start("claude");
    wait_until("the login expires", || {
        setup.check_state("claude") == "expired"
    });
    null(&setup.run(&check).1, "expired");
    assert_eq!(probes(&setup), 0);
}

#[test]
fn a_check_after_the_login_window_should_ask_nothing() {
    let setup = Setup::new(&[]).limits("expiry=3000");
    claude_prints(&setup, "connected");
    signed_in_by_browser(&setup, "claude");
    let expires_at = setup.record()["expires_at"].as_u64().unwrap();
    wait_until("the login window closes", || now() >= expires_at);
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--check"]);
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("logged_in")),
        "{report:#}"
    );
    assert_eq!(report["verification"], Value::Null);
    assert!(warnings(&report).is_empty(), "{report:#}");
    let (code, shown, _) = text(&setup, &["linear", "--harness", "claude", "--check"]);
    assert_eq!(code, 0);
    assert!(
        shown.contains("  not verified: the login window has closed\n"),
        "{shown}"
    );
    assert!(!shown.contains("  verified:"), "{shown}");
    assert_eq!(probes(&setup), 0);
}

#[test]
fn a_success_after_the_login_window_should_not_be_verified() {
    // The callback arrives in time, and the harness ends well after the
    // window closed.
    let setup = Setup::new(&["delay-exit 11000"]).limits("expiry=10000");
    claude_prints(&setup, "connected");
    let report = setup.start("claude");
    let (code, done) = setup.complete("claude", &callback(&report));
    assert_eq!((code, &done["state"]), (0, &json!("logged_in")), "{done:#}");
    assert!(now() >= setup.record()["expires_at"].as_u64().unwrap());
    assert_eq!(done["verification"], Value::Null, "{done:#}");
    assert!(warnings(&done).is_empty(), "{done:#}");
    assert_eq!(probes(&setup), 0);
}

#[test]
fn a_dry_run_should_ask_nothing_except_for_a_check() {
    let setup = Setup::new(&[]);
    claude_prints(&setup, "connected");
    let url = signed_in_by_browser(&setup, "claude");

    let (code, report) = setup.run(&["linear", "--harness", "claude", "--dry-run"]);
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("logged_in")),
        "{report:#}"
    );
    assert_eq!(report["verification"], Value::Null);
    let args = [
        "linear",
        "--harness",
        "claude",
        "--dry-run",
        "--callback-stdin",
    ];
    let (code, report) = setup.complete_bytes(&args, format!("{url}\n").as_bytes());
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("logged_in")),
        "{report:#}"
    );
    assert_eq!(report["verification"], Value::Null);
    assert_eq!(probes(&setup), 0);
    assert!(setup.log("start").len() == 1, "no new login");

    // A check is read-only and ignores `--dry-run`.
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--check", "--dry-run"]);
    assert_eq!(code, 0, "{report:#}");
    assert_eq!(
        report["verification"],
        verified("connected", "claude mcp get", Value::Null)
    );
    assert_eq!(probes(&setup), 1);
}

#[test]
fn a_harness_that_ends_during_the_url_grace_should_decide_the_outcome() {
    for harness in ["claude", "codex"] {
        let start = ["linear", "--harness", harness];
        // A failure within the grace: no link for a login that never waited.
        let setup = Setup::new(&["give-up 100"]).limits("url_grace=3000");
        let (code, report) = setup.run(&start);
        assert_eq!(code, 4, "{harness}: {report:#}");
        assert_eq!(report["state"], "failed", "{harness}");
        assert_eq!(report["authorization_url"], Value::Null, "{harness}");
        assert_eq!(setup.check_state(harness), "failed", "{harness}");
        setup.assert_nothing_runs();

        // A success within the grace stays a success.
        let setup = Setup::new(&["succeed 100"]).limits("url_grace=3000");
        claude_prints(&setup, "connected");
        let (code, report) = setup.run(&start);
        assert_eq!(code, 0, "{harness}: {report:#}");
        assert_eq!(report["state"], "logged_in", "{harness}");
        assert_eq!(report["authorization_url"], Value::Null, "{harness}");
        assert_ne!(report["verification"], Value::Null, "{harness}");
        assert!(setup.log("request").is_empty(), "{harness}");

        // A harness that waits is pending.
        let setup = Setup::new(&[]).limits("url_grace=300");
        let report = setup.start(harness);
        assert!(report["authorization_url"].is_string(), "{harness}");

        // A success after the grace, without Dalo, is a success as well.
        let setup = Setup::new(&["succeed 2500"]).limits("url_grace=200");
        let report = setup.start(harness);
        assert!(report["authorization_url"].is_string(), "{harness}");
        wait_until("the login ends", || {
            setup.check_state(harness) == "logged_in"
        });
        assert!(setup.log("request").is_empty(), "{harness}");
        setup.assert_nothing_runs();
    }
}

#[test]
fn a_wait_should_end_as_soon_as_the_login_has() {
    let setup = Setup::new(&[]);
    claude_prints(&setup, "connected");
    let url = callback(&setup.start("claude"));
    let args = ["linear", "--harness", "claude", "--check", "--wait", "10"];
    let started = Instant::now();
    let waiting = setup.command(&args).spawn().unwrap();
    thread::sleep(Duration::from_millis(300));
    browse(&url);
    let (code, report) = check(&args, waiting.wait_with_output().unwrap());
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("logged_in")),
        "{report:#}"
    );
    assert_eq!(
        report["verification"],
        verified("connected", "claude mcp get", Value::Null)
    );
    // Well before the limit of 10 seconds.
    assert!(started.elapsed() < Duration::from_secs(8));
}

#[test]
fn a_wait_should_report_a_login_that_stays_pending_after_the_limit() {
    let setup = Setup::new(&[]);
    // Nothing to wait for.
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--check", "--wait", "5"]);
    assert_eq!((code, &report["state"]), (0, &json!("none")), "{report:#}");

    setup.start("claude");
    let started = Instant::now();
    let (code, report) = setup.run(&["linear", "--harness", "claude", "--check", "--wait", "1"]);
    let waited = started.elapsed();
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("pending")),
        "{report:#}"
    );
    assert_eq!(report["verification"], Value::Null);
    assert!(
        report["next_command"].as_str().unwrap().contains("--check"),
        "{report:#}"
    );
    assert!(waited >= Duration::from_millis(900), "{waited:?}");
    assert!(waited < Duration::from_secs(15), "{waited:?}");
    assert_eq!(probes(&setup), 0);
    let (code, _) = setup.run(&["linear", "--harness", "claude", "--cancel"]);
    assert_eq!(code, 0);
    setup.assert_nothing_runs();
}

#[test]
fn a_wait_should_need_a_check_and_stay_within_its_range() {
    let setup = Setup::new(&[]);
    for args in [
        &["linear", "--harness", "claude", "--wait", "5"][..],
        &["linear", "--harness", "claude", "--check", "--wait", "0"],
        &["linear", "--harness", "claude", "--check", "--wait", "301"],
        &["linear", "--harness", "claude", "--check", "--wait", "x"],
    ] {
        let output = setup.command(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(!setup.logins().exists(), "{args:?}: nothing was written");
    }
    // The ends of the range are valid.
    for seconds in ["1", "300"] {
        let (code, report) = setup.run(&[
            "linear",
            "--harness",
            "claude",
            "--check",
            "--wait",
            seconds,
        ]);
        assert_eq!((code, &report["state"]), (0, &json!("none")), "{seconds}");
    }
}

#[test]
fn a_wait_should_be_refused_next_to_every_other_action() {
    let setup = Setup::new(&[]);
    let mut accepted = Vec::new();
    for other in ["--cancel", "--callback-stdin", "--dry-run"] {
        let args = ["linear", "--harness", "claude", other, "--wait", "5"];
        let output = setup.command(&args).output().unwrap();
        if output.status.code() != Some(2) {
            accepted.push(format!("{other}: {:?}", output.status.code()));
        }
        assert!(!setup.logins().exists(), "{args:?}: nothing was written");
    }
    assert!(accepted.is_empty(), "not a usage error: {accepted:?}");
}

#[test]
fn a_wait_should_not_hold_the_dalo_store_and_should_end_with_the_cancelled_login() {
    let setup = Setup::new(&[]);
    init_core_store(&setup);
    setup.start("claude");
    let args = ["linear", "--harness", "claude", "--check", "--wait", "60"];
    let started = Instant::now();
    let mut waiting = setup.command(&args).spawn().unwrap();
    // Nothing shows from outside that the wait has begun.
    thread::sleep(Duration::from_secs(1));
    assert!(waiting.try_wait().unwrap().is_none(), "it waits");
    // Writers wait about four seconds for an exclusive lock at most.
    write_core_store(&setup);
    assert!(waiting.try_wait().unwrap().is_none(), "it still waits");

    let (code, report) = setup.run(&["linear", "--harness", "claude", "--cancel"]);
    assert_eq!(
        (code, &report["state"]),
        (0, &json!("cancelled")),
        "{report:#}"
    );
    let (code, report) = check(&args, waiting.wait_with_output().unwrap());
    assert_eq!((code, &report["state"]), (0, &json!("none")), "{report:#}");
    assert_eq!(report["verification"], Value::Null);
    assert_eq!(
        report["next_command"],
        "dalo mcp login linear --provider claude"
    );
    assert!(started.elapsed() < Duration::from_secs(45));
    setup.assert_nothing_runs();
}

#[test]
fn nothing_but_a_login_should_start_a_login() {
    let setup = Setup::new(&[]);
    // `linear` is managed, `foreign` is not, and `pol` is only offered.
    managed(&setup);
    let mut claude: Value =
        serde_json::from_str(&fs::read_to_string(setup.env.claude_config()).unwrap()).unwrap();
    claude["mcpServers"]["foreign"] = json!({"type": "http", "url": "https://other.example.test"});
    fs::write(setup.env.claude_config(), claude.to_string()).unwrap();
    let mut codex = fs::read_to_string(setup.env.codex_config()).unwrap();
    codex.push_str("\n[mcp_servers.foreign]\nurl = \"https://other.example.test\"\n");
    fs::write(setup.env.codex_config(), codex).unwrap();
    setup
        .env
        .write_local("pol", &common::stdio("pol", "local-pol"));
    claude_prints(&setup, "needs-authentication");
    codex_reports(&setup, "not_logged_in");

    let env = &setup.env;
    let run = |args: &[&str]| {
        let (code, value, err) = env.json(args);
        assert!(code <= 1, "{args:?}: {code} {value:#}{err}");
        value
    };
    run(&["status", "--auth"]);
    run(&["doctor", "--auth"]);
    run(&["sync"]);
    run(&["inventory"]);
    run(&["select", "pol", "--harness", "codex"]);
    run(&["approve", "pol"]);
    run(&["sync"]);
    for origin in ["claude:user:foreign", "codex:user:foreign"] {
        let preview = run(&["adopt", origin]);
        let hash = preview["servers"][0]["entries"][0]["display_hash"]
            .as_str()
            .unwrap_or_else(|| panic!("{origin}: {preview:#}"))
            .to_owned();
        run(&[
            "adopt",
            origin,
            "--apply",
            &format!("--expect={origin}={hash}"),
        ]);
    }

    // The logs work: the fakes were asked about connections.
    assert!(
        calls(&setup, "claude", "get") > 0,
        "{:?}",
        env.claude_calls()
    );
    assert!(calls(&setup, "codex", "list") > 0);
    assert_eq!(logins(&setup), 0);
    assert!(setup.log("start").is_empty(), "no harness login ran");
    assert!(!setup.logins().exists());

    // The same fakes do log a login that is asked for.
    setup.start("claude");
    assert_eq!(calls(&setup, "claude", "login"), 1);
    let (code, _) = setup.run(&["linear", "--harness", "claude", "--cancel"]);
    assert_eq!(code, 0);
}
