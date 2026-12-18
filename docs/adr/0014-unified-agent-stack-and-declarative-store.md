# ADR 0014: Unified Agent Stack and Declarative Store Model (Dalo 2.0)

Status: Accepted
Date: 2026-12-10
Source: [Epic #1063](https://github.com/sebastian-software/dalo/issues/1063)
Amended: 2026-12-17, see [Amendment: partly irreplaceable store files](#amendment-partly-irreplaceable-store-files)

## Context

Dalo 1.x began as a skill manager and organically grew standing instruction
packs, lifecycle hooks, portable agents, passive plugins, and user-level MCP
management. That history left two structural seams:

1. **Inconsistent target lifecycles:** Approved skills automatically follow
   every linked target (`dalo target link <agent>` -> `dalo sync`), while global
   instruction packs were bound to individual file paths in `lock.toml`. Linking
   a new agent such as Google Antigravity delivered skills cleanly but silently
   left global instructions behind, and only `codex` and `claude` had native
   instruction-file mappings.
2. **Scattered user intent:** Declarative user intent was split across
   `config.toml`, `state.toml` (linked targets), `lock.toml` (active instruction
   packs), and a separate `~/.dalo/mcp/` namespace. Rebuilding a store from user
   intent alone was therefore ambiguous.

## Decision

Dalo 2.0 unifies all five asset pillars — **Skills, Instructions, Hooks, Agents,
and MCP** — under a single declarative, target-driven store model.

- **Three irreplaceable user-owned sources of truth:**
  1. `config.toml` (schema version 3) owns all declarative user intent:
     sources, linked targets (`targets`), globally enabled instruction packs
     (`instructions.global`), plugin selections (`plugins`), and local plugin
     policies (`plugin_policy`).
  2. `approvals.toml` owns explicit security approvals and revocations.
  3. `local/` owns user-authored local Git content (skills, instructions,
     and canonical agents).
  4. When `dalo mcp` is initialized, its sibling `mcp/` subtree
     (`mcp/config.toml`, `mcp/approvals.toml`, `mcp/local/`) remains the
     declarative store for MCP servers and should be included in backups
     alongside `config.toml`, `approvals.toml`, and `local/`.
- **Derived materialization cache:** `state.toml`, `lock.toml`, remote Git
  checkouts, generated derivations, hook/plugin projections, target symlinks,
  and rendered global managed instruction blocks are derived state that
  `dalo sync` can rebuild deterministically from the sources of truth above
  (explicit file-scoped instruction bindings such as `./AGENTS.md` remain
  recorded in `lock.toml` and are not promoted into `[instructions].global`).
- **Target-driven global instruction packs:**
  - `dalo instructions enable <pack>` (without a file path or `--target`)
    activates `<pack>` globally across all linked targets that have a verified
    native global instruction file, and persists that intent in `config.toml`.
  - Verified native global instruction-file mappings cover:
    - `codex` -> `~/.codex/AGENTS.md` (`$CODEX_HOME/AGENTS.md`)
    - `claude` -> `~/.claude/CLAUDE.md` (`$CLAUDE_CONFIG_DIR/CLAUDE.md`)
    - `antigravity` -> `~/.gemini/AGENTS.md`
    - `opencode` -> `~/.config/opencode/AGENTS.md`
      (`$OPENCODE_CONFIG_DIR/AGENTS.md` or `$XDG_CONFIG_HOME/opencode/AGENTS.md`)
  - Global instructions render into each agent's own native file through Dalo's
    managed blocks (`<!-- dalo:start/end -->`), preserving all user-authored
    prose outside blocks, preventing duplicate context loading, and
    deduplicating physical destinations when the user symlinks files together.
  - Linked targets without a verified single global Markdown instruction file
    (`cursor`, `openclaw`, `hermes`, `generic`) are skipped with an explicit,
    non-fatal note instead of failing sync.
  - `dalo target unlink <agent>` removes Dalo-owned managed blocks for globally
    enabled instruction packs from that target's native file (honoring
    `--dry-run`) while leaving user-authored prose and explicit project-file
    bindings (`./AGENTS.md`) untouched.
- **Guided `1.x -> 2.0` store migration:** When Dalo 2.0 encounters a `1.x`
  store (`config.toml` version `< 3` with legacy targets in `state.toml` or
  legacy global instruction entries in `lock.toml`), it provides a guided
  migration (`dalo migrate-v2`) that backs up `1.x` metadata into
  `backup-v1/`, displays a concise summary of exact config and target changes,
  and asks for explicit confirmation (`Yes`/`No`, or `--yes` / `--dry-run`).
  Project-file bindings (`./AGENTS.md`) are never promoted into global targets.
- **Full Google Antigravity parity:** `antigravity` joins `codex` and `claude`
  as a full-stack native target covering skills (`~/.gemini/config/skills`),
  instructions (`~/.gemini/AGENTS.md`), hooks (`~/.gemini/config/hooks.json`),
  canonical agents, native plugins (`~/.gemini/config/plugins/<name>/`), and
  MCP (`~/.gemini/config/mcp_config.json`).
- **Unified `plugin review`:** Amending [ADR 0006](0006-passive-portable-plugins.md)
  for 2.0, `dalo plugin review` still keeps selection passive, but now lets the
  user explicitly approve and enable a plugin's instruction packs globally
  across linked targets within the same review session.

## Consequences

- Adding or removing an agent target keeps skills and global instruction packs
  in lockstep automatically on `dalo sync` and `dalo target unlink`.
- Rebuilding derived store state from `config.toml` + `approvals.toml` +
  `local/` is deterministic and safe.
- Existing `1.x` users receive an explicit preview, backup, and consent gate
  before any global instruction pack is expanded to additional targets.
- Tracks issues [#1058](https://github.com/sebastian-software/dalo/issues/1058),
  [#1059](https://github.com/sebastian-software/dalo/issues/1059),
  [#1060](https://github.com/sebastian-software/dalo/issues/1060),
  [#1061](https://github.com/sebastian-software/dalo/issues/1061), and
  [#1062](https://github.com/sebastian-software/dalo/issues/1062).

## Amendment: partly irreplaceable store files

Date: 2026-12-17. Source:
[#1138](https://github.com/sebastian-software/dalo/issues/1138).

The decision above calls `state.toml` and `lock.toml` a derived
materialization cache. That is true for most of their content, but not all of
it, and `source-lock.toml` is in the same position:

- `lock.toml` is the only record of file-specific and target-specific
  instruction bindings. Without it, `dalo sync` rebuilds the file only on a
  version 3 `config.toml` with a present, valid `approvals.toml`; the binding
  is then gone, and its managed block stays in the file. Any other store
  without the file, including one whose `lock.toml` is a dangling symlink,
  makes `dalo sync` fail instead of rebuilding.
- `state.toml` is the only record of slots kept with `dalo resolve keep`, and
  of the linked targets while `config.toml` is below version 3.
- `source-lock.toml` is the only record of the authoritative pin and
  inventory snapshot of each personal catalog source. The selections persist
  in `config.toml`, but `dalo sync` blocks a selected skill's link when its
  pin is missing.

These three files are therefore **partly irreplaceable**. Backups and recovery
guidance include them next to `config.toml`, `approvals.toml`, `local/`, and
`mcp/`, and no documentation tells a user to delete them to rebuild a store.

`audits/` is in the same position for risk acceptances and agent reviewer
findings. A report accepted with `--accept-risk` is the only record of that
acceptance; `approvals.toml` holds no copy. Findings from an agent reviewer
exist only in the report too, because `dalo sync` never starts a reviewer and
rebuilds a missing report from the deterministic scan alone. Without the
report, the acceptance disappears from `dalo approve list`. A skill blocked by
a deterministic finding is blocked again, but a skill whose blocking findings
came only from the reviewer is linked by the next sync, with neither the
findings nor the acceptance on record. Backup guidance therefore includes
`audits/` whenever a reviewer ran or a risk was accepted. The "Consequences"
claim that derived state rebuilds deterministically from `config.toml`,
`approvals.toml`, and `local/` applies to the remaining caches: `generated/`,
`tools/`, `hooks/`, and `plugins/`, and to audit reports with neither a risk
acceptance nor reviewer findings.

`sources/` is not rebuilt in general. For a directly added team or catalog
source, `dalo sync` does not re-clone a missing checkout; it reports the
affected links as blocked, and the checkout has to be restored from a backup or
re-cloned by re-adding the source. A catalog declared by a team's `dalo.toml`
is the exception: `dalo sync` clones its missing checkout again from the
declared location, and `dalo source remove` refuses it as team-managed. Its
declaration lives in the parent team checkout, so a missing team checkout has
to be restored before the next sync; without the team's `dalo.toml`, sync
drops the derived catalog with its links and approvals. Edits made inside any
checkout exist only there and need their own backup.
