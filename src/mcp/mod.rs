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
//! [`login`] holds a harness CLI login in a background process, so an OAuth
//! login can be completed with the callback URL of a browser elsewhere.
//! [`next`] reduces the store, the sources and the `status` facts (plus the
//! inventory, read separately and only for its adopt rule) to one
//! recommended step, read-only; [`suggest`] names similar
//! server names, source ids and entry references when one is mistyped,
//! from data the command already read, without changing its behavior.
//!
//! Inherited sources: [`source::inherited`] projects the Dalo team checkouts
//! of the parent Dalo store read-only into the MCP sources; [`git`] is the
//! only module that runs `git`, to inspect those checkouts. [`approval`]
//! holds the approvals file, and [`audit`] is the pure, table-driven launcher
//! audit. Every command resolves through [`source::load_resolution`], whose
//! gate gives each inherited-source definition its approval verdict, which
//! the pure [`resolver`] turns into `hold(pending_approval)`,
//! `hold(risk_not_accepted)` or `revoked`, and which reports approvals of
//! sources that are gone as `orphaned_approval`. `doctor` checks
//! `approvals.toml`, `git` on `PATH` and the servers waiting for approval.

pub mod adapter;
pub mod adopt;
pub mod approval;
pub mod audit;
pub mod binding;
pub mod canonical;
pub mod cli;
pub mod config;
pub mod credential;
pub mod definition;
pub mod doctor;
pub mod error;
pub mod hashkey;
pub mod inventory;
pub mod login;
pub mod next;
pub mod output;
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
#[allow(
    unused_imports,
    reason = "The compact API is consumed by core status integration"
)]
pub use status::{CompactMcpSummary, compact_summary};
