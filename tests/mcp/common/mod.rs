//! Test isolation for command-level tests.
//!
//! Every command runs with an otherwise empty environment: `HOME`,
//! `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and the `XDG_*` directories point into
//! a fresh temporary directory, `DALO_STORE` is unset and the current
//! directory is inside the temporary directory. No test touches the real `~/.dalo-mcp` or real harness
//! configuration.
//!
//! `PATH` is always controlled: by default it holds only an empty directory,
//! so neither a real `codex` nor a real `claude` is ever found or run (a
//! binary on `PATH` makes its harness count as present, and dalo-mcp writes
//! Claude Code entries through `claude`). Tests that need a harness CLI put
//! the fakes on `PATH` with [`TestEnv::with_path`], [`TestEnv::fake_codex_dir`]
//! and [`TestEnv::fake_claude_dir`]. The fake `claude` refuses to run unless
//! its `HOME` lies in a directory marked by [`TEST_ROOT_MARKER`].
//!
//! Git tests use [`TestEnv::with_git`]: `PATH` then holds only a symlink to
//! the resolved `git` binary, and git's configuration is isolated for dalo-mcp
//! and for the repository builders alike (`GIT_CONFIG_GLOBAL` points to a
//! file in the temporary root, `GIT_CONFIG_NOSYSTEM=1`, and
//! `GIT_CONFIG_COUNT` and `GIT_CONFIG_PARAMETERS` are unset). Remotes are
//! local bare repositories built by [`Remote`]; no test uses the network.

#![allow(dead_code)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{Value, json};
use tempfile::TempDir;

pub mod claude;
pub mod inherited;
pub mod targets;

/// The marker file in the temporary root; the fake `claude` runs only when
/// its `HOME` is a child of a directory that holds it.
pub const TEST_ROOT_MARKER: &str = ".dalo-mcp-test-root";

/// An isolated environment for running `dalo-mcp`.
pub struct TestEnv {
    /// Keeps the temporary directory alive; removed on drop.
    _dir: TempDir,
    /// The canonical form of the temporary directory: dalo-mcp sees the
    /// working directory through `getcwd`, which resolves symlinks (on
    /// macOS the temp dir lies under `/var`, a symlink to `/private/var`),
    /// so every path a test compares against must be canonical too.
    root: PathBuf,
    path: OsString,
    codex_home: bool,
    claude_config_dir: bool,
    git_config: Option<PathBuf>,
}

impl TestEnv {
    /// Creates the isolated directories.
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("create a temp dir");
        let root = dir
            .path()
            .canonicalize()
            .expect("canonicalize the temp dir");
        for sub in [
            "home",
            "claude",
            "codex",
            "xdg/config",
            "xdg/data",
            "xdg/state",
            "xdg/cache",
            "work",
        ] {
            fs::create_dir_all(root.join(sub)).expect("create isolation dirs");
        }
        fs::write(root.join(TEST_ROOT_MARKER), "").expect("write the test root marker");
        let empty = root.join("empty-bin");
        fs::create_dir_all(&empty).expect("create empty bin dir");
        Self {
            path: std::env::join_paths([&empty]).expect("join PATH"),
            _dir: dir,
            root,
            codex_home: true,
            claude_config_dir: true,
            git_config: None,
        }
    }

    /// Puts only the resolved `git` binary on `PATH` (a symlink in
    /// `<root>/git-bin`) and gives dalo-mcp's git the isolated global
    /// configuration `<root>/gitconfig` (an empty file) and no system
    /// configuration.
    pub fn with_git(mut self) -> Self {
        let bin = self.git_bin();
        fs::create_dir_all(&bin).expect("create git bin dir");
        let link = bin.join("git");
        if fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink(system_git(), &link).expect("link git");
        }
        let config = self.root().join("gitconfig");
        fs::write(&config, "").expect("write the isolated git config");
        self.git_config = Some(config);
        self.with_path(&[bin])
    }

    /// The directory that holds the `git` symlink of [`TestEnv::with_git`].
    pub fn git_bin(&self) -> PathBuf {
        self.root().join("git-bin")
    }

    /// A bare repository `<root>/remotes/<name>.git` with a work tree
    /// `<root>/remotes/<name>-work` whose `origin` it is.
    pub fn remote(&self, name: &str) -> Remote {
        Remote::new(self.root(), name)
    }

    /// Sets `PATH` to exactly these directories.
    pub fn with_path(mut self, dirs: &[PathBuf]) -> Self {
        self.path = std::env::join_paths(dirs).expect("join PATH");
        self
    }

    /// Sets `PATH` to an empty directory, so no `codex` binary is found (the
    /// default).
    pub fn without_codex(self) -> Self {
        let empty = self.root().join("empty-bin");
        self.with_path(&[empty])
    }

    /// Unsets `CLAUDE_CONFIG_DIR`, so Claude Code falls back to
    /// `$HOME/.claude.json`.
    pub fn without_claude_config_dir(mut self) -> Self {
        self.claude_config_dir = false;
        self
    }

    /// The isolated `CLAUDE_CONFIG_DIR`.
    pub fn claude_dir(&self) -> PathBuf {
        self.root().join("claude")
    }

    /// Claude Code's configuration file (no legacy `.config.json`).
    pub fn claude_config(&self) -> PathBuf {
        if self.claude_config_dir {
            self.claude_dir().join(".claude.json")
        } else {
            self.home().join(".claude.json")
        }
    }

    /// Installs the fake `claude` (the `fake_claude` test target, built from
    /// `tests/support/fake_claude.rs`) as `<root>/claude-bin/claude` and
    /// returns the directory.
    pub fn fake_claude_dir(&self) -> PathBuf {
        let bin = self.root().join("claude-bin");
        fs::create_dir_all(&bin).expect("create claude bin dir");
        let built = fake_claude_binary();
        let target = bin.join("claude");
        install_executable(&target, &fs::read(&built).expect("read fake claude"));
        bin
    }

    /// The fake `claude`'s call log: one JSON object per call.
    pub fn claude_calls(&self) -> Vec<Value> {
        fs::read_to_string(self.root().join("fake-claude.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("fake claude log line"))
            .collect()
    }

    /// Sets the fake `claude`'s directives, one per line.
    pub fn claude_mode(&self, lines: &[&str]) {
        fs::write(self.root().join("fake-claude-mode"), lines.join("\n"))
            .expect("write fake claude mode");
        let _ = fs::remove_file(self.root().join("fake-claude-state"));
    }

    /// Unsets `CODEX_HOME`, so Codex falls back to `$HOME/.codex`.
    pub fn without_codex_home(mut self) -> Self {
        self.codex_home = false;
        self
    }

    /// The isolated `CODEX_HOME` (or `$HOME/.codex` without one).
    pub fn codex_home(&self) -> PathBuf {
        if self.codex_home {
            self.root().join("codex")
        } else {
            self.home().join(".codex")
        }
    }

    /// The Codex config file.
    pub fn codex_config(&self) -> PathBuf {
        self.codex_home().join("config.toml")
    }

    /// Installs `tests/support/fake-codex.sh` as `<root>/bin/codex` (mode
    /// 0755) and returns the directory.
    pub fn fake_codex_dir(&self) -> PathBuf {
        let bin = self.root().join("bin");
        fs::create_dir_all(&bin).expect("create bin dir");
        let target = bin.join("codex");
        install_executable(
            &target,
            &fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mcp/support/fake-codex.sh"),
            )
            .expect("read fake codex"),
        );
        bin
    }

    /// Installs the fake `codex` that can log in (the `fake_codex` test
    /// target, built from `tests/mcp/support/fake_codex.rs`) as
    /// `<root>/codex-login-bin/codex` and returns the directory.
    pub fn fake_codex_login_dir(&self) -> PathBuf {
        let bin = self.root().join("codex-login-bin");
        fs::create_dir_all(&bin).expect("create codex bin dir");
        let built = fake_binary("fake_codex");
        install_executable(
            &bin.join("codex"),
            &fs::read(&built).expect("read fake codex"),
        );
        bin
    }

    /// The temporary root, canonicalized.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The isolated `HOME`.
    pub fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    /// The default store, `$HOME/.dalo-mcp`.
    pub fn default_store(&self) -> PathBuf {
        self.home().join(".dalo/mcp")
    }

    /// The working directory of every command.
    pub fn work(&self) -> PathBuf {
        self.root().join("work")
    }

    /// A `dalo mcp` command with the isolated environment and no `DALO_STORE`.
    ///
    /// The environment starts empty, so no variable of the developer's shell
    /// (such as a `GITHUB_TOKEN` a test expects to be unset) reaches dalo-mcp.
    /// Only the system temp directory (`TMPDIR`, which the fakes use to find
    /// the test root) and the coverage variables of `cargo llvm-cov`
    /// (`LLVM_PROFILE_FILE`, `CARGO_LLVM_COV*`) are passed on.
    pub fn cmd(&self) -> Command {
        let mut cmd = self.dalo();
        cmd.arg("mcp");
        cmd
    }

    /// A core `dalo` command (without `mcp`) with the same isolated
    /// environment as [`TestEnv::cmd`].
    pub fn dalo(&self) -> Command {
        let mut cmd = cargo_bin_cmd!("dalo");
        cmd.env_clear();
        for (name, value) in std::env::vars_os() {
            let keep = name.to_str().is_some_and(|name| {
                name == "TMPDIR"
                    || name == "LLVM_PROFILE_FILE"
                    || name.starts_with("CARGO_LLVM_COV")
            });
            if keep {
                cmd.env(name, value);
            }
        }
        cmd.env("HOME", self.home())
            .env("PATH", &self.path)
            .env("XDG_CONFIG_HOME", self.root().join("xdg/config"))
            .env("XDG_DATA_HOME", self.root().join("xdg/data"))
            .env("XDG_STATE_HOME", self.root().join("xdg/state"))
            .env("XDG_CACHE_HOME", self.root().join("xdg/cache"))
            .env_remove("MCP_CLIENT_SECRET")
            .current_dir(self.work());
        if self.claude_config_dir {
            cmd.env("CLAUDE_CONFIG_DIR", self.claude_dir());
        } else {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
        if self.codex_home {
            cmd.env("CODEX_HOME", self.root().join("codex"));
        } else {
            cmd.env_remove("CODEX_HOME");
        }
        if let Some(config) = &self.git_config {
            cmd.env("GIT_CONFIG_GLOBAL", config)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_CONFIG_COUNT")
                .env_remove("GIT_CONFIG_PARAMETERS");
        }
        cmd
    }

    /// Runs `dalo-mcp <args>` in text mode and returns exit code, stdout and
    /// stderr.
    pub fn text(&self, args: &[&str]) -> (i32, String, String) {
        let output = self.cmd().args(args).output().expect("run dalo-mcp");
        (
            output.status.code().expect("exit code"),
            String::from_utf8(output.stdout).expect("utf-8 stdout"),
            String::from_utf8(output.stderr).expect("utf-8 stderr"),
        )
    }

    /// Runs `dalo-mcp --json <args>` and returns the exit code, the parsed
    /// document and stderr: the report on stdout, or for a failure without
    /// a report the error document on stderr. It checks the output contract
    /// on every call (see [`checked_json`]).
    pub fn json(&self, args: &[&str]) -> (i32, Value, String) {
        let output = self
            .cmd()
            .arg("--json")
            .args(args)
            .output()
            .expect("run dalo-mcp");
        checked_json(args, output)
    }

    /// Initializes the default store.
    pub fn init(&self) {
        self.cmd().arg("init").assert().success();
    }

    /// Writes `servers/<name>.toml` in the built-in local source.
    pub fn write_local(&self, name: &str, text: &str) {
        let servers = self.default_store().join("local/servers");
        fs::create_dir_all(&servers).expect("create local/servers");
        fs::write(servers.join(format!("{name}.toml")), text).expect("write definition");
    }

    /// Registers a Dalo team source `name` in the parent Dalo store
    /// (`dalo init` and `dalo source add`, both idempotent for the store),
    /// initializes the MCP store and returns the inherited MCP source. The
    /// team repository starts with one commit holding a `README`; the
    /// definitions are written and committed in the Dalo checkout with
    /// [`Team::write`] and [`Team::commit`]. Needs [`TestEnv::with_git`].
    pub fn team(&self, name: &str) -> Team {
        let remote = self.remote(name);
        remote.write("README", "team definitions\n");
        remote.commit("initial");
        self.dalo().arg("init").assert().success();
        self.dalo()
            .args(["source", "add", name])
            .arg(&remote.work)
            .assert()
            .success();
        self.init();
        let (code, value, err) = self.json(&["source", "list"]);
        assert_eq!(code, 0, "{value} {err}");
        let id = value["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["provenance"]["registration"] == name)
            .and_then(|source| source["id"].as_str())
            .unwrap_or_else(|| panic!("no inherited source for {name}: {value:#}"))
            .to_owned();
        let url = value["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|source| source["id"] == id.as_str())
            .and_then(|source| source["url"].as_str())
            .unwrap_or_default()
            .to_owned();
        Team {
            checkout: self
                .home()
                .join(".dalo/sources")
                .join(name)
                .join("checkout"),
            id,
            url,
            remote,
        }
    }

    /// Creates a source directory `<root>/<name>` with a `servers/`
    /// directory and returns its path.
    pub fn source_dir(&self, name: &str) -> PathBuf {
        let dir = self.root().join(name);
        fs::create_dir_all(dir.join("servers")).expect("create source dir");
        dir
    }
}

/// The built fake `claude`: the `fake_claude` test target (no libtest
/// harness), found next to this test executable. Up to Cargo 1.99 every
/// test executable lives in `target/<profile>/deps/`; from Cargo 1.100 each
/// one lives with its dep-info file in its own
/// `target/<profile>/build/<package>/<hash>/out/`, so the lookup also scans
/// every sibling `build/<package>/*/out/` (`cargo llvm-cov` uses its own
/// target directory with the same layouts). Every `cargo test` without
/// `--test` builds it; a run filtered with `--test` needs
/// `--test fake_claude` as well.
///
/// The lookup never uses a stale build. A candidate counts only when it is
/// fresh the way cargo decides it: the binary is at least as new as every
/// source listed in the rustc dep-info file next to it
/// (`fake_claude-<hash>.d`: the fake's source, the fixtures it includes and
/// `Cargo.toml`). Among fresh candidates (one per feature set or profile,
/// all built from the same sources) the newest wins, ties broken by name.
/// Without a fresh candidate the test panics with the command that builds
/// one.
pub fn fake_claude_binary() -> PathBuf {
    fake_binary("fake_claude")
}

/// The built fake of the test target `target`, found as described for
/// [`fake_claude_binary`].
fn fake_binary(target: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test executable");
    let own = exe.parent().expect("the test executable's directory");
    let dirs = fake_dirs(own);
    let suffix = std::env::consts::EXE_SUFFIX;
    let mut fresh: Vec<(std::time::SystemTime, String, PathBuf)> = dirs
        .iter()
        .flat_map(|dir| fs::read_dir(dir).into_iter().flatten())
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let rest = name.strip_prefix(target)?.strip_prefix('-')?;
            let hash = rest.strip_suffix(suffix).unwrap_or(rest);
            if hash.len() != 16 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let built = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
            let built = built.modified().ok()?;
            let dep_info = path.with_file_name(format!("{target}-{hash}.d"));
            let name = name.to_owned();
            is_fresh(&dep_info, built).then_some((built, name, path))
        })
        .collect();
    fresh.sort();
    fresh.pop().map(|(_, _, path)| path).unwrap_or_else(|| {
        let searched = if dirs.len() > 1 {
            format!("{} and its sibling build directories", own.display())
        } else {
            own.display().to_string()
        };
        panic!(
            "no up-to-date {target} build in {searched}; run `cargo test` (or add `--test {target}`)"
        )
    })
}

/// Writes `bytes` to `target` (mode 0755) from a child process: a
/// concurrent test's fork could otherwise inherit a writable descriptor and
/// make the next exec fail with ETXTBSY. Piping the bytes also avoids
/// copy_file_range, which can fail on ZFS-backed container mounts.
fn install_executable(target: &Path, bytes: &[u8]) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let mut writer = std::process::Command::new("sh")
        .args(["-c", "exec cat > \"$1\"", "install-executable"])
        .arg(target)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("start the executable writer");
    writer
        .stdin
        .take()
        .expect("writer stdin")
        .write_all(bytes)
        .expect("write the executable");
    assert!(writer.wait().expect("wait for the writer").success());
    fs::set_permissions(target, fs::Permissions::from_mode(0o755)).expect("make it executable");
}

/// The directories that may hold the build of a fake: the test
/// executable's own directory and, when that is
/// `<…>/build/<package>/<hash>/out` (Cargo 1.100 and later), every other
/// `<…>/build/<package>/*/out` directory.
fn fake_dirs(own: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![own.to_path_buf()];
    if own.file_name().is_some_and(|name| name == "out")
        && let Some(package) = own.parent().and_then(Path::parent)
        && package
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "build")
        && let Ok(entries) = fs::read_dir(package)
    {
        let mut siblings: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path().join("out")))
            .filter(|out| out != own && out.is_dir())
            .collect();
        siblings.sort();
        dirs.extend(siblings);
    }
    dirs
}

/// Whether a build is at least as new as every source its rustc dep-info
/// file lists. Source paths are relative to the package root; `\ ` escapes
/// a space. A missing or empty dep-info file, or a missing source, is not
/// fresh.
pub fn is_fresh(dep_info: &Path, built: std::time::SystemTime) -> bool {
    let Ok(text) = fs::read_to_string(dep_info) else {
        return false;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // rustc lists every source once more as a rule without prerequisites,
    // `<source>:`; the rules of the outputs have `: ` and prerequisites.
    let sources: Vec<PathBuf> = text
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_suffix(':'))
        .filter(|source| !source.is_empty() && !source.contains(": "))
        .map(|source| root.join(source.replace("\\ ", " ")))
        .collect();
    !sources.is_empty()
        && sources.iter().all(|source| {
            fs::metadata(source)
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| modified <= built)
        })
}

/// The combined fixture `tests/fixtures/real-setup/`, installed into a
/// [`TestEnv`] by [`TestEnv::install_real_setup`].
pub struct RealSetup {
    /// The repository root (the isolated working directory, with `.git`).
    pub repo: PathBuf,
    /// The working directory for commands: `<repo>/sub`, so the broken Codex
    /// layer in `sub/.codex/` is read too.
    pub cwd: PathBuf,
    /// The team source with a canary in a definition's `description`.
    pub team: PathBuf,
}

/// Every canary of the fixtures and fakes starts with this.
pub const CANARY: &str = "CANARY";

/// Whether `output` holds the numeric `canary` as a whole alphanumeric token.
///
/// A plain substring check is not enough for a numeric canary: dalo-mcp prints
/// hex digests such as `display_hash`, keyed per store, and one of them
/// contains the canary's digits by chance in some runs.
pub fn contains_numeric_canary(output: &str, canary: &str) -> bool {
    output
        .split(|character: char| !character.is_ascii_alphanumeric())
        .any(|token| token == canary)
}

fn copy_tree(from: &Path, to: &Path, substitute: &dyn Fn(String) -> String) {
    fs::create_dir_all(to).expect("create fixture dir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_tree(&entry.path(), &target, substitute);
        } else {
            let text = fs::read_to_string(entry.path()).expect("read fixture");
            fs::write(&target, substitute(text)).expect("write fixture");
        }
    }
}

impl TestEnv {
    /// Initializes the default store and installs the `real-setup` fixture:
    /// the Codex and Claude Code user files, the repository files, the
    /// local definitions and the team source (not registered).
    pub fn install_real_setup(&self) -> RealSetup {
        self.init();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/mcp/fixtures/real-setup");
        let repo = self.work();
        let cwd = repo.join("sub");
        let team = self.root().join("team");
        let (repo_text, cwd_text) = (repo.display().to_string(), cwd.display().to_string());
        let substitute = move |text: String| {
            text.replace("@REPO@", &repo_text)
                .replace("@CWD@", &cwd_text)
        };
        copy_tree(&fixture.join("repo"), &repo, &substitute);
        fs::create_dir_all(repo.join(".git")).expect("create .git");
        copy_tree(&fixture.join("codex"), &self.codex_home(), &substitute);
        copy_tree(
            &fixture.join("claude"),
            self.claude_config().parent().expect("claude dir"),
            &substitute,
        );
        copy_tree(
            &fixture.join("local"),
            &self.default_store().join("local"),
            &substitute,
        );
        copy_tree(&fixture.join("team"), &team, &substitute);
        RealSetup { repo, cwd, team }
    }

    /// A `dalo-mcp` command like [`TestEnv::cmd`], run from `dir`.
    pub fn cmd_in(&self, dir: &Path) -> Command {
        let mut cmd = self.cmd();
        cmd.current_dir(dir);
        cmd
    }

    /// Runs `dalo-mcp --json <args>` from `dir`, like [`TestEnv::json`].
    pub fn json_in(&self, dir: &Path, args: &[&str]) -> (i32, Value, String) {
        let output = self
            .cmd_in(dir)
            .arg("--json")
            .args(args)
            .output()
            .expect("run dalo-mcp");
        checked_json(args, output)
    }

    /// Runs `dalo-mcp <args>` in text mode from `dir`.
    pub fn text_in(&self, dir: &Path, args: &[&str]) -> (i32, String, String) {
        let output = self.cmd_in(dir).args(args).output().expect("run dalo-mcp");
        (
            output.status.code().expect("exit code"),
            String::from_utf8(output.stdout).expect("utf-8 stdout"),
            String::from_utf8(output.stderr).expect("utf-8 stderr"),
        )
    }
}

/// A minimal valid stdio definition.
pub fn stdio(name: &str, command: &str) -> String {
    format!("name = \"{name}\"\n[transport]\ntype = \"stdio\"\ncommand = \"{command}\"\n")
}

/// Snapshot of every file and directory below `root`, with file contents.
pub fn snapshot(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut entries = Vec::new();
    if fs::symlink_metadata(root).is_err() {
        return entries;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let metadata = fs::symlink_metadata(&path).expect("metadata");
        if metadata.is_dir() {
            entries.push((path.clone(), None));
            for entry in fs::read_dir(&path).expect("read dir") {
                stack.push(entry.expect("entry").path());
            }
        } else {
            entries.push((path.clone(), Some(fs::read(&path).expect("read"))));
        }
    }
    entries.sort();
    entries
}

/// The `git` binary of the machine running the tests, resolved from the test
/// process's `PATH` and canonicalized.
pub fn system_git() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .and_then(|git| git.canonicalize().ok())
        .expect("the git tests need `git` on PATH")
}

/// A local bare repository and a work tree that pushes to it, built with
/// the system `git` under an isolated configuration
/// (`<root>/builder-gitconfig`, no system configuration, `HOME` in the
/// temporary root).
pub struct Remote {
    /// The bare repository; its path is the URL dalo-mcp clones.
    pub bare: PathBuf,
    /// The work tree.
    pub work: PathBuf,
    root: PathBuf,
}

impl Remote {
    fn new(root: &Path, name: &str) -> Self {
        let remotes = root.join("remotes");
        fs::create_dir_all(&remotes).expect("create remotes dir");
        let config = root.join("builder-gitconfig");
        if !config.exists() {
            fs::write(
                &config,
                "[user]\n\tname = dalo-mcp test\n\temail = test@example.invalid\n\
                 [init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n\
                 [tag]\n\tgpgsign = false\n",
            )
            .expect("write builder git config");
            fs::create_dir_all(root.join("builder-home")).expect("create builder home");
        }
        let remote = Self {
            bare: remotes.join(format!("{name}.git")),
            work: remotes.join(format!("{name}-work")),
            root: root.to_path_buf(),
        };
        remote.git_in(
            &remotes,
            &["init", "-q", "--bare", "-b", "main", &format!("{name}.git")],
        );
        remote.git_in(
            &remotes,
            &["init", "-q", "-b", "main", &format!("{name}-work")],
        );
        remote.git(&[
            "remote",
            "add",
            "origin",
            remote.bare.to_str().expect("utf-8"),
        ]);
        remote
    }

    /// The isolated `git` command of the builders, run in `dir`.
    pub fn command(&self, dir: &Path) -> std::process::Command {
        let mut command = std::process::Command::new(system_git());
        command
            .env_clear()
            .env("HOME", self.root.join("builder-home"))
            .env("GIT_CONFIG_GLOBAL", self.root.join("builder-gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_DATE", "2026-10-31T12:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-10-31T12:00:00Z")
            .current_dir(dir);
        if let Some(tmp) = std::env::var_os("TMPDIR") {
            command.env("TMPDIR", tmp);
        }
        command
    }

    /// Runs `git <args>` in `dir`, asserts success and returns stdout.
    pub fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let output = self.command(dir).args(args).output().expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("utf-8 git output")
    }

    /// Runs `git <args>` in the work tree.
    pub fn git(&self, args: &[&str]) -> String {
        self.git_in(&self.work, args)
    }

    /// Writes a file in the work tree, creating its directories.
    pub fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let target = self.work.join(path);
        fs::create_dir_all(target.parent().expect("parent")).expect("create dirs");
        fs::write(target, bytes).expect("write work-tree file");
    }

    /// Stages every change, commits and returns the new commit id (without
    /// pushing).
    pub fn commit_local(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.commit_staged(message)
    }

    /// Commits what is staged and returns the new commit id.
    pub fn commit_staged(&self, message: &str) -> String {
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.head()
    }

    /// Stages every change, commits, pushes the branch and returns the
    /// commit id.
    pub fn commit(&self, message: &str) -> String {
        let commit = self.commit_local(message);
        self.push();
        commit
    }

    /// Pushes the current branch to `origin`.
    pub fn push(&self) {
        let branch = self.git(&["rev-parse", "--abbrev-ref", "HEAD"]);
        self.git(&[
            "push",
            "-q",
            "--force",
            "origin",
            &format!("HEAD:refs/heads/{}", branch.trim()),
        ]);
    }

    /// The commit id of `HEAD` in the work tree.
    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

/// A Dalo team source as `dalo mcp` sees it: an inherited source read from
/// the committed tree of its Dalo checkout.
pub struct Team {
    /// The Dalo checkout, `~/.dalo/sources/<name>/checkout`.
    pub checkout: PathBuf,
    /// The inherited MCP source id (`dalo-<hash>`).
    pub id: String,
    /// The remote URL the approvals are bound to.
    pub url: String,
    remote: Remote,
}

impl Team {
    /// Writes a file in the checkout, creating its directories.
    pub fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        let target = self.checkout.join(path);
        fs::create_dir_all(target.parent().expect("parent")).expect("create dirs");
        fs::write(target, bytes).expect("write checkout file");
    }

    /// Removes a file from the checkout.
    pub fn remove(&self, path: &str) {
        fs::remove_file(self.checkout.join(path)).expect("remove checkout file");
    }

    /// Runs `git <args>` in the checkout with the builders' isolation.
    pub fn git(&self, args: &[&str]) -> String {
        self.remote.git_in(&self.checkout, args)
    }

    /// Stages every change in the checkout, commits and returns the new
    /// commit id; `dalo mcp` reads the new definitions at once.
    pub fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.head()
    }

    /// The commit id of `HEAD` in the checkout.
    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

pub fn state(env: &TestEnv) -> String {
    fs::read_to_string(env.default_store().join("state.toml")).unwrap_or_default()
}

pub fn store(env: &TestEnv) -> PathBuf {
    env.default_store()
}

/// The `reason` of an error document, or of the `error` problem of a
/// partial report: what a consumer reading only the document sees.
pub fn error_code(value: &Value) -> &str {
    if let Some(reason) = value["error"]["reason"].as_str() {
        return reason;
    }
    value["problems"]
        .as_array()
        .and_then(|problems| problems.iter().find(|problem| problem["code"] == "error"))
        .and_then(|problem| problem["reason"].as_str())
        .unwrap_or_default()
}

/// Whether `text` is snake_case: `^[a-z0-9]+(_[a-z0-9]+)*$`.
pub fn is_snake_case(text: &str) -> bool {
    !text.is_empty()
        && text.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Parses stderr as the one core error document
/// `{"error":{"code","message","reason"}}` and checks its fields.
pub fn error_document(stderr: &str) -> Value {
    let value: Value = serde_json::from_str(stderr)
        .unwrap_or_else(|error| panic!("stderr is not one JSON document ({error}): {stderr}"));
    let error = value["error"]
        .as_object()
        .unwrap_or_else(|| panic!("no error object: {stderr}"));
    assert_eq!(value.as_object().unwrap().len(), 1, "{stderr}");
    assert_eq!(error.len(), 3, "error keys: {stderr}");
    assert!(
        matches!(
            error["code"].as_str(),
            Some("expected_failure" | "unsafe_state" | "environment_problem")
        ),
        "{stderr}"
    );
    assert!(
        error["message"].as_str().is_some_and(|m| !m.is_empty()),
        "{stderr}"
    );
    assert!(
        error["reason"].as_str().is_some_and(is_snake_case),
        "{stderr}"
    );
    value
}

/// Checks the `dalo mcp --json` output contract and returns the exit code,
/// the document and stderr.
///
/// - A success prints one bare report with `schema_version` 1 and a
///   `problems` array on stdout, and nothing on stderr.
/// - A failure prints nothing on stdout and exactly one error document on
///   stderr; the document is returned.
/// - A partial result prints its report, which carries an `error` problem,
///   and the error document on stderr; the report is returned.
pub fn checked_json(args: &[&str], output: std::process::Output) -> (i32, Value, String) {
    let code = output.status.code().expect("exit code");
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("utf-8 stderr");
    if stdout.is_empty() {
        assert_ne!(code, 0, "{args:?}: a success prints its report\n{stderr}");
        return (code, error_document(&stderr), stderr);
    }
    let value: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("{args:?}: stdout is not JSON ({error}): {stdout}"));
    assert_eq!(value["schema_version"], 1, "{args:?}: {stdout}");
    let problems = value["problems"]
        .as_array()
        .unwrap_or_else(|| panic!("{args:?}: problems is not an array: {stdout}"));
    assert!(
        value.get("ok").is_none() && value.get("data").is_none(),
        "{args:?}: no envelope"
    );
    let failed = problems.iter().any(|problem| problem["code"] == "error");
    if code == 0 {
        assert_eq!(stderr, "", "{args:?}: --json keeps stderr empty on success");
        assert!(!failed, "{args:?}: {stdout}");
    } else {
        let error = error_document(&stderr);
        assert!(
            failed,
            "{args:?}: a partial report marks its error: {stdout}"
        );
        assert!(
            problems.iter().any(|problem| problem["code"] == "error"
                && problem["reason"] == error["error"]["reason"]),
            "{args:?}: {stdout}\n{stderr}"
        );
    }
    (code, value, stderr)
}

pub fn ok(env: &TestEnv, args: &[&str]) -> Value {
    let (code, value, err) = env.json(args);
    assert_eq!(code, 0, "{args:?}: {value:#}\n{err}");
    value
}

pub fn select_codex(env: &TestEnv, name: &str) {
    env.cmd()
        .args(["select", name, "--harness", "codex"])
        .assert()
        .success();
}

/// `dalo mcp --json sync --provider codex <args>`, which must succeed.
pub fn sync_codex(env: &TestEnv, args: &[&str]) -> Value {
    let mut all = vec!["sync", "--harness", "codex"];
    all.extend_from_slice(args);
    ok(env, &all)
}

/// `dalo mcp --json sync <args>`, checked for leaked canaries in the output
/// and in `state.toml`.
pub fn sync_json(env: &TestEnv, args: &[&str]) -> (i32, Value) {
    let mut all = vec!["sync"];
    all.extend_from_slice(args);
    let (code, value, stderr) = env.json(&all);
    let text = format!("{value}{stderr}{}", state(env));
    assert!(!text.contains(CANARY), "a canary leaked: {text}");
    (code, value)
}

/// The definition file `name` of the built-in local source.
pub fn definition(env: &TestEnv, name: &str) -> String {
    fs::read_to_string(
        env.default_store()
            .join(format!("local/servers/{name}.toml")),
    )
    .unwrap()
}

/// The Codex config entry `name` as JSON.
pub fn codex_entry(env: &TestEnv, name: &str) -> Value {
    let document: toml_edit::DocumentMut = codex_config(env).parse().unwrap();
    toml_to_json(document.as_item())["mcp_servers"][name].clone()
}

/// The entry `name` of a scope (an object with `entries`).
pub fn entry<'a>(scope: &'a Value, name: &str) -> &'a Value {
    scope["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no entry {name} in {scope:#}"))
}

pub fn settings(env: &TestEnv) -> PathBuf {
    env.claude_dir().join("settings.json")
}

pub fn toml_to_json(item: &toml_edit::Item) -> Value {
    fn value(item: &toml_edit::Value) -> Value {
        match item {
            toml_edit::Value::String(text) => json!(text.value()),
            toml_edit::Value::Integer(number) => json!(number.value()),
            toml_edit::Value::Float(number) => json!(number.value()),
            toml_edit::Value::Boolean(flag) => json!(flag.value()),
            toml_edit::Value::Datetime(time) => json!(time.value().to_string()),
            toml_edit::Value::Array(items) => Value::Array(items.iter().map(value).collect()),
            toml_edit::Value::InlineTable(table) => Value::Object(
                table
                    .iter()
                    .map(|(key, inner)| (key.to_owned(), value(inner)))
                    .collect(),
            ),
        }
    }
    match item {
        toml_edit::Item::Value(inner) => value(inner),
        toml_edit::Item::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, item)| (key.to_owned(), toml_to_json(item)))
                .collect(),
        ),
        toml_edit::Item::ArrayOfTables(tables) => Value::Array(
            tables
                .iter()
                .map(|table| {
                    Value::Object(
                        table
                            .iter()
                            .map(|(key, item)| (key.to_owned(), toml_to_json(item)))
                            .collect(),
                    )
                })
                .collect(),
        ),
        toml_edit::Item::None => Value::Null,
    }
}

pub fn codex_config(env: &TestEnv) -> String {
    fs::read_to_string(env.codex_config()).unwrap()
}

/// The harness `name` of a JSON document's `data.harnesses`.
pub fn harness<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|harness| harness["harness"] == name)
        .unwrap_or_else(|| panic!("no harness `{name}` in {value:#}"))
}

/// The entry `name` of any scope of the harness `harness`.
pub fn harness_entry<'a>(value: &'a Value, harness: &str, name: &str) -> &'a Value {
    value["harnesses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["harness"] == harness)
        .flat_map(|item| item["entries"].as_array().unwrap())
        .find(|entry| entry["name"] == name)
        .unwrap_or_else(|| panic!("no {harness} entry {name}: {value:#}"))
}
