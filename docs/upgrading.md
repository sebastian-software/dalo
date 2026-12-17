# Upgrading Dalo

This page covers upgrading from **1.x to 2.0** and from **0.x to 1.0**.

## Upgrading from 1.x to 2.0

Dalo 2.0 unifies the 5-pillar agent stack (**Skills, Instructions, Hooks, Agents,
and MCP**), moves linked targets and global instruction packs into declarative
`config.toml` (`version = 3`), graduates `dalo mcp` out of beta, and adds full
Google Antigravity parity (`~/.gemini/AGENTS.md`, `~/.gemini/config/hooks.json`,
canonical agents, native plugins, and `~/.gemini/config/mcp_config.json`).

### What to back up

Before migrating, copy these files and directories from your store (usually
`~/.dalo`) if present:

- `config.toml` for sources, targets after migration, and global instruction selections.
- `approvals.toml` for approval decisions, and `local/` for your own skills and packs.
- `mcp/` for MCP definitions, selections, approvals, and local credential bindings.
- `source-lock.toml` for exact personal catalog pins.
- `state.toml` for targets on 1.x and slots protected by `dalo resolve keep`.
- `lock.toml` for file-specific and target-specific instruction bindings and
  records of managed deliveries.

Keep any uncommitted changes or unpushed commits in a source checkout separately.

### Migrate a 1.x store

1. Install Dalo 2.0 and inspect what will change without writing anything:

   ```sh
   dalo status
   dalo --dry-run migrate-v2
   ```

2. Run the guided migration (interactive confirmation by default, or pass
   `--yes` in scripts):

   ```sh
   dalo migrate-v2
   ```

What `dalo migrate-v2` does:

- **Automatic backup first:** copies `config.toml`, `state.toml`, `lock.toml`,
  and `approvals.toml` into `<store>/backup-v1/v1-<timestamp>/` before writing.
  Keep the separate backup above for the rest of the store.
- **Declarative targets (`config.toml` v3):** copies your linked targets from
  `state.toml` into `[[targets]]` in `config.toml`. An empty list means no
  linked targets. Use `dalo target unlink <target>` to clean up managed files.
- **Recovery:** Keep `lock.toml` for file-specific and target-specific
  instruction bindings. If you lose it, `dalo sync` rebuilds global packs.
  Review any changed blocks before re-enabling individual bindings with
  `dalo instructions enable <pack> <file>` or `--target <agent>`.
- **Global instruction packs:** promotes active packs that targeted native user
  instruction files (`~/.codex/AGENTS.md`, `~/.claude/CLAUDE.md`,
  `~/.gemini/AGENTS.md`, `~/.config/opencode/AGENTS.md`) into
  `[instructions].global` in `config.toml`, and delivers any missing blocks to
  your other linked native targets. Explicit project instruction files (such as
  `./AGENTS.md`) stay file-scoped and untouched.
- **No approvals lost:** existing `approvals.toml` records stay intact.

The preview checks planned deliveries for missing packs and conflicting blocks.
If a write fails, Dalo attempts to restore the previous files. Check the reported
backup if recovery fails. After migration, use `dalo --dry-run instructions
reconcile` to preview missing global blocks. Packs enabled with `--target` on
v3 stay scoped to those targets.

What changed in Dalo 2.0 CLI behavior:

- `dalo instructions enable <pack>` and `dalo instructions disable <pack>` now
  default to **all linked targets** with a native user instruction file (you no
  longer need to repeat `--target` or raw file paths for global packs; explicit
  `<file>` and `--target` flags remain supported). Running
  `dalo instructions disable <pack> --target <agent>` on a globally enabled
  pack now refuses before mutating any file and directs you to disable it
  globally without `--target`.
- `dalo instructions list` now reports globally enabled packs with linked
  target coverage (even when no compatible targets are linked yet), explicit
  scoped bindings, and available disabled packs; `dalo instructions show <pack>`
  inspects a pack's destinations and rendered body read-only.
- `dalo target unlink <target>` now also removes Dalo-owned managed global
  instruction blocks from that target's native instruction file while keeping
  all user-authored prose intact.
- `dalo plugin review` now offers global activation for a plugin's recommended
  instruction packs alongside the review of tools and hooks. `dalo plugin
  decline` makes `--rule-id` optional (defaulting to `decline-<slug>`), and
  `dalo plugin undecline <ref>` removes local decline policy rules.
- `dalo mcp` graduated in 2.0 and supports Claude Code, Codex, and Google
  Antigravity. See the [MCP guide](mcp.md). When the sibling MCP store is
  initialized, global `dalo status` includes a compact `mcp:` summary section
  (and an optional `mcp` field in `status --json`), omitted in project scope
  and whenever MCP is uninitialized.
- **Unified CLI flags (breaking 1.x flag names removed without aliases):**
  - `dalo promote <skill> --target <team>` → **`dalo promote <skill> --to <team>`** (`--target` now exclusively refers to agent targets across the CLI)
  - `dalo source add ... --subpath <dir>` → **`dalo source add ... --path <dir>`** (matching `project add --path` and `team catalog add --path`)
  - `dalo team catalog add ... --version <rev>` → **`dalo team catalog add ... --ref <rev>`** (matching `source add --ref` and `project add --ref`)
- `dalo source remove <id>` now refuses to delete a checkout with uncommitted/untracked files or unpushed commits unless `--keep-checkout` or `--force` is passed.

To roll back a 2.0 migration, reinstall Dalo 1.x and restore the files from
`<store>/backup-v1/v1-<timestamp>/`.

### Related

- [Compatibility and stability](compatibility.md) — the current 2.x contract,
  including how Dalo handles upgrades and downgrades.
- [Security overview](security.md) — the trust boundaries, the approval model,
  and what the preflight does and does not block.
- [Troubleshooting and FAQ](troubleshooting.md) — every diagnostic code with
  the command that clears it.

---

## Upgrading from 0.x to 1.0

This section is for someone who still runs Dalo 0.x and is moving forward. It
answers four questions: do I have to do anything, what does the first run
print, which spellings are gone, and what happens if I have to go back.

> **Installing Dalo 2.0 or later?** The steps and transcripts in this section
> describe a 1.x binary. A 2.0 binary reads the same 0.x store, but `config.toml`
> no longer migrates on its own: after the first `dalo sync`, follow
> [Upgrading from 1.x to 2.0](#upgrading-from-1x-to-20) above, starting with
> `dalo --dry-run migrate-v2`. [With Dalo 2.0 or later](#with-dalo-20-or-later)
> lists what the first run prints differently.

> **Release notes: [what 1.0 changes, and
> why](https://github.com/sebastian-software/dalo/releases/tag/dalo-v1.0.0)** —
> the highlights since 0.6, the breaking changes with their replacements, and
> the same upgrade summary in short. The identical text opens the 1.0.0 entry in
> [CHANGELOG.md](../CHANGELOG.md).

**Short answer for a 1.x binary: install it and run `dalo sync`. The 1.x line
has no migration command, nothing is unlinked, and no approval has to be granted
again.** With 2.0 or later, run `dalo sync` and then `dalo migrate-v2`, as
described above. The rest of this section is what you see while that happens,
plus the four CLI spellings that were removed before the 1.x line froze.

### Supported upgrade paths

Any store written by Dalo **0.6.0 or later** opens in 1.0 with no manual steps.
There is no intermediate version you have to install on the way.

This is not a claim; it is a test. `tests/upgrade.rs` restores a store written
by the *released* 0.6.0, 0.9.2, 0.12.0, and 0.15.1 binaries into a temporary
root and runs what a person runs after upgrading — `status`, `doctor --check`,
`sync --dry-run`, `sync`, `sync` again, `status --json`. For every fixture it
asserts that the resolved skill set is unchanged, that no owned symlink is
removed or repointed, that an unmanaged directory is left alone, that the
second `sync` is a pure no-op, and that `doctor --check` exits `0`. The
fixtures live in
[`tests/fixtures/stores/`](https://github.com/sebastian-software/dalo/blob/main/tests/fixtures/stores/README.md)
and every persisted file in them is byte for byte what the released binary
wrote.

A store older than 0.6.0 is not covered by a fixture. Dalo still carries the
read paths for it, but the honest answer is that nobody tests it — take a copy
of the store first.

### What the first run does

Migration is lazy. A newer Dalo reads an older file, upgrades it in memory, and
persists the current version the next time it writes that file at all. Because
of that, a file no command has written yet keeps its old version on disk, which
is correct but invisible — so `dalo doctor` prints one `schema_migration_pending`
line per file that will migrate on its next write.

The transcript below is real 1.x output. It was produced by building the 1.x
tree (`cargo build`), restoring the 0.9.2 fixture store the way `tests/upgrade.rs`
does, and running `doctor`, `sync`, `doctor`. Only the throwaway root is
shortened, to `…`; every other character is what the binary printed. A 2.0
binary prints a few different lines; see
[With Dalo 2.0 or later](#with-dalo-20-or-later).

Git does not track empty directories, so a restored fixture needs its checkouts'
empty `refs/` and `objects/` recreated before Git will recognize them. Without
that the `local` source reports a `dirty_source` warning that no real upgrade
produces, so the run behind this transcript recreates them first.

#### Before the first sync

```text
$ dalo doctor
summary: errors=0 warnings=0 info=5 ok=23
info    autosync_not_installed: scheduled synchronization is not installed
info    protected_skill_kept: protected slot `generic:keep-mine` is kept at `target[generic]:/keep-mine`
info    schema_migration_pending: `config.toml` is at schema version 1 and is read as 2; the next config write persists the migration
info    schema_migration_pending: `lock.toml` is at schema version 1 and is read as 6; the next `dalo sync` persists the migration
info    schema_migration_pending: instruction pack `local:house-style` renders a legacy managed block in `…/AGENTS.md`; the next `dalo sync` rewrites it without pack metadata
details: 23 ok findings omitted; use --json for the full report
```

`doctor` exits `0`. These are `info` findings, not problems: nothing is broken
and nothing is waiting for you.

#### The sync itself

```text
$ dalo sync
existing noop       target[generic]:/copy-editing -> store:/sources/public/checkout/skills/copy-editing
existing noop       target[generic]:/local-note -> store:/local/skills/local-note
existing noop       target[generic]:/team-review -> store:/sources/team/checkout/skills/team-review
synced: 3 skills across 1 target (links: 3 unchanged)
security preflight: deterministic checks only
```

Every link is `noop`. The migration happened inside the files Dalo owns; the
agent folder did not move.

#### After the first sync

```text
$ dalo doctor
summary: errors=0 warnings=0 info=3 ok=23
info    autosync_not_installed: scheduled synchronization is not installed
info    protected_skill_kept: protected slot `generic:keep-mine` is kept at `target[generic]:/keep-mine`
info    schema_migration_pending: `config.toml` is at schema version 1 and is read as 2; the next config write persists the migration
details: 23 ok findings omitted; use --json for the full report
```

`lock.toml` and the instruction block are done. `config.toml` is still on
version 1 because **`sync` does not write `config.toml`**. On 1.x, it migrates
the first time you change a setting, add a source, or link a target. Leaving it
is safe; the line is there so the state is visible rather than silent.

#### With Dalo 2.0 or later

The same 0.9.2 store, opened by a 2.0 binary, differs from the 1.x transcript
above in three ways. Before the first sync, `doctor` prints these two lines in
place of the 1.x `config.toml` line:

```text
info    schema_migration_pending: `config.toml` is at schema version 1. Preview the upgrade to version 3 with `dalo --dry-run migrate-v2`
info    schema_migration_pending: `state.toml` is at schema version 1 and is read as 2; the next state write persists the migration
```

- The first `sync` clears the `state.toml` line. The `config.toml` line stays
  after every `sync` and every ordinary config write: only `dalo migrate-v2`
  moves `config.toml` forward, to version 3. Follow
  [Migrate a 1.x store](#migrate-a-1x-store).
- The first `sync` also delivers the bundled `dalo` assistant skill into each
  linked target.

#### Which file migrates when

| File | Migrates on | Reported by `doctor` until then |
| --- | --- | --- |
| `lock.toml` (1–5 → 6) | the next `dalo sync` | yes |
| `state.toml` protected slot recorded as a path | the next state write, which `sync` performs | yes |
| An instruction managed block that still carries pack metadata | the next `dalo sync` | yes |
| `config.toml` (1 → 2) on 1.x | the next config write: a setting, a source, a target | yes |
| `config.toml` (1 or 2 → 3) on 2.0 or later | only `dalo migrate-v2`; ordinary config writes keep the old schema | yes |
| `state.toml` (1 → 2) on 2.0 or later | the next state write, which `sync` performs | yes |
| `source-lock.toml` (1–2 → 3) | the next catalog write: `source select`, `source unselect`, or `source refresh` | yes |

A store carried since 0.6.0 shows all five 1.x rows at once, plus one warning that is
**not** automatic, because only a person can decide what the record meant:

```text
warning legacy_approval_record: legacy approval `launch-copy` found for `public:launch-copy`; re-approve as `public:launch-copy` next=dalo approve skill public:launch-copy
info    schema_migration_pending: `config.toml` is at schema version 1 and is read as 2; the next config write persists the migration
info    schema_migration_pending: `lock.toml` is at schema version 1 and is read as 6; the next `dalo sync` persists the migration
info    schema_migration_pending: `source-lock.toml` is at schema version 2 and is read as 3; the next catalog write persists the migration
info    schema_migration_pending: instruction pack `local:house-style` renders a legacy managed block in `…/AGENTS.md`; the next `dalo sync` rewrites it without pack metadata
info    schema_migration_pending: protected slot `keep-mine` is recorded as an absolute path and is read as a target slot; the next state write persists the migration
```

An approval that names only a skill, without its source, is ambiguous across
sources. Dalo keeps the skill pending and names the exact command to re-grant
it; run that command once and the warning is gone. Every other line clears
itself.

The full list of older shapes Dalo accepts on read is
[Accepted 0.x Store Shapes](reference.md#accepted-0x-store-shapes).

### Removed flags, spellings, and platforms

Four CLI spellings and one release platform were removed before 1.0 froze the
surface, so that nothing deprecated enters the 1.x line. Cursor's former target
ID was absent from Dalo 1.0 and 1.1, then returned after its symlink behavior
was verified. The Cursor row below applies only to those older binaries; the
other error lines are what the current binary and installer print.

| Removed | Replacement | What you see now | Exit |
| --- | --- | --- | --- |
| `--yes` (global) | none — drop it | `error: unexpected argument '--yes' found` | `2` |
| `audit --agent <reviewer>` | `audit --reviewer <reviewer>` | `error: unexpected argument '--agent' found` | `2` |
| `source select <id> --unselect <skill>...` | `source unselect <id> <skill>...` | `error: unexpected argument '--unselect' found` | `2` |
| `--refresh` (`audit`, `adopt`, `approve skill`, `resolve adopt`) | `--refresh-audit` | `error: unexpected argument '--refresh' found` | `2` |
| target ID `cursor` in Dalo 1.0/1.1 | `dalo target link generic ~/.cursor/skills` | older binary: ``error: unknown target `cursor`; known targets: claude, codex, generic, hermes, openclaw, opencode`` | `1` |
| Intel macOS release archives (`x86_64-apple-darwin`) | the Apple Silicon build on an Apple Silicon Mac; `cargo install dalo` on an Intel Mac, which compiles from source | `dalo installer: Intel Macs are no longer supported` | `1` |

Two of them come with clap's own hint, which is usually enough to fix a script
without reading anything else:

```text
$ dalo audit public:copy-editing --refresh
error: unexpected argument '--refresh' found

  tip: a similar argument exists: '--refresh-audit'

Usage: dalo audit --refresh-audit <SKILL>

For more information, try '--help'.
```

```text
$ dalo source select public --unselect skills/copy-editing
error: unexpected argument '--unselect' found

  tip: to pass '--unselect' as a value, use '-- --unselect'

Usage: dalo source select <ID> <SKILLS>...

For more information, try '--help'.
```

`--yes` never confirmed a prompt, implied `--replace`, created a commit, or
granted an approval — it was documented as a no-op. Removing it changes no
behavior beyond the new error, so a script that passed it can simply stop.

#### About Cursor

Cursor is now a supported built-in target. Cursor 3.13.25 discovered and invoked
Dalo-managed symlinked skills from both user-level and project-level skill
directories. The built-in `codex` target continues to reach Cursor through its
`~/.agents/skills` compatibility path.

Use `cursor` for the default user-level directory, or pass a project path:

```sh
dalo target link cursor
dalo sync
dalo target link cursor /path/to/repo/.cursor/skills
dalo sync
```

See the [Cursor support notes](agents.md#cursor) for verified versions and the
instruction-file mapping.

### Other changes a 0.x user notices

Only behavior confirmed against this tree is listed here.

- **`doctor` prints migration lines in text mode.** `schema_migration_pending`
  is an `info` finding, and text mode prints every info finding; only `ok`
  findings are summarized. It describes a change Dalo is going to make to your
  own files, and it does not affect `doctor --check`.
- **Instruction managed blocks lose their pack metadata.** The next `sync`
  re-renders the block without it — but only when the block still matches
  Dalo's exact older rendering byte for byte. A block you edited by hand is
  left alone and reported instead.
- **A bare skill approval stays pending.** See the warning above; it was
  already rejected in 0.6.0, and 1.0 now names the command that fixes it.
- **`opencode` is a supported built-in target** with the default path
  `~/.config/opencode/skills`, and no built-in target is labelled experimental
  any more.
- **A protected unmanaged skill is re-recorded as a target slot.** A 0.6.0
  store recorded it as an absolute path; `sync` rewrites it so a later `sync`
  cannot mistake the slot for an orphan and unlink it. Nothing on disk moves.

### Downgrade

Downgrade is not supported, and Dalo fails closed rather than pretending
otherwise. An older binary that meets a file written by a newer one refuses to
read it. It never truncates the file, ignores fields it does not know, or
rewrites it at the version it understands.

How far back you go and which features you used decide what you see. The core
schema version numbers have not changed since 0.15.1, but 1.0 adds optional
source-subpath fields and the assistant's own bundle receipt. Unchanged version
numbers do not guarantee that an older binary accepts new fields; do not rely
on a downgrade to 0.15.1. Earlier schema versions fail explicitly. This is the
released 0.12.0 binary against a store the current binary had just synced:

```text
$ dalo status
error: unsupported schema version 6 in `…/lock.toml`; this dalo supports version 4; upgrade dalo
```

`status` and `sync` exit `1` and write nothing. `doctor` still exits `0`,
because it is a report, and surfaces the same refusal as an error finding:

```text
error   lock_invalid: user lock could not be read: unsupported schema version 6 in `…/lock.toml`; this dalo supports version 4; upgrade dalo next=dalo sync
error: check failed: doctor found 1 error findings
```

`doctor --check` exits `1`. Afterwards `lock.toml` still reads
`schema_version = 6`: the store was not modified.

Before 0.12.0 the file is rejected while parsing instead, because those
releases reject unknown fields before they reach the version check. The outcome
is identical — exit `1`, nothing written.

**To recover, upgrade Dalo again.** The store was not touched, so the newer
binary picks up exactly where it left off. If you must stay on the older
version, restore the store from a backup taken before the newer binary ran;
there is no supported way to convert a newer store back.
