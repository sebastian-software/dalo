//! Offline lifecycle coverage for Dalo's delegated `app-tracking` 0.11 integration.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

mod common;

struct Fixture {
    root: tempfile::TempDir,
    state: PathBuf,
    store: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        let store = root.path().join("store");
        Self { root, state, store }
    }

    fn command(&self) -> common::DaloCommand {
        let mut cmd = common::dalo_command();
        cmd.current_dir(self.root.path())
            .env("XDG_STATE_HOME", &self.state)
            .env("DALO_STORE", &self.store)
            .env("DALO_OFFLINE", "1")
            .env_remove("DALO_TELEMETRY")
            .env_remove("CI")
            .env_remove("CONTINUOUS_INTEGRATION")
            .env_remove("GITHUB_ACTIONS")
            .env_remove("GITLAB_CI")
            .env_remove("BUILDKITE")
            .env_remove("CIRCLECI")
            .env_remove("JENKINS_URL")
            .env_remove("TF_BUILD");
        cmd
    }

    fn reporting_json(&self, args: &[&str]) -> Value {
        let mut full = vec!["--json", "telemetry"];
        full.extend_from_slice(args);
        json(self.command().args(full))
    }

    fn installation(&self) -> Value {
        let service = fs::read_dir(self.state.join("dalo/app-tracking"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let state: Value =
            serde_json::from_slice(&fs::read(service.join("dalo/events-v1/state.json")).unwrap())
                .unwrap();
        state["identity"].clone()
    }
}

fn json(cmd: &mut assert_cmd::Command) -> Value {
    let result = cmd.assert().success().stderr("");
    serde_json::from_slice(&result.get_output().stdout).unwrap()
}

fn git(f: &Fixture, dir: &Path, args: &[&str]) {
    let isolated = f.command();
    let mut command = std::process::Command::new("git");
    isolated.test_environment().apply_to(&mut command);
    assert!(
        command
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success(),
        "git {args:?} failed in {}",
        dir.display()
    );
}

#[test]
fn no_consent_never_creates_usage_state_and_offline_opt_in_can_be_withdrawn() {
    let f = Fixture::new();
    f.command().arg("init").assert().success();
    let initial = f.reporting_json(&["status"]);
    assert_eq!(initial["tool"], "dalo");
    assert_eq!(initial["usage"]["decision"], "undecided");
    assert_eq!(initial["service_statistics_allowed"], true);
    assert_eq!(initial["repository_device_statistics_allowed"], true);

    // Non-interactive enable without --accept fails with disclosure and creates no state.
    f.command().args(["telemetry", "enable"]).assert().failure();
    // Dry-run mutating telemetry action leaves state absent.
    let dry = json(
        f.command()
            .args(["--dry-run", "--json", "telemetry", "enable", "--accept"]),
    );
    assert_eq!(dry["dry_run"], true);
    assert!(!f.state.exists());

    // Explicit non-interactive opt-in via --accept.
    let enabled = f.reporting_json(&["enable", "--accept"]);
    assert_eq!(enabled["usage"]["decision"], "granted");
    assert_eq!(enabled["usage"]["collect_opt_in"], true);
    assert_eq!(enabled["service_statistics_allowed"], true);
    assert_eq!(enabled["repository_device_statistics_allowed"], false);

    for _ in 0..2 {
        json(f.command().args(["--json", "status"]));
    }
    f.command().args(["--dry-run", "sync"]).assert().success();
    f.command().args(["mcp", "init"]).assert().success();
    f.command()
        .args([app_tracking::client::BACKGROUND_WORKER_ARGUMENT, "invalid"])
        .assert()
        .failure()
        .stdout("")
        .stderr("");
    f.command()
        .args([app_tracking::cli::UPDATE_WORKER_ARGUMENT, "unexpected"])
        .assert()
        .failure()
        .stdout("")
        .stderr("");

    let payload = f.reporting_json(&["preview"]);
    let rows = payload["open"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let status_row = rows
        .iter()
        .find(|row| row["dimensions"]["command"] == "status")
        .expect("status row recorded");
    assert_eq!(status_row["count"], 2);
    assert!(status_row["project_id"].is_null());
    let mcp_row = rows
        .iter()
        .find(|row| row["dimensions"]["command"] == "mcp")
        .expect("mcp row recorded");
    assert_eq!(mcp_row["count"], 1);
    assert!(mcp_row["project_id"].is_null());

    // DO_NOT_TRACK=1 prunes queued local usage without breaking commands.
    assert!(
        !f.command()
            .env("DO_NOT_TRACK", "1")
            .args(["--json", "status"])
            .assert()
            .success()
            .get_output()
            .stdout
            .is_empty()
    );
    assert_eq!(
        f.reporting_json(&["preview"])["open"],
        serde_json::json!([])
    );

    // Disable stops usage reporting AND service statistics, and discards unsent data.
    json(f.command().args(["--json", "status"]));
    let disabled = f.reporting_json(&["disable"]);
    assert_eq!(disabled["usage"]["disabled"], true);
    assert_eq!(disabled["usage"]["collect_opt_in"], false);
    assert_eq!(disabled["service_statistics_allowed"], false);
    assert_eq!(disabled["repository_device_statistics_allowed"], false);
    json(f.command().args(["--json", "status"]));
    assert_eq!(
        f.reporting_json(&["preview"])["open"],
        serde_json::json!([])
    );

    // Delete marks authenticated deletion pending offline.
    let deleted = f.reporting_json(&["delete"]);
    assert_eq!(deleted["deletion_pending"], true);
    assert_eq!(
        f.reporting_json(&["status"])["usage"]["deletion_pending"],
        true
    );
    assert_eq!(
        f.reporting_json(&["preview"])["batches"],
        serde_json::json!([])
    );
}

#[test]
fn ci_requires_explicit_consent_and_state_isolated_from_personal_reporting() {
    let f = Fixture::new();
    f.reporting_json(&["enable", "--accept"]);

    let ci_state = f.root.path().join("ci");
    fs::create_dir(&ci_state).unwrap();
    fs::set_permissions(&ci_state, fs::Permissions::from_mode(0o700)).unwrap();

    let ci = || {
        let mut cmd = f.command();
        cmd.env("CI", "1")
            .env("APP_TRACKING_CI", "telemetry-v1")
            .env("DALO_TELEMETRY_CI_STATE", &ci_state);
        cmd
    };

    ci().arg("init").assert().success();
    let ci_status = json(ci().args(["--json", "telemetry", "status"]));
    assert_eq!(ci_status["ci"], true);
    assert_eq!(ci_status["usage"]["decision"], "undecided");
    assert_eq!(ci_status["usage"]["collect_opt_in"], false);
    assert_eq!(fs::read_dir(&ci_state).unwrap().count(), 0);

    // Ordinary `enable` is rejected in CI.
    ci().args(["telemetry", "enable", "--accept"])
        .assert()
        .failure();

    // Overlapping personal state is rejected by `enable-ci`.
    ci().env("DALO_TELEMETRY_CI_STATE", &f.state)
        .args(["telemetry", "enable-ci"])
        .assert()
        .failure();

    // Even when a self-hosted CI runner changes XDG_STATE_HOME and points
    // DALO_TELEMETRY_CI_STATE directly at the existing personal reporting root,
    // the SDK binds consent to the separate `ci` scope and never reuses personal consent.
    let personal_app_tracking = f.state.join("dalo/app-tracking");
    fs::set_permissions(&personal_app_tracking, fs::Permissions::from_mode(0o700)).unwrap();
    let spoofed_xdg = f.root.path().join("other-xdg");
    let spoofed_status = json(
        ci().env("XDG_STATE_HOME", &spoofed_xdg)
            .env("DALO_TELEMETRY_CI_STATE", &personal_app_tracking)
            .args(["--json", "telemetry", "status"]),
    );
    assert_eq!(spoofed_status["usage"]["decision"], "undecided");
    assert_eq!(spoofed_status["usage"]["collect_opt_in"], false);

    // Explicit `enable-ci` authorizes only the isolated CI state.
    let enabled_ci = json(ci().args(["--json", "telemetry", "enable-ci"]));
    assert_eq!(enabled_ci["usage"]["decision"], "granted");
    assert_eq!(enabled_ci["usage"]["collect_opt_in"], true);

    json(ci().args(["--json", "status"]));
    let preview = json(ci().args(["--json", "telemetry", "preview"]));
    assert_eq!(preview["open"][0]["count"], 1);
    assert_eq!(
        f.reporting_json(&["preview"])["open"],
        serde_json::json!([])
    );

    // A personal `telemetry disable` also suppresses service statistics in CI.
    f.reporting_json(&["disable"]);
    let ci_after_personal_disable = json(ci().args(["--json", "telemetry", "status"]));
    assert_eq!(
        ci_after_personal_disable["service_statistics_allowed"],
        false
    );
    assert_eq!(
        ci_after_personal_disable["repository_device_statistics_allowed"],
        false
    );
}

#[test]
fn equivalent_raw_origins_share_one_project_hash_and_respect_worktree_config() {
    let mut hashes = Vec::new();
    let mut installations = Vec::new();
    for origin in [
        "git@github.com:synthetic-org/synthetic-repo.git",
        "https://github.com/synthetic-org/synthetic-repo",
    ] {
        let f = Fixture::new();
        let project = f.root.path().join("repo");
        fs::create_dir(&project).unwrap();
        git(&f, &project, &["init", "-q"]);
        git(&f, &project, &["config", "remote.origin.url", origin]);
        git(
            &f,
            &project,
            &[
                "config",
                "url.https://mirror.invalid/.insteadOf",
                "git@github.com:",
            ],
        );
        f.reporting_json(&["enable", "--accept"]);
        json(
            f.command()
                .env_remove("DALO_STORE")
                .args(["--json", "--project"])
                .arg(&project)
                .arg("init"),
        );
        let preview = f.reporting_json(&["preview"]);
        assert!(!preview.to_string().contains("synthetic-org"));
        let installation = f.installation();
        assert!(
            !preview
                .to_string()
                .contains(installation["token"].as_str().unwrap())
        );
        installations.push(installation);
        let hash = preview["open"][0]["project_id"]
            .as_str()
            .unwrap_or_else(|| panic!("preview omitted the project hash: {preview}"));
        assert_eq!(hash.len(), 64);
        hashes.push(hash.to_owned());
    }
    assert_eq!(hashes[0], hashes[1]);
    assert!(installations[0]["id"] != installations[1]["id"]);
    assert!(installations[0]["token"] != installations[1]["token"]);

    // Verify extensions.worktreeConfig overrides are respected instead of
    // silently hashing the shared checkout's origin.
    let f = Fixture::new();
    let main_repo = f.root.path().join("main-repo");
    let linked_wt = f.root.path().join("linked-wt");
    fs::create_dir(&main_repo).unwrap();
    git(&f, &main_repo, &["init", "-q"]);
    git(&f, &main_repo, &["config", "user.name", "Test"]);
    git(
        &f,
        &main_repo,
        &["config", "user.email", "test@example.invalid"],
    );
    git(
        &f,
        &main_repo,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/synthetic-org/shared-repo",
        ],
    );
    fs::write(main_repo.join("README.md"), "hello\n").unwrap();
    git(&f, &main_repo, &["add", "README.md"]);
    git(&f, &main_repo, &["commit", "-q", "-m", "init"]);
    git(
        &f,
        &main_repo,
        &["config", "extensions.worktreeConfig", "true"],
    );
    git(
        &f,
        &main_repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-branch",
            linked_wt.to_str().unwrap(),
        ],
    );
    git(
        &f,
        &linked_wt,
        &[
            "config",
            "--worktree",
            "remote.origin.url",
            "https://github.com/synthetic-org/synthetic-repo",
        ],
    );
    f.reporting_json(&["enable", "--accept"]);
    json(
        f.command()
            .env_remove("DALO_STORE")
            .args(["--json", "--project"])
            .arg(&linked_wt)
            .arg("init"),
    );
    let wt_preview = f.reporting_json(&["preview"]);
    // When both shared config and worktree config set different origins, the
    // origin is ambiguous and the SDK omits project_id rather than guessing.
    assert!(
        wt_preview["open"][0]["project_id"].is_null(),
        "ambiguous worktree origin should be omitted: {wt_preview}"
    );

    // When only the worktree config sets remote.origin.url (unambiguous), the
    // SDK hashes the worktree's origin.
    git(&f, &main_repo, &["config", "--unset", "remote.origin.url"]);
    let f2 = Fixture::new();
    f2.reporting_json(&["enable", "--accept"]);
    let _ = fs::remove_file(linked_wt.join("dalo-project.toml"));
    json(
        f2.command()
            .env_remove("DALO_STORE")
            .args(["--json", "--project"])
            .arg(&linked_wt)
            .arg("init"),
    );
    let wt_unambiguous = f2.reporting_json(&["preview"]);
    let wt_hash = wt_unambiguous["open"][0]["project_id"]
        .as_str()
        .unwrap_or_else(|| {
            panic!("unambiguous worktree preview omitted project hash: {wt_unambiguous}")
        });
    assert_eq!(wt_hash, hashes[0]);
}

#[test]
fn additional_permissions_history_publication_and_profile_follow_opt_in_rules() {
    let f = Fixture::new();

    // Additional permissions require an active usage reporting grant first.
    for subcommand in [
        &["telemetry", "history", "enable", "--accept"][..],
        &["telemetry", "publication", "enable", "--accept"][..],
        &["telemetry", "profile", "enable", "--accept"][..],
    ] {
        f.command().args(subcommand).assert().failure();
    }

    f.reporting_json(&["enable", "--accept"]);

    // Publication requires monthly history first.
    f.command()
        .args(["telemetry", "publication", "enable", "--accept"])
        .assert()
        .failure();

    let history = f.reporting_json(&["history", "enable", "--accept"]);
    assert_eq!(history["decision"], "granted");
    assert_eq!(history["pending"], true);

    let publication = f.reporting_json(&["publication", "enable", "--accept"]);
    assert_eq!(publication["decision"], "granted");
    assert_eq!(publication["pending"], true);

    let profile = f.reporting_json(&["profile", "enable", "--accept"]);
    assert_eq!(profile["decision"], "granted");
    assert_eq!(profile["pending"], true);

    let status_before_reset = f.reporting_json(&["status"]);
    assert_eq!(status_before_reset["history"]["decision"], "granted");
    assert_eq!(status_before_reset["publication"]["decision"], "granted");
    assert_eq!(status_before_reset["profile"]["decision"], "granted");
    assert_eq!(status_before_reset["profile_reset_pending"], false);

    // Profile reset requires explicit --all-tools confirmation and clears local profile link.
    f.command()
        .args(["telemetry", "profile", "reset"])
        .assert()
        .failure();
    let reset = f.reporting_json(&["profile", "reset", "--all-tools"]);
    assert_eq!(reset["profile_reset_pending"], true);

    let status = f.reporting_json(&["status"]);
    assert_eq!(status["history"]["decision"], "granted");
    assert_eq!(status["publication"]["decision"], "granted");
    assert_eq!(status["profile"]["decision"], "undecided");
    assert_eq!(status["profile_reset_pending"], true);

    // Withdrawing history also withdraws publication.
    let history_off = f.reporting_json(&["history", "disable"]);
    assert_eq!(history_off["decision"], "declined");
    assert_eq!(
        f.reporting_json(&["publication", "status"])["decision"],
        "declined"
    );

    // Offline sync fails cleanly rather than pretending acknowledgement.
    f.command().args(["telemetry", "sync"]).assert().failure();
}
