# Dalo User Reference

This is the user-facing reference for scripting Dalo and for understanding the files Dalo writes. It documents the current CLI and persisted schemas.

For a conversational interface to these operations, use the
[Dalo assistant skill](assistant.md) in your existing agent.

## Compatibility

This page describes current behavior. Whether a given command, flag, exit code,
JSON field, persisted file, or environment variable is a stability promise is
answered by [Compatibility and stability](compatibility.md): commands, exit
codes, `--json` top-level shapes, persisted schemas, environment variables, and
install channels are stable within a major version; surfaces marked
**experimental** here may change in any release; human-readable output text,
store-internal layout, and the Rust library API are not covered.

## Store Resolution

Dalo chooses the store path in this order:

1. `--store <PATH>`
2. `DALO_STORE`
3. `~/.dalo`

Relative store paths are resolved against the current working directory. `~` is expanded when used at the start of a path.

Without an explicit CLI or `DALO_STORE` override, the nearest `dalo-project.toml`
selects project scope. Discovery walks upward and stops at the Git repository
boundary. Use `--global` / `-g` to select `~/.dalo` even inside a project, or
`--project <directory>` to select a project explicitly. These flags conflict
with `--store`. See [Project installations](projects.md) for discovery,
interactive initialization, and the versioned definition.

## Environment Variables

| Variable | Purpose |
| --- | --- |
| `DALO_STORE` | Override the default store path; `--store` takes precedence. |
| `DALO_GIT_TIMEOUT_SECS` | Positive timeout in seconds for ordinary Git subprocesses, including MCP reads. Invalid or zero values use the built-in defaults. Optional reporting and update statistics use a separate short bound for local origin lookup. |
| `DALO_GENERATOR_TIMEOUT_SECS` | Positive timeout in seconds for sandboxed `DELIVERY.toml` generator builds (default `120`). Invalid or zero values fall back to `120`. |
| `DALO_OFFLINE` | Skip passive update checks and usage-reporting network requests, including deletion and permission syncs. |
| `DALO_UPDATE_CHECK` | Set to `never` (also `off`, `false`, or `0`) to disable passive update checks locally and in CI. |
| `DALO_TELEMETRY` | Set to `off` (also `0`, `false`, `no`, or `disabled`) to disable usage reporting and update service statistics while keeping update checks available. |
| `DALO_SERVICE_METRICS` | Set to `off` (also `0`, `false`, `no`, or `disabled`) to opt out of aggregate update-request statistics while keeping update checks available. |
| `DO_NOT_TRACK` | Set to `1` to stop usage collection, discard unsent usage, and opt out of aggregate service statistics (`DNT: 1`). Interactive update checks remain available. |
| `APP_TRACKING_TELEMETRY` | `off` or any value other than `on` suppresses usage reporting and service statistics. `on` and an unset variable allow Dalo to evaluate the saved choice. |
| `APP_TRACKING_SERVICE_STATISTICS` | Set to `off` (also `0`, `false`, `no`, or `disabled`) to opt out of aggregate update-request statistics across tools. |
| `APP_TRACKING_CI` | `telemetry-v1` identifies the disclosure reviewed by a CI operator before running `dalo telemetry enable-ci`. |
| `DALO_TELEMETRY_CI_STATE` | Absolute path to an existing private directory dedicated to the authorized CI job (also accepts `APP_TRACKING_CI_STATE_DIR`). |
| `APP_TRACKING_STATE_DIR` | Override the default private reporting state directory. |
| `APP_TRACKING_NPM_NODE_MAJOR` | Node.js major version passed by the npm/npx launcher for aggregate update-request statistics. |
| `DALO_ASSISTANT_CHECK` | Set to `never` to disable automatic bundled assistant preparation and target delivery during setup/sync. Explicit assistant commands still work; an installed bundle remains eligible for ordinary sync. |
| `DALO_INSTALL_CHANNEL` | Installation context set by a launcher so the update notice recommends the matching upgrade command. |
| `DALO_INVOKED_EXECUTABLE` | Internal variable set by wrapper launchers (such as the npm package) so autosync and sidecars record the stable launcher path rather than a cached binary path. |
| `NO_COLOR` | Disable ANSI color output when set. |
| `DALO_TARGET` | Installer-only release target override. A non-empty value takes precedence over platform detection; see [installer target variables](../site/install.md#installer-environment-variables). |

For installation variables, see the [README installation section](../README.md#installation)
and the [npm launcher README](../npm/README.md): `DALO_VERIFY`,
`DALO_LINUX_LIBC`, `DALO_INSTALL_DIR`, `DALO_VERSION`, and `DALO_CACHE_DIR`.

### `DALO_TARGET`

`DALO_TARGET` is read only by `https://dalo.sh/install.sh`; it is not a Dalo
CLI option and does not affect an installed binary. An unset or empty value
uses automatic detection: macOS chooses its `aarch64` target, and Linux
chooses `x86_64` or `aarch64` plus the detected (or
`DALO_LINUX_LIBC`-overridden) libc. A non-empty value takes precedence and is
used verbatim to form the release archive name. Set it only to a published target:
`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`,
`x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, or
`aarch64-apple-darwin`. The installer does not pre-validate the override;
another value fails when its release archive cannot be fetched.

## Global Flags

Global flags can be placed before or after the command.

| Flag | Meaning |
| --- | --- |
| `--global`, `-g` | Select `~/.dalo`, bypassing project discovery and `DALO_STORE`. |
| `--project <DIR>` | Explicit project scope; see [Project installations](projects.md). |
| `--store <PATH>` | Use a store other than the resolved default. |
| `--json` | Emit machine-readable JSON for commands that support structured output. It requires a command; bare `dalo --json` returns the standard JSON error on stderr. `manpage` and `completions` reject this flag with a plain-text usage error because they generate plain text only. |
| `--dry-run` | Plan supported mutating operations without changing persistent state. `migrate skills-sh` still clones into temporary directories to verify content. Read-only commands ignore it. |
| `--color <auto\|always\|never>` | When to add ANSI color to human-readable output; default `auto`. `auto` colors only terminals and honors `NO_COLOR` and `TERM=dumb`. `always` colors even when output is piped, and wins over `NO_COLOR` and `TERM=dumb`. `never` turns color off. The help renderer styles `--help` text separately. |
| `-h`, `--help` | Print command help. |
| `-V`, `--version` | Print the installed version. |

## Update Notices

After a successful interactive command, Dalo uses the shared `app-tracking`
client to query the public version service. The installed version is compared
locally. All installation channels select `dalo/github/stable`. app-tracking
reads the CDN-cached oss-metrics document, which derives release metadata from
GitHub's latest published release. A release must be at least one hour old;
this reduces package publication lag without maintaining separate registry feeds.
It does not guarantee that every downstream package is available. Homebrew,
npm/npx, Cargo, Nix, Debian, mise, hosted-installer, and unknown installations
remain eligible and keep installation-specific or generic upgrade guidance.

Interactive notices are skipped for `--json`, noninteractive stderr,
`DALO_OFFLINE=1`, and `DALO_UPDATE_CHECK=never` (also `off`, `false`, and `0`,
case-insensitively). `assistant`, `telemetry`, `plugin validate`, migration,
`hook dispatch`, `autosync run`, completion, and manpage commands also skip
checks. In CI, Dalo runs a silent, non-blocking background update check via the
shared SDK worker using a separate CI cache subdirectory (`ci/`) unless
disabled by `DALO_UPDATE_CHECK`, `DALO_OFFLINE=1`, or a service-statistics
opt-out. Global and project commands follow the same eligibility policy. The
native CLI owns the check; npm wrappers pass installation context and Node.js
major version and do not perform a second passive check. Explicit
`DALO_VERSION=latest` installer lookups remain a separate installation
operation.

Interactive checks run synchronously at the end of a successful command. One
request has a total 200 ms network deadline, including DNS waiting, connection,
TLS, headers, and body. Filesystem and scheduling overhead are additional; this
is not an absolute process-time guarantee. CI checks hand off to a short-lived
worker so pipelines never wait on version lookups. Network/cache failures leave
stdout and exit status unchanged.

A fresh result suppresses requests for at least one hour. Failed requests and
stale results back off for 5, 10, 20, 40, then 60 minutes. Notices are offered
at most once per release per 24 hours; a higher release may be offered sooner.
Retained results expire 24 hours after source validation. CDN freshness and the
client's interval add delay, so this does not promise notification within one
hour of publication. Dalo renders installation-aware guidance and never
executes a command supplied by the service or replaces its own executable.

The versioned update-only cache lives under
`~/Library/Caches/dalo/update-notices/app-tracking-v1` on macOS or
`${XDG_CACHE_HOME:-~/.cache}/dalo/update-notices/app-tracking-v1` on Linux (with
`XDG_CACHE_HOME` honored on both), and CI checks use its `ci/` subdirectory.
Each directory holds one JSON file and a stable lock file per
tool/distribution/channel. The shared client's schema 1 stores release
metadata, its resource URL and opaque ETag, next-check and retry state, and the
last offered notice. Writes use atomic replacement; a nonblocking process lock
coordinates checks and notices. A busy invocation returns immediately. Old
`last-check` and `notified-*` files remain untouched and are no longer read.
Deleting this advisory cache costs another check.

The update client creates no telemetry reporting identity, invocation counter,
or reporting queue. When aggregate service statistics are enabled, eligible
update requests include a bounded `User-Agent` carrying the running stable
version, OS platform, CI flag, and npm launcher Node.js major when available
(`Dalo/<version> (<platform>; ci=<0|1>[; nodejs/<major>])`). While your
optional usage-reporting decision is still undecided and service statistics are
enabled, a due check in a Git checkout can also attach a pseudonymous SHA-256
repository–device pair hash (`App-Tracking-Repository-Device`) derived locally
from the OS machine ID and the normalized Git origin to count distinct pairs
over a 30-day window; neither raw value is sent. Opting out via
`DO_NOT_TRACK=1`, `DALO_SERVICE_METRICS=off`, `DALO_TELEMETRY=off`,
`APP_TRACKING_TELEMETRY=off`, `APP_TRACKING_SERVICE_STATISTICS=off`, or
`dalo telemetry disable` sends `DNT: 1` with a generic `User-Agent`, omits the
pair hash, and preserves update checks. Enabling or declining usage reporting
also removes the repository–device pair hash from future checks. The service
may process ordinary transport metadata; update delivery remains independent of
opt-in [usage reporting](#optional-usage-reporting).
See [ADR 0013](adr/0013-shared-version-update-client.md).

## Optional Usage Reporting

Usage reporting is off by default. Dalo delegates its `telemetry` command tree
and consent lifecycle to the shared `app-tracking` SDK (`0.11+`). After
selected successful interactive commands (`status`, `sync`, `doctor`, `audit`,
`plan`, `install`), Dalo may offer a spaced opt-in reminder
(`yes`, `later` with 1/3/7/14/30/90-day delays, or `never`). Reminders never
appear in CI, `--json`, `--dry-run`, offline runs, nonterminals, or after an
existing grant, refusal, or withdrawal; the command that displayed the prompt
remains outside any new grant.

| Command | Effect |
| --- | --- |
| `dalo telemetry status` (`--json`) | Inspect usage reporting, additional permissions, queue counts, pending deletion, and whether service statistics and repository–device pairs are allowed. |
| `dalo telemetry preview` | Print locally held counters and queued payloads as JSON, without credentials. |
| `dalo telemetry enable [--accept]` | Review the disclosure and enable usage reporting interactively in a terminal, or confirm non-interactively with `--accept`. |
| `dalo telemetry enable-ci` | Enable isolated CI reporting after setting `APP_TRACKING_CI=telemetry-v1` and a private `DALO_TELEMETRY_CI_STATE`. |
| `dalo telemetry disable` | Withdraw usage reporting and optional scopes, discard unsent usage, and disable aggregate service statistics while keeping update checks working (`DNT: 1`). |
| `dalo telemetry delete` | Stop reporting, discard unsent usage, and request authenticated deletion of retained server reports. Keep the local state until pending deletion clears. |
| `dalo telemetry sync` | Synchronize pending additional-permission choices and hand off due background work. |
| `dalo telemetry history <enable\|disable\|status\|sync>` | Manage separate opt-in permission for 24-month monthly summaries (`--accept` for non-interactive confirmation). |
| `dalo telemetry publication <enable\|disable\|status\|sync>` | Manage separate opt-in permission to contribute to screened public monthly totals (requires usage and history grants). |
| `dalo telemetry profile <enable\|disable\|status\|sync\|reset --all-tools>` | Manage separate opt-in permission for local cross-tool profile linking (excluded from CI) or reset all linked tools on this machine. |

The SDK stores private per-tool reporting state under
`~/Library/Application Support/dalo/app-tracking` on macOS or
`${XDG_STATE_HOME:-~/.local/state}/dalo/app-tracking` on Linux (with
`XDG_STATE_HOME` and `APP_TRACKING_STATE_DIR` honored on both). Shared profile
linking uses the separate `sebastian-software/app-tracking` sibling directory.
With consent, Dalo counts one invocation in the native executable, including
calls from the npm/npx launcher and `dalo mcp`. Dry runs, `telemetry`,
`assistant`, `completions`, `manpage`, `hook dispatch`, `autosync run`, and
internal workers are excluded.

Local aggregation records UTC day, tool version, and the allowlisted command
category. Reports also include a random tool-scoped installation ID, batch ID,
consent time, local or CI context, and categorical system information (OS
family/version, executable architecture, CPU family, and Linux
distribution/kernel version). When Dalo resolves a project with an unambiguous
supported Git origin (respecting `extensions.worktreeConfig` with no config
includes or URL rewrites), the SDK hashes its normalized origin locally. That
hash is pseudonymous. Arguments, raw repository URLs, paths, skill names and
contents, and credentials do not appear in usage payloads.

With `DALO_OFFLINE=1`, consented usage can queue locally and deletion or
permission changes stay pending. A later online invocation or `dalo telemetry
sync` / `delete` can resume pending requests. Disabling collection leaves
existing server reports subject to the published 90-day retention limit.

CI reporting requires an operator to review the disclosure, set
`APP_TRACKING_CI=telemetry-v1`, point `DALO_TELEMETRY_CI_STATE` (or
`APP_TRACKING_CI_STATE_DIR`) at an existing private directory separate from
personal state, and explicitly run `dalo telemetry enable-ci` in that CI
environment. CI state lives in its own `ci/` scope and cannot reuse personal
grants or identities. Ordinary CI commands never create a grant.

See the [reporting explanation](https://app-tracking.sebastian-software.com/)
and [privacy notice](https://sebastian-software.com/privacy#tool-usage-reports)
for the controller, processors, retention, deletion, and rights.

## Command Reference

Commands that act on a project declaration have their own sections further
down: [`dalo install`](#dalo-install), [`dalo project add`](#dalo-project-add),
[`dalo project update`](#dalo-project-update),
[`dalo project remove`](#dalo-project-remove), and
[`dalo migrate skills-sh`](#dalo-migrate-skills-sh). So does
[`dalo promote`](#dalo-promote).

### `dalo init`

Initialize the store layout, default config, local Git source, lock/state files, and approvals file.

Examples:

```sh
dalo init
dalo --store /tmp/dalo-demo init
dalo --json --dry-run init
```

JSON output shape: `InitReport`.

### `dalo assistant status`

Inspect the assistant without writing files or using the network. Works before
store initialization and compares the installed bundle with the running
executable, not the latest release on the internet. Unknown, unreadable, or
modified content is reported as blocked, never as missing.

```sh
dalo assistant status
dalo --store /tmp/dalo-demo --json assistant status
```

JSON output shape: `AssistantStatusReport`. Its `state` is `missing_store`,
`missing`, `current`, `update_available`, `external`, or `blocked`. It includes
the binary's `version`, verified `installed_version` when available, the local
`skill_path`, an optional `reason`, discovered `external_paths`, enabled
`undelivered_targets`, an optional `next_command`, and an optional `warning`
when a command could not update an installed, unmodified `dalo-mcp` skill.
`current` describes the local bundle, so check delivery separately. External
entries are inspected in
configured/default target folders, agent configuration overrides, the Codex skill folder, and the current
project's `.agents`, `.claude`, and `.codex` skill folders. Their freshness is
not inferred from the name. The report is also the additive `assistant` field
in `status --json`. A verified delivered companion satisfies its own delivery
requirement; other skills retain ordinary lock and target health checks.

The first ordinary invocation (`dalo`, `next`, `status`, source/target commands,
or `sync`) prepares the packaged bundle automatically, creating a missing store
without a separate `init`. Every normal use verifies the complete receipt and
updates only an unmodified bundle to match the running executable. JSON and
noninteractive calls follow the same policy.

For the default global store, existing known agent skill folders receive only
the companion skill. They are not registered as targets for other skills.
Custom stores only use already linked targets; project invocations only use
validated project targets. `target link` remains the explicit route for new
agent paths. `init` remains an optional setup command. `status --json` exposes
verified companion `delivered_paths`; setup/sync JSON reports include an
additive `assistant` status field when automatic setup is enabled.

Help/version, dry runs, `plan`, explicit assistant inspection, and independent
team/tool/hook/binary/scheduler commands do not trigger first-use setup.
`DALO_ASSISTANT_CHECK=never` disables automatic setup and freshness updates.
It does not remove a bundle or exclude it from ordinary sync. Preserve modified
or externally installed assistants and inspect reported conflicts before
switching ownership. Companion-only links use `assistant-links.toml`, separately
from full-target ownership in `state.toml`.

### `dalo assistant install`

Prepare the complete assistant bundled with this executable in the initialized
store's `local/skills/dalo` directory. It works offline and does not fetch
sources, commit local work, link targets, or run sync. The standard enabled,
unnamespaced local source is required. See [the assistant guide](assistant.md)
for the conversational setup flow.

```sh
dalo --dry-run --json assistant install
dalo assistant install
dalo --dry-run sync
dalo sync --check
```

Link the intended target before syncing. Sync applies the entire store to all
linked targets; inspect its full preview. Repeating installation of an unchanged
bundle performs no replacement. After upgrading Dalo, run the command again to
update the assistant to the executable's version. Existing target symlinks read
bundle updates immediately, before another sync.

Installation refuses an unrecorded local `dalo` directory, modified bundle,
symlink, or unsupported receipt schema. It does not take over a skill installed
by another manager. A foreign target entry remains a normal sync conflict.
See [bundled assistant recovery](#bundled-assistant-receipt) for interrupted
installations. Older binaries may not provide this command; check its `--help`.

JSON output shape: `AssistantInstallReport`. The `action` is `install`, `update`,
or `existing`; `dry_run` distinguishes a preview from an applied operation.
`next_command` previews the whole store's sync.

### `dalo next`

Show a compact summary of the selected store and one copyable next action. It
chooses initialization, target discovery, source addition, an exact pending
approval, synchronization, or detailed status when the already-computed store
facts contain errors or inventory warnings. Health problems take precedence
over onboarding guidance. Once the skills are synced and the MCP store is
initialized, it asks `dalo mcp next` and suggests that command, with state
`needs_attention`, while an MCP server is held for approval, drifted or needs
a sync. It checks the default targets first, then each named target, and
names that target with `--target <id>`. It skips an MCP store whose `mcp/`
directory resolves outside the Dalo store, which `dalo mcp` refuses. Only when
no action is needed does it report `All synced`.

Running bare `dalo` shows this same summary only when stdout is a terminal;
when output is piped it keeps printing the normal static help. Use `dalo next`
in scripts or whenever you want the state-aware result explicitly.

```sh
dalo next
dalo --store /tmp/dalo-demo next
dalo --json next
```

JSON output shape: `NextActionReport` with store counts, `state`, `message`,
and an optional copyable `command`.

### `dalo team init <source-id>`

Create `dalo.toml` in the current team repository. Use `--repo <path>` on the
`team` command to target another checkout. Team-management commands do not read
or initialize the personal Dalo store, and they do not commit or push changes.
The global `--store` flag is accepted for uniformity but has no effect on `team`
commands; select the target repository with `--repo` instead. They write the
manifest in canonical TOML form; catalog mutations may normalize formatting and
do not preserve comments.

Examples:

```sh
dalo team init company --name "Company Skills"
dalo team --repo ../company-skills init company
dalo --dry-run team init company
```

An existing manifest with the same source ID is left unchanged. A different ID
is never overwritten. JSON output shape: `TeamManifestMutationReport`.

### `dalo team catalog add <id> <git-url-or-path> --ref <revision> [--path <directory>] [--namespace <prefix>] [--track]`

Add an external skill set to the team manifest, pinned by default. Repeat `--skill` for
include/exclude filters; omitting it means all skills.

```sh
dalo team catalog add marketing https://github.com/coreyhaines31/marketingskills.git \
  --ref 0123456789abcdef0123456789abcdef01234567 \
  --skill +copywriting \
  --skill +launch \
  --skill -seo-audit
```

Use `--priority <number>` to override the derived default, and `--namespace <prefix>`
to prefix every selected skill slot delivered from this catalog. JSON output shape:
`TeamManifestMutationReport`.

Use `--path <directory>` to acquire only a repository-relative skill directory.
This requires a full lowercase commit ID in `--ref` and upgrades the team
manifest to schema version 2. Sync uses a shallow, blob-filtered sparse checkout
and fails if the Git server cannot provide the pinned commit and filtering.

Use `--track --ref <branch>` for explicit fast-forward branch tracking on
every real sync. This upgrades the manifest to schema version 3 and conflicts
with `--path`. Without `--track`, symbolic refs retain their resolved local
pin until the declaration changes. See [branch tracking](team.md#follow-a-first-party-branch-on-each-sync).

### `dalo team catalog skills <id> [filter]...`

Replace the complete filter list. Calling the command without filters sets
`skills = []`, which means all skills. Filters are checked against the
declared version first. A filter that matches no skill prints a warning, which
lists the known skills when the catalog has at most eight; an ambiguous filter
prints a warning that lists only the paths it matches. The change is still
written and the command still exits `0`. If `dalo.toml` changes while the check
runs, the command writes nothing, leaves the file as it was saved, and exits
`1`; run it again.

```sh
dalo team catalog skills marketing +copywriting +launch -seo-audit
dalo team catalog skills marketing
```

JSON output shape: `TeamManifestMutationReport`.

### `dalo team catalog version <id> <revision> [--track]`

Change the requested commit, tag, or ref. The next `dalo sync` on each team
member's machine stages, audits, and pins the resolved commit before publishing
it. When the catalog has skill filters, the command reads the new version
upstream to check them (see
[`dalo team catalog skills`](#dalo-team-catalog-skills-id-filter)); if the
upstream cannot be read, it warns and still writes the change.

```sh
dalo team catalog version marketing v2.0.0
```

Without `--track`, this disables any existing branch tracking. Add `--track`
with a short branch name to opt the catalog into tracking instead.

JSON output shape: `TeamManifestMutationReport`.

### `dalo team catalog update <id> --from <ref>`

Resolve an upstream branch, tag, or ref in a temporary clone, compare the
currently declared version with the candidate inventory, and run deterministic
audits for the selected candidate skills. A successful real update writes the
exact candidate commit to `dalo.toml`; it never leaves the shared version as a
floating ref. By default it only edits the local manifest; commits and pushes
require the explicit `--pr` flag.

```sh
dalo --dry-run team catalog update marketing --from main
dalo --json --dry-run team catalog update marketing --from v2
dalo --dry-run team catalog update marketing --from main --pr
dalo team catalog update marketing --from main --pr
dalo team catalog update marketing --from main
dalo team catalog update marketing --from main \
  --accept-risk "reviewed pinned automation"
```

Dry-run performs network reads and temporary filesystem work but does not edit
the repository or personal Dalo store. A non-fast-forward candidate, a removed
selected skill, an invalid candidate selection, or a blocking audit finding
prevents the write. `--accept-risk <reason>` is required to be non-empty and
accepts only blocking security-audit findings from this exact candidate. It
does not bypass non-fast-forward updates, removed skills, invalid selections,
or other structural blockers. Each accepted audit report retains its
content-bound `risk_acceptance` scope hash; no personal store state is written.

With `--pr`, Dalo reuses the GitHub CLI adapter used by `promote`. It requires
an authenticated `gh`, write access to the GitHub.com `origin`, and a clean
team repository root matching the current default branch. The update is
committed and pushed from a temporary checkout; the original checkout and
personal store remain unchanged. Only the reviewed version value in `dalo.toml`
changes in the proposal; existing comments and formatting are preserved.
The PR body is exactly the human dry-run summary, including both full commit
IDs, inventory drift, deterministic audit findings and any accepted-risk reason.
`--dry-run --pr` does not authenticate, commit, push or create a PR; it still
performs catalog reads and audits. GitHub base freshness is checked on submission.

Repeating the same command for the same base, candidate and review reuses the
proposal branch and an existing open PR. If PR creation fails after pushing,
the error names the retained branch and tells you to retry. Dalo verifies
existing branch contents and never force-pushes; changed branches and closed
PRs require review on GitHub. Already current pins create no PR. Other forges,
fork-based submissions and scheduling are not supported by this mode.

JSON output shape: `TeamCatalogUpdateReport`, including
`old_version`, exact `old_commit` and `candidate_commit`, `outcomes[]`,
`audits[]`, `accepted_risk_reason`, `blocking_reasons[]`, `dry_run`, and
`updated`, plus optional `branch` and `pull_request_url`. In PR mode `updated`
remains false because the original manifest was not edited.

### `dalo team catalog remove <id>`

Remove the declaration. The next team-member sync removes generated source
state, approvals, owned links, and checkout state for that catalog.

JSON output shape: `TeamManifestMutationReport`.

### `dalo team show`

Print the source identity and catalog declarations from `dalo.toml`. Use
`--json` for `TeamManifestView`.

### `dalo target detect`

List known agent targets, their linked paths when configured (otherwise their
default paths where known), whether those paths exist, and whether they are
linked in Dalo state. The text output finishes with the next link command when
it finds an installed-but-unlinked agent, a repair command when a recorded
target path is missing, or a generic-folder command when no agent folder is
present. `dalo target list` is an alias for this command.

Examples:

```sh
dalo target detect
dalo --json target detect
```

Built-in target IDs:

| ID | Default path | Support |
| --- | --- | --- |
| `codex` | `~/.agents/skills` | supported |
| `claude` | `~/.claude/skills` | supported |
| `cursor` | `~/.cursor/skills` | supported |
| `openclaw` | `~/.agents/skills` | supported |
| `hermes` | `~/.hermes/skills` | supported |
| `opencode` | `~/.config/opencode/skills` | supported |
| `antigravity` | `~/.gemini/config/skills` | supported |
| `generic` | none, path required | supported |

Each built-in target names the agent release its skill directory and symlink
behavior were verified against in the
[agent support matrix](agents.md#support-matrix). Use `dalo target link cursor`
for Cursor's user-level skills, or pass a project's `.cursor/skills` directory
as the target path. Cursor also reads `~/.agents/skills`, which the built-in
`codex` target already covers. See the [Cursor verification](agents.md#cursor)
for invocation and safety results. Use `dalo target link antigravity` for
Google Antigravity's user-level skills at `~/.gemini/config/skills` (distinct
from legacy Gemini CLI `~/.gemini/skills`); see
[Google Antigravity](agents.md#google-antigravity).

Targets reported as `experimental` are not covered by the stability promise for
a major version: their IDs, default paths, and behavior may change in any
release. See [Compatibility and stability](compatibility.md#tier-2-experimental).

JSON output shape: `TargetDetectReport`.

### `dalo target link <target> [path] [--name <name>]`

Record a target materialization directory. The `generic` target requires an explicit path. Known targets can use their default path or an explicit override.

Examples:

```sh
dalo target link codex
dalo target link generic ./tmp/agent-skills
dalo --dry-run target link claude ~/.claude/skills
dalo target link claude ~/.claude-eg/skills --name claude-eg
```

Use `--name` to add an instance alongside the built-in target. The name must
be distinct from built-in IDs and begin with a lowercase ASCII letter or digit.
Names can include hyphens and underscores and have up to 128 characters.
Each named instance requires an explicit path and appears as a separate entry
in `target detect` and `status`. Linking the same instance again updates its path.

For named Claude and Codex instances, pass the `skills` directory under that
installation's configuration root. Dalo uses the same provider adapter as the
built-in target. It resolves hooks and plugin output from the named instance's
path, so the example uses `~/.claude-eg/settings.json` for native hooks and
includes Claude agent files in native plugin projections. Codex supports
`<config-root>/hooks.json` and native plugin projections with its existing
adapter capabilities. The installation must be configured to discover the
linked skills directory.

When Dalo first links a built-in and named instance of the same native provider,
it records the built-in instance's hook configuration root. Link the instances
with the built-in installation's `CLAUDE_CONFIG_DIR` or `CODEX_HOME` in effect.
Later syncs use the recorded root from either installation's environment.

When a target path does not exist yet, Dalo creates its missing directory
ancestors only after validating the state update. If persisting `state.toml`
fails, newly created empty ancestors are removed again; pre-existing directories
and any concurrent content are preserved.

JSON output shape: `TargetLinkReport`.

### `dalo target unlink <target>`

Disable a built-in or named target in state. `unlink` itself removes nothing
from the target directory. The next `dalo sync` removes owned links and
reconciles owned hook entries for the unlinked instance. Other linked instances
and unmanaged content are preserved.

`unlink` does remove the managed blocks of global instruction packs from the
target's native instruction file, unless another linked target uses the same
path. Like a global `instructions disable`, it decides per lock entry: it
retires the target's own deliveries, while an explicit file binding that
reaches the file, for example a project file the target's file links to, or a
delivery to another configured target, keeps the block. The warning on that
block names who still uses it and, for an explicit file binding, the command
that removes it there too.

Examples:

```sh
dalo target unlink codex
dalo target unlink claude-eg
dalo --json target unlink generic
```

JSON output shape: `TargetUnlinkReport`.

### `dalo source add <id> <git-url-or-path> [--namespace <prefix>] [--ref <git-ref>] [--path <directory>]`

Add a trusted team source, clone it into `sources/<id>/checkout`, configure it
with `update_policy = "track"`, and run a deterministic security preflight for
every discovered skill. Source IDs must be a single path component using only
letters, digits, `.`, `_`, and `-`; `.` and `..` are rejected.
Local paths are supported; relative paths resolve against the current working
directory.
`--path` scans only a directory inside the checkout. It must be a non-empty
relative path without `..` traversal; missing directories and symlinks that
escape the checkout block scanning. `--ref` resolves a branch, tag, or commit
to an exact detached commit and sets `update_policy = "pin"`; omit it to track
the repository's default branch. The selected subpath is recorded in
`config.toml` and `lock.toml`, so changing it reports lock drift.

Examples:

```sh
dalo source add platform git@github.com:example/platform-skills.git
dalo source add company git@github.com:example/company-skills.git --namespace company
dalo source add platform git@github.com:example/monorepo.git --ref v1.2.0 --path tools/skills
dalo --dry-run source add team https://github.com/example/team-skills.git
```

JSON output shape: `SourceAddReport`.

When every discovered skill passes a clean, complete preflight, the human output
is one line plus the next step:

```text
added source company (2 skills checked, no findings)
next: dalo sync
```

Informational specification findings add one short line per skill, such as
`company:notes: 1 spec note: ... (dalo audit company:notes shows it)`. A
finding, partial coverage, an agent review, a risk acceptance, or declared
release binaries print the full audit block for that skill, and the clean rest
is summarized as `N more skills checked, no findings`. `dalo audit` always
prints the full report.

When discovery skips or degrades a skill, `source add` prints each inventory
warning with its path and actionable reason before continuing to audit the
valid skills. Skipped skills are not audited or materialized. JSON consumers
receive the same typed entries in `SourceAddReport.inventory_warnings[]`.

### `dalo source add-catalog <id> <git-url-or-path> [--namespace <prefix>]`

Add an untrusted catalog source, clone it into `sources/<id>/checkout`, and
configure it with `update_policy = "pin"`. Catalog skills are offers; nothing
from a catalog becomes active until selected and approved.
After adding a catalog, the CLI reports how many skills are available and prints
the exact `source inspect` and `source select` commands for the next step.
Discovery warnings identify duplicate slots and show both paths. The catalog
can still be added because its skills are not active until selected.
Local paths are supported; relative paths resolve against the current working
directory.

Examples:

```sh
dalo source add-catalog public https://github.com/example/skill-catalog.git
dalo source add-catalog editorial https://github.com/example/editorial-skills.git --namespace editorial
dalo source inspect public
dalo source select public review-helper
```

JSON output shape: `CatalogAddOutcome` (`source`, `available_skills`, optional
`inventory_warnings[]`, `dry_run`).
`available_skills` is `null` during a dry run because no catalog checkout is
created or inspected.

### `dalo source list`

List configured sources in priority order. Git-backed entries include a
read-only `provenance` object assembled from config, `source-lock.toml`, and the
checkout without fetching: management authority, credential-redacted origin,
requested ref, resolved pin, and checkout commit.

Examples:

```sh
dalo source list
dalo --json source list
```

JSON output shape: `SourceListReport`.

### `dalo source priority <id> <priority>`

Change a source priority. Lower numbers win during resolution. The local source priority is fixed and cannot be changed.

Examples:

```sh
dalo source priority platform 10
dalo --dry-run source priority platform 20
```

JSON output shape: `SourcePriorityReport`.

### `dalo source namespace <id> [<prefix>] [--clear]`

Set an optional namespace for every skill from a configured source.
Dalo installs namespaced skills as `<prefix>__<skill>` and resolves them under
that name, so same-named skills from distinct namespaced sources can coexist.
The source `SKILL.md` files and source-qualified approval identities remain
unchanged. Prefixes use the same portable lowercase token rules as skill names.
Use `--clear` to restore the source's original install names. The built-in
local source cannot be assigned a namespace, but `--clear` can restore its
original slot names if a legacy configuration contains one, so local adaptations
continue to override matching managed skills.

Examples:

```sh
dalo source namespace company company
dalo source namespace company --clear
```

JSON output shape: `SourceNamespaceReport`.

### `dalo source inspect <id>`

Inspect a catalog source and list available candidate skills, including ID, slot name, path, description, compatibility, dependencies, and selection status.
Candidates with the same slot name remain listed separately by path.

Examples:

```sh
dalo source inspect public
dalo --json source inspect public
```

JSON output shape: `CatalogInspectReport`.

### `dalo source select <id> <skill>...`

Select catalog skills by stable frontmatter ID, slot name, catalog-relative path,
or a source-qualified `<source-id>:<slot-or-stable-id>` reference. The source ID
must match the catalog being selected.
A slot name shared by several candidates is ambiguous and fails with their
paths; use a catalog-relative path to select one. Selecting a different path for
an already selected slot replaces that slot's previous selection; selecting
multiple paths for one slot in the same command is rejected. Only one skill per
source and slot is resolved.
Selections use a stable ID when it uniquely identifies a candidate and its slot,
otherwise the catalog-relative path preserves the chosen candidate. A path
replacement also removes staged binaries and exposure links that no selected
declaration still needs.
Selection runs the deterministic security preflight, writes
`config.toml`, and updates `source-lock.toml` with the pinned commit and
inventory snapshot. A selection whose preflight is clean is one line, such as
`selected review-helper from public (checked, no findings)`, followed by any
short specification note and the next step. The next step is `dalo sync` once
every newly selected skill, and every same-catalog skill it `requires`, is
approved. A skill that still needs approval gets
`next: dalo audit -- <ref>, then dalo approve skill -- <ref>` instead. When its
preflight blocks, the step asks you to review the findings with
`dalo audit -- <ref>` and to approve with
`dalo approve skill --accept-risk '' -- <ref>`, your reason between the quotes,
only if you accept the risk. Pasted unchanged, the empty reason is rejected and
records nothing. A required skill the selection did not
audit gets only `dalo audit -- <ref>`, whose findings decide how to approve it.
Otherwise the human output names
the skills added or removed, reports no-op requests explicitly, shows the
complete resulting selection as secondary detail, and prints the full audit for
each result that needs a look.

Examples:

```sh
dalo source select public review-helper
dalo source select public review-helper public:formatter
dalo source unselect public formatter
dalo --dry-run source select public review-helper
```

JSON output shape: `CatalogSelectReport`.

### `dalo source unselect <id> <skill>...`

Unselect catalog skills by stable frontmatter ID, slot name, catalog-relative
path, or a source-qualified `<source-id>:<slot-or-stable-id>` reference. The
source ID must match the catalog being changed. This is the explicit negation
counterpart to `source select`.
A slot name removes that slot's current selection, including an explicitly
selected alternative path. An explicit path removes only that candidate.

Unselecting also cleans up release binaries. A staged binary whose declaring
skill is no longer selected, and that no other approved declaration pins, is
removed with its exposure link. The removed paths appear as `removed:` lines in
human output and in `removed_binary_paths[]` in JSON.

Examples:

```sh
dalo source unselect public formatter
dalo --dry-run source unselect public formatter
```

JSON output shape: `CatalogSelectReport`.

### `dalo source refresh <id>`

Fetch a catalog source and compare the upstream inventory with the pinned
inventory snapshot. This is read-only for pins and selections. `--check` exits
non-zero when selected skills drifted upstream. `--advance` explicitly updates
only this catalog after candidate approval, dependency, audit, and
materialization preflight. Selected removal, dirty or divergent checkouts,
security-audit blocks, and unsafe target state stop the transaction.

Examples:

```sh
dalo source refresh public
dalo source refresh public --check
dalo --json source refresh public
dalo --dry-run --json source refresh public --advance
dalo source refresh public --advance
```

JSON output shape: `CatalogDrift`.

With `--check`, the command exits with code 1 when a selected skill changed,
moved, or was removed upstream. New unselected offerings remain informational.

`--advance` and `--check` are mutually exclusive. Global `--dry-run` with
`--advance` returns `CatalogAdvanceReport`, including the complete old and new
catalog lock entries, stable drift codes, reconciled selection, security audit
results, materialization plan, and blocking reasons. It performs no config,
lock, checkout, audit-cache, state, or target writes. A real advance updates the
checkout, `source-lock.toml`, any stable-ID move in `config.toml`, `lock.toml`,
and affected owned target links as one rollback-safe transaction. Newly
required unapproved skills remain unlinked and can be approved after the new
pin is installed; their dependents remain blocked until then. A candidate with
blocking audit findings stays in `sources/.audit-staging/`; the report prints
the exact staged path to review and, when justified, accept for that content
hash before retrying the advance.

### `dalo source remove <id>`

Remove a team or catalog source as one coordinated change. Dalo first reconciles
only links it owns, then removes the source from `config.toml`, its catalog lock
entry (when present), and approvals qualified with that source ID. The source
checkout is removed after the durable store state is committed. Staged release
binaries that no other approved declaration pins are removed right after that
commit, and their paths are listed in `affected_paths[]`. Use
`--keep-checkout` to retain it for manual inspection. The built-in `local`
source cannot be removed. A retained checkout must be moved or removed before
the same source ID can be added again.

Examples:

```sh
dalo --dry-run --json source remove platform
dalo source remove public
dalo source remove public --keep-checkout
```

Both dry-run and real `--json` output use `SourceRemoveReport`. It lists
deactivated skills, the operation kind for every reconciled owned link, and any
non-fatal checkout cleanup warnings. Dry-run does not modify config, locks,
approvals, checkouts, or targets.

### `dalo status`

Show source scans, linked targets, active skills, pending approvals, unlinked skills,
user-lock drift, unmanaged target skills, instruction packs, topic overlaps, and
instruction block drift.

Examples:

```sh
dalo status
dalo status --all
dalo status --check
dalo --json status
```

JSON output shape: `StatusReport`.

The human report opens with `needs you` when anything blocks or waits: pending
approvals, approved agents whose package changed since approval, occupied target slots, security-audit blocks or failures, skills
held back by their required closure, sources that could not be inspected,
tracking sources with local changes, a missing target link, and changes waiting
for sync. Each item names the command that clears it, and the section is absent
when nothing needs attention:

```text
needs you:
  review-helper (public): waiting for approval
    run: dalo approve skill -- public:review-helper
  target[claude]:/standup-notes: a folder you own is already there
    keep yours:   dalo resolve keep standup-notes
    bring it in:  dalo adopt standup-notes --replace
```

An occupied slot appears there with its commands and once more, without them,
under `unmanaged skills`; it is not repeated under `skill delivery` or
`materialization blocks`. When every lock drift item is an addition or removal
the next sync records, status prints `waiting for sync:` with each subject and
what changes instead of `lock drift:`; see
[Lock Drift](troubleshooting.md#lock-drift). A skill that waits for approval
is listed once under `needs you` with its approve command and under
`pending approval`, not as waiting for sync. When its deterministic preflight
blocks, a plain approval would fail, so `status`, `sync`, and `dalo next` name
`dalo audit -- <ref>` to review the findings first instead. Source lines show `agents=` and
`plugins=` only when they are not zero and mark only disabled sources.
`--all` adds each source's provenance line, the zero counts, the `enabled`
state, and the scheduler line while autosync is neither configured nor
installed. A dirty tracking source is listed under `needs you`, exposed in
`status --json` as `dirty_sources[]`, and surfaced by `dalo next` because the
next `sync` stops on it, without changing the `status --check` exit code. A
tracking source whose local-change check fails is not treated as clean: it is
listed under `needs you`, exposed as `dirty_check_failures[]` entries with
`source_id` and `error`, and surfaced by `dalo next`, again without changing
any exit code. The next `sync` may skip refreshing such a source and lists it
under `degraded_sources[]`; plain `sync` still exits 0 and `sync --check`
exits 1.

In global or explicit-store scope (`--store` / `DALO_STORE`), `dalo status`
also reads the sibling MCP store when it is initialized and renders a compact
`mcp:` summary section (configured sources, selected servers, pending
approvals, drift or sync needed, warnings, and a next command when actionable)
plus an additive optional `mcp` field in `status --json`. When MCP is
uninitialized—or whenever `dalo status` runs in project scope—the `mcp`
section and JSON field are omitted completely without creating files or
spawning subprocesses.

`--check` exits with code 1 for unresolved source scans, skill or agent inventory warnings,
pending approvals, blocked required closure, blocking or failed security audits,
blocked materialization operations, missing targets for active skills, actionable
resolution diagnostics, lock drift, unmanaged blockers, instruction-block drift,
or unhealthy autosync state. It keeps the full report on stdout for JSON
consumers. When the only lock drift is additions or removals the next sync
records, the failure reads, for example,
`check failed: 1 skill waiting for sync (run: dalo sync)`.

### `dalo plan`

Show the effective plugin setup for every linked target without changing source,
approval, or target files. Use it before `sync` to review selected plugins,
target compatibility, approval state, and provider package paths. Planning never
runs tools or hooks. Pass `--target` to limit the report to one linked target.

```sh
dalo plan
dalo plan --target codex
dalo --json plan
```

JSON output shape: `InstallationPlan`.

### `dalo agent list [--check]`; `dalo agent show <source>:<name>`

Canonical agent packages live in `agents/<name>/AGENT.md` inside a source.
`agent list` shows active, pending, and shadowed packages; `agent show` previews
the package for Claude and Codex without writing provider files.

```sh
dalo agent list --check
dalo agent show local:reviewer --provider codex
dalo approve agent team:reviewer
```

Non-local agents need explicit `approve agent <source>:<name>` records; skill,
source, author, and org approvals do not activate them. An agent approval is
bound to the exact package hash it was granted for, which covers `AGENT.md` and
every support file. When the source changes the package, the agent returns to
pending approval and is no longer projected until you review it and approve it
again; `agent list` prints `pending approval <source>:<name> (package changed
since approval; review it again before approving; run: ...)`. Local agents need
no approval. Each pending entry in JSON carries `pending_reason`:
`not_approved`, `changed_since_approval`, or `approval_without_content_hash`
for a record written before Dalo bound agent approvals to content. Invalid packages also
make `status --check` fail. `agent list` returns a non-zero exit code after
reporting source scan errors because its result is incomplete; `--check` also
returns a non-zero exit code for package inventory warnings. JSON shapes:
`AgentListReport` (`resolution`, `inventory_warnings[]`, `source_errors[]`) and
`AgentShowReport` (`agent`, `compilations[]`).

### `dalo sync`

Refresh clean tracking team sources, resolve the desired skill set, materialize owned symlinks into linked targets, and write `lock.toml`. Dirty tracking sources block refresh. Dalo does not overwrite unmanaged real directories or foreign symlinks.

Before materialization, Dalo audits the exact content hash of every active
skill. Unaccepted `high` or `critical` findings stop the command before any
links are changed. A previously recorded risk acceptance is reused only while
the complete directory hash, audit-engine versions, coverage, and finding set
remain unchanged.

Tracking team updates are fetched and audited in a detached worktree below
`sources/.audit-staging/` before the live checkout fast-forwards. Existing
target links therefore continue to expose the last accepted commit. When an
update is blocked, the error prints a command for auditing and accepting the
exact staged skill; the next `sync` reuses that staged hash.

Examples:

```sh
dalo sync
dalo sync --check
dalo --dry-run sync
dalo --json sync
```

JSON output shape: `SyncReport`. `deliveries[]` records each logical skill and
physical target slot with `target_ids`, `mode`, optional `provider`, selected
`artifact_path`, content `fingerprint`, and any fail-closed `reason`.

The human report ends with `security preflight: deterministic checks only` when
this run checked new or changed content: a skill that is new to the lock, one
from a source whose recorded commit moved, or one without a cached result at its
exact content hash. A sync with nothing new or changed leaves that line out.
`local_override` and `shadowed` diagnostics are printed on the sync that changes
the slot's resolution; once the lock records it, the outcome is a steady state
and only `status` lists it under `resolution diagnostics`. A real entry in a
target slot is reported with both ways out:

```text
blocked  conflict   target[claude]:/standup-notes: a folder you own is already there
                    keep yours:   dalo resolve keep standup-notes
                    bring it in:  dalo adopt standup-notes --replace
```

`status` lists the same two commands under `needs you`, including for a skill
folder that replaced a link Dalo recorded as its own. A folder without
`SKILL.md` or a file is not a skill Dalo can keep or adopt, so `sync` and
`status` say `move it aside, then run: dalo sync` instead.

The JSON `operations[].reason` keeps `real unmanaged entry exists at target slot`.

`dalo --dry-run sync` does not fetch tracking team sources, so it prints a
note when upstream changes are not reflected in its plan. Run a real
`dalo sync` to fetch those sources first; JSON consumers can inspect
`SyncReport.unrefreshed_tracking_sources[]`.

A real `dalo sync` prints one line for each source whose commit it advanced,
naming the skills that changed, appeared or disappeared:

```text
updated company 3709423a9f1c -> 0522f7c1e8b4: 1 skill changed (incident-review), 1 new (oncall)
```

The summary line counts link operations, for example
`synced: 7 skills across 2 targets (links: 14 unchanged)`: a skill whose
content changed keeps an unchanged link. JSON consumers read
`SyncReport.source_updates[]`.

`sync --check` still renders the report, then exits with code 1 when materialization
is blocked or incomplete, including pending approvals, resolution diagnostics,
degraded sources, blocked operations, or active skills without linked targets.

An enabled source is **degraded** when Dalo cannot safely scan it, for example
because its checkout is missing or unreadable, a tracking refresh failed, or
inventory warnings make removals ambiguous. Dalo preserves recorded owned links
from that source instead of treating the incomplete scan as a deletion. A normal
`sync` can still apply unrelated safe work and exits successfully; `sync --check`
exits with code 1 until the source is healthy. Restore or re-clone the checkout,
or remove the source with `dalo source remove <id>`. Do not adopt or delete the
preserved target link as if it were an unmanaged conflict. Machine-readable
consumers can inspect each affected source in `SyncReport.degraded_sources[]`.

When Git is not installed or not on `PATH`, Dalo cannot verify any team or
catalog checkout. `sync` keeps its exit code and degrades those sources, but
says why once: `git is not installed or not on PATH; install Git, then rerun the
command`, followed by the sources it could not check. The recorded links sync
keeps for them show as `kept unverified`, not as conflicts, and no checkout
restore or pin advance is suggested; a real conflict in such a source's slot,
such as a foreign symlink, stays a conflict. Each entry in
`SyncReport.degraded_sources[]` that degraded only because Git is missing
carries `code: "git_missing"`; a source with any other cause, such as a missing
catalog pin, keeps its full reason instead.
`sync` also prints the individual inventory warnings that caused a degraded
scan, including the affected path and reason, so the removal-safety message is
not the only diagnosis. JSON consumers can inspect the same typed entries in
`SyncReport.inventory_warnings[]`.

In project scope, skipped directory symlinks outside the declared skill selection
and its transitive same-source `requires` closure do not degrade the source when
that entire closure was inventoried successfully. This includes provider aliases
and unrelated monorepo fixtures. Symlinks overlapping the selected skill paths,
missing selected skills or requirements, other unsafe inventory warnings, and
scan or audit failures still block healthy installation and preserve recorded
links. Global stores retain conservative source-wide discovery.

Lock drift for local and team sources is commit-based. Uncommitted working-tree
edits do not change the recorded commit, and materialized symlinks expose those
live edits directly. Catalog selections are the source kind with content and
metadata fingerprints for upstream drift checks.

### `dalo autosync install|status|uninstall`

For updates managed by an agent, use the host's automation facility to choose
timing, retries, and notifications; see [Automate updates](assistant.md#automate-updates).
The existing OS-native scheduler commands below remain supported in Dalo 2.x.

Install recurring `dalo sync --check` behavior through the current user's
native scheduler. macOS uses launchd. Linux prefers a systemd user timer and
falls back to cron only when the user manager is unavailable. Supported
schedules are `hourly`, `daily` (default for a first install), and `weekly`.
Omitting `--schedule` on a reinstall preserves the installed schedule.

Daily and weekly schedules run at a fixed per-store time in the local
early-morning window (00:00–05:59, derived from the store path so different
stores stagger rather than all firing at once). launchd coalesces missed jobs
on wake and the systemd timer uses `Persistent=true`, but the cron fallback has
no catch-up: a machine powered off throughout its scheduled window simply waits
for the next slot, so prefer `hourly` on machines that are usually asleep at
night. The window also overlaps the daylight-saving transition, so a skipped or
repeated local hour can shift a single run.

```sh
dalo autosync install
dalo autosync install --schedule hourly
dalo --json autosync status
dalo autosync uninstall
```

Installation records the stable absolute executable or launcher path that was
invoked, preserving Homebrew symlinks and the global npm launcher instead of
pinning their version-specific targets. Temporary `npx` executions cannot
install autosync; install `getdalo` globally or use another persistent Dalo
installation first. Generated artifacts never depend on shell startup files.
Reinstalling or removing the job is idempotent. Global `--dry-run` previews
install and uninstall without writing config, metadata, native artifacts, or
scheduler state. Re-run `autosync install` after moving the Dalo executable;
status treats a missing recorded executable as disabled instead of guessing a
replacement, and `doctor` reports the exact missing path.
If `autosync.toml` is malformed or uses a newer unsupported schema,
`autosync uninstall` quarantines it as `autosync.toml.corrupt-*`, reconstructs
the native scheduler identifiers from the store path for best-effort cleanup,
and leaves autosync ready for a clean reinstall.

The internal scheduled runner acquires the store lock once without waiting. If
an interactive Dalo process owns it, the run exits successfully as `skipped`
and retries on the next schedule. Dirty sources, malformed locks, pending
approvals, security findings, target conflicts, or managed instruction drift
remain fail-closed. `autosync-run.toml` records the last attempted and last
successful timestamps plus `running`, `succeeded`, `skipped`, or `blocked` and
an actionable reason. A run left `running` well past its schedule interval —
for example after a crash or power loss mid-sync — is surfaced by `status` and
`doctor` as an interrupted run.

`autosync status`, normal `status`, and `doctor` all surface this durable
state; non-JSON output renders timestamps as UTC calendar times and, when an
installed job is disabled, names the specific cause (missing artifacts, a moved
store, or a scheduler-reported disable). Logs are written to `autosync.log` and
`autosync-error.log` in the store. Before each scheduled run, Dalo trims each
file to roughly its most recent 1 MiB, marking discarded older output with a
truncation line. Both files are removed on `autosync uninstall`.

### `dalo adopt <skill> [--replace]`

Copy an unmanaged target skill into `local/skills/<slot>`. With `--replace`, Dalo replaces the original unmanaged directory with an owned symlink after copying. Without `--replace`, the original directory remains untouched.

Adoption runs the same deterministic security preflight before copying or
replacing anything. `--reviewer`, `--refresh-audit`, and `--accept-risk <reason>`
have the same meaning as on `dalo approve skill`. A clean, complete result is
reported as `(checked, no findings)` on the copy line, with at most one short
specification note; any other result prints the full audit block first.

The `<skill>` argument can be a slot name, a disambiguating path, or an ID reported by `status` or `resolve list`. If the slot name exists in more than one target, Dalo refuses the ambiguous selector and lists the paths to choose from.

Before it audits or copies anything, adoption rejects a folder name or
`SKILL.md` frontmatter `name` that is not a portable lowercase slot name.
Rename the folder or correct the frontmatter first, then run `dalo adopt`
again.

Examples:

```sh
dalo adopt review-helper
dalo adopt review-helper --replace
dalo --dry-run adopt /path/to/target/review-helper
```

When `--replace` reuses an existing local copy, Dalo compares the complete
directory shape before removing the unmanaged original: file bytes and
executable bits, empty directories, and symlink targets must all match.

Successful JSON output combines the preflight and mutation as
`{ "audit": AuditReport, "adoption": AdoptReport }`. If the audit blocks the
operation, Dalo prints only the blocking `AuditReport` and exits non-zero.

### `dalo resolve list`

List repairable unmanaged skills, target scan warnings, and recorded owned symlinks.

Examples:

```sh
dalo resolve list
dalo --json resolve list
```

JSON output shape: `ResolveListReport`.

### `dalo resolve adopt <id> [--replace]`

Adopt an unmanaged skill by an ID returned from `resolve list`. Behavior matches `dalo adopt`.

Examples:

```sh
dalo resolve adopt review-helper
dalo resolve adopt review-helper --replace
```

JSON output matches `dalo adopt`: successful output is
`{ "audit": AuditReport, "adoption": AdoptReport }`; a blocking audit prints
only `AuditReport` and exits non-zero.

### `dalo resolve keep <id>`

Protect an unmanaged target skill so Dalo reports it as intentionally unmanaged. Protection is stored by logical target and slot, follows later target-path updates, and turns the sync conflict into a non-failing `keep` operation. An explicit `resolve adopt --replace` remains an override.

Examples:

```sh
dalo resolve keep review-helper
dalo --dry-run resolve keep review-helper
```

JSON output shape: `KeepReport`.

### `dalo resolve unkeep <target>:<slot>`

Remove protection from one target slot. A bare slot name removes matching protection across targets.

Examples:

```sh
dalo resolve unkeep claude:review-helper
dalo --dry-run resolve unkeep review-helper
```

JSON output shape: `UnkeepReport`.

### `dalo resolve remove-owned <target>:<slot>`

Remove a recorded owned symlink by ID. If the recorded path is already missing,
Dalo drops the stale state record. If a different, foreign symlink occupies the
path, Dalo leaves that symlink untouched and drops only the stale ownership
record. If a real entry exists at that path, Dalo blocks removal, prints the
blocked report, and exits non-zero.

Examples:

```sh
dalo resolve remove-owned claude:review-helper
dalo --json resolve remove-owned claude:review-helper
```

JSON output shape: `RemoveOwnedReport`.

### `dalo doctor`

Run read-only diagnostics for store layout, config, state, lock, approvals, Git availability, targets, owned symlinks, dirty sources, pending approvals, required closures, instruction packs, declared skill commands, and cloud-synced target paths.

Examples:

```sh
dalo doctor
dalo doctor --check
dalo --json doctor
```

JSON output shape: `DoctorReport`.

The human report prints every error, warning, and info finding, and summarizes
the `ok` ones as `details: N ok findings omitted; use --json for the full
report`. `assistant_external` is the info finding for a Dalo skill that another
installer or store owns at a known agent slot; normal commands in a custom or
project store do not repeat it.

`--check` exits with code 1 when the report contains an error finding. Warnings
remain report-only so CI can choose its own warning policy. A declared skill
command that is missing from `PATH` is a `skill_command_missing` warning, so it
keeps `--check` green.
Doctor emits `source_lock_ok` only when `source-lock.toml` exists and parses. If
the file is malformed, it reports `source_lock_invalid` and suppresses dependent
catalog provenance comparisons so recovery guidance cannot contradict itself.

### `dalo audit <skill-or-path>`

Inspect a skill before it is exposed to an agent. The target can be an existing
directory or a source-qualified reference. Deterministic checks are local and
never execute skill code.

```sh
dalo audit public:review-helper
dalo audit ./my-skill --check
dalo audit public:review-helper --reviewer auto
dalo --json audit public:review-helper --reviewer codex
dalo audit public:review-helper --reviewer claude --refresh-audit
```

Use `--refresh-audit` to ignore a compatible cached semantic review and run the
selected provider again.

When a team catalog pin advances and the pending commit is blocked, inspect that
exact consumer candidate with its full commit ID:

```sh
dalo audit company.catalog:review-helper --candidate <FULL-COMMIT> --check
dalo audit company.catalog:review-helper --candidate <FULL-COMMIT> \
  --accept-risk "reviewed the exact pending catalog commit"
dalo sync
```

The selector must name a derived catalog skill and a full immutable commit. The
candidate command resolves the same commit and selected skill that the team
declaration's next sync would use; it does not change `dalo.toml`, the live
derived checkout, source locks, approvals, or projected links. The first command
only inspects the candidate. A non-empty `--accept-risk` reason on a later,
explicit invocation records consumer-local acceptance for that exact candidate;
the following ordinary `sync` then performs the normal activation. `--dry-run`
previews the audit or acceptance without writing the audit store.

This recovery works both when an installed derived catalog is still at the old
commit and when the consumer has not completed its first sync. It preserves the
declared fixed-pin or tracking resolution rules, including scoped catalogs and
tracking fast-forward checks. It does not transfer trust to the team manifest,
accept the candidate for another consumer, or make a pending candidate active.
An unchanged `dalo audit <source:skill>` command continues to inspect the
currently installed target; use `--candidate` to inspect the pending commit.

`dalo audit` always prints the full report: content hash, coverage, result,
every finding, and the reminder that no findings is not a safety guarantee.
`source add`, `source select`, `approve skill`, and `adopt` print the same block
only when a result needs a look and otherwise summarize a clean preflight in one
line.

The report lists each release binary the skill declares under `binaries[]`:
identity, repository, tag, platforms, and `contract_hash`. The listing is
informational. Approving the skill does not approve its binaries, and neither
the verdict, the acceptance scope, `--check`, nor the cached report depends on
it. A declaration that fails validation adds one `spec.binaries-invalid` finding
(low severity) to `spec_findings[]` instead, and nothing is listed. An invalid
declaration also drops the skill from its source inventory, so `<source>:<skill>`
cannot resolve it; pass the skill directory path to audit it.

`--reviewer auto|codex|claude|opencode` adds a semantic review through an installed
agent CLI. Dalo starts a fresh non-persistent reviewer and treats a bounded
snapshot as untrusted data. Claude and OpenCode run with tools denied. Codex
currently retains its network-disabled, read-only sandbox shell, so Dalo never
selects it through `auto`; choosing `--reviewer codex` is an explicit acceptance of
that weaker isolation boundary. User configuration, project rules, skills,
plugins, and MCPs are disabled where the provider supports it. The structured
result contains evidence-backed findings, expected capabilities, and behavior
not disclosed by the skill. Depending on the installed agent configuration,
this can send skill contents to an external model provider and consume that
provider's quota. Dalo never includes `.git` metadata in that snapshot; a skill
containing a `.git` entry receives a blocking, partial-coverage finding instead.
Provider processes receive only an explicit runtime and provider-authentication
environment allowlist rather than inheriting Dalo's full environment. Omitting
`--reviewer` is fully local.

Agent review is optional and additive, not an approval mechanism. It can add
evidence-backed findings to the deterministic audit, but it never clears a
deterministic finding or certifies a skill as safe. A review with no additional
findings means only that this constrained assessment found no additional issue;
it is not an endorsement or safety guarantee. `sync` does not invoke a provider
on its own. Its human-readable result repeats that boundary after every sync.

`--check` exits non-zero for unaccepted `high` or `critical` findings. Record a
reviewed exception with a non-empty reason:

```sh
dalo audit public:review-helper \
  --accept-risk "reviewed pinned upstream installer"
```

Persistence changes (such as shell startup files, scheduled tasks, or agent
configuration) and privileged command execution are `high` findings and block
by default. General dynamic execution remains a `medium` review finding: it is
reported, but does not block materialization on its own. This policy keeps
high-confidence persistence and privilege-escalation primitives behind an
explicit, content-bound risk acceptance without treating every technical skill
as unsafe by default.

Agent Skills specification checks run on `SKILL.md` against the
[Agent Skills specification](https://agentskills.io/specification). They are
reported in `spec_findings`, with category `spec`, and cover these rules:

- `spec.frontmatter-missing` and `spec.frontmatter-malformed`: the file has no
  `---` frontmatter block, or the block is not a YAML mapping within Dalo's
  safety limits. No other specification finding is reported in either case.
- `spec.name-missing`, `spec.name-invalid`, and `spec.name-slot-mismatch`: `name`
  is 1 to 64 lowercase ASCII letters, digits, and hyphens, without a leading,
  trailing, or doubled hyphen, and it matches the slot Dalo materializes.
- `spec.directory-name-mismatch` (`info`): a valid `name` matches the slot, but
  the source folder has a different name.
- `spec.description-missing` and `spec.description-too-long`: `description` is a
  non-blank string of at most 1024 characters.
- `spec.compatibility-not-string` and `spec.compatibility-too-long`:
  `compatibility` is a string of at most 500 characters.
- `spec.metadata-not-mapping` and `spec.metadata-value-not-string`: `metadata` is
  a mapping whose values are all strings.
- `spec.unknown-key`: a top-level key is outside the specification fields and
  Dalo's `id`, `owners`, `tags`, `requires`, and `binaries`.
- `spec.body-too-long` (`info`): the Markdown body after the closing fence has
  more than 500 lines.

Findings use the `low` or `info` severity. They are recomputed on every audit
rather than read from the report cache, and they never change `status`,
`--check`, or risk acceptance.

Reports live below `audits/` and are keyed by both the source-qualified skill
reference and the complete skill directory hash. Candidate reports are kept in
the separate `audits/candidates/v1/` envelope namespace and add the exact
candidate provenance to that identity. After re-hashing the current directory,
a report with the matching source, static-engine version, and scan mode reuses
its deterministic findings and coverage instead of reading and scanning every
file again. Legacy reports that are missing, malformed, changed-content,
unreadable, or incompatible with the supported schema or scan mode are rebuilt
before they can affect the result; unsupported schema versions fail closed.
Missing candidate reports can be created, and incompatible cached analysis is
not reused. Existing malformed, unreadable, unknown-field, identity-mismatched,
or unsupported candidate envelopes fail closed and are never overwritten.
When a non-dry-run audit produces the same durable report content, Dalo retains
the existing report (including its `scanned_at_unix` value) without rewriting
it.
Cached agent results additionally require the same content, scan mode,
provider, and Dalo review-prompt version. Risk acceptance is bound to source
provenance, engine versions, coverage, and exact deterministic and semantic
findings, so a different source or newly discovered risk requires a new
decision even when the skill bytes did not change.

The audit directory and report files are restricted to the current user when
Dalo writes them. Audit state is still a local trust boundary rather than a
cryptographically authenticated log: a process running as the same user can
replace it. Protect the store like other security-sensitive user state and do
not place it in a shared or untrusted writable directory. No-finding results
are best-effort observations, not a security certification.

JSON output shape: `AuditReport`. With `--candidate`, the same report has an
additive `candidate` object containing `team_source_id`, redacted
`team_location`, `derived_source_id`, redacted `catalog_location`, exact
`commit`, optional `scope`, and `selected_set_hash`. Candidate acceptance is
also shown in `dalo approve list` with the candidate identity and a replayable
`audit_command`; it is marked inactive until ordinary sync installs that commit.

### `dalo plugin validate <source-path>`

Validate an author source without initializing or consulting a personal store.
The source must contain `plugins/<name>/PLUGIN.toml` packages. Dalo uses its
production discovery and dependency rules, reads package files, and reports
contract errors and unresolved references. It never runs handlers, installs
dependencies, grants trust, or changes provider files.

```sh
dalo plugin validate ./my-source
dalo --json plugin validate ./my-source
dalo --json plugin validate ./my-source --source-id company
```

Unqualified references resolve inside the supplied source. `--source-id`
defaults to `validation`; set it when the source uses explicit references such
as `skill:company:review`. Other source identities are reported as unavailable
external references. Validation does not fetch them or read the user's source
registry. Required unresolved references fail validation; optional omissions
remain visible.

JSON output shape: `PackageValidationReport`, report schema 1. The report keeps
package validity, reference resolution, provider hook capabilities, and execution
authorization separate. A provider capability result does not verify an installed
runtime, all native tool payloads, or permission to execute code. Use `plugin
review` and `plan` after adding and selecting a package to assess activation.

Exit 0 means the checked source is valid; exit 1 means an invalid or empty package
inventory or unresolved required references. Invalid usage or source paths exit
2. Invalid-source reports remain on stdout with `--json`; the standard error
envelope appears on stderr. Global `--store` and `--dry-run` have no effect on
this read-only command. See the [package specification](spec/README.md) and
[compatibility matrix](spec/compatibility.md) for the bounded contract.

### `dalo plugin list|show|select|unselect|decline|undecline`

Inspect and manage direct local plugin selection and decline policy. Plugin
references use `<source-id>:<slot-or-stable-id>`.

```sh
dalo plugin list
dalo plugin show company:review-workflow
dalo plugin select company:review-workflow
dalo plugin unselect company:review-workflow
dalo plugin decline company:review-workflow \
  --reason "shell hooks are outside local policy"
dalo plugin decline company:review-workflow \
  --rule-id no-shell-hooks \
  --reason "shell hooks are outside local policy"
dalo plugin undecline company:review-workflow
```

`list` returns every valid candidate plus the canonical selected graph; `show`
returns one candidate and its selected state, when reachable. Both commands are
read-only. `select` adds a direct user selection without replacing
source-authored selections and prints `next: dalo plugin review <ref>`.
`unselect` removes only that direct user selection and explicitly notes when
the plugin remains selected via a team manifest (`dalo.toml`). `decline`
retains selected intent but blocks the plugin with a local policy record; it
requires the plugin to be selected and a non-empty `--reason` for audit
context, while `--rule-id` is optional and defaults to a deterministic
lower-kebab ID derived from the plugin reference (such as
`decline-<slug>`). `undecline` removes local decline policy rule(s) targeting
the plugin so local declines are cleanly reversible.

The four mutations support `--dry-run` (printing `would select`,
`would unselect`, `would decline`, or `would undecline`) and report whether
configuration would change. JSON shapes: `PluginListReport` (`candidates[]`,
`resolution`), `PluginShowReport` (`candidate`, optional `selected`), and
`PluginMutationReport` (`plugin`, `action`, `changed`, `dry_run`, optional
`rule_id`, optional `removed_rule_ids[]`, optional
`retained_by_team_manifests[]`, optional `next_command`).

### `dalo plugin review <source:plugin>`

Review every component decision for one selected portable plugin and its
selected dependency closure in deterministic plugin/component/target order:

```sh
dalo plugin review company:review-workflow
dalo --dry-run plugin review company:review-workflow
dalo --json plugin review company:review-workflow
```

The report embeds the same typed installation-plan facts as `dalo plan`, plus
package provenance, content/contract hashes, agent activation, inactive
instruction recommendations, tool capabilities, hook event/effect/matcher/
timeout/failure semantics, and provider mappings or fallbacks. Existing exact
approvals are marked `reused`; changed hash-bound contracts are `invalidated`;
blocked, unsupported, and inactive boundaries stay distinct.

Interactive mode collects `y`/`n` answers in memory and requires a final
confirmation. EOF, `q`, or declining the final confirmation discards the
answers. Dalo rebuilds the review token under the store lock before commit, so
source, approval, audit, or target drift requires a fresh review. Only the
displayed exact `skill`, `agent`, `tool`, and `hook` approvals are recorded.
Tool bytes may be content-addressed and staged without running them.

You can also opt in to a recommended instruction pack. On confirmation, Dalo
adds it to `[instructions].global` and writes its managed blocks for linked
targets with native user instruction files. Run `dalo sync` to deliver the
remaining approved components.

JSON and dry-run modes are read-only and do not prompt. JSON reports set
`interactive_approvals` to `skipped_in_json_mode` explicitly; no approval is
granted. Prefer the individual commands below for a single known component,
for revocation, or when a skill's blocking findings require `--accept-risk`.

### `dalo tool list [--check]`; `dalo tool show|audit <source:plugin#tool:id>`

Inspect plugin-local executable contracts without running them:

```sh
dalo tool list --check
dalo tool show company:review-workflow#tool:detector
dalo tool audit company:review-workflow#tool:detector
dalo --json tool show company:review-workflow#tool:detector
```

`list` joins validated tools with their approval, immutable staging, runtime,
platform, and audit state. `show` returns the full descriptor, contract hash,
source provenance, exact approval value, staged path when present, and an
actionable diagnostic. `audit` rechecks the tool's declared executable closure
and contract hash; it does not stage, approve, or execute the tool. A failed
audit returns a non-zero exit code after printing its findings. `tool list
--check` returns a non-zero exit code when rejected plugin packages produce
inventory warnings.

JSON shapes: `ToolListReport` (`tools[]`, `warnings[]`), `ToolStatusReport`
(`tool`, `plugin_package_hash`, `plugin_path`, `source_provenance`,
`approval_value`, `state`, optional `staged_path`, `diagnostic`), and
`ToolAuditReport` (`tool`, `contract_hash`, `plugin_package_hash`, `passed`,
`findings[]`).

### `dalo binary list [--check]`; `dalo binary show <source:skill#binary:id>`

Inspect release binaries declared in `SKILL.md` frontmatter (see
**Binary declarations** in the `SKILL.md` Frontmatter section). Both commands
are read-only and never download, verify, stage, or execute a binary:

```sh
dalo binary list --check
dalo binary show company:review-helper#binary:impeccino
dalo --json binary show company:review-helper#binary:impeccino
```

`list` reports every valid declaration with its state and contract hash,
followed by an actionable diagnostic. `show` returns the declaration with each
platform's asset, digest, and derived URL, the platform of the running Dalo
binary, the exact approval value, the staged path when present, and the
diagnostic. States are `platform_unsupported`, `pending_approval`, `hash_drift`,
`revoked`, `approved_not_staged`, `audit_failure`, `ready`, and `blocked`.
`ready` requires
the exact approval, staged bytes that re-hash to the pinned digest, and the
exposure link `<store>/bin/<id>` pointing at those bytes; `show` reports that
link as `exposed_path`. Verified bytes that are staged but not linked report
`approved_not_staged` with the command that links them. Only
`dalo approve binary <identity>` downloads or stages a binary; `list` and `show`
never do. `binary list --check` returns a non-zero exit code when any skill has
an invalid binary declaration; each one is listed as an
`invalid_binary_declaration` warning. `dalo --json status` also lists the
binaries of each active skill under `resolution.active_skills[].binaries`.

JSON shapes: `BinaryListReport` (`binaries[]`, `warnings[]`) and
`BinaryStatusReport` (`binary`, `skill_source_ref`, `skill_path`,
`source_provenance`, `approval_value`, `host_platform`, `state`, optional
`staged_path`, optional `exposed_path`, optional `slot_owner`, `diagnostic`).

`blocked` is an exposure conflict. Two declarations with the same binary id
compete for `<store>/bin/<id>`. The declaration that comes first by source
priority (a lower `dalo source priority` value wins), then by source ID, then by
skill ref, owns the slot, whatever its state. Every other declaration with that
id is `blocked`, is never exposed, and cannot be approved: `dalo approve binary`
refuses it before any download. Its `slot_owner` names the owner, `dalo doctor`
reports `binary_slot_conflict` with `dalo binary show <owner>` as the next step,
and `dalo binary list` shows it. A catalog skill that its source does not select
is an offer rather than part of the resolution, so it is not listed at all.

`dalo status` prints each declared binary of an active skill as
`binary <identity>: <state>` under that skill.

### `dalo hook list [--check]`; `dalo hook show <source:plugin#hook:id>`

Inspect portable hook contracts without installing or executing them:

```sh
dalo hook list --check
dalo hook show company:review-workflow#hook:check-shell
dalo --json hook show company:review-workflow#hook:check-shell
```

`list` reports every validated hook with its independent trust state and the
referenced tool's state. `show` returns the exact hook and tool contracts,
source provenance, approval value, event/effect/matcher/binding semantics, and
an actionable diagnostic. A hook becomes ready only when both its own contract
and its referenced tool contract are ready. These public inspection commands
never project or execute a hook. `hook list --check` returns a non-zero exit
code when rejected plugin packages produce inventory warnings.

JSON shapes: `HookListReport` (`hooks[]`, `warnings[]`) and `HookStatusReport`
(`hook`, `plugin_package_hash`, `source_provenance`, `approval_value`,
`tool_state`, `tool`, `state`, `diagnostic`).

### `dalo approve`

Grant, list, and revoke approval records without editing `approvals.toml`.
Component and owner values are source-qualified, so an approval cannot
accidentally apply to a different source with the same name.

```sh
dalo approve list
dalo approve skill public:review-helper
dalo approve skill public:review-helper --reviewer codex
dalo approve skill public:review-helper --accept-risk "reviewed exception"
dalo approve agent team:reviewer
dalo approve tool team:quality#tool:detector
dalo approve binary team:page-engine#binary:impeccino
dalo approve delivery team:generated-review
dalo approve hook team:quality#hook:pre-commit
dalo approve source team
dalo approve author public:maintainers
dalo approve org public:example-org
dalo approve revoke skill public:review-helper
dalo approve revoke tool team:quality#tool:detector
dalo approve revoke binary team:page-engine#binary:impeccino
dalo approve revoke delivery team:generated-review
dalo approve revoke hook team:quality#hook:pre-commit
```

Approval writes support `--dry-run` and `--json`. A pending skill shown by
`status` can be approved narrowly with `dalo approve skill <source:skill>`.
A pending canonical agent shown by `agent list` can be activated with
`dalo approve agent <source:agent>`. The grant records the agent's current
package hash as `<source>:<name>@sha256:<hash>` and replaces any earlier record
for the same agent, so a later change to the package needs a new approval.
Revoking an agent removes every record that names it, whatever content it is
bound to. Tool approval validates and immutably
stages the exact executable closure without running it. Binary approval
downloads only the host platform's asset over HTTPS from GitHub, verifies its
SHA-256 digest before anything is renamed into place, stages the bytes read-only
under `binaries/<sha256>/`, links them at `<store>/bin/<id>`, and then records
the exact approval. A mismatch, an oversized asset, or a redirect outside GitHub
fails without writing anything. Revoking a binary removes its approval, then removes the staged bytes
and the link that no approved declaration still backs. The human output names
each removed path as `removed: <path>` and each kept entry as
`warning: <text>`; the JSON report carries `removed_paths[]` and
`cleanup_warnings[]`. Cleanup does nothing, with a warning, while an enabled
source cannot be scanned or a source is disabled, because the declarations
behind it cannot be seen. Delivery approval is
inert and grants only the exact revision- and recipe-bound generated delivery.
Hook approval grants the exact hook contract after its referenced tool is
ready. Revoking a generated delivery withdraws its Dalo-owned materialized
output on the next sync. The revoke scope is one of `skill`, `agent`, `tool`,
`binary`, `delivery`, `hook`, `source`, `author`, or `org`; Clap validates this
value and exposes the choices to shell completion.
Skill approval always runs the deterministic preflight first and refuses a
blocking result unless a reason is supplied with `--accept-risk`. `--reviewer`
adds the same isolated semantic review as `dalo audit`. When the preflight is
clean and complete, the human output is
`approved public:review-helper (checked, no findings)` followed by the next
step; other results print the full audit block before the approval line.

`approve list` preserves each approval record and adds its recorded grant time
when available (older ledgers are explicitly labeled as lacking it). It also
surfaces every persisted accepted-risk audit, marking whether its exact content
and audit binding are still active, with its source reference, reason/timestamp,
scope binding, and a same-store command for re-inspection. The human output
explains that `@sha256:` suffixes bind a record to an exact reviewed contract or
recipe hash.

JSON output shapes: `ApprovalListReport` for `list`; successful `approve skill`
output is `{ "audit": AuditReport, "approval": ApprovalReport }`, plus
`compatibility` when the skill declares it and `binaries[]` when it declares
release binaries; `agent`, `source`, `author`, and `org` mutations emit a bare
`ApprovalReport`, and an `agent` grant adds the content-bound `approval_value`; tool, binary, delivery, and hook grants and revocations emit
`ToolApprovalReport`, `BinaryApprovalReport`, `DeliveryApprovalReport`, and
`HookApprovalReport`, respectively. Other revocations emit `ApprovalReport`. If
the skill audit blocks approval, Dalo prints only the blocking `AuditReport` and
exits non-zero.

After a successful `approve skill`, the human output names each binary the skill
declares: `binary <identity>: ready` when it is ready, and otherwise its state
with the command that approves it, for example
`binary <identity>: pending_approval (run: dalo approve binary <identity>)`.
Skill approval never approves a binary; the binary keeps its own approval.

### `dalo instructions enable <pack-ref> [file|--target agent...]`

Render a local pack from `local/instructions/<pack>.md`, or a source-backed pack
selected as `<source>:<pack>`, into instruction files as a managed block.

- **Default (no file and no `--target`):** enables `<pack-ref>` globally in
  `config.toml` (`[instructions].global`) and delivers it to every linked target
  that has a verified native user instruction file (`codex` ->
  `$CODEX_HOME/AGENTS.md` / `~/.codex/AGENTS.md`, `claude` ->
  `$CLAUDE_CONFIG_DIR/CLAUDE.md` / `~/.claude/CLAUDE.md`, `antigravity` ->
  `~/.gemini/AGENTS.md`, `opencode` -> `$OPENCODE_CONFIG_DIR/AGENTS.md` /
  `$XDG_CONFIG_HOME/opencode/AGENTS.md` / `~/.config/opencode/AGENTS.md`).
  Linked targets without a native user instruction mapping (such as `cursor`,
  `openclaw`, `hermes`, or `generic`) are reported as skipped without failing
  the operation. Newly linked targets automatically receive all active global
  packs on the next `dalo sync`.
- **Explicit `--target <agent>...`:** deliver only to the listed native agent
  targets (without recording the pack in `[instructions].global`).
- **Explicit `<file>`:** deliver to one explicit file path (such as
  `./AGENTS.md` for a project).

The target file (and missing parent directory) is created if absent. Enabling
the same pack again is idempotent and refreshes the block. Source-backed packs
must be tracked in a clean Git checkout; Dalo records the exact source commit
and declared pack version in the user lock. Running `instructions enable` (or
selecting an instruction pack during `dalo plugin review`) is the explicit
activation boundary: discovering or refreshing a source never activates a new
pack automatically. Existing symlinks are resolved before planning, so aliases
of the same physical file are written once. When a target's instruction file
links to a file that is not a target's own instruction file, such as a project
`./AGENTS.md`, an explicit binding of that file keeps its own lock entry next
to the target's, in either enable order. A later global disable or
`target unlink` then retires only the target's entry and keeps the block for
the explicit binding.

Examples:

```sh
dalo instructions enable team-style
dalo instructions enable company:engineering-defaults
dalo instructions enable company:engineering-defaults --target codex --target antigravity
dalo --dry-run instructions enable team-style ./AGENTS.md
```

Explicit-file JSON output uses `InstructionPackReport`. Global and target-aware
output uses `InstructionPackBatchReport` with `source_id`, `pack_id`, `global`,
`dry_run`, de-duplicated `operations[]`, and `skipped_targets[]`; every
operation includes `logical_targets[]`, the effective physical `target`,
`action`, and an optional `warning`.

### `dalo instructions disable <pack-ref> [file|--target agent...]`

Remove a pack's managed block from instruction files and remove its active lock
entry. Without a file or `--target`, removes `<pack-ref>` from
`config.toml`'s `[instructions].global` list and removes its managed blocks from
every linked target with a native instruction file and from the orphaned blocks
of targets removed from `config.toml` (while preserving user prose outside the
block). An edited block stays in place, edits included, and loses its lock
entry. Global and `--target` disables decide per lock entry, not per file: they
retire the entries of linked and removed targets, and a global disable also
retires a target delivery recorded for a file that no configured target uses
any more, but never an explicit file binding such as a project `./CLAUDE.md`.
When that file is gone or is no longer a readable and writable file, for
example because it became a folder or read-only, it is left untouched, the
stale entry is retired, and a warning names the file. `dalo sync` keeps such a binding explicit when a
target's file links to it, and records no second entry for that target: the
binding keeps the shared block current. When a target's instruction file
links to a file that such a binding still uses, the block stays for that
binding, the target's entry is retired on its own, and a warning names the
command that removes the block there too. Every kept binding of that file
takes over the render hash of whichever entry the block matches, retired or
kept, so later syncs refresh the block instead of reporting it as edited. An
explicit binding of a target's own instruction file, such as
`~/.claude/CLAUDE.md`, is retired with that target, also when it names the
file in another letter case on a case-insensitive file system, even after
that file was deleted. A legacy
binding recorded relative to the store is resolved against the store. Only
`disable <pack-ref> <file>` and the other commands that name one file also
read it against the working directory, and only when nothing exists at its
store path and the named file has no entry of its own for the pack. A
`--target` disable does not need `state.toml`.

Examples:

```sh
dalo instructions disable team-style
dalo instructions disable company:engineering-defaults --target codex --target claude
dalo --json instructions disable team-style ./AGENTS.md
```

If `<pack-ref>` is globally enabled in `[instructions].global`, `disable --target`
refuses the operation before mutating any file or lock entry, because the next
`dalo sync` would restore the block. Run `dalo instructions disable <pack-ref>`
without a file or `--target` to disable it globally (or disable globally first before
enabling only specific destinations). `disable <pack-ref> <file>` still removes
the block from `<file>` when it is the native instruction file of a linked
target, such as `~/.claude/CLAUDE.md`, but it warns that the next `dalo sync`
restores the block there. When that block was edited, `disable` leaves it in
place without a lock entry, and the warning says instead that `dalo sync` stops
on that file until you resolve it, with the ways out `dalo status` lists for
such an untracked block: copy the edit into the pack and run `dalo sync`,
discard it with `dalo instructions enable <pack-ref> <file>`, delete the block
by hand and run `dalo sync`, or disable the pack everywhere with
`dalo instructions disable <pack-ref>`, which leaves the edited block in place.
An explicit file that no linked target uses, such as
a project `./AGENTS.md`, is disabled on its own without a warning.

JSON output shape: `InstructionPackReport` (for an explicit file) or
`InstructionPackBatchReport` (global or `--target`), with `source_id`,
`pack_id`, `target`/`operations[]`, `action`, `dry_run`, and an optional
`warning` when recovery leaves a malformed or edited target block untouched,
when a global pack is disabled for one linked file, or when a block stays for
an explicit file binding that shares the file. Before it removes a block,
Dalo compares the block's text, markers included, with the render hash
recorded in `lock.toml`, and accepts a block without a matching hash only when
it equals what the pack renders now. The hash treats CRLF and LF line endings
alike and every other byte as is. A block that was edited, or whose end
marker was removed so that it runs into other text, is never removed, whether
or not the pack can still be read. Disabling a pack removes its lock entry even
when its managed markers are malformed or its block was edited; the target file
is left unchanged and the warning explains the remaining drift.
Mutations abort if the target changed on disk after it was read. Target updates
lock the opened inode and verify both its content and identity before and after
writing, so a file replaced by another process is left untouched and the
command fails safely.

### `dalo instructions reconcile [pack-ref] [--yes]`

Restore missing blocks for packs in `[instructions].global` on linked native
targets. Dalo checks the files even if the lock records a successful delivery.
It leaves file-specific and target-specific packs alone. On a 1.x store, run
`dalo migrate-v2` first.

```sh
dalo --dry-run instructions reconcile
dalo instructions reconcile local:team-style
```

Review the plan before confirming. Pass `--yes` for non-interactive use.
If a block was edited or its markers are broken, inspect the file and save
your edits before explicitly re-enabling the pack. If you lost `lock.toml`,
preview `dalo --dry-run sync` first. Dalo can reuse a matching global block,
but stops if the existing text differs from the pack.

### `dalo migrate-v2 [--yes]`

Guided migration from a Dalo 1.x store (`config.toml` version 1 or 2) to the
Dalo 2.0 declarative store (`config.toml` version 3).

Before mutating the store, `dalo migrate-v2` backs up `config.toml`,
`state.toml`, `lock.toml`, and `approvals.toml` into
`<store>/backup-v1/v1-<timestamp>/`, copies linked targets into
`config.toml`'s `[[targets]]`, promotes active global native-file instruction
packs into `[instructions].global` (leaving explicit project files such as
`./AGENTS.md` untouched), and delivers any missing global blocks to linked
native targets. Preview with `dalo --dry-run migrate-v2` (or `--json`). Running
without `--yes` requires interactive confirmation and fails closed when stdin is
not a terminal.

### `dalo instructions adopt <source:pack> [file]`

Keep a manually edited, active team or catalog instruction block as a new local
pack. Preview first:

```sh
dalo --dry-run instructions adopt company:engineering-defaults ~/.claude/CLAUDE.md
dalo instructions adopt company:engineering-defaults ~/.claude/CLAUDE.md
```

The file is optional when exactly one file holds this pack. With several
files, specify the file to choose which block to keep. Bindings that share one
file through a link, such as a target's delivery and a project file its
instruction file links to, hold one block and are adopted together; each keeps
its own scope. Adoption writes
`local/instructions/<pack>.md` with local version `1`, replaces the source-qualified
markers with local markers, and switches that target's lock entry to `local`.
The edited Markdown and all content outside the block stay unchanged. Other
targets continue following the source pack. Later team updates do not overwrite
the adopted block. Use the local pack ID with `instructions enable` or `disable`
after adoption; disabling leaves the local pack file intact.

The source must still be enabled, approved, clean and at the recorded activation
commit. Missing, malformed, nested, empty or unedited blocks, existing local
packs or local blocks, and redirected local directories block adoption.
Content that the pack renderer would alter, such as leading metadata or extra
boundary blank lines, also blocks adoption. No existing local file or symlink is
overwritten. Concurrent target changes abort the operation. A failed lock write
restores the original target and removes the newly created pack when safe;
concurrent edits are preserved with recovery details in the error.

Dry-run shows the adopted body and destination without changing files or locks.
The new local pack remains uncommitted in the local Git source: review and
commit it yourself. This command does not commit, push, or change the team
checkout. JSON output is `InstructionAdoptReport` with `source_ref`, `pack_id`,
`target`, `local_path`, `source_commit`, `body`, and `dry_run`.

Instruction blocks are rendered copies. Linked skills use symlinks: editing a
linked skill edits the underlying source, and agents can read those changes
immediately. Use the existing local skill/adopt workflow for skill variants;
dirty-source checks on a later sync do not isolate edits from agents.

### `dalo instructions list`

List globally enabled instruction packs from `[instructions].global` (with
their linked/unsupported target coverage, even when 0 compatible targets are
linked), explicit file-scoped or target-scoped bindings from `lock.toml`, and
available (currently disabled) packs discovered across configured sources.

Examples:

```sh
dalo instructions list
dalo --json instructions list
```

JSON output shape: `InstructionPackListReport`, preserving
`active_instruction_packs[]` and adding `global_packs[]`, `scoped_bindings[]`,
and `available_packs[]`.

### `dalo instructions show <pack-ref>`

Inspect one instruction pack without modifying files or acquiring locks. Shows
the pack's canonical reference, owning source, global status, linked native
targets (active or pending sync), unsupported linked targets, explicit file
bindings, and a preview of the rendered body.

Examples:

```sh
dalo instructions show team-style
dalo --json instructions show company:engineering-defaults
```

JSON output shape: `InstructionPackShowReport` with `pack_ref`, `source_id`,
`pack_id`, optional `version`, `global`, `body`, `linked_targets[]`, optional
`skipped_targets[]`, and optional `explicit_files[]`.

### `dalo completions <shell>`

Generate shell completions to stdout. Supported shell names are provided by `clap_complete`, including `bash`, `zsh`, and `fish`. This command generates plain text only; `dalo --json completions <shell>` exits with a plain-text usage error.

Examples:

```sh
dalo completions zsh > _dalo
dalo completions bash > dalo.bash
dalo completions fish > dalo.fish
```

Release archives include generated completions. This command is also available for Cargo installs and local shell setup.

### `dalo manpage`

Generate the `dalo(1)` man page to stdout from the same Clap command definition used for `--help`. This command generates plain text only; `dalo --json manpage` exits with a plain-text usage error. Dalo ships this one page: its SUBCOMMANDS section lists each command as `dalo <command>`, and `dalo <command> --help` shows that command's options. There are no `dalo-<command>(1)` pages.

Example:

```sh
dalo manpage > dalo.1
```

Release archives include the generated man page. This command is also available for Cargo installs and local documentation setup.

## `dalo mcp`

Manage Model Context Protocol (MCP) server definitions for Claude Code, Codex,
and Google Antigravity. Use `dalo mcp --help` for the MCP commands and flags.
In Dalo 2.0, `dalo mcp` is part of the unified agent stack alongside skills,
instructions, canonical agents, and hooks. See the [MCP guide](mcp.md) for a
first setup with a team server.

MCP configuration, selections, approvals and ownership records live in the
`mcp/` directory of the global Dalo store: `~/.dalo`, or the store selected
with `--store` or `DALO_STORE`. Because `dalo mcp` writes user-level Claude Code,
Codex, and Google Antigravity (`~/.gemini/config/mcp_config.json`) configuration,
it never uses a discovered project store, and it
rejects `--project` with a usage error. A new MCP store uses schema 2
for both `config.toml` and `state.toml`, including when you use only the default
Claude Code, Codex, and Antigravity configuration roots. MCP stores with schema 1, mixed
versions or unknown schemas report an error before writing store state or
client configuration.

MCP directory source priorities work like
[skill source priorities](#dalo-source-priority-id-priority): lower numbers win.
The built-in `local` source (`<store>/mcp/local/servers`) has priority 0 and
wins over every other directory source. Each source you add with
`dalo mcp source add <path> --id <id> --priority <number>` needs a unique
priority of 1 or more. `dalo mcp source list` shows the sources from the
winning priority down. Inherited Dalo team sources come last and are listed
with priority 1, but priority never decides between them and a directory
source: a server that an inherited source offers next to a directory source
needs an explicit `dalo mcp select <server> --source <id>`, unless an earlier
selection already remembers the directory source.

A server has one source choice per MCP store. In a schema 2 selection,
`source` pins that choice and `targets` lists where to sync the server.
The optional `native_source` remembers the directory source selected
before an inherited offer appeared. Without an inherited offer, native
priority resolution still applies unless a source is explicitly pinned.

If an earlier beta saved different source choices for the same server on
different targets, MCP holds that server and reports the stored choices.
Select one explicitly with `dalo mcp select <server> --source <id>`.
Use `--target <id>` to limit the membership change to one target.
If an existing entry is managed from another source, run `dalo mcp unmanage`
for that server on the affected target before changing the source.

A Dalo team repository can supply MCP definitions alongside its skills or
contain only MCP definitions. Register the repository with Dalo once. Put one
definition per file under `servers/<name>.toml` relative to the registered
source root. Each definition describes its transport and can also declare
authentication, client overrides and tool permissions.

Run `dalo mcp init` once for the global Dalo store. Until then, `dalo status`
names each team source whose checkout has `servers/*.toml` files; it counts
file names only and reads no definition. Use `dalo mcp source list`
to find the inherited source ID. `--source` and `--all-from` also accept the
ID of the Dalo team source, such as `company`, and resolve it to its inherited
source ID, which stays what selections and approvals bind; an MCP source with
the same ID takes precedence. Text output names an inherited source as
`` `company` (dalo-7476…) ``, and suggested commands keep the full ID. If
multiple sources offer the same server, select the intended source explicitly
with `dalo mcp select <server> --source <id>`. Preview its approval with
`dalo mcp approve <server> --source <id> --dry-run` and use the exact hash it
reports with `--expect`.

Run `dalo mcp sync` to apply the selected definitions, then complete any login
with [`dalo mcp login`](#dalo-mcp-login). Ordinary `dalo sync` can advance a tracking team repository.
Applying its MCP definitions remains an explicit MCP operation. A definition
that stays identical across commits keeps its approval for the same source.
Approving a changed definition replaces the earlier approval for the same
source and server. Restoring that earlier definition requires a new approval.
`dalo status` cannot see such a held update without reading the checkouts, so
its `mcp` summary counts the team sources it did not check and suggests
`dalo mcp next`, with `--target <id>` when only one named target holds such
selections and `--all-targets` when they span several targets. `dalo next` asks `dalo mcp next` once the skills are synced
and suggests it while a server is held, drifted or needs a sync; it does not
push setup steps such as selecting more servers.
If the selected team source becomes unavailable, MCP reports the affected
servers and holds their existing entries in the client. A command that
needs such a source fails with `inherited_source_unavailable` and a fixed
reason, such as a disabled source or a dirty checkout; `git_failed` means
only that a `git` process failed.

Dalo fast-forwards a tracking checkout or detaches a pinned checkout at its
selected commit. MCP reads definitions from the current committed checkout.
An invalid definition holds the selected server as `invalid_winner`.
Approvals stay bound to the definition hash, so an unapproved definition is
held for approval.

`dalo mcp` reads team sources under a shared lock on the Dalo store lock
file, the same file core Dalo locks while it changes sources. A command waits
up to about four seconds, the retry window of core Dalo, for a running core
command to finish, then fails with the retryable `store_locked` that names
the lock file. A longer core `dalo sync` therefore makes `dalo mcp` commands
fail until it has finished. `dalo mcp assistant install` and `uninstall`
write the Dalo store, so without `--dry-run` they take that lock
exclusively, as core writers do, with the same retry window and the same
`store_locked`. They refuse, dry runs included, when the MCP store is not
the `mcp` directory of the Dalo store.

Both stores refuse a lock path that is a symlink, another non-regular
file, a hard link, or a file owned by another user. MCP reports `unsafe_store_lock`
and names the path. MCP writers take their own lock under `mcp/` and use
the same retry window.

When several sources offer a server, or earlier syncs recorded different
sources for it, and a command needs one of them, it fails with
`source_selection_required` and lists the offering IDs; repeat it with
`--source <id>`. `accept-risk` has no `--source`, so its hint names
`dalo mcp select <server> --source <id>` first. `server_not_offered` means the
source named with `--source`, or the selected source, does not offer the
server; `revoke` accepts such a server only when `approvals.toml` already
lists it for that source, so a mistyped name never records a marker. An unavailable
team source fails with
`inherited_source_unavailable` and its reason, and `select <server> --source`
with an unknown ID with `source_not_found`. `dalo mcp assistant status` and the dry runs of
`install` and `uninstall` report `pending_removal`, the path of a
`.assistant-removing-<slot>/` directory an interrupted removal left, or
`null`.

Text output of `dalo mcp` prints names, paths, notices and hints taken from
files with control characters, bidirectional controls, invisible format
characters, unusual spaces and line separators escaped as `\u{…}` or `\n`, so
such a value cannot forge a line or reorder text. JSON output is unchanged.

An inherited source ID is derived from the parent store, the registration,
its URL and its subpath, and that ID is what approvals bind to. Registering
the repository again with another URL or subpath creates a new ID that
needs fresh approvals; the old approvals remain as orphans, which
`dalo mcp revoke <server> --source <old-id>` can still revoke. A team source
without a URL in the Dalo configuration binds no location: `dalo mcp source
list` shows it as unavailable. It offers no servers and cannot be approved.
The other sources keep working.
`mcp/approvals.toml` uses schema 2: each entry names the source ID and the
server, without a URL. A new approval stores one active hash. An older
record containing several hashes requires a new approval because the set
does not record which definition was approved last. Preview and apply list
the replaced hashes in `dropped_hashes`, with `superseded` when no specific
policy change or unresolved definition explains the replacement. A schema 1
file from an earlier beta is refused with `schema_unsupported`.

### MCP server definitions (`servers/<name>.toml`)

Each MCP server lives in a standalone TOML file under `servers/<name>.toml`
(in `local/` or an inherited/registered source). The file name stem must match
`name`.

```toml
name = "github"
description = "GitHub repository and issue tools"

[transport]
type = "stdio"                       # or "http"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github@2026.1.0"]

[env]
GITHUB_PERSONAL_ACCESS_TOKEN = { forward = true }   # forwarded from caller env
GITHUB_HOST = { value = "github.com" }              # non-secret literal value

[harness.claude]
timeout = 10000

[harness.codex]
cwd = "/srv/work"

[harness.antigravity]
disabled = false

[tool_policy]
allow = ["list_issues", "get_pull_request"]         # Claude permissions.allow
ask = ["create_issue"]                              # Claude permissions.ask
deny = ["delete_repository"]                        # Claude permissions.deny
```

For HTTP transports (`[transport] type = "http"`), declare `url = "https://..."`
(and optionally `allow_insecure_http = true` for audited local HTTP endpoints)
plus an optional `[auth]` table (`type = "none" | "bearer_env" | "header_env" | "oauth"`).
Approval views (`dalo mcp approve <name> --dry-run`) reveal `command`, `args`,
non-secret literal `env_values`, `url_path`, `cwd`, and `tool_policy` so
approvals are never blind.

### MCP adapters, named targets, and sync flags

| Harness | Config file | Write mode | Policy / rules |
| --- | --- | --- | --- |
| `claude` | `~/.claude.json` (`mcpServers`) + `~/.claude/settings.json` (`permissions`) | Claude CLI (`claude mcp add/remove`) + byte-spliced `settings.json` | `[tool_policy]` (`allow`, `ask`, `deny`) projected as `mcp__<server>__<tool>` rules |
| `codex` | `~/.codex/config.toml` (`[mcp_servers.<name>]`) | Atomic direct TOML byte-splice | Codex `[harness.codex]` overrides and local policy (`--local-policy`) |
| `antigravity` | `~/.gemini/config/mcp_config.json` (`mcpServers`) | Atomic JSON edit preserving unmanaged servers | `stdio` (`command`, `args`, `env`) and `http` (`serverUrl`, `headers`) |

Named MCP targets let you manage extra config roots alongside the defaults
(`default-antigravity`, `default-claude`, `default-codex`):

- `dalo mcp target add <id> --provider <claude|codex|antigravity> --config-dir <dir>`
- `dalo mcp target list`, `dalo mcp target show <id>`, `dalo mcp target set-path <id> --config-dir <dir> --relocate` (`--relocate` is required and acknowledges the move), `dalo mcp target remove <id>`
- Pass `--target <id>` (repeatable) or `--all-targets` to `select`, `unselect`, `resolve`, `inventory`, `adopt`, `sync`, `status`, `doctor`, `next`, `unmanage`, and `uninstall`. `login` takes exactly one `--target <id>` and refuses `--all-targets`. `bind` and `unbind` take `--target <id>` (repeatable) and no `--all-targets`.

Key `dalo mcp sync` and `dalo mcp adopt` options:

- `--take-over <server>` (on `sync`, repeatable) — take ownership of an existing unmanaged or drifted harness entry matching the desired server.
- `--relocate` (on `sync`, a flag without a value) — manage the recorded entries at the newly resolved harness file after a config location moved, for example after `CODEX_HOME` or `CLAUDE_CONFIG_DIR` changed; the old file is not edited.
- `--local-policy` (on `adopt`, a flag without a value) — let Codex retain local approval-policy edits on the adopted servers while Dalo manages their connection fields.
- `--keep-literal <name>` / `--to-user-scope` (on `adopt`) — keep a non-secret literal or adopt a project/local entry into user scope.

When `dalo mcp sync` or `dalo mcp uninstall` touches Claude Code permission
rules, its JSON report includes `permission_rule_changes[]` (`server`, `array`,
`rule`, `action`, `outcome`, `reason`). Rule verification in `status` and
`doctor` reports `ok`, `missing`, or `cannot_verify` (with refusal codes such as
`claude_settings_refused` or `location_changed`; a refused settings file blocks
`sync`, marks the entry `blocked` in `status`, and reports an error in `doctor`).

### `dalo mcp login`

```sh
dalo mcp login <server> (--provider <claude|codex> | --target <id>)
dalo mcp login <server> --provider <provider> --callback-stdin
dalo mcp login <server> --provider <provider> --check [--wait <SECONDS>]
dalo mcp login <server> --provider <provider> --cancel
```

Log a server in to Claude Code or Codex through OAuth when no browser runs on
the machine, or when the caller has no terminal, such as an agent. The harness
stays the OAuth client: Dalo starts `claude mcp login --no-browser` or
`codex mcp login --no-browser` and shows the authorization URL. Dalo never sees
a token, exchanges a code or touches token storage; the harness stores the
token in its own way. Without a flag, the command starts a login, or shows the
one that is already running, and returns while the login keeps waiting in a
background process. The harness ends an unfinished login after five minutes;
`expires_at` is that moment. The report shows `pending` and the URL only once
the harness has kept waiting for 300 ms after printing it; a harness that exits
non-zero in that time makes the login `failed`, without a URL.

Finish the login in one of two ways:

- **The browser runs on the same machine.** The harness receives the callback
  itself. Run `--check`, or `--check --wait <SECONDS>` to wait for the result; it
  reports `logged_in` once the harness is done.
- **The browser runs on another machine.** It ends on a `localhost` page that
  cannot be opened. Copy the full address from its address bar and pass it to
  `--callback-stdin` on stdin, for example with a quoted here-document. Dalo
  checks it against the waiting login (scheme, host, port, path and `state`) and
  then requests it from the harness on the local loopback port. A wrong
  address is refused without any request, and the login keeps waiting.

The pasted address holds a one-time authorization code bound to the waiting
login. Dalo reads it only from stdin, sends it to nothing but the recorded
loopback address, and neither stores nor prints it, in any output or error. A
caller that passes it on, such as an agent, may still leave it in its own
transcript or command line.

| Flag | Effect |
| --- | --- |
| `--provider <claude\|codex\|antigravity>` | The provider whose default target to log in to. Not needed with `--target`, which implies the provider; if both are given, they must match. `antigravity` is accepted but refused with `login_unsupported`, because Google Antigravity has no login command. |
| `--target <id>` | The named target, at most once. Without it, the default target of `--provider`; one of the two is required. `--all-targets` is refused. |
| `--callback-stdin` | Reads one line of at most 8 KiB from stdin and delivers it to the waiting login. On a terminal it prompts for the line on stderr, so the URL need not pass through an agent conversation. |
| `--check` | Reports where the login stands. Read-only; ignores `--dry-run`. For a login that just succeeded, it also verifies the connection (see below). It releases the shared lock of the Dalo store before any wait or verification. |
| `--wait <SECONDS>` | Only with `--check` (`--callback-stdin` and `--cancel` refuse it); 1 to 300, otherwise exit `2`. Waits until the login is no longer `starting` or `pending`, or until the time or `expires_at` passes, and reports the first other state or, on timeout, the last `starting` or `pending` report. If another login has taken its place, it reports that login; if there is no record, for example after `--cancel` or while a new login is only starting, it reports `none` with exit `0`. |
| `--cancel` | Ends the waiting login and its background process. If that process died, it clears the record and reports `cancelled`; the harness can then keep waiting until its own five-minute limit. |
| `--dry-run` | Reports the target and entry, or the check of a callback, and starts or sends nothing. |

The three action flags exclude each other. The server must be a user-scope
entry of the target that uses OAuth. Managed and unmanaged entries both
qualify, because a login changes no definition, selection or ownership.
Not covered: Google Antigravity (it has no login command), claude.ai
connectors, and project-scope or local-scope entries. A Claude Code entry with
static headers other than `Authorization` can log in, but `status --auth`
reports it as `not_applicable`, and `adopt` and `sync` do not warn when
replacing the entry clears that login. Dalo writes only the
state of the running login to `logins/` in the MCP store.

With `--json`, the command prints one object, without the `targets[]` wrapper:

| Field | Value |
| --- | --- |
| `schema_version` | `1` |
| `action` | `start`, `complete`, `check` or `cancel` |
| `server`, `harness`, `target` | The entry name, the harness and the target ID. |
| `state` | `none`, `starting`, `pending`, `logged_in`, `failed`, `expired` or `cancelled` |
| `authorization_url` | The URL to open; only while `pending`, otherwise `null`. |
| `expires_at` | Unix seconds while the login is live, otherwise `null`. |
| `detail` | Why a login failed, without harness output; otherwise `null`. |
| `verification` | `null` unless `state` is `logged_in` and the login window is still open; otherwise an object, see below. |
| `next_command` | The command that fits the state, or `null` after `logged_in`. |
| `dry_run` | Whether nothing was changed. |
| `problems[]` | As for every MCP report. |

A login reports `logged_in` only when the harness itself finished with
success. Two results of `--callback-stdin` leave the login `pending`, exit `0`
and add a warning. If the harness answers the callback with an HTTP status of
400 or above, `next_command` names `--callback-stdin` again. If the callback was
delivered but the harness has not finished within 30 seconds, `next_command`
names `--check`. When a started or completed login ends as
`failed` or `expired`, the command prints the report and exits `4` with
`login_failed`; `--check` exits `0` for every recorded state. The other login
reasons are listed in [MCP errors and JSON output](#mcp-errors-and-json-output).

After a fresh `logged_in`, Dalo asks the harness's own read-only check about the
same entry in the same target and reports the answer in `verification`, which
never changes `state` or the exit code. It runs when a login ends in a start, a
`--callback-stdin`, a `--check` or a `--check --wait`, but only until
`expires_at`; a later `--check`, a login that succeeds after `expires_at` and any
call with `--dry-run` except `--check` report `verification: null` and contact
no server. The check can connect to the server: Claude Code runs
`claude mcp get`, while Codex runs `codex mcp list --json`, which shows stored
credentials only. It covers entries Dalo does not own, too. The object holds:

| Field | Value |
| --- | --- |
| `state` | `connected` (Claude Code reports a connection), `authenticated` (Codex reports stored OAuth credentials), `needs_login`, or `unknown` (the answer could not be read, or the entry has no readable login state). |
| `check` | The harness command, without arguments: `claude mcp get` or `codex mcp list`. |
| `detail` | A short fixed reason for `needs_login` and `unknown`, never harness output; otherwise `null`. |

`needs_login` and an `unknown` whose login state could not be determined add a
warning to `problems[]` with a follow-up: `dalo mcp doctor --auth --target <id>`
for a managed entry, the harness's own check for any other entry. An `unknown`
for an entry whose login state Dalo cannot read adds a warning without a
follow-up. The text report adds a `verified: <state> (<check>)[: <detail>]` line, or
`not verified: the login window has closed` when the window had closed.

### `dalo mcp bind` and `dalo mcp unbind`

```sh
dalo mcp bind <server> --headers-helper <path> [--arg <a>]... [--target <id>]... [--dry-run]
dalo mcp bind <server> --from-harness [--target <id>]... [--dry-run]
dalo mcp unbind <server> [--target <id>]... [--dry-run]
```

A shared definition authenticates through environment variables (`bearer_env`
or `header_env`), which a desktop-launched client often does not inherit, and
the right credential source differs per machine. A **credential binding**
connects a team-managed HTTP server to a header helper that you own on this
machine. The definition stays machine-neutral. A machine without a binding
keeps the definition's environment-based auth, and a machine with one renders
the helper instead. Neither shows drift, and team updates keep flowing. The
term is "credential binding" because "binding" alone already names instruction
bindings in `lock.toml`. The trust decision is in
[ADR 0015](adr/0015-mcp-local-header-helper-bindings.md).

The usual order is: the team source offers the server, you approve and select
it, `bind` records the helper, and `dalo mcp sync --take-over <server>`
replaces the entry you wrote by hand with the bound render of the definition.
Afterwards the machine holds no MCP configuration of its own except
`bindings.toml`. `bind` and `unbind` never sync, and they refuse to bind a
server that is not selected, approved and offered.

| Flag | Effect |
| --- | --- |
| `--headers-helper <path>` | The absolute path of the helper. It must exist, be an executable regular file and contain no control characters. A leading `~` the shell did not expand is expanded; any other relative path is refused with `binding_command_invalid`, and nothing is searched on `PATH`. Dalo warns when the helper, or its directory (a sticky directory excepted), is writable by group or others. |
| `--arg <a>` | An argument for the helper; repeat it for several. Arguments are stored and rendered verbatim, quoted for a POSIX shell, and never expanded. Requires `--headers-helper`. |
| `--from-harness` | Takes each target's helper from its existing same-name entry instead: the user scope (`headersHelper` or `headers_helper` for Claude Code, `http_headers_helper` for Codex) or, for Claude Code, a local-scope entry in `~/.claude.json`. A project's `.mcp.json` is never read, because a repository author writes it. Only a helper that is one absolute command with literal arguments is captured. A target whose entry has no usable helper is listed under `skipped[]` with `binding_no_native_helper` and the `bind --headers-helper <path> --target <id>` command that binds it; nothing is written for it. Excludes `--headers-helper`. |
| `--target <id>` | Binds only the named targets, so two harnesses on one machine can use different helper paths. Without it, `bind` binds every target that selects the server and has a helper setting. Every named target must select the server. |
| `--dry-run` | Shows the preview and writes nothing. |

`bind` previews and writes in one run: without `--dry-run` it prints the same
preview and then writes `bindings.toml`. The preview is one of two places that
show a helper's `command` and `args` (adoption is the other), because they can
hold secret-manager item references. For each target it names the server,
the origin, the native key, the helper, and the environment header the bound
entry no longer renders (for example `bearer_token_env_var = "STELLARA_TOKEN"`).
When the target already has a binding, it also shows the previous one. When
the existing entry sets `startup_timeout_sec` (Codex) or `timeout` (Claude
Code) by hand and the definition does not, it says that a take-over drops it.
It ends with the command to run next: `dalo mcp sync --take-over <server>` when
the same-name entry is unmanaged or a managed entry has drifted, and
`dalo mcp sync` otherwise. The take-over names each bound target with
`--target`, so it cannot take over the same-name entries of targets the call did
not bind; targets you named stay named, default ones included. A helper captured from a Claude Code local-scope
entry is bound to the user-scope target; the local-scope entry keeps shadowing
it in its project, and a notice names that project so you can remove the entry.
A plain `http` URL to a non-loopback host gets a warning that the headers are
sent unencrypted.

`unbind` removes the binding of a server for the named targets, or for every
target without `--target`, and previews the same way. The next `dalo mcp sync`
renders the definition's environment-based auth again. `unbind` of a server
that has no binding succeeds and reports `removed: []`.

`bind` refuses, and writes nothing, when:

- the server is not selected for a target (`not_selected`), its name is
  invalid (`invalid_name`), or the server is held, revoked, not offered, a stdio
  server, or its URL has no `http` or `https` origin (`binding_unsupported`);
- a named target's harness has no helper setting, which is Google Antigravity
  (`binding_unsupported`; without `--target`, Antigravity targets are only listed
  under `skipped[]`);
- the definition authenticates through OAuth, which a header helper cannot
  replace (`binding_auth_conflict`);
- the helper path is relative, missing, not a regular executable file, or
  contains a control character (`binding_command_invalid`; the message never
  echoes the path);
- no target has a capturable helper under `--from-harness`
  (`binding_no_native_helper`);
- `bindings.toml` is corrupt (`bindings_corrupt`).

#### The helper interface

Dalo never runs the helper, never sees a header value and does not check what
it prints. The harness runs it. Both Claude Code and Codex honor the same
contract:

- The harness runs the helper through a shell, without stdin, once per
  connection. Dalo renders the command and its arguments as one POSIX
  shell-quoted string, so a path with spaces or an argument with `$` or `'`
  reaches the helper unchanged. Use absolute paths: a desktop-launched client
  lacks the terminal `PATH`.
- The helper prints one JSON object of header names to string values on stdout
  and exits `0`, for example `{"Authorization": "Bearer <token>"}`. For a
  definition with `auth = bearer_env`, it prints `Authorization`; for
  `header_env`, it prints the definition's header name.
- Any other exit status, or output that is not such an object, means no
  headers.
- **Both clients give the helper a fixed 10 seconds per connection.** Neither
  `MCP_TIMEOUT`, Claude Code's per-server `timeout` nor Codex's
  `startup_timeout_sec` changes it, so a binding carries no timeout. A helper
  that is slower, or that fails, is outside Dalo's view. Claude Code then
  connects without the headers and shows no error. Codex skips the server.
  `dalo mcp doctor` cannot detect it, because it never runs the helper. Use a
  helper that answers from a cache. The values were measured with Claude Code
  2.1.346 and codex-cli 0.177.4; later client versions can change them.
- Claude Code passes `CLAUDE_CODE_MCP_SERVER_NAME` and
  `CLAUDE_CODE_MCP_SERVER_URL` to the helper. Codex passes neither.

#### Rendering

| Harness | Bound entry |
| --- | --- |
| `claude` | `headersHelper` holds the quoted command and arguments. The entry carries no `Authorization` or other environment header from the definition. Claude Code also reads the alias `headers_helper`. |
| `codex` | `http_headers_helper` holds the same string (Codex accepts only a string and refuses to load the whole configuration for an array). The entry carries no `bearer_token_env_var` or `env_http_headers`, because Codex lets a static `Authorization` win over the helper silently. |
| `antigravity` | The target has no helper setting. It keeps the environment-based rendering and the sync report carries a `note` gap `binding_unsupported`. |

A binding changes the rendered entry, so it feeds the existing sent and
read-back hashes: a correctly bound entry reads back identical, and a change
of the binding is an ordinary `update`. It never enters the definition hash
and never bypasses approval: a held or revoked definition is not written,
bound or not. `[harness.claude]` `headersHelper` and `[harness.codex]`
`http_headers_helper` in a definition are still rejected with `override_key`,
and adoption keeps `excluded_key` for a helper in a project `.mcp.json` or in
Codex `experimental_environment`. A hand-added helper on a managed entry is
`drift` as before; bind the helper and run `dalo mcp sync --take-over
<server>`.

`auth = none`, `bearer_env` and `header_env` can be bound. A binding is pinned
to the **origin** it was confirmed for: the scheme, host and effective port of
the definition's URL. When a team update moves the URL to another origin, or
makes the server a stdio or OAuth server, `dalo mcp sync` reports the entry as
`blocked` with an `important` gap on the field `credential_binding` and the
reason `binding_origin_changed`, `binding_unsupported` or
`binding_auth_conflict`, and writes nothing for it. Run `dalo mcp bind` again
to confirm the new origin, or `dalo mcp unbind`. The gap reason names no
command; the entry notice of `sync` and the notices of `status` add it, with the
store flag of the call and `--target` for the binding's own target, so it
removes no binding of another target or store. The suggested `bind` uses
`--from-harness` only while the held entry carries exactly the stored helper
(the same command and arguments); otherwise, for example after a `bind` that
no `sync` wrote yet or when the entry is gone, it reads
`bind <server> --headers-helper <path> --target <id>`, with `<path>` standing
for the helper to confirm and one `--arg <arg>` placeholder for each argument
of the stored helper (the arguments themselves are never shown). `doctor`
suggests the same command with `--dry-run`. A change of the path on the
same origin, of a tool policy or of the description needs no new `bind`.

#### `bindings.toml`

`mcp/bindings.toml` in the store is created by the first `bind`. It holds only
the helper, never a header value, and is machine-local: it is not part of any
source, and a team repository must not contain it. Keep it out of shared
repositories and dotfile syncs that leave the machine.

```toml
schema_version = 1

[[binding]]
server = "stellara-knowledge"
targets = ["default-claude", "default-codex"]
command = "/Users/me/.local/bin/stellara-knowledge-headers"
args = ["--alias", "stellara"]
origin = "https://knowledge.example:443"
created = 1793462400
updated = 1793462400
```

| Field | Value |
| --- | --- |
| `schema_version` | `1`. Any other value is refused. |
| `server` | The server name. |
| `targets` | The target IDs the helper serves; required and not empty. One server and target pair has at most one binding. |
| `command` | The absolute helper path. |
| `args` | Optional list of arguments. |
| `origin` | The origin the binding was confirmed for, as `scheme://host:port`. |
| `created`, `updated` | Unix seconds. |

The file is parsed strictly. An unknown key, an unsupported schema version, a
duplicate server and target pair or any other deviation makes it corrupt: every
command that reads it fails with `bindings_corrupt` (exit `1`) before writing,
and Dalo never rewrites it. Fix or restore the file by hand. Writes are atomic,
happen under the MCP store lock and use mode `0600`. The file belongs to the
`mcp/` directory that you back up. `dalo mcp unmanage` leaves it alone, and a
binding whose server is unselected or no longer offered stays until you run
`dalo mcp unbind`; `dalo mcp doctor` reports it as orphaned. Plain
`dalo mcp uninstall --apply` keeps `bindings.toml`, like `config.toml` and
`approvals.toml`; `--purge` removes it with the store.

#### Reports

- `bind --json` prints `action` (`bind`), `server`, `dry_run`, `from_harness`,
  `targets[]` (`target`, `harness`, `origin`, `native_key`, `command`, `args`,
  `value`, `captured_from` (`user`, `local` or `null`), `replaces`, `previous`,
  `current_helper`, `dropped_timeout`, `next` (`sync` or `take_over`)),
  `skipped[]` (`target`, `harness`, `reason`, `why`, `command`), `notices[]`,
  `helper_time_limit_seconds` (`10`), `command`, the sync command to run next
  with the store flag the call used and a `--target` per bound target when the
  call named its targets, a bound target is a named one, or the command takes
  entries over, so it reaches no other target (a string, as in 2.1.0: empty when the store
  path is not valid UTF-8, so no command can carry it), and
  `command_available` (`false` exactly when `command` is empty). With `--headers-helper`, `credential_binding` repeats `kind`, `command` and
  `args`. These previews are the only reports that show `command` and `args`.
- `unbind --json` prints `action` (`unbind`), `server`, `dry_run`, `removed[]`
  (`target`, `harness`, `command`, `args`, `origin`), `not_bound[]` and `command`.
- Entries in `status --json` and `inventory --json` carry `credential_binding`:
  `null` without a binding, otherwise `kind` (always `headers_helper`),
  `origin`, `targets[]` and `problem`, a helper problem code
  (`helper_missing`, `helper_uninspectable`, `helper_not_regular` or
  `helper_not_executable`) or `null`. Text output prints the same as
  `credential_binding=headers_helper origin=… targets=…`. They never show the
  `command` or `args`, and neither do `doctor`, telemetry or audit
  fingerprints.
- `adopt` previews a native user-scope helper of an HTTP entry as a proposed
  credential binding instead of importing it into the definition:
  `servers[].entries[].credential_binding` holds `kind`, `target`, `native_key`,
  `command`, `args` and `origin`. Applying writes the definition and
  `bindings.toml` together and reports `bound <server>@<target>`. Adoption still
  refuses Claude Code local-scope entries (`local_scope`); capture a local-scope
  helper with `bind --from-harness`.

`dalo mcp doctor` adds a `credential_binding` check when `bindings.toml` holds a
binding for the selected view. It reads the helper's file metadata and runs
nothing. Its `code` values are `helper_missing`, `helper_uninspectable`,
`helper_not_regular` and `helper_not_executable` (severity `error`: the helper
cannot run, so Claude Code connects without headers and Codex skips the server),
`helper_writable` and `helper_directory_writable` (`warn`), `binding_orphaned`
(`warn`: an unknown target, a target that no longer selects the server, or a
server no source offers) and the sync gap reasons `binding_origin_changed`,
`binding_auth_conflict` and `binding_unsupported` (`warn`). Without findings,
one `ok` check says that every helper is an executable file and every origin
matches. `dalo mcp status` shows a warning for a helper problem.

### MCP errors and JSON output

`dalo mcp` uses the [exit codes](#exit-codes) and the
[JSON error document](#json-output-shapes) of core Dalo. The optional
snake_case `reason` gives more detail and belongs to [Tier 2](compatibility.md#tier-2-experimental).
With `--json`, it appears in the error document on stderr:

```json
{"error": {"code": "expected_failure", "message": "the store at /home/me/.dalo/mcp is not initialized; run `dalo mcp init`", "reason": "store_not_initialized"}}
```

Text output prints `error: <message>` without the reason. Each reason belongs
to one exit code:

| Exit | `code` | Reasons |
| --- | --- | --- |
| `1` | `expected_failure` | `adopt_refused`, `approval_blocked`, `approval_not_needed`, `approvals_corrupt`, `assistant_blocked`, `binding_auth_conflict`, `binding_command_invalid`, `binding_no_native_helper`, `binding_unsupported`, `bindings_corrupt`, `config_corrupt`, `doctor_failed`, `expect_required`, `foreign_directory`, `harness_config_invalid`, `hash_key_corrupt`, `invalid_name`, `login_callback_mismatch`, `login_entry_not_found`, `login_not_pending`, `login_target_invalid`, `login_unsupported`, `mcp_store_redirected`, `not_managed`, `not_selected`, `output_write_failed`, `priority_invalid`, `priority_taken`, `purge_blocked`, `reason_invalid`, `schema_unsupported`, `selection_source_invalid`, `server_not_offered`, `source_handoff_required`, `source_id_reserved`, `source_id_taken`, `source_not_found`, `source_path_in_store`, `source_path_not_directory`, `source_path_not_found`, `source_path_not_utf8`, `source_path_registered`, `source_selection_required`, `state_corrupt`, `store_not_initialized`, `store_path_invalid`, `sync_blocked`, `target_adoption_ambiguous`, `target_adoption_filter_required`, `target_destination_collision`, `target_filter_empty`, `target_filter_incompatible`, `target_filter_invalid`, `target_filtered_purge`, `target_harness_invalid`, `target_id_duplicate`, `target_id_invalid`, `target_not_empty`, `target_path_invalid`, `target_purge_blocked`, `target_reference_unknown`, `target_reserved`, `target_schema_unsupported`, `target_selection_duplicate`, `target_selection_invalid`, `target_store_corrupt`, `target_store_overlap`, `target_unknown`, `uninstall_incomplete`, `unknown_take_over` |
| `3` | `unsafe_state` | `adopt_entry_changed`, `approval_changed`, `claude_settings_refused`, `harness_edit_failed`, `harness_file_changed`, `harness_verify_failed`, `login_state_unsafe`, `release_cleanup_incomplete`, `release_config_incomplete`, `release_conflict`, `release_state_save_failed`, `store_locked`, `target_adoption_origin_mismatch`, `target_context_changed`, `target_harness_mismatch`, `unsafe_store_lock` |
| `4` | `environment_problem` | `cwd_unavailable`, `git_failed`, `git_not_found`, `git_timeout`, `harness_cli_failed`, `harness_cli_not_found`, `harness_cli_timeout`, `harness_no_neutral_dir`, `harness_path_not_utf8`, `hash_key_unavailable`, `home_unset`, `inherited_source_unavailable`, `io_error`, `login_callback_unreachable`, `login_failed`, `target_path_unavailable`, `target_path_unresolved` |

With `--json`, a successful MCP command prints its report to stdout as one
JSON object: the command's own fields, `schema_version` (`1`), and
`problems[]`. Each problem has a `code` and a `message`; warnings use
`code: "warning"` and are not printed to stderr. `sync`, `adopt`,
`uninstall`, `doctor`, a blocked `approve` and the `assistant` commands still
print their report when they fail. The report then names each failed entry
and holds one problem with `code: "error"` and the `reason`, and the error
document follows on stderr. Every other failing MCP command prints nothing to
stdout. When stdout cannot be written, the command fails with exit `1`.

Every multi-word value that Dalo defines in MCP JSON output is snake_case:
statuses, hold reasons, operations, problem codes, refusal reasons, doctor
checks, and audit rule IDs such as `unpinned_npm_package`. Action codes are
values, not commands. `next` reports the action `accept_risk` for the
`dalo mcp accept-risk` command. Identifiers keep their spelling: target names such as
`default-claude`, server and source IDs, subcommands, and flags. Values that
belong to a native Claude Code or Codex file keep the spelling that file uses.
The MCP state files under `mcp/` also write snake_case, for example
`kind = "permission_rule"` in `state.toml`, and still read the kebab-case
spelling of earlier beta builds. An accepted risk is bound to a hash of the
audit rule IDs, so a risk accepted before the rule IDs became snake_case no
longer matches. The server is held as `risk_not_accepted` until the user runs
`dalo mcp accept-risk` again.

## Exit Codes

Dalo uses a small scripting contract:

| Code | Name | Meaning |
| --- | --- | --- |
| `0` | success | Command completed. |
| `1` | expected failure | User-actionable input/state problem, such as semantic value validation, unknown source, unknown target, unsupported schema, parse error, a failed explicit check, a security-audit block during `sync` or `approve`, or adoption destination already existing. |
| `2` | usage error | Invalid arguments or flags from Clap. This output is plain text even with `--json`. |
| `3` | unsafe state | Dalo refused to mutate because the state needs human attention, such as a dirty source, active store lock, or malformed instruction block. |
| `4` | environment problem | Dependency, path, Git, filesystem, or external command problem. |

Scripts should treat `3` differently from `1`: it means Dalo intentionally stopped before touching state that may require review.

## JSON Output Shapes

`--json` prints one JSON value to stdout on success for commands with structured output. `manpage` and `completions` generate plain text only and reject `--json` with a plain-text usage error. Runtime errors are printed to stderr as `{"error":{"code":"...","message":"..."}}` and keep the same exit code as text output. `code` names the exit class: `expected_failure`, `unsafe_state` or `environment_problem`. A `dalo mcp` error adds an optional `reason` with a stable snake_case reason ([MCP errors and JSON output](#mcp-errors-and-json-output)). Core errors carry no `reason`, except `git_missing` (`environment_problem`) when a command that needs Git, such as `source add`, cannot start it because Git is not installed or not on `PATH`. `dalo sync` does not fail for that reason when it checks existing source checkouts; it reports the sources it could not check as degraded with `code: "git_missing"`. Reconciling the catalogs that a team's `dalo.toml` declares still needs Git, so a sync that has to do it fails with this reason and exit `4`. Path fields serialize as strings. Enum fields serialize as `snake_case` unless noted. Commands that mutate and support `--dry-run` include a `dry_run` boolean in their report.

| Command | Shape | Important fields |
| --- | --- | --- |
| `init` | `InitReport` | `store`, `dry_run`, `operations[]` with `action`, `path`, `status`, optional `validation_warnings[]`, optional `assistant` |
| `--project <dir> init` | project init report | `scope` (`"project"`), `project`, `manifest`, `dry_run` |
| `assistant status` | `AssistantStatusReport` | `store`, `skill_path`, `version`, nullable `installed_version`, `state`, nullable `reason`, `external_paths[]`, `undelivered_targets[]`, `delivered_paths[]`, nullable `next_command`, optional `warning` |
| `assistant install` | `AssistantInstallReport` | `store`, `skill_path`, `version`, nullable `previous_version`, `action`, `dry_run`, `next_command` |
| `target detect` | `TargetDetectReport` | `targets[]` with `id`, `name`, `support`, `path`, `exists`, `linked` |
| `target link` | `TargetLinkReport` | `target_id`, `path`, `canonical_path`, `status`, `created_dir`, optional `assistant` |
| `target unlink` | `TargetUnlinkReport` | `target_id`, `status` |
| `team init` | `TeamManifestMutationReport` | `path`, `action`, `dry_run`, optional `warnings[]`, resulting `manifest` |
| `team catalog add` | `TeamManifestMutationReport` | `path`, `action`, `catalog_id`, `dry_run`, optional `warnings[]`, resulting `manifest` |
| `team catalog skills` | `TeamManifestMutationReport` | `path`, `action`, `catalog_id`, `dry_run`, optional `warnings[]`, resulting `manifest` |
| `team catalog version` | `TeamManifestMutationReport` | `path`, `action`, `catalog_id`, `dry_run`, optional `warnings[]`, resulting `manifest` |
| `team catalog update` | `TeamCatalogUpdateReport` | `catalog_id`, `old_version`, `old_commit`, `from_ref`, `candidate_commit`, `outcomes[]`, `audits[]`, optional `accepted_risk_reason`, `blocking_reasons[]`, optional `warnings[]`, `dry_run`, `updated`, optional `branch`, optional `pull_request_url`, resulting `manifest` |
| `team catalog remove` | `TeamManifestMutationReport` | `path`, `action`, `catalog_id`, `dry_run`, optional `warnings[]`, resulting `manifest` |
| `team show` | `TeamManifestView` | `path`, `manifest` |
| `source add` | `SourceAddReport` | `source`, `dry_run`, `audits[]` with one `AuditReport` per discovered skill, optional `inventory_warnings[]` (`code`, `path`, `message`) |
| `source add-catalog` | `CatalogAddOutcome` | resulting `source`, nullable `available_skills`, optional `inventory_warnings[]` (`code`, `path`, `message`), `dry_run` |
| `source list` | `SourceListReport` | `sources[]`, each with existing `SourceConfig` fields plus `provenance` |
| `source priority` | `SourcePriorityReport` | `source`, `dry_run` |
| `source namespace <id> [<prefix>] [--clear]` | `SourceNamespaceReport` | `source`, `changed`, `dry_run` |
| `source inspect` | `CatalogInspectReport` | `source_id`, `candidates[]` (`id`, `slot_name`, `path`, `description`, `compatibility`, `requires[]`, `selected`) |
| `source select` | `CatalogSelectReport` | `source_id`, changed user references in `added[]` / `removed[]`, complete resulting `selected[]`, `dry_run`, `audits[]` for skills named by the operation, `migration_warnings[]` for degraded legacy sibling catalogs, optional `removed_binary_paths[]` and `binary_cleanup_warnings[]` after `source unselect`, and optional `pending_approval[]` with the source references this selection added, or that they require from the same catalog, that still need approval |
| `source refresh` | `CatalogDrift` | `source_id`, `pinned_commit`, `upstream_commit`, `outcomes[]`, `migration_warnings[]` for degraded legacy sibling catalogs |
| `source refresh --advance` | `CatalogAdvanceReport` | exact `old_lock`/`new_lock`, selections, `outcomes[]`, `audits[]`, `sync`, `blocking_reasons[]`, `dry_run`, and `advanced` |
| `source remove` | `SourceRemoveReport` | `source_id`, `checkout_path`, `kept_checkout`, `removed_approvals`, `removed_catalog_lock`, `reconciled_links[]`, `deactivated_skills[]`, `deactivated_instruction_packs[]`, `cascaded_sources[]`, `cascaded_checkout_paths[]`, `cleanup_warnings[]`, `affected_paths[]` (including removed staged-binary paths), `dry_run` |
| `agent list` | `AgentListReport` | `resolution` (`active_agents[]`, `pending_approval_agents[]` with `pending_reason`, `shadowed_agents[]`), `inventory_warnings[]`, `source_errors[]` |
| `agent show` | `AgentShowReport` | `agent`, provider `compilations[]` |
| `plan` | `InstallationPlan` | `schema_version`, `store`, `canonical_plugins`, `inventory_warnings[]`, `tools[]`, `hooks[]`, optional `native_plugins[]`, physical `destinations[]` with per-target plugin/component explanations |
| `plugin list` | `PluginListReport` | `candidates[]`, canonical `resolution` |
| `plugin show` | `PluginShowReport` | `candidate`, optional `selected` state |
| `plugin validate` | `PackageValidationReport` | `schema_version`, `profile`, package contract checks, reference resolution, provider hook capabilities, execution authorization, `diagnostics[]` |
| `plugin select` / `unselect` / `decline` / `undecline` | `PluginMutationReport` | `plugin`, `action`, `changed`, `dry_run`, optional `rule_id`, optional `removed_rule_ids[]`, optional `retained_by_team_manifests[]`, optional `next_command` |
| `plugin review` | `PluginReviewReport` | `schema_version`, `root_plugin`, `plugin_closure[]`, `installation_plan`, separately scoped `decisions[]`, `review_token`, `interactive_approvals`, `read_only` |
| `tool list` | `ToolListReport` | `tools[]` with exact trust/runtime/staging state, `warnings[]` |
| `tool show` | `ToolStatusReport` | tool descriptor, package and source provenance, `approval_value`, `state`, optional `staged_path`, `diagnostic` |
| `tool audit` | `ToolAuditReport` | `tool`, `contract_hash`, `plugin_package_hash`, `passed`, `findings[]` |
| `hook list` | `HookListReport` | `hooks[]` with hook and referenced-tool states, `warnings[]` |
| `hook show` | `HookStatusReport` | hook and tool contracts, package and source provenance, `approval_value`, `tool_state`, `state`, `diagnostic` |
| `binary list` | `BinaryListReport` | `binaries[]` with declaration, owning skill, `approval_value`, `host_platform`, `state`, optional `staged_path`, `diagnostic`; `warnings[]` (`invalid_binary_declaration`) |
| `binary show` | `BinaryStatusReport` | declaration, owning skill and source provenance, `approval_value`, `host_platform`, `state`, optional `staged_path`, optional `exposed_path`, optional `slot_owner` (blocked only), `diagnostic` |
| `autosync install` / `uninstall` | `AutosyncMutationReport` | `action`, `dry_run`, resulting `status` |
| `autosync status` | `AutosyncStatusReport` | `configured`, `installed`, `enabled`, backend, schedule, executable, store, artifacts, optional `scheduler_error`, optional `disabled_reason`, and optional `last_run` |
| `autosync run` | `SyncReport` or `AutosyncRunState` | `SyncReport` when synchronization starts; `AutosyncRunState` with `outcome: "skipped"` and `reason` when another process holds the store lock. Catalog-drift and blocked failures keep the JSON sync report on stdout and emit the standard JSON error on stderr. |
| `status` | `StatusReport` | `store`, `assistant`, `sources[]` with `skill_count`, `agent_count`, and `provenance`, `targets[]`, `inventory_warnings[]`, `agent_inventory_warnings[]`, `plugin_inventory_warnings[]`, `resolution`, dry-run `materialization[]`, `deliveries[]`, `plugins`, `plugin_targets[]`, `tools[]`, `hooks[]`, `hook_targets[]`, `blocking_audits[]`, `audit_failures[]`, `lock`, `unmanaged_skills[]`, `target_warnings[]`, `instruction_packs[]`, `instruction_pack_overlaps[]`, `instruction_block_drifts[]`, optional `orphaned_instruction_blocks[]`, optional `stale_agent_approvals[]` (`source_ref`, `content_hash`, `pending_reason`: approved agents whose package changed or whose approval predates content binding), `autosync`, optional `dirty_sources[]`, optional `dirty_check_failures[]`, optional `degraded_team_catalogs[]` (`source_id`, `team_id`, `catalog_id`, `path`, `configured`, `reason`), optional `mcp`, optional `mcp_team_offers[]` (`source`, `definitions`: team sources whose checkout has `servers/*.toml` files while the MCP store is not initialized), optional `v2_migration` |
| `sync` | `SyncReport` | `store`, optional `assistant`, `dry_run`, `linked_targets`, skill `operations[]`, optional `instruction_operations[]` (`source_id`, `pack_id`, `target`, `action`, `previous_commit`, `commit`), optional `hook_targets[]`, `resolution`, `degraded_sources[]` (`id`, `path`, `reason`, optional `code`: `git_missing`), optional `degraded_team_catalogs[]` (`source_id`, `team_id`, `catalog_id`, `path`, `configured`, `reason`), optional `team_catalog_warnings[]`, optional `inventory_warnings[]` (`code`, `path`, `message`), optional `missing_commands[]` (`source_ref`, `command`, optional `compatibility`), optional `unrefreshed_tracking_sources[]`, optional `source_updates[]` (`source`, `previous_commit`, `commit`, `changed_skills[]` or `null` when Git could not compare the commits or the diff cannot be attributed to skill directories: a changed path is a symlink, or an entry on the way to the scoped root is one, in either commit, `added[]`, `removed[]`; one entry per source whose recorded commit the sync advanced), `unselected_catalogs[]` (`source_id`, `available_skills`) |
| `audit` | `AuditReport` | `schema_version`, `source_ref`, `skill_path`, `content_hash`, `static_engine_version`, `scanned_at_unix`, `coverage`, `status`, optional `max_severity`, `static_findings[]`, optional `spec_findings[]`, `static_scan_excludes_root_source_metadata`, optional `binaries[]` (`identity`, `repo`, `tag`, `platforms[]`, `contract_hash`), optional `agent_review`, optional `risk_acceptance`; `--candidate` adds `candidate` provenance |
| `approve list` | `ApprovalListReport` | `schema_version`, `approvals[]` (optional `granted_at_unix`), `accepted_risks[]` (`source_ref`, `content_hash`, `reason`, `accepted_at_unix`, `scope_hash`, `active`, `audit_command`, optional `candidate` provenance) |
| `approve skill` | audited approval outcome | `audit` (`AuditReport`), `approval` (`ApprovalReport`), optional `compatibility`, optional `binaries[]` (`BinaryStatusReport`, omitted when the skill declares none) |
| `approve agent` / `source` / `author` / `org` | `ApprovalReport` | `scope`, `value`, `action`, `dry_run`, and for an agent grant the content-bound `approval_value` (`<source>:<name>@sha256:<package-hash>`) |
| `approve tool` / `approve revoke tool` | `ToolApprovalReport` | `tool`, content-bound `approval_value`, `action`, optional immutable `staged_path`, `dry_run` |
| `approve binary` / `approve revoke binary` | `BinaryApprovalReport` | `binary` (identity), content-bound `approval_value`, `action` (`planned`, `granted`, `unchanged`, or `revoked`), optional `staged_path` and `exposed_path`, `dry_run`; a revocation adds `removed_paths[]` and `cleanup_warnings[]` |
| `approve delivery` / `approve revoke delivery` | `DeliveryApprovalReport` | `skill`, revision- and recipe-bound `approval_value`, optional `generator` and `generator_contract_hash`, `providers`, `action`, `dry_run`, `execution` (`not_run` during approval) |
| `approve hook` / `approve revoke hook` | `HookApprovalReport` | `hook`, content-bound `approval_value`, `action`, `dry_run` |
| `approve revoke skill` / `agent` / `source` / `author` / `org` | `ApprovalReport` | `scope`, `value`, `action`, `dry_run` |
| `adopt` / `resolve adopt` | audited adoption outcome | `audit` (`AuditReport`), `adoption` (`AdoptReport`) |
| `resolve list` | `ResolveListReport` | `unmanaged_skills[]`, `target_warnings[]`, `owned_skills[]` |
| `resolve keep` | `KeepReport` | `skill`, `existing`, `dry_run` |
| `resolve unkeep` | `UnkeepReport` | `selector`, `removed[]`, `dry_run` |
| `resolve remove-owned` | `RemoveOwnedReport` | `id`, `link_path`, `status` |
| `doctor` | `DoctorReport` | `store`, `findings[]`, `summary`, optional `deliveries[]`, optional `installation_plan` |
| `next` | `NextActionReport` | `store`, `initialized`, `linked_targets`, `sources`, `active_skills`, `pending_approvals`, `state` (`uninitialized`, `no_target`, `no_skills`, `pending_approval`, `sync_needed`, `needs_attention`, or `synced`), `message`, nullable `command` |
| `migrate-v2` / `instructions reconcile` | `StoreV2MigrationReport` | `applied`, `dry_run`, optional `backup_created`, `plan` with `needs_migration`, `config_version_from`, `config_version_to`, `targets_to_declare[]`, `global_instructions_to_promote[]`, `instruction_deliveries[]`, optional `skipped_targets[]`, optional `preserved_project_instructions[]`, `backup_dir` |
| `instructions enable` / `disable` with explicit file | `InstructionPackReport` | `source_id`, `pack_id`, `target`, `action`, `dry_run`, optional `warning` |
| `instructions enable` / `disable` with logical targets | `InstructionPackBatchReport` | `source_id`, `pack_id`, `dry_run`, de-duplicated `operations[]` with `logical_targets[]`, effective `target`, `action`, optional `warning` |
| `instructions adopt` | `InstructionAdoptReport` | `source_ref`, `pack_id`, `target`, `local_path`, `source_commit`, adopted `body`, `dry_run` |
| `instructions list` | `InstructionPackListReport` | `active_instruction_packs[]` with `pack_id`, `target`, optional `logical_targets[]`, `source_id`, optional `commit`, optional `version`, plus `global_packs[]`, `scoped_bindings[]`, and `available_packs[]` |
| `instructions show` | `InstructionPackShowReport` | `pack_ref`, `source_id`, `pack_id`, optional `version`, `global`, `body`, `linked_targets[]`, optional `skipped_targets[]`, optional `explicit_files[]` |

Each `AuditReport.static_findings[]` entry contains `id`, `severity`,
`category`, `path`, optional `line`, `message`, and optional bounded `evidence`.
`AuditReport.spec_findings[]` entries have the same shape.
When present, `risk_acceptance` contains `reason`, `accepted_at_unix`, and
`scope_hash`; `agent_review` identifies the provider and isolation boundary and
includes its findings, summary, expected capabilities/actions, and undeclared
behaviors. `source add` and `source select` expose security preflight results in
their top-level `audits[]` arrays. `source add-catalog` returns the resulting
`CatalogAddOutcome`: adding a pinned catalog does not audit anything until a
skill is selected.

Each `StatusReport.instruction_block_drifts[]` entry contains `source_id`,
`pack_id`, `target`, optional `logical_targets[]` (omitted for an explicit file
binding), `kind` (`InstructionBlockDriftKind`), `refreshable`, optional
`edited` (omitted when false), optional `untracked` (omitted when false), and
`message`. `untracked` is `true` for a block of a global pack in the
instruction file of a linked target that has no lock entry for the pack and
differs from what the pack renders now, for example after
`dalo instructions disable <pack> <file>` left an edited block there. Sync
renders the pack into that file and stops on such a block instead of
overwriting it, so it counts as drift for `dalo status --check`.
`refreshable` is `true` only for a `stale` block that still matches what Dalo
rendered while the pack itself changed; the next `dalo sync` refreshes it.
`edited` is `true` when the block no longer matches the render hash recorded in
`lock.toml`: for a `stale` block that is not refreshable, and for a
`source_missing` block edited while its pack cannot be read. Any
other drift of a block sync maintains, including a block edited in the
instruction file, stops `dalo sync` until it is resolved. `status` lists each such block under
`needs you` with the ways out, and doctor's `next_command` for it never
discards an edit: it is `dalo instructions adopt <source:pack> <file>` for an
edited team or catalog block when `adopt` would accept it, and absent for an
edited local block, whose edit you copy into `local/instructions/<pack>.md`
yourself, or when `adopt` would refuse, for example because that local pack
already exists. A missing block gets `dalo instructions enable <pack> <file>`. When a
file the "remove the pack" option reaches holds an edited block, the option
names that file: removing the pack never removes an edited block, so the block
stays in place, edits included, untracked, until you delete it by hand.
A `malformed` block gets no command, only a manual repair, because no command
can tell where a block with damaged or ambiguous markers ends. Every command
that restores or discards a block names its file, so it never touches the
pack's other files.

`StatusReport.orphaned_instruction_blocks[]` (omitted when empty) lists the
blocks of global packs whose logical targets were all removed from
`config.toml`, with `source_id`, `pack_id`, `target`, `logical_targets[]`, and
`block_state`: `current`, `outdated` (unedited, but the pack changed since),
`edited`, `missing`, `malformed`, or `source_missing`. Sync leaves these blocks
and their lock entries in place, no longer refreshes them, and never removes
them; only an explicit `dalo instructions disable <pack> <file>` does, or
`dalo instructions disable <pack>`, which disables the pack everywhere. An
`outdated` block is not listed in `instruction_block_drifts[]`. Any other drift
of an orphaned block stays there with `refreshable: false`, and it never stops
`dalo sync`. When an orphaned block's file is the same file as another
binding's of the same pack, for example through a symlink, its recovery offers
no command, only manual steps, because a command naming the file would act on
the other binding's block and lock entry too.

Each `StatusReport.audit_failures[]` entry contains `source_ref`, `source_id`,
and the technical `reason`. The failed skill is omitted from the active
materialization plan, while the owning source is treated as degraded so an
existing owned link is not removed solely because the audit was incomplete.

Every `ResolvedSkill` in a `resolution` object (`status`, `sync`, `install`,
`plan`) carries an optional `compatibility` string copied from the skill's
frontmatter.

Common status values:

| Field | Values |
| --- | --- |
| `TargetSupport` | `supported`, `experimental` |
| `TargetLinkStatus` | `planned`, `linked`, `updated`, `existing` |
| `TargetUnlinkStatus` | `planned`, `unlinked`, `missing` |
| `MaterializeOperationKind` | `create`, `relink`, `remove`, `drop_record`, `conflict`, `keep`, `no_op` |
| `MaterializeOperationStatus` | `planned`, `applied`, `existing`, `blocked` |
| `AdoptCopyStatus` | `planned`, `copied`, `existing` |
| `AdoptReplacementStatus` | `planned`, `replaced`, `skipped`, `protected` |
| `RemoveOwnedStatus` | `planned`, `removed`, `dropped_missing`, `blocked_real_entry`, `dropped_foreign_symlink` |
| `InstructionBlockDriftKind` | `missing`, `malformed`, `stale`, `source_missing` |
| `CatalogDrift.code` | `new_available`, `selected_changed`, `selected_moved`, `selected_removed` |
| `AutosyncRunOutcome` | `running`, `succeeded`, `skipped`, `blocked` |
| `TargetScanWarningCode` | `unreadable_target_dir` |

`DoctorFinding` uses:

```json
{
  "severity": "warning",
  "code": "pending_approval",
  "message": "human-readable diagnostic",
  "next_command": "optional next command"
}
```

Doctor severities are `error`, `warning`, `info`, and `ok`.

`SourceProvenance` contains `management` (`direct` or `team_manifest`), optional
`declared_by`, credential-redacted `origin_url`, optional `requested_ref`, the
canonical `resolved_commit`, and the observed `checkout_commit`. For catalogs,
the resolved commit comes from `source-lock.toml`; a differing checkout commit
is preserved in output so drift remains visible.

Resolution diagnostics use these codes when present in `status.resolution.diagnostics`: `pending_approval`, `local_override`, `shadowed`, `required_expanded`, `cross_source_require`, `required_blocked`, `legacy_bare_approval`, `audit_failed`, `blocked_winner_alternate_available`, and `undeclared_project_skill`. Each JSON entry has `code`, a human-readable `message`, and optional `source_ref`. `blocked_winner_alternate_available` is advisory: its `source_ref` identifies the approved alternate, while `required_blocked` identifies the blocked winner and remains the check-blocking diagnostic. `undeclared_project_skill` appears only for a project store: it names a skill outside the declaration's selectors and their required closure, which is held back and makes `--check` fail. For recovery steps, see [Troubleshooting and FAQ](troubleshooting.md).

## Store Layout

Dalo 2.0 separates the core store into **three declarative source-of-truth
entries** (`config.toml`, `approvals.toml`, and `local/`) — plus
**`mcp/`** (`mcp/config.toml`, `mcp/approvals.toml`, `mcp/bindings.toml`, `mcp/local/`) if you use
`dalo mcp` — and **derived caches** (`generated/`, `tools/`, `hooks/`,
`plugins/`) that `dalo sync` rebuilds from your config and approvals.

`audits/` holds security reports. When a report is missing, `dalo sync`
rebuilds it from the deterministic scan alone, because sync never starts an
agent reviewer. Two things therefore exist only in the reports:

- **Risk acceptances.** A report accepted with `--accept-risk` is the only
  record of that acceptance: `approvals.toml` holds no copy. Without the
  report, `dalo approve list` no longer shows the acceptance.
- **Agent reviewer findings.** Findings from `dalo audit --reviewer` or
  `dalo approve skill --reviewer` are recorded only in the report, whether or
  not you accepted them.

What losing a report does to a skill depends on where its blocking findings
came from. A deterministic high or critical finding blocks the skill again
until you review and accept it anew. A finding that only the agent reviewer
raised disappears with the report: the rebuilt report no longer contains it,
so `dalo sync` links the skill with neither the finding nor your acceptance on
record. Back up `audits/` with the sources of truth whenever you have run an
agent reviewer or accepted any risk, and after a loss run the reviewer again
for those skills.

`sources/` holds the Git checkouts of your sources and is not rebuilt in
general. How a missing checkout comes back depends on how the source was added:

- **A source you added directly** (`dalo source add`, `dalo source add-catalog`):
  `dalo sync` does not re-clone it and reports links to that source's skills
  as blocked. Restore the checkout from a backup, or re-clone it by removing
  and re-adding the source.
- **A catalog declared by a team's `dalo.toml`**: `dalo sync` clones it again
  from the location the team declares, which can need network access. `dalo source
  remove` refuses it because the team manages it. Its declaration lives in
  the parent team checkout, so restore a missing team checkout *before* you
  run `dalo sync`: without the team's `dalo.toml`, sync drops the derived
  catalog together with its links and approvals.

Edits made inside a checkout exist only there, so back them up before you move
or delete `sources/`.

Three files sit in between. `dalo sync` rewrites most of what they hold, but
each also holds state that exists nowhere else, so back them up with the
sources of truth and do not delete them to "reset" a store:

| File | Holds only here | Lost when deleted |
| --- | --- | --- |
| `lock.toml` | File-specific and target-specific instruction bindings, such as `./AGENTS.md` enabled with an explicit file path. | On a `config.toml` at version 3 with a present, valid `approvals.toml`, `sync` rebuilds the file without them, and the managed block stays in the file, orphaned. Otherwise `sync` refuses to rebuild: it exits 1 with an uninitialized-store error or with the parse or schema error of a malformed or unsupported `approvals.toml`, and exits 4 when `approvals.toml` exists but cannot be read. A dangling `lock.toml` symlink counts as present, not missing: `sync` exits 4 with a read error that names it and neither rebuilds nor replaces it, so restore its target or remove the link yourself. A symlink to a readable lock is read normally, and when `sync` writes a changed lock, it writes through the link to the file it points at and leaves the link in place, as described below the table. Re-enabling a binding with `dalo instructions enable <pack> <file>` rewrites its block, so inspect each orphaned block first and save any edits you made inside it. |
| `state.toml` | Slots kept with `dalo resolve keep`, and, while `config.toml` is below version 3, the linked targets. | The protection ends silently; on a version 1 or 2 `config.toml`, the store reads as uninitialized until the file is restored. |
| `source-lock.toml` | The authoritative pin and inventory snapshot for each personal catalog source. The selections themselves persist in `config.toml`; this file keeps a copy. | The exact pins. `sync` blocks the links of selected catalog skills whose pin is missing until the file is restored. For a team catalog, `sync` exits 1 and neither reuses nor removes its checkout, because without the pin Dalo cannot prove it created it; restore the file, or move the checkout aside and sync to clone it again (a [compatibility exception](compatibility.md#a-team-catalog-checkout-without-a-pin-is-not-reused) since 2.1.0). |

See [ADR 0014](adr/0014-unified-agent-stack-and-declarative-store.md).

You can keep `config.toml`, `lock.toml`, `approvals.toml`, or another core
store TOML file in a dotfiles repository and symlink it into the store. Dalo
writes through such a link: it resolves the link once, before reading the file,
replaces the regular file the link points at atomically in that file's own
directory, and leaves the link in place. Right before that replacement it
checks that the link still resolves to the same file it read; if the link or
the file was swapped in between, the command fails and changes nothing. A link
whose target is missing, loops, or is a directory, a FIFO, or another special
file fails the write with an error and is never replaced by a regular file.
Reads open a store file without blocking and check that it is a regular file
first, so a store file that is, or links to, a FIFO fails the command with
exit code `4` instead of waiting for a writer. A
store file that is itself a regular file is replaced at its own path, and the
replacement never follows a link created in its place. Like any file Dalo
rewrites, a written store file gets mode `0600`.

After `dalo init`, the store contains:

| Path | Purpose |
| --- | --- |
| `config.toml` | User-authored declarative config (`version = 3`): settings, sources, linked targets, and global instruction packs. |
| `approvals.toml` | Machine-local trust decisions. Risk acceptances live in the accepted reports under `audits/`. |
| `local/` | Local private Git source (`skills/`, `agents/`, `instructions/`, `plugins/`). |
| `lock.toml` | Keep this file for file-specific and target-specific instruction bindings. Sync rebuilds global bindings from config. |
| `state.toml` | Delivery and protection state. In v3, removing the last `[[targets]]` entry leaves no linked targets, even if the cache still lists them. Use `target unlink` for cleanup. |
| `source-lock.toml` | Catalog source pins, selections, and inventory snapshots. |
| `catalog-advance.toml` | Durable recovery record for an interrupted catalog advance; consumed during recovery. |
| `team-catalog-failures.toml` | Team catalog declarations the last committed sync skipped and why (`schema_version = 1`), keyed by the complete declaration, for `doctor` and `status`; removed once every declaration reconciles. |
| `.catalog.lock` | Catalog coordination lock while catalog operations run. |
| `autosync.toml` | Installed scheduler backend, schedule, exact paths, identifier, and artifacts. |
| `autosync-run.toml` | Last attempted/successful scheduled run and its durable outcome/reason. |
| `autosync.log`, `autosync-error.log` | Native scheduler stdout and stderr. |
| `audits/<content-hash>-<source-ref-hash>.json` | Source- and content-bound deterministic and optional agent security reports. A report accepted with `--accept-risk` is the only record of that acceptance, and agent reviewer findings are recorded only here, so back it up. |
| `.lock` | Temporary coarse lock file while mutating commands run. |
| `mcp/bindings.toml` | Machine-local credential bindings of `dalo mcp bind` (`schema_version = 1`): the absolute path and arguments of a header helper per server and target, never a header value. Mode `0600`, written atomically under the MCP store lock, parsed strictly (`bindings_corrupt`). Never part of a source or a team repository. Plain `dalo mcp uninstall` keeps it; `--purge` removes it. See [`dalo mcp bind`](#dalo-mcp-bind-and-dalo-mcp-unbind). |
| `mcp/logins/` | State of `dalo mcp login`: one `<sha256>.json` record and one `<sha256>.lock` per server and target, mode `0600` in a `0700` directory. A record holds the pending authorization URL and expiry, never a token or a callback code. Removed with the MCP store by `dalo mcp uninstall --purge`, which ends running logins first. |
| `local/skills/` | Local private skill directories. |
| `local/agents/` | Local portable canonical agent packages. |
| `local/instructions/` | Local instruction pack Markdown files. |
| `tools/` | Immutable, approved tool closures, addressed by their exact staged content. |
| `generated/` | Content-addressed generated-delivery cache; only approved derivations are promoted. |
| `sources/<id>/checkout/` | Team and catalog Git checkouts. |
| `sources/.audit-staging/` | Detached incoming team commits retained only while security review is required. |

The bundled assistant is prepared automatically or explicitly. Hook, plugin,
and binary paths are created lazily, not by `dalo init`:

| Path | Created when |
| --- | --- |
| `local/skills/dalo/`, including `.dalo-bundle.toml` | Automatic setup or `assistant install` prepares the embedded skill and its versioned receipt. |
| `assistant-links.toml` | Schema version 1 records canonical owned companion link paths in `links[]`. Only the Dalo skill is delivered; these folders are not registered as general targets. |
| `.assistant-notice` | A normal command showed a blocked or external assistant notice. The plain-text marker holds that one notice, so it is shown once per store; it is removed when the assistant no longer needs a notice, and deleting it shows the notice again. It is not a versioned file. |
| `.assistant-installing/` | An assistant installation stages `new/` and temporarily preserves `previous/`; retained if recovery is needed. |
| `.assistant-removing-<slot>/` | `dalo mcp assistant uninstall` moves the unmodified `dalo-mcp` skill here, checks it against its receipt again and deletes it; a changed skill is moved back and kept. An interrupted removal leaves this directory: `dalo mcp assistant status` and dry runs report it, and the next `dalo mcp assistant install` or `uninstall` deletes it first, but only when everything left in it still matches the receipt it carries. A changed or unrecorded entry, a missing receipt next to other content, or anything at this path that is not a real directory blocks both and is kept for you to recover. |
| `hooks/`, `hooks/state.json` | The first native hook projection is applied; the state file records dispatcher ownership. |
| `plugins/`, `plugins/state.json` | The first native plugin projection is applied; the state file records projection ownership. |
| `binaries/<sha256>/<id>` | Created by the first `dalo approve binary` for that digest: the verified asset, read-only, addressed by its pinned SHA-256. Later approvals of the same bytes reuse it. Removed once no approved declaration references the digest (`approve revoke binary`, `source unselect`, `source remove`). |
| `bin/<id>` | Created by `dalo approve binary`: a relative symlink to the verified file, the stable path launchers look for. Removed with the last digest it points at, or when no approved declaration owns `<id>`. A real file or foreign link at that path is never removed. |

Provider plugin and hook projections are **experimental**: the native files
Dalo writes under `plugins/` and `hooks/`, and the provider mappings behind
them, track upstream harness formats and may change in any release. The store
layout itself is internal and is not covered by the stability promise; read it
through `dalo` commands rather than directly. See
[Compatibility and stability](compatibility.md).

Dalo rejects unsupported schema versions in persisted TOML files.

### Native settings writes

Two Dalo writers edit native settings files that other programs edit too:
hook sync (`dalo sync`) writes the provider hook files, and `dalo mcp sync`
writes the permission rules it owns in the Claude Code user `settings.json`.
Each write reads the file, changes it and replaces it. Dalo processes
serialize these writes with an exclusive lock on the directory that holds the
file, or on its nearest existing parent directory while that directory does
not exist yet. The lock follows from the file's location alone: Dalo creates
no lock file or lock directory for it, and no environment variable or store
changes where it is taken.

A busy lock is retried for about 1.6 seconds, and so is a directory that is
removed or replaced while Dalo locks it. When the lock is still busy or the
directory still changing after that, or when the file system does not support
directory locks (common on NFS and SMB home directories), Dalo writes the file
without the lock and prints one warning that names the file. Right before it
replaces or removes the file, Dalo still refuses the write when the file
changed since Dalo read it. Hook sync takes no lock for a hook file it leaves
unchanged. `dalo sync` reports that warning in the optional
`warnings[]` of the hook target in `hook_targets[]` of its JSON report and
below the target's line in text output; the target state and the exit code
do not change. `dalo mcp sync` prints it as a `warning:` line, or with `--json` as a `warning` problem. A directory that Dalo
cannot open for reading fails the write with an error that names the file.

### Bundled assistant receipt

`local/skills/dalo/.dalo-bundle.toml` has `schema_version = 1`, a `dalo_version`,
and an `entries` map keyed by relative path. Each entry records its `kind`
(`file` or `directory`), a file's `executable` flag, and its `sha256` content
hash. Directory entries have `executable = false` and an empty hash. The receipt
itself is excluded from the map. Before replacing a recorded bundle, Dalo checks
the complete tree, including added files, empty directories, and file executable
bits. Symlinks and special files block replacement. The receipt records update
ownership; it is not a signature or an approval for third-party content.

An interrupted installation leaves `.assistant-installing/` outside source
discovery. Further assistant installs stop until it is recovered. Preserve and
inspect `new/`, `previous/`, and the current `local/skills/dalo` before moving
anything. If the local slot is absent and `previous/` contains the old bundle,
restore that whole directory into the empty slot. If a current bundle already
occupies the slot, do not overwrite it; compare and preserve both copies. After
recovering the intended bundle, move the remaining transaction directory to a
backup outside the store, then retry `assistant install --dry-run`. Do not clear
a transaction merely because a new command reported it.

### Accepted 0.x Store Shapes

A store written by an older release keeps working. These are the shapes Dalo
still accepts on read, what it does with each, and where you can observe it.
None of them are CLI spellings; every deprecated flag and command spelling was
removed before 1.0 (see
[Troubleshooting and FAQ](troubleshooting.md#my-script-uses-a-flag-dalo-no-longer-accepts)).

| Older shape | What Dalo does | Where you see it |
| --- | --- | --- |
| A skill approval that names only the skill, without its source | Rejects it as ambiguous across sources and keeps the skill pending | `legacy_bare_approval` resolution diagnostic, with the exact `dalo approve skill <source-id>:<skill>` to re-grant |
| `state.toml` `protected_skills[]` entries recorded as target paths | Rewrites them to `target_id` plus `slot_name` on the next write | `dalo resolve list` and `doctor`, which report the protected slot by name |
| A `source-lock.toml` written before the current schema version | Rehashes the catalog inventory in memory and writes the current schema on the next selection or advance | `migration_warnings[]` on `source select` and `source refresh`, in both human output and JSON, for a sibling catalog that could not be migrated |
| A team manifest `[[catalog]]` with `skills = ["name"]` bare entries | Treats each bare name as an include, identical to `+name` | The selection of the derived catalog source, via `dalo source inspect <team>.<catalog>` |
| An instruction managed block that still carries pack metadata | Re-renders it without the metadata during the next pack refresh, and only when the block still matches Dalo's exact older rendering | `dalo sync`, which reports the refreshed pack; an externally edited block still fails closed |

Dalo never migrates a shape it cannot recognize byte for byte. Anything
ambiguous is reported as blocked instead of rewritten.

Because each rewrite happens on the next write of that file, a store can hold
several of these shapes at once. `dalo doctor` prints one
`schema_migration_pending` line per migration still outstanding, and a
`legacy_approval_record` warning carrying the exact command for the one shape
that needs a decision. See
[Upgrade and downgrade](compatibility.md#upgrade-and-downgrade).

## `config.toml`

Schema version: `version = 3`. Older `version = 1` and `version = 2` files are
read transparently; run `dalo migrate-v2` for a guided upgrade with automatic
backup.

Example:

```toml
version = 3

[settings]
autosync = false
sync_interval = "hourly"

[[targets]]
id = "codex"
provider = "codex"
path = "/Users/alex/.agents/skills"
enabled = true

[[targets]]
id = "antigravity"
provider = "antigravity"
path = "/Users/alex/.gemini/config/skills"
enabled = true

[instructions]
global = ["company:engineering-defaults"]

[[sources]]
id = "local"
kind = "local"
path = "/Users/alex/.dalo/local"
priority = 0
enabled = true
trusted = true

[[sources]]
id = "company"
kind = "team"
path = "/Users/alex/.dalo/sources/company/checkout"
priority = 10
enabled = true
trusted = true
url = "git@github.com:example/team-skills.git"
update_policy = "track"

[[sources]]
id = "public"
kind = "catalog"
path = "/Users/alex/.dalo/sources/public/checkout"
priority = 20
enabled = true
trusted = false
url = "https://github.com/example/catalog.git"
update_policy = "pin"
selection = ["review-helper"]

[plugins]
direct = ["company:review-suite"]

[[plugin_policy]]
layer = "user_local"
rule_id = "skip-experimental"
plugin = "company:beta-plugin"
decision = "decline"
reason = "Not ready for daily use"
```

Fields:

| Field | Meaning |
| --- | --- |
| `settings.autosync` | Whether `dalo autosync install` has configured a scheduler job. |
| `settings.sync_interval` | Installed `hourly`, `daily`, or `weekly` schedule. |
| `targets[].id` | Target ID (built-in provider ID or custom `--name`). |
| `targets[].provider` | Provider ID (`codex`, `claude`, `cursor`, `openclaw`, `hermes`, `opencode`, `antigravity`, `generic`). |
| `targets[].path` | Linked skill directory path. |
| `targets[].enabled` | Whether the target receives materialized skills, global instructions, plugins, and hooks. |
| `targets[].config_root` | Optional pinned native configuration root for hook and plugin delivery to a custom named target. |
| `instructions.global` | Source-qualified or local instruction pack refs delivered to every linked target with a native user instruction file. |
| `plugins.direct` | Sorted list of source-qualified portable plugin references (`<source>:<plugin>`) explicitly selected by `dalo plugin select`. |
| `plugin_policy[].layer` | `user_local`, the policy layer for decisions stored in local user config. |
| `plugin_policy[].rule_id` | Stable lowercase hyphenated identifier for this policy entry. |
| `plugin_policy[].plugin` | Source-qualified portable plugin reference (`<source>:<plugin>`). |
| `plugin_policy[].decision` | `decline`, written by `dalo plugin decline`. |
| `plugin_policy[].reason` | Non-empty human-readable reason recorded for the policy decision. |
| `sources[].id` | Stable source ID. |
| `sources[].kind` | `local`, `team`, or `catalog`. |
| `sources[].path` | Local filesystem path for the source root or checkout. |
| `sources[].subpath` | Optional directory inside a team checkout used as the inventory root. Must remain inside the checkout. |
| `sources[].priority` | Lower numbers win. |
| `sources[].namespace` | Optional prefix applied to every materialized skill from the source. A skill named `review` becomes `prefix__review`; the source content and source-qualified approval identity stay unchanged. |
| `sources[].enabled` | Disabled sources are skipped by resolution. |
| `sources[].trusted` | Trusted sources are approved automatically. User-added catalog sources always start untrusted. In a project store, install sets it from the declaration's `approval` mode. |
| `sources[].url` | Git URL for team/catalog sources. URLs with embedded credentials are rejected; use SSH or a credential helper. |
| `sources[].branch` | Optional requested Git ref for team/direct pinned sources or the branch of a generated tracking catalog. |
| `sources[].update_policy` | Usually `track` for team sources and `pin` for direct catalogs. Generated manifest catalogs use `manifest` for pins or `manifest-track` for explicit branch tracking. |
| `sources[].selection` | Persisted catalog selections by stable ID, slot name, or catalog-relative path. Source-qualified command input is normalized before storage. Empty for local/team sources. |
| `sources[].declared_by` | Team source whose `dalo.toml` owns this derived catalog. Generated by `sync`; do not edit directly. |
| `sources[].declared_ref` | Git version requested by the declaring team manifest. Generated by `sync`. |

Unknown fields are rejected.

Removing a `[[targets]]` entry by hand removes the target's owned skill links
on the next `dalo sync`. Unlike `dalo target unlink`, it never removes managed
blocks of global instruction packs from the target's instruction file: sync
leaves each such block and its lock entry in place, stops refreshing it, and
reports `instruction left_in_place`, unless another linked target still uses
that file. `status`, `next`, and doctor (`instruction_block_orphaned`) report
the orphaned block with the manual ways out; only an explicit
`dalo instructions` command removes it. See
[Blocks of Removed Targets](troubleshooting.md#blocks-of-removed-targets).

## Team repository `dalo.toml`

Schema version: `schema_version = 1`, `2`, or `3`. Version 2 or later is
required when a catalog has `path`; version 3 adds explicit branch tracking.
Versions 1 and 2 retain their existing meaning.

Team repositories may compose their checked-in skills with pinned external
catalogs. `sync` namespaces ordinary IDs as `<team-id>.<catalog-id>` and stores
the resolved commit in `source-lock.toml`. If either component itself contains
a dot, Dalo losslessly encodes both components into a reserved point-free
`team-<hex>-catalog-<hex>` ID so different declarations cannot collapse onto
the same source.

```toml
schema_version = 1

[source]
id = "company"
name = "Company Skills"
kind = "team"

[[catalog]]
id = "marketing"
url = "https://github.com/coreyhaines31/marketingskills.git"
version = "0123456789abcdef0123456789abcdef01234567"
skills = ["+copywriting", "+launch", "+seo-audit", "-seo-audit"]
priority = 11
namespace = "marketing"
```

Catalog fields:

| Field | Meaning |
| --- | --- |
| `id` | ID local to the manifest. The local source ID is namespaced with the team source. |
| `url` | Git URL. Embedded credentials are rejected. |
| `version` | Required Git commit, tag, or ref. `ref` is accepted as an alias. Immutable commits are recommended. |
| `update` | `pin` (default) or `track` (requires schema version 3). `update_policy` is accepted as a compatibility alias. Tracking interprets `version` as a short branch name, fetches it on every real sync, and accepts fast-forwards only. Cannot be combined with `path`. |
| `path` | Optional repository-relative subdirectory containing the selected skills. Requires schema version 2 and a full lowercase 40- or 64-character commit ID. Dalo acquires only this directory with a shallow, blob-filtered sparse checkout. |
| `skills` | Include/exclude filters. Omitted or empty means all. Each filter names a stable ID, slot name, or skill path relative to the repository root or, when `path` is set, to `path`. |
| `priority` | Optional global resolver priority; defaults to the team source priority plus one. |
| `namespace` | Optional prefix applied to every materialized skill from this catalog. |

Filter evaluation is set-based and independent of list order:

- no filters: all catalog skills
- only `-skill`: all except the exclusions
- any `+skill` or bare `skill`: whitelist mode
- exclusions always win over inclusions

`team catalog add`, `team catalog skills`, and `team catalog version` check
non-empty filters against the declared version, fetching a tracked branch the
way member sync does. The check is advisory: an unknown reference prints a
warning that lists the known skills when the catalog has at most eight, and an
ambiguous reference prints a warning that lists only the paths it matches,
whatever the catalog's size. The manifest is still written and the command
exits `0`. With `--dry-run` nothing is written and the warning says so. When
the upstream cannot be read, the warning says the filters were not verified,
so team authoring remains usable offline. If `dalo.toml` changes while the
check runs, these commands write nothing, leave the file as it was saved, and
exit `1`.

Filters resolve against every skill directory. A filter that matches several
directories sharing one skill name keeps selecting the first of them, as
earlier 2.x releases did, and authoring, pin review, and sync print a warning
(sync text: `team catalog warning:`, JSON: `SyncReport.team_catalog_warnings[]`);
name one path to make the choice explicit. A path matched relative to the
repository root wins over a different skill matched relative to `path`, as in
2.1, with the same warning. Any other filter that matches two
skills is ambiguous, and so is a selection of two paths that share a skill
name. The resolved selection keeps the references 2.1 stored (each skill's
stable ID, otherwise its path) whenever sync delivers exactly the selected
skills for them, so the stored selection and its `selected_set_hash`, and with
them recorded risk acceptances, stay valid. Only when those references would
deliver something else does Dalo name each skill by its stable ID, otherwise
its path, otherwise its name, checked against every directory; a reference that
matches that skill alone is preferred. A reference may also match other
directories when sync delivers nothing extra for them: skills the selection
includes anyway (for example a directory named after another selected skill),
or a directory sharing the skill's name whose path sorts later, since sync
delivers one directory per skill name and prefers the earlier path. When no
reference names the selected skills exactly and 2.1 resolved the same filters,
Dalo keeps the 2.1 references and their result, and authoring, pin review, and
sync warn that they also deliver a skill the filters leave out; rename or move
one of the skills upstream to make the choice exact. Any other selection that
cannot be named exactly skips the catalog instead of delivering a second skill.
Pin review and candidate audit audit exactly the skills sync delivers.

On a member's machine, sync skips a catalog whose filters do not resolve and
reports it in `SyncReport.degraded_team_catalogs[]` (text: `degraded team
catalog:`): a previously synced catalog keeps its commit and selection, which
still pass through approval, a new one is not added, and every other source
still syncs. `sync --check` exits `1` while a catalog is skipped. `dalo doctor`
reports `team_catalog_selector_unresolved` or `team_catalog_not_synced` as
warnings, so `doctor --check` keeps its exit code, and
`dalo status` lists the skipped catalog in `StatusReport.degraded_team_catalogs[]`
and under the items that need you, until a sync reconciles the declaration.
In `status` the entry is advisory and does not change `status --check`. A sync
records the skipped declarations in `team-catalog-failures.toml` only when it
commits, keyed by the complete declaration; a sync that fails later keeps the
previous record. Dalo reads that file only as a bounded regular file and never
replaces or removes an entry it cannot read as its own record; doctor reports
such an entry as `team_catalog_record_invalid`.

Sync reuses or replaces a catalog's managed checkout only when config and the
source lock record that checkout for the declaring team. Anything else at that
path, including another Git repository or a directory with a broken `.git`
link, stops sync with an error before any catalog checkout moves (tracking team
sources have already been refreshed at that point) and is never removed. An
empty directory is used for the clone. A failed or skipped catalog removes only
the checkout this sync cloned, while it is still that directory. A scoped
checkout is replaced only while its `HEAD` is the locked commit and it has no
local content. Removing a declaration removes only the catalog's checkout,
keeping anything else in `sources/<id>/`, and only while that checkout has a
real `.git` directory, its `HEAD` is the commit the source lock pinned, and it
has no local content; otherwise sync keeps it and prints a warning with its
path.
`team catalog add` rejects missing or non-Git local paths before writing the
manifest, warns for absolute paths because they are not portable to another
checkout, and defers remote access checks without filters to `sync`. Manifest-derived catalogs
are untrusted by default, so their newly selected skills remain pending until a
local approval matches. `source select`, `source priority`, `source remove`, and
pin advancement reject derived catalogs; edit and review `dalo.toml` instead.
Changing a catalog URL uses an explicit two-sync replacement: remove the
declaration and sync, then add the reviewed replacement URL and sync again.
Adding or changing `path` replaces a clean managed checkout after auditing the
new one. Local tracked changes, untracked files, and ignored files block the
replacement. Removing `path` requires removing the catalog declaration and
syncing, then adding it again without `path` and syncing a second time. A dry
run of sync cannot preview a scoped checkout that has not yet been acquired.

Real sync reports expose `manifest_catalogs[]` with `source_id`, `update_policy`,
`requested_ref`, `old_commit`, `commit`, and `upstream_checked`. Dry-run reports
only existing local pins and sets `upstream_checked = false`. A failed branch
fetch or validation aborts reconciliation and preserves previous catalog state.
To disable tracking, run `team catalog version <id> <exact-commit>` without
`--track`. Add `--track` with a branch to opt an existing catalog in.

## `dalo-project.toml`

Schema version: `schema_version = 1`, `schema_version = 2`, or
`schema_version = 3`.

The committed project declaration read by [`dalo install`](#dalo-install) and
edited by the `dalo project` commands. `init` writes schema version 1. Schema
version 2 adds the optional `approval` field. Schema version 3 adds an optional
source `path` for a repository-relative skill directory; Dalo versions without
schema version 3 support reject that declaration, so every teammate and
automation needs a supporting version before a project opts in.

```toml
schema_version = 3
approval = "declaration"
targets = ["claude", "codex"]

[[source]]
id = "team"
url = "https://github.com/example/team-skills.git"
commit = "0123456789abcdef0123456789abcdef01234567"
path = "skills"
skills = ["review", "documentation"]
```

Fields:

| Field | Meaning |
| --- | --- |
| `schema_version` | `1`, `2`, or `3`. Other values are rejected. |
| `approval` | Schema version 2 or 3 only. `"local"` (default) keeps per-store approvals in `.dalo/approvals.toml`. `"declaration"` approves every explicitly selected skill and its required closure for the project store; audits still block. Any other value, or the field in schema version 1, is rejected. |
| `targets` | Non-empty list of `claude`, `codex`, `opencode`, `hermes`, or `openclaw`, each with a distinct project folder. |
| `source[].id` | Source ID unique in the project; `local` is reserved. |
| `source[].url` | Git URL or a project-relative local repository path. Embedded credentials are rejected. |
| `source[].commit` | Full lowercase Git commit ID. Branches and tags are resolved by `project add` and `project update`, not stored. |
| `source[].path` | Schema version 3 only. Repository-relative directory that contains the source skills. `"."` and `"/"` explicitly select the repository root. If omitted, Dalo infers the shared parent of tracked `SKILL.md` files outside dot-folders. When set to a directory, skill paths in `skills` are relative to it; existing repository-relative paths remain accepted. |
| `source[].skills` | Non-empty explicit selectors: stable ID, catalog name, or skill path relative to `source[].path` when set. |

Unknown fields are rejected. `project add --path` records the scope and moves
the declaration to schema version 3. `project add` without `--path`,
`project update`, and `project remove` preserve the existing schema version,
the `approval` field, comments, and formatting.

In both approval modes, a project store delivers only the declared selectors
and their required closure. A plugin selection in a source's own `dalo.toml`
(`[selection]`) is ignored in project scope and projects nothing; any other
skill outside the declared closure is held back with an
`undeclared_project_skill` diagnostic. Source trust in a project store approves
skills only, never instruction packs, agents, tools, hooks, or generated
deliveries. See
[Project installations](projects.md#approval-modes) for the approval modes and
the migration path.

## `approvals.toml`

Schema version: `schema_version = 1`.

Example:

```toml
schema_version = 1

[[approvals]]
scope = "source"
value = "team"

[[approvals]]
scope = "skill"
value = "team:review-helper"

[[approvals]]
scope = "author"
value = "team:platform-team"
```

Approval scopes:

| Scope | Value | Matches |
| --- | --- | --- |
| `skill` | `<source-id>:<slot>` or `<source-id>:<stable-id>` | One skill from one source. Bare slot names and bare stable IDs do not match. |
| `agent` | `<source-id>:<name>@sha256:<package-hash>` (or `<source-id>:<stable-id>@sha256:<package-hash>`) | One exact canonical agent package from one source. A record bound to other content, or one written without `@sha256:`, keeps the agent pending until `dalo approve agent` records the current hash. |
| `tool` | `<source-id>:<plugin>#tool:<name>@sha256:<contract-hash>` | One exact plugin-local executable contract. Approval also requires its immutable staged closure. |
| `delivery` | `<source-id>:<slot>@id:<source-id>:<stable-id>@<commit>@sha256:<recipe-hash>` | One exact generated-delivery recipe at one source revision. Both recorded identities remain valid for revocation. |
| `hook` | `<source-id>:<plugin>#hook:<name>@sha256:<contract-hash>` | One exact plugin-local hook contract. The referenced tool must be independently ready. |
| `source` | `<source-id>` | Every skill from that source. |
| `author` | `<source-id>:<owner>` | Skills from that source whose `owners` frontmatter contains that owner. |
| `org` | `<source-id>:<owner>` | Same matching behavior as `author`; the scope is a policy label. |

Agent records keep schema version 1: the package hash lives inside `value`,
the same way `tool` and `hook` records carry their contract hash, so the file
stays readable by older 2.x releases. An older release does not recognize the
hash-bound value and keeps the agent pending, which fails closed. Records
written by Dalo 2.2.1 and earlier name only `<source-id>:<name>`; they no longer
activate an agent, and `dalo approve agent <source-id>:<name>` replaces them
after review.

Local skills and skills from `trusted = true` sources are approved automatically. Non-interactive commands can use existing approvals but never create new approvals. In a project whose `dalo-project.toml` sets `approval = "declaration"`, install marks the declared sources trusted and leaves this file unchanged; its records apply again after a switch back to `approval = "local"`.

Prefer `dalo approve` for all approval changes. The TOML format remains
documented for auditability and recovery, but does not need to be edited for
normal approval workflows.

## `lock.toml`

Schema version: `schema_version = 6`.

This file is Dalo's resolved user lock. `sync` rewrites source snapshots, active skills, pending approvals, unlinked skills, and target materialization summaries. Instruction commands preserve and update active instruction-pack entries.

Top-level fields:

| Field | Meaning |
| --- | --- |
| `sources[]` | Source ID, kind, path, optional subpath, and optional commit. |
| `active_skills[]` | Skills that should be linked into targets. |
| `pending_approval_skills[]` | Skills blocked by approval. |
| `unlinked_skills[]` | Managed skills not linked, with a reason such as shadowing. |
| `target_materializations[]` | Last sync operations by target path. |
| `active_instruction_packs[]` | Instruction packs rendered into instruction files. |
| `binaries[]` | Release binaries staged and exposed at the last sync, one per binary in state `ready`. Omitted when empty. |

Important record fields:

| Record | Fields |
| --- | --- |
| `LockedSource` | `id`, `kind`, `path`, optional `subpath`, optional `commit` |
| `LockedSkill` | `source_ref`, `slot_name`, optional `id`, `source_id`, `source_kind`, optional `delivery` provenance/recipe/derivation/output fingerprints, optional `reason` |
| `LockedTargetMaterialization` | `link_path`, optional `desired_path`, `kind`, `status`, optional `reason` |
| `LockedInstructionPack` | `pack_id`, `target`, optional `logical_targets[]`, `source_id`, optional `commit`, optional `version`, optional `rendered_block_hash` |
| `LockedBinary` | `source_ref`, `contract_hash`, `platform`, `digest`, `staged_path`, `exposed_path` |

`binaries[]` is additive, so the schema version stays at `6`. Dalo builds that
predate the field refuse a lock that contains it, as described in
[Downgrade](compatibility.md#downgrade); the list is written only when a binary
is `ready`, so a lock without staged release binaries is unchanged. Every real
`sync` rewrites the list, and so does `source remove` in the same commit.
`approve binary`, `approve revoke binary`, and `source unselect` change the
staged files at once, and the list catches up at the next `sync`.

## `state.toml`

Schema version: `schema_version = 2`. Dalo reads version 1 and migrates it
on the next state write. Older builds that only support version 1 reject
version 2.

This is internal state. Users normally inspect it through `target detect`, `status`, `sync`, and `resolve list`.

Top-level fields:

| Field | Meaning |
| --- | --- |
| `targets[]` | Logical target links with `id`, `path`, `canonical_path`, and `enabled`. Named instances record `instance_provider`. A built-in native target can also record `instance_config_root` for its hook configuration. |
| `materialization_dirs[]` | Canonical physical directories and the logical target IDs sharing each directory. |
| `owned_skills[]` | Symlinks Dalo owns: `target_id`, `slot_name`, `link_path`, `store_path`, plus additive delivery mode/provider/fingerprint/derivation provenance. |
| `protected_skills[]` | Unmanaged target slots kept by the user: `target_id`, `slot_name`. Legacy path-based entries migrate on read. |

Unknown fields in this internal state model are retained across reads and writes for downgrade safety after additive changes. Breaking changes still require a schema-version bump. User-authored configuration remains strict.

## `source-lock.toml`

Schema version: `schema_version = 3`.

This file stores catalog pins and inventory snapshots. It is written by catalog selection and read by drift checks. `sync` and `doctor` treat a directly-added catalog checkout whose HEAD differs from this pin as degraded: they preserve recorded owned links rather than resolving drifted content. Restore the checkout to its pinned commit, then use `dalo source refresh <id> --advance` only for a reviewed update.

Top-level fields:

| Field | Meaning |
| --- | --- |
| `catalogs[]` | One `CatalogLock` per pinned catalog source. |
| `catalogs[].source_id` | Catalog source ID. |
| `catalogs[].commit` | Pinned commit used for the inventory snapshot. |
| `catalogs[].selected[]` | Selected skill references. |
| `catalogs[].inventory[]` | Pinned catalog entries. |

Inventory entry fields:

| Field | Meaning |
| --- | --- |
| `id` | Optional stable skill ID from frontmatter. |
| `slot_name` | Install slot name. |
| `path` | Skill directory path relative to the catalog root. |
| `content_hash` | Hash over skill directory content, executable file bits, and symlink metadata. |
| `metadata_hash` | Hash over parsed skill metadata. |
| `requires[]` | Declared same-source dependencies. |

## `SKILL.md` Frontmatter

Dalo discovers a skill by finding a directory containing `SKILL.md`. If the file starts with YAML frontmatter fenced by `---` lines, Dalo reads these fields:

```markdown
---
id: review-helper
name: review-helper
description: Review pull requests for behavior regressions
owners:
  - platform-team
tags:
  - review
requires:
  - base-style
compatibility: "Rendered-page scans need agent-browser on PATH; everything else works without it."
metadata:
  dalo.requires-commands: "agent-browser"
binaries:
  impeccino:
    source: github-release
    repo: sebastian-software/impeccino
    tag: engine-v0.2.0
    availability: required
    assets:
      macos-arm64:
        asset: impeccino-darwin-arm64
        sha256: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
      linux-x64:
        asset: impeccino-linux-x64
        sha256: "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"
---

# Review Helper
```

| Field | Required | Meaning |
| --- | --- | --- |
| `id` | no | Stable skill identity. Use for catalog selections and source-qualified approvals. |
| `name` | no | Preferred slot name. Must be a safe slot name; otherwise Dalo falls back to the folder name and records an inventory warning. |
| `description` | no | Human-readable description shown in catalog inspection. |
| `owners[]` | no | Approval owner strings matched by `author` and `org` approvals. |
| `tags[]` | no | User metadata. |
| `requires[]` | no | Same-source or same-catalog dependencies. Required skills are expanded only when the closure is linkable and approved. |
| `compatibility` | no | Free-text environment requirements from the Agent Skills specification (at most 500 characters). Shown unchanged by `source inspect`, `status`, `sync`, `approve skill`, and `plugin review` so the person approving a skill sees what it needs from the machine. |
| `metadata` | no | String-to-string mapping, the specification's extension point. Dalo carries string-valued entries; non-string entries are ignored. |
| `binaries` | no | Verified release binaries the skill needs, keyed by id. Dalo validates each declaration, shows its state with `dalo binary list` and `dalo binary show`, and downloads, verifies, stages, and exposes the host asset only through `dalo approve binary`. |

**Binary declarations.** `binaries` maps each binary id to one declaration. The
id is the mapping key: lower kebab-case, unique (a duplicate key is a YAML
error), so the identity is `<source>:<skill>#binary:<id>`, where `<source>:<skill>`
is the skill's source reference. `binaries: {}` declares no binaries, and a value
that is not a mapping is invalid. Each declaration takes `source` (required,
exactly `github-release`); `repo` (required, `<owner>/<name>`: two segments of 1
to 100 characters from letters, digits, `.`, `_`, and `-`, neither starting with
`.`); `tag` (required, 1 to 128 characters from letters, digits, `.`, `_`, `/`,
and `-`, not starting with `-`, `.`, or `/`, not ending with `/`, and containing
neither `..` nor `//`); `availability` (optional, `required` or `optional`,
default `required`); and `assets` (required, a non-empty mapping keyed by
`macos-arm64`, `macos-x64`, `linux-arm64`, or `linux-x64`). Each asset requires
`asset` (1 to 255 characters from letters, digits, `.`, `_`, and `-`, not
starting with `.`, not containing `..`) and `sha256` (exactly 64 lowercase
hexadecimal characters). Unknown keys are invalid at every level. Dalo derives
each download URL as `https://github.com/<repo>/releases/download/<tag>/<asset>`.
The contract hash covers the id, source, repo, tag, availability, and each
asset's platform, file name, and digest, so a description edit does not change
it. The approval value is `<identity>@sha256:<contract-hash>`.

A declaration that breaks any rule drops its skill from the inventory and
reports one `invalid_binary_declaration` warning naming the binary id and rule,
so the skill does not activate. Dalo releases that predate this field ignore
`binaries` and activate the skill without the binary, so upgrade before relying
on a declaration. A YAML error inside `binaries` makes the whole
frontmatter malformed, as any other frontmatter error does.

Reading a declaration never touches the network. `dalo approve binary <identity>`
is the only command that downloads one. It fetches the host platform's asset
from `https://github.com/<repo>/releases/download/<tag>/<asset>`, verifies the
bytes against the pinned digest, stages them read-only under
`binaries/<sha256>/<id>`, links them at `<store>/bin/<id>`, and then records the
exact approval. Assets for other platforms are never fetched.
`dalo approve revoke binary <identity>` removes only the approval.

A skill launcher should look for the verified file first and fall back to its
own download on hosts without Dalo:

```sh
#!/bin/sh
candidate="${DALO_STORE:-$HOME/.dalo}/bin/impeccino"
if [ -x "$candidate" ]; then
  exec "$candidate" "$@"
fi
exec "$(dirname "$0")/impeccino-fallback" "$@"
```

The lookup contract is `${DALO_STORE:-$HOME/.dalo}/bin/<id>`. The path stays the
same when a digest changes, so launchers never need to know the digest.

If `name` is absent, the directory name is the slot name. Duplicate slot names within one source are warned and de-duplicated by resolver behavior.

Dalo reads one `metadata` key as a command requirement: `dalo.requires-commands`,
a space-separated list of command names such as `agent-browser` in the example
above. Each name must be 1 to 128 characters from `[A-Za-z0-9._+-]` and must not
start with `-` or `.`; other tokens are skipped, and repeated names count once.
Dalo checks each name with a file lookup on `PATH` and never runs it, so version
checks are out of scope. A missing command is a `doctor` warning
(`skill_command_missing`) and one line in the note after `sync` and `install`.
The skill's `compatibility` text is shown as the install hint. The check never
blocks a skill.

`SKILL.md` may reference another file inside the same source checkout, but a
metadata symlink whose resolved target escapes the checkout is skipped and
reported as `skipped_symlink`. This keeps skill identity and approval metadata
contained within the source being scanned.

## `PLUGIN.toml` Portable Plugins, Tools, and Hooks

For a worked walkthrough of authoring, selecting, reviewing, and approving a
package, see the [plugins guide](plugins.md); this section is the field-level
contract.

The `PLUGIN.toml` file format Dalo reads is stable within a major version. The
cross-implementation [Portable Agent Packages specification](spec/README.md)
built on it is an **experimental** draft, and so is any claim that another tool
interprets the same file identically. See
[Compatibility and stability](compatibility.md).

Plugins are exact `plugins/<name>/PLUGIN.toml` packages. The top-level schema is
closed: unknown fields are rejected. `schema_version = 1` and `[plugin]` with
`name` and `description` are required; `id`, `version`, `providers`,
`[[plugin.members]]`, `[[plugin.requires]]`, `[[tool]]`, and `[[hook]]` are
optional.

```toml
schema_version = 1
[plugin]
name = "review-suite"
description = "Review helpers"

[[plugin.members]]
ref = "skill:review"
requirement = "required"

[[tool]]
schema_version = 1
id = "inspect"
entry = "bin/inspect"
runtime = "executable"
argv = []
cwd = "tool_root"
availability = "required"

[[hook]]
schema_version = 1
id = "before-shell"
tool = "inspect"
subject = "tool_call"
phase = "before"
effect = "allow_deny"
requirement = "required"
timeout_ms = 2000
failure_policy = "fail_closed"
retry = "never"
error_visibility = "model_and_user"
blocking_scope = "matched_event"
```

### Plugin members and dependencies

Plugin members use `ref`, `requirement` (`required`, `optional`, or
`recommended`), and optional `fallback` with required `kind` and `skill`.
Members may reference skills, agents, or instructions; `recommended` is only
valid for instructions. A fallback is only valid for an agent member, has
`kind = "inline"`, names a skill in `skill`, and that skill must also be a
required member. Dependencies use `ref` to a plugin with `requirement`
`required` or `optional`.

### Tools

Tools require `schema_version`, `id`, `entry`, `runtime` (`executable`,
`python`, `node`), `argv`, `cwd` (`tool_root`), and `availability` (`required`
or `optional`). Optional fields are `runtime_version`, `platforms` (`macos`,
`linux`), `inputs`, `files`, `env`, and `capabilities` (`filesystem_read`,
`filesystem_write`, `subprocess`, or `network`). Tool inputs are closed `name`,
`type` (`string`, `path`, `integer`, `boolean`), and optional `required`
(default `true`) records. Paths must be plugin-root-relative and remain inside
the plugin-owned closure; Dalo stages and hashes that closure before approval.

### Hooks

Hooks are closed descriptors. They require `schema_version`, `id`, `tool`,
`subject`, `phase`, `effect`, `requirement`, `timeout_ms`, `failure_policy`,
`retry`, `error_visibility`, and `blocking_scope`; `matcher`, `bindings`, and
`fallback` are optional fields. `tool` references the same-plugin tool.
`subject` is `session`, `user_prompt`, `tool_call`, or `workflow`; `phase` is
`before`, `after`, `end`, or `completion_attempt`; `effect` is `observe`,
`add_context`, `allow_deny`, `rewrite_input`, `replace_output`, or
`continue_workflow`. `requirement` is
`required` or `optional`; `failure_policy` is `fail_open`, `fail_closed`, or
`report`; `retry` is only `never`; `error_visibility` is `user` or
`model_and_user`; and `blocking_scope` is only `matched_event`.

`matcher.tool_names` is an optional unique exact provider-tool-name list and is
valid only when `subject = "tool_call"`.
Bindings are closed `input`/`field` records and map a lower-snake tool input to
one admitted event field: `session.id`, `session.cwd`,
`session.permission_mode`, `actor.kind`, `actor.id`, `transcript.path`,
`session.end_reason`, `prompt.text`, `tool.call_id`, `tool.name`,
`workflow.already_continued`, or `workflow.last_message`. Required hooks have
no fallback; optional hooks use the fallback value `omit` explicitly as
`fallback = "omit"` when omitted
behavior is intended. The `subject`/`phase`/`effect` combination must have a
verified mapping in at least one supported provider. `fail_closed` is valid
only for a `before` pre-action enforcement effect (`allow_deny` or
`rewrite_input`) or `completion_attempt` plus `continue_workflow`; `observe`
and `replace_output` require `failure_policy = "report"`. A binding's `field`
must be available for the selected subject and phase. IDs are lower kebab-case, input names are lower
snake-case, `timeout_ms` is 100 through 120000, and each matcher or binding
list holds at most 256 entries. Hooks reference a same-plugin tool and are
independently approved; malformed, unknown, unsafe, or unsupported contracts
are blocked.

## `DELIVERY.toml` Provider Builds

Direct delivery remains the default: without a `DELIVERY.toml`, Dalo links the
discovered skill directory unchanged to every target.

A logical skill can instead select existing, provider-specific build artifacts
from the same pinned source checkout:

```toml
schema_version = 1
kind = "prebuilt"
universal_fallback = false

[providers]
codex = ".agents/skills/impeccable"
claude = ".claude/skills/impeccable"
opencode = ".opencode/skills/impeccable"
```

Provider paths are relative to the source checkout. Each artifact must be a
real directory inside that checkout, contain `SKILL.md`, and contain no
symlinks or special filesystem entries. Dalo fingerprints every artifact,
audits it, and links the matching artifact for each logical target. Artifact
directories referenced by a delivery manifest are not inventoried again as
independent logical skills. The provider ID `universal` is reserved for the
canonical artifact selected by `universal_fallback` and cannot be declared in
the `providers` table.

An omitted provider mapping blocks that target. Set `universal_fallback = true`
only when the logical skill directory is intentionally valid for every unmapped
provider. When multiple logical targets share one physical target directory,
their selected artifact must be identical; otherwise Dalo reports a conflict
instead of choosing one implicitly.

`sync`, `status`, and `doctor` expose delivery selections in JSON. Human-readable
`sync` and `status` output lists prebuilt selections and blocked mappings. The
user lock records the manifest, provider paths, and fingerprints; changing a
provider artifact therefore appears as `skill_delivery_changed` lock drift.
Audit reports use provider-qualified selectors such as
`dalo audit impeccable:impeccable@codex`, so findings, risk acceptance, and
persisted provenance stay bound to the exact provider artifact.

A generated delivery requires a stable skill frontmatter `id`, declares a
same-source plugin tool, and names the relative output directory expected for
each provider:

```toml
schema_version = 1
kind = "generated"
generator = "company:builder#tool:build"
output_input = "output_dir"

[providers]
codex = "codex/review"
claude = "claude/review"
```

The referenced tool must be required, declare `filesystem_write`, and expose
the named required `path` input in its argument contract. The delivery
manifest, plugin manifest, and every file in the tool closure must be tracked
by the same clean Git source commit. Dalo binds the recipe fingerprint to that
commit and the exact tool contract. Generated delivery schema v1 requires the
tool runtime to be `executable`; Python and Node runtime lookup is rejected so
sync never selects an interpreter from its ambient `PATH`. An executable script
must use an absolute shebang such as `#!/bin/sh`; `/usr/bin/env` shebangs are
rejected for the same reason. Generated execution also rejects a declared
`PATH` environment input and sets `PATH` to the empty string, so scripts must
not resolve subprocesses through the invoking user's environment.

Generator execution is fail-closed behind an operating-system sandbox inherited
by every descendant. The sandbox permits filesystem writes only below the one
delivery staging directory. Generators start in a new session without a
controlling terminal. The macOS Seatbelt profile allows file reads, process
execution and staging writes, and denies operations such as system service
lookup and network access. Linux requires a fully enforced Landlock ABI v4
domain and denies TCP connection and bind operations. If the required sandbox cannot be
fully enforced, Dalo does not run the generator.

This is not a general read-confinement boundary: a generator can read files its
OS user can read, including the native runtime files that executable tools
need. Linux Landlock controls do not cover UDP or UNIX-domain sockets
(including abstract sockets and `connect()` to existing pathname UNIX-domain
sockets such as a user D-Bus / systemd user session bus, `docker.sock`, or
`ssh-agent`), so on Linux the write and execution boundary does not hold
against UNIX-socket IPC to user service managers or daemons reachable by the
same OS user.
Treat a generated-delivery approval as permission to run the exact staged tool
closure within these stated write and network limits, not as permission for
arbitrary code or as proof that its inputs are confidential.
Generator execution uses a bounded timeout of 120 seconds by default, which can
be overridden with `DALO_GENERATOR_TIMEOUT_SECS`.

Generated delivery has two independent approvals:

```text
dalo approve delivery company:review
dalo approve tool company:builder#tool:build
```

The first approves only the exact revision-bound recipe; the second approves
the generator tool contract. A new source commit or changed recipe invalidates
the recipe approval. The approval key records both the current slot and the
required stable ID, so stale trust remains revocable after a rename, deletion,
or invalid recipe through either historical identity. Approval itself remains
inert. Once both exact approvals exist, a real `sync` invokes the immutable
staged tool closure with an empty environment except for explicitly declared
variables. Dalo passes a newly created staging directory as the declared output
input, enforces a bounded runtime and output tree, rejects undeclared paths,
symlinks, multiply linked or special files, oversized output, and
source-checkout changes. Surviving members of the generator process group are
terminated before Dalo copies the validated output into a fresh-inode snapshot.
Dalo audits that snapshot, promotes it, and verifies and audits the immutable
cache path again before it can reach materialization. The source commit and
cleanliness are rechecked after that final cache verification, immediately
before materialized state is persisted, and again immediately before the user
lock commit. Source drift during generation therefore rolls back activation and
prevents provenance from being committed. Blocking findings or a failed
generator leave the last known-good target link unchanged.

Successful output is made read-only and atomically promoted below
`generated/sha256/<derivation-hash>`. The derivation identity binds the logical
skill, source commit, recipe, and exact tool contract; subsequent syncs verify
and reuse that cache instead of executing again. Only after verification does
the normal transactional materializer link provider outputs. Dry-run, JSON,
`status`, and `doctor` expose `miss`, `generated`, or `hit` cache state,
derivation identity, selected output fingerprint, and any blocking remediation.

## `AGENT.md` Canonical Packages

An agent package is an `agents/<name>/AGENT.md` directory. `AGENT.md` starts
with YAML frontmatter and then contains the portable Markdown prompt. Required
fields are `schema_version: 1`, `name`, and `description`; `model.profile`,
`targets`, and `skills` express portable intent and requirements.

```markdown
---
schema_version: 1
name: reviewer
description: Reviews pull requests for behavior regressions
model:
  profile: balanced
targets: [claude, codex]
skills: [review-helper]
---

Review behavior before style nits.
```

`targets` may omit providers (all compatible providers) or name `claude` and
`codex`; `skills` lists required skill references. Optional `id`, `owners`,
`tags`, `tools`, `filesystem`, `network`, and `providers` metadata add identity,
boundaries, and provider overlays. Packages are bounded to 256 entries, 16
directory levels, and 16 MiB total; `AGENT.md` itself is limited to 1 MiB.
Symlinks and unsupported special files are rejected.

## Instruction Packs

Instruction packs are Markdown files in `local/instructions/<id>.md` or
`<source>/instructions/<id>.md`. Dalo discovers both locations. Bare IDs select
local packs; source packs use an explicit source-qualified reference such as
`company:engineering-defaults`. Pack IDs use the same safe token rule as source
IDs: letters, digits, `.`, `_`, and `-`, excluding `.` and `..`.

Local managed-block markers retain their existing bare pack ID. Source-backed
markers use the full source-qualified reference, allowing same-named packs from
different sources to coexist in one instruction file. Source-backed lock entries
bind the activation to the exact clean Git commit. If that checkout advances,
normal `dalo sync` refreshes only packs already present in the user lock and
updates their commit and version provenance. Newly discovered packs remain
inactive. Refresh requires the source to remain trusted or source-approved and
the existing managed block to match the previously rendered immutable commit.
Revoked approval, dirty or missing sources, missing Git history, untracked pack
files, malformed markers, and externally edited managed blocks fail closed with
an actionable error instead of overwriting the target. Tracking team sources
advance through normal sync; catalog sources retain their explicit pinned
advancement workflow.

Dalo reads an optional `version:` entry from the first five lines and optional
`topics:` or `tags:` metadata from the first eight lines:

```markdown
version: 1.0.0
topics: review, formatting

# Team Style

Use concise review comments.
```

`tags:` can be used instead of `topics:`. Topics are comma-separated and are used for advisory overlap warnings when multiple active packs share topics.

Managed blocks use these markers:

```markdown
<!-- dalo:start team-style -->
...
<!-- dalo:end team-style -->
```

Dalo only rewrites bytes inside the pack's own managed block. Content outside managed blocks is preserved.
Each marker must sit alone on its own line, and a block must hold no other
Dalo marker text. Otherwise its boundaries are ambiguous: Dalo reports the
block as `malformed` and refuses to rewrite or remove it, so a damaged end
marker followed by text that quotes a marker can never pull that text into
the block.

## `dalo install`

Restore the current project from its `dalo-project.toml`:

```sh
dalo install
dalo --project ../service install
dalo --dry-run --json install
```

`install` works only in project scope. It creates the project's `.dalo/` store
when it is missing, clones the declared sources at their exact commits, and
links approved skills into the project folders of the declared targets. It then
reports like `dalo sync --check`: pending approvals, unaccepted blocking audit
findings, dirty checkouts, and unmanaged same-name entries make it exit
non-zero instead of being overridden. Rerun it after approving skills or after
pulling a changed declaration; repeated runs keep the declared pins even when
upstream has advanced. JSON output is the `SyncReport` shape.

The declaration's [`approval`](#dalo-projecttoml) mode decides who approves the
selected skills. With `approval = "declaration"`, install approves the explicit
selection and its required closure without local approval records, so a fresh
clone or worktree installs without pending approvals; audits still block.
Install reconciles each declared source's `trusted` flag from that mode on
every run, and it never creates approval records. Human output names the mode
on stderr, for example `approvals: declaration (dalo-project.toml)`.

`--dry-run` validates and previews the declaration without fetching, creating
a store, auditing, or linking. Its JSON object contains `scope`, `project`,
`store`, `dry_run`, `approval` (`local` or `declaration`), `sources`,
`targets`, `removals`, and `note`. The removal preview applies the declared
approval mode, so `removals.deactivated_skills` includes skills that a switch
to `local` returns to pending.

Outside a project, `install` fails with exit `1` and names
`dalo --project . init`, which writes the declaration. `--global` and `--store`
select a non-project store and therefore fail the same way. See
[Project installations](projects.md) for scope discovery, the definition
format, and the review flow.

## `dalo project add`

Resolve one repository and explicit skill selection into the discovered or
explicit project's `dalo-project.toml`:

```sh
dalo project add company https://github.com/acme/skills.git --ref main --skill review
dalo project add company https://github.com/acme/skills.git --ref main \
  --skill review --expect-commit <previewed-commit> --apply
dalo install
```

The default is a read-only preview. It fetches to a temporary directory, resolves
the requested ref to an exact commit, lists the selected skills and target
folders, and prints the TOML entry and apply command. `--apply` writes only the
declaration; installation and approval remain separate (local approvals, or
the declaration itself with `approval = "declaration"`). Applying a
branch or tag requires `--expect-commit` to match the commit shown in the
preview. A full commit ID can be applied directly. Repeat required `--skill`
options to select multiple catalog entries. Local repositories must be inside
the project to keep their relative paths portable. JSON reports include
`project`, `source_id`, `url`, `requested_ref`, `commit`, `skills`, `targets`,
`declaration_change`, `applied`, `dry_run`, and `next_command`.

With `--path skills`, `--skill react-best-practices` writes
`skills = ["react-best-practices"]`. A nested skill path such as
`--skill guides/review` is resolved below `skills/`.

See [Project installations](projects.md#add-a-source-from-the-project) for the
review and restore workflow.

## `dalo project update`

Review a new pin for an existing project source. The default previews the old
and candidate commit, selected inventory changes, dependencies, audits, and
project targets without writing files:

```sh
dalo project update company --ref main
dalo project update company --ref main --expect-commit <previewed-commit> --apply
dalo install
```

Applying a branch or tag requires `--expect-commit` to match the preview. A
full commit ID can be applied directly. Without `--skill`, Dalo preserves the
current explicit selection by stable ID or path. Repeat `--skill` to replace
the selection. An implicitly selected skill removed upstream blocks apply; an
explicit replacement selection is required. A candidate with a blocking audit
finding is reported and cannot be applied. `--apply` changes only the
declaration's `commit` and `skills` values; install stages the new checkout and
uses the ordinary approval and transactional delivery flow. With
`approval = "declaration"`, the reviewed update approves the changed content.

Installing a changed pin checks every existing per-skill approval for that
source, including dependencies and deselected skills. Changed or removed
content loses its approval; unchanged content keeps it. Selecting a skill again
does not revive approval for content changed by an earlier pin update.

The JSON `ProjectUpdateReport` contains `project`, `source_id`, `url`,
`requested_ref`, `previous_commit`, `commit`, `selection_before`,
`selection_after`, `outcomes`, `dependency_changes`, `skills`, `audits`,
`targets`, `blocking_reasons`, `declaration_change`, `applied`, `dry_run`, and
`next_command`.

## `dalo project remove`

Preview removing a source or exact selectors from `dalo-project.toml`:

```sh
dalo project remove company --skill review
dalo project remove company --skill review --apply
dalo project remove company --apply
dalo install
```

Repeat `--skill` to remove multiple explicit selectors. Omit it to remove the
whole source; removing the last selector has the same effect. Required skills
remain active while another selected skill needs them. `--apply` writes only
the declaration; `--dry-run` suppresses that write. Neither preview nor apply
fetches sources or modifies delivery. Run install to reconcile the change,
including declaration removals pulled from Git.

Installation unregisters absent sources and their pins, revokes their
source-scoped approvals, and removes only verified owned target links. Cached
checkouts, local edits, foreign symlinks, and unmanaged directories are retained.
Deselection alone keeps unchanged approvals. Dirty sources still declared in the
project and unsafe store paths remain blocking. Removal never deletes caches;
preserve local work before any manual cleanup. Retry interrupted or failed
installation with `dalo install`.

The JSON `ProjectRemoveReport` contains `project`, `source_id`,
`selection_before`, `selection_after`, `declaration_change`, `effects`,
`applied`, `dry_run`, and `next_command`. `effects` contains
`retained_checkouts[]` (`source_id`, `path`, `dirty`), `deactivated_skills[]`,
`approvals_to_revoke`, `link_operations[]` (the ordinary materialization operation
shape), and `delivery_preview_complete`. Effects use local installed pins;
missing or changed declared pins make the preview incomplete. Project install
dry-run JSON exposes the same effects as `removals`.

See [Project removal](projects.md#remove-project-sources-or-skills) for dependency,
cache, and recovery behavior.

## `dalo migrate skills-sh`

Preview a project migration from a version 1 `skills-lock.json`. `--apply` writes a
verified `dalo-project.toml` and backs up the former installation; `--dry-run`
suppresses applying. Verification may fetch Git repositories. It never imports
approvals or guesses a Git commit from a foreign content hash.

Use `--project <directory>` for an exact root, or let Dalo discover the nearest
lock within the Git boundary. Global/store overrides are rejected. `--json`
reports `project`, `applied`, `ready`, `targets`, `skills` (each with `name`,
`commit`, `paths`, and `blocked`), and `backup`. Blocked entries return a nonzero
exit code with the report on stdout and the error on stderr.

See [Project migration](projects.md#migrate-a-skillssh-project) for supported
sources, scope, backups, recovery, and the required local approval steps.


## `dalo promote`

Create a review-first contribution from one local skill to an explicitly selected
GitHub.com team repository:

```sh
dalo --dry-run promote review-helper --to company
dalo promote review-helper --to company
# If you cannot push to the team repository:
dalo promote review-helper --to community --fork
# Explicitly promote changes to this skill from the team's working tree:
dalo promote review-helper --to company --from-dirty
```

`<skill>` is a unique slot name or stable skill ID in the built-in local source.
`--to` names a directly configured Dalo team repository. The destination is
`skills/<slot-name>` at the repository root. Existing destinations block local
source additions. `--from-dirty` can update the selected existing team skill (or
add it if the directory is new), but only when the checkout's base commit matches
the current PR base and no unrelated files are changed. Target changes outside
the selected skill, non-GitHub forges, manifest-managed
sources, pinned targets, target subpaths, and skills with nested Git metadata,
symlinks, or special files are blocked.

The dry-run scans and statically audits local content without network access or
persistent writes. An unaccepted blocking finding prevents promotion. Review and
accept a specific audited snapshot with `dalo audit <source:skill> --accept-risk
<reason>` before retrying if that is your decision. A real `promote` requires an
authenticated GitHub CLI (`gh`), a Git commit identity, and network access. Dalo
uses a temporary clone, adds only the selected skill, commits it on a fresh
`dalo/promote-*` branch, pushes that branch, and opens a PR against the target's
configured/default branch. It never commits or pushes to the default branch.
With `--fork`, Dalo explicitly creates or uses a fork owned by the authenticated
GitHub user and uses it as the PR head. It does not create a fork implicitly.

The PR body includes the source commit, content fingerprint, and deterministic
audit status. Dalo leaves the existing managed checkout and local skill intact;
`--from-dirty` replaces only the selected skill in the temporary PR branch.
If the branch push succeeds but PR creation fails, the branch remains on the
selected repository for recovery; the error reports its name. JSON returns a
`PromoteReport` with the selected source, destination, audit summary, branch, and
PR URL when created.
