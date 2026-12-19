# Compatibility and Stability

This is the compatibility contract for Dalo 2.x, beginning with 2.0.0.
Tier 1 covers the interfaces you can rely on when upgrading within the major
release line. The [changelog](../CHANGELOG.md) records what changed in each
release, and the [upgrade guide](upgrading.md) explains how to migrate a 1.x store.

## Tier 1: Stable in 2.x

These surfaces change only in a major release, and only after a deprecation
period (see [Change policy](#change-policy)).

### Commands and flags

The [command reference](reference.md) defines the stable commands and flags.
That includes "Command Reference", "Global Flags", and the
[`dalo mcp` commands](reference.md#dalo-mcp), which graduated in 2.0.
Commands and flags explicitly labeled experimental belong to
[Tier 2](#tier-2-experimental). New commands, new subcommands, and new optional
flags are additive and may arrive in any minor release.

The global flags are `--store <PATH>`, `--project <DIR>`, `-g`/`--global`,
`--json`, `--dry-run`, `--color <WHEN>`, `-h`/`--help`, and `-V`/`--version`.

### Exit codes

| Code | Name | Meaning |
| --- | --- | --- |
| `0` | success | Command completed. |
| `1` | expected failure | User-actionable input or state problem. |
| `2` | usage error | Invalid arguments or flags; plain text even with `--json`. |
| `3` | unsafe state | Dalo refused to mutate because the state needs human attention. |
| `4` | environment problem | Dependency, path, Git, filesystem, or external command problem. |

A command that exits `0` today does not start exiting non-zero for the same
input within 2.x, and no existing code is reassigned to a different meaning.
New codes above `4` would be a breaking change and are reserved for a major.
The only exceptions are fixes made under rule 5 of the
[change policy](#change-policy); each is listed under
[Compatibility exceptions](#compatibility-exceptions).

### `--json` output

The top-level shape of every report listed in
[JSON Output Shapes](reference.md#json-output-shapes) is stable, including the
documented field names, their types, and the `snake_case` enum spellings in the
"Common status values" table. Errors keep the documented
`{"error":{"code":"...","message":"..."}}` envelope on stderr.

The documented [MCP reports](reference.md#mcp-errors-and-json-output) follow
the same contract. The optional error `reason` and its values are
[Tier 2](#tier-2-experimental). Script against the error `code` and exit code
and treat `reason` as additional detail that may change.

Within 2.x, existing stable fields keep their names and types, and existing
enum values keep their names. Minor releases can add fields or enum values.
**Consumers must ignore unknown fields and tolerate unknown enum values.**

Reports that carry their own `schema_version` follow the same rule as persisted
files below:

| Report | Field | Current |
| --- | --- | --- |
| `InstallationPlan` (`dalo plan`) | `schema_version` | `1` |
| `AuditReport` (`dalo audit`, embedded audits) | `schema_version` | `1` |
| `ApprovalListReport` (`dalo approve list`) | `schema_version` | `1` |
| `PackageValidationReport` (`dalo plugin validate`) | `schema_version` | `1` |
| `PluginReviewReport` (`dalo plugin review`) | `schema_version` | `2` |

### Persisted files

Dalo reads and writes these files. Each carries a version field; Dalo rejects a
version it does not support instead of guessing.

| File | Location | Version field | Current |
| --- | --- | --- | --- |
| [`config.toml`](reference.md#configtoml) | store root | `version` | `3` (versions `1` and `2` are read and migrated forward; `dalo migrate-v2` performs a guided upgrade with backup) |
| [`state.toml`](reference.md#statetoml) | store root | `schema_version` | `2` (version `1` is read and migrated forward; partly irreplaceable, so back it up: it alone records slots kept with `dalo resolve keep`, and on a `config.toml` below version 3 the linked targets) |
| [`lock.toml`](reference.md#locktoml) | store root | `schema_version` | `6` (versions `1`–`5` are read and migrated forward; partly irreplaceable, so back it up: file-specific and target-specific instruction bindings exist only here. When the file is missing, `dalo sync` rebuilds it only on a version 3 `config.toml` with a present, valid `approvals.toml`; otherwise it refuses and exits 1, or 4 when `approvals.toml` exists but cannot be read. A dangling `lock.toml` symlink is not missing: `sync` exits 4 instead of replacing it, see [Compatibility exceptions](#compatibility-exceptions)) |
| [`approvals.toml`](reference.md#approvalstoml) | store root | `schema_version` | `1` |
| [`source-lock.toml`](reference.md#source-locktoml) | store root | `schema_version` | `3` (versions `1` and `2` are read and migrated forward; holds the authoritative personal catalog pins and inventory snapshots, so back it up; selections persist in `config.toml`. Without its pin, a team catalog checkout is not reused: `sync` exits 1, see [Compatibility exceptions](#compatibility-exceptions)) |
| [`.dalo-bundle.toml`](reference.md#bundled-assistant-receipt) | `local/skills/dalo/` | `schema_version` | `1` |
| [`dalo.toml`](reference.md#team-repository-dalotoml) | team repository root | `schema_version` | `3` (versions `1` and `2` remain supported; `team init` writes version `1`) |
| [`dalo-project.toml`](reference.md#dalo-projecttoml) | project root | `schema_version` | `3` (versions `1` and `2` remain supported; `init` writes version `1`) |
| [`PLUGIN.toml`](reference.md#plugintoml-portable-plugins-tools-and-hooks) | `plugins/<name>/` in a source | `schema_version` | `1` (tool descriptor `1`, hook descriptor `1`) |

Older `config.toml` and `lock.toml` files without `sources[].subpath` continue
to use the checkout root as the inventory root.

Consumer-local audits of pending team catalog pins use an additive candidate
envelope with `schema_version = 1` under the isolated `audits/candidates/v1/`
namespace. Its identity binds the source reference, content hash, team and
catalog provenance, exact commit, scope, and selected skill set. Candidate
acceptance cannot be reused by an installed-target audit or by another
candidate, and legacy audit analysis may inform a candidate scan without
carrying legacy risk acceptance into the candidate authority. Unsupported,
malformed, or mismatched candidate envelopes fail closed and are never
overwritten. The candidate envelope is an implementation detail; use
`dalo audit --candidate` and `dalo approve list` rather than reading it directly.

The candidate selector is additive CLI behavior: existing `dalo audit
<skill>` semantics and `AuditReport` fields remain unchanged, while candidate
JSON adds the optional `candidate` provenance object. A candidate acceptance is
not a team-manifest migration or a trust transfer; it becomes active only when
the ordinary sync installs the exact commit. The pre-commit rollback boundary
restores the prior derived checkout and locks before a failed user-lock write;
after a successful user-lock commit, recovery retains the new commit and
repairs only the affected projection.

Two further author-facing files are versioned the same way and follow the same
rule: [`DELIVERY.toml`](reference.md#deliverytoml-provider-builds) provider
builds (`schema_version = 1`) and
[`AGENT.md`](reference.md#agentmd-canonical-packages) canonical agent packages
(`schema_version: 1` in frontmatter).

The promise is: a file written by a 2.x Dalo is readable by every later 2.x
Dalo, and a file you hand-authored against the documented schema keeps working.
The internal layout *around* those files is not covered — see
[Tier 3](#tier-3-not-covered).

The additive `assistant-links.toml` receipt uses `schema_version = 1` and a
`links` array of canonical companion symlink paths. It grants ownership only of
links to the verified local Dalo bundle. It does not enroll those folders as
general targets. Unknown receipt versions block automatic companion setup.

### Environment variables

| Variable | Read by | Purpose |
| --- | --- | --- |
| `DALO_STORE` | CLI | Override the default store path; `--store` takes precedence. |
| `DALO_GIT_TIMEOUT_SECS` | CLI | Positive timeout in seconds for ordinary Git subprocesses, including MCP reads. Optional reporting and update statistics use a separate short bound for local origin lookup. |
| `DALO_GENERATOR_TIMEOUT_SECS` | CLI | Positive timeout in seconds for sandboxed `DELIVERY.toml` generator builds (default `120`). |
| `DALO_OFFLINE` | CLI | Skip passive update checks and usage-reporting network requests, including deletion and permission syncs. |
| `DALO_UPDATE_CHECK` | CLI | `never` (also `off`, `false`, or `0`) disables passive update checks locally and in CI. |
| `DALO_TELEMETRY` | CLI | `off` (also `0`, `false`, `no`, or `disabled`) disables usage reporting and aggregate update-request statistics while keeping update checks available. |
| `DALO_SERVICE_METRICS` | CLI | `off` (also `0`, `false`, `no`, or `disabled`) opts out of aggregate update-request statistics while keeping update checks available. |
| `DO_NOT_TRACK` | CLI | `1` stops usage collection, discards unsent usage, and opts out of aggregate service statistics (`DNT: 1`). |
| `DALO_TELEMETRY_CI_STATE` | CLI | Absolute path to an existing private directory dedicated to an authorized CI job (also accepts `APP_TRACKING_CI_STATE_DIR`). |
| `APP_TRACKING_TELEMETRY` | CLI | `off` (or any value other than `on`) suppresses usage reporting and service statistics across tools. |
| `APP_TRACKING_SERVICE_STATISTICS` | CLI | `off` (also `0`, `false`, `no`, or `disabled`) opts out of aggregate update-request statistics across tools. |
| `APP_TRACKING_CI` | CLI | `telemetry-v1` identifies the disclosure reviewed by a CI operator before running `dalo telemetry enable-ci`. |
| `APP_TRACKING_STATE_DIR` | CLI | Override the default private reporting state directory. |
| `APP_TRACKING_NPM_NODE_MAJOR` | npm launcher, CLI | Node.js major version passed by the npm/npx launcher for aggregate update-request statistics. |
| `DALO_ASSISTANT_CHECK` | CLI | `never` disables automatic bundled assistant setup; explicit commands and delivery of an installed bundle through ordinary sync still work. |
| `DALO_INSTALL_CHANNEL` | CLI | Launcher-provided installation context used for the upgrade hint. |
| `NO_COLOR` | CLI | Disable ANSI color output when set. |
| `DALO_TARGET` | `install.sh` | Release target override; see [installer variables](../site/install.md#installer-environment-variables). |
| `DALO_VERIFY` | `install.sh` | Signature-verification mode. |
| `DALO_LINUX_LIBC` | `install.sh`, npm launcher | Force `gnu` or `musl` selection. |
| `DALO_INSTALL_DIR` | `install.sh` | Destination directory for the binary. |
| `DALO_VERSION` | `install.sh`, npm launcher | Pin the version to fetch. |
| `DALO_CACHE_DIR` | npm launcher | Cache directory for downloaded archives. |

An unset variable always keeps the documented default behavior. Within a major
release line, none of these is removed and none changes meaning.

### Install channels

| Channel | Name |
| --- | --- |
| Hosted installer | `curl -fsSL https://dalo.sh/install.sh \| sh` |
| npm / npx | [`getdalo`](https://www.npmjs.com/package/getdalo) |
| Homebrew | `brew install sebastian-software/tap/dalo` |
| mise | `mise use -g github:sebastian-software/dalo` |
| Nix flake | `nix profile install github:sebastian-software/dalo` |
| Debian package | Download the `amd64` or `arm64` `.deb` from GitHub Releases and install it with `sudo apt install ./dalo_<version>_<architecture>.deb`; requires glibc 2.23+ and Git. |
| Cargo | `cargo install dalo` |
| Release archives | GitHub Releases, tag `dalo-v<version>` |

Each channel remains available for every 2.x release. Retiring a channel is a
breaking change for the people who use it and happens only in a major, with the
usual one-minor deprecation notice.

### Agent targets

Target IDs are stable in the sense that an ID documented as supported keeps
working and keeps its meaning. Which targets are supported, and at which level,
is tracked in the agent matrix rather than promised here — see
[agent integration](agents.md) and `dalo target detect`, whose JSON reports each
target's `support` level (`supported` or `experimental`).

## Tier 2: Experimental

Experimental surfaces are usable and documented, but they may change or be
withdrawn in any release, including a patch. They are always labeled where they
appear.

| Surface | Where it is labeled |
| --- | --- |
| The optional MCP error `reason` and its values | [MCP errors and JSON output](reference.md#mcp-errors-and-json-output) |
| The Portable Agent Packages specification, draft 0.1 | [`docs/spec/README.md`](spec/README.md) — "experimental author-facing profile", a proposal for interoperability, not an adopted standard |
| Provider plugin and hook projections (the native files under `plugins/` and `hooks/` in the store, and the provider mappings behind them) | [`docs/spec/compatibility.md`](spec/compatibility.md) — evidence at pinned provider baselines, not a promise of equivalent semantics |
| Targets whose `support` is `experimental` — no built-in target carries that level | [`dalo target detect`](reference.md#dalo-target-detect) and its `TargetSupport` field |
| The `dalo telemetry` subcommand tree | Delegated to the shared `app-tracking` SDK; subcommand flags and JSON output follow the `app-tracking` crate contract, while the privacy opt-out environment variables (`DO_NOT_TRACK`, `DALO_TELEMETRY`, `DALO_SERVICE_METRICS`, `DALO_OFFLINE`) remain Tier 1 |

Two distinctions are worth stating plainly:

- The `PLUGIN.toml` **file format** that Dalo reads is tier 1. The
  cross-implementation **specification** built on it is a draft, and so is any
  claim that another tool interprets it the same way.
- A provider projection is experimental because the *provider's* native format
  is outside Dalo's control. The portable package you authored stays stable;
  the compiled output for a given harness may need to change when that harness
  changes.

## Tier 3: Not covered

These may change in any release without notice.

- **Human-readable output.** Wording, layout, color, ordering, hints, and the
  suggested next command in text mode. Script against `--json` and the exit
  codes instead. Scraping text output is the single most common way to build a
  brittle integration.
- **Store-internal layout.** Everything under the store that is not a persisted
  file named in tier 1: `sources/`, `local/`, `tools/`, `generated/`,
  `audits/`, `hooks/`, `plugins/`, `catalog-advance.toml`,
  `team-catalog-failures.toml`, `autosync.toml`,
  `autosync-run.toml`, the log files, and the lock files `.lock` and
  `.catalog.lock`. Read them with `dalo` commands, not directly.
- **The Rust library API.** The Rust library API is not a semver contract; the
  CLI, its exit codes, its `--json` output, and the files Dalo persists are.
  See [The Rust library API](#the-rust-library-api).
- **Diagnostic and finding identifiers as an exhaustive set.** Individual codes
  documented in [troubleshooting](troubleshooting.md) keep their meaning, but
  new codes appear as Dalo learns to detect more, so treat the set as open.
- **Upstream behavior.** What a given agent harness does with a materialized
  skill, instruction block, or projected hook.

## Change policy

1. **Breaking changes only in a major release.** Removing or renaming a
   command, flag, exit code, JSON field, environment variable, or persisted
   field is a major-version change.
2. **Deprecations are announced one minor ahead.** Anything scheduled for
   removal in the next major is marked deprecated at least one minor release
   earlier, documented as deprecated in the reference, and emits a runtime
   warning on stderr when used. The warning never changes the exit status and
   is suppressed in `--json` mode so machine consumers stay clean.
   For 1.x spellings removed in 2.0, see the [upgrade guide](upgrading.md).
   Older store formats that Dalo still reads are listed under
   [Accepted 0.x Store Shapes](reference.md#accepted-0x-store-shapes), and
   removed CLI spellings are mapped to their replacements in
   [Troubleshooting and FAQ](troubleshooting.md#my-script-uses-a-flag-dalo-no-longer-accepts).
3. **Stable JSON fields are never removed within 2.x.** A field that becomes
   meaningless keeps being emitted with a documented inert value until the next
   major. New fields are additive; consumers ignore what they do not know.
4. **Schema bumps migrate forward and fail closed on downgrade.** When a
   persisted schema version increases, a newer Dalo reads supported older
   formats and migrates them on write or through a guided upgrade. An older Dalo
   that meets a newer schema version refuses to operate and reports how to
   recover. To return to an earlier Dalo version, restore a backup. See
   [Upgrade and downgrade](#upgrade-and-downgrade) for what each direction
   actually does.
5. **Security fixes may break compatibility.** If the only safe fix for a
   vulnerability is a breaking change, it ships as soon as it is ready, is
   called out in the release notes, and the reasoning is recorded.

## Compatibility exceptions

These changes break a tier 1 promise within 2.x under rule 5 of the change
policy. Each one is called out in the release notes of the release that ships
it, and its reasoning is recorded here.

### Store file links Dalo cannot write through exit 4

**Before:** through Dalo 2.1.0, every write of a core store file
(`config.toml`, `lock.toml`, `state.toml`, `approvals.toml`) replaced a symlink
at that path with a regular file. A link whose target is missing counted as a
missing file. These commands exited `0`:

- `dalo init` with a dangling link for any of the four files wrote fresh files
  in place of the links.
- `dalo sync` with a dangling `lock.toml` link rebuilt the lock from an empty
  baseline. `dalo status` exited `1` there with an uninitialized-store error.
- `dalo sync`, `dalo target link`, and other commands that write `state.toml`
  replaced a dangling `state.toml` link.
- Any command that writes a store file whose link points into a directory Dalo
  cannot write, such as a read-only dotfiles checkout, replaced the link. That
  includes `dalo target unlink <target>`, which also removed the target's
  instruction block and lock entry first, and `dalo target link <target>`,
  which also created the target's skill directory.

A store file that is a FIFO, or links to one, made the command wait for a
writer forever; that includes the backup `dalo migrate-v2 --yes` and
`dalo instructions reconcile --yes` take before they change anything. A store
file that links to another special file, such as `state.toml` linked to
`/dev/null`, read as empty, so `dalo status` exited `1`, and `dalo sync` with
`source-lock.toml` linked to `/dev/null` exited `1` as well. An instruction
file replaced by a FIFO made `dalo status`, `dalo doctor`, and `dalo sync` wait
forever while its pack could still be read.

**Now:** Dalo reads and writes through a link to the regular file it points
at and leaves the link in place. Each case above exits `4`, the code for a
filesystem problem, names the store file, and writes nothing. A FIFO fails at
once with exit code `4`, and so does any other special file, such as
`/dev/null`: `dalo status` with `state.toml` linked to `/dev/null`, and
`dalo sync` with `source-lock.toml` linked to `/dev/null`, exit `4` instead of
`1`. `dalo target unlink` checks every store file it writes before it changes
anything, so a dangling `state.toml` link or a `config.toml` link into a
read-only directory exits `4` with the instruction files, `lock.toml`,
`state.toml`, and `config.toml` unchanged and the target still linked.
`dalo target link` checks them the same way before it creates the target's
skill directory: a dangling `state.toml` link or a `config.toml` link into a
read-only directory exits `4` instead of `0` with `state.toml` and
`config.toml` unchanged, the target not linked, and no new directory. An
instruction file replaced by a FIFO is read without waiting: `dalo status` and
`dalo doctor` report it as `malformed` and exit `0`, `dalo status --check`
exits `1`, and `dalo sync` exits `4`. When a later step of a command fails,
Dalo undoes its earlier store writes, and the instruction-file changes made
before them, through the same verified paths instead of replacing the link.

**Why:** replacing the link silently cut the store off from the file the user
keeps elsewhere on purpose, typically in a dotfiles repository or on a volume
that was not mounted at the time, and later edits went to a copy no one
tracks. The lock is also the only record of file-specific and target-specific
instruction bindings, so rebuilding it dropped them. A missing link target is
more often temporary than a deleted file, so Dalo reports the broken link and
leaves the decision to a person. A script that relied on exit `0` here was
relying on silent data loss.

**Recovery:** restore the link target, or make its directory writable, and
rerun the command. To use a regular store file instead, remove the link first;
`dalo init` and `dalo sync` then treat the file as missing.

### Ambiguous instruction block markers stop rewrites

**Before:** through Dalo 2.1.0, Dalo paired a pack's start and end marker
wherever they appeared in an instruction file. These cases exited `0`:

- A marker that shares its line with other text, such as
  `Intro <!-- dalo:start style -->`: `dalo status --check`, `dalo sync`,
  `dalo --dry-run sync`, `dalo instructions enable <pack>` with or without a
  file, and `dalo instructions reconcile --yes` all treated it as the block's
  boundary.
- A damaged end marker, such as `<!-- dalo:en style -->`, followed by the
  exact end marker later in the file, in prose or in a code fence:
  `dalo instructions enable <pack> <file>` paired the start marker with that
  later end marker and replaced everything in between, deleting the text
  there. `dalo sync` exited `1` there, because the block looked edited.
- A pack body with text that looks like a Dalo marker without matching the
  exact `<!-- dalo:start ` or `<!-- dalo:end ` spelling, such as
  `<!--dalo:start other -->` or `dalo:begin`: `dalo instructions enable` and
  `dalo sync` rendered it.
- A team or catalog block edited to include such text, such as `dalo:begin`:
  `dalo --dry-run instructions adopt <source:pack> <file>` and
  `dalo --dry-run source remove <source>` accepted it.

**Now:** such a block is `malformed`. `dalo status --check` exits `1`,
`dalo instructions reconcile --yes` exits `1`, and `dalo sync`,
`dalo --dry-run sync`, and `dalo instructions enable` exit `3`, the code for
state that needs a person. That includes `dalo sync` in the damaged-marker
case, which exited `1` before. A block is also `malformed` when its end marker
sits inside a code fence that opens within the block and closes after it,
including a fence inside a list item or block quote, such as `` - ```sh ``.
That fence check is only a guess at where a person moved a marker, so it never
applies to a block that is exactly what `lock.toml` recorded or what the pack
renders now: such a block is found, refreshed, and removed as usual. A
pack body with text that looks like a Dalo marker is refused with exit code
`3`, and so is a team or catalog block edited to include it:
`dalo --dry-run instructions adopt` and `dalo --dry-run source remove` exit `3`
instead of `0`. Text counts as marker text only when it spells
`dalo:start`, `dalo:begin`, or `dalo:end`, or a truncation of one at least two
letters long, followed by whitespace, `-->`, or the end of the line, or when an
HTML comment opens with the word `dalo`; prose such as `dalo:starter-kit` or
`dalo:endpoints` is still rendered. `dalo instructions disable` keeps exit code
`0`, but now drops only the lock entry and leaves the file untouched instead of
removing the block.

**Why:** commands replace or remove everything between a block's markers
without comparing it to what Dalo rendered. When a marker is ambiguous, that
span can hold text the user wrote, and rewriting it deleted that text. Dalo
cannot tell where such a block ends, so it refuses instead of guessing.

**Recovery:** put each marker alone on its own line and repair or delete a
damaged marker by hand, or delete the block by hand, then run `dalo sync`; see
[Instruction Block Drift](troubleshooting.md#instruction-block-drift). Remove text that looks like a
Dalo marker from a pack body before enabling it.

### Edited instruction blocks are never removed

**Before:** through Dalo 2.1.0, commands that remove a managed block removed
everything between its markers without comparing it to what Dalo rendered.
An edited block, or a block whose end marker was deleted so that the span ran
to a quoted end marker further down, lost the text between the markers. These
commands exited `0` and deleted that text:

- `dalo source remove <source>` and `dalo --dry-run source remove <source>`
  with an edited block of one of the source's packs.
- `dalo sync` that removes a source its team manifest no longer lists, with an
  edited block of one of that source's packs.
- `dalo instructions disable <pack> <file>`, `dalo instructions disable <pack>`
  for a global pack, and `dalo target unlink <target>` with an edited block.

**Now:** before Dalo removes a block, it compares the block's text, markers
included, with the render hash recorded in `lock.toml` for it, and accepts a
block without a matching hash only when it equals what the pack renders now.
The hash treats CRLF and LF line endings alike and every other byte as is, so
an edit counts unless it only changes line endings. Anything else is refused for that file, whether or not the pack
can still be read, and the file stays byte for byte as it was.
`dalo source remove` and `dalo --dry-run source remove` exit `3` instead of
`0` and write nothing, and so does a `dalo sync` that removes a source.
`dalo instructions disable` and `dalo target unlink` keep exit code `0`, drop
only the lock entry, and report the file as left untouched instead of
removing the block. When `dalo instructions disable <pack> <file>` leaves an
edited block of a global pack in the instruction file of a linked target, the
next sync no longer restores the block there: `dalo sync`,
`dalo sync --check`, and `dalo --dry-run sync` exit `1` instead of `0` until
the edit is resolved, and
`dalo status --check` reports the untracked block as instruction block drift
and exits `1` instead of `0` as well, so it agrees with sync. A global pack's block whose targets all left
`config.toml` is no longer removed by `dalo sync` at all: Dalo keeps the block
and its lock entry, stops refreshing it, and reports it as orphaned. With
another target still linked, an orphaned block never stops sync:
`dalo sync`, `dalo sync --check`, and `dalo --dry-run sync` exit `0` instead
of `1` when the block is edited or already gone from the file, and `0`
instead of `3` when its markers are damaged or ambiguous. `dalo status --check`
still exits `1` for those three. An orphaned block that is only outdated,
because its pack changed after its targets left, no longer counts as drift:
when it is the only one, `dalo status --check` exits `0` instead of `1`.
`dalo status` lists each orphaned block with the ways out.

**Why:** Dalo owns only the text it rendered. A block that no longer matches
that rendering holds text the user wrote, either inside the block or after a
removed end marker, and markers alone cannot tell the two apart. Removing it
silently deleted that text. A script that relied on exit `0` here was relying
on silent data loss.

**Recovery:** `dalo status` lists the edited block with the ways out. Keep the
edit with `dalo instructions adopt <source:pack> <file>`, or copy it into a
pack of your own, or discard it with `dalo instructions enable <pack> <file>`;
then rerun the command. To remove the block with the edit, delete it from the
file by hand. For an untracked edited block of a global pack, `dalo status`
also offers to delete the block by hand and run `dalo sync`, which renders the
pack there again, or to stop delivering the pack everywhere with
`dalo instructions disable <pack>`, which leaves the edited block in place.

### A team catalog checkout without a pin is not reused

**Before:** through Dalo 2.1.0, when `source-lock.toml` held no pin for a team
catalog, for example after the file was deleted, `dalo sync` reused whatever
Git checkout sat at the catalog's managed path in the store
(`sources/<id>/checkout`), moved it to the declared version, and exited `0`.

**Now:** `dalo sync` exits `1` with `source checkout already exists at ...
Dalo has no record of creating it` and leaves that checkout and its links as
they are. This holds even when the checkout is Dalo's own, intact, clean, and
at the declared commit.

**Why:** the pin in `source-lock.toml` is how Dalo proves that the directory
at that path is the checkout it cloned. Without it, the directory could be
another repository, a restored backup, or local work, and reusing it means
fetching into it, moving its `HEAD`, and later deleting it when the
declaration goes away. Dalo does not reuse or remove content it cannot prove
it created, so it stops and leaves the decision to a person.

**Recovery:** restore `source-lock.toml` from a backup and rerun `dalo sync`.
Without a backup, move `sources/<id>/checkout` aside, run `dalo sync` to clone
the declared version again, and delete the moved copy once it holds nothing
you need.

### A scoped team catalog checkout with local work is not replaced

**Before:** through Dalo 2.1.0, when the declared version of a scoped team
catalog (one declared with `path`) changed, `dalo sync` replaced the
checkout at the catalog's managed path with a fresh scoped clone and exited
`0` whenever its working tree was clean. That also happened when the checkout
held a stash, a local commit on a branch, or was another repository put at
that path.

**Now:** `dalo sync` exits `1` with `source checkout already exists at ...`
and leaves the checkout as it is when it holds a stash, a local branch or tag
with commits that are not upstream, or is not the scoped clone Dalo created
at the previously pinned commit.

**Why:** replacing the checkout deleted that work for good. A clean working
tree does not prove that a repository holds nothing of the user's, so Dalo
keeps it and leaves the decision to a person.

**Recovery:** move what you need out of the checkout (push the branch, apply
or drop the stash), or move `sources/<id>/checkout` aside, then rerun
`dalo sync`.

### A narrowed team catalog selection needs its accepted risk again

**Before:** through Dalo 2.1.0, some selections in catalogs whose directory
and skill names overlap, such as `+primary` where `extra/` declares skill
`primary` and `other/` declares skill `extra`, also delivered a directory that
was never selected. A risk accepted for such an update covered that wider
selection.

**Now:** Dalo delivers only the selected skills. The narrower selection has a
different selection hash, so a risk acceptance recorded for the wider one no
longer applies, and `dalo sync --check` exits `1` until the update is reviewed
again.

**Why:** delivering a skill nobody selected is a correctness and safety bug,
and an acceptance must match exactly what it was given for. Carrying the old
acceptance over to a different set of skills would weaken the audit boundary.

**Recovery:** review the update again with the audit command `dalo sync`
names, accept the risk if it is still acceptable, and rerun `dalo sync`.

### Staged updates audit every artifact they deliver

**Before:** through Dalo 2.1.0, the staged security audit that runs before a
tracking source, a catalog, or a team-declared catalog advances checked only
each skill's logical directory. `dalo sync` and
`dalo source refresh --advance` advanced and exited `0` when the blocking
findings sat only in a prebuilt provider artifact, or in a directory that an
existing link keeps reaching after the advance.
`dalo audit <source>:<skill>@<provider> --check` checked the installed
artifact even while a blocked update was staged, and
`dalo audit <source>:<selector>` picked the first skill when the selector
matched more than one.

**Now:** the staged audit covers every directory the update would deliver,
including each prebuilt provider artifact under its own
`<source>:<skill>@<provider>` decision, and every directory existing links
would still reach. `dalo sync` and `dalo source refresh --advance` exit `1`
with `staged security audit blocked upstream commit ...` and keep the live
checkout at the last accepted commit when any of them blocks.
`dalo audit <source>:<skill>@<provider> --check` audits the staged candidate
and exits `1` when it blocks. An ambiguous selector exits `1` with
`audit target ... is ambiguous; use one of: ...`.

**Why:** content that never passed the audit could reach agent folders, and an
acceptance could bind bytes other than the ones it was given for. Dalo
audits exactly what it delivers and records each decision for exactly what was
reviewed.

**Recovery:** inspect each blocked artifact with the `dalo audit` command the
error names, accept the risk with `--accept-risk` if it is acceptable, then
rerun `dalo sync`. For an ambiguous selector, use one of the listed
references.

### Agent approvals cover the package they were granted for

**Before:** through Dalo 2.2.1, `dalo approve agent <source>:<name>` recorded
`<source>:<name>` in `approvals.toml`, and that record kept activating the agent
whatever its package later contained. After a team or catalog source changed
the agent's `AGENT.md` or a support file, the next `dalo sync`, including a
scheduled autosync, projected the changed agent into provider folders without
a new review.

**Now:** an agent approval records the package hash it was granted for, as
`<source>:<name>@sha256:<package-hash>`, and activates the agent only while
its package still has that hash. A changed agent returns to pending approval
and is no longer projected: a plugin that lists it as optional is projected
without it, and one that requires it is withdrawn. A record written by Dalo
2.2.1 or earlier, without a hash, no longer activates the agent either. Such an
agent was active before and is pending after the upgrade. `dalo agent list`
names the reason (`changed_since_approval` or `approval_without_content_hash`
as `pending_reason` in JSON), `dalo status` lists the agent under
`stale_agent_approvals[]`, and `dalo doctor` reports a `pending_approval`
warning. Each shows the `dalo approve agent` command that clears it. When a
plugin requires such an agent, the withdrawn plugin needs review, so
`dalo status --check` and `dalo doctor --check` now exit 1 where they exited 0
before. `dalo sync --check` still exits 0, as it does for any pending agent. `dalo approve agent` adds `approval_value` to its JSON report,
`dalo status --json` adds `stale_agent_approvals[]`, and an `agent_activation`
decision in `dalo plugin review` carries the hash-bound `approval_value` and
reports a changed agent as `invalidated`. Local agents still need no
approval, and source, author, and org approvals still never activate an agent.

**Why:** an exact approval is a decision about the content that was reviewed.
Letting it carry over to content nobody reviewed allowed a source contributor
to change what an approved agent does without the user's consent.

**Recovery:** review the changed package before approving it again.
`dalo agent show <source>:<name> --json` reports the package directory as
`agent.path`; read `AGENT.md` and every support file there. If it is still
acceptable, run `dalo approve agent <source>:<name>`, then `dalo sync`. The new record replaces the old one. An older Dalo reads
the updated `approvals.toml`, because its schema version is unchanged, but
treats a hash-bound agent record as unknown and keeps that agent pending.

## Upgrade and downgrade

The [upgrade guide](upgrading.md) covers the 1.x to 2.0 migration, removed CLI
flags, and the backup files to keep. It also records the 0.x to 1.0 transition.

### Upgrade

Dalo can read older stores. To move linked targets and global instructions
into `config.toml` v3, preview `dalo --dry-run migrate-v2`, then confirm with
`dalo migrate-v2`. Review the [upgrade guide](upgrading.md) for backup and
rollback instructions. Ordinary config writes preserve the old schema until
you migrate.

Other files upgrade on their next write. See [Accepted 0.x Store
Shapes](reference.md#accepted-0x-store-shapes). For example, `dalo doctor`
can report both a pending config upgrade and a lock that will update on sync.

```text
info    schema_migration_pending: `config.toml` is at schema version 1. Preview the upgrade to version 3 with `dalo --dry-run migrate-v2`
info    schema_migration_pending: `lock.toml` is at schema version 1 and is read as 6; the next `dalo sync` persists the migration
```

Where an old record cannot be migrated automatically because only a person can
decide what it meant, doctor says so as a warning and names the exact command.
An approval record written before approvals were source-qualified is the one
case that exists today:

```text
warning legacy_approval_record: legacy approval `launch-copy` found for `public:launch-copy`; re-approve as `public:launch-copy` next=dalo approve skill public:launch-copy
```

This is covered by `tests/upgrade.rs`, which runs the current binary against
stores written by the released 0.6.0, 0.9.2, 0.12.0, and 0.15.1 binaries. See
[`tests/fixtures/stores/README.md`](https://github.com/sebastian-software/dalo/blob/main/tests/fixtures/stores/README.md).

### Downgrade

Downgrade is not supported, and Dalo fails closed rather than pretending
otherwise. An older binary that meets a file written by a newer one refuses to
read it; it never truncates the file, ignores the fields it does not know, or
rewrites it at the version it understands. The store is left exactly as it was.

What the older binary prints depends on how far back it is. From 0.12.0 onward
the refusal is the explicit schema check:

```text
error: unsupported schema version 6 in `/path/to/store/lock.toml`; this dalo supports version 4; upgrade dalo
```

Before that, the file is rejected while parsing, because those releases reject
unknown fields before they reach the version check:

```text
error: could not parse `/path/to/store/lock.toml`: TOML parse error at line 3, column 1
  |
3 | plugins = []
```

Either way the outcome is the same and is what matters: the command exits `1`,
nothing is written, and the store stays readable by the newer binary. `status`,
`sync`, and every other command that reads the lock behave identically.
`doctor` still exits `0` because it is a report, and surfaces the refusal as a
`lock_invalid` error finding; `doctor --check` exits `1`.

To recover, upgrade Dalo again — the store was not modified. If you must stay on
the older version, restore the store from a backup taken before the newer binary
ran; there is no supported way to convert a newer store back.

## Designed scale and performance envelope

**These numbers are an envelope, not a promise.** Nothing in this section is a
tier 1 surface: no release is rejected for missing a millisecond target, and the
figures move with your hardware, your filesystem, and the size of your sources.
They exist so that a team sizing Dalo — for a cron job, a shell prompt, or a
pre-commit hook — can tell whether a command costs a second or a minute.

The design target is the scale the v0.4 audit set: roughly **10 sources and 200
skills**. The reference scenario measured below is exactly that:

| Part of the scenario | Value |
| --- | --- |
| Sources | 10 — 6 tracking team sources, 4 pinned catalogs |
| Skills | 200 — 120 from team sources, 80 offered by catalogs |
| Active skills | 140 — every team skill plus 5 selections per catalog |
| Targets | 3, each a linked agent folder |
| Approvals | 4 source approvals, one per catalog |
| Instruction packs | 1, rendered into one instruction file |

Every source is a local Git repository, so the measurement isolates Dalo's own
work. Medians of three runs of a release build:

| Command | Median |
| --- | --- |
| `dalo sync` (first run, materializes everything) | 743 ms |
| `dalo sync` (no-op, nothing to change) | 658 ms |
| `dalo status` | 195 ms |
| `dalo status --json` | 196 ms |
| `dalo doctor` | 539 ms |

Measured on an Apple M1 Ultra (20 cores, 64 GB) running macOS 27.0, on an APFS
volume. **These are macOS numbers only**; no Linux measurement is published yet.

Two things to carry over to your own store:

- **Remote sources add network time on every `sync`.** A no-op `sync` still
  fetches each tracking team source, and it spawns one Git subprocess per
  source for the head commit plus six more per tracking source for the
  working-tree check, the remote transport check, the SSH configuration, the
  fetch, and the upstream comparison — 47 Git subprocesses for the scenario
  above. Against local repositories those are nearly free. Against remote ones,
  the round trips dominate everything in the table. Read commands are
  unaffected: `status`, `status --json`, and `doctor` never fetch.
- **Cost grows with sources and skills, not with time.** A store that has been
  in use for a year is no slower than a fresh one of the same size.

The scenario is generated by test support code, not by hand, so the table can be
reproduced:

```sh
cargo test --release --locked --test performance -- --ignored measure_the_reference_scenario --nocapture
```

The ordinary test suite enforces a Git subprocess budget on a smaller version
of the same scenario, including under coverage. A separate CI step runs the
timing guard with an uninstrumented release build on Linux and macOS. Five
adjacent pairs of warm no-op syncs alternate the small store and a single-source
baseline; the median of their ratios must stay within 6x. Every sample is logged.
The ratio reduces sensitivity to machine speed, but does not eliminate changing
runner load, filesystem effects, or instrumentation overhead. It is a regression
signal to investigate, not a portable latency promise.

## Supported platforms

Dalo relies on Unix symlink APIs and `$HOME` resolution; a non-Unix build fails
at compile time by design.

| Platform | Architectures | libc |
| --- | --- | --- |
| macOS | `aarch64` (Apple Silicon) | system |
| Linux | `x86_64`, `aarch64` | `gnu` and `musl` |

The published release targets are `aarch64-apple-darwin`,
`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
`x86_64-unknown-linux-musl`, and `aarch64-unknown-linux-musl`.

**Intel Macs are not supported.** The `x86_64-apple-darwin` build was
discontinued with 1.0, so no installer, Homebrew formula, or npm launcher
resolves an Intel macOS archive. `cargo install dalo` still works there,
because it compiles from source. Dalo 0.16.0 remains the last release with a
published Intel macOS archive.

**Windows is supported through WSL only.** Run Dalo inside a WSL Linux
distribution and point targets at paths inside that distribution. There is no
native Windows build. Follow native support in [issue #830](https://github.com/sebastian-software/dalo/issues/830),
where you can subscribe or add your case.

The minimum supported Rust version for building from source is the
`rust-version` field in `Cargo.toml`; every other mention of an MSRV is a
derived copy. Raising the MSRV is a minor-release change, not a major one, and
it never affects users who install a released binary.

## Support window

Security fixes for the 2.x line land in the latest 2.x release. The 1.x line
receives security fixes for six months from the 2.0 release date.
See [the security policy](../SECURITY.md) for how to report a vulnerability.

## The Rust library API

`cargo add dalo` works and docs.rs renders the crate, but the library is not a
product. The Rust library API is not a semver contract; the CLI, its exit codes,
its `--json` output, and the files Dalo persists are.

Concretely:

- The crate exists so that CLI handlers stay thin and behavior can be tested
  without spawning the binary. Modules, types, function signatures, and trait
  implementations may change in any release, including a patch.
- Modules that are pure CLI plumbing are hidden from the rendered
  documentation. Being visible on docs.rs is not a stability signal either way.
- If you are integrating with Dalo, use the CLI: `--json` output plus the exit
  codes is the documented, supported integration surface, and it is covered by
  tier 1.
- If you need a stable Rust API, open an issue describing the use case. A
  curated library crate is a deliberate decision with its own cost, not
  something that happens by accident because a module was public.

This is recorded as
[ADR 0008](adr/0008-compatibility-contract.md).

### Team manifests

Team `dalo.toml` supports schema versions 1, 2, and 3. Version 3 adds explicit
per-catalog `update = "track"`; omitted policies keep the existing pinned
behavior, including symbolic versions. Tracking stores the requested branch in
the generated source configuration and the exact commit in `source-lock.toml`,
using the existing store schemas. Older Dalo versions reject team schema 3;
upgrade consumers before publishing it. Full checkouts support tracking;
shallow scoped `path` catalogs continue to require exact commit pins.

### Project declarations

`dalo-project.toml` uses project schema version 1, 2, or 3, separate from team
manifests and machine-local store schemas. It contains target IDs and exact
source pins, not absolute target paths or approval records. Schema version 2
adds the optional `approval` field (`local` by default, or `declaration`); see
[Project installations](projects.md#approval-modes). Schema version 3 adds an
optional source path to scope checkouts to a repository directory. Schema
version 1 keeps its exact meaning, and `init` still writes it.

Dalo versions without support for a declaration's schema reject it instead of
guessing, so a team moves a declaration to schema version 2 or 3 only after
every teammate, CI job, and automation runs a version that supports it. Later
2.x versions keep reading supported older schema versions. The
[`dalo-project.toml` reference](reference.md#dalo-projecttoml) lists the fields.
