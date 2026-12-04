//! Guarded, local `git` operations on the Dalo team checkouts behind
//! inherited sources. This is the only module of `dalo mcp` that runs `git`.
//! Every call reads a checkout that core Dalo cloned and updates: its status,
//! commits, trees, blobs and file history. No call fetches, clones or
//! pushes, and none writes to the repository.
//!
//! Every call runs through [`crate::mcp::process`] without a shell and carries the
//! same hardening:
//!
//! - `-c core.hooksPath=/dev/null -c core.fsmonitor=false -c gc.auto=0`, so
//!   no hook or fsmonitor of a team repository (or of the user's
//!   configuration) runs and an automatic gc never drops a commit dalo mcp
//!   still reads;
//! - `GIT_NO_REPLACE_OBJECTS=1`, so no replace ref changes what a commit or
//!   tree reads as;
//! - inherited variables that would redirect, rewrite or trace git are
//!   removed ([`REMOVED_ENV`] and every `GIT_TRACE*`): the repository and
//!   object locations (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_OBJECT_DIRECTORY`,
//!   ...), the ancestry and ref overrides (`GIT_SHALLOW_FILE`,
//!   `GIT_GRAFT_FILE`, `GIT_REPLACE_REF_BASE`, `GIT_QUARANTINE_PATH`) and
//!   `GIT_CONFIG`. A repository is always named explicitly through
//!   `GIT_DIR`, with `GIT_CEILING_DIRECTORIES` stopping the repository
//!   discovery above its working directory;
//! - the user's git configuration is honoured, the variables that carry it
//!   (`GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_PARAMETERS`,
//!   `GIT_CONFIG_COUNT`) included: the hardening `-c` options are appended
//!   after `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`, so they win over
//!   every configured value;
//! - object ids are validated first ([`CommitId`], [`is_object_id`]), and
//!   `--` or `--end-of-options` precedes positional arguments where git
//!   supports it.
//!
//! Defense in depth, as no call asks git for a remote: the transport is
//! restricted through the helper of core Dalo's Git calls, with a narrower
//! list (`GIT_ALLOW_PROTOCOL=https:ssh:file`, where `git:` is unauthenticated
//! and `ext::` and the other remote helpers run commands;
//! `GIT_PROTOCOL_FROM_USER=0`; `GIT_TERMINAL_PROMPT=0`), and `GIT_ASKPASS`
//! and `SSH_ASKPASS` are set to the empty value, which disables an askpass
//! program, `core.askPass` included. A remote access that git starts by
//! itself, such as a lazy fetch of an object a partial clone lacks, still
//! cannot run a remote helper or prompt.
//!
//! git's output is never printed or persisted. On a timeout the runner
//! terminates Git and its process group.

mod validate;

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use validate::{CommitId, is_object_id};

use crate::mcp::error::{Error, Result};
use crate::mcp::process::{
    DEFAULT_MAX_OUTPUT, Exit, Invocation, Output, ProcessRunner, RunError, find_program,
};
use crate::mcp::store::Environment;

/// Timeout of the local calls.
pub const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
/// The protocols git may use (defense in depth; no call asks git for a
/// remote).
pub const ALLOWED_PROTOCOLS: &str = "https:ssh:file";

/// The configuration overrides of every call.
const HARDENING: [&str; 6] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "gc.auto=0",
];

/// Inherited variables removed from every call, besides every variable
/// whose name starts with `GIT_TRACE`.
pub const REMOVED_ENV: [&str; 15] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_CEILING_DIRECTORIES",
    "GIT_SHALLOW_FILE",
    "GIT_GRAFT_FILE",
    "GIT_REPLACE_REF_BASE",
    "GIT_QUARANTINE_PATH",
    "GIT_CONFIG",
    "GIT_CURL_VERBOSE",
];
/// The prefix of git's trace variables (`GIT_TRACE`, `GIT_TRACE2_EVENT`,
/// `GIT_TRACE_PACKFILE`, ...), all removed from every call.
const TRACE_PREFIX: &str = "GIT_TRACE";

/// One entry of a non-recursive `ls-tree -z --long` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// The mode, such as `100644`, `100755`, `120000`, `160000` or `040000`.
    pub mode: String,
    /// The object type: `blob`, `tree` or `commit`.
    pub kind: String,
    /// The object id (40 or 64 hex characters).
    pub oid: String,
    /// The size of a blob, in bytes; `None` for a tree or a gitlink.
    pub size: Option<u64>,
    /// The raw name bytes.
    pub name: Vec<u8>,
}

/// The located `git` binary and the `PATH` it runs with.
#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    path: Option<OsString>,
    /// Variables set (`Some`) or removed (`None`) on every call, to isolate
    /// git's configuration in tests.
    #[cfg(test)]
    extra_env: Vec<(OsString, Option<OsString>)>,
}

impl Git {
    /// Finds `git` on the `PATH` dalo mcp was given. Nothing is run.
    pub fn locate(env: &Environment) -> Result<Self> {
        let program =
            find_program(env.path.as_deref(), OsStr::new("git")).ok_or(Error::GitNotFound)?;
        Ok(Self {
            program,
            path: env.path.clone(),
            #[cfg(test)]
            extra_env: Vec::new(),
        })
    }

    /// The hardened invocation of every call. `cwd` is a directory dalo-mcp
    /// controls; with `git_dir`, the call works on that repository.
    fn invocation(&self, cwd: &Path, git_dir: Option<&Path>) -> Invocation {
        let ceiling = cwd.parent().unwrap_or(cwd);
        let mut invocation = Invocation::new(&self.program)
            .args(HARDENING)
            .current_dir(cwd)
            .timeout(LOCAL_TIMEOUT);
        for name in REMOVED_ENV {
            invocation = invocation.env_remove(name);
        }
        for (name, _) in std::env::vars_os() {
            if name
                .to_str()
                .is_some_and(|name| name.starts_with(TRACE_PREFIX))
            {
                invocation = invocation.env_remove(name);
            }
        }
        invocation = invocation
            .env("GIT_CEILING_DIRECTORIES", ceiling)
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env_remove("SSH_ASKPASS_REQUIRE")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        if let Some(dir) = git_dir {
            invocation = invocation.env("GIT_DIR", dir);
        }
        #[cfg(test)]
        for (name, value) in &self.extra_env {
            invocation = match value {
                Some(value) => invocation.env(name, value),
                None => invocation.env_remove(name),
            };
        }
        invocation
    }

    fn run(&self, operation: &'static str, invocation: Invocation, cap: usize) -> Result<Output> {
        let runner = ProcessRunner {
            timeout: LOCAL_TIMEOUT,
            max_output: cap,
        };
        runner
            .run_git(&invocation, self.path.as_deref(), ALLOWED_PROTOCOLS)
            .map_err(|error| match error {
                RunError::NotFound { .. } => Error::GitNotFound,
                RunError::Timeout { .. } => Error::GitTimeout { operation },
                RunError::Spawn { .. } => Error::GitFailed {
                    operation,
                    status: "cannot start".to_owned(),
                },
            })
    }

    fn run_ok(&self, operation: &'static str, invocation: Invocation) -> Result<Output> {
        let output = self.run(operation, invocation, DEFAULT_MAX_OUTPUT)?;
        if output.success() {
            Ok(output)
        } else {
            Err(failure(operation, &output))
        }
    }

    /// Inspect tracked checkout changes without refreshing the shared index,
    /// executing fsmonitor hooks or descending into submodules.
    pub fn checkout_dirty(&self, checkout: &Path) -> Result<bool> {
        let output = self.run_ok(
            "status",
            self.invocation(checkout, Some(&checkout.join(".git")))
                .args(["--no-optional-locks", "--work-tree"])
                .arg(checkout)
                .args([
                    "status",
                    "--porcelain=v2",
                    "--untracked-files=no",
                    "--ignore-submodules=all",
                ]),
        )?;
        Ok(output.truncated || !output.stdout.is_empty())
    }

    /// Resolves `rev` to a commit in the repository at `git_dir`; `None`
    /// when it does not name one.
    pub fn rev_parse_commit(&self, git_dir: &Path, rev: &str) -> Result<Option<CommitId>> {
        let invocation = self
            .invocation(work_dir(git_dir), Some(git_dir))
            .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(format!("{rev}^{{commit}}"));
        let output = self.run("rev-parse", invocation, DEFAULT_MAX_OUTPUT)?;
        match output.exit {
            Exit::Code(0) => Ok(CommitId::parse(
                String::from_utf8_lossy(&output.stdout).trim(),
            )),
            Exit::Code(1) => Ok(None),
            _ => Err(failure("rev-parse", &output)),
        }
    }

    /// Whether `ancestor` is reachable from `descendant`; also `false` when
    /// `ancestor` is no longer in the repository (a rewritten history).
    pub fn is_ancestor(
        &self,
        git_dir: &Path,
        ancestor: &CommitId,
        descendant: &CommitId,
    ) -> Result<bool> {
        let invocation = self
            .invocation(work_dir(git_dir), Some(git_dir))
            .args(["merge-base", "--is-ancestor", "--end-of-options"])
            .arg(ancestor.to_string())
            .arg(descendant.to_string());
        let output = self.run("merge-base", invocation, DEFAULT_MAX_OUTPUT)?;
        match output.exit {
            Exit::Code(0) => Ok(true),
            Exit::Code(1 | 128) => Ok(false),
            _ => Err(failure("merge-base", &output)),
        }
    }

    /// Lists the tree `<commit>:<dir>` non-recursively, with the size of
    /// every blob (`--long`, so no blob needs a call of its own to be
    /// sized); an empty `dir` is the root tree.
    pub fn ls_tree(&self, git_dir: &Path, commit: &CommitId, dir: &str) -> Result<Vec<TreeEntry>> {
        let output = self.run_ok(
            "ls-tree",
            self.invocation(work_dir(git_dir), Some(git_dir))
                .args(["ls-tree", "-z", "--long", "--end-of-options"])
                .arg(format!("{commit}:{dir}")),
        )?;
        if output.truncated {
            return Err(Error::GitFailed {
                operation: "ls-tree",
                status: "listing too large".to_owned(),
            });
        }
        parse_ls_tree(&output.stdout).ok_or(Error::GitFailed {
            operation: "ls-tree",
            status: "unexpected output".to_owned(),
        })
    }

    /// Reads a blob of at most `max` bytes; `None` when it is larger.
    pub fn read_blob(&self, git_dir: &Path, oid: &str, max: usize) -> Result<Option<Vec<u8>>> {
        let oid = checked_oid(oid, "cat-file")?;
        let output = self.run(
            "cat-file",
            self.invocation(work_dir(git_dir), Some(git_dir))
                .args(["cat-file", "blob", oid]),
            max.saturating_add(1),
        )?;
        if !output.success() {
            return Err(failure("cat-file", &output));
        }
        Ok((!output.truncated && output.stdout.len() <= max).then_some(output.stdout))
    }

    /// The blob ids that the file at `path` had in the history of every ref
    /// of the repository at `git_dir`, newest first and without duplicates
    /// (regular-file blobs only; a deletion adds none). Merges are compared
    /// with each parent and no history is simplified, so every version of
    /// the file that any reachable commit holds is listed. The user's
    /// `log.follow` and `log.showSignature` are turned off, and
    /// `log.diffMerges` is pinned to `separate` (a combined form would print
    /// merges as `::` lines, which carry no per-parent pair and would hide a
    /// version only a merge holds); renames are not followed.
    pub fn file_versions(&self, git_dir: &Path, path: &str) -> Result<Vec<String>> {
        let output = self.run_ok(
            "log",
            self.invocation(work_dir(git_dir), Some(git_dir))
                .args([
                    "-c",
                    "log.follow=false",
                    "-c",
                    "log.showSignature=false",
                    "-c",
                    "log.diffMerges=separate",
                    "log",
                    "--all",
                    "--full-history",
                    "-m",
                    "--root",
                    "--no-renames",
                    "--no-abbrev",
                    "--no-color",
                    "--raw",
                    "--format=",
                    "--",
                ])
                .arg(format!(":(literal){path}")),
        )?;
        if output.truncated {
            return Err(Error::GitFailed {
                operation: "log",
                status: "listing too large".to_owned(),
            });
        }
        Ok(parse_raw_versions(&output.stdout))
    }
}

/// The working directory of a call on a repository: the directory that
/// holds its git directory.
fn work_dir(git_dir: &Path) -> &Path {
    git_dir.parent().unwrap_or(git_dir)
}

fn checked_oid<'a>(oid: &'a str, operation: &'static str) -> Result<&'a str> {
    if is_object_id(oid) {
        Ok(oid)
    } else {
        Err(Error::GitFailed {
            operation,
            status: "invalid object id".to_owned(),
        })
    }
}

/// Maps a failed call to its error; git's output is never part of it.
fn failure(operation: &'static str, output: &Output) -> Error {
    Error::GitFailed {
        operation,
        status: match output.exit {
            Exit::Code(code) => format!("exit status {code}"),
            Exit::Signal(signal) => format!("signal {signal}"),
            Exit::Unknown => "unknown status".to_owned(),
        },
    }
}

/// The blob ids of `log --raw --no-abbrev` output, newest first and without
/// duplicates: of every `:<src mode> <dst mode> <src oid> <dst oid>
/// <status>\t<path>` line, the destination blob, then the source blob, when
/// its mode is a regular file (`100644` or `100755`) and it is not the null
/// id. Any other line is skipped.
fn parse_raw_versions(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut versions: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(meta) = line
            .strip_prefix(':')
            .and_then(|rest| rest.split_once('\t'))
            .map(|(meta, _)| meta)
        else {
            continue;
        };
        let parts: Vec<&str> = meta.split(' ').collect();
        let [src_mode, dst_mode, src_oid, dst_oid, _status] = parts[..] else {
            continue;
        };
        for (mode, oid) in [(dst_mode, dst_oid), (src_mode, src_oid)] {
            let regular = matches!(mode, "100644" | "100755");
            let null = oid.bytes().all(|byte| byte == b'0');
            if regular && !null && is_object_id(oid) && !versions.iter().any(|seen| seen == oid) {
                versions.push(oid.to_owned());
            }
        }
    }
    versions
}

/// Parses `ls-tree -z --long` output:
/// `<mode> SP <type> SP <oid> SP+ <size> TAB <name> NUL`, where the size is
/// right-aligned with spaces and `-` for a tree or a gitlink.
fn parse_ls_tree(bytes: &[u8]) -> Option<Vec<TreeEntry>> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
        .map(|record| {
            let tab = record.iter().position(|byte| *byte == b'\t')?;
            let (meta, name) = (&record[..tab], &record[tab + 1..]);
            let meta = std::str::from_utf8(meta).ok()?;
            let mut parts = meta.split(' ').filter(|part| !part.is_empty());
            let (mode, kind, oid, size) =
                (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
            if parts.next().is_some() || !is_object_id(oid) || name.is_empty() {
                return None;
            }
            let size = match (kind, size) {
                ("blob", size) => Some(size.parse().ok()?),
                (_, "-") => None,
                _ => return None,
            };
            Some(TreeEntry {
                mode: mode.to_owned(),
                kind: kind.to_owned(),
                oid: oid.to_owned(),
                size,
                name: name.to_vec(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
