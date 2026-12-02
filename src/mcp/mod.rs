//! MCP configuration management for `dalo mcp`.
//!
//! Module boundaries: [`definition`], [`credential`], [`config`],
//! [`canonical`], [`validate`] and [`resolver`] do no I/O, and [`resolver`]
//! is pure. [`source`] reads files. [`store`] owns every write to the store
//! and the lock; [`state`] reads `state.toml` and writes it through
//! [`store`]. [`sync`] splits into a pure planner and an executor (`sync::run`)
//! that applies a plan through the [`adapter`] contract. An adapter owns the
//! reads of its harness's files and every write to them. Codex edits
//! `$CODEX_HOME/config.toml` itself; Claude Code is read from `~/.claude.json`
//! (or under `CLAUDE_CONFIG_DIR`), which dalo mcp never writes, and written
//! through the `claude` CLI. Harness CLIs run only through [`process`]. [`cli`]
//! parses, dispatches and renders through [`output`].
//!
//! [`inventory`] discovers every harness scope through the adapter contract
//! and classifies the user scope with the sync planner, read-only. [`adopt`]
//! turns discovered entries into definitions of the `local` source and takes
//! them over through a scoped sync. Harness
//! entry content is rendered only through [`redact`], and hashes of entries
//! dalo mcp does not own only as display hashes keyed by [`hashkey`].
//! [`status`] and [`uninstall`] build on the sync planner's read-only plan
//! of a harness location; [`doctor`] runs health checks over the store, the
//! harness CLIs and the inventory. `uninstall --apply` removes entries only
//! through a scoped sync and releases adopted ones as `unmanage` does.
//! [`next`] reduces the store, the sources and the `status` facts (plus the
//! inventory, read separately and only for its adopt rule) to one
//! recommended step, read-only; [`suggest`] names similar
//! server names, source ids and entry references when one is mistyped,
//! from data the command already read, without changing its behavior.
//!
//! Git sources: [`git`] is the only module that runs `git`, and only
//! mutating commands and dry runs call it. `source add-git` clones into the
//! store, pins a commit in `lock.toml` ([`lockfile`]) and materializes the
//! accepted definitions into a snapshot that [`source`] scans at read time
//! like a directory, so read-only commands never run `git`; `source
//! refresh` fetches, detects rewrites and moves the pin. [`approval`] holds
//! the approvals file, and [`audit`] is the pure, table-driven launcher
//! audit. Every command resolves through [`source::load_resolution`], whose
//! gate gives each Git-source definition its approval verdict, which the
//! pure [`resolver`] turns into `hold(pending-approval)`,
//! `hold(risk-not-accepted)` or `revoked`, and which reports approvals of
//! sources that are gone as `orphaned-approval`. `doctor` checks `lock.toml`,
//! `approvals.toml`, `git` on `PATH` and the servers waiting for approval.
//!
//! [`assistant`] delivers the agent skill embedded in the binary to the
//! harnesses' skill folders when Dalo does not; it depends only on the
//! store's environment, the process runner and the embedded files, and never
//! touches harness MCP configuration or the store.

pub mod adapter;
pub mod adopt;
pub mod approval;
pub mod assistant;
pub mod audit;
pub mod canonical;
pub mod cli;
pub mod config;
pub mod credential;
pub mod definition;
pub mod doctor;
pub mod error;
pub mod git;
pub mod hashkey;
pub mod inventory;
pub mod lockfile;
pub mod next;
pub mod output;
pub mod process;
pub mod redact;
pub mod resolver;
pub mod rule;
pub mod source;
pub mod spanned;
pub mod state;
pub mod status;
pub mod store;
pub mod suggest;
pub mod sync;
pub mod target;
pub mod uninstall;
pub mod validate;

pub use cli::Cli;
