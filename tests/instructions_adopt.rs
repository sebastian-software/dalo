//! Instruction adoption through the real CLI, local Git sources and target files.
mod common;

use common::{add_source, create_git_skill_repo, dalo_command, read_user_lock, run_git};
use predicates::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture {
    _temp: tempfile::TempDir,
    store: PathBuf,
    repo: PathBuf,
    target: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        let repo = temp.path().join("team");
        let target = temp.path().join("CLAUDE.md");
        dalo_command()
            .args(["--store"])
            .arg(&store)
            .arg("init")
            .assert()
            .success();
        fs::create_dir_all(repo.join("instructions")).unwrap();
        fs::write(
            repo.join("instructions/style.md"),
            "version: 2\ntopics: style\n\nTeam body.\n",
        )
        .unwrap();
        create_git_skill_repo(&repo);
        add_source(&store, "team", &repo);
        fs::write(&target, "# User heading\r\n\r\nUser footer.\r\n").unwrap();
        let fixture = Self {
            _temp: temp,
            store,
            repo,
            target,
        };
        fixture.enable(&fixture.target);
        fixture
    }
    fn command(&self) -> common::DaloCommand {
        let mut command = dalo_command();
        command.args(["--store"]).arg(&self.store);
        command
    }
    fn enable(&self, target: &Path) {
        self.command()
            .args(["instructions", "enable", "team:style"])
            .arg(target)
            .assert()
            .success();
    }
    fn edit(&self) -> String {
        let original = fs::read_to_string(&self.target).unwrap();
        let edited = original.replace(
            "Team body.",
            "Local variant: ä, 日本語.\r\nKeep my convention.",
        );
        fs::write(&self.target, &edited).unwrap();
        edited
    }
    fn pack(&self) -> PathBuf {
        self.store.join("local/instructions/style.md")
    }
    fn checkout(&self) -> PathBuf {
        self.store.join("sources/team/checkout")
    }
}

#[test]
fn instructions_adopt_should_preview_replace_only_markers_and_survive_team_refresh() {
    let fixture = Fixture::new();
    let other = fixture._temp.path().join("AGENTS.md");
    fixture.enable(&other);
    let edited = fixture.edit();
    let lock_before = fs::read(fixture.store.join("lock.toml")).unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("several files"));
    let preview = fixture
        .command()
        .args(["--json", "--dry-run", "instructions", "adopt", "team:style"])
        .arg(&fixture.target)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let preview: serde_json::Value = serde_json::from_slice(&preview).unwrap();
    assert_eq!(preview["dry_run"], true);
    assert_eq!(
        preview["body"],
        "Local variant: ä, 日本語.\r\nKeep my convention."
    );
    fixture
        .command()
        .args(["--dry-run", "instructions", "adopt", "team:style"])
        .arg(&fixture.target)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Local variant: ä, 日本語.\nKeep my convention.",
        ));
    assert!(!fixture.pack().exists());
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);
    assert_eq!(
        fs::read(fixture.store.join("lock.toml")).unwrap(),
        lock_before
    );
    let original_source = fs::read(fixture.checkout().join("instructions/style.md")).unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .arg(&fixture.target)
        .assert()
        .success()
        .stdout(predicate::str::contains("local:style"));
    assert_eq!(
        fs::read_to_string(&fixture.target).unwrap(),
        edited.replace("team:style", "style")
    );
    assert!(
        fs::read_to_string(fixture.pack())
            .unwrap()
            .contains("Local variant: ä, 日本語.")
    );
    assert_eq!(
        fs::read(fixture.checkout().join("instructions/style.md")).unwrap(),
        original_source
    );
    let lock = read_user_lock(&fixture.store);
    assert_eq!(lock.active_instruction_packs.len(), 2);
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.source_id == "local" && entry.commit.is_none())
    );
    assert!(
        lock.active_instruction_packs
            .iter()
            .any(|entry| entry.source_id == "team")
    );
    fixture.command().arg("sync").assert().success();
    fs::write(
        fixture.repo.join("instructions/style.md"),
        "version: 3\n\nNew team body.\n",
    )
    .unwrap();
    run_git(&fixture.repo, &["add", "."]);
    run_git(
        &fixture.repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "update instructions",
        ],
    );
    fixture.command().arg("sync").assert().success();
    assert_eq!(
        fs::read_to_string(&fixture.target).unwrap(),
        edited.replace("team:style", "style")
    );
    assert!(
        fs::read_to_string(other)
            .unwrap()
            .contains("New team body.")
    );
    fixture
        .command()
        .args(["instructions", "disable", "style"])
        .arg(&fixture.target)
        .assert()
        .success();
    assert!(
        fixture.pack().is_file(),
        "disabling never deletes the local pack"
    );
}

#[test]
fn instructions_adopt_should_infer_unique_target_and_keep_local_pack_uncommitted() {
    let fixture = Fixture::new();
    fixture.edit();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .success();
    assert_eq!(
        read_user_lock(&fixture.store).active_instruction_packs[0].source_id,
        "local"
    );
    let status = common::git_stdout(&fixture.store.join("local"), &["status", "--porcelain"]);
    assert!(status.contains("instructions/"));
}

#[test]
fn instructions_adopt_should_preserve_files_for_unedited_missing_malformed_and_nested_blocks() {
    let fixture = Fixture::new();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no edits"));
    let original = fs::read_to_string(&fixture.target).unwrap();
    let lock_before = fs::read(fixture.store.join("lock.toml")).unwrap();
    for content in [
        "Unmanaged file".to_owned(),
        original.replace("<!-- dalo:end team:style -->", ""),
        original.replace(
            "Team body.",
            "<!-- dalo:start nested -->\r\nCustom\r\n<!-- dalo:end nested -->",
        ),
    ] {
        fs::write(&fixture.target, &content).unwrap();
        fixture
            .command()
            .args(["instructions", "adopt", "team:style"])
            .assert()
            .failure();
        assert_eq!(fs::read_to_string(&fixture.target).unwrap(), content);
        assert_eq!(
            fs::read(fixture.store.join("lock.toml")).unwrap(),
            lock_before
        );
        assert!(!fixture.pack().exists());
    }
}

#[test]
fn instructions_adopt_should_never_overwrite_local_content_or_redirected_directories() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let edited = fixture.edit();
    let outside = fixture._temp.path().join("outside.md");
    fs::write(&outside, "Foreign content").unwrap();
    symlink(&outside, fixture.pack()).unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "Foreign content");
    fs::remove_file(fixture.pack()).unwrap();
    fs::write(fixture.pack(), "My existing pack").unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure();
    assert_eq!(
        fs::read_to_string(fixture.pack()).unwrap(),
        "My existing pack"
    );
    fs::remove_file(fixture.pack()).unwrap();
    let directory = fixture.store.join("local/instructions");
    fs::remove_dir(&directory).unwrap();
    let redirected = fixture._temp.path().join("redirected");
    fs::create_dir(&redirected).unwrap();
    symlink(&redirected, &directory).unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("non-symlink directories"));
    assert!(!redirected.join("style.md").exists());
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);
}

#[test]
fn instructions_adopt_should_block_dirty_source_and_lossy_metadata_conversion() {
    let fixture = Fixture::new();
    let edited = fixture.edit();
    let source_pack = fixture.checkout().join("instructions/style.md");
    let original = fs::read(&source_pack).unwrap();
    fs::write(&source_pack, "Dirty source").unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("local changes"));
    fs::write(source_pack, original).unwrap();
    fs::write(
        &fixture.target,
        edited.replace("Local variant: ä, 日本語.", "topics: user-authored body"),
    )
    .unwrap();
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("without changing content"));
    assert!(!fixture.pack().exists());
}

#[test]
fn edited_team_block_guidance_points_at_a_source_qualified_adopt() {
    let fixture = Fixture::new();
    let edited = fixture.edit();

    let doctor = fixture
        .command()
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "instruction_block_drift")
        .expect("doctor reports the edited block");
    let next = finding["next_command"].as_str().unwrap();
    assert!(
        next.contains("instructions adopt team:style"),
        "doctor must keep the edit and name the source: {next}"
    );
    assert!(!next.contains("instructions enable"), "{next}");
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);

    fixture
        .command()
        .arg("status")
        .assert()
        .success()
        .stdout(predicate::str::contains("team:style in "))
        .stdout(predicate::str::contains(
            "block edited outside Dalo, which stops the next sync",
        ))
        .stdout(predicate::str::contains(
            "keep the edit as a local pack: dalo --store",
        ));
    fixture
        .command()
        .arg("next")
        .assert()
        .success()
        .stdout(predicate::str::contains("Instruction pack `team:style`"));
    fixture
        .command()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("changed outside Dalo"))
        .stderr(predicate::str::contains("instructions adopt team:style"));
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);

    let adopt = next.split_once("dalo ").unwrap().1;
    fixture
        .command()
        .args(
            shell_words(adopt)
                .iter()
                .skip_while(|word| *word != "instructions"),
        )
        .assert()
        .success();
    fixture.command().arg("sync").assert().success();
    assert!(
        fs::read_to_string(fixture.pack())
            .unwrap()
            .contains("Keep my convention.")
    );
}

#[test]
fn edited_team_block_guidance_skips_adopt_when_the_local_pack_already_exists() {
    let fixture = Fixture::new();
    let edited = fixture.edit();
    fs::create_dir_all(fixture.pack().parent().unwrap()).unwrap();
    fs::write(fixture.pack(), "My own style.\n").unwrap();

    let doctor = fixture
        .command()
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["code"] == "instruction_block_drift")
        .expect("doctor reports the edited block");
    assert!(
        finding["next_command"].is_null(),
        "adopt would refuse, so doctor offers no command: {finding}"
    );
    let message = finding["message"].as_str().unwrap();
    assert!(
        message.contains("adoption is unavailable") && message.contains("already exists"),
        "{message}"
    );
    fixture
        .command()
        .arg("status")
        .assert()
        .success()
        .stdout(predicate::str::contains("adoption is unavailable"))
        .stdout(predicate::str::contains("keep the edit as a local pack").not());
    // Sync's error makes the same dry-run decision as status and doctor.
    fixture
        .command()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("changed outside Dalo"))
        .stderr(predicate::str::contains("adoption is unavailable"))
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("instructions adopt").not());
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);
    fixture
        .command()
        .args(["instructions", "adopt", "team:style"])
        .arg(&fixture.target)
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);
    assert_eq!(
        fs::read_to_string(fixture.pack()).unwrap(),
        "My own style.\n"
    );
}

/// Split a copied command whose only quoting is POSIX single quotes.
fn shell_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    for character in command.chars() {
        match character {
            '\'' => {
                quoted = !quoted;
                started = true;
            }
            ' ' if !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            _ => {
                word.push(character);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

#[test]
fn source_remove_keeps_an_edited_team_block_and_the_source() {
    // Removing a source removes only blocks that still hold exactly what
    // Dalo rendered. An edited block stops the removal before anything is
    // written, so the edit, the lock and the source stay for recovery.
    let fixture = Fixture::new();
    let edited = fixture.edit();
    let lock_before = fs::read(fixture.store.join("lock.toml")).unwrap();
    let config_before = fs::read(fixture.store.join("config.toml")).unwrap();
    for dry_run in [true, false] {
        let mut command = fixture.command();
        if dry_run {
            command.arg("--dry-run");
        }
        command
            .args(["source", "remove", "team"])
            .assert()
            .code(3)
            .stderr(predicate::str::contains(
                "no longer matches what Dalo rendered",
            ));
        assert_eq!(fs::read_to_string(&fixture.target).unwrap(), edited);
        assert_eq!(
            fs::read(fixture.store.join("lock.toml")).unwrap(),
            lock_before
        );
        assert_eq!(
            fs::read(fixture.store.join("config.toml")).unwrap(),
            config_before
        );
    }
    assert!(fixture.checkout().exists());
}

#[test]
fn instructions_adopt_should_take_over_every_binding_of_a_shared_file() {
    // Claude's file links to a project file with its own binding, so two
    // entries hold one block. Adopting the project file adopts both, in
    // either enable order, and each keeps its own scope.
    for project_first in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let store = temp.path().join("store");
        let repo = temp.path().join("team");
        fs::create_dir_all(&home).unwrap();
        let command = || {
            let mut command = dalo_command();
            command
                .env("HOME", &home)
                .env_remove("CLAUDE_CONFIG_DIR")
                .args(["--store"])
                .arg(&store);
            command
        };
        command().arg("init").assert().success();
        command()
            .args(["target", "link", "claude"])
            .assert()
            .success();
        fs::create_dir_all(repo.join("instructions")).unwrap();
        fs::write(
            repo.join("instructions/style.md"),
            "version: 2\ntopics: style\n\nTeam body.\n",
        )
        .unwrap();
        create_git_skill_repo(&repo);
        add_source(&store, "team", &repo);
        let project = temp.path().join("project/AGENTS.md");
        fs::create_dir_all(project.parent().unwrap()).unwrap();
        fs::write(&project, "# Project rules\n").unwrap();
        let claude = home.join(".claude/CLAUDE.md");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&claude);
        std::os::unix::fs::symlink(&project, &claude).unwrap();
        let enable_project = || {
            command()
                .args(["instructions", "enable", "team:style"])
                .arg(&project)
                .assert()
                .success();
        };
        if project_first {
            enable_project();
        }
        command()
            .args(["instructions", "enable", "team:style"])
            .assert()
            .success();
        if !project_first {
            enable_project();
        }
        let edited = fs::read_to_string(&project)
            .unwrap()
            .replace("Team body.", "Keep my convention.");
        fs::write(&project, &edited).unwrap();

        command()
            .args(["instructions", "adopt", "team:style"])
            .arg(&project)
            .assert()
            .success();
        let entries = read_user_lock(&store).active_instruction_packs;
        assert_eq!(entries.len(), 2, "project_first={project_first}");
        assert!(
            entries.iter().all(|entry| entry.source_id == "local"),
            "project_first={project_first}: {entries:?}"
        );
        let mut scopes = entries
            .iter()
            .map(|entry| entry.logical_targets.clone())
            .collect::<Vec<_>>();
        scopes.sort();
        assert_eq!(scopes, vec![Vec::new(), vec!["claude".to_owned()]]);
        command().arg("sync").assert().success();
        assert!(
            fs::read_to_string(&project)
                .unwrap()
                .contains("Keep my convention.")
        );
    }
}
