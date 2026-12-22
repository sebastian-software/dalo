//! Command-line definitions, dispatch and rendering.
//!
//! Mutating commands (`init`, `source add`, `source
//! remove`, `select`, `unselect`, `approve`, `accept-risk`, `revoke`, `sync`,
//! `unmanage`, `adopt --apply`, `uninstall --apply`, `bind`, `unbind`) take
//! the store lock,
//! then read `config.toml`, then write; each creates a missing display-hash
//! key (`.hash-key`) under the lock. `login` takes the store lock only while
//! it starts or cancels a login and writes only in `logins/`. Read-only
//! commands (`resolve`, `source list`, `inventory`, `status`, `doctor`,
//! `next`, `adopt` and `uninstall` without `--apply`) and every `--dry-run`
//! take no lock and write nothing in the store. The `assistant` commands write only
//! the `dalo-mcp` skill in the Dalo store's local source.

mod approval;
mod assistant;
mod binding;
mod target;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use serde_json::{Value, json};

use crate::mcp::adopt::{VarChoice, adopt};
use crate::mcp::config::{
    Config, Harness, HarnessSet, LOCAL_SOURCE_ID, Selection, SourceEntry, SourceOrigin,
};
use crate::mcp::definition::is_valid_name;
use crate::mcp::doctor::{DoctorOptions, doctor};
use crate::mcp::error::{Error, Result, TargetError};
use crate::mcp::hashkey;
use crate::mcp::inventory::{InventoryOptions, inventory};
use crate::mcp::next::next;
use crate::mcp::output::display;
use crate::mcp::output::{Report, Ui};
use crate::mcp::resolver::ServerResolution;
use crate::mcp::source::{
    SourceSpec, SpecOrigin, is_available, load_resolution, load_snapshots, offered_names, scan,
    source_specs, user_spec,
};
use crate::mcp::status::{StatusOptions, status};
use crate::mcp::store::{self, Environment, StoreLock, StorePaths};
use crate::mcp::suggest::{did_you_mean, suggest};
use crate::mcp::sync::{SyncOptions, sync, unmanage};
use crate::mcp::uninstall::{UninstallOptions, uninstall};

/// Manage MCP server definitions once and sync them into every coding-agent
/// harness.
#[derive(Debug, Parser)]
#[command(
    name = "mcp",
    version,
    about = "Manage MCP server definitions across linked agents",
    long_about = None,
    arg_required_else_help = true,
    after_help = "Examples:\n  dalo mcp init\n  dalo mcp source add ~/team-mcp --id team --priority 10\n  \
                  dalo mcp approve github --expect <definition_hash>\n  \
                  dalo mcp select github --provider claude\n  dalo mcp select --all-from team\n  \
                  dalo mcp resolve --json\n  \
                  dalo mcp inventory\n  dalo mcp adopt claude:user:github codex:user:github\n  \
                  dalo mcp sync --dry-run\n  dalo mcp status --auth\n  \
                  dalo mcp bind github --headers-helper ~/.local/bin/github-headers --dry-run\n  \
                  dalo mcp login linear --provider claude\n  dalo mcp doctor\n  dalo mcp next\n  \
                  dalo mcp unmanage github --provider codex\n  dalo mcp uninstall\n  \
                  dalo mcp assistant status\n  dalo mcp assistant install --dry-run"
)]
pub struct Cli {
    /// Configuration-root target ID; repeat to select several targets.
    #[arg(long = "target", global = true, conflicts_with = "all_targets")]
    pub targets: Vec<String>,
    /// Explicitly include every registered target, including compatibility roots.
    #[arg(long, global = true)]
    pub all_targets: bool,
    /// Store directory. Overrides the default `~/.dalo/mcp`.
    #[arg(long, global = true, value_name = "PATH")]
    pub store: Option<PathBuf>,
    /// Print one JSON document on stdout; warnings stay on stderr.
    #[arg(long, global = true)]
    pub json: bool,
    /// Show what a mutating command would do without taking the lock or
    /// writing anything.
    #[arg(long, global = true)]
    pub dry_run: bool,
    /// The command.
    #[command(subcommand)]
    pub command: Command,
}

/// The dalo mcp commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Register and inspect independent provider configuration roots.
    Target {
        /// Registry operation (Codex in-file named profiles are separate).
        #[command(subcommand)]
        command: target::TargetCommand,
    },
    /// Create the store, or complete a partial one. Idempotent.
    Init,
    /// Manage definition sources.
    Source {
        /// The source command.
        #[command(subcommand)]
        command: SourceCommand,
    },
    /// Select a server for the default roots or explicitly chosen targets.
    Select {
        /// Explicit source ID, required for inherited source collisions. The ID
        /// of a Dalo team source names its inherited source.
        #[arg(long, conflicts_with = "all_from")]
        source: Option<String>,
        /// The server name.
        #[arg(required_unless_present = "all_from")]
        server: Option<String>,
        /// Filter by provider. Repeat for several. With no target flag, filter the default roots.
        /// Use --target for specific roots or --all-targets for every registered root.
        /// The store saves the registered target IDs selected at invocation.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harnesses: Vec<Harness>,
        /// Select every server this source offers that is not selected yet,
        /// within the chosen target scope. Existing selections are kept as they are.
        /// The ID of a Dalo team source names its inherited source.
        #[arg(long, value_name = "SOURCE", conflicts_with_all = ["server", "harnesses"])]
        all_from: Option<String>,
    },
    /// Approve a server's definition from an inherited Dalo source.
    ///
    /// The approval binds its `definition_hash`; `--dry-run` shows the approval
    /// view (including a Codex tool approval policy) and the hash to pass.
    /// This replaces any earlier approval for the same source and server.
    Approve {
        /// The server name.
        server: String,
        /// The inherited Dalo source, or the ID of its Dalo team source; by
        /// default the source of the winning definition.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
        /// The `definition_hash` from the preview; required without
        /// `--dry-run`.
        #[arg(long, value_name = "HASH")]
        expect: Option<String>,
    },
    /// Accept the audit findings of an inherited definition.
    ///
    /// The acceptance binds the `definition_hash` and the findings; it does
    /// not approve the definition.
    AcceptRisk {
        /// The server name.
        server: String,
        /// Why the risk is acceptable (at most 500 characters, no secrets;
        /// it is stored, never shown).
        #[arg(long, value_name = "TEXT")]
        reason: String,
        /// The `definition_hash` from the preview; required without
        /// `--dry-run`.
        #[arg(long, value_name = "HASH")]
        expect: Option<String>,
    },
    /// Revoke the approvals of a server from an inherited Dalo source.
    ///
    /// The next sync removes managed entries, or disables a Codex user-scope
    /// local-policy entry while retaining its connection and machine-local
    /// approvals. No lower definition takes its place.
    Revoke {
        /// The server name.
        server: String,
        /// The inherited Dalo source, or the ID of its Dalo team source; by
        /// default the source of the winning definition.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
    },
    /// Remove a selection.
    Unselect {
        /// The server name.
        server: String,
    },
    /// Resolve every selection against the sources (read-only).
    Resolve,
    /// List every MCP server entry dalo mcp can read (read-only).
    ///
    /// Entries of every harness scope are classified against the write state,
    /// with duplicates and conflicts; entry content is redacted. Codex
    /// local-policy approval output is a safe user-layer observation, not a
    /// global policy claim.
    Inventory {
        /// List only roots for this provider. Repeat for several.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harnesses: Vec<Harness>,
    },
    /// Adopt existing harness entries as dalo mcp definitions.
    ///
    /// Each name becomes one definition in the `local` source: every env and
    /// header literal becomes a variable reference. Without `--apply` this is a
    /// read-only preview.
    Adopt {
        /// Manage only the Codex connection; preserve machine-local approval
        /// rules. Codex user scope only; project layers may add policy, but
        /// the observed user-layer policy is never claimed globally effective
        /// or applied to Claude Code. The adoption preview and expected hash
        /// bind the connection and observed policy; stored hashes and later
        /// connection drift exclude policy. Policy ownership conflicts are refused.
        #[arg(long)]
        local_policy: bool,
        /// The entries, as `[<target>@]<harness>:<scope>:<name>` with the
        /// scope `user` or `project`. Same-named origins share one definition;
        /// qualify ambiguous origins when selecting several targets.
        #[arg(required = true, value_name = "[TARGET@]HARNESS:SCOPE:NAME")]
        entries: Vec<target::TargetEntryRef>,
        /// Write the definition and the selection and take the entries over.
        /// Needs an `--expect` per entry; with `--dry-run` it previews.
        #[arg(long)]
        apply: bool,
        /// The display hash of an entry from the preview; required for every
        /// entry with `--apply`.
        #[arg(
            long = "expect",
            value_name = "[TARGET@]HARNESS:SCOPE:NAME=DISPLAY_HASH"
        )]
        expect: Vec<target::TargetExpect>,
        /// Keep this env literal as a value instead of a variable reference
        /// (env only, and only when it does not look like a secret).
        #[arg(long = "keep-literal", value_name = "NAME")]
        keep_literal: Vec<String>,
        /// The variable of a replaced header literal, by native field, such
        /// as `headers.Authorization=GITHUB_TOKEN`.
        #[arg(long = "var", value_name = "FIELD=NAME")]
        vars: Vec<VarChoice>,
        /// Adopt a project-scope entry into the user scope; the project entry
        /// is left as it is.
        #[arg(long)]
        to_user_scope: bool,
        /// The origin whose content wins a conflict, as
        /// `[<target>@]<harness>:<scope>`. Qualify ambiguous roots.
        #[arg(long, value_name = "[TARGET@]HARNESS:SCOPE")]
        from: Option<target::TargetPlace>,
        /// Use OAuth instead of the static header.
        #[arg(long, conflicts_with = "oauth_supported")]
        prefer_oauth: bool,
        /// Keep the bearer token and declare that the server supports OAuth.
        #[arg(long)]
        oauth_supported: bool,
        /// Accept that rewriting an OAuth-capable Claude Code entry clears its
        /// stored tokens and client secret.
        #[arg(long)]
        accept_relogin: bool,
        /// The variable that holds the OAuth client secret (required when a
        /// rewritten Claude Code entry has `oauth.clientId`).
        #[arg(long, value_name = "NAME")]
        client_secret_env: Option<String>,
        /// Accept a variable whose value differs from the literal it
        /// replaces; the literal is unrecoverable after apply.
        #[arg(long)]
        allow_env_mismatch: bool,
        /// Accept a variable that is unset or empty; the literal is
        /// unrecoverable after apply.
        #[arg(long)]
        allow_missing_env: bool,
        /// Set `transport.allow_insecure_http` for a non-loopback HTTP
        /// candidate and include the cleartext warning in the report.
        #[arg(long)]
        allow_insecure_http: bool,
    },
    /// Write the selected servers to user-scope configuration roots.
    Sync {
        /// Sync only roots for this provider. Repeat for several.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harnesses: Vec<Harness>,
        /// Accept the current harness entry of this server as managed
        /// (resolves Drift and Collision); repeat for several.
        #[arg(long = "take-over", value_name = "SERVER")]
        take_over: Vec<String>,
        /// Manage the recorded entries at the newly resolved harness file,
        /// for example after `CODEX_HOME` or `CLAUDE_CONFIG_DIR` changed. The
        /// old file is not edited.
        #[arg(long)]
        relocate: bool,
    },
    /// Show the state of each server per harness (read-only).
    ///
    /// Lists the desired, recorded and actual state, the operation the next
    /// sync would run and the missing variables.
    Status {
        /// Also query the login state; for Claude Code this runs `claude mcp
        /// get`, which connects to each OAuth server.
        #[arg(long)]
        auth: bool,
        /// Include only roots for this provider. Repeat for several.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harnesses: Vec<Harness>,
        /// Only these servers. Without them, every selected or managed one.
        #[arg(value_name = "SERVER")]
        names: Vec<String>,
    },
    /// Log a server in to a harness through OAuth without a local browser.
    ///
    /// Starts `claude mcp login` or `codex mcp login` in the background and
    /// shows the authorization URL; the login waits for five minutes. A
    /// browser on this machine completes it by itself. From another machine
    /// the browser ends on a localhost page it cannot open: pass the address
    /// of that page with `--callback-stdin`. Calling it again shows the
    /// running login.
    Login {
        /// The entry name in the harness.
        server: String,
        /// Log in to this provider's default root, or infer the provider from one --target.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harness: Option<Harness>,
        /// Read the callback URL from stdin and deliver it to the waiting
        /// login. It holds a one-time code, so it is never taken as an
        /// argument and never shown.
        #[arg(long, conflicts_with_all = ["check", "cancel"])]
        callback_stdin: bool,
        /// Show where the login stands (read-only). Right after a successful
        /// login the provider CLI also checks the connection, which for
        /// Claude Code contacts the server.
        #[arg(long, conflicts_with = "cancel")]
        check: bool,
        /// With `--check`: wait up to this many seconds (1-300) until the
        /// login has ended. A success is then checked like with `--check`
        /// alone, which may contact the server.
        #[arg(
            long,
            value_name = "SECONDS",
            requires = "check",
            // `requires` does not apply next to a flag that conflicts with
            // `--check`.
            conflicts_with_all = ["callback_stdin", "cancel"],
            value_parser = clap::value_parser!(u64).range(1..=300)
        )]
        wait: Option<u64>,
        /// End the waiting login.
        #[arg(long)]
        cancel: bool,
    },
    /// Check the store, the harnesses and the managed entries (read-only).
    ///
    /// Exits 1 when a check is at `error`.
    Doctor {
        /// Also query the login state of managed entries; like `status
        /// --auth`, for Claude Code this connects to each OAuth server.
        #[arg(long)]
        auth: bool,
    },
    /// Recommend one next step and its command (read-only).
    ///
    /// Runs no provider CLI.
    Next,
    /// Stop managing every harness entry.
    ///
    /// Removes the entries dalo mcp created, releases adopted ones, and leaves
    /// drifted ones. Without `--apply` this is a read-only preview.
    Uninstall {
        /// Act: edit the harness configs and the state; with `--dry-run` it
        /// previews.
        #[arg(long)]
        apply: bool,
        /// Afterwards delete the known store files (config, state, `local/`,
        /// `sources/`, `.hash-key`, ...) inside the store root; this cannot
        /// be undone. The `dalo-mcp` skill is not touched; `assistant
        /// uninstall` removes it.
        #[arg(long)]
        purge: bool,
        /// With `--purge` when `local/` is a Git repository: delete it too,
        /// unpushed work included.
        #[arg(long, requires = "purge")]
        include_local_repo: bool,
    },
    /// Install, check or remove the bundled `dalo-mcp` agent skill.
    ///
    /// The skill lives in the Dalo store's local source; `dalo sync` links it
    /// into every target.
    Assistant {
        /// The assistant command.
        #[command(subcommand)]
        command: AssistantSubcommand,
    },
    /// Bind a selected, approved HTTP server to a header helper.
    ///
    /// The credential binding in `bindings.toml` is local to this machine: the next sync
    /// writes Claude Code `headersHelper` and Codex `http_headers_helper`
    /// in place of the definition's environment-based auth. `--target`
    /// binds only those targets; without it, every target that selects the
    /// server and has a helper setting. `--from-harness` takes each
    /// target's helper from its existing same-name entry instead. Dalo
    /// never runs the helper; both clients give it a fixed 10 s per
    /// connection. Never syncs.
    #[command(after_help = binding::BIND_EXAMPLES)]
    Bind {
        /// The server name.
        server: String,
        /// The absolute path of the helper. It must be executable, print one
        /// JSON object of header names to string values on stdout, and exit
        /// 0; it gets no stdin.
        #[arg(
            long = "headers-helper",
            value_name = "PATH",
            required_unless_present = "from_harness",
            conflicts_with = "from_harness"
        )]
        headers_helper: Option<PathBuf>,
        /// An argument for the helper; repeat for several. Passed verbatim,
        /// never expanded by a shell.
        #[arg(
            long = "arg",
            value_name = "ARG",
            allow_hyphen_values = true,
            requires = "headers_helper"
        )]
        args: Vec<String>,
        /// Take each target's helper from its existing same-name entry: the
        /// user scope (Claude Code `headersHelper` or `headers_helper`, Codex
        /// `http_headers_helper`), or a Claude Code local-scope entry, never
        /// a project's `.mcp.json`.
        #[arg(long = "from-harness")]
        from_harness: bool,
    },
    /// Remove the credential binding of a server on this machine.
    ///
    /// The next sync renders the definition's environment-based auth again.
    /// `--target` removes only those targets. Never syncs.
    #[command(after_help = binding::UNBIND_EXAMPLES)]
    Unbind {
        /// The server name.
        server: String,
    },
    /// Stop managing a server's harness entries.
    ///
    /// Those harnesses are dropped from its selection; the entries are left
    /// as they are.
    Unmanage {
        /// The server name.
        server: String,
        /// Include only roots for this provider. Repeat for several.
        #[arg(
            long = "provider",
            alias = "harness",
            value_enum,
            value_name = "PROVIDER"
        )]
        harnesses: Vec<Harness>,
    },
}

/// The `assistant` subcommands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Subcommand)]
pub enum AssistantSubcommand {
    /// Write `local/skills/dalo-mcp`, or update its unmodified earlier
    /// version; a modified or foreign folder is refused.
    Install,
    /// Show the state of the skill (read-only).
    Status,
    /// Remove the unmodified skill; a modified or foreign folder is refused.
    Uninstall,
}

/// The `source` subcommands.
#[derive(Debug, Subcommand)]
pub enum SourceCommand {
    /// Register a local directory with `servers/<name>.toml` files.
    Add {
        /// The source root; `~` and relative paths are resolved and stored
        /// canonically.
        path: PathBuf,
        /// The source id (neutral name rule).
        #[arg(long)]
        id: String,
        /// Lower numbers win among directory sources, as for skill sources. Use a unique number of 1 or more; the built-in local source has 0 and wins over every other directory source. A server that an inherited Dalo team source also offers needs an explicit `dalo mcp select --source`.
        #[arg(long)]
        priority: u32,
    },
    /// List MCP sources from the winning priority down (read-only).
    #[command(
        long_about = "List MCP sources from the winning priority down. Lower numbers win among directory sources, as for skill sources. The built-in local source has priority 0 and wins over every other directory source; custom sources start at 1. Inherited Dalo team sources come last: a server that one of them also offers needs an explicit `dalo mcp select --source`."
    )]
    List,
    /// Unregister a directory source. The built-in `local` source and
    /// inherited Dalo sources cannot be removed here.
    Remove {
        /// The source id.
        id: String,
    },
}

const SOURCE_PRIORITY_NOTE: &str = "Lower numbers win among directory sources, as for skill sources. The built-in local source has priority 0 and wins over every other directory source; custom sources start at 1. A server that an inherited Dalo team source also offers needs an explicit `dalo mcp select --source`.";

/// Runs `run` with a fresh warning list and prints what it collected.
fn with_warnings<T>(ui: &mut Ui<'_>, run: impl FnOnce(&mut Vec<String>) -> T) -> T {
    let mut warnings = Vec::new();
    let result = run(&mut warnings);
    for warning in &warnings {
        ui.warn(warning);
    }
    result
}

/// Runs a parsed command line: prints its report on `out` and its text
/// warnings on `err`, and returns its error for the caller to render as
/// every core error is rendered. A partial result prints its report and
/// returns its error.
pub fn execute(
    cli: &Cli,
    env: &Environment,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> crate::error::DaloResult<()> {
    let mut ui = Ui::new(cli.json, out, err);
    match dispatch(cli, env, &mut ui) {
        Ok((report, error)) => ui.finish(&report, error),
        Err(error) => Err(error.into()),
    }
}

/// Runs a parsed command line in this process with injected writers and
/// renders an error on `err` as the binary does; returns the exit code.
/// Commands in messages name the Dalo store that holds `--store`.
#[cfg(test)]
pub(crate) fn run_in_process(
    cli: &Cli,
    env: &Environment,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    match execute(cli, env, out, err) {
        Ok(()) => 0,
        Err(error) => {
            crate::cli::write_error(
                &error,
                cli.json,
                cli.store.as_deref().and_then(Path::parent),
                err,
            );
            error.exit_code() as u8
        }
    }
}

fn dispatch(cli: &Cli, env: &Environment, ui: &mut Ui<'_>) -> Result<(Report, Option<Error>)> {
    target::dispatch(cli, env, ui)
}

fn dispatch_one(
    cli: &Cli,
    env: &Environment,
    ui: &mut Ui<'_>,
    paths: StorePaths,
) -> Result<(Report, Option<Error>)> {
    let command = &cli.command;
    let read_only = matches!(
        command,
        Command::Resolve
            | Command::Inventory { .. }
            | Command::Status { .. }
            | Command::Doctor { .. }
            | Command::Next
            | Command::Assistant {
                command: AssistantSubcommand::Status
            }
            | Command::Source {
                command: SourceCommand::List
            }
    );
    if read_only && cli.dry_run {
        ui.warn("--dry-run has no effect on read-only commands");
    }
    // Every command a report suggests carries the user's store flag and the
    // target this run is on.
    let recovery = crate::mcp::next::Recovery::new(
        cli.store.as_deref().and_then(Path::parent),
        env,
        paths.target.as_ref(),
    );
    if let Command::Assistant { command } = command {
        return assistant::run(&paths, &recovery.untargeted(), *command, cli.dry_run);
    }
    let dry_run = cli.dry_run;
    let report = match command {
        Command::Target { .. }
        | Command::Login { .. }
        | Command::Bind { .. }
        | Command::Unbind { .. } => {
            unreachable!("handled in the target dispatch")
        }
        Command::Sync {
            harnesses,
            take_over,
            relocate,
        } => {
            let options = SyncOptions {
                dry_run,
                harnesses: harnesses.iter().copied().collect(),
                take_over: take_over.iter().cloned().collect(),
                relocate: *relocate,
                recovery,
                ..SyncOptions::default()
            };
            return with_warnings(ui, |warnings| sync(&paths, env, &options, warnings));
        }
        Command::Adopt { .. } => {
            let options = target::adoption_options(cli, env);
            return with_warnings(ui, |warnings| adopt(&paths, env, &options, warnings));
        }
        Command::Status {
            auth,
            harnesses,
            names,
        } => {
            let options = StatusOptions {
                harnesses: harnesses.iter().copied().collect(),
                names: names.iter().cloned().collect(),
                auth: *auth,
                var: None,
                recovery: recovery.clone(),
            };
            with_warnings(ui, |warnings| status(&paths, env, &options, warnings))
        }
        Command::Doctor { auth } => {
            return with_warnings(ui, |warnings| {
                let options = DoctorOptions {
                    auth: *auth,
                    recovery: recovery.clone(),
                };
                doctor(&paths, env, &options, warnings)
            });
        }
        Command::Next => with_warnings(ui, |warnings| {
            next(
                &paths,
                env,
                cli.store.as_deref().and_then(Path::parent),
                warnings,
            )
        }),
        Command::Uninstall {
            apply,
            purge,
            include_local_repo,
        } => {
            let options = UninstallOptions {
                apply: *apply,
                dry_run,
                purge: *purge,
                include_local_repo: *include_local_repo,
                recovery: recovery.clone(),
            };
            return with_warnings(ui, |warnings| uninstall(&paths, env, &options, warnings));
        }
        Command::Unmanage { server, harnesses } => {
            let harnesses = harnesses.iter().copied().collect();
            with_warnings(ui, |warnings| {
                unmanage(&paths, server, &harnesses, dry_run, warnings)
            })
        }
        Command::Inventory { harnesses } => {
            let options = InventoryOptions {
                harnesses: harnesses.iter().copied().collect(),
                recovery: recovery.clone(),
            };
            with_warnings(ui, |warnings| inventory(&paths, env, &options, warnings))
        }
        Command::Init => init(&paths, ui, dry_run),
        Command::Source { command } => match command {
            SourceCommand::Add { path, id, priority } => {
                source_add(&paths, env, ui, path, id, *priority, dry_run)
            }
            SourceCommand::List => source_list(&paths),
            SourceCommand::Remove { id } => source_remove(&paths, ui, id, dry_run),
        },
        Command::Select {
            source,
            server,
            harnesses,
            all_from,
        } => match (source_id(&paths, all_from.as_deref()), server) {
            (Some(id), _) => approval::select_all_from(&paths, ui, &id, dry_run),
            (None, Some(server)) => {
                let source = source_id(&paths, source.as_deref());
                select(&paths, ui, server, source.as_deref(), harnesses, dry_run)
            }
            (None, None) => unreachable!("clap requires a server or --all-from"),
        },
        Command::Approve {
            server,
            source,
            expect,
        } => {
            let source = source_id(&paths, source.as_deref());
            return approval::approve(
                &paths,
                env,
                ui,
                &recovery,
                server,
                source.as_deref(),
                expect.as_deref(),
                dry_run,
            );
        }
        Command::AcceptRisk {
            server,
            reason,
            expect,
        } => approval::accept_risk(
            &paths,
            ui,
            &recovery,
            server,
            reason,
            expect.as_deref(),
            dry_run,
        ),
        Command::Revoke { server, source } => {
            let source = source_id(&paths, source.as_deref());
            approval::revoke(&paths, ui, server, source.as_deref(), dry_run)
        }
        Command::Unselect { server } => unselect(&paths, ui, server, dry_run),
        Command::Resolve => resolve_command(&paths),
        Command::Assistant { .. } => unreachable!("handled before the store is resolved"),
    }?;
    Ok((report, None))
}

/// The source a `--source` or `--all-from` value names. The ID of a Dalo
/// team source stands for its inherited source (see
/// [`crate::mcp::source::inherited::resolve_alias`]); a store that cannot be
/// read leaves the value to the command, which reports the problem.
fn source_id(paths: &StorePaths, id: Option<&str>) -> Option<String> {
    let id = id?;
    Some(paths.load_config().map_or_else(
        |_| id.to_owned(),
        |config| crate::mcp::source::inherited::resolve_alias(&config, id),
    ))
}

/// Runs a mutation: fails on an uninitialized store before locking, then
/// takes the lock (unless dry run), reads `config.toml`, applies `change`
/// and writes the result atomically (unless dry run). A write warning goes to
/// stderr.
fn mutate<T>(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    dry_run: bool,
    save: impl FnOnce(&StorePaths, &StoreLock, &Config) -> Result<Option<store::StoreWarning>>,
    change: impl FnOnce(&mut Config) -> Result<T>,
) -> Result<T> {
    paths.require_initialized()?;
    let lock = if dry_run {
        None
    } else {
        Some(paths.acquire_lock()?)
    };
    let mut config = paths.load_config()?;
    // Every mutating command creates a missing display-hash key.
    if let Some(lock) = &lock
        && let Some(warning) = hashkey::ensure_under_lock(paths, lock)?
    {
        ui.warn(&warning.to_string());
    }
    let result = change(&mut config)?;
    if let Some(lock) = &lock
        && let Some(warning) = save(paths, lock, &config)?
    {
        ui.warn(&warning.to_string());
    }
    Ok(result)
}

fn prefix(dry_run: bool) -> &'static str {
    if dry_run { "Dry run: would have " } else { "" }
}

fn source_json(spec: &SourceSpec) -> Value {
    if let Some((available, provenance)) = crate::mcp::source::inherited::inspect_provenance(spec) {
        let mut value = source_json_with(spec, available);
        value["commit"] = provenance["commit"].clone();
        value["provenance"] = provenance;
        value
    } else {
        source_json_with(spec, is_available(spec))
    }
}

/// The source object; `url` and `commit` are `null` for a directory source.
fn source_json_with(spec: &SourceSpec, available: bool) -> Value {
    let url = match &spec.origin {
        SpecOrigin::Directory { .. } => None,
        SpecOrigin::Inherited(registration) => registration.url.as_deref(),
    };
    json!({
        "id": spec.id,
        "kind": spec.kind().as_str(),
        "path": display(spec.location()),
        "priority": spec.priority,
        "builtin": spec.builtin,
        "available": available,
        "url": url,
        "commit": Value::Null,
    })
}

fn init(paths: &StorePaths, ui: &mut Ui<'_>, dry_run: bool) -> Result<Report> {
    let report = store::init(paths, dry_run)?;
    for warning in &report.warnings {
        ui.warn(&warning.to_string());
    }
    let created: Vec<String> = report.created.iter().map(|path| display(path)).collect();
    let text = if created.is_empty() {
        format!(
            "The store at {} is already initialized.",
            display(&report.store)
        )
    } else {
        let verb = if dry_run { "Would create" } else { "Created" };
        let mut text = format!("{verb} in the store at {}:", display(&report.store));
        for path in &created {
            text.push_str(&format!("\n  {path}"));
        }
        text
    };
    Ok(Report::new(
        json!({ "store": display(&report.store), "created": created, "dry_run": dry_run }),
        text,
    ))
}

fn source_add(
    paths: &StorePaths,
    env: &Environment,
    ui: &mut Ui<'_>,
    path: &Path,
    id: &str,
    priority: u32,
    dry_run: bool,
) -> Result<Report> {
    paths.require_initialized()?;
    if id == LOCAL_SOURCE_ID {
        return Err(Error::SourceIdReserved);
    }
    if !is_valid_name(id) {
        return Err(Error::InvalidName { what: "source id" });
    }
    if priority == 0 {
        return Err(Error::PriorityInvalid);
    }
    let absolute = env.absolute(path)?;
    let canonical = fs::canonicalize(&absolute).map_err(|_| Error::SourcePathNotFound {
        path: absolute.clone(),
    })?;
    if !canonical.is_dir() {
        return Err(Error::SourcePathNotDirectory { path: canonical });
    }
    if canonical.to_str().is_none() {
        return Err(Error::SourcePathNotUtf8);
    }
    let store_root =
        fs::canonicalize(&paths.root).map_err(|error| Error::io("resolve", &paths.root, &error))?;
    if canonical.starts_with(&store_root) {
        return Err(Error::SourcePathInStore { path: canonical });
    }
    let entry = SourceEntry {
        id: id.to_owned(),
        priority,
        origin: SourceOrigin::Directory { path: canonical },
    };
    let added = entry.clone();
    mutate(
        paths,
        ui,
        dry_run,
        StorePaths::save_sources,
        move |config| {
            if config.source(&entry.id).is_some() {
                return Err(Error::SourceIdTaken { id: entry.id });
            }
            if let Some(other) = config.sources.iter().find(|s| s.priority == entry.priority) {
                return Err(Error::PriorityTaken {
                    priority: entry.priority,
                    id: other.id.clone(),
                });
            }
            if let (SourceOrigin::Directory { path }, Some(other)) = (
                &entry.origin,
                config.sources.iter().find(|s| s.path() == entry.path()),
            ) {
                return Err(Error::SourcePathRegistered {
                    path: path.clone(),
                    id: other.id.clone(),
                });
            }
            config.sources.push(entry);
            Ok(())
        },
    )?;
    let spec = user_spec(&added);
    if !is_available(&spec) {
        ui.warn(&format!(
            "source `{}` has no readable servers/ directory; it is unavailable until one exists",
            added.id
        ));
    }
    let text = format!(
        "{}{} source `{}` (priority {}) at {}\n{SOURCE_PRIORITY_NOTE}",
        prefix(dry_run),
        if dry_run { "added" } else { "Added" },
        added.id,
        added.priority,
        display(spec.location())
    );
    Ok(Report::new(
        json!({ "source": source_json(&spec), "dry_run": dry_run }),
        text,
    ))
}

/// `--source <id>` for a command to copy; an ID that starts with a dash
/// is attached with `=`, so the parser does not take it for a flag.
fn source_flag(id: &str) -> String {
    if id.starts_with('-') {
        format!("--source={id}")
    } else {
        format!("--source {id}")
    }
}

fn source_list(paths: &StorePaths) -> Result<Report> {
    let config = paths.load_config()?;
    let mut specs = source_specs(paths, &config);
    specs.sort_by_key(|spec| (spec.inherited().is_some(), spec.priority));
    let sources: Vec<Value> = specs.iter().map(source_json).collect();
    let mut text = String::from("ID\tPRIORITY\tKIND\tSTATUS\tPATH");
    for source in &sources {
        text.push_str(&format!(
            "\n{}\t{}\t{}\t{}\t{}",
            source["id"].as_str().unwrap_or_default(),
            source["priority"],
            source["kind"].as_str().unwrap_or_default(),
            if source["available"] == true {
                "available"
            } else {
                "unavailable"
            },
            source["path"]
                .as_str()
                .map(|path| crate::mcp::output::display_home_field(Path::new(path)))
                .unwrap_or_default(),
        ));
        if let Some(registration) = source["provenance"]["registration"].as_str() {
            // The team source ID is advertised only where `--source`
            // expands it to this source: not when an MCP source has it,
            // it is `local` (the built-in directory) or no valid alias (a
            // hand edit can put any text there). Otherwise the inherited ID
            // is the form that names it.
            let id = source["id"].as_str().unwrap_or_default();
            let alias = if crate::mcp::source::inherited::resolve_alias(&config, registration) == id
            {
                format!("; `{}` also names it", source_flag(registration))
            } else {
                format!("; `{}` names it", source_flag(id))
            };
            let subpath = source["provenance"]["subpath"].as_str().unwrap_or_default();
            text.push_str(&format!(
                "\n  Dalo team source `{}`{}{alias}",
                crate::mcp::output::escape_field(registration),
                if subpath.is_empty() {
                    String::new()
                } else {
                    format!(", subpath `{}`", crate::mcp::output::escape_field(subpath))
                }
            ));
            if let Some(reason) = source["provenance"]["unavailable_reason"].as_str() {
                text.push_str(&format!("\n  {reason}"));
            }
        }
    }
    text.push('\n');
    text.push_str(SOURCE_PRIORITY_NOTE);
    Ok(Report::new(json!({ "sources": sources }), text))
}

fn source_remove(paths: &StorePaths, ui: &mut Ui<'_>, id: &str, dry_run: bool) -> Result<Report> {
    if id == LOCAL_SOURCE_ID
        || paths
            .load_config()?
            .source(id)
            .is_some_and(crate::mcp::source::inherited::is_inherited)
    {
        return Err(Error::SourceIdReserved);
    }
    let (spec, lost) = mutate(paths, ui, dry_run, StorePaths::save_sources, |config| {
        let Some(position) = config.sources.iter().position(|s| s.id == id) else {
            return Err(Error::SourceNotFound {
                id: id.to_owned(),
                suggestions: suggest(id, config.sources.iter().map(|s| &s.id)),
            });
        };
        let removed = config.sources.remove(position);
        let spec = user_spec(&removed);
        let removed_names: BTreeSet<String> = offered_names(&scan(&spec)).into_iter().collect();
        let remaining: BTreeSet<String> = source_specs(paths, config)
            .iter()
            .flat_map(|spec| offered_names(&scan(spec)))
            .collect();
        let lost: Vec<String> = config
            .selections
            .iter()
            .map(|selection| selection.server.clone())
            .filter(|server| removed_names.contains(server) && !remaining.contains(server))
            .collect();
        Ok((spec, lost))
    })?;
    for server in &lost {
        ui.warn(&format!(
            "selected server `{server}` is no longer offered by any source"
        ));
    }
    let text = format!(
        "{}{} source `{}`",
        prefix(dry_run),
        if dry_run { "removed" } else { "Removed" },
        spec.id
    );
    Ok(Report::new(
        json!({ "source": source_json(&spec), "no_longer_offered": lost, "dry_run": dry_run }),
        text,
    ))
}

fn select(
    paths: &StorePaths,
    ui: &mut Ui<'_>,
    server: &str,
    source: Option<&str>,
    harnesses: &[Harness],
    dry_run: bool,
) -> Result<Report> {
    paths.require_initialized()?;
    if !is_valid_name(server) {
        return Err(Error::InvalidName {
            what: "server name",
        });
    }
    let harnesses = if harnesses.is_empty() {
        HarnessSet::All
    } else {
        HarnessSet::Only(harnesses.iter().copied().collect())
    };
    let mut selection = Selection {
        native_source: None,
        source: source.map(str::to_owned),
        server: server.to_owned(),
        harnesses: harnesses.clone(),
    };
    let save = |paths: &StorePaths, lock: &StoreLock, config: &Config| {
        if source.is_some() {
            paths.save_source_choice(lock, config, server)
        } else {
            paths.save_config(lock, config)
        }
    };
    let (replaced, names) = mutate(paths, ui, dry_run, save, |config| {
        if let Some(id) = source
            && id != LOCAL_SOURCE_ID
            && config.source(id).is_none()
        {
            let ids = config.sources.iter().map(|source| source.id.as_str());
            let aliases = crate::mcp::source::inherited::aliases(config);
            return Err(Error::SourceNotFound {
                id: id.to_owned(),
                suggestions: suggest(id, ids.chain(aliases).chain([LOCAL_SOURCE_ID])),
            });
        }
        let mut guard_paths = paths.clone();
        let registry = crate::mcp::target::Registry::load(paths)?;
        if source.is_some() {
            guard_paths.release_targets = registry.targets.keys().cloned().collect();
        }
        crate::mcp::sync::release::guard(
            &guard_paths,
            &[server.to_owned()].into(),
            &BTreeSet::new(),
        )?;
        crate::mcp::approval::load(paths)?;
        let snapshots = load_snapshots(paths, config);
        let names: BTreeSet<String> = snapshots.iter().flat_map(offered_names).collect();
        selection.source = crate::mcp::source::inherited::choose(
            paths,
            config,
            &snapshots,
            server,
            selection.source.as_deref(),
        )?;
        selection.native_source = snapshots
            .iter()
            .filter(|s| {
                !s.inherited
                    && s.available
                    && s.files.iter().any(|f| f.key.as_deref() == Some(server))
            })
            .min_by_key(|s| (s.priority, s.id.as_str()))
            .map(|s| s.id.clone());
        let state = crate::mcp::target::TargetState::load(paths, &registry)?;
        if let Some(source) = &selection.source
            && state
                .recorded_sources(server)
                .iter()
                .any(|old| old != source)
        {
            return Err(Error::Target(TargetError::SourceHandoffRequired));
        }
        Ok((config.select(selection), names))
    })?;
    let offered = names.contains(server);
    let suggestions = if offered {
        Vec::new()
    } else {
        suggest(server, &names)
    };
    if !offered {
        ui.warn(&format!(
            "no source offers `{server}` yet; it is selected anyway{}",
            did_you_mean(&suggestions)
        ));
    }
    let names = harnesses.names();
    let text = format!(
        "{}{} `{server}` for {}",
        prefix(dry_run),
        if dry_run { "selected" } else { "Selected" },
        names.join(", ")
    );
    Ok(Report::new(
        json!({
            "server": server,
            "harnesses": names,
            "offered": offered,
            "suggestions": suggestions,
            "replaced": replaced,
            "dry_run": dry_run,
        }),
        text,
    ))
}

fn unselect(paths: &StorePaths, ui: &mut Ui<'_>, server: &str, dry_run: bool) -> Result<Report> {
    mutate(paths, ui, dry_run, StorePaths::save_config, |config| {
        crate::mcp::sync::release::guard(paths, &[server.to_owned()].into(), &BTreeSet::new())?;
        if config.unselect(server) {
            Ok(())
        } else {
            Err(Error::NotSelected {
                server: server.to_owned(),
                suggestions: suggest(
                    server,
                    config.selections.iter().map(|selection| &selection.server),
                ),
            })
        }
    })?;
    let text = format!(
        "{}{} `{server}`",
        prefix(dry_run),
        if dry_run { "unselected" } else { "Unselected" }
    );
    Ok(Report::new(
        json!({ "server": server, "dry_run": dry_run }),
        text,
    ))
}

/// The limited `resolve` view of a server: no literal values, no `args`, no
/// override contents. A winner from a Git source also carries its
/// `definition_hash` and its audit findings while it is held or revoked by
/// the gate; the findings' matched arguments go through the approval view's
/// exception for Git-source definitions.
fn server_json(server: &ServerResolution) -> Value {
    let definition = server.definition.as_ref();
    let gated = server.gated.as_ref();
    json!({
        "name": server.name,
        "status": server.status,
        "reason": server.reason,
        "source": server.source,
        "file": server.file,
        "harnesses": server.harnesses,
        "transport": definition.map(|d| d.transport_kind()),
        "auth": definition.and_then(|d| d.auth_kind()),
        "forwarded_env": definition.map(|d| d.forwarded_env()),
        "definition_hash": definition
            .map(|d| d.definition_hash())
            .or_else(|| gated.map(|gated| gated.definition_hash.clone())),
        "core_hash": definition.map(|d| d.core_hash()),
        "findings": gated.map(|gated| gated.findings.as_slice()).unwrap_or_default(),
        "audited": gated.is_some(),
    })
}

fn resolve_command(paths: &StorePaths) -> Result<Report> {
    let config = paths.load_config()?;
    let approvals = crate::mcp::approval::load(paths)?;
    let resolution = load_resolution(paths, &config, &approvals);
    let servers: Vec<Value> = resolution.servers.iter().map(server_json).collect();
    let mut text = String::new();
    if servers.is_empty() {
        text.push_str("No servers are selected.");
    }
    for (index, server) in servers.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        let status = match server["reason"].as_str() {
            Some(reason) => format!("hold ({reason})"),
            None => server["status"].as_str().unwrap_or_default().to_owned(),
        };
        let source = server["source"].as_str().map_or_else(
            || "-".to_owned(),
            |id| match config.source(id).and_then(SourceEntry::inherited) {
                Some(_) => crate::mcp::source::inherited::humanize(&config, &format!("`{id}`"))
                    .replace('`', ""),
                None => id.to_owned(),
            },
        );
        text.push_str(&format!(
            "{}\t{status}\tsource={source}\tharnesses={}",
            server["name"].as_str().unwrap_or_default(),
            server["harnesses"]
                .as_array()
                .map(|names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .unwrap_or_default(),
        ));
        if let Some(transport) = server["transport"].as_str() {
            text.push_str(&format!("\ttransport={transport}"));
        }
        if let Some(auth) = server["auth"].as_str() {
            text.push_str(&format!("\tauth={auth}"));
        }
    }
    Ok(Report {
        data: json!({ "store": display(&paths.root), "servers": servers }),
        problems: resolution.problems,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn short_help_should_give_each_command_one_clause() {
        use clap::CommandFactory;
        let command = Cli::command();
        for sub in command.get_subcommands() {
            let about = sub.get_about().map(ToString::to_string).unwrap_or_default();
            assert!(about.len() <= 72, "{}: {about}", sub.get_name());
        }
        // The details stay in `--help`.
        let bind = command.find_subcommand("bind").unwrap();
        let long = bind.get_long_about().unwrap().to_string();
        assert!(long.contains("Never syncs"), "{long}");
    }

    #[test]
    fn a_login_wait_should_need_a_check_and_stay_in_range() {
        use clap::error::ErrorKind;
        let parse = |args: &[&str]| {
            Cli::try_parse_from(
                ["dalo-mcp", "login", "linear"]
                    .iter()
                    .chain(args.iter())
                    .copied(),
            )
        };
        for seconds in [1, 300] {
            let cli = parse(&["--check", "--wait", &seconds.to_string()]).unwrap();
            assert!(matches!(
                cli.command,
                Command::Login { check: true, wait: Some(wait), .. } if wait == seconds
            ));
        }
        for (args, kind) in [
            (&["--wait", "5"][..], ErrorKind::MissingRequiredArgument),
            (&["--cancel", "--wait", "5"], ErrorKind::ArgumentConflict),
            (
                &["--callback-stdin", "--wait", "5"],
                ErrorKind::ArgumentConflict,
            ),
            (&["--check", "--wait", "0"], ErrorKind::ValueValidation),
            (&["--check", "--wait", "301"], ErrorKind::ValueValidation),
        ] {
            let error = parse(args).unwrap_err();
            assert_eq!((error.kind(), error.exit_code()), (kind, 2), "{args:?}");
        }
    }

    struct Fixture {
        temp: tempfile::TempDir,
        env: Environment,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path().join("home");
            let work = temp.path().join("work");
            fs::create_dir_all(&home).unwrap();
            fs::create_dir_all(&work).unwrap();
            let env = Environment {
                home: Some(OsString::from(&home)),
                cwd: Some(work),
                ..Environment::default()
            };
            Self { temp, env }
        }

        fn run(&self, args: &[&str]) -> (u8, String, String) {
            let store = self.temp.path().join("store");
            let store = store.to_str().unwrap();
            let cli = Cli::try_parse_from(
                ["dalo-mcp", "--store", store]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .unwrap();
            let mut out = Vec::new();
            let mut err = Vec::new();
            let code = run_in_process(&cli, &self.env, &mut out, &mut err);
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        }

        /// Runs with `--json`; returns the exit code and the report, or the
        /// error document of a failure without a report.
        fn json(&self, args: &[&str]) -> (u8, Value) {
            let mut all = vec!["--json"];
            all.extend_from_slice(args);
            let (code, out, err) = self.run(&all);
            if out.is_empty() {
                assert_ne!(code, 0, "a success prints its report");
                return (code, serde_json::from_str(&err).unwrap());
            }
            (code, serde_json::from_str(&out).unwrap())
        }

        fn source_dir(&self, name: &str) -> PathBuf {
            let dir = self.temp.path().join(name);
            fs::create_dir_all(dir.join("servers")).unwrap();
            dir
        }
    }

    const GITHUB: &str = "name = \"github\"\n[transport]\ntype = \"stdio\"\ncommand = \"npx\"\n";

    #[test]
    fn mcp_cli_should_run_the_full_flow_in_process() {
        let f = Fixture::new();
        let (code, out, _) = f.run(&["init"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.starts_with("Created in the store at"));
        let (code, out, _) = f.run(&["init"]);
        assert_eq!(code, 0);
        assert!(out.contains("already initialized"));

        fs::write(
            f.temp.path().join("store/local/servers/github.toml"),
            GITHUB,
        )
        .unwrap();
        let team = f.source_dir("team");
        fs::write(team.join("servers/github.toml"), GITHUB).unwrap();
        let team_arg = team.to_str().unwrap();
        let (code, out, err) =
            f.run(&["source", "add", team_arg, "--id", "team", "--priority", "5"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.starts_with("Added source `team` (priority 5)"));

        let (code, out, _) = f.run(&["source", "list"]);
        assert_eq!(code, 0);
        assert!(out.contains("team\t5\tdirectory\tavailable"));
        assert!(out.contains("local\t0\tdirectory\tavailable"));

        let (code, out, _) = f.run(&["resolve"]);
        assert_eq!(code, 0);
        assert_eq!(
            out.trim(),
            "No servers are selected.\nproblems:\n  shadowed: servers/github.toml in source `team` is shadowed by servers/github.toml in source `local`"
        );

        let (code, out, _) = f.run(&["select", "github", "--harness", "codex"]);
        assert_eq!(code, 0);
        assert_eq!(out.trim(), "Selected `github` for codex");
        let (_, out, _) = f.run(&["resolve"]);
        assert!(
            out.starts_with("github\tresolved\tsource=local\tharnesses=codex\ttransport=stdio\n")
        );

        let (code, out, err) = f.run(&["select", "nothing"]);
        assert_eq!(code, 0);
        assert!(out.contains("Selected `nothing` for all"));
        assert!(err.contains("no source offers `nothing`"));
        let (_, out, _) = f.run(&["resolve"]);
        assert!(out.contains("nothing\tnot_offered\tsource=-\tharnesses=all"));

        let (code, out, _) = f.run(&["--dry-run", "unselect", "nothing"]);
        assert_eq!(code, 0);
        assert_eq!(out.trim(), "Dry run: would have unselected `nothing`");
        let (code, _, _) = f.run(&["unselect", "nothing"]);
        assert_eq!(code, 0);
        let (code, _, err) = f.run(&["unselect", "nothing"]);
        assert_eq!(code, 1);
        assert!(err.starts_with("error: `nothing` is not selected"), "{err}");
        assert!(!err.contains('['), "{err}");

        let (code, out, _) = f.run(&["source", "remove", "team"]);
        assert_eq!(code, 0);
        assert_eq!(out.trim(), "Removed source `team`");
    }

    #[test]
    fn dry_runs_should_write_nothing() {
        let f = Fixture::new();
        let (code, value) = f.json(&["--dry-run", "init"]);
        assert_eq!(code, 0);
        assert_eq!(value["created"].as_array().unwrap().len(), 7);
        assert!(!f.temp.path().join("store").exists());
        let (code, out, _) = f.run(&["--dry-run", "init"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("Would create in the store at"));
        f.run(&["init"]);
        let team = f.source_dir("team");
        let (code, out, _) = f.run(&[
            "--dry-run",
            "source",
            "add",
            team.to_str().unwrap(),
            "--id",
            "team",
            "--priority",
            "3",
        ]);
        assert_eq!(code, 0);
        assert!(out.starts_with("Dry run: would have added source `team`"));
        let (code, out, _) = f.run(&["--dry-run", "select", "github"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("Dry run: would have selected"));
        let config = fs::read_to_string(f.temp.path().join("store/config.toml")).unwrap();
        assert_eq!(config, "schema_version = 2\n");
    }

    #[test]
    fn read_only_dry_should_run_warns() {
        let f = Fixture::new();
        f.run(&["init"]);
        let (code, out, err) = f.run(&["--json", "--dry-run", "source", "list"]);
        assert_eq!(code, 0);
        assert_eq!(err, "", "the warning is a problem of the report");
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["sources"][0]["id"], "local");
        assert_eq!(value["problems"][0]["code"], "warning");
        assert!(
            value["problems"][0]["message"]
                .as_str()
                .unwrap()
                .contains("--dry-run has no effect")
        );
        let (code, _, err) = f.run(&["--dry-run", "source", "list"]);
        assert_eq!(code, 0);
        assert!(err.starts_with("warning: --dry-run has no effect"), "{err}");
    }

    fn codex_entry(value: &Value) -> &Value {
        value["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|harness| harness["harness"] == "codex")
            .and_then(|harness| {
                harness["entries"]
                    .as_array()?
                    .iter()
                    .find(|entry| entry["name"] == "stellara")
            })
            .unwrap()
    }

    #[test]
    fn bind_should_preview_write_and_drive_the_bound_sync() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        f.run(&["init"]);
        let team = f.source_dir("team");
        let definition = |url: &str| {
            format!(
                "name = \"stellara\"\n[transport]\ntype = \"http\"\nurl = \"{url}\"\n\
                 [auth]\ntype = \"bearer_env\"\nvar = \"STELLARA_TOKEN\"\n"
            )
        };
        let server = team.join("servers/stellara.toml");
        fs::write(&server, definition("https://knowledge.example/mcp")).unwrap();
        fs::write(
            team.join("servers/local-tool.toml"),
            GITHUB.replace("github", "local-tool"),
        )
        .unwrap();
        fs::write(
            team.join("servers/oauth.toml"),
            "name = \"oauth\"\n[transport]\ntype = \"http\"\nurl = \"https://o.example/mcp\"\n",
        )
        .unwrap();
        let team_arg = team.to_str().unwrap();
        f.run(&["source", "add", team_arg, "--id", "team", "--priority", "5"]);
        for name in ["stellara", "local-tool", "oauth"] {
            assert_eq!(f.run(&["select", name, "--harness", "codex"]).0, 0);
        }
        let codex = f.temp.path().join("home/.codex");
        fs::create_dir_all(&codex).unwrap();
        let config = codex.join("config.toml");
        fs::write(
            &config,
            "[mcp_servers.stellara]\nurl = \"https://knowledge.example/mcp\"\n\
             http_headers_helper = \"/old/helper\"\nstartup_timeout_sec = 65\n",
        )
        .unwrap();
        let bin = f.temp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let helper = bin.join("stellara headers");
        fs::write(&helper, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let helper_arg = helper.to_str().unwrap();
        let bindings = f.temp.path().join("store/bindings.toml");

        let (code, preview) = f.json(&[
            "--dry-run",
            "bind",
            "stellara",
            "--headers-helper",
            helper_arg,
        ]);
        assert_eq!(code, 0, "{preview:#}");
        assert!(!bindings.exists());
        let target = &preview["targets"][0];
        assert_eq!(target["target"], "default-codex");
        assert_eq!(target["native_key"], "http_headers_helper");
        assert_eq!(target["origin"], "https://knowledge.example:443");
        assert_eq!(
            target["replaces"],
            "bearer_token_env_var = \"STELLARA_TOKEN\""
        );
        assert_eq!(target["current_helper"]["command"], "/old/helper");
        assert_eq!(target["dropped_timeout"], "startup_timeout_sec");
        assert_eq!(target["next"], "take_over");
        // The sync command carries the store flag of the call.
        let command = preview["command"].as_str().unwrap();
        assert!(
            command.starts_with("dalo --store ")
                && command.ends_with(" mcp sync --take-over stellara --target default-codex"),
            "{command}"
        );
        assert_eq!(preview["helper_time_limit_seconds"], 10);
        assert_eq!(preview["credential_binding"]["command"], helper_arg);

        let (code, out, _) = f.run(&["bind", "stellara", "--headers-helper", helper_arg]);
        assert_eq!(code, 0, "{out}");
        assert!(
            out.starts_with("Bound `stellara` to a header helper"),
            "{out}"
        );
        assert!(out.contains("fixed 10 s"), "{out}");
        let mode = fs::metadata(&bindings).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(
            fs::read_to_string(&bindings)
                .unwrap()
                .contains("targets = [\"default-codex\"]")
        );

        let (code, value) = f.json(&["sync", "--take-over", "stellara"]);
        assert_eq!(code, 0, "{value:#}");
        let written = fs::read_to_string(&config).unwrap();
        let quoted = format!("http_headers_helper = \"'{helper_arg}'\"");
        assert!(written.contains(&quoted), "{written}");
        assert!(!written.contains("bearer_token_env_var"), "{written}");
        assert!(!written.contains("startup_timeout_sec"), "{written}");
        let (_, value) = f.json(&["sync"]);
        assert_eq!(codex_entry(&value)["operation"], "unchanged", "{value:#}");

        // A rebind shows the old helper; the managed entry is not drifted.
        let (_, preview) = f.json(&[
            "--dry-run",
            "bind",
            "stellara",
            "--headers-helper",
            helper_arg,
            "--arg",
            "x",
        ]);
        assert_eq!(preview["targets"][0]["previous"]["command"], helper_arg);
        assert_eq!(preview["targets"][0]["next"], "sync");
        assert!(
            preview["command"].as_str().unwrap().ends_with(" mcp sync"),
            "{preview:#}"
        );

        // An origin change blocks the entry and leaves the file as it is.
        fs::write(&server, definition("https://moved.example/mcp")).unwrap();
        let (code, value) = f.json(&["sync"]);
        assert_eq!(code, 1, "{value:#}");
        let entry = codex_entry(&value);
        assert_eq!(entry["operation"], "blocked");
        assert!(
            entry["gaps"][0]["reason"]
                .as_str()
                .unwrap()
                .starts_with("`binding_origin_changed`"),
            "{entry:#}"
        );
        assert_eq!(fs::read_to_string(&config).unwrap(), written);
        // A path change on the same origin is an ordinary update.
        fs::write(&server, definition("https://knowledge.example/v2")).unwrap();
        let (code, value) = f.json(&["sync"]);
        assert_eq!(code, 0, "{value:#}");
        assert_eq!(codex_entry(&value)["operation"], "update");
        assert!(fs::read_to_string(&config).unwrap().contains(&quoted));

        let (code, value) = f.json(&["--dry-run", "unbind", "stellara"]);
        assert_eq!(code, 0);
        assert_eq!(value["removed"][0]["target"], "default-codex");
        assert!(
            fs::read_to_string(&bindings)
                .unwrap()
                .contains("default-codex")
        );
        let (code, out, _) = f.run(&["unbind", "stellara"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("Next: dalo --store "), "{out}");
        assert_eq!(
            fs::read_to_string(&bindings).unwrap(),
            "schema_version = 1\n"
        );
        let (_, value) = f.json(&["sync"]);
        assert_eq!(codex_entry(&value)["operation"], "update");
        let written = fs::read_to_string(&config).unwrap();
        assert!(
            written.contains("bearer_token_env_var = \"STELLARA_TOKEN\""),
            "{written}"
        );
        assert!(!written.contains("http_headers_helper"), "{written}");
        let (_, value) = f.json(&["unbind", "stellara"]);
        assert_eq!(value["removed"], json!([]));

        // Refusals write nothing.
        let reason = |args: &[&str]| f.json(args).1["error"]["reason"].clone();
        let bind = |server: &str, path: &str| reason(&["bind", server, "--headers-helper", path]);
        assert_eq!(bind("stellara", "bin/helper"), "binding_command_invalid");
        assert_eq!(
            bind("stellara", "/nonexistent/helper"),
            "binding_command_invalid"
        );
        assert_eq!(bind("local-tool", helper_arg), "binding_unsupported");
        assert_eq!(bind("oauth", helper_arg), "binding_auth_conflict");
        assert_eq!(bind("nothing", helper_arg), "not_selected");
        assert_eq!(bind("Bad__name", helper_arg), "invalid_name");
        assert_eq!(
            reason(&[
                "--target",
                "default-claude",
                "bind",
                "stellara",
                "--headers-helper",
                helper_arg
            ]),
            "not_selected"
        );
        assert_eq!(
            fs::read_to_string(&bindings).unwrap(),
            "schema_version = 1\n"
        );
        fs::write(&bindings, "schema_version = 1\nx = 1\n").unwrap();
        assert_eq!(reason(&["sync"]), "bindings_corrupt");
        assert_eq!(reason(&["status"]), "bindings_corrupt");
    }

    /// Every JSON string in `value`, for a search across a report.
    fn all_strings(value: &Value) -> Vec<String> {
        match value {
            Value::String(text) => vec![text.clone()],
            Value::Array(items) => items.iter().flat_map(all_strings).collect(),
            Value::Object(map) => map.values().flat_map(all_strings).collect(),
            _ => Vec::new(),
        }
    }

    /// The words of a suggested `dalo --store <store> mcp ...` command after
    /// `mcp`, to run them through the fixture (which adds the store).
    fn words(command: &str) -> Vec<String> {
        let (_, words) = command.split_once(" mcp ").unwrap();
        words.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn bind_and_sync_should_scope_take_over_and_binding_commands_to_the_target() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        f.run(&["init"]);
        let team = f.source_dir("team");
        let definition = |url: &str| {
            format!(
                "name = \"wiki\"\n[transport]\ntype = \"http\"\nurl = \"{url}\"\n\
                 [auth]\ntype = \"bearer_env\"\nvar = \"WIKI_TOKEN\"\n"
            )
        };
        let server = team.join("servers/wiki.toml");
        fs::write(&server, definition("https://wiki.example/mcp")).unwrap();
        f.run(&[
            "source",
            "add",
            team.to_str().unwrap(),
            "--id",
            "team",
            "--priority",
            "5",
        ]);
        let select = [
            "select",
            "wiki",
            "--harness",
            "codex",
            "--harness",
            "claude",
        ];
        assert_eq!(f.run(&select).0, 0);
        // Unmanaged same-name entries in both harnesses.
        let home = f.temp.path().join("home");
        fs::create_dir_all(home.join(".codex")).unwrap();
        let config = home.join(".codex/config.toml");
        fs::write(
            &config,
            "[mcp_servers.wiki]\nurl = \"https://wiki.example/mcp\"\n\
             http_headers_helper = \"/old/helper\"\n",
        )
        .unwrap();
        let claude = home.join(".claude.json");
        let claude_text = "{\"mcpServers\":{\"wiki\":{\"type\":\"http\",\
             \"url\":\"https://wiki.example/mcp\",\"headersHelper\":\"/old/helper\"}}}\n";
        fs::write(&claude, claude_text).unwrap();
        let bin = f.temp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let helper = bin.join("wiki-headers");
        fs::write(&helper, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let helper = helper.to_str().unwrap();
        // The fixture's `--store` names the `mcp` store of the Dalo store
        // above it, which the commands name.
        let invocation = format!("dalo --store {} mcp", f.temp.path().display());

        // A provider-filtered sync scopes its take-over to the provider.
        let (code, value) = f.json(&["--dry-run", "sync", "--provider", "codex"]);
        assert_eq!(code, 1, "{value:#}");
        let take_over = format!("`{invocation} sync --provider codex --take-over wiki`");
        assert!(
            codex_notice(&value, "wiki").contains(&take_over),
            "{value:#}"
        );

        // `bind` on an explicit default target keeps it in the take-over.
        let (code, value) = f.json(&[
            "--target",
            "default-codex",
            "bind",
            "wiki",
            "--headers-helper",
            helper,
        ]);
        assert_eq!(code, 0, "{value:#}");
        assert_eq!(value["targets"][0]["next"], "take_over");
        let command = value["command"].as_str().unwrap();
        assert_eq!(
            command,
            format!("{invocation} sync --take-over wiki --target default-codex")
        );
        assert_eq!(value["command_available"], true);
        // Run with `--dry-run`, it takes over the Codex entry only.
        let mut args = vec!["--dry-run".to_owned()];
        args.extend(words(command));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, value) = f.json(&args);
        assert_eq!(code, 0, "{value:#}");
        let text = value.to_string();
        assert!(text.contains("default-codex"), "{value:#}");
        assert!(!text.contains("default-claude"), "{value:#}");
        assert!(!text.contains(".claude.json"), "{value:#}");
        assert!(
            all_strings(&value).iter().any(|text| text == "taken over"),
            "{value:#}"
        );
        assert_eq!(fs::read_to_string(&claude).unwrap(), claude_text);

        // A binding gap names no command; the notices of sync and status
        // add the `unbind` of this target in this store.
        assert_eq!(
            f.run(&["--target", "default-codex", "sync", "--take-over", "wiki"])
                .0,
            0
        );
        fs::write(&server, definition("https://moved.example/mcp")).unwrap();
        let unbind = format!("`{invocation} unbind wiki --target default-codex`");
        let bind_command = format!("{invocation} bind wiki --from-harness --target default-codex");
        let bind = format!("`{bind_command}`");
        for args in [
            &["--target", "default-codex", "sync", "--dry-run"][..],
            &["--target", "default-codex", "status"][..],
            &["sync", "--dry-run", "--provider", "codex"][..],
            &["status", "--provider", "codex"][..],
        ] {
            let (_, value) = f.json(args);
            let strings = all_strings(&value);
            assert!(
                strings
                    .iter()
                    .any(|text| text.contains(&unbind) && text.contains(&bind)),
                "{args:?}: {value:#}"
            );
            assert!(
                !strings
                    .iter()
                    .any(|text| text.contains("unbind wiki`") || text.contains("mcp unbind wiki\"")),
                "{args:?}: {value:#}"
            );
            let gap = strings
                .iter()
                .find(|text| text.starts_with("`binding_origin_changed`"))
                .unwrap_or_else(|| panic!("{args:?}: {value:#}"));
            assert!(!gap.contains("dalo"), "{gap}");
        }
        let (_, text, _) = f.run(&["--target", "default-codex", "sync", "--dry-run"]);
        assert!(text.contains(&unbind), "{text}");
        // The suggested `bind` runs as printed: with `--dry-run` it confirms
        // the new origin for the Codex target only, with the held entry's
        // helper.
        let mut args = vec!["--dry-run".to_owned()];
        args.extend(words(&bind_command));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, value) = f.json(&args);
        assert_eq!(code, 0, "{value:#}");
        let targets = value["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 1, "{value:#}");
        assert_eq!(targets[0]["target"], "default-codex", "{value:#}");
        assert_eq!(
            targets[0]["origin"], "https://moved.example:443",
            "{value:#}"
        );
        assert_eq!(targets[0]["command"], helper, "{value:#}");
    }

    fn codex_notice(value: &Value, name: &str) -> String {
        value["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|harness| harness["harness"] == "codex")
            .flat_map(|harness| harness["entries"].as_array().cloned().unwrap_or_default())
            .find(|entry| entry["name"] == name)
            .and_then(|entry| entry["notice"].as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    #[test]
    fn config_should_reject_invalid_values() {
        let f = Fixture::new();
        let (code, value) = f.json(&["resolve"]);
        assert_eq!(code, 1);
        assert_eq!(value["error"]["reason"], "store_not_initialized");
        assert_eq!(value["error"]["code"], "expected_failure");
        f.run(&["init"]);
        let team = f.source_dir("team");
        let team = team.to_str().unwrap();
        let add = |id: &str, priority: &str, path: &str| {
            f.json(&["source", "add", path, "--id", id, "--priority", priority])
        };
        assert_eq!(
            add("local", "1", team).1["error"]["reason"],
            "source_id_reserved"
        );
        assert_eq!(add("Team", "1", team).1["error"]["reason"], "invalid_name");
        assert_eq!(
            add("team", "0", team).1["error"]["reason"],
            "priority_invalid"
        );
        assert_eq!(
            add("team", "1", "/nonexistent/x").1["error"]["reason"],
            "source_path_not_found"
        );
        let file = f.temp.path().join("file.txt");
        fs::write(&file, "x").unwrap();
        assert_eq!(
            add("team", "1", file.to_str().unwrap()).1["error"]["reason"],
            "source_path_not_directory"
        );
        let inside = f.temp.path().join("store/local");
        assert_eq!(
            add("team", "1", inside.to_str().unwrap()).1["error"]["reason"],
            "source_path_in_store"
        );
        assert_eq!(add("team", "1", team).0, 0);
        assert_eq!(
            add("team", "2", team).1["error"]["reason"],
            "source_id_taken"
        );
        assert_eq!(
            add("other", "1", team).1["error"]["reason"],
            "priority_taken"
        );
        assert_eq!(
            add("other", "2", team).1["error"]["reason"],
            "source_path_registered"
        );
        assert_eq!(
            f.json(&["source", "remove", "local"]).1["error"]["reason"],
            "source_id_reserved"
        );
        assert_eq!(
            f.json(&["source", "remove", "nope"]).1["error"]["reason"],
            "source_not_found"
        );
        assert_eq!(
            f.json(&["select", "Bad__name"]).1["error"]["reason"],
            "invalid_name"
        );
    }
}
