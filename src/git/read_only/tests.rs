//! Unit tests of the guarded git runner. The tests that run git use the
//! system `git` with an isolated home and local repositories only. They are
//! skipped when no `git` is on `PATH`.

use super::*;

#[test]
fn ls_tree_output_should_be_parsed_strictly() {
    let oid = "a".repeat(40);
    let text = format!(
        "100644 blob {oid}     120\tgithub.toml\0120000 blob {oid}      11\tlink.toml\0160000 commit {oid}       -\tsub\0040000 tree {oid}       -\tdir\0"
    );
    let entries = parse_ls_tree(text.as_bytes()).unwrap();
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].name, b"github.toml");
    assert_eq!(entries[0].size, Some(120));
    assert_eq!(entries[1].mode, "120000");
    assert_eq!(entries[1].size, Some(11));
    assert_eq!(entries[2].kind, "commit");
    assert_eq!(entries[2].size, None);
    assert_eq!(entries[3].size, None);
    assert_eq!(parse_ls_tree(b"").unwrap(), Vec::new());
    assert!(parse_ls_tree(b"100644 blob xyz 1\tname\0").is_none());
    assert!(parse_ls_tree(format!("100644 blob {oid} 1name\0").as_bytes()).is_none());
    assert!(parse_ls_tree(format!("100644 blob {oid} 1\t\0").as_bytes()).is_none());
    // Without a size, with a blob size of `-`, or with a size on a tree.
    assert!(parse_ls_tree(format!("100644 blob {oid}\tname\0").as_bytes()).is_none());
    assert!(parse_ls_tree(format!("100644 blob {oid} -\tname\0").as_bytes()).is_none());
    assert!(parse_ls_tree(format!("040000 tree {oid} 5\tname\0").as_bytes()).is_none());
    assert!(parse_ls_tree(format!("100644 blob {oid} 1 2\tname\0").as_bytes()).is_none());
}

#[test]
fn failures_should_map_to_a_stable_code() {
    let output = || Output {
        exit: Exit::Code(128),
        stdout: Vec::new(),
        truncated: false,
    };
    assert_eq!(failure("ls-tree", &output()).reason(), "git_failed");
    let error = failure("ls-tree", &output());
    assert_eq!(
        error.message(),
        "`git ls-tree` failed (exit status 128); its output is not shown"
    );
    let signal = Output {
        exit: Exit::Signal(9),
        ..output()
    };
    assert!(failure("x", &signal).message().contains("signal 9"));
    let unknown = Output {
        exit: Exit::Unknown,
        ..output()
    };
    assert!(failure("x", &unknown).message().contains("unknown status"));
    assert!(checked_oid("HEAD", "cat-file").is_err());
}

#[test]
fn locate_should_require_git_on_the_given_path() {
    let env = Environment {
        path: Some(OsString::from("/nonexistent-dalo-mcp-bin")),
        ..Environment::default()
    };
    assert!(matches!(Git::locate(&env), Err(Error::GitNotFound)));
    assert!(matches!(
        Git::locate(&Environment::default()),
        Err(Error::GitNotFound)
    ));
}

/// The system git with an isolated configuration, or `None` without git.
fn isolated_git(temp: &Path) -> Option<Git> {
    let env = Environment {
        path: std::env::var_os("PATH"),
        ..Environment::default()
    };
    let mut git = Git::locate(&env).ok()?;
    let home = temp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".gitconfig"), "").unwrap();
    // Older Git versions discover the global configuration via HOME.
    // The same isolation as `tests/common`: nothing of the developer's or
    // the CI runner's git configuration or SSH command reaches the calls.
    git.extra_env = vec![
        ("GIT_CONFIG_GLOBAL".into(), None),
        (
            "XDG_CONFIG_HOME".into(),
            Some(home.join(".config").into_os_string()),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), Some("1".into())),
        ("HOME".into(), Some(home.into_os_string())),
        ("GIT_CONFIG_COUNT".into(), None),
        ("GIT_CONFIG_PARAMETERS".into(), None),
        ("GIT_SSH_COMMAND".into(), None),
        ("GIT_SSH".into(), None),
    ];
    Some(git)
}

/// Runs a builder git command with the same isolation, asserting success.
fn build(git: &Git, dir: &Path, args: &[&str]) -> String {
    let mut command = std::process::Command::new(&git.program);
    command.env_clear().current_dir(dir);
    for (name, value) in &git.extra_env {
        if let Some(value) = value {
            command.env(name, value);
        }
    }
    let output = command
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A repository `work` with two commits on `main` (the second adds
/// `servers/a.toml` and a 100-byte `big.toml`) and a tag `v1` on the first.
fn origin(git: &Git, temp: &Path) -> (PathBuf, CommitId, CommitId) {
    let work = temp.join("work");
    std::fs::create_dir_all(work.join("servers")).unwrap();
    build(git, temp, &["init", "-q", "work"]);
    build(
        git,
        &temp.join("work"),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    std::fs::write(work.join("README"), "x").unwrap();
    build(git, &work, &["add", "-A"]);
    build(git, &work, &["commit", "-q", "-m", "one"]);
    build(git, &work, &["tag", "v1"]);
    let first = CommitId::parse(build(git, &work, &["rev-parse", "HEAD"]).trim()).unwrap();
    std::fs::write(work.join("servers/a.toml"), "name = \"a\"\n").unwrap();
    std::fs::write(work.join("servers/big.toml"), "#".repeat(100)).unwrap();
    build(git, &work, &["add", "-A"]);
    build(git, &work, &["commit", "-q", "-m", "two"]);
    let second = CommitId::parse(build(git, &work, &["rev-parse", "HEAD"]).trim()).unwrap();
    (work, first, second)
}

#[test]
fn read_only_git_should_inspect_a_local_repository() {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path().canonicalize().unwrap();
    let Some(git) = isolated_git(&temp) else {
        return;
    };
    let (work, first, second) = origin(&git, &temp);
    let git_dir = work.join(".git");
    assert_eq!(
        git.rev_parse_commit(&git_dir, "HEAD").unwrap(),
        Some(second.clone())
    );
    assert_eq!(
        git.rev_parse_commit(&git_dir, "v1").unwrap(),
        Some(first.clone())
    );
    assert_eq!(
        git.rev_parse_commit(&git_dir, &"0".repeat(40)).unwrap(),
        None
    );
    assert!(!git.checkout_dirty(&work).unwrap());
    std::fs::write(work.join("servers/a.toml"), "changed").unwrap();
    assert!(git.checkout_dirty(&work).unwrap());

    let root = git.ls_tree(&git_dir, &second, "").unwrap();
    assert!(
        root.iter()
            .any(|entry| entry.name == b"servers" && entry.kind == "tree")
    );
    let servers = git.ls_tree(&git_dir, &second, "servers").unwrap();
    let big = servers
        .iter()
        .find(|entry| entry.name == b"big.toml")
        .unwrap();
    assert_eq!(big.size, Some(100));
    assert_eq!(git.read_blob(&git_dir, &big.oid, 99).unwrap(), None);
    assert_eq!(
        git.read_blob(&git_dir, &big.oid, 100)
            .unwrap()
            .unwrap()
            .len(),
        100
    );
    assert!(git.ls_tree(&git_dir, &first, "servers").is_err());
    assert!(git.read_blob(&git_dir, "HEAD", 10).is_err());
}

#[test]
fn raw_log_output_should_list_regular_blobs_newest_first() {
    let (a, b, c) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
    let null = "0".repeat(40);
    let text = format!(
        ":100644 100644 {b} {c} M\tservers/x.toml\n\n\
         :100644 100644 {a} {b} M\tservers/x.toml\n\
         :000000 100644 {null} {a} A\tservers/x.toml\n\
         :100644 000000 {c} {null} D\tservers/x.toml\n\
         :120000 120000 {null} {} M\tservers/x.toml\n\
         gpg: noise\n:100644 100644 xyz {a} M\tservers/x.toml\n",
        "d".repeat(40)
    );
    assert_eq!(parse_raw_versions(text.as_bytes()), [c, b, a]);
    assert!(parse_raw_versions(b"").is_empty());
}

#[test]
fn file_versions_should_cover_every_ref_and_merge() {
    file_versions_with_config("");
}

/// A user `log.diffMerges` that shows merges in combined form (`::` lines)
/// must not hide a version that only a merge holds.
#[test]
fn file_versions_ignore_a_combined_diff_should_merge_config() {
    for format in ["combined", "dense-combined", "first-parent"] {
        file_versions_with_config(&format!("[log]\n\tdiffMerges = {format}\n"));
    }
}

/// Builds a history with a branch and a merge whose result is neither
/// parent's version, with `config` as the global git configuration, and
/// checks that [`Git::file_versions`] lists every version.
fn file_versions_with_config(config: &str) {
    let temp = tempfile::tempdir().unwrap();
    let temp = temp.path().canonicalize().unwrap();
    let Some(git) = isolated_git(&temp) else {
        return;
    };
    std::fs::write(temp.join("home/.gitconfig"), config).unwrap();
    let work = temp.join("work");
    std::fs::create_dir_all(work.join("servers")).unwrap();
    build(&git, &temp, &["init", "-q", "work"]);
    build(
        &git,
        &temp.join("work"),
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    let commit = |text: &str, message: &str| {
        std::fs::write(work.join("servers/x.toml"), text).unwrap();
        build(&git, &work, &["add", "-A"]);
        build(&git, &work, &["commit", "-q", "-m", message]);
    };
    commit("one\n", "one");
    commit("two\n", "two");
    build(&git, &work, &["checkout", "-q", "-b", "side"]);
    commit("side\n", "side");
    build(&git, &work, &["checkout", "-q", "main"]);
    commit("three\n", "three");
    // A merge whose result is neither parent's version.
    let merge = std::process::Command::new(&git.program)
        .current_dir(&work)
        .envs(
            git.extra_env
                .iter()
                .filter_map(|(k, v)| v.as_ref().map(|v| (k, v))),
        )
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["merge", "-q", "--no-edit", "side"])
        .output()
        .unwrap();
    assert!(!merge.status.success());
    commit("merged\n", "merge");
    let blob = |text: &str| {
        let path = temp.join("blob");
        std::fs::write(&path, text).unwrap();
        build(&git, &work, &["hash-object", path.to_str().unwrap()])
            .trim()
            .to_owned()
    };
    let git_dir = work.join(".git");
    let versions = git.file_versions(&git_dir, "servers/x.toml").unwrap();
    let mut sorted = versions.clone();
    sorted.sort();
    let mut expected = vec![
        blob("one\n"),
        blob("two\n"),
        blob("side\n"),
        blob("three\n"),
        blob("merged\n"),
    ];
    expected.sort();
    assert_eq!(sorted, expected);
    assert_eq!(versions[0], blob("merged\n"));
    assert!(
        git.file_versions(&git_dir, "servers/none.toml")
            .unwrap()
            .is_empty()
    );
    assert!(git.file_versions(&temp.join("missing"), "x").is_err());
}
