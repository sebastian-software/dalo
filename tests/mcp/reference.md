# dalo-mcp reference

This is the reference for dalo-mcp: the store, the definition format, the secret rules, sources,
selections, resolution, override validation, sync with the Codex and Claude Code adapters, the
write state, exit and error codes, and the JSON documents. It also covers the discovery of every
harness scope, the inventory, the redacted view, display hashes, adoption, status, doctor and
uninstall, the Git sources with pinning, refresh, approval, the launcher audit and trust, and the
delivery of the bundled agent skill (`assistant`). The skill builds on the JSON documents: it shows
the source, the command or URL and the audit findings before every `approve`.

## Configuration-root targets

Targets identify independent client configuration roots, not Codex named profiles
inside a file. Sources, definitions and content-bound approvals remain store-wide;
selections, owned/pending records, drift and recovery belong to each target.
Credentials and sessions are never copied into the store.

| Command | Behavior |
|---|---|
| `dalo mcp target add work --harness codex --config-dir /absolute/codex-work` | Register a fixed root with no selected servers or ownership; creates no client directory. |
| `dalo mcp target list` | List named and compatibility targets. |
| `dalo mcp target show work` | Inspect the resolved file, the selections and the record counts: `records` counts the entry records, `rule_records` the Claude Code permission-rule records (owned or pending). |
| `dalo mcp target set-path work --config-dir /absolute/new-root --relocate` | Change a named root explicitly; old files remain reserved while owned/pending records refer to them. |
| `dalo mcp target remove work` | Remove an empty named registration; refuses selections or owned/pending records. |

Repeat `--target <id>` or use `--all-targets` on select, unselect, resolve,
inventory, adopt, sync, status, doctor, next, unmanage and uninstall. With no
target flags, commands retain compatibility behavior: `default-claude` and
`default-codex` follow the existing environment rules, including Claude's legacy
file precedence and unset/empty distinction. Named targets pin their roots;
ambient profile variables never redirect them. `--harness` narrows an explicit
target set; an unknown ID or incompatible filter refuses before writes. Sources,
approval commands and assistant distribution remain store-wide and reject target
filters.

An explicit-target result retains JSON envelope schema 1 and groups results under
`data.targets`. Every group has `target`, `harness`, `file`, `data` and `error`.
Errors remain associated with the target even when healthy targets complete. The
existing severity order determines aggregate failure. Store corruption and store
persistence failures stop further mutation; there is no cross-target transaction.

Adoption can qualify an origin as `work@codex:user:github` with matching
`--expect work@codex:user:github=<display_hash>`, together with `--target work`.
Repeat `--target` or use `--all-targets` to adopt origins jointly, including
same-named entries in several roots of one harness. Qualify each ambiguous origin,
expectation and preferred origin, for example `--from work@codex:user`. Legacy
harness-only references remain usable only when they identify exactly one selected
target. An expectation must match an origin in that target; neither a hash from
another target nor an ambiguous legacy expectation authorizes adoption.

All origins, shared candidates, selections and expectations are preflighted before
any definition, selection, state or client write. Same-named origins produce one
shared definition; conflicting content requires an unambiguous `--from`. Existing
local definitions are never overwritten, and existing shared-definition and
conflicting-selection refusals still apply. Only targets with requested origins
gain selections or ownership; other selections and records remain unchanged.
Apply-time I/O failures after successful preflight retain the existing partial-write
and recovery behavior; joint adoption is not a cross-target transaction.
Named-target display hashes bind both target ID and resolved origin root/file.
Definition approval hashes are unchanged and remain reusable.

Registering a target upgrades config/state to schema 2. Config selections name
target IDs; state records retain harness, scope, name, file, hashes, pending
operations, provenance and vanish history and add `target`. Strict readers accept
v1/v1, v2/v1, v1/v2, v2/v2 and absent state when every reference maps uniquely to
the registry; v1 records map only to compatibility targets. Read-only commands
and dry runs never persist normalization. Locked mutations finish required
conversion before client writes. Each file is atomically replaced; interrupted
mixed pairs can resume without losing other targets' records or selections.
Approval, source-lock and JSON-envelope versions remain independent.

Duplicate actual file destinations are refused across the full registry, including
environment-based roots and old owned/pending destinations. Checks cover missing
paths through existing ancestors, symlinks and existing-file identity on Unix.
They run again before writes, but the store lock does not exclude external client
races. Explicit unmanage can release ownership even when destinations collide.
Client destinations inside the shared store or aliasing its managed files are
refused, so a client write cannot corrupt store metadata or place profile data
under a directory that store purge owns.
Root relocation uses the existing `sync --relocate` safeguards and never cleans
old client roots.

Uninstall/unmanage entries and clear remaining selections before removing a
registration. Unmanage leaves client entries intact; uninstall retains its
ownership/drift checks. Neither target removal nor scoped uninstall deletes a
profile directory or another target's skill receipt. Target-filtered purge is
refused. Store-wide purge is blocked while named targets retain selections or
ownership; first run the explicit all-target uninstall/release workflow.

Target validation uses `target-invalid` (exit 3) with a stable reason in the hint,
including `target-unknown`, `target-filter-incompatible`, `target-not-empty`,
`target-destination-collision`, `target-reference-unknown`, and
`target-adoption-origin-mismatch`.

Claude Code permission rules (ADR 0009): before any write, `sync` checks the user
`settings.json` of a Claude Code target that receives or holds permission-rule records
(a server in scope has a `tool_policy` that reaches Claude Code, or the target holds
rule records of a server in scope), resolved one hop as the writer resolves it. It
must not lie in the store or alias a store file (`target-store-overlap`), and in a
target-aware store no other Claude Code target may resolve to the same file and no
other target may hold rule records for it (`target-destination-collision`). The
refusal is the error of that target's run; nothing is written. Targets that neither
receive nor hold rule records are not checked, so setups that have not opted in are
not affected.

## Commands

| Command | Kind | Description |
|---|---|---|
| `dalo mcp init` | mutating | Create the store, or complete a partial one. Idempotent. |
| `dalo mcp source add <path> --id <id> --priority <n>` | mutating | Register a local directory as a source. |
| `dalo mcp source add-git <url> [--id <id>] [--ref <ref>] [--commit <sha>] [--priority <n>] [--trusted]` | mutating | Clone a Git repository into the store, pin a commit and snapshot its definitions (see [Git sources](#git-sources)). |
| `dalo mcp source refresh <id> [--allow-rewrite]` | mutating | Fetch a Git source's ref, show the change set and move the pin (see [Refresh](#refresh)). |
| `dalo mcp source trust <id> --on\|--off` | mutating | Mark a Git source trusted or untrusted (see [Approval](#approval)). |
| `dalo mcp source list` | read-only | List all sources, including the built-in `local` source. |
| `dalo mcp source remove <id>` | mutating | Unregister a source; a Git source's clone, snapshot and pin are deleted. Repeating it finishes a Git source removal that failed after the source was unregistered. |
| `dalo mcp select <server> [--harness claude\|codex]...` | mutating | Select a server for harnesses. |
| `dalo mcp select --all-from <source>` | mutating | Select every server a source offers that is not selected yet, for all harnesses. |
| `dalo mcp approve <server> [--source <id>] --expect <definition_hash>` | mutating | Approve a definition from a Git source (see [Approval](#approval)). |
| `dalo mcp approve --all-from <source> --expect <commit>` | mutating | Approve every clean server of a trusted Git source. |
| `dalo mcp accept-risk <server> --reason <text> --expect <definition_hash>` | mutating | Accept the audit findings of a Git-source definition; does not approve it. |
| `dalo mcp revoke <server> [--source <id>]` | mutating | Revoke a server's approvals; the next sync removes ordinary managed entries, but preserves and disables Codex local-policy entries with a persistent reactivation block. |
| `dalo mcp unselect <server>` | mutating | Remove a selection. |
| `dalo mcp resolve` | read-only | Resolve every selection against the sources. |
| `dalo mcp inventory [--harness claude\|codex]...` | read-only | List every entry of every harness scope dalo-mcp can read, classified, with duplicates and conflicts (see [Inventory](#inventory)). |
| `dalo mcp adopt <harness>:<scope>:<name>... [flags]` | read-only; mutating with `--apply` | Take existing harness entries over as definitions of the `local` source, preview first (see [Adoption](#adoption)). |
| `dalo mcp sync [--harness claude\|codex]... [--take-over <server>]... [--relocate]` | mutating | Write the selected servers into the harnesses (see [Sync](#sync)). |
| `dalo mcp unmanage <server> [--harness claude\|codex]...` | mutating | Stop managing a server's harness entries (see [Unmanage](#unmanage)). |
| `dalo mcp status [--auth] [--harness claude\|codex]... [<server>...]` | read-only | Show the desired, recorded and actual state, the next sync operation, missing variables and, with `--auth`, the login state (see [Status](#status)). |
| `dalo mcp doctor [--auth]` | read-only | Check the store, the harnesses and the managed entries; exit 1 on an `error` check (see [Doctor](#doctor)). |
| `dalo mcp next` | read-only | Recommend one next step from the current state, with the command to run when one fits (see [Next](#next)). |
| `dalo mcp uninstall [--apply] [--purge [--follow-store-link] [--include-local-repo]]` | read-only; mutating with `--apply` | Remove the entries dalo-mcp created, release adopted ones, and optionally delete the store (see [Uninstall](#uninstall)). |
| `dalo mcp assistant install` | mutating (skill folders only) | Write the bundled skill where no dalo-mcp skill exists, or update dalo-mcp's own, unmodified folder; never while `dalo` is on `PATH` (see [Assistant](#assistant)). |
| `dalo mcp assistant status` | read-only | Show the state of every skill folder and of Dalo. |
| `dalo mcp assistant uninstall` | mutating (skill folders only) | Remove dalo-mcp's own, unmodified skill folders. |

Global options, accepted before or after the command:

- `--store <path>`: the store directory (see [Store location](#store-location)).
- `--json`: print exactly one JSON document on stdout (see [JSON documents](#json-documents)).
- `--dry-run`: show what a mutating command would do. A dry run takes no lock and creates, changes
  or deletes no file or directory, `.lock` included. On a read-only command, `--dry-run` has no
  effect and prints a warning on stderr; stdout stays valid JSON.

Mutating commands take the store lock, then read `config.toml`, then write. The `assistant`
commands are the exception: they never read or write the store (and ignore `--store`), and take no
lock. A mutating command on
an uninitialized store fails before it tries to lock. Every mutating command (not a dry run)
creates a missing `.hash-key` under the lock (see [Display hashes](#display-hashes)). Read-only
commands take no lock, create nothing, and succeed while another process holds it.

## Store

### Store location

The store path comes from the first of these that is set:

1. the `--store` flag;
2. the `DALO_MCP_STORE` environment variable (an empty value counts as unset);
3. `$HOME/.dalo/mcp`.

A leading `~` (alone or followed by `/`) is expanded with `HOME` in the first two; `~user` is not
expanded. Relative paths are resolved against the current directory. dalo-mcp reads `HOME` directly
and does not fall back to the password database. If `HOME` is unset or empty and is needed, the
command fails with `home-unset` (exit 4).

### Layout

```text
<store>/
├── config.toml        schema version, user sources, selections
├── state.toml         write state of `sync` (created on first write)
├── .hash-key          key of the display hashes (created by `init` or any mutating command)
├── .lock              advisory lock file
├── lock.toml          pinned commits of the Git sources (created by `source add-git`)
├── approvals.toml     approvals, revoked markers and accepted risks
├── sources/           one directory per Git source (created by `source add-git`)
│   └── <id>/
│       ├── repo/      clone without a checkout; `refs/dalo-mcp/pin` keeps the pin reachable
│       └── snapshot/  `servers/` of the pinned commit and the stamp file `commit`
└── local/             root of the built-in local source
    └── servers/       definitions of the built-in local source
```

Directories are created with mode `0700`, files with mode `0600`. `sync` creates `state.toml` on
its first write; `source add-git` creates `lock.toml` and `sources/`, and the approval commands
create `approvals.toml`. Every persisted file carries
`schema_version = 1`; another version fails with `schema-unsupported` (exit 3). `uninstall --apply --purge` deletes exactly
these entries (see [Uninstall](#uninstall)).

`init`:

- creates the missing parts of the layout and reports each created path, in creation order;
- is idempotent: on a complete store it creates nothing and succeeds;
- creates `.hash-key` with a fresh random key when it is missing, and never replaces an existing
  one (a corrupt one fails with `hash-key-corrupt`, exit 3);
- completes a partial store: a directory that holds only known store entries (`config.toml`,
  `local`, `.lock`, `state.toml`, `.hash-key`, `lock.toml`, `approvals.toml`, `sources`);
- refuses a non-empty directory that is not a store with `foreign-directory` (exit 1);
- never rewrites an existing `config.toml`; a corrupt one fails with exit 3;
- follows a store root that is a symlink to a directory, as every other command does, so a
  dotfile-managed `~/.dalo/mcp` works; a dangling symlink or a link to a non-directory fails with
  `store-path-invalid` (exit 1);
- warns on stderr when an existing store root is accessible by group or others (mode looser than
  `0700`) and leaves its mode unchanged;
- with `--dry-run`, reports what it would create and creates nothing, not even on a missing store.

A store directory without `config.toml` is *not initialized*: every command except `init` fails
with `store-not-initialized` (exit 1).

### `config.toml`

```toml
schema_version = 1

[[sources]]
id = "team"
kind = "directory"
path = "/home/me/team-mcp"
priority = 10

[[sources]]
id = "personal"
kind = "git"
url = "git@github.com:me/mcp.git"
ref = "main"
priority = 11
trusted = true

[[selections]]
server = "github"
harnesses = ["all"]

[[selections]]
server = "linear"
harnesses = ["claude", "codex"]
```

- `sources`: user sources with `id` (name rule, not `local`), `kind` and `priority` (an integer of
  at least 1). A `directory` source has a `path` (absolute and canonical); a `git` source has
  `url`, `ref` and `trusted` (a boolean, default `false`) and no `path`: its location is derived as
  `<store>/sources/<id>`, and its pinned commit lives in `lock.toml`. Ids, directory paths and
  priorities are unique.
- `selections`: `server` (name rule, unique) and `harnesses`, either `["all"]` or a non-empty,
  duplicate-free list of `claude` and `codex`. The scope is always `user`.
- dalo-mcp writes the file atomically and in canonical form: sources sorted by id, selections sorted
  by server.
- Any deviation (syntax, unknown keys, wrong types, invalid or duplicate values) makes the file
  corrupt: `config-corrupt` (exit 3), reported by line, column, field path and rule code. dalo-mcp
  never rewrites a corrupt file; fix it by hand.

### Built-in local source

The built-in source has the id `local`, the root `<store>/local` and priority 0. It is implicit:
it is not persisted in `config.toml`, and its path is always derived from the active store. It
cannot be added, removed or re-prioritized (`source-id-reserved`).

### Locking and atomic writes

- The lock is an advisory `flock`-style lock on `<store>/.lock`, taken with `File::try_lock`. A
  held lock is retried after 0, 25, 50, 100, 200, 400 and 800 ms (about 1.6 seconds in total),
  then the command fails with `store-locked` (exit 3). On Unix, `.lock` is opened with
  `O_NOFOLLOW`: a `.lock` symlink is refused with `io-error` (exit 4) instead of being followed.
- Every write goes to a temporary file in the same directory (mode `0600`), is flushed and synced,
  is persisted over the target with a rename, and is followed by an fsync of the parent
  directory. An interrupted write leaves the old file intact. If only the final fsync of the
  parent directory fails, the new content is already in place: the command succeeds and prints a
  warning on stderr that the change may not survive a crash.
- A rename-based replace creates a new file: it keeps the permission bits dalo-mcp sets, but not the
  owner, group, extended attributes or ACLs of the file it replaces. When an existing harness file
  is owned by another user or group than the dalo-mcp process, the write still succeeds and prints a
  `warning:` line that the owner and group changed.

## Definition format

A source root contains `servers/<name>.toml`, one server per file.

### Normative examples

```toml
name = "github"
description = "GitHub tools"
[transport]
type = "stdio"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github@1.2.3"]
[env]
GITHUB_TOKEN = { forward = true }
LOG_LEVEL = { value = "info" }
[harness.codex]
cwd = "/srv/github"
```

```toml
name = "linear"
[transport]
type = "http"
url = "https://mcp.linear.app/mcp"
[auth]
type = "oauth"
client_id = "dalo-mcp-linear"
scopes = ["read"]
client_secret_env = "LINEAR_CLIENT_SECRET"
```

### Fields

| Field | Required | Description |
|---|---|---|
| `name` | yes | The neutral name. Must equal the file stem. |
| `description` | no | Human-readable description. |
| `transport.type` | yes | `stdio` or `http`. |
| `transport.command` | stdio | A bare program name or an absolute path. |
| `transport.args` | no | Array of strings. |
| `transport.url` | http | The server URL. |
| `transport.allow_insecure_http` | no | Typed boolean for `http` only; defaults to `false`. With `true`, permits non-loopback cleartext HTTP to any host and emits the `insecure-http` audit warning. |
| `env` | no | stdio only. Table of variable name to `{ forward = true }` or `{ value = "..." }`. |
| `auth` | no | http only. The auth method. |
| `harness.codex`, `harness.claude` | no | Per-harness override tables; each is checked against its adapter's allow-list (see [Override validation](#override-validation)). |
| `tool_policy` | no | The neutral per-tool permission policy (see [Neutral tool policy](#neutral-tool-policy)). |

The `auth` forms:

- `type = "oauth"` with optional `client_id`, `scopes` (array of strings) and `client_secret_env`
  (a variable name; requires `client_id`). Tokens never leave the harness.
- `type = "bearer_env"` with `var`, and optionally `oauth_supported = true`.
- `type = "header_env"` with `header` and `var`.
- `type = "none"`.

### Defaults

When omitted:

- `args` is `[]` and `env` is `{}`;
- `auth` is `{ type = "oauth" }`;
- `transport.allow_insecure_http` is `false`;
- `scopes` is `[]`;
- `oauth_supported` is `false`;
- empty override tables are dropped.

Writing one of these defaults explicitly is equivalent to omitting it; both hashes stay the same.

### Field rules

- `env` is valid only for `stdio`; `auth` and its fields only for `http` (`transport-mismatch`).
- Unknown keys in any core table are an error, reported with the field path (`unknown-key`).
  Only `harness.codex` and `harness.claude` are opaque; any other key under `harness` is unknown.
- The stdio working directory exists only as `harness.codex.cwd`, because Claude Code has no
  equivalent.
- Variable names (env keys, `var`, `client_secret_env`) match `^[A-Za-z_][A-Za-z0-9_]*$`
  (`variable-name`). Header names are RFC 9110 tokens (`header-name`).
- `client_secret_env` requires `client_id` (`client-secret-without-client-id`).
- `command` must be non-empty and either a bare program name or an absolute path; `~` and relative
  paths are rejected (`command-rule`).
- An env entry is exactly one of `{ forward = true }` and `{ value = "<string>" }`
  (`invalid-env-entry`). Renamed forwards are not modelled.
- Floats are allowed only in override tables; NaN and infinity are rejected (`non-finite-float`).

### Neutral tool policy

`[tool_policy]` is an optional, opt-in section that sets one permission per tool for every harness
the server is synced to. `sync` applies it: Codex receives the tool approval keys below, and Claude
Code the owned `permissions.allow` / `ask` / `deny` rules of the target's user `settings.json` (see
[`permission_rule_changes`](#permission_rule_changes)).

```toml
[tool_policy]
limit_to = ["codex", "claude"]   # optional; default: every harness the server is synced to
[tool_policy.tools]
read_file = "allow"
write_file = "ask"
delete_repo = "deny"
```

- `limit_to` is an optional array of `codex` and `claude`. It must not be empty and must not repeat
  an entry. Without it, the policy reaches every harness the server is synced to.
- `tools` is a required, non-empty table of exact tool names. A value is `allow`, `ask` or `deny`.
  An empty section is not an opt-in and is invalid.
- "The policy reaches Claude Code" means that `limit_to` is absent or contains `claude`. This is
  decided when the definition is validated, never by the current selection or targets.
- Tool names follow the same rule as `harness.codex.tools`: 1–128 characters from `[A-Za-z0-9_.-]`,
  and no secret shape. When the policy reaches Claude Code, the full name `mcp__<server>__<tool>`
  must also have at most 128 characters, a name with `.` is not allowed for `allow` (Claude Code
  turns `.` into `_`), and no two names may map to one Claude Code rule. A dotted `deny` or `ask` is
  accepted. The remedy for a dotted `allow` is `limit_to = ["codex"]`, which removes the whole
  policy from Claude Code.
- For the three rules that concern accepted names (`tool-policy-full-name-too-long`,
  `tool-policy-tool-name-ambiguous`, `tool-policy-dotted-allow`), the problem message names the tool
  and the Claude Code rule it becomes. A rejected name or value is never shown; the problem names
  only the field `tool_policy.tools`.
- Strict exclusion: a definition with `tool_policy` must not carry `harness.codex.tools`,
  `harness.codex.default_tools_approval_mode`, `harness.codex.enabled_tools`,
  `harness.codex.disabled_tools` or `harness.codex.approval_policy = "local"`, whichever harnesses
  the policy reaches (`tool-policy-native-conflict`). Nothing is merged.
- Check order: shape, names and exclusion. These checks run while the file is parsed, so they come
  before the adapter-specific override checks.
- Codex mapping: `allow` becomes `tools.<tool>.approval_mode = "approve"`, `ask` becomes `"prompt"`,
  and `deny` becomes a sorted entry of `disabled_tools` with no approval entry. The output equals
  the equivalent native override. With `limit_to = ["claude"]`, Codex receives no approval rules.
- A client that `limit_to` excludes gets one `note` gap per rule, a `deny` included, on its entry
  (field `tool_policy.tools.<tool>`, reason "the `<permission>` rule is not applied in <client>:
  `tool_policy.limit_to` excludes it; ..."), and that entry is still written. This differs on
  purpose from a native `harness.codex.disabled_tools`, which is an `important` gap that blocks the
  Claude Code entry (Claude Code has no per-server tool filter): a neutral `deny` under
  `limit_to = ["codex"]` is only a `note` on the Claude Code entry.
- A dotted `deny` or `ask` that reaches Claude Code is a `note` gap on the Claude Code entry in
  sync, `sync --dry-run` and the approval preview: "Claude Code normalizes the tool name `<tool>`
  to `<normalized>`: the `<permission>` rule `mcp__<server>__<normalized>` also matches a tool named
  `<normalized>`". A name with `_` gets no gap (see the client differences below).
- Hashes: `tool_policy` is part of `definition_hash` and not of `core_hash`. Definitions without it
  hash as before.
- Approving a definition does not grant its tools permission to run; a `tool_policy` does, and it
  is part of what you approve (see [Approval](#approval)). How Claude Code applies the rules, the
  per-version evidence, and why running Claude Code sessions should be restarted after a policy
  change are under [Permission rules](#permission-rules).

#### Client differences

| Topic | Claude Code | Codex |
|---|---|---|
| Tool names | `.` becomes `_` in the rule `mcp__<server>__<tool>` | exact protocol name |
| Dotted `deny` / `ask` | also matches a tool with the normalized name (`note` gap) | matches the named tool only |
| `allow` for a name with `_` | also matches a server tool whose name has `.` there (`a_b` matches `a.b`) | matches the named tool only |
| `ask` | not a guaranteed prompt: noninteractive modes may deny instead | not a guaranteed prompt: `prompt` may go through a hook or the automatic reviewer |
| A removed rule | Claude Code's own prompting applies | the server default mode or the tool annotations apply |

- The underscore case is a documented limitation (owner decision of 2026-11-11): it is not reported
  as a `note` gap and validation does not check it. The match stays within one server, and no rule
  can tell the two tools apart after Claude Code normalizes their names. dalo-mcp never reads a
  server's tool list, so it cannot detect a real collision. `deny` and `ask` also match the dotted
  tool, which is stricter than requested.

### Name rule

Server names and source ids use lowercase letters, digits, `-` and `_`. A name starts with a letter
or digit, does not end with `-` or `_`, contains no `__`, and has at most 32 characters
(`name-rule`). The limit was derived from a 64-character model tool-name limit minus `mcp__` and
`__`. That 64-character pattern (`^[a-zA-Z0-9_-]{1,64}$`) occurs in the Claude Code binaries, but
what it validates is unverified, so dalo-mcp does not apply it and the server-name limit stays at 32.
The neutral tool policy uses the one limit that was verified: a full Claude Code tool name
`mcp__<server>__<tool>` has at most 128 characters.
Reserved names are adapter-specific (see [Claude Code mapping](#claude-code-mapping)).

### URL rules

- The `url` field must be URL-shaped, `scheme://host...` (`url-invalid`). It must not contain
  whitespace or control characters, a `[` that opens an IPv6 host must be closed by `]` (followed
  only by an optional port), and a port must be a number from 0 to 65535; an empty port
  (`host:`) is allowed, as in RFC 3986.
- The scheme must be `https`. `http` is allowed for the loopback hosts `localhost`, `127.0.0.0/8`
  and `::1` without an opt-in. A non-loopback `http` URL requires
  `allow_insecure_http = true` (`url-scheme`). dalo-mcp does not resolve DNS or classify private
  networks; the opt-in is any-host and permits cleartext only.
- The `url` field must not carry a query (`url-query`).
- User info (`user:password@`) is rejected in any URL-shaped value, in every checked position
  (`url-userinfo`). A token carries user info when it contains `scheme://` anywhere, also after a
  prefix such as `DATABASE_URL=` or `-dsn=`, and either the authority (the text after `://` up to
  the first `/`, `?` or `#`) contains `@`, or the authority contains a `:` whose following text up
  to that delimiter is not a port and an `@` follows later. A port is digits only and at most
  65535; an empty port counts as a port, and the colons of a bracketed IPv6 host are skipped. The
  second form catches passwords that contain `/`, `?` or `#` (`postgres://u:p/ss@db/app`,
  `postgres://u:pa#ss@db/app`), while a port followed by an `@` in the path
  (`https://mastodon.example.com:443/@me/mcp`, `http://localhost:8080/pkg@1.0`) and colons in a
  query (`https://h.example.com/x?t=10:00&e=a@b`) pass. The Go DSN form
  `user:password@tcp(host:3306)/db`, an `@` preceded by a `:`, not preceded by any `/`, and
  followed by a protocol name and `(`, counts as user info too. This covers database connection
  strings in URL and Go DSN form. Key-value connection strings (libpq `host=db password=x`) are
  caught by the name heuristic instead. Known false negative: an all-digit password followed by
  `/`, `?` or `#` (`postgres://user:1234/x@db/app`) reads as a port and is not caught. In the
  `url` field, user info is checked before the shape, so a password that breaks the shape is
  still reported as `url-userinfo`.

### Scanning and conflict keys

- Only regular files are accepted; symlinks are not followed, and FIFOs and other special files are
  rejected (`not-regular-file`). On Unix, definition files are opened with
  `O_NOFOLLOW | O_NONBLOCK` and re-checked through the open handle, so a file swapped for a
  symlink or a FIFO after the first check is neither followed nor waited on.
- Files over 64 KiB are rejected (`file-too-large`). Files must be UTF-8 (`not-utf8`).
- Hidden files (`hidden-file`), non-`.toml` files (`non-toml-file`) and subdirectories
  (`subdirectory`) are ignored and reported as notices.
- The conflict key is the file stem, as long as the stem passes the name rule. A malformed
  `servers/foo.toml` therefore still shadows `foo`. A stem that breaks the name rule is a per-file
  problem (`invalid-stem`) and shadows nothing.

## Secret rules

Definitions hold secret *references* only: env forwards and the auth variables. Literal secrets
are rejected. The heuristics produce false positives and false negatives. Only an `env` literal
has a remedy for a false positive: turning it into a forward. In `args`, `transport.url` and
override strings a false positive is a hard rejection; there is deliberately no "allow literal"
escape.

### Variable syntax

`$VAR`, `${VAR}`, `${env:VAR}` and `{env:VAR}` are rejected (`variable-syntax`) in `command`,
`args`, `url`, env literal values and override-table strings.

### Name heuristic (`secret_name_heuristic`)

A name is split at `_` and `-`. It matches when one segment equals, case-insensitively, `TOKEN`,
`SECRET`, `PASSWORD`, `PASSWD`, `PASS`, `APIKEY`, `CREDENTIAL`, `CREDENTIALS`, `COOKIE` or `AUTH`,
or when the segment pair `API` `KEY` occurs. It runs on (`secret-name`):

- env literal names (forwards may have any valid variable name);
- `--flag` names in `args` (`--api-key short` and `--token=x` are both rejected);
- override-table keys whose value is a string (`[harness.codex.env]` `GITHUB_TOKEN = "x"`),
  except env-reference keys (see below);
- URL query keys of URL-shaped values, including URLs embedded in a token
  (`jdbc:postgresql://db/app?password=x`);
- the left side of a `NAME=value` token in any position the value heuristic checks, with leading
  `-` removed. For a flag (`-password=x`, `--token=x`) it always runs. For a bare `NAME=value`
  it runs only when the value is not a plain word `[A-Za-z0-9_.-]{1,31}`, so `AUTH_MODE=oauth`
  passes and `GITHUB_TOKEN=hunter2!` is rejected. A bare name that is, case-insensitively, exactly
  `password`, `passwd`, `pwd`, `secret` or `token` is rejected whatever the value (libpq
  `password=hunter2`). A plain-word value is still checked by the value heuristic, so
  `GITHUB_TOKEN=ghp_x` is rejected as `secret-prefix`.

Env-reference keys in override tables skip the name heuristic. A key is an env reference when its
string value is a variable name, `[A-Za-z_][A-Za-z0-9_]*`, and either the key's last `_` or `-`
segment is, case-insensitively, `env` or `var` (`bearer_token_env_var`, `client_secret_env`,
`token_env`), or its parent table is one of the env-reference tables, currently only
`env_http_headers` (`[harness.codex.env_http_headers]` `X-Auth-Token = "MY_TOKEN_VAR"`). Keys in
an `env` table (`[harness.codex.env]`) hold literals and are never exempt, at any depth: tables
nested in it (`[harness.codex.env.sub]`) and tables inside an `env` array
(`[[harness.codex.env]]`, `env = [{ token_env = "x" }]`) are covered too. The value heuristic
still runs on an exempt value, so `bearer_token_env_var = "ghp_x"` is rejected as
`secret-prefix`. Known false positives: plain words that contain a secret segment, such as
`pass_through = "x"` or `token_mode = "x"`, are rejected.

### Value heuristic (`secret_value_heuristic`)

A value is split at whitespace and every token is checked. A token matches when it meets any of:

| Rule | Code |
|---|---|
| Starts with a known prefix followed by at least one character: `ghp_`, `gho_`, `ghu_`, `ghs_`, `github_pat_`, `glpat-`, `sk-`, `sk-ant-`, `xoxa-`, `xoxb-`, `xoxp-`, `xoxr-`, `xoxs-`, `AKIA`, `AIza` | `secret-prefix` |
| A JWT: starts with `eyJ` and contains at least two `.` separators | `secret-jwt` |
| A run of at least 32 hex characters, outside digest contexts | `secret-hex` |
| At least 32 characters with Shannon entropy of at least 4.0 bits per Unicode scalar | `secret-entropy` |

Digest contexts, which WP5 allows for pinning, are a hex run directly after `sha256:` (including
`@sha256:`), and a 40- or 64-character hex run directly after `@` or `#` (the commit of a VCS spec
such as `git+https://host/repo@<commit>` or `github:org/repo#<commit>`). Exempt digests are also
left out of the entropy input.

Every token is first checked for user info (see [URL rules](#url-rules)). Paths and URLs are
exempt from the entropy rule only as a whole:

- A URL-shaped token has its path segments, query values and fragment checked one by one, and its
  query keys with the name heuristic.
- A token that is not URL-shaped but contains `scheme://` (`jdbc:postgresql://db/app?...`,
  `--url=https://...`) gets the same URL checks on the substring starting at the inner scheme, in
  addition to the rules below.
- A compound token containing `=`, `;` or `,` is split there: the left side of `NAME=value` goes
  to the name heuristic (as described above), the right side is checked as a token of its own, and every piece is
  checked for the known prefixes and the JWT shape (`key=ghp_x`, `a,ghp_x` and `a;xoxb-1` are
  rejected).
- A token containing `/` is checked as a whole only when it is standard base64,
  `[A-Za-z0-9+/]+` with up to two trailing `=`, contains at least one digit or `+`, and does not
  start with `/`, `./`, `../`, `~/` or `@`. So a secret such as
  `wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEYxxAB` is not split into harmless segments. Any other
  token containing `/` is path-like and checked segment by segment
  (`GoogleCloudPlatform/kubernetes-engine-samples`, `@scope/name@1.2.3`). Known false positive:
  a single path segment of at least 32 characters can reach the entropy threshold on its own
  (`src/ModelContextProtocolServerGithubReferenceImpl/index`).

The value heuristic runs on these positions:

- env literal values;
- every `args` element, plus the right side of `--flag=value`;
- URL path segments, and the path segments and query values of URL-shaped arguments;
- `description`, `client_id` and `scopes`;
- every string in the override tables.

### Errors never echo values

Parsing runs in two phases: into an untyped, spanned TOML document (`toml_edit`'s immutable
document), then validation by dalo-mcp's own walker, which tracks the field path and maps every
failure to a rule code. Errors show only file, line, column, field path and rule code; no parser
message text is ever printed. A key that itself looks like a secret is shown as `<redacted>` in the
field path. The walker stops at the first broken rule, so every file reports exactly one rule.

## Hashes

Both hashes are SHA-256 over a domain tag, a newline, and the canonical JSON of the model after
defaults, as 64 lowercase hex characters.

- `definition_hash`: tag `dalo-mcp-definition-v1`, the full model including `description`, the override
  tables and `tool_policy`. WP5 binds approvals to it.
- `core_hash`: tag `dalo-mcp-core-v1`, the model without `description`, without the override tables and
  without `tool_policy`. `inventory` and `adopt` use it to detect duplicates across harnesses.

Canonical JSON has keys sorted byte-wise (dalo-mcp sorts them itself, independent of `serde_json`
features) and no whitespace. Its shape mirrors the TOML: `name`, optional `description`, `transport`
(`type`, `command`, `args` or `type`, `url`), `env` for stdio, `auth` for http (always with its
defaults; `client_id` and `client_secret_env` only when set), `harness` when an override table is
non-empty, and `tool_policy` when the definition has one, in `definition_hash` only:
`{"limit_to":[...],"tools":{"<tool>":"<permission>"}}`, with `limit_to` sorted and left out when
absent, and the tools sorted by name. A definition without `tool_policy` keeps its earlier hashes.
Value encoding:

- `scopes` is sorted and deduplicated;
- TOML datetimes become RFC 3339 strings; a `+00:00` offset is written as `Z`, while `-00:00`
  stays distinct because RFC 3339 gives it its own meaning (an unknown local offset);
- integers and floats stay distinct; floats use the shortest round-trip form.

Formatting, comments, key order, inline versus standard tables, `scopes` order and explicitly
written defaults do not change either hash. Missing and explicit `allow_insecure_http = false`
are omitted from canonical JSON and preserve historical hashes; `true` is included and changes
both semantic hashes. Changing the effective flag therefore invalidates matching Git risk
acceptance and approval in the same way as any other definition change.

### Entry hashes

Harness entries have their own hashes, used by the write state: the *sent* hash of an entry as
rendered and the *read-back* hash of the entry as read back from the harness. For the Codex adapter
both use the tag `dalo-mcp-codex-entry-v1` over the canonical JSON of the full `mcp_servers.<name>`
subtree, sub-tables included, so the two are comparable. Before hashing, values are canonicalized:

- keys with the value Codex treats as its default are removed, because Codex drops them when it
  re-saves its file (verified against Codex 0.165.0): `enabled = true`, `required = false`, and an
  empty `args`, `env_vars`, `env`, `env_http_headers`, `scopes` or `disabled_tools`. An empty
  `enabled_tools` is not a default (it allows no tool) and is kept. An empty `tools.<tool>` table
  and an empty `tools` table are removed too: an absent `approval_mode` inherits, so they have no
  effect. This is dalo-mcp's own normalization, not a copy of Codex, which keeps an empty tool table.
  An explicit `auto` in `default_tools_approval_mode` or `approval_mode` is kept, because it
  differs from an absent mode where it overrides a server default;
- `env_vars` strings become `{ name = "...", source = "local" }`;
- `startup_timeout_ms` becomes `startup_timeout_sec` (when `startup_timeout_sec` is absent);
- integers and floats get one number form. This deliberately differs from the definition hashes,
  where they stay distinct, because Codex rewrites `30` as `30.0` when it saves its file;
- datetimes keep the `+00:00` to `Z` rule; keys are sorted.

The preserved keys `oauth.client_secret`, `oauth.callback_url` and `oauth.callback_port` are
excluded (and an `oauth` table that only held them). They are skipped while the entry is read, so
their values never enter any model, hash or output.

For the Claude Code adapter both hashes use the tag `dalo-mcp-claude-entry-v1` over the canonical
JSON of the whole `mcpServers.<name>` value, every key included, so they are comparable as well.
The same canonical form is applied to the rendering and to the entry read back, and it absorbs the
normalization Claude Code applies when it writes an entry (verified against Claude Code 2.1.310):

- `type = "stdio"` is Claude Code's default and is removed;
- an empty `args` (which Claude Code adds to every stdio entry), `env` or `headers` is removed;
- integral numbers get the integer form (`30000.0` becomes `30000`); keys are sorted.

Claude Code also drops keys it does not know; dalo-mcp never renders such keys. A normalization the
canonical form does not absorb makes the read-back verification fail (`harness-verify-failed`)
instead of silently losing ownership.

### Display hashes

The entry hash of an entry dalo-mcp does not own could be used to guess a low-entropy secret in it by
hashing candidates. Such hashes are therefore shown only *keyed*, as a display hash:
HMAC-SHA-256 under a random 32-byte key over the tag `dalo-mcp-display-v1`, a newline and the
adapter's entry hash, as 64 lowercase hex characters.

- The key lives in `<store>/.hash-key` (mode `0600`) as 64 lowercase hex characters and a newline.
  `init` creates it, and every mutating command creates it under the store lock when it is
  missing. Read-only commands never create it: without a key they show no display hashes and say
  to run `dalo mcp init`. A key that is not a regular file or not 64 hex characters is
  `hash-key-corrupt` (exit 3) for mutating commands and is never replaced; read-only commands
  warn and show no display hashes.
- A plain entry hash (`hash` in JSON) is shown only for an owned record that dalo-mcp wrote itself
  (`written`). A record created by `--take-over` holds the foreign entry's hash and is shown keyed
  (`display_hash`), like every unmanaged and project-scope entry. A drifted entry shows its
  recorded `hash` and the `display_hash` of its changed content.
- A display hash changes when the key changes; it is meant to compare entries and to bind a later
  apply to a preview, never to be stored elsewhere.

## Sources and selections

- `source add <path> --id <id> --priority <n>` registers a directory. `~` and relative paths are
  resolved and the canonical absolute path is stored. `--priority` is required, an unsigned integer
  of at least 1, and must be unique. Rejections (exit 1): `source-id-reserved`, `invalid-name`,
  `priority-invalid`, `source-path-not-found`, `source-path-not-directory`, `source-path-not-utf8`,
  `source-path-in-store`, `source-id-taken`, `priority-taken`, `source-path-registered`. A
  non-integer or negative priority is a usage error (exit 2).
- A user source is `unavailable` when its root or its `servers/` directory is missing or
  unreadable. `source add` of such a directory succeeds with a warning.
- `source remove <id>` reports, in `no_longer_offered` and as warnings, the selected servers that
  the removed source offered and no remaining source offers. The selections themselves are kept.
  An unknown id fails with `source-not-found` (exit 1), and its hint names similar source ids,
  unless leftover Git-source state of that id exists (a pin in `lock.toml` and/or `sources/<id>`):
  then only that leftover is cleaned and `config.toml` is not rewritten.

### Suggestions

A mistyped server name, source id or entry reference gets a "did you mean" suggestion. Suggestions
never change behavior: an error keeps its code and exit code, a refusal its reason, and `select`
still selects an unoffered name. They come only from data the command already read; no Git,
network or harness CLI call is made for them.

- **Similarity.** The optimal string alignment distance (a swap of two adjacent letters counts as
  one edit), compared case-insensitively. A candidate qualifies when its distance to the typed
  value is at most `max(1, len/3)` (`len`: characters of the typed value), or when the shorter of
  the two is at least three characters long and a prefix of the other. Candidates are ranked by
  distance, then name; at most three are named. A value equal to the typed one is never
  suggested. `dalo mcp next` ranks an unoffered selection early only for a likely typo, a narrower
  test (see [Next](#next)); the suggestions it names keep this rule.
- **Where.** An error hint appends `` (did you mean `a`, `b`?)`` (the error object keeps its
  `code` and `hint` keys); `select` adds `suggestions` to its document and names them in its
  warning; an adoption refusal `not-found` lists them in `suggestions`; `status <server>` names
  them in its notice for an unknown name.
- **Candidates.** Server names: the offered names (`select`), the selections (`unselect`), the
  selections and write-state records (`unmanage`, `sync --take-over`, `status <server>`), and the
  names the Git sources offer (`approve`, `accept-risk`, `revoke`, on their "not offered" paths
  only; `--source` restricts them to that source). Source ids: the registered sources plus the
  built-in `local` (`select --all-from`, `source refresh`), the registered sources (`source
  remove`), and the Git sources only (`approve --all-from`, `source trust`, `--source` of
  `approve` and `revoke`). Entry references: the entries of the same harness and scope that the
  adoption already read, only names that pass the [name rule](#name-rule).
- `select <server>` without `--harness` stores `all`, so future adapters are included.
  `--harness claude|codex` can be repeated; duplicates are collapsed. Re-selecting a server
  replaces its harness list. Selecting a name that no source offers is allowed, with a warning.
  When an offered name is similar (see [Suggestions](#suggestions)), the warning names it and
  `suggestions` lists it; the unoffered name is still selected.
- `unselect <server>` removes a selection; an unknown one fails with `not-selected` (exit 1), and
  its hint names similar selected names.

### Git sources

- `source add-git <url>` clones a Git repository into `<store>/sources/<id>/repo` (full clone,
  `--no-checkout --no-recurse-submodules`), pins a commit and materializes the definitions of
  `servers/` at that commit into `<store>/sources/<id>/snapshot/servers/` with a stamp file
  holding the commit. `--id` defaults to the URL's last path segment without `.git`, lowercased;
  `--ref` to the remote's default branch; `--commit <sha>` (40 or 64 hex characters) pins that
  commit instead of the head of the ref and must be reachable from it
  (`source-commit-unreachable`); `--priority` defaults to one above the highest user source;
  `--trusted` marks the source trusted (default untrusted).
- Accepted URLs: `https://`, `ssh://` and the scp-like `git@host:org/repo.git`, `file://` and an
  absolute path. A password, any user info on `https` and `file`, a query or fragment, another
  scheme (`http`, `git`, `ext::` and other transports), a leading `-` (of the URL, the host or the
  SSH user), a `[` or `]` in the host of the scp-like form (git strips the brackets, which would
  hide a leading `-`; an IPv6 host needs `ssh://[addr]/path`), and an SSH user name, a host or a
  path segment that looks like a secret are rejected with `source-url-invalid` (exit 1); the hint
  names the rule, never the URL. A ref must pass `git check-ref-format` and must not start with
  `-` (`source-ref-invalid`).
- **Followed ref.** `config.toml` keeps the ref as given (`main`, `v1`); `lock.toml` records it
  fully qualified, as `refs/heads/<ref>` or `refs/tags/<ref>`, whichever `git clone --branch`
  checked out (a branch wins over a tag of the same name; without `--ref`, the remote's default
  branch). `source refresh` fetches exactly that ref, so a tag pushed later with the name of the
  followed branch, or a branch with the name of a followed tag, is never taken instead.
- `git` runs only in `source add-git` and `source refresh` (and their dry runs), never at read
  time. Every call is
  hardened: no hooks (`core.hooksPath=/dev/null`), no fsmonitor, `transfer.fsckObjects`, no
  automatic gc, `GIT_ALLOW_PROTOCOL=https:ssh:file`, no prompts (`GIT_TERMINAL_PROMPT=0`, empty
  `GIT_ASKPASS` and `SSH_ASKPASS`), no replace refs (`GIT_NO_REPLACE_OBJECTS=1`), and on every
  network call `GIT_SSH_COMMAND=ssh -oBatchMode=yes -oConnectTimeout=15` unless `GIT_SSH_COMMAND`,
  `GIT_SSH` or `core.sshCommand` is configured. It is set whatever the scheme of the typed URL: a
  `url.<base>.insteadOf` rewrite in the user's configuration can turn an `https` URL into an SSH
  one. Inherited variables that would redirect, rewrite or trace git are removed: `GIT_DIR`,
  `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`,
  `GIT_COMMON_DIR`, `GIT_NAMESPACE`, `GIT_DISCOVERY_ACROSS_FILESYSTEM`, `GIT_CEILING_DIRECTORIES`
  (set by dalo-mcp instead), the ancestry and ref overrides `GIT_SHALLOW_FILE`, `GIT_GRAFT_FILE`,
  `GIT_REPLACE_REF_BASE` and `GIT_QUARANTINE_PATH`, `GIT_CONFIG`, `GIT_CURL_VERBOSE` and every
  `GIT_TRACE*`. The user's git configuration is honoured on purpose (proxies, CA bundles,
  credential helpers, `insteadOf` rewrites), including `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_NOSYSTEM`,
  `GIT_CONFIG_PARAMETERS` and `GIT_CONFIG_COUNT`; the hardening `-c` options come after them and
  win over every configured value. Network calls time out after 120 s. **Known limit:** the process runner kills only the direct `git` child on a timeout,
  so a `ssh` or `git-remote-https` grandchild can outlive it until its own connection times out.
  git's output is never shown: failures map to
  `git-auth-failed`, `git-host-unknown`, `git-unreachable`, `git-ref-not-found` and `git-failed`
  (exit 4); a missing `git` is `git-not-found`, a timeout `git-timeout`.
- The snapshot keeps the directory scanner's semantics: hidden entries, non-`.toml` files and
  subdirectories are notices; a symlink or a submodule (gitlink) is `not-regular-file`; a blob over
  64 KiB is `file-too-large` (sized from the `git ls-tree --long` listing before it is read); a
  stem that breaks the name rule is `invalid-stem`. Nothing outside the repository's object store
  is read. A commit without `servers/` makes the source unavailable.
- **Limits:** `servers/` may hold at most 1000 entries; more fails with `git-failed` (exit 4,
  "servers/ has more than 1000 entries") before anything is written, so a snapshot runs at most one
  `git cat-file` per definition and at most 1000. The definitions are written first, then the
  placeholders of `.toml` files with a valid stem (`not-regular-file`, `file-too-large`, which
  hold their server), then the other placeholders: on a case-insensitive file system a placeholder
  whose name differs from an earlier entry's only in case (`GitHub.toml`, `GITHUB.TOML` next to
  `github.toml`) is skipped, so the definition or the holding placeholder is kept and only that
  entry's notice or problem is not reported.
- The clone runs in a temporary directory `sources/.tmp-<random>` without the store lock. Under the
  lock, `add-git` re-checks the id and priority, sweeps stale `sources/.tmp-*`, replaces an
  unregistered `sources/<id>`, renames the clone into place, writes `lock.toml` and then
  `config.toml`. A registered Git source therefore always has a pin; a failed or killed run leaves
  no half-registered source.
- **Sweep:** a run holds an exclusive lock on `.owner` inside its temporary directory for as long
  as it lives; the directory is created as `sources/.staging-<random>` and gets its `.tmp-` name
  only once the lock is held. The sweep (in `add-git` and `refresh`, under the store lock) removes
  every other `sources/.tmp-*` except one whose `.owner` lock is held, so a concurrent run that is
  still cloning keeps its directory, and a killed run's directory (its lock went with the
  process) is removed by the next run; a `sources/.staging-*` left by a run killed before the
  rename is removed once it is an hour old. A run whose directory vanished anyway fails before it
  replaces anything.
- At read time, `sources/<id>/snapshot/servers/` is scanned like a directory source. A missing
  snapshot, a missing pin, or a stamp that differs from the pin makes the source unavailable
  (`hold(source-unavailable)`). Read-only commands work offline and never start `git`.
- `--dry-run` clones into a fresh directory under `TMPDIR`, reports from there and deletes it; the
  store stays byte-identical.
- `source remove <id>` of a Git source first unregisters it in `config.toml`, then deletes its pin
  in `lock.toml`, then `sources/<id>`. When the second or third step fails (such as `io-error`, exit
  4), the pin and/or the checkout stay behind and repeating `source remove <id>` finishes the
  removal: it cleans only that id's pin and checkout and leaves approvals, accepted risks, revoked
  markers and every `sources/.tmp-*` and `sources/.staging-*` untouched. `--dry-run` reports what
  would be cleaned. `no_longer_offered` is always empty for such a leftover-only cleanup; `resolve`
  and `status` show the affected selections as `not-offered`, and `doctor` reports the leftover with
  `source-leftover`. Every `source remove` of a Git source or leftover refuses with
  `store-path-invalid` (exit 1), before writing anything, when `sources` is a symlink or not a
  directory. The removed source's approvals, accepted risks and revoked markers stay in
  `approvals.toml` and are reported as orphaned: an `orphaned-approval` problem in `resolve` and
  `sync`, an `approvals` warning in `doctor`. An approval is bound to the source URL: re-adding the
  same id with the same URL makes it apply again, another URL never does. A revoked marker records
  the URL too, for the orphan report, but keeps blocking its (source, server) under any URL: a
  revoke is never undone by re-adding a source. While the id is not a registered Git source, the
  marker still makes the server `revoked` when no source offers the name, so sync removes its owned
  entry instead of keeping it as `not-offered`.

### Refresh

- `source refresh <id>` fetches the fully qualified followed ref from `lock.toml` into the store
  clone (outside the lock), then, under the lock, checks that the source is still registered
  unchanged with the same pin (otherwise `source-changed`, exit 3), moves `refs/dalo-mcp/pin`,
  re-materializes the snapshot and writes `lock.toml`. A pin without a recorded ref (an older
  `lock.toml`) is qualified first with `git ls-remote` (`refs/heads/<ref>` if the remote has it,
  else `refs/tags/<ref>`), and the refresh writes it, also when the commit did not change. A
  missing or broken clone is replaced by a fresh one (a clone, then a fetch of the followed ref);
  if the old pin is not reachable in it, the refresh fails with `source-commit-unreachable`. The
  fresh clone replaces `sources/<id>` as a whole: the old directory is first moved into a
  temporary `sources/.tmp-<random>` and moved back if the rename fails, so a failure never loses
  it.
- **Rewrites:** the new commit must descend from the pinned one (`git merge-base
  --is-ancestor`); a followed tag that moved at all also counts as a rewrite, and so does a source
  without a pin in `lock.toml` (nothing to check the new commit against). Without
  `--allow-rewrite` a rewrite is refused (`source-rewrite`) and the old pin stays reachable. A ref
  that no longer exists on the remote is `source-ref-deleted`.
- The report lists the change set between the old and the new pin: `added`, `changed` and
  `removed` definitions, each with its new `definition_hash`, validation problem, audit findings
  and current approval state, shown through the [approval view](#approval-view). A
  formatting-only change keeps the `definition_hash` and is not listed. A changed server also
  carries `approval_policy_changes` (`before`, `after` and `changes`, as in a [sync
  report](#sync)): how its Codex tool approval policy differs between the two pins, `null` for an
  added or removed server, for an invalid side and without a change; its `before` and `after`
  modes are `auto`, `prompt`, `writes` or `approve`, `null` meaning inherited. The diff is pin-to-pin, not
  against the last approved definition; the policy of what you approve is shown by `approve`
  itself. The text form adds the line `approval policy: <field>: <before> -> <after>` per change
  and, below every view whose policy contains `approve`, the warning of the [redaction
  vocabulary](#redaction), also when the commit leaves that policy unchanged.
- A changed server also carries `tool_policy_changes`, the pin-to-pin diff of its [neutral tool
  policy](#neutral-tool-policy): the tools whose permission was added, removed or changed, and a
  changed `limit_to` (see [`source refresh`](#source-refresh) for the shape); `null` without a
  change or without `tool_policy` on either side. A tool that becomes `allow` gets the new-`allow`
  warning line in text. A `tool_policy` change changes `definition_hash`, so the server is
  `hold(pending-approval)` until `approve --expect <new definition_hash>`; meanwhile sync leaves
  its entries and its Claude Code permission rules unchanged (frozen).
- A moved pin never approves anything: a changed definition is `hold(pending-approval)` until it
  is approved, and sync leaves its existing harness entry unchanged meanwhile.
- `--dry-run` clones into a fresh directory under `TMPDIR` and reports from there; the store,
  including the existing clone, stays byte-identical.
- On a directory source, `refresh` changes nothing and warns.

### Approval

Definitions from a Git source resolve only when approved; directory sources (including `local`)
need no approval.

- `approve <server> [--source <id>] --expect <definition_hash>` approves the definition of the
  winning source (or of `--source`) for that (source, server), bound to the source URL. Without
  `--dry-run`, `--expect` is required (`expect-required`); a mismatch is `approval-changed`
  (exit 3) and nothing is written; this includes a source URL that changed since the preview.
  `--dry-run` shows the approval view, the findings and the command to apply it (`--source <id>
  --expect <definition_hash>`). Approvals keep a set of approved hashes, so a rollback to an
  earlier approved commit needs no new approval, except where the rollback guard below applies. A
  policy-only change in a definition (a Codex tool approval mode) changes its `definition_hash`
  like any other change: the whole server is `hold(pending-approval)` until it is approved again,
  and sync leaves its entries in every harness unchanged meanwhile, the Claude Code entry
  included. An approval applies only while the source URL
  matches; approving under a new URL replaces the old approval and drops the risks accepted under
  the old URL. A server whose definition comes from a directory source is `approval-not-needed`.
  When no source, or the named Git source, does not offer the server, `approval-not-needed`
  names similar names the Git sources offer ([Suggestions](#suggestions)); an unknown `--source`
  is `source-not-found` with similar Git-source ids.
  Server names and source ids of every approval command (`approve`, `accept-risk`, `revoke`,
  `source trust`, `select --all-from`) must pass the name rule (`invalid-name`, exit 1, nothing
  read or written).
- **Approval policy.** The modes of the Codex tool approval policy that an approval view shows are
  `auto`, `prompt`, `writes` and `approve` (see [Tool approval policy](#tool-approval-policy)).
  A change of any mode changes the `definition_hash` and needs a new approval.
- **Rollback guard.** Recording a new approved hash for a (source, server) drops every older hash
  of that set whose definition grants `allow` / the Codex tool approval mode `approve` (as server
  default or for a tool) where the newly approved definition does not grant it (`broader-approve`),
  or lacks a `deny` the newly approved definition has (`lost-deny`). Both are compared per client
  on one effective policy of the definition: Codex from the [neutral tool
  policy](#neutral-tool-policy) (`allow` is `approve`, `deny` is a `disabled_tools` element) or the
  native keys (`default_tools_approval_mode`, `tools.<tool>.approval_mode`, `disabled_tools`, and
  `enabled_tools`, which counts as a `deny` of every tool it does not list), Claude Code from the
  neutral `allow` and `deny` of a policy that reaches it (per `limit_to`). `broader-approve` wins
  when both apply. Denies are compared only when the newly approved definition has `tool_policy`,
  a non-empty native `disabled_tools` or a native `enabled_tools`; without them the Codex side is
  the mode comparison alone, as before. A newly approved definition that approves every Codex tool
  (server default and every tool mode `approve`) needs no Codex guard, unless it has one of these
  three: then the shortcut is bypassed, every older hash is checked, and one that cannot be
  resolved is dropped (`unresolved`, fail safe). Without them, the shortcut covers the Codex side
  only: an older hash whose neutral `allow` reaches Claude Code where the new definition grants no
  `allow` is still dropped (`broader-approve`), and an older hash that cannot be resolved is kept.
  Restoring such a definition,
  for example by a later commit or a moved pin, is `hold(pending-approval)` again and needs a new
  review, so a rollback never silently brings back a broader automatic approval. Every other
  rollback stays free. `approvals.toml` keeps hashes only and its format does not change, so the
  guard finds the older definitions again in the history of the source's store clone
  (`servers/<server>.toml` in any commit reachable from a ref of the clone; read-only, no fetch,
  at most 1000 versions). A hash it cannot find (a commit gone after an accepted rewrite and a
  re-clone, a missing or broken clone, `git` not on `PATH`) is dropped too, reason `unresolved`
  (fail safe). The guard runs only when a new hash is recorded and compares the effective mode per
  tool (a server default of `approve` counts for every tool). `approve` and `approve --all-from`
  report what they dropped as `dropped_hashes` (`definition_hash`, `reason`: `broader-approve`,
  `unresolved` or `lost-deny`), a dry run what it would drop; `accept-risk` records no hashes and
  drops none.
- **New `allow`.** Approving a definition with `tool_policy` adds `new_allows` to the `approve`
  document and to each `approved` item of `approve --all-from`: the tools, sorted, that a neutral
  `allow` grants on a client (Codex or Claude Code) where no approved hash of the (source, server)
  under the current URL grants `allow` / `approve` yet (earlier hashes are resolved from the
  source's history as for the rollback guard; one that cannot be resolved vouches for nothing).
  Without an approval every `allow` is new; for a hash that is approved already the list is empty.
  Text: one line per tool, "new `allow` in tool_policy: <tool>: the harnesses call this tool without
  asking for approval". `source refresh` prints the same line for a tool that becomes `allow` pin
  to pin. The key is left out without `tool_policy`.
- **Approving is not granting permission.** `approve` records that you trust one definition, bound
  to its `definition_hash`: dalo-mcp may then sync it. It does not let the server's tools run without
  asking. Whether a harness asks before a tool call comes from the harness's own permission
  settings, and from the definition only where the definition says so: a `tool_policy` rule
  ([Neutral tool policy](#neutral-tool-policy)), which the harnesses enforce, or a Codex tool
  approval mode. Both are part of what you approve. A changed rule changes `definition_hash`, so
  the server is `hold(pending-approval)`, its entries and Claude Code permission rules stay as last
  approved, and the new-`allow` warning above names every tool that a neutral `allow` newly lets
  run without asking. Without such rules, approving a server grants its tools nothing: Codex
  follows its default mode (`auto`), and Claude Code applies its own prompting.
- A definition with audit findings is approved only after `accept-risk` for its current
  `definition_hash` and findings hash (otherwise `approval-blocked`).
- `accept-risk <server> --reason <text> --expect <definition_hash>` records the findings hash
  (rule ids and matched arguments), the reason and a timestamp. It does not approve. The reason is
  at most 500 characters on one line; one that looks like a secret is rejected
  (`reason-invalid`) without being echoed. New audit rules or changed arguments change the
  findings hash, so an old acceptance stops matching (`hold(risk-not-accepted)`).
- `revoke <server> [--source <id>]` removes the approvals and accepted risks of that (source,
  server) and records a revoked marker with the source URL: the server resolves to `revoked`, and
  the next sync removes its owned entries like those of an unselected server. A lower-priority
  definition does not take its place. The marker also wins when the revoked definition turns
  invalid upstream, when its source becomes unavailable, and when it is removed upstream or its
  source is removed (`source remove`) while no other source offers the name, so a revoked entry is
  always removed. With `--source`, a name the
  source does not offer (yet) can be revoked ahead. A later `approve` clears the marker.
- `source trust <id> --on|--off` changes a Git source's trust (default untrusted). In v1, trust only
  allows `approve --all-from <source> --expect <pinned commit>`, which approves every clean server
  of the source (valid, without findings or with a matching acceptance, not revoked), prints the
  approved hashes, and lists the blocked ones; any blocked server makes it exit 1
  (`approval-blocked`). On an untrusted source it is refused (`approval-blocked`). Trust has no
  effect on directory sources.
- `select --all-from <source>` selects every server the source offers that is not selected yet, for
  all harnesses; it never unselects or changes a selection. With `source add-git --trusted`,
  `approve --all-from` and `sync`, a second machine is set up in one scripted sequence.

### Approval view

For a definition from a Git source, the refresh change set, `approve`, `accept-risk` and
`resolve`'s findings additionally show `command`, `args`, the URL path and the `harness.codex.cwd`
override, which have passed the [secret rules](#secret-rules). This is the one exception to the
[redaction](#redaction) default deny, recorded in ADR 0006. They also show the complete Codex tool
approval policy (`approval_policy`: the server default and every tool/mode pair), which every
redacted view shows as well: modes are not secrets, and a policy that contains `approve` makes
Codex call tools without asking, so an approval must never be blind to it. `approve --all-from`
adds `approval_policy` to each `approved` and `blocked` item, also in the dry run, and its text
output prints the policy and the `approve` warning for every server whose policy contains
`approve`. A definition with a [neutral tool policy](#neutral-tool-policy) also shows
`tool_policy` (see [Redaction](#redaction)): its tools and permissions, `limit_to`, the Codex keys
and the Claude Code rules it renders, and its `note`s. For a policy that reaches Claude Code,
`approve` adds `permission_rule_conflicts` to its document: `{ "settings", "conflicts",
"other_rules", "refused" }` with the conflicting manual rules of the default Claude Code target's
user settings and of the working directory's trusted project settings, in the shape of
[`permission_rule_changes`](#permission_rule_changes) (`refused` is the refusal code of a user
settings file that cannot be inspected); text: one `permission rule conflict (<kind>, <source>):
<array> <rule>` line each. `approve --all-from` adds `tool_policy` to each item that has one, and
`permission_rule_conflicts` (read the same way) to each item whose policy reaches Claude Code, with
the same text lines below the item. These keys are left out without `tool_policy`. Env values, header values, every other override value
(the only visible override values are `cwd` and the validated approval modes), `description`, the
client id and scopes stay redacted; the canary suite
(`tests/redaction.rs`) puts canaries into the env, header and override values of a Git-source
definition and fails if one reaches the output of any approval command. Directory-source
definitions never get the approval view. In text output the view is one line, as the redacted
view, with `command=`, `args=`, `url_path=` and `cwd=` added.

### Launcher audit

Only the neutral definition's `command`, `args` and the names of its literal `env` values are
audited; no adapter override key runs a command. Arbitrary binaries and scripts and remote URLs
are not audited. Findings of a directory source are warnings (`audit-finding` problems) and block
nothing; findings of a Git source need `accept-risk` before `approve`.

| Rule | Finds |
|---|---|
| `insecure-http` | A non-loopback `http` transport whose definition explicitly sets `allow_insecure_http = true`; traffic is cleartext and may be intercepted or tampered with, and credentials may be exposed. Prefer HTTPS through a TLS reverse proxy. The finding carries no URL, path, credential, or header value. |
| `unpinned-npm-package` | `npx`, `npm exec`, `npm x`, `pnpm dlx`, `pnpx`, `bunx`, `bun x`, `yarn dlx` without a full SemVer version (`pkg@1.2.3`, `@scope/pkg@1.2.3`); ranges and dist-tags (`@^1`, `@1`, `@latest`, `@next`) are unpinned |
| `unpinned-python-package` | `uvx`, `uv tool run`, `pipx run` without an exact PEP 440 version (`pkg==1.2.3`, `pkg===1.2.3`, `pkg@1.2.3`); `>=`, `~=` and wildcards are unpinned |
| `unpinned-vcs-spec` | A VCS or URL spec (`github:`, `git+https://`, `org/repo`, a tarball or wheel URL) without a commit of a Git transport in ref position: 40 or 64 hex characters after the last `#` of an npm Git spec (`github:org/repo#<commit>`, `git+https://h/r.git#<commit>`, `org/repo#<commit>`), or after the last `@` of the path of a Python `git+` URL (`git+https://h/org/repo@<commit>`). A plain `http(s)` archive is always unpinned |
| `unpinned-container-image` | `docker run`, `docker container run`, `podman run`, `podman container run`, `nerdctl run`, `nerdctl container run` with an image without `@sha256:<digest>` or with no tag or `latest` |
| `opaque-command` | A shell (`sh`, `bash`, `zsh`, `dash`, `ksh`, `mksh`, `ash`, `yash`, `csh`, `tcsh`, `fish`) with `-c` (or fish's `-C`, `--command`, `--init-command`) among its leading options, a runner's shell mode (`npx -c`), `env -S`, a wrapper inside a wrapper, and a wrapper option the audit does not know |
| `unparsed-launcher` | A runner whose package spec the audit cannot determine: an option its tables do not know, a short option cluster with a letter that takes a value (`docker run -dp 80:80 img`, `-p3000:3000`), or an unknown global option before the subcommand that may have taken the next word as its value (`npm --opt x exec pkg`) |
| `execution-env` | A literal `env` value, or an `env` wrapper assignment, for a variable that changes what runs (list below). The finding names the variable, never its value; a forwarded variable (`{ forward = true }`) is not a finding |

Runners are matched on the command's basename. Global options before a subcommand and launcher
options before the package spec are parsed against per-family tables of flags and options that
take a value (`-y`, `--yes`, `--rm`, `-it`; `-p`/`--package` and `--from`/`--spec`, whose value is
the spec; `--with`, whose value is checked too, each item of a comma-separated list (`--with
a==1.0,b==2.0`) on its own; `--tag`, `--registry`, `--index-url`, docker and
podman options such as `-e`, `-v`, `--uidmap`, `--device-read-bps`). An option the tables do not
know is never taken as a flag: the spec is then unknown and the launcher is `unparsed-launcher`
(rewrite it with options the tables know, or accept the risk). Short
options that take a value are parsed only on their own (`-p 80:80`) or with `=` (`-e=X`), not in
a cluster or with a value attached without `=` (`-p3000:3000`). A Python spec is pinned only when
a plain package name (with optional `[extras]`) comes before its version, so `evil,dep==1.0` is
unpinned.

**Wrappers.** `env` and the pass-through wrappers `timeout`, `nice`, `nohup`, `stdbuf`, `setsid` and
`corepack` are unwrapped one level: their options (with getopt clusters such as `env -iu NAME`),
`timeout`'s duration and `env`'s `NAME=value` assignments (also those after `env --`) are skipped
and the command they run is audited by the same rules (`corepack pnpm@9.1.0 dlx ...` as `pnpm dlx ...`). A wrapper inside a
wrapper, `env -S` and a wrapper option the audit does not know are `opaque-command`. A shell's
leading options are skipped with their values (`bash -o pipefail`, `+O extglob`, `--rcfile f`,
`zsh --emulate sh`) up to `-c` or the first operand; a script file is not audited. A long option
the audit does not know might have taken that operand as its value, so when a `-c` follows later
the shell is `opaque-command` too.

**Execution environment.** Env values stay redacted everywhere, the [approval
view](#approval-view) included, so a literal value that changes what runs is a finding of its own
(`execution-env`, blocking for a Git source until `accept-risk`). Names are compared
case-insensitively. The deny-list: `PATH`, `BASH_ENV`, `ENV`, `LD_PRELOAD`, `LD_LIBRARY_PATH`,
`LD_AUDIT`, `NODE_OPTIONS`, `NODE_PATH`, `PYTHONPATH`, `PYTHONSTARTUP`, `PYTHONHOME`,
`PYTHONUSERBASE`, `PERL5OPT`, `PERL5LIB`, `RUBYOPT`, `RUBYLIB`, `JAVA_TOOL_OPTIONS`,
`_JAVA_OPTIONS`, `JDK_JAVA_OPTIONS`, `PIP_FIND_LINKS`, `PIP_CONFIG_FILE`, `UV_FIND_LINKS`,
`UV_CONFIG_FILE`, `UV_PYTHON`, `PIPX_DEFAULT_PYTHON`, `YARN_NPM_REGISTRY_SERVER`, `YARN_REGISTRY`,
`COREPACK_NPM_REGISTRY`, `BUN_CONFIG_REGISTRY`, `DOCKER_HOST`, `DOCKER_CONTEXT`,
`CONTAINER_HOST`, `GIT_SSH`, `GIT_SSH_COMMAND`, `GIT_EXEC_PATH`, and the prefixes `DYLD_*`,
`NPM_CONFIG_*` (also `npm_config_*`), `GIT_CONFIG*`, `UV_*INDEX*` and `PIP_*INDEX*`
(`UV_INDEX_URL`, `PIP_EXTRA_INDEX_URL`, ...). A changed value of such a variable changes the `definition_hash`, so
it needs a new approval and acceptance even though the findings hash stays the same.

Local paths (`./x`, `/x`, `file:`) are not audited. A finding names its rule, the launcher (`[env]`
for the env table) and the matched arguments. The findings hash covers the rule ids and the
matched arguments, so a new rule in a later dalo-mcp version, or a changed argument, invalidates an
existing acceptance (`hold(risk-not-accepted)`).

**Limits.** The audit is a guard against the common unpinned launchers, not a sandbox. Not
audited:

- arbitrary binaries and scripts (`/usr/local/bin/tool`, `./run.sh`, `node server.js`): what
  they download or run is invisible to dalo-mcp;
- remote servers (`http`, `sse`): their URL is shown in the [approval view](#approval-view), but
  what the server does is not checked;
- anything a pinned package, image or VCS commit runs itself;
- wrappers beyond the classified ones: `env` and the pass-through wrappers are unwrapped one level
  only, and shell `-c` scripts, `env -S` and nested wrappers are reported as `opaque-command`
  instead of being parsed;
- environment variables beyond the deny-list, and configuration files a launcher reads (`.npmrc`,
  `uv.toml`) from the working directory or the home directory;
- adapter override values: no override key can run a command, which a unit test guards.

### Several machines

The personal multi-machine flow keeps the definitions in a Git repository that dalo-mcp reads but
never writes:

1. **First machine.** Turn the built-in `local` source into a Git repository and push it, by hand:

   ```sh
   cd ~/.dalo/mcp/local
   git init -b main && git add servers && git commit -m "MCP servers"
   git remote add origin git@github.com:me/mcp.git && git push -u origin main
   ```

   To add more servers later, adopt them into `local` (see [Adoption](#adoption)), then
   `git commit` and `git push` by hand. dalo-mcp never commits or pushes; writing back into a Git
   source is not part of v1. While `local/.git` exists, `uninstall --purge` is blocked (see
   [Uninstall](#uninstall)).
2. **Every other machine.** One scripted setup run and one sync:

   ```sh
   dalo-mcp init
   dalo-mcp source add-git git@github.com:me/mcp.git --id personal --trusted
   dalo-mcp approve --all-from personal --dry-run      # review; prints the pinned commit
   dalo-mcp approve --all-from personal --expect <pinned commit>
   dalo-mcp select --all-from personal
   dalo-mcp sync
   ```

   `source add-git` pins the current head of the followed ref; `--commit <sha>` pins the exact
   commit the first machine pushed instead. `approve --all-from` approves the clean servers;
   one with audit findings needs `accept-risk` and `approve` on its own. On this machine, `adopt`
   of a name the personal source offers is refused (`not-winning`) while the Git source wins:
   change it in the repository instead.
3. **Updates.** `source refresh personal` moves the pin; a changed definition is
   `hold(pending-approval)` (sync keeps its existing entry) until it is approved again.

## Resolution

Resolution is a pure, deterministic function of the source snapshots and the selections. Sources
are ordered by descending priority. For every selected server it returns exactly one status:

| Status | Reason | When |
|---|---|---|
| `resolved` | | The highest-priority file for the name is valid. |
| `hold` | `source-unavailable` | An unavailable source has a higher priority than the current winner, or no winner exists while a source is unavailable. |
| `hold` | `invalid-winner` | The highest-priority file for the name is invalid (fail closed; a valid lower copy is not used). |
| `hold` | `pending-approval` | The winner comes from a Git source and its `definition_hash` is not approved for that source and URL. |
| `hold` | `risk-not-accepted` | The winner is approved but has audit findings without an acceptance of the current findings hash. |
| `revoked` | | The winner's (source, server) was revoked, also when that winner is invalid; or a revoked marker sits on an unavailable source ranked above the winner; or no source offers the name and a source carries a revoked marker for it, also a source id that is no longer a registered Git source. Sync removes an owned entry. |
| `not-offered` | | No source offers the name and no source is unavailable. |

A revoked marker is checked first, then `source-unavailable`, then `invalid-winner`, and the rest
of the approval gate last. A held
or revoked winner shadows lower-priority definitions; nothing falls through. `config.toml` keeps selections unique; if
the resolver is given duplicate selections of a server anyway, it keeps the one whose harness list
sorts first, independent of the input order. `sync` turns `hold` into its *Held* operation (keep the
existing managed entry unchanged); for an entry dalo-mcp does not own nothing is planned. A `revoked`
server is not desired, so sync removes its owned entries.

## Override validation

`resolve` and `sync` run a `validate` step between the source scan and the resolver. Parsing stays
adapter-agnostic; `validate` checks each valid definition's `harness.<id>` table against that
adapter's allow-list, per-key types and ranges, and per-key transport restrictions. A definition
that breaks it becomes invalid with the rule `override-key` (a key that is not allowed),
`override-type` (a wrong type or a value outside its range), `override-transport` (a key that is
not valid for the definition's transport) or `override-tool-name` (an unacceptable tool name under
`harness.codex.tools`), reported by line, column and field path. The resolver
then reports `invalid-definition`, and `invalid-winner` for a selected server: the server is held
for every harness, Claude Code included (fail closed). Because `resolve` and `sync` run the same
step, they agree, and dalo-mcp never writes a value that makes Codex refuse to load its whole
configuration.

The type check reads the TOML kind as written, so a datetime is never accepted as a string. A key
that is not on the allow-list is not echoed in the field path unless it is one of the deliberately
excluded keys.

The `harness.codex` allow-list:

| Key | Type | Transport |
|---|---|---|
| `cwd` | absolute path string (starts with `/`; no `~`) | stdio only |
| `enabled`, `required` | boolean | any |
| `startup_timeout_sec`, `tool_timeout_sec` | non-negative integer or float of seconds, at most `31536000` (365 days) | any |
| `enabled_tools` | non-empty array of strings | any |
| `disabled_tools` | array of strings | any |
| `default_tools_approval_mode` | one of `auto`, `prompt`, `writes`, `approve` | any |
| `tools` | table of tool tables; each holds `approval_mode` (one of `auto`, `prompt`, `writes`, `approve`) | any |

These restrictions follow Codex 0.165.0, which refuses to load a configuration with `cwd` on a
streamable HTTP entry, or with a timeout it cannot convert into a duration (such as `1e300`). An
empty `enabled_tools` is rejected because Codex drops it when it re-saves its file, which would
turn "allow no tool" into "allow every tool"; to disable a server, use `enabled = false`.

Deliberately excluded in v1 for security reasons: `http_headers_helper` (it runs a local command)
and `experimental_environment`. An owned entry that contains them counts as drift.

### Tool approval policy

`default_tools_approval_mode` and `tools.<tool>.approval_mode` are Codex's tool approval policy.
They are stored as they are in the `harness.codex` table:

```toml
[harness.codex]
default_tools_approval_mode = "prompt"

[harness.codex.tools.web_fetch]
approval_mode = "approve"
```

**Mode semantics.** Codex resolves the mode of a tool as `tools.<tool>.approval_mode`, else
`default_tools_approval_mode`, else `auto`. The lookup uses the exact tool name the server reports.
The policy is independent of `enabled_tools` and `disabled_tools`: it does not enable or disable a
tool. The policy of a disabled tool is kept as it is, but it has no effect: Codex removes a
disabled tool from the tools the model sees and refuses a call to it before it contacts the server,
so an approval mode for it is accepted and inert.

| Mode | Codex |
|---|---|
| `auto` | The default: Codex decides from the tool's annotations and asks, for example, before a destructive tool. |
| `prompt` | Codex needs an approval decision before every call. The decision is not always a person's: a PermissionRequest hook or the automatic reviewer (`approvals_reviewer = "auto_review"`) can make it, `approval_policy = never` with full access approves the call, `never` with a restricted sandbox denies it, and `codex exec` cancels it, because it cannot ask. |
| `writes` | Codex asks before a call unless the server marks the tool read-only. It relies on the server's own annotations: Codex skips approval for any tool the server marks read-only, even one that is also marked destructive, where `auto` asks. `auto` and `writes` are therefore not ordered. |
| `approve` | Codex calls the tool without asking; only a turn with strict automatic review still sends the call to the reviewer. |

These qualifications come from the Codex 0.165.0 and 0.166.0 source (ADR 0009, appendix "Codex").
Codex offers "always allow" only for a tool whose effective mode is `auto`. For `prompt` and
`writes` it turns a session or persistent approval into a one-time approval, so it never turns a
`prompt` into `approve`. Where it writes an "always allow" is described under [Drift and take-over
of a policy](#drift-and-take-over-of-a-policy).

An explicit `auto` is not the same as an absent mode where it overrides a server default, so dalo-mcp
keeps it, on import, in the definition, in the rendering and in previews. Removing an override
returns the tool to the inherited mode; the tool stays enabled.

**Validation.** The policy validator checks in a fixed order, so each invalid definition has
exactly one rule code: the tool names (in sorted order), then the nested keys, then the shape and
the modes (the server default first, then the tools in sorted order).

- A tool name must have 1 to 128 characters from `[A-Za-z0-9_.-]` (the MCP limit) and must not look
  like a secret by the prefix, JWT or hex-run rules; the entropy rule is not applied, because
  descriptive names such as `search_documentation_by_keyword_v2` exceed its threshold. Any other
  name is `override-tool-name` (field `harness.codex.tools`; the name is never echoed). Names are
  matched exactly, a name with dots is a quoted TOML key (`[harness.codex.tools."a.b"]`), and
  protocol tool names are not normalized.
- A `tools.<tool>` key other than `approval_mode` is `override-key`. The field is
  `harness.codex.tools.<tool>.output_token_limit` for that key, which dalo-mcp does not manage (a
  native `output_token_limit` is refused as well), and `harness.codex.tools.<tool>` for any other
  key, which is never echoed.
- A `tools` or `tools.<tool>` that is not a table, a mode that is not a string, and a mode outside
  the four above are `override-type`. So is an empty `tools` or `tools.<tool>` table in a
  definition. The position is the top-level `tools` or `default_tools_approval_mode` key.
- The secret-name rule of the definition walker also applies under `tools`; for a tool name with a
  dot its error field keeps `<redacted>` instead of the quoted path.

Codex ignores an unknown nested key at runtime (only its JSON schema denies it); dalo-mcp's refusal
is deliberately stricter.

**Trust.** The policy changes what Codex asks before it acts, but it is not a secret and not a
command, so unlike `http_headers_helper` it is allowed. Every surface that shows a definition or
an entry shows the policy ([Redaction](#redaction)), a change is a drift ([Drift and take-over of
a policy](#drift-and-take-over-of-a-policy)), and a Git-source definition needs a new approval
for any change ([Approval](#approval)).

**Upgrade note.** Definitions that were held as `invalid-definition` (rule `override-key`) only
because of `default_tools_approval_mode` or `tools` become valid with this version. A definition
from a directory source (including `local`) needs no approval, so it is synced into Codex at the
next `dalo mcp sync`, and Codex then applies its policy, `approve` included. Run `dalo mcp sync
--dry-run` first: it shows the policy of every new or changed entry (`approval_policy_changes`).
Definitions from Git sources still need `approve`.

The `harness.claude` allow-list:

| Key | Type | Transport |
|---|---|---|
| `timeout` | integer milliseconds, `1000` to `31536000000` (365 days); Claude Code ignores values below one second | any |
| `oauth_callback_port` | integer port, `1024` to `65535` | any (used only with `auth.type = "oauth"`) |

Deliberately excluded: `headersHelper` and `headers_helper` (it runs a local command, like Codex's
`http_headers_helper`) and `env` (environment entries belong to the neutral definition). Any other
key is invalid. Since the Claude Code adapter exists, a definition with an unknown `harness.claude`
key, which was opaque before, is invalid too, and the server is held for every harness, Codex
included.

## Sync

`sync` writes every selected, resolved server into each harness that has an adapter (Codex and
Claude Code), at user scope. `--harness` limits it to the named harnesses (`claude`, `codex`); any
other value is a usage error (exit 2).

### Operations

For each harness, `sync` compares three things per entry name: what the resolver wants (the
*desired* entry, rendered), what the write state records, and what the harness file actually
contains.

| Operation | When | Effect |
|---|---|---|
| `add` | desired, not recorded, absent | Written. |
| `update` | the new rendering's hash differs from the recorded sent hash, and the actual hash equals the recorded read-back hash | Rewritten. |
| `remove` | not desired, recorded, the actual hash equals the recorded read-back hash | Deleted. |
| `drift` | recorded, the actual hash differs from the recorded read-back hash | Reported only (exit 1). |
| `collision` | desired, not recorded, a same-name entry exists | Reported only (exit 1). |
| `identical-collision` | a collision whose content equals the rendering | Reported only (exit 1); `--take-over` resolves it without a write. |
| `vanished` | recorded, desired, absent | Re-added, with the notice "removed outside dalo-mcp; run `dalo mcp unmanage <server> --harness <harness>` to keep it removed". |
| `held` | the resolver holds the server (`invalid-winner`, `source-unavailable`), or a recorded, still-selected server is `not-offered` | The entry is left unchanged; `reason` names why. A held server without a record plans nothing. |
| `orphaned` | recorded, not desired, absent | The record is dropped. |
| `location-changed` | the recorded file differs from the resolved one (for example after `CODEX_HOME` or `CLAUDE_CONFIG_DIR` changed); the notice names the variable | Reported (exit 1); nothing is planned for that harness until `sync --relocate`. |
| `blocked` | the rendering has an `important` gap | Not written (exit 1). |
| `unsupported` | an owned entry was rewritten in a style dalo-mcp does not edit (Codex: an inline or dotted-key table; Claude Code: not a JSON object) | Left untouched (exit 1). |
| `unchanged` | nothing to do | A changed definition hash with an identical rendering only refreshes the record. |

The planner never compares a rendered entry with the read-back entry directly, except to detect an
identical collision in adapters whose two hashes are comparable (Codex and Claude Code: yes).
Without `--take-over`, a drifted entry is never modified.

- A drifted entry that is still selected suggests `sync --take-over`. A drifted entry that is no
  longer selected (unselected or revoked) is kept, because drift is checked before a removal; its
  notice reads "changed outside dalo-mcp and no longer selected; run `dalo mcp sync --take-over <server>`
  to remove it; `dalo mcp unmanage <server> --harness <harness>` keeps it" (with ", including its
  approval policy" when the entry carries any mode, also a hidden or invalid one), because a
  take-over plans its removal. The invariant stays: a drifted entry is never modified without
  `--take-over`.
- `--take-over <server>` accepts the actual entry as owned (its sent and read-back hashes become
  the actual hash), then plans normally in the same run: an identical collision becomes
  `unchanged` without a write; any other content becomes an `update`. It applies to drift,
  collision and identical collision. A name that is neither selected nor recorded fails with
  `unknown-take-over` (exit 1), whose hint names similar selected or recorded names
  ([Suggestions](#suggestions)). Adoption reuses this operation, bound to the entry it
  previewed (see [Apply](#apply)).
- `--relocate` rewrites the recorded paths of a harness to the newly resolved file, then plans
  normally, which usually re-adds the entries. It reports that the old file still contains the
  formerly managed tables and that dalo-mcp no longer owns them; it never edits the old file.

### Drift and take-over of a policy

A change of the tool approval policy of an owned Codex entry made outside dalo-mcp is `drift` like any
other change, and so is Codex's own "always allow": when a user answers an approval prompt with
"always allow", Codex writes `mcp_servers.<server>.tools.<tool>.approval_mode = "approve"` (Codex
offers it only for tools whose effective mode is `auto`). It writes into the highest-precedence
project `.codex/config.toml` that defines the server, and only otherwise into the user
`config.toml`. A project write leaves the managed user entry unchanged: it is not drift, and the
project entry already shadows the managed one (the `shadowing` check of [Doctor](#doctor)). In the
user file, Codex appends the new `[mcp_servers.<server>.tools.<tool>]` table inside the entry's
region (verified against Codex 0.166.0, see `tests/fixtures/codex-rewrite/approval-policies/`), so
the entry stays a standard entry and is `drift`, not `unsupported`.

- **Policy-only drift** is a `drift` where the canonical actual entry and the canonical current
  rendering differ only in `default_tools_approval_mode` and `tools` (under a neutral
  `tool_policy` also `disabled_tools`). Its notice names the
  tool/mode pairs by which the actual entry differs from the rendering, as `<field>=<actual mode>`
  (for example `tools.web_fetch.approval_mode=approve`; `inherited` or `unset` where the actual
  entry has no mode; under a neutral policy `disabled_tools: <tool>: listed` or `absent`), and
  warns that a take-over discards them: "changed outside dalo-mcp in its approval policy only (<pairs>); `dalo mcp sync
  --take-over <server>` discards these modes and writes the definition's policy". It does not
  claim who made the change, because `state.toml` keeps hashes only. A drift that also changes
  another field gets the generic notice, "changed outside dalo-mcp; run `dalo mcp sync --take-over
  <server>` to accept the change"; its `approval_policy_changes` still shows the policy part.
- **Keeping an "always allow"** (a definition without `tool_policy`). `sync --take-over` rewrites
  the entry from the definition, so it reverts the mode. To keep it, add the mode to the definition
  first (`[harness.codex.tools.<tool>]` with `approval_mode = "approve"` in the definition file),
  then run `dalo mcp sync --take-over <server>`; the rendering then equals the entry. For a definition
  from a Git source this is not possible locally: the definition changes only upstream and needs a
  new approval, so a take-over discards the mode, or `dalo mcp unmanage <server> --harness codex` keeps
  the entry as it is.
- **"Always allow" under a neutral `tool_policy`.** The remedy is to change `tool_policy`, never to
  add a Codex override: a native `harness.codex.tools` next to `tool_policy` is rejected
  (`tool-policy-native-conflict`). Under a neutral policy, "always allow" can occur only where the
  effective mode is `auto`: for a tool that `tool_policy` does not list, or for every tool when
  `limit_to = ["claude"]` leaves Codex without approval rules. To keep it, set the tool to `allow`
  in `tool_policy` (with a `limit_to` that includes `codex`, or none), then run `dalo mcp sync
  --harness codex --take-over <server>`; the rendering then equals the entry. The `allow` also
  reaches Claude Code when the policy does. To discard it, take over without a change. For a
  definition from a Git source, the change is made upstream and approved, as above.
- **Hand-removed neutral `deny`.** Under a neutral `tool_policy` with managed policy ownership,
  an entry whose only difference from the current rendering is a missing `disabled_tools` element
  of a neutral `deny` (the actual `disabled_tools` is the rendered one with elements left out, in
  order, or the key is gone; canonical forms compared) is not drift: sync re-renders it as an
  `update` (fail closed), journaled and verified like any update, also in `sync --dry-run` (as
  `planned`). Its `approval_policy_changes` shows the element as `absent -> listed`, and its notice
  reads "a denied tool was removed from `disabled_tools` outside dalo-mcp and is denied again; change
  `tool_policy` to allow it". Every other difference, an added or reordered element, a changed
  `approval_mode` and any non-policy key included (also next to a missing element), stays entry
  drift, resolved with `dalo mcp sync --harness codex --take-over <server>`.
- **Not-desired servers.** A revoked or unselected server whose entry drifted gets the
  not-desired notice above and a removal preview: its `approval_policy_changes` is `drift`, with
  the actual policy as `before` and an empty `after`. `sync --take-over <server>` removes it.

### Codex local approval ownership

Use `adopt --local-policy` for a Codex user-scope entry when dalo-mcp should manage only its
connection. The definition records `[harness.codex] approval_policy = "local"`; this is dalo-mcp
ownership metadata, not a native Codex setting. The managed connection excludes
`default_tools_approval_mode` and `tools`, while Codex keeps the machine-local approval policy.
The option is refused for a project-scope Codex origin before any write, with no central or
managed-policy fallback. Claude Code is unchanged: local Codex approvals are neither shared with
nor applied to Claude Code.

The safe local-policy view includes `scope`, `machine_local`, `globally_effective`,
`applied_to_claude`, `validated`, `policy`, `layer_default`, `default_inherited`, and `tools`.
Each tool observation includes `tool`, `explicit_mode`, `layer_mode`, and `inherited_from`
(`tool`, `server-default`, or `codex-default`). Project layers may contribute policy, so a
user-layer observation is not the globally effective policy. Invalid or unsupported policy parts
are hidden and block connection sync; raw policy values and secrets are never output.

Local ownership uses the `codex-connection-v1` hash domain. Managed entries use the complete entry
hash domain. The observed policy uses the separate `dalo-mcp-codex-observation-v1` domain; these
hashes are not interchangeable. Adoption preview and apply bind the complete connection and the
observed policy to the selected entry. A changed entry, ownership metadata, source definition, or
effective source causes refusal instead of a silent ownership change.

Ownership changes require deliberate release and a fresh preview. Changing `approval_policy` in a
definition or changing source precedence is not an in-place transition: remove or adjust the
existing local/effective source definition first, then preview adoption again with the intended
ownership. `unmanage` alone is insufficient because an existing entry still blocks adoption.

### Gaps

When a definition carries something a harness cannot express, or needs a manual step, rendering
reports a gap with `field`, `severity` and `reason`. A `note` gap is informational; an `important`
gap blocks the entry. Codex `note` gaps: `auth = none` (Codex falls back to OAuth discovery), an
`oauth_supported` flag on `bearer_env` (Codex ignores it), and `client_secret_env` (a manual step,
see [Codex mapping](#codex-mapping); it is not reported once the entry has an
`oauth.client_secret`). Keys of another harness's override block that a harness cannot enforce are
reported as `important` gaps by that harness's adapter; the Claude Code adapter does this for
`harness.codex.disabled_tools` and `enabled_tools`, so such a definition is not written to Claude
Code (Codex proceeds). A Codex tool approval policy is only a `note` gap on the Claude Code side,
see [Claude Code mapping](#claude-code-mapping), which also gives the reason. For the Claude Code
gaps, see [Claude Code mapping](#claude-code-mapping).
A reserved name is an `important` gap on `name` for that harness. A `tool_policy` adds `note`
gaps for a client that `limit_to` excludes and, on Claude Code, for a dotted `deny` or `ask` (see
[Neutral tool policy](#neutral-tool-policy)).

### Write state and recovery

Before a harness file is persisted, `sync` writes a `pending` record per entry with the expected
hashes and the previous owned hashes, under the store lock. The previous hashes are the ones the
entry was planned from: after `--take-over` or `--relocate` these are the taken-over or relocated
hashes, so a failed or interrupted write never loses a take-over. After verification the records
are promoted to `owned`. If the persist or the verification fails, an `update` or `remove` reverts
to the previous owned record, and an `add` of a new entry drops its record. A `pending` record left
by a crash is settled by the next sync before planning: it is promoted when the actual hash equals
the expected read-back hash, otherwise reverted to the previous hashes; an `add` of a new entry
without previous hashes is dropped, so a same-name entry with other content is reported as a
`collision`, never owned. A `pending` record for another file than the one just read (for example
after a crash and a changed `CODEX_HOME`) is left pending; it is reported as `location-changed` and
settled once its file is read again. Ownership is never lost.

dalo-mcp checks its own edit before anything is journaled or written: the spliced text must parse,
keep the `mcp_servers` root editable, keep every entry outside the plan with its hash, and contain
exactly the planned entries. Otherwise the harness fails with `harness-edit-failed` (exit 3) and
nothing is written.

The Codex adapter journals all operations at once before its single persist. The Claude Code
adapter writes through the `claude` CLI one operation at a time, journals each intent right before
its call, and reports a separate outcome per entry: `applied` (the record is promoted),
`failed` (the pending record is settled against the file: reverted, dropped or, when the write did
take effect, promoted), `rolled-back` or `lost` (see
[Claude Code mapping](#claude-code-mapping)), or a `drift` found right before a removal. A harness
with a failed entry has the status `failed` and carries the most severe entry error; the other
entries keep their own outcomes.

Every record carries a provenance marker (`written` in `state.toml`): it is set when dalo-mcp's own
write is promoted and cleared by `--take-over` (and by adoption). The Claude Code adapter rolls
back only entries with the marker, so foreign content never reaches a command line.

A record also keeps what outlives its hashes: the adoption provenance (`adopted_from`,
`replaced_fields`) and the vanish history (`vanish_count`, `last_vanish`). Take-overs, refreshes,
writes and settlements carry them over; only a dropped record loses them. `vanish_count` grows by
one whenever a `vanished` re-add is promoted (right after the write, or when a `pending` re-add is
settled) and is never reset; doctor warns from 2 on.

### Dry run and lock

`sync` and `unmanage` fail on an uninitialized store before locking. `sync` holds the store lock
for the whole run. `sync --dry-run` takes no lock, writes neither `state.toml` nor a harness file,
creates no file or directory, and treats a settled `pending` record as owned for planning only.
`unmanage --dry-run` only reports.

### Output rules

Sync output (text, JSON and errors) names only the harness, scope, file path, entry name,
operation, outcome, hold reason, gaps and positions, plus the hashes of owned entries: plain
(`hash`) only for an entry dalo-mcp wrote itself (`written`), keyed (`display_hash`) for a taken-over
one (see [Display hashes](#display-hashes)). It never contains field values, plain hashes of
foreign or unowned entries, child process output, or `toml_edit` or `serde_json` error text.
Shadowing notices name the entry and the project path only.

The one documented exception is the Codex tool approval policy of an entry (`approval_policy_changes`
in JSON, `approval policy (<kind>): <field>: <before> -> <after>` lines in text, an absent tool
mode shown as `inherited` and an absent server default as `unset`): the validated, non-secret
modes (`auto`, `prompt`, `writes`, `approve`) and the tool names accepted by the [tool name
rules](#tool-approval-policy). A mode outside the enum, an unknown nested key and an unsafe tool
name are never shown; the field paths of such parts are listed in `hidden` of `before` and `after`
(text: `not shown: <paths>`). A shown policy that
contains `approve` adds the line "`approve`: Codex calls these tools without asking for approval."
to the text output. Under a neutral `tool_policy`, the exception also covers the accepted tool
names of Codex's `disabled_tools` (`disabled_tools` and `deny_changes` of `approval_policy_changes`).

The second documented exception is the Claude Code permission rules of an entry
(`permission_rule_changes`, see [`permission_rule_changes`](#permission_rule_changes)): only the
forms dalo-mcp derives for a managed server, `mcp__<server>__<tool>` for a tool of its policy and, in
a conflict, `mcp__<server>` and `mcp__<server>__*`, plus the user settings path and a refusal code.
Every other element of a settings file appears only as a count. `widening` names only a harness and
a target id. The `note` gaps of a `tool_policy` name accepted tool names and the Claude Code rules
they render. A harness notice names a project settings file that cannot be read by its path.
Nothing else of an entry's content is shown.

### Sync exit codes

| Exit | When |
|---:|---|
| 0 | Everything was applied, unchanged, held or re-added after `vanished`, or the harness is not present. `note` gaps do not change the code. |
| 1 | `sync-blocked`: at least one entry is blocked by drift, a collision, a location change, an unsupported entry or root style, or an `important` gap; `harness-cli-failed`: a harness CLI call of an entry failed; `harness-no-neutral-dir`: no neutral working directory for a harness CLI, so nothing was run for that harness. |
| 3 | `harness-file-changed`, `harness-config-invalid`, `harness-edit-failed`, `harness-verify-failed`; also `state-corrupt` and `schema-unsupported` for `state.toml`; `adopt-entry-changed` in the scoped sync of an adoption (an entry changed after adopt checked it). |
| 4 | An environment problem (`io-error`, `home-unset`, `harness-path-not-utf8`, `harness-cli-not-found`, `harness-cli-timeout`). |

Across harnesses the highest-priority code wins, in the order 3, 4, 1, 0. Global errors
(`store-locked`, `config-corrupt`, `state-corrupt`, `lock-corrupt`, `approvals-corrupt`, an
uninitialized store, `unknown-take-over`) abort before any harness is touched; they carry no
`data`.

## Unmanage

`unmanage <server> [--harness claude|codex]` removes the server's write-state records (without
`--harness`: for every harness with a record) and drops those harnesses from the server's
selection. The harness entries are left as they are, so the next sync reports no collision.

- For Claude Code (`--harness claude`, or no `--harness`), it also releases the server's
  permission-rule records ([`tool_policy`](#neutral-tool-policy)), owned or pending, without
  writing: the `allow`, `ask` and `deny` rules stay in the user `settings.json` as manual rules. The
  report names every rule left behind (`rules_left_behind`), because a leftover `allow` also applies
  to a later server with the same name. Rule records alone (without an entry record) are enough
  to unmanage a server for Claude Code. `--harness codex` leaves them alone.

- A selection of `all` becomes an explicit list of the known harnesses (`claude`, `codex`) minus
  the unmanaged ones; the conversion is reported. An empty result removes the selection.
- Ownership removal and its recovery intent are saved before the selection is written. A crash
  leaves a retryable release; overlapping mutating sync is blocked until recovery completes,
  so the native entry cannot be removed or reclaimed. See [recovery details](#unmanage-1).
- A server without a record fails with `not-managed` (exit 1); its hint names similar recorded or
  selected names ([Suggestions](#suggestions)). An unknown `--harness` value is a usage error
  (exit 2).

## Discovery

dalo-mcp writes user scope only, but it reads every scope a harness loads, so it can show what is
already configured. Discovery is read-only: it opens no file for writing, runs no harness CLI and
creates nothing. Each scope is read on its own; a file that cannot be read is that scope's error
(by path and position only) and never hides the other scopes.

- **Current repository**: the nearest ancestor of the working directory (itself included) that
  holds `.git` (a directory, or a file for worktrees and submodules), otherwise the working
  directory. No `git` process is run.
- **Repository files** (`.mcp.json`, `.codex/config.toml`, Claude Code project settings files)
  are read through the same size-capped, no-follow open as definition files: a symlink, a
  non-regular file or a file over 1 MiB is that scope's `harness-config-invalid` error. The Claude
  Code user settings file follows a symlink one hop (see the project approval below).
- **Absent** means not found (or a parent that is not a directory). Any other error while looking
  for a file, such as a directory that cannot be searched, is not absence: for a harness or
  repository file it is that scope's `io-error`, for a settings file the approval is `unknown`,
  and a local-scope project path is not reported as orphaned.

| Harness | Scope | File | Read |
|---|---|---|---|
| Codex | `user` | `$CODEX_HOME/config.toml` | every entry, as for sync |
| Codex | `project` | `.codex/config.toml` of every directory from the repository root down to the working directory, root first | every entry, with the root's trust |
| Claude Code | `user` | the configuration file (see [Location and presence](#location-and-presence-1)) | every entry, as for sync |
| Claude Code | `local` | `projects.<path>.mcpServers` of the configuration file, one scope per project path | entry names and the project path only; never values (ADR 0005). A path that no longer exists is *orphaned* |
| Claude Code | `project` | `<repository>/.mcp.json` | every entry, with its approval |

**Codex project trust** (verified against Codex 0.165.0 with isolated `HOME` and `CODEX_HOME`,
through `codex mcp list --json`): Codex loads the `.codex/config.toml` layers only when the user
configuration trusts the repository root, `[projects."<root>"] trust_level = "trusted"`, keyed by
the root, not by a subdirectory. Without the key, or with `"untrusted"`, they are ignored. One
unparsable layer makes Codex fail as a whole. dalo-mcp reports the trust as `trusted`, `untrusted`
(also for an absent key) or `unknown-trust` (any other value, or an unreadable user
configuration).

**Codex layers are deep-merged** (verified against Codex 0.166.0 with a trusted project, through
`config/read` of `codex app-server` in isolated homes; the earlier statement that a project entry
replaces a user entry of the same name was wrong). A project entry of the same name merges into
the user entry key by key, `tools` tables included. dalo-mcp reads each layer as its own scope and
does not merge them, which has these consequences for the [tool approval
policy](#tool-approval-policy):

- A trusted project entry can add a policy to a managed user entry: a project entry with only
  `tools` adds its tool modes to the user entry.
- A user policy, including `approve`, also applies to a same-name project server that has another
  URL or command: a user `tools.<tool>.approval_mode` applies to the project server's URL.
- When the project layer defines the server, Codex writes an "always allow" answer into the project
  layer, not into the user `config.toml`; dalo-mcp does not see it there. dalo-mcp reports these cases
  only through `shadowed_in` (see [Inventory](#inventory)); they are not drift.
- A user `url` next to a project `command` of the same name makes Codex refuse to load the whole
  configuration (`url is not supported for stdio`), so `codex mcp list` fails.
- The inventory verdict `duplicate` across scopes compares the `core_hash` and does not compare
  approval policies (see [Inventory](#inventory)).

No mechanism beyond `shadowed_in` is added for these limits; review project-level `.codex/config.toml`
files like any repository file that is trusted.

**Claude Code project approval** (verified against Claude Code 2.1.312 with isolated `HOME` and
`CLAUDE_CONFIG_DIR`, through `claude mcp list` in a temporary project with a `.mcp.json` stdio
server; no login, no network server; this covers the approval rules only, the version the
adapter writes against stays `2.1.310`, see [Doctor](#doctor)): an `.mcp.json` entry is loaded
only when approved. The keys
are `enabledMcpjsonServers`, `disabledMcpjsonServers` (arrays of names) and
`enableAllProjectMcpServers` (a boolean). They count from the user settings
(`$CLAUDE_CONFIG_DIR/settings.json`, else `$HOME/.claude/settings.json`) always, and from the
project's `.claude/settings.json`, `.claude/settings.local.json` and the legacy keys of the project
entry in the configuration file only once the workspace is trusted (`hasTrustDialogAccepted =
true` in `projects.<path>`); Claude Code moves the legacy keys into `.claude/settings.local.json`
on its next run. The project is Claude Code's working directory, so dalo-mcp uses its own. A
disabled name wins; an entry that is neither enabled nor disabled is pending. dalo-mcp reports each
entry's `approval` as `approved`, `disabled`, `pending` or `unknown` (a settings file that cannot
be read, an empty `CLAUDE_CONFIG_DIR`, or an unreadable configuration file), and the scope's trust
as `trusted`, `untrusted` or `unknown-trust`. Only these keys are deserialized; every other key of
a settings file, such as `env`, is skipped unread. Managed settings are not read; they can change
the outcome without dalo-mcp seeing it. The user settings file is read through the permissions
writer's own read (ADR 0009, question 10): a symlinked `settings.json` is followed one hop, with the
writer's refusals (a dangling link, a chain, a `settings.local.json` or another `.claude` directory
as the target) and its 1 MiB cap, so a dotfile-managed user settings file no longer makes every
approval `unknown`; a refused file still does. The project settings files stay no-follow.

### Import

Every value-read entry is also imported into a neutral candidate definition, the inverse of the
rendering ([Codex mapping](#codex-mapping), [Claude Code mapping](#claude-code-mapping)). The
candidate is not validated yet; [adoption](#adoption) validates it.

- Every env and header literal becomes a variable reference: an env literal a forward of the same
  key name; a literal `Authorization: Bearer <token>` header `bearer_env`, any other literal header
  `header_env`, each with a proposed variable (`<SERVER>_TOKEN`, `<SERVER>_<HEADER>`, upper case,
  other characters turned into `_`). Server and header names are normalized separately. If the
  normalized header starts with the normalized server name followed by `_`, it is used unchanged;
  otherwise the normalized server name is prepended. Thus `x` plus `X-Api-Key` proposes
  `X_API_KEY`, while `context7` plus `CONTEXT7_API_KEY` stays `CONTEXT7_API_KEY`; the rule applies
  once and does not recursively strip prefixes. Each is listed as a *replaced* field (field, kind,
  variable), never with its value. The variable is shown as `<redacted-key>` when it does not look
  like a name (see [Redaction](#redaction)).
- Any name the definition would carry passes one name check, whether it comes from a literal, a
  forward or a reference: every env key (a replaced literal's, a Claude Code `${NAME}` forward's, a
  Codex `env_vars` name), every header name (literal or referenced, Codex `env_http_headers`
  included), and every variable a header or bearer token reads (Claude Code `${VAR}` in a header,
  Codex `env_http_headers` values and `bearer_token_env_var`). A name that does not look like a
  name, and an env key or variable that is not a valid variable name, is not imported: the field
  (shown as, for example, `env.<redacted-key>`, `headers.<redacted-key>`, `env_vars[0]`,
  `bearer_token_env_var`) is an `invalid-name` gap, because the definition would carry the name.
- A Claude Code value `${NAME}` or `${NAME:-}` under the env key `NAME` is a forward. Declared
  *normalizations*: `empty-default` (`${NAME}` is rendered as `${NAME:-}`), `default-dropped` (a
  header `${VAR:-}` is rendered as `${VAR}`), `scopes-sorted` (OAuth scopes are rendered sorted and
  deduplicated), `env-vars-sorted` (Codex `env_vars` are rendered as names, sorted and
  deduplicated).
- Codex's preserved keys (`oauth.client_secret`, `oauth.callback_url`, `oauth.callback_port`) are
  not literals to replace; they stay harness-local.
- The Codex tool approval policy (`default_tools_approval_mode`, `tools`) is imported through the
  same validator as a definition's ([Tool approval policy](#tool-approval-policy)). A nested key
  other than `approval_mode` is an `unknown-key` gap, `tools.<tool>.output_token_limit` included
  (dalo-mcp does not manage it; adoption refuses the entry); a wrong shape or a mode outside the four
  is an `invalid-value` gap; a tool name that is not 1 to 128 characters from `[A-Za-z0-9_.-]` or
  looks like a secret is an `unsafe-tool-name` gap on `tools`. The gap field names the known path
  (`tools.<tool>.approval_mode`, a name with dots quoted) and never echoes an unknown key or an
  unsafe name. An empty `tools` or `tools.<tool>` table has no effect (an absent `approval_mode`
  inherits) and is dropped as the declared normalization `approval-policy-empty`, so the stored
  definition never carries it. Tool names are matched exactly and never normalized.
- *Import gaps* name a field and a reason, never a value: `local-scope`, `scope-unreadable`,
  `not-found`, `not-an-object`, `unsupported-style` (an inline or dotted Codex entry),
  `unknown-key`, `excluded-key` (`headersHelper`, `http_headers_helper`,
  `experimental_environment`), `invalid-value`, `missing-transport`, `sse-transport`,
  `multiple-headers`, `header-with-oauth`, `renamed-forward` (`${OTHER}` under `NAME`),
  `forward-default` (`${VAR:-default}`), `embedded-variable` (variable syntax inside a longer
  value, also in `command`, `args` and `url`), `env-source` (a Codex `env_vars` entry whose
  source is not `local`), `unsafe-tool-name` (see below) and `invalid-name` (see above). A key name that does not look like a name
  is shown as `<redacted-key>`.

## Inventory

`dalo mcp inventory [--harness claude|codex]...` lists every discovered scope of every harness (or the
given ones) with its entries. It is read-only (no lock, no writes, no `.hash-key`, no harness CLI)
and exits 0, also when a scope cannot be read; global errors (a corrupt `config.toml`,
`state.toml`, `lock.toml` or `approvals.toml`) fail as usual. On a store that is not initialized everything is `unmanaged`, with a
notice.

**Classes.** User-scope entries are classified by a read-only run of the sync planner against the
write state (held servers are left out, so their records classify by content). The class says who
owns an entry and whether it changed, not what the next sync does with it: the owned entry of a
server that is held (`pending-approval`, `risk-not-accepted` or another hold reason) or `revoked`
stays `managed` while it is unchanged. [`status`](#status) shows the hold reason, `revoked` and the
next operation (`held` or `remove`).

| Class | Meaning |
|---|---|
| `managed` | Owned by dalo-mcp and unchanged since it was recorded. |
| `drifted` | Owned, but changed outside dalo-mcp. |
| `unmanaged` | Not owned by dalo-mcp; every project-scope entry. |
| `vanished` | Owned, but no longer in the harness file. |
| `pending` | A write of dalo-mcp was interrupted; the next sync settles it. |
| `location-changed` | Owned at another file (after `CODEX_HOME` or `CLAUDE_CONFIG_DIR` changed). |
| `local` | A Claude Code local-scope entry, by name only: never hashed, compared or adopted. |

**`shadowed_in`** lists, for a user-scope entry, the narrower scopes with the same name that win in
their project: a Claude Code local-scope entry (`local`, with the project path), an `.mcp.json`
entry that is not disabled and a Codex project layer that is not untrusted (`project`, with the
repository root).

**Same name in several scopes.** A name found in more than one value-read scope (user and project
scopes of both harnesses; local scope is names only) gets a verdict: `duplicate` when every import
has an equal `core_hash` and the same replaced literals, `conflict` when they differ, and
`undetermined` when one cannot be imported (within one harness, equal entry hashes still make a
`duplicate`). The `core_hash` and the literals are compared in memory and never output. The
`core_hash` does not cover the override tables, so the verdict does not compare Codex approval
policies across scopes: a user and a project entry that differ only in their policy are a
`duplicate`. Codex deep-merges its layers, see [Discovery](#discovery).

**Hashes** follow [Display hashes](#display-hashes).

## Adoption

`dalo mcp adopt <harness>:<scope>:<name>...` takes existing harness entries over as dalo-mcp
definitions. Entries with the same name become one definition, written to
`local/servers/<name>.toml` of the built-in `local` source and selected for exactly the harnesses
whose entries are adopted. The scope is `user` or `project` (`local` is always refused). Several
names can be adopted in one run.

With `--local-policy`, `definition.policy_ownership` is `local` and
`definition.approval_policy` is `null`: observed local approval values are not desired policy.
The managed connection uses `codex-connection-v1`; ordinary ownership is `managed` with the
complete entry hash domain. A Codex project origin is refused before writes with
`local-policy-user-scope-only`.

Literal header proposals use the same normalization as [Import](#import): server and header names
are uppercased under the ASCII rule and non-alphanumeric characters become `_`; a normalized
header already beginning with the normalized server plus `_` is reused, otherwise the server is
prepended. The delimiter is required, the comparison is case-insensitive through normalization,
and the check is performed only once. For example, `x` plus `X-Api-Key` becomes `X_API_KEY`, while
`context7` plus `CONTEXT7_API_KEY` remains `CONTEXT7_API_KEY`. `Authorization: Bearer <token>`
continues to use `<SERVER>_TOKEN`.

| Flag | Meaning |
|---|---|
| `--apply` | Act instead of previewing; needs `--expect` for every entry. |
| `--expect <harness>:<scope>:<name>=<display-hash>` | Binds an `--apply` to the preview (64 hex characters). |
| `--keep-literal <NAME>` | Keep an env literal as a value (see [Literals and variables](#literals-and-variables)). |
| `--var <field>=<NAME>` | Choose the variable of a replaced header literal. |
| `--to-user-scope` | Adopt a project-scope entry into the user scope (see [Scope widening](#scope-widening)). |
| `--from <harness>:<scope>` | Choose the origin whose content wins a conflict (see [Several origins](#several-origins)). |
| `--prefer-oauth`, `--oauth-supported` | Choose OAuth for a static token (see [OAuth](#oauth)). |
| `--accept-relogin`, `--client-secret-env <NAME>` | Accept the re-login of an OAuth-capable Claude Code entry and pass its client secret (see [OAuth](#oauth)). |
| `--local-policy` | For a Codex user-scope adoption, manage only the connection and preserve machine-local approvals. Project-scope adoption is refused; the policy is not shared with Claude Code. |
| `--allow-missing-env`, `--allow-env-mismatch` | Accept a failed variable check (see [Apply](#apply)). |
| `--allow-insecure-http` | Permit a non-loopback `http` candidate and write `transport.allow_insecure_http = true`; preview and apply use the same option. It emits a cleartext warning and does not accept Git risk or approve the definition. |

A malformed entry, `--expect`, `--var` or `--from` argument, and the combination of `--prefer-oauth`
with `--oauth-supported`, is a usage error (exit 2).

### Preview

Without `--apply` (or with `--apply --dry-run`) `adopt` is read-only: no lock, no write, no
`.hash-key`. It shows, per server:

- the definition dalo-mcp would write, as a redacted view (see [Redaction](#redaction)), including
  the complete Codex `approval_policy` (server default and tool/mode pairs) and, in text, the
  `approve` warning; an opted-in non-loopback HTTP definition also shows
  `allow_insecure_http=true` and the cleartext warning;
- per origin entry: its `display_hash`, `write` (`none` when the rendering equals the entry, which
  is then taken over without a write; `update`; `add` for a project-scope origin, which adds a new
  user entry), a redacted `before` view of the entry, a redacted `after` view of the rendering, the
  native fields that differ (`changed`, names only; a tool mode is `tools.<tool>.approval_mode`,
  with a dotted tool name quoted, and an added, changed, removed mode or a return to inheritance
  is listed) and the rendering's `note` gaps (for a Codex policy on a Claude Code target, see
  [Claude Code mapping](#claude-code-mapping));
- the replaced literals (origin, field, kind, variable), the literals kept with `--keep-literal`,
  the declared normalizations, the variable gate and every refusal;
- notices: a project-scope origin that keeps its literals and shadows the adopted entry, an
  accepted variable override, a Claude Code re-login.
- with `--local-policy`, the preview also shows `policy_ownership: "local"`, desired
  `approval_policy: null`, connection-only drift hash ownership, and the safe observed user-layer
  policy with inheritance and scope caveats. The adoption receipt binds the complete connection
  and observed policy, and whole-file write guards still apply.

The successful text preview ends with the `--expect` flags that bind an `--apply` to this preview.

### Refused selections and smaller previews

Any planning refusal blocks the entire invocation: nothing is adopted and no definitions,
selections, or harness entries change, even if another requested entry is valid. This is not
automatic partial adoption. Ordinary refusal is `adopt-refused` (exit 1); existing error precedence
still applies: a changed entry is exit 3, and a missing required harness CLI is exit 4. Refused
apply can still initialize the store's `.hash-key`; this is not a promise of zero filesystem writes.

With no command-level refusals, dalo-mcp excludes whole server groups with server-wide refusals,
then removes individually refused origins. It offers the remaining nonempty, strictly smaller
selection only after independently planning that entire selection with the same options and
context. That read-only validation must have no refusals, no normal preview error (including a
missing required CLI), and complete definition, selection, and target plans. It does not search
for other subsets or resolve conflicts for you. A display hash alone does not prove eligibility.

The JSON adoption document adds `retry` (`data.retry` in the unchanged shared envelope): `null`
when no safe retry is available, otherwise an object with exactly `entries` (ordered selectors)
and `argv` (the complete fresh-preview argument vector, starting with `dalo-mcp`). For example:

```json
{ "entries": ["codex:user:tasks"],
  "argv": ["dalo-mcp", "--store", "/home/me/.dalo/mcp", "adopt", "codex:user:tasks"] }
```

Run `argv` in the **same working directory and environment**. It preserves the resolved `--store`
and relevant adoption options, never environment values, `--apply`, or old `--expect` hashes.
Text output quotes arguments for a POSIX shell. Unsafe, secret-looking, control-character, or
non-UTF-8 arguments suppress the advisory instead of being changed or exposed. Options that
become incompatible with the subset (including `--from` and replacement mappings) also suppress it.

The user chooses whether to retry. Run the suggested fresh preview, review and confirm its
smaller scope, then apply with only that preview's per-entry hashes. Omitted entries stay unmanaged
and unchanged; the new definition and selection reflect only the retained origins and harnesses.
A selected entry changed since that preview still fails with `adopt-entry-changed` (exit 3).

### Literals and variables

- Every env and header literal becomes a variable reference (see [Import](#import)): an env literal
  a forward of the same key name; a literal `Authorization: Bearer <token>` header `bearer_env`, any
  other single literal header `header_env`.
- `--keep-literal <NAME>` keeps an env literal as `{ value = "..." }`, only for env entries and only
  when the value passes `secret_value_heuristic` (`keep-literal-secret` otherwise). Header values
  are always references.
- Env literals keep their key name. A header gets a proposed variable, `<SERVER>_TOKEN` for a bearer
  token and `<SERVER>_<HEADER>` otherwise. A proposal must be a valid variable name that looks like
  a name (it is not shown as `<redacted-key>`, see [Redaction](#redaction)) and must not be a
  [credential name](#credential-names), so it works for both adapters and can be shown; otherwise
  it is refused (`proposal-invalid`, `proposal-credential-name`) and `--var <field>=<NAME>` is
  needed. `--var`
  names the native field (`headers.Authorization` for Claude Code, `http_headers.<Header>` for
  Codex), overrides any proposal for every origin of the server, and is checked the same way
  (`variable-name`, `credential-name`).
- Codex's preserved keys (`oauth.client_secret`, `oauth.callback_url`, `oauth.callback_port`) are
  not literals; they stay harness-local.

### Several origins

- `duplicate`: the origins have the same `core_hash` and the same replaced literals. Their override
  tables (each origin's own harness table) are merged. Same-name Codex and Claude Code entries
  that differ only in the Codex approval policy are a `duplicate`: the definition keeps the Codex
  policy, the Claude Code entry gets a `note` gap and its configuration and permissions stay
  unchanged.
- `conflict`: they differ. `--from <harness>:<scope>` chooses the origin whose core the definition
  takes; the other harness's entry is rewritten to that core, as the preview shows. Override tables
  are merged as for duplicates, except for a Codex approval policy: it is carried over only when
  `--from` chooses the Codex origin. If `--from` chooses another origin while the Codex origin
  carries a policy, the run is refused with `policy-origin`, because the policy would otherwise be
  dropped or applied to a different server. Without `--from` the server is refused (`conflict`). The literals of
  the other origins pass the variable gate too (see [Apply](#apply)); a literal of another origin
  that the chosen core does not carry is named in a notice, because it is unrecoverable after
  apply, and is not recorded in that origin's `replaced_fields`.
- At most one origin per harness (`duplicate-origin`). Every origin must import losslessly, also a
  non-chosen one.

### Scope widening

A project-scope origin needs `--to-user-scope` (`project-origin` otherwise). Its entry is left
where it is, because dalo-mcp writes user scope only; the adopted entry is added to the harness's
user scope (`write: add`), and the notice says that the project entry keeps its literals and
shadows the user entry in that project. A project-scope policy that contains `approve` is not
widened this way: it is refused with `policy-origin`, because a project policy would then apply
to the user scope, that is to every project. Arguments that are relative paths (`./`, `../`) are
refused (`relative-path`), and so is a user entry of the same name in that harness
(`user-entry-exists`; adopt the user entry instead).

### OAuth

- `--prefer-oauth` replaces `bearer_env` or `header_env` with `auth = oauth`; the header and its
  variable are dropped. `--oauth-supported` keeps `bearer_env` and sets `oauth_supported = true`.
  Each is refused for other auth (`prefer-oauth-invalid`, `oauth-supported-invalid`); the two
  cannot be combined (usage error).
- Taking over an OAuth-capable Claude Code entry (a remote entry with `oauth` or without headers)
  with `write: update` removes and re-adds it, which clears Claude Code's stored tokens and client
  secret. It is refused unless `--accept-relogin` is given (`relogin-required`). When the entry has
  `oauth.clientId` and the definition keeps OAuth with a client id, `--client-secret-env <NAME>` is
  also required (`client-secret-env-required`); the variable must be set and non-empty, and dalo-mcp
  passes it to `claude mcp add-json --client-secret`. dalo-mcp never proposes a `client_secret_env`
  itself. `--client-secret-env` on a definition without an OAuth client id, or with a name that is
  not a valid variable name or does not look like a name, is `client-secret-env-invalid`.

### Refusals

Any refusal blocks the whole run with `adopt-refused` (exit 1); the document lists every refusal
with the `entry` (`<harness>:<scope>:<name>`, or `null` for the server or a flag), the `field`, the
`reason` and `suggestions`, never a value. `suggestions` is empty except for `not-found`, where it
lists up to three similar entry references of the same harness and scope that pass the
[name rule](#name-rule) ([Suggestions](#suggestions)); the text output names them too. Reasons:

- every [import gap](#import) reason, among them `local-scope`, `not-found`, `unsupported-style`
  (`supported_style = false`), `unknown-key`, `excluded-key`, `multiple-headers`,
  `header-with-oauth`, `renamed-forward`, `forward-default`, `embedded-variable` and
  `sse-transport`;
- every [rule code](#rule-codes) of the candidate: it is serialized to TOML and must pass
  `parse_definition` and `validate_definition` and parse back unchanged. This covers
  `variable-syntax`, `url-scheme`, `url-query`, `url-userinfo`, `command-rule`, the secret rules on
  `args`, the URL and override strings such as Codex's `cwd` (`secret-name`, `secret-prefix`, ...),
  and the override rules;
- `name-rule`: the native name is not a neutral name (there is no renaming);
- `url-scheme`: a non-loopback `http` candidate needs the explicit
  `--allow-insecure-http` adoption flag; otherwise use HTTPS, a TLS reverse proxy, or keep the
  entry unmanaged;
- `round-trip`: the import is not lossless. The adapter's entry hash of the rendered candidate must
  equal the entry hash of the native entry after the replaced literals and the declared
  normalizations (`empty-default`, `default-dropped`, `scopes-sorted`, `env-vars-sorted`);
- `render-gap`: the rendering for a target harness has an `important` gap (a credential name, a
  reserved name, Codex's `enabled_tools` or `disabled_tools` for Claude Code);
- `relative-path`, `project-origin`, `user-entry-exists`, `harness-not-present` (no user scope to
  add a project-scope origin to), `duplicate-origin`, `conflict`, `from-unknown`;
- `policy-origin`: a Codex approval policy would be carried from where it does not apply. In a
  `conflict`, `--from` chooses another origin than the Codex origin that carries the policy; or
  `--to-user-scope` would copy a project-scope policy that grants `approve` into the user scope;
- `local-policy-user-scope-only`: `--local-policy` was requested for a Codex project origin;
  release or adjust the source and make a fresh preview instead of falling back to managed policy;
- `local-exists` (`local/servers/<name>.toml` exists), `local-unavailable`, `not-winning` (with the
  candidate in memory, another source wins the name or the resolution holds it),
  `selection-differs` (the server is selected for another harness set, `all` included),
  `already-managed` (dalo-mcp already has a record for the entry);
- `keep-literal-secret`, `keep-literal-unknown`, `var-unknown-field`, `proposal-invalid`,
  `proposal-credential-name`, `variable-name`, `credential-name`, `prefer-oauth-invalid`,
  `oauth-supported-invalid`, `relogin-required`, `client-secret-env-required`,
  `client-secret-env-invalid`;
- `variable-missing`, `variable-mismatch` (see the variable gate below);
- with `--apply`: `expect-missing` (an entry without `--expect`), `expect-unknown` (an `--expect`
  for no adopted entry).

### Apply

`--apply` requires `--expect <harness>:<scope>:<name>=<display-hash>` for every origin entry, with
the display hash of the preview. Under the store lock, in this order:

1. the harnesses are read again, and every check above runs against that fresh read, with the
   candidate in an in-memory snapshot of the sources. A display hash that differs from its
   `--expect` is `adopt-entry-changed` (exit 3); a harness CLI that a write needs and that is not on
   `PATH` is `harness-cli-not-found` (exit 4). No definitions, selections, or harness entries
   change then; existing apply-time `.hash-key` initialization still applies;
2. the definition is written to `local/servers/<name>.toml` (atomically, mode `0600`), then the
   selection to `config.toml`;
3. the entries are taken over by a scoped sync: limited to the adopted servers (other servers are
   not planned or reported, and their records stay unchanged), with each take-over bound to the
   entry hash just read (an entry that changed in between fails its harness with
   `adopt-entry-changed`, before anything is journaled).

A failure in step 3 leaves the definition and the selection in place and is reported per entry
with sync's outcomes (`outcome`, `error`). A Claude Code entry that was removed and could not be
added again (`lost`) is named with the variables to restore; the original literals were never
stored, so there is no rollback. The next sync re-adds it in reference form as `vanished`. A
take-over record of a failed write stays, so the next `sync` completes the adoption.

The adopted records carry `adopted_from` and `replaced_fields` (see [`state.toml`](#statetoml)).

**Variable gate.** Every variable that replaces a literal must be set, non-empty and equal to the
replaced literal in dalo-mcp's environment (the current shell), so the harness keeps working. This
holds for the literals of every origin, not only the `--from` one: with a conflict, a variable
that replaces different literals in two origins fails for one of them. The comparison happens in
memory; neither value is ever printed. A failed check is refused (`variable-missing`,
`variable-mismatch`, naming the origin entry and the field) unless `--allow-missing-env` or
`--allow-env-mismatch` accepts it; the output then says that the original literal of that origin
is unrecoverable after apply. The
client secret variable of `--client-secret-env` must be set and non-empty.

**Exit codes.** 0 complete; 1 `adopt-refused` or an entry failure of the scoped sync (such as
`harness-cli-failed`); 3 `adopt-entry-changed` (or another unsafe state); 4
`harness-cli-not-found` (or another environment problem). The precedence is 3, 4, 1, 0. `data` is
present on every exit after planning.

## Status

`dalo mcp status [--auth] [--harness claude|codex]... [<server>...]` shows, per harness location
(user scope) and server, what dalo-mcp wants, what it recorded and what is there. It is read-only (no
lock, no writes, no `.hash-key`) and exits 0, also when a harness file cannot be read (that
harness's `status` is `failed`, with its error). Global errors (a corrupt `config.toml`,
`state.toml`, `lock.toml` or `approvals.toml`) fail as usual; on a store that is not initialized
nothing is selected or managed, with a notice.

- **Servers**: every server selected for the harness (a `revoked` one too, also without a record)
  and every recorded one, or only the named ones (an unknown name is a notice that names similar
  selected or managed names, see [Suggestions](#suggestions)).
- **Desired**: `resolved` (with its `source`), `held` (with the hold `reason`, as in
  [Operations](#operations), including `pending-approval` and `risk-not-accepted` for a Git
  source), `revoked` (selected, but the approval of its Git-source winner was revoked; the next
  sync removes an owned entry) or `not-selected` (a record only). **Recorded**: `owned`, `pending`
  (an interrupted write) or `none`, with `adopted_from` and `vanish_count`. **Actual**: `present`,
  `absent`, or `unknown` when the harness could not be read or is not present.
- Removing `allow_insecure_http` or setting it to `false` makes a non-loopback HTTP winner
  `held` with `invalid-winner`; the already-managed entry is retained. Use `unselect` and sync,
  or revoke the applicable Git approval and sync, when removal is intended. Opting out is not an
  implicit removal.
- **Operation**: what the next sync would do for the entry, from the same read-only plan a dry-run
  sync makes (pending records settled in memory); see [Operations](#operations). `null` when the
  harness was not planned.
- **Hashes** follow [Display hashes](#display-hashes): `hash` only for a record dalo-mcp wrote itself.
- **Missing variables**: the variables a resolved definition reads (`Definition::forwarded_env`:
  stdio forwards, `bearer_env`, `header_env` and `client_secret_env`) that are unset or empty in
  the current shell; a set but empty variable counts as missing. Only names are shown. The output
  always notes that a harness launched from a GUI (a desktop app, a dock or a launcher) can see a
  different environment.
- **Cleartext HTTP**: an opted-in non-loopback HTTP definition adds an `insecure-http` notice in
  text and JSON. This is warning-only: status remains successful for directory sources and for Git
  definitions whose risk is accepted and whose definition is approved. The notice contains no
  credentials or header values.
- **Permission rules** (Claude Code): `permission_rules` reports, read-only, whether the owned
  `deny` and `ask` rules of the entry's server are still in the target's user `settings.json`
  (following a symlinked file one hop, as the writer does). A file dalo-mcp refuses is
  `cannot-verify`, never `missing`. It is not a blocking gap and does not change the next
  operation. The next sync re-adds a missing owned `deny` or `ask` in every entry state (fail
  closed), also at a recorded settings path the target no longer resolves to, and reports it in
  [`permission_rule_changes`](#permission_rule_changes); only a rule the server's `tool_policy` no
  longer sets, for an entry that syncs normally, has its record dropped instead.
- **`--auth`** adds each present entry's login state through the adapter (see the Codex and Claude
  Code [login state](#login-state)): `logged-in`, `needs-login`, `not-applicable` or `unknown` (also
  without the harness CLI). It prints a warning, on stderr and as a notice, that Claude Code's
  `claude mcp get` connects to each OAuth server.

## Doctor

`dalo mcp doctor [--auth]` runs health checks. It is read-only (no lock, no writes, no `.hash-key`).

An opted-in non-loopback HTTP definition produces the `insecure-http` check at severity `warn`.
It remains warning-only: this check alone does not make doctor fail, including after a successful
sync for a directory source or an already risk-accepted and approved Git definition.
Each check has a severity, `ok`, `warn` or `error`, a message and a hint. `doctor` exits 1 with
`doctor-failed` when any check is `error`, and carries its document as `data`; `warn` keeps exit 0.
A store that is not initialized or corrupt is reported as `error` checks instead of aborting. For
an uninitialized store the harness checks still run on the harness files, with nothing managed; for
a corrupt `config.toml`, `state.toml`, `lock.toml` or `approvals.toml` every check that needs the
store (`source-leftover`, then `harness-config` to `permission-rules`) is left out. `doctor` never
runs `git`: the `git` check only looks it up on `PATH`, and the approval state comes from the
snapshots, as for `resolve`. When discovery itself fails (such as an unknown current directory),
a `discovery` `error` check names the error, the checks that build on the harness files
(`harness-config`, `drift`, `location-changed`, `pending`, `shadowing`, `name-length`, `login`) are
left out, and `recurring-vanish` and `static-token` still run on the store. A check that finds
nothing reports one `ok`.

| Check | `warn` or `error` when |
|---|---|
| `store` | `error`: the store is not initialized, or `config.toml` is corrupt or has another schema version. |
| `state` | `error`: `state.toml` is corrupt or has another schema version. |
| `hash-key` | `warn`: `.hash-key` is missing (no display hashes); `error`: it is corrupt. |
| `lock` | `error`: `lock.toml` is corrupt or has another schema version (`lock-corrupt`). |
| `approvals` | `error`: `approvals.toml` is corrupt or has another schema version (`approvals-corrupt`); `warn`, per (source, server) and kind, with `code` `orphaned-approval`: an approval or accepted risk whose source is no longer a registered Git source with the approved URL (it applies to nothing), or a revoked marker whose source is no longer a registered Git source with the revoked URL (it still blocks the server from that source id, and while the id is not a registered Git source it still revokes the server when no source offers it). `ok` means every approval, accepted risk and revoked marker belongs to a registered Git source with its recorded URL; when `config.toml` cannot be read, the sources are unknown, and `ok` only means the file is valid (the message says the orphan check did not run). |
| `source-leftover` | Only when `config.toml`, `state.toml`, `lock.toml` and `approvals.toml` all loaded. `warn`, per id, with `code` `source-leftover`: a pin in `lock.toml` or a `sources/<id>` entry whose name passes the name rule, while no Git source with that id is registered (a `source remove` that failed after unregistering the source). The hint is `dalo mcp source remove <id>`, which finishes the cleanup; when `<id>` is registered as a directory source, the hint says to remove it with `dalo mcp source remove <id>`, run `dalo mcp source remove <id>` again to clean the Git leftover (and register the directory source again with `dalo mcp source add <path> --id <id> --priority <n>` to keep it), or replace it with `dalo mcp source add-git`. `local` and every entry failing the name rule (such as `.tmp-*`) are ignored, and a missing `sources/` holds no leftover. One `warn` with `code` `store-path-invalid` when `sources` is a symlink or not a directory, or `io-error` when it cannot be read, naming the path; nothing is scanned then. |
| `harness-version` | Per harness. `warn`: the harness CLI is not on `PATH` although the harness file exists or dalo-mcp records or selects entries for it; its `--version` is not one of the verified versions (`2.1.292 (Claude Code)`, `2.1.310 (Claude Code)`, `2.1.312 (Claude Code)`, `2.1.316 (Claude Code)`, `codex-cli 0.165.0`, `codex-cli 0.166.0`, compared exactly) and not a newer patch release (below); or the probe failed or printed no recognizable version. `ok` when the CLI is missing and nothing of the harness exists, for a verified version (`verified: true`), and for a newer patch release of the newest verified version (`verified: false`, with a note that it is not verified yet): a version of exactly three numeric parts without a suffix, with the same major and minor number as the newest verified version of that harness and a higher patch number (`2.1.317` after `2.1.316`, `codex-cli 0.166.1` after `0.166.0`; a part that overflows is no match). `verified` is `true` or `false` when a version was read, `false` also for every unverified `warn`, and `null` when none was read. |
| `git` | `warn` (`git-not-found`): a Git source is registered and `git` is not on `PATH`; read-only commands and `sync` still work from the snapshots, but `source add-git` and `source refresh` need it. |
| `discovery` | Only when it fails. `error`: the harness files could not be discovered at all (such as an unknown current directory). |
| `harness-config` | A discovered harness file cannot be read: `error` for the user scope (sync cannot plan it), `warn` for other scopes. |
| `drift` | `warn`: a managed entry was changed outside dalo-mcp. |
| `location-changed` | `warn`: a record is for another harness file. |
| `pending` | `warn`: a write was interrupted; the next sync settles it. |
| `recurring-vanish` | `warn`: a managed entry was removed outside dalo-mcp and re-added (`vanish_count`) at least twice. |
| `shadowing` | `warn`: a managed entry is shadowed by a narrower scope (see `shadowed_in` in [Inventory](#inventory)), including an adopted entry whose project-scope origin still holds its literals. |
| `static-token` | `warn`: a selected definition uses `bearer_env` with `oauth_supported = true`. |
| `insecure-http` | `warn`: a selected definition opts into non-loopback cleartext HTTP. The warning does not change doctor’s success exit status. |
| `pending-approval` | `warn`, per server: a selected server is `hold(pending-approval)` (its Git-source definition is not approved) or `hold(risk-not-accepted)` (its audit findings are not accepted); the hint names `approve` or `accept-risk` with `--dry-run`. |
| `name-length` | `warn`: an unmanaged or local-scope entry name is longer than 32 characters, so dalo-mcp cannot adopt or manage it. |
| `permission-rules` | Only when the store holds owned `deny` or `ask` rule records. Per Claude Code server, `warn`: an owned `deny` or `ask` is missing from the target's user `settings.json` (the hint: the next `dalo mcp sync` re-adds it, and only drops the record of a rule the server's `tool_policy` no longer sets for an entry that syncs normally), or the file cannot be verified (`code`: the refusal code, such as `invalid-json`, or `location-changed`: the rules are recorded for another settings file, which `status` and `doctor` do not read; the next sync still re-adds a missing owned `deny` or `ask` there, and `sync --relocate` leaves them there unowned), never reported as missing. The hint points to the `Invalid settings` section of `claude doctor`: Claude Code ignores the whole user settings file when a key fails its schema, so owned rules then have no effect. |
| `credential-names` | Never; informational: the [credential-name list](#credential-names) can be incomplete. |
| `managed-policy` | Never; informational: managed-policy deny lists can block user servers, and dalo-mcp cannot see them. |
| `login` | Only with `--auth`, per managed entry: `warn` for `needs-login` (the hint names `<cli> mcp login <name>`) and `unknown`; one `warn` when the store cannot be read or the harness files could not be discovered, so nothing was queried. |

**Version probe.** `doctor` runs `<cli> --version` (`claude`, `codex`) through the same runner as
every harness CLI call: without a shell, with the normal timeout (10 s) and output cap, from a fresh
temporary directory (removed afterwards), with `DISABLE_AUTOUPDATER=1` and the resolved `HOME`,
`CODEX_HOME` and `CLAUDE_CONFIG_DIR`. Its output is parsed only: a version is shown only when it has
the shape of a verified version (the same text around a numeric version token); anything else is
reported as unrecognized and never printed. A failure names the exit status or `timeout` only.
Every check object carries `verified`: `null` on every check except a `harness-version` check that
read a version, so a tool that needs a verified harness reads `verified`, not the severity.

## Next

`dalo mcp next` recommends one next step: one action, one reason and at most one command. It reads
what `status` reads, once: the store, the source snapshots and the harness files. Only when the
adoption rule (13) is reached is the inventory read separately, which loads the store and the
resolution again. It is read-only (no lock, no writes, no `.hash-key`), never runs a harness CLI
or `git`, works on an uninitialized store and exits 0 whenever the store can be read; a store
file that cannot be read fails with the error codes and exit class of `status`.

The first matching rule wins; with several matching servers in one rule, the first by name:

| # | When | `action` | `command` |
|---:|---|---|---|
| 1 | The store is not initialized. | `init` | `dalo mcp init --dry-run` |
| 2 | A record is `pending` (an interrupted write). | `sync` | `dalo mcp sync --dry-run` |
| 3 | A harness location is `failed`, `location-changed` or `unsupported`, or an entry would be `drift`. The reason names the file or the server. | `doctor` | `dalo mcp doctor` |
| 4 | An entry would be `collision`, `identical-collision`, `blocked` or `unsupported`. | `inspect-sync` | `dalo mcp sync --dry-run` |
| 5 | A selection is held as `invalid-winner` or `source-unavailable`. | `resolve` | `dalo mcp resolve` |
| 6 | A selection is `not-offered` and looks like a typo of an offered name: within the edit limit of [Suggestions](#suggestions), and not a name that only extends or shortens it (a prefix-only match does not count). The reason names the suggestions. | `check-name` | `dalo mcp unselect <server> --dry-run` |
| 7 | A selected server waits for approval. | `approve` | `dalo mcp approve <server> --source <id> --dry-run` |
| 8 | A selected server's audit findings are not accepted. | `accept-risk` | none; the reason holds `dalo mcp accept-risk <server> --reason "<why>" --dry-run` |
| 9 | The next sync would `add`, `update` or `remove` an entry, re-add a `vanished` one or drop an `orphaned` record. | `sync` | `dalo mcp sync --dry-run` |
| 10 | A selected server reads variables that are unset or empty in this shell. The reason names them (never values) and says that only this shell was checked. | `set-variables` | none |
| 11 | A selection is `not-offered` and is no likely typo (rule 6): a deliberate early selection such as `linear2` next to an offered `linear`, or `github-enterprise` next to `github`, does not block the rules before this one. | `not-offered` | `dalo mcp source list` |
| 12 | Nothing is selected, but a source offers servers. | `select` | `dalo mcp select --all-from <id> --dry-run` when one source offers servers, else `dalo mcp source list` |
| 13 | Nothing is selected or offered, and an unmanaged user-scope entry's name passes the name rule. | `adopt` | `dalo mcp adopt <harness>:user:<name>` |
| 14 | Nothing is selected, offered or adoptable. The reason points to "Start fresh" and "Subscribe to a team repository" in the getting-started guide, and to `dalo mcp inventory` when a project scope has entries. | `add-source` | none |
| 15 | Something is selected, and every harness a resolved selection targets (within its `--harness` choice) is `not-present`. The reason names those harnesses and says to check that the harness is installed and on `PATH`. | `doctor` | `dalo mcp doctor` |
| 16 | Otherwise. | `none` | none; the reason is "nothing to do" |

- A printed command holds only values that pass the [name rule](#name-rule); a command that would
  need another value, or free text, is not printed. When the call used `--store <path>`, every
  printed command (and the templates in a reason) carries the same `--store`, shell-quoted.
  When that path is not valid UTF-8, no command is printed and the reason holds no template or
  command pointer (rule 8 says to accept the findings with your own reason, rule 14 names the
  inventory command); the reason still names the action. Project-scope entries never appear in a
  command.
- The inventory is read only when rule 13 is reached; when it cannot be built (for example
  without a current directory), the rule is skipped.
- In text mode `next` prints `next: <command>` and `why: <reason>`, or `next: <reason>` when there
  is no command.

## Uninstall

`dalo mcp uninstall [--apply] [--purge [--follow-store-link] [--include-local-repo]]` stops managing every harness entry.
Without `--apply` it is a read-only preview (no lock, no writes); `--apply --dry-run` equals the
preview. Under the store lock, `--apply` first settles `pending` records as sync does, then plans
every record as no longer desired and gives it one action:

| Action | When | Effect |
|---|---|---|
| `remove` | dalo-mcp created the entry (`written`, not adopted) and it is unchanged | removed through a scoped sync (Remove), limited to these entries |
| `release` | the entry was adopted (`adopted_from`) or taken over without a write | ownership dropped as by [`unmanage`](#unmanage); nothing is written, the entry keeps dalo-mcp's last rendering, and the output lists the variables it reads instead of the replaced literals |
| `forget` | the entry is gone (or the harness is not present) | the record is dropped |
| `drifted` | changed outside dalo-mcp | left, record kept unless `--purge`; exit 1 |
| `location-changed` | recorded for another file | left, record kept; exit 1; blocks `--purge` |
| `unsupported` | written in a style dalo-mcp does not edit | left, record kept unless `--purge`; exit 1 |

- The harnesses of removed, released and forgotten entries leave their selections (an `all`
  selection becomes an explicit list, as for `unmanage`); selections of entries that are left stay.
  Records are released before the selections are written, and a removal's selection is dropped
  before its scoped sync, so a crash in between never removes an entry dalo-mcp did not create.
- A Claude Code harness with a `remove` and no `claude` on `PATH` fails with
  `harness-cli-not-found` (exit 4): nothing is removed there, and `--purge` is blocked. A harness
  whose file cannot be read keeps its records and blocks `--purge`.
- **Permission rules** ([`tool_policy`](#neutral-tool-policy)): uninstall removes only the Claude
  Code rules dalo-mcp owns, never manual rules (an identical manual rule or a hand-made duplicate of
  an owned one stays). It removes the owned rules of every server whose Claude Code entry is
  removed, released or forgotten, and of every server that holds rule records without an entry
  record, through the same scoped sync as the removals and in its write order (an owned `allow`
  before the entry step, `deny` and `ask` after the removal verified); such a server also leaves its
  Claude Code selection. An array dalo-mcp inserted and that becomes empty is removed; the file, the
  `permissions` object and a pre-existing array are kept. The rules of an entry that is left
  (`drifted`, `location-changed`, `unsupported`, or a removal without `claude` on `PATH`) stay with
  it. The entry notice states it (`its owned permission rules are removed (removed permission rules
  fall back to Claude Code's own prompting)`, or `... are kept with it`), a harness notice names the
  servers without an entry record, and the `sync` document carries every rule in
  [`permission_rule_changes`](#permission_rule_changes). A refused settings file blocks those
  entries (`claude-settings-refused`, exit 3): the entry and its rule records stay. Rules recorded
  at a settings path other than the target's current one (after a moved `CLAUDE_CONFIG_DIR`) are
  not removed: they stay frozen at the recorded path, recorded, and keep `--purge` blocked. The
  notice says so instead of "removed": `its owned permission rules recorded at <path> are kept:
  they stay frozen at the recorded path and block `uninstall --purge` until `dalo mcp unmanage
  <server> --harness claude` releases them` (for a server without an entry record as a harness
  notice, prefixed with `` `<server>` (no entry record): ``).
- **Rule records block `--purge`**: while any target holds permission-rule records (the default
  targets of a v2 store and a v1 store included), or a named target holds selections or records,
  `--purge` is refused with `target-invalid` (`target-purge-blocked`, exit 3) before anything is
  written, in the preview and the apply alike; the purge would delete the only record that dalo-mcp
  owns those rules. The check runs under the store lock. Run `dalo mcp uninstall --apply` first,
  which removes the owned rules; records that remain, for example behind a refused settings file,
  keep blocking the purge.
- **`--purge`** runs last and only when nothing blocks it (`purge.blocked`: `location-changed`,
  `harness-cli-not-found`, `harness-failed` for a failed harness or removal, `store-root-symlink`,
  `local-is-git`). It deletes only the known store entries (`config.toml`, `local`, `state.toml`,
  `.hash-key`, `lock.toml`, `approvals.toml`, `sources`, then `.lock`) inside the resolved store
  root, then the root itself when it is empty. A symlink among them is unlinked, never followed,
  and nothing inside `local/` is followed either. Directory sources live outside the store and are
  never touched; Git clones under `sources/` are deleted (they can be cloned again). Drifted and
  unsupported entries stay in their harness, and their records go with `state.toml`.
- **A `local/` that is a Git repository** (`local/.git` exists, as in the
  [multi-machine flow](#several-machines)) can hold unpushed work. Without `--include-local-repo`,
  `--purge` is blocked (`local-is-git`, exit 1) with a warning naming it; with it, a warning names
  the repository and it is deleted with the store. A `local` that is a symlink is only unlinked,
  whatever its target is (a Git repository included): it never blocks the purge, `local_is_git` is
  `false`, and a warning names the target that stays.
- **Skill folders are not part of the uninstall.** `uninstall` and `uninstall --purge` never
  touch the skill folders of the [Assistant](#assistant) commands (and `--purge` does not remove the
  skill). Removing dalo-mcp's own skill folders is the separate step `dalo mcp assistant uninstall`.
- **A symlinked store root** is purged only with `--follow-store-link`: without it `--purge` is
  blocked (`store-root-symlink`, exit 1) with a warning naming the link target; with it a warning
  names the target, the known entries inside the target are deleted, and the link and the target
  directory are left.

**Exit codes.** 0 complete; 1 `uninstall-incomplete` (entries left), `purge-blocked` (also
`local-is-git`), or an entry
failure of the scoped sync; 3 an unsafe state (such as `harness-config-invalid`); 4
`harness-cli-not-found` or another environment problem. The precedence is 3, 4, 1, 0. `data` is
present on every exit after planning, also when the apply stops at an error (such as a store
write that fails): the error is the aggregate error, and every step sets the outcomes of its
entries as soon as it ends, so earlier steps keep theirs (`applied`, and the `sync` document of
each harness whose removals ran). Entries whose outcome is still `planned` were not changed,
entries `failed` were in the step that stopped and may be partly done, the purge did not run, and
a notice says so. Global errors (an uninitialized
store, the lock, a corrupt `config.toml`, `state.toml`, `lock.toml` or `approvals.toml`) carry
none; they are checked before anything is written, so a corrupt `lock.toml` or `approvals.toml`
(which the scoped removals resolve through) stops the preview and the apply alike, with the store
and the harness files unchanged.

## Assistant

The dalo-mcp agent skill (`skills/dalo-mcp/` in the repository: `SKILL.md`, `agents/openai.yaml` and
`references/*.md`) is embedded in the binary through an explicit file list and stamped with the
crate version. The preferred delivery is Dalo, which links the skill from this repository; the
`assistant` commands are the fallback when Dalo does not deliver it. They never read or write MCP
harness configuration or the store. The skill's commands, flags, JSON field paths and values are
checked against the CLI, its real output and this reference by `tests/skill_lint.rs`.

**Folders.** dalo-mcp writes the skill into one folder per harness (verified with Claude Code 2.1.312
and Codex 0.165.0):

- Claude Code: `$CLAUDE_CONFIG_DIR/skills/dalo-mcp` when `CLAUDE_CONFIG_DIR` is an absolute path,
  otherwise (unset) `$HOME/.claude/skills/dalo-mcp`. Claude Code does not read `~/.claude/skills`
  while `CLAUDE_CONFIG_DIR` is set. A set but empty value makes Claude Code read `skills/` relative
  to its working directory, and Claude Code resolves a relative value against its own working
  directory, which dalo-mcp cannot know. Both make the folder unknown: `target-unknown`, and nothing
  is done for Claude Code (`claude-target-unknown`). dalo-mcp does not expand `~` here: a value
  starting with `~` is relative, so it is `target-unknown` too. This fails closed on purpose and
  differs from the [Claude Code configuration file](#location-and-presence-1), which expands a
  leading `~` to `HOME` and resolves a relative value against dalo-mcp's current directory.
- Codex: `$HOME/.agents/skills/dalo-mcp`. Codex also reads `$CODEX_HOME/skills` (and lists a copy
  there next to one in `~/.agents/skills`, by the same name), so `$CODEX_HOME/skills/dalo-mcp` and
  `$HOME/.codex/skills/dalo-mcp` are probed. A probe that holds anything blocks an install or update
  of the Codex folder (`assistant-target-foreign`), unless it is a Dalo link, which counts as
  delivered. Probes are only read.

**States.** `assistant status` reports per folder:

| State | Meaning | `install` | `uninstall` |
|---|---|---|---|
| `missing` | Nothing exists at the folder. | `install` | `none` |
| `update-available` | dalo-mcp's own, unmodified folder of another version or content. | `update` | `remove` |
| `current` | dalo-mcp's own, unmodified folder of this version. | `none` | `remove` |
| `modified` | dalo-mcp's folder (it has a receipt), changed afterwards. | `refuse` (`assistant-target-modified`) | `refuse` (`assistant-target-modified`) |
| `foreign` | A folder without a dalo-mcp receipt, a symlink that is not a Dalo link, a file, or a folder in a symlinked `skills` folder. | `refuse` (`assistant-target-foreign`) | `none` |
| `superseded` | A Dalo link: Dalo delivers the skill there. | `none` | `none` |
| `dalo-present` | `missing`, `update-available` or `current` while `dalo` is on `PATH`. | `refuse` (`dalo-present`) | `remove` when the folder is dalo-mcp's own (`own`), otherwise `none` |
| `dalo-unknown` | The same while `dalo --version` fails, times out or prints no version. | `refuse` (`dalo-unknown`) | as for `dalo-present` |
| `target-unknown` | `CLAUDE_CONFIG_DIR` is set but empty, or a relative path. | `refuse` (`claude-target-unknown`) | `refuse` (`claude-target-unknown`) |

The `reason` of a `foreign` folder is `no-receipt`, `symlink`, `symlinked-parent` or
`not-a-directory`; of a `modified` one `receipt-invalid`, `changed-file` (also a file larger than 1 MiB), `missing-file`,
`extra-file` or `special-entry` (a symlink, a special file, a name that is not UTF-8, more than
1000 files or more than 8 levels).

**Receipt.** Every folder dalo-mcp writes holds `.dalo-mcp-receipt`, a JSON object with
`schema_version` (1), `dalo_version`, `skill` (`dalo-mcp`) and `files` (the SHA-256 of every file it
wrote, by its path below the folder). A folder is dalo-mcp's own and unmodified when its files equal
the receipt's hashes and no other file exists; it is `current` when the receipt equals the receipt
of the embedded bundle. A receipt that cannot be read, is larger than 64 KiB, is not version 1,
names another skill or lists an unsafe path makes the folder `modified`.

**Writes.** `install` stages every file in a sibling temporary directory
(`<skills>/.dalo-mcp-staging.<random>`), writes the receipt last, checks that the folder is still
what it classified, and renames the staging directory into place. An update moves the old folder
aside into a sibling temporary directory (`<skills>/.dalo-mcp-previous.<random>/folder`) first and
moves it back when the rename fails; a removal moves the folder aside
(`<skills>/.dalo-mcp-removing.<random>/folder`), then deletes it. A folder moved aside is verified
again against the classification and moved back when it differs (an edit between the check and the
move): `assistant-target-modified`, or `assistant-target-foreign`. A folder that another dalo-mcp run
created, removed or replaced during the command is `assistant-target-changed`: nothing is changed
there, and running the command again settles it. A staging directory is never recreated when it
vanishes during the write, and the staged folder is verified against the embedded skill's receipt
right before it is renamed into place; a staging directory that is gone or changed fails the write
with `assistant-target-changed` and leaves the folder as it was. An interrupted write leaves the
old folder or none, never a folder without a receipt. When moving the old folder back fails, its temporary
directory is kept and the `io-error` names the folder in it; when deleting a removed folder fails,
the `io-error` names the temporary directory left. A missing `skills` folder (and its parents) is
created. A symlinked folder or `skills` folder is never followed for a write. The folders are
independent: a refusal or failure of one does not stop the other.

**Leftovers.** Such temporary directories (`.dalo-mcp-staging.*`, `.dalo-mcp-previous.*`,
`.dalo-mcp-removing.*`) left in a target's real `skills` folder by a killed or failed write are
reported in `leftovers`. One is dalo-mcp's own (`own`) only when it provably holds only dalo-mcp's files:
a staging directory that verifies against its receipt, or, without a receipt, whose files are all
files of the embedded skill with the same contents; a `previous` or `removing` directory that is
empty or holds only `folder`, which is dalo-mcp's own, unmodified folder. A leftover whose directory
was modified in the last 10 minutes (or whose modification time cannot be read or lies in the
future) may belong to another dalo-mcp run that is still writing: it is `in_progress`, reported with a
notice and never touched (`none`), own or not; running the command again later settles it.
`uninstall`, and `install` without Dalo on `PATH`, remove own leftovers that are not in progress
(`remove`) before they write the folders; anything else is reported with a notice and never
touched (`none`). A symlink is never followed.

**Dalo.** dalo-mcp runs only `dalo --version` (from a fresh temporary directory; the output is parsed
and never shown).

- While a `dalo` binary is on `PATH`, dalo-mcp writes no skill folder: `install` refuses with
  `dalo-present` (exit 1), or with `dalo-unknown` (exit 4) when `dalo --version` does not print
  exactly `dalo <version>` (fail closed). `uninstall` still removes dalo-mcp's own, unmodified
  folders, because Dalo does not replace a real folder at its link target (it reports the slot as
  blocked and still exits 0).
- With Dalo present and at least one folder `dalo-present`, `dalo_commands` lists the commands
  that let Dalo deliver the skill, and a notice says to review Dalo's audit; when Dalo already
  delivers every folder it can (`superseded`), both are left out:
  `dalo source add dalo-mcp https://github.com/sebastian-software/dalo --subpath skills` (with `--ref <tag>`
  only when the binary was built from a release tag, set through `DALO_MCP_RELEASE_TAG` at build
  time; otherwise Dalo follows the default branch and the skill's minimum-version check covers the
  gap), then `dalo target link claude '<CLAUDE_CONFIG_DIR>/skills'` when `CLAUDE_CONFIG_DIR` is set
  and the Claude Code folder is not `superseded`, `foreign`, `modified` or `target-unknown` (Dalo's
  own Claude Code target is `~/.claude/skills`; the path is the resolved one, quoted for a POSIX
  shell when needed), then `dalo sync`. A `foreign` or `modified` Claude Code folder blocks Dalo's
  link, so the line is left out and a notice names the folder to review and remove by hand.
  `dalo source add` shows Dalo's audit of the source; the user reviews it. When dalo-mcp's own,
  unmodified folders exist, a notice says to run `dalo mcp assistant uninstall` before `dalo sync`;
  a `modified` folder, which `uninstall` leaves, gets a notice to review it and remove it by hand
  before `dalo sync`.
- Dalo delivery is detected from the filesystem only: a folder is `superseded` when it is a symlink
  in a real `skills` folder, its link target `P` is absolute without `.` or `..`, and an ancestor
  `S` of `P` holds `config.toml`, `state.toml` and `lock.toml` (a Dalo store) with `P` below `S`
  at `sources/<id>/checkout/[<subpath>/]dalo-mcp` or `local/skills/dalo-mcp`. Any other symlink is
  `foreign`. A Dalo slot with a `--namespace` prefix has another name and is not recognized.

**Exit codes.** `status` exits 0 (or with a global error such as `home-unset`). `install` and
`uninstall` exit with the aggregate error of their folders, the first with the highest precedence
(3, then 4, then 1): `assistant-target-foreign`, `assistant-target-modified`,
`assistant-target-changed`, `claude-target-unknown` and `dalo-present` exit 1, `dalo-unknown` and
a failed write or leftover removal (`io-error`) exit 4. `data` is present on every exit except a global error. `--dry-run` plans the same actions
and exit code and writes nothing; `uninstall --purge` never touches skill folders.

## Redaction

Every place that renders the content of a harness entry goes through one redacted view, an
allow-list with default deny:

- **visible**: the entry name, the transport kind (`stdio`, `http`, `sse`, `unknown`), of a URL the
  scheme, host and port, the *names* of env entries, headers and referenced variables, the auth
  kind of the imported candidate, the override *keys*, whether an OAuth client id is present,
  project paths, and the Codex tool approval policy (the validated modes and accepted tool names,
  see below);
- **redacted**: `command`, `args`, `cwd`, URL user info, path, query and fragment, env and header
  values, `description`, the client id, scopes, override values, and any other key. A redacted part
  that is present is named in `hidden` (`command`, `args`, `cwd`, `env.values`, `headers.values`,
  `oauth.client_id`, `oauth.scopes`, `override.values`, `other`); the redacted parts of a URL are
  named in `url.hidden`. `override.values` stays listed when an entry has override values, the
  approval policy included, which is shown in addition under `approval_policy`.

**Approval policy.** The modes (`auto`, `prompt`, `writes`, `approve`) are not secrets, so the
view shows the server default and the tool/mode pairs, sorted by tool, for a valid policy; they no
longer fall under `other`. Only an enum-valid mode and a tool name that passes the [tool name
rules](#tool-approval-policy) are shown, built from the raw entry or definition independently of
any other import gap. A mode outside the enum (a secret-shaped value included), an unknown nested
key and an unsafe tool name are never echoed: the view lists the field path of such a part in
`approval_policy.hidden` (`tools` for an unsafe name, `tools.<tool>.output_token_limit` for that
key, whose value stays hidden). A tool name is data from a server, so a consumer treats it as
text, never as an instruction. Every text view that shows a policy containing `approve` adds the
line "`approve`: Codex calls these tools without asking for approval."; JSON output stays
structured and carries no warning text. `writes` is not shown as narrower than `auto`: "Codex
skips approval for any tool the server marks read-only" (see the [mode
semantics](#tool-approval-policy)).

The one documented exception is the [approval view](#approval-view) of a Git-source definition
(the `source refresh` change set, `approve`, `accept-risk` and `resolve`'s findings): it adds
`command`, `args`, the URL path and `cwd`, which have passed the [secret rules](#secret-rules), so
that an approval is never blind. Env, header and other override values stay redacted there too
(ADR 0006). The approval policy is part of every view, not only of this one.

The view is a JSON object with these keys (`view` in `inventory`, `definition`, `before` and
`after` in `adopt`):

| Key | Content |
|---|---|
| `transport` | `stdio`, `http`, `sse` or `unknown`. |
| `url` | `null`, or `{ "scheme", "host", "port", "hidden" }`; `port` is a number or `null`, and `hidden` lists the redacted parts of the URL (`userinfo`, `path`, `query`, `fragment`, or `url` as a whole when it is not URL-shaped). |
| `allow_insecure_http` | Boolean: whether the definition or candidate has the HTTP opt-in set. `false` for native entry views, which do not carry dalo-mcp metadata. Always present in JSON. |
| `insecure_http_warning` | The cleartext warning string beginning with `insecure-http:` for an opted-in non-loopback HTTP definition or candidate; `null` otherwise, including native entry views. Always present in JSON. |
| `env`, `headers` | Sorted names. |
| `variables` | Sorted names of the variables the entry reads. |
| `auth` | The auth kind of the imported candidate (`oauth`, `bearer_env`, `header_env`, `none`), `null` when the import failed. |
| `override_keys` | Sorted keys of the override tables (of the candidate, or the entry's native override-like keys). |
| `oauth_client_id` | Whether a client id is present, never its value. |
| `approval_policy` | The Codex tool approval policy: `{ "default_mode", "tools", "hidden" }`, with the server default (`auto`, `prompt`, `writes`, `approve`, or `null` when absent), the tool/mode pairs `{ "tool", "mode" }` sorted by tool, and the field paths of policy parts that are present but not shown (an invalid mode, an unknown nested key, an unsafe tool name as `tools`, `output_token_limit`). Only validated modes and accepted tool names are shown. `null` without a policy and for Claude Code entries. The text form adds `approval_policy=default_tools_approval_mode=<mode>,tools.<tool>.approval_mode=<mode>`, and a policy that contains `approve` adds the line "`approve`: Codex calls these tools without asking for approval." |
| `tool_policy` | Only in the view of a definition with a [neutral tool policy](#neutral-tool-policy), left out otherwise (a harness entry never has one: adoption never imports native Claude Code rules or a Codex policy into `tool_policy`): `{ "limit_to", "tools", "codex", "claude", "notes" }`. `limit_to` is `null` or the sorted harnesses; `tools` the `{ "tool", "permission" }` pairs sorted by tool; `codex` the Codex rendering `{ "tools": [{ "tool", "approval_mode" }], "disabled_tools" }` and `claude` the Claude Code rules `{ "allow", "ask", "deny" }` (each `mcp__<server>__<tool>`, sorted), each `null` for a client `limit_to` excludes; `notes` the policy's `note` gaps `{ "harness", "field", "reason" }`. Tool names passed validation, so they are shown. The text form adds `tool_policy=<tool>:<permission>,...`, `limit_to=...`, `codex=tools.<tool>.approval_mode=<mode>,...,disabled_tools=<tool>\|...` and `claude=<array>:<rule>,...`; the approval preview prints each note as `note (<harness>): <field>: <reason>`. |
| `hidden` | The redacted parts of the entry that are present, sorted. |

The text form is one line, `transport=... url=... env=... ...`, with the URL parts listed as
`url.<part>` next to the hidden parts.

For an opted-in non-loopback HTTP definition, the text view includes
`allow_insecure_http=true` and the `insecure-http` warning; JSON exposes the same metadata in
`allow_insecure_http` and `insecure_http_warning`. A redundant opt-in on HTTPS or loopback HTTP
still appears as `true`, but its warning is `null`. This is dalo-mcp metadata only; Claude
Code and Codex receive their supported native HTTP URL and auth fields, never an invented native
`allow_insecure_http` key.

A name or host that does not look like one (characters outside `[A-Za-z0-9_.-]`, longer than 64
characters, or matching `secret_value_heuristic`) is shown as `<redacted-key>`, also a variable
name in `inventory`, `adopt` and `uninstall` output. The existing
invariants stay: harness CLI output is parsed in memory and never printed (stderr is drained and
dropped), sync reports carry no field values, and parser errors carry file, line and column only.
A canary suite (`tests/redaction.rs`) runs every command in text and JSON form on a fixture with
canaries in every position and fails if one reaches stdout, stderr or a store file. It includes
`adopt`, preview and apply: a replaced literal never reaches a file under `local/` or
`state.toml`.

## Codex mapping

The Codex adapter edits `$CODEX_HOME/config.toml` directly. Its declarations: apply mode
`direct-edit` (all operations of a sync in one atomic persist), discovery and write scope `user`,
comparable sent and read-back hashes, no reserved names, entries never vanish on their own,
verified against `codex-cli 0.165.0` and `codex-cli 0.166.0` (the behaviour notes below that name
0.165.0 were observed there; 0.166.0 was re-verified in release-gate step (e), and its re-save of
the `tests/fixtures/codex-rewrite` file matched the fixture unchanged).

Written-file acceptance of the [neutral tool policy](#neutral-tool-policy)
([release-gate step (e)](release-gate.md#e-harness-re-verification), on a `config.toml` written by
`sync`, official `linux-x64` release assets pinned in ADR 0009, run without network):

- `codex-cli 0.165.0`, 2026-11-12: passed (`codex mcp get` exit 0 with `disabled_tools`
  `["delete_repo"]`, file unchanged, negative control exit 1).
- `codex-cli 0.166.0`, 2026-11-12: passed (`codex mcp get` exit 0 with `disabled_tools`
  `["delete_repo"]`, file unchanged, negative control exit 1).

### Location and presence

- `CODEX_HOME` (an empty value counts as unset; a relative value is resolved against the current
  directory), otherwise `$HOME/.codex`. The recorded path is `$CODEX_HOME/config.toml` as resolved
  *before* following symlinks, so retargeting a dotfile link is not a location change. A path
  that is not valid UTF-8 is never stored lossily: Codex fails with `harness-path-not-utf8`
  (exit 4).
- Codex counts as present when its `config.toml` exists or a `codex` executable is on `PATH`
  (looked up, never run). If neither exists, Codex is skipped with "harness not present" (exit 0)
  and nothing is created. If only the file is missing, it is created with mode `0600`, and its
  directory with `0700`.
- Profile files (`$CODEX_HOME/<profile>.config.toml`) are not handled in v1. The project scope
  (`.codex/config.toml`) is discovered read-only, never written (see [Discovery](#discovery)).

### Rendering

| Definition | Codex entry |
|---|---|
| stdio `command`, `args` | `command`, `args` (omitted when empty) |
| `env` forwards | `env_vars` (sorted names) |
| `env` literals | `[mcp_servers.<name>.env]` |
| http `url` | `url` |
| `bearer_env` `var` | `bearer_token_env_var` |
| `header_env` | `[mcp_servers.<name>.env_http_headers]` `<header> = "<var>"` |
| `oauth` `client_id` | `[mcp_servers.<name>.oauth]` `client_id` |
| `oauth` `scopes` | `scopes` (omitted when empty) |
| `oauth` | `auth` is omitted (Codex's default) |
| `harness.codex` allowed keys | copied as they are, except Codex's defaults (`enabled = true`, `required = false`, `disabled_tools = []`) |
| `harness.codex.default_tools_approval_mode` | `default_tools_approval_mode` in the entry table (kept when `auto`) |
| `harness.codex.tools.<tool>.approval_mode` | `[mcp_servers.<name>.tools.<tool>]` `approval_mode`, one header sub-table per tool, sorted by tool, a dotted name quoted (`[mcp_servers.<name>.tools."a.b"]`) |

- `client_secret_env`: Codex has no environment form for the OAuth client secret (verified against
  Codex 0.165.0). dalo-mcp treats `oauth.client_secret` as a harness-local preserved key: it never
  writes, reads, hashes or shows it, and keeps it on Update. While it is missing, sync reports a
  manual step (`note` gap): enter it once into the Codex table. `oauth.callback_url` (which Codex
  writes itself next to a client secret given to `codex mcp add`) and `oauth.callback_port` are
  harness-local preserved keys in the same way.
- An Update keeps a preserved key only while it fits the new rendering, because Codex refuses to
  load its whole configuration otherwise (verified against Codex 0.165.0): `oauth.client_secret`
  stays only next to a rendered `oauth.client_id`; `oauth.callback_url` and `oauth.callback_port`
  stay only on an http entry that authenticates through OAuth (`oauth`, with or without
  `client_id`, or `none`, which falls back to OAuth discovery). A switch to stdio, `bearer_env` or
  `header_env`, or dropping `client_id`, removes the keys that no longer fit. Each removed key is
  reported as a `note` gap on the entry, by name only: `oauth.client_secret removed: no longer
  used by this definition`. Its value is never shown or recorded.
- Tool approval policy (verified against Codex 0.166.0 in isolated homes; the results are the
  fixtures of `tests/fixtures/codex-rewrite/approval-policies/`): Codex keeps an explicit `auto`
  (server default and per tool), keeps an empty `[mcp_servers.<name>.tools.<tool>]` table, drops an
  empty `tools` table, and re-saves tools as sorted header tables, converting an inline `tools =
  {...}` and dotted keys (`tools.a.approval_mode = ...`) to them. dalo-mcp writes that form, so a
  Codex re-save is byte-stable and no drift. In the canonical entry an empty `tools.<tool>` or
  `tools` table is dropped (an absent `approval_mode` inherits), and inline and header-table forms
  hash equally. The entry stays contiguous, a standard entry, also after Codex's "always allow"
  write (see [Drift and take-over of a policy](#drift-and-take-over-of-a-policy)). `codex mcp list
  --json` does not show the policy.
- dalo-mcp never writes a value Codex treats as its default. Codex drops such keys when it re-saves
  its file (for example for `codex mcp add` of another server), and the entry hash ignores them,
  so such a re-save is no drift.
- `auth = none`: Codex then falls back to OAuth discovery; reported as a `note` gap.

### Write rules

1. A symlinked `config.toml` is resolved to its target. The target is opened without following
   further links and without blocking; it must be a regular UTF-8 file. Its bytes stay in memory.
2. Only the managed `mcp_servers.<name>` subtrees are touched. dalo-mcp splices new text into the
   original bytes, so every byte outside the managed subtrees stays unchanged, including comments,
   CRLF line endings and a missing trailing newline. An entry's region starts at its header and
   ends where the next foreign header's prefix begins, or, for the last table of the file, where
   the file's trailing blank lines and comments begin; comments above a managed header and after
   the last table stay in place on Update and Remove. Add appends standard tables, separated by a
   blank line, using the file's line ending. dalo-mcp writes no marker comments.
3. Right before the persist, dalo-mcp re-resolves the link and re-reads the target. If the link target
   or the bytes changed, it aborts that harness with `harness-file-changed` (exit 3); nothing is
   written.
4. The new content is persisted atomically into the target's directory; the link is kept, and the
   file keeps its mode (a new file gets `0600`). A failed directory fsync after the rename is a
   `warning:` line. The replace does not keep the owner, group, extended attributes or ACLs; a
   file owned by another user or group gets a `warning:` line (see
   [Locking and atomic writes](#locking-and-atomic-writes)).
5. The file is read back and the expected hashes are verified. If that fails and the file still
   holds what dalo-mcp wrote, the original bytes are restored atomically, with
   `harness-verify-failed` (exit 3); a failed restore is reported with the same code.

dalo-mcp keeps no backup copy of harness files anywhere, so no file it writes can contain foreign
secrets. An owned entry rewritten in an inline or dotted-key style is `unsupported`. An
`mcp_servers` root defined as an inline table or through dotted keys makes the whole harness
unsupported for writing (exit 1). Invalid TOML, non-UTF-8 content or a non-regular file is
`harness-config-invalid` (exit 3), reported by position only.

### Login state

The adapter can read the login state of its entries from `codex mcp list --json` (`auth_status`),
run without a shell, with a timeout and an output cap, with the resolved `CODEX_HOME`, and from a
neutral working directory: the store root when no `.codex/config.toml` lies in it or above it up to
its project root, otherwise a fresh temporary directory (removed afterwards), so no project
configuration of dalo-mcp's own working directory is listed:

| `auth_status` | State |
|---|---|
| `o_auth` | `logged-in` |
| `not_logged_in` | `needs-login` |
| `unsupported`, `bearer_token` | `not-applicable` |
| anything else, a missing binary, a failure, a timeout or oversized output | `unknown` |

`sync` never calls it; `status --auth` and `doctor --auth` use it. dalo-mcp never reads Codex token
storage, and child output is never printed: it is parsed in memory only, because a harness CLI can
echo foreign secrets. On a timeout only the direct child is killed; a grandchild (such as the native
binary behind the npm shim) may outlive it.

## Claude Code mapping

The Claude Code adapter writes its entries through the `claude` CLI and only reads Claude Code's
configuration file (`~/.claude.json`, or the file resolved below); dalo-mcp never opens that file for
writing. A definition with a [neutral tool policy](#neutral-tool-policy) that reaches Claude Code
also has its owned permission rules written into the user `settings.json` of the target
(`$CLAUDE_CONFIG_DIR/settings.json`, otherwise `$HOME/.claude/settings.json`), by dalo-mcp's own
splice writer, not through the CLI (see [Permission rules](#permission-rules)). Project settings
(`.claude/settings.json`) and project-local settings (`.claude/settings.local.json`) are never
written. Its declarations: apply mode `harness-cli` (one CLI
call per operation), discovery and write scope `user`, comparable sent and read-back hashes, the
reserved names below, entries can vanish on their own (see [Limits](#limits)), verified against
Claude Code `2.1.292`, `2.1.310`, `2.1.312` and `2.1.316` (the behaviour notes below that name
2.1.310 were observed there; 2.1.292, 2.1.312 and 2.1.316 were re-verified in release-gate step (e):
unchanged unmanaged keys, `claude mcp list` and `get`, the `needs-login` mapping, removal; the
`logged-in` mapping needs a real login and stays open until release-gate step (c)).

Written-file acceptance of the [neutral tool policy](#neutral-tool-policy)
([release-gate step (e)](release-gate.md#e-harness-re-verification), on a user `settings.json`
written by `sync`, `linux-x64` npm tarballs pinned in ADR 0009, run without network):

- `2.1.292 (Claude Code)`, 2026-11-12: passed (each owned rule, the 128-character rule and
  `mcp__gate-probe__read_meta` included, reported as already present with exit 1; file
  unchanged; `claude doctor` without `Invalid settings`, negative control with it).
- `2.1.310 (Claude Code)`, 2026-11-12: passed (each owned rule, the 128-character rule and
  `mcp__gate-probe__read_meta` included, reported as already present with exit 1; file
  unchanged; `claude doctor` without `Invalid settings`, negative control with it).
- `2.1.312 (Claude Code)`, 2026-11-12: passed (each owned rule, the 128-character rule and
  `mcp__gate-probe__read_meta` included, reported as already present with exit 1; file
  unchanged; `claude doctor` without `Invalid settings`, negative control with it).
- `2.1.316 (Claude Code)`, 2026-11-12: passed (each owned rule, the 128-character rule and
  `mcp__gate-probe__read_meta` included, reported as already present with exit 1; file
  unchanged; `claude doctor` without `Invalid settings`, negative control with it).

### Location and presence

- The file is resolved like Claude Code 2.1.310 does it (verified with separate `HOME` and
  `CLAUDE_CONFIG_DIR` tempdirs): a legacy `.config.json` in the configuration directory
  (`$CLAUDE_CONFIG_DIR`, otherwise `$HOME/.claude`) wins when it exists; otherwise
  `$CLAUDE_CONFIG_DIR/.claude.json`, or `$HOME/.claude.json` without `CLAUDE_CONFIG_DIR`. A
  `CLAUDE_CONFIG_DIR` that is exported but empty is not the same as unset: Claude Code 2.1.310 then
  resolves its configuration home relative to its working directory, so it ignores
  `$HOME/.claude/.config.json`, would prefer a legacy `<cwd>/.config.json`, and writes a full
  backup of the configuration file to `<cwd>/backups/` on every change. dalo-mcp passes the empty
  value on to `claude`, but always runs it from a fresh, empty temporary directory, never the store
  root, and removes that directory with its `backups/` afterwards; there the legacy file cannot
  exist, so both use `$HOME/.claude.json`. With `CLAUDE_CONFIG_DIR` set or unset, Claude Code keeps
  its backups in `$CLAUDE_CONFIG_DIR/backups/` or `$HOME/.claude/backups/`, which dalo-mcp does not
  manage. A relative one is resolved against the current directory, after a leading `~` is
  expanded to `HOME`.
  The recorded path is the file as resolved before following symlinks; a path that is not valid
  UTF-8 fails with `harness-path-not-utf8` (exit 4). A changed `CLAUDE_CONFIG_DIR` is a
  `location-changed`, and the notice names the variable.
- Claude Code counts as present when its file exists or a `claude` executable is on `PATH`. If
  neither exists, it is `not-present` (exit 0) and nothing is created.
- File present, `claude` missing: planning runs as usual, dry runs included. With operations, the
  harness fails with `harness-cli-not-found` (exit 4) before anything is journaled; without
  operations, it is `synced` with the notice "the harness CLI is not on PATH; dalo-mcp writes this harness only
  through it". Codex proceeds in
  both cases.
- `claude` present, file missing: the first `add-json` creates it (`created: true`).
- Only user-scope entries (top-level `mcpServers`) are written. The project scope (`.mcp.json`) is
  discovered read-only (see [Discovery](#discovery)); local-scope entries
  (`projects.<path>.mcpServers`) are read by name only, to report shadowing and for the inventory.

### Reading

dalo-mcp deserializes only the user-scope `mcpServers.<name>` values (every key of each entry, for the
hash), the names of each project's local-scope `mcpServers`, and, for discovery, each project's
`hasTrustDialogAccepted` and legacy approval keys (names and booleans only); every other key, such
as account data, caches and history, is skipped unread, and no file bytes are kept. Invalid JSON (also a top
level that is not an object, or non-UTF-8 content) is retried once after a short delay, because a
running Claude Code session can be in the middle of rewriting the file, and then fails with
`harness-config-invalid` (exit 3), reported by line and column only. An `mcpServers` that is not a
JSON object makes the harness `unsupported` (exit 1); an owned entry that is not an object is
`unsupported`.

### Rendering

| Definition | Claude Code entry |
|---|---|
| stdio `command`, `args` | `command`, `args` (omitted when empty) |
| `env` forward | `env` `"<VAR>": "${<VAR>:-}"` |
| `env` literal | `env` `"<VAR>": "<value>"` |
| http `url` | `type = "http"`, `url` |
| `bearer_env` `var` | `headers` `"Authorization": "Bearer ${<var>}"` |
| `header_env` | `headers` `"<header>": "${<var>}"` |
| `oauth` `client_id` | `oauth.clientId` |
| `oauth` `scopes` | `oauth.scopes`, joined with spaces (omitted when empty) |
| `harness.claude.oauth_callback_port` | `oauth.callbackPort` (OAuth only; otherwise ignored with a `note` gap) |
| `harness.claude.timeout` | `timeout` (milliseconds) |
| `client_secret_env` | not rendered; see below |

- Forwards use `${VAR:-}`: Claude Code 2.1.310 passes an unset `${VAR}` to the server as the
  literal text `${VAR}` (with a "missing environment variables" warning for that server only),
  while `${VAR:-}` reads as empty. This differs from Codex, which does not set an unset variable at
  all. Claude Code passes its own environment to stdio servers as well. Headers use `${VAR}`, so
  Claude Code's own diagnostics name a missing variable. The `variable-syntax` rule keeps `$` and
  `${` out of literals.
- `client_secret_env`: on Add and Update, dalo-mcp calls `add-json --client-secret` and puts the
  variable's value into `MCP_CLIENT_SECRET` of the child environment only; it never appears in
  arguments, output, logs or files written by dalo-mcp. Setting or rotating the variable later does
  not cause a write. When it is unset, the entry is added without a secret and that write reports a
  manual step (`note` gap on `auth.client_secret_env`): set the variable, run `claude mcp remove -s
  user <name>`, and the next `dalo mcp sync` re-adds the entry with the secret.
- `note` gaps: `auth = none` (Claude Code falls back to OAuth discovery), `oauth_supported` on
  `bearer_env` (Claude Code sends the bearer token), `harness.codex.cwd` (Claude Code has no
  working-directory setting), an ignored `oauth_callback_port`, and a Codex tool approval policy
  (`harness.codex.default_tools_approval_mode`, and `harness.codex.tools` when a tool carries a
  mode): "Codex tool approval policy is not applied in Claude Code; Claude Code's own permission
  settings govern these tools." The Claude Code entry is still written, the policy is not rendered
  into it, and Claude Code's permissions stay unchanged: dalo-mcp writes Claude Code permission rules
  only from an opted-in neutral `tool_policy` ([Neutral tool policy](#neutral-tool-policy)), never
  from a native Codex policy. The gap differs on purpose from `enabled_tools` and `disabled_tools` below: those
  decide which tools exist, so losing them would make tools reachable, which is why they block the
  entry. An approval policy only decides whether Codex asks before a call; Claude Code applies its
  own permission prompts to every MCP tool call, so no tool becomes reachable without a check. An
  empty `tools` table creates no gap.
- `important` gaps (the entry is not written to Claude Code; Codex proceeds):
  `harness.codex.enabled_tools` and `harness.codex.disabled_tools` (Claude Code has no per-server
  tool filter), a credential name (below) and a reserved name.

### Credential names

Claude Code reads some variable names as empty in a remote server's `url` and `headers`, and
ignores a `:-default` for them. A `bearer_env` or `header_env` variable of an `http` server with
such a name is an `important` gap on `auth.var`. stdio forwards are not checked. The list, kept in
`src/adapter/claude.rs`:

- the names documented at code.claude.com/docs/en/mcp and observed with 2.1.310 through a local
  HTTP endpoint: `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_FOUNDRY_API_KEY`,
  `AWS_BEARER_TOKEN_BEDROCK`, `AWS_SECRET_ACCESS_KEY`, `CODEARTIFACT_AUTH_TOKEN`, `HTTPS_PROXY`,
  `NPM_TOKEN`;
- by decision, conservatively, every name starting with `ANTHROPIC_` (except
  `ANTHROPIC_BASE_URL`) or `AWS_`, and every name ending in `_PROXY` (case-insensitive). Claude
  Code 2.1.310 still expands some of them (such as `AWS_ACCESS_KEY_ID`); they are blocked anyway.

A name outside the list, such as `API_KEY` or `GITHUB_TOKEN`, expands as written. The list can be
incomplete.

### Reserved names

`workspace`, `claude-in-chrome`, `computer-use`, `Claude Preview` and `Claude Browser`
(code.claude.com/docs/en/mcp; `claude mcp add-json` rejects `workspace` in 2.1.310). The neutral
name rule already excludes the last two. Such an entry is blocked before any CLI call; a rejection
by the CLI stays a per-entry failure.

### Write rules

1. Add: `claude mcp add-json -s user [--client-secret] <name> <json>`. Remove: `claude mcp remove
   -s user <name>`. Update: remove, then add. `-s user` is always passed; the JSON is one argument;
   no shell is involved, and names follow the neutral name rule, so no argument starts with `-`.
2. Every call runs from a neutral working directory: the store root, or a fresh temporary
   directory when the store root has a `.mcp.json` at or above its lexical or resolved path,
   or the configuration has a project entry for either exact store-root path. An unresolved
   candidate is rejected. Ancestor project entries, including `/`, do not disqualify a working
   directory; they are preserved. With a `CLAUDE_CONFIG_DIR` that is set but
   empty, it is always a fresh temporary
   directory, which must also hold no `.config.json`, and it is removed afterwards together with
   the `backups/` Claude Code writes into it (see the Claude Code location rules above).
   When the temporary directory is not neutral either, the harness fails with
   `harness-no-neutral-dir` (exit 1) before any call. Claude Code therefore never creates or
   touches a project entry for dalo-mcp's working directory. The child gets `PATH` from dalo-mcp's
   environment, `HOME`, `CLAUDE_CONFIG_DIR` set (empty when dalo-mcp's is set but empty, removed when
   unset), `DISABLE_AUTOUPDATER=1`, and no inherited `MCP_CLIENT_SECRET`. stdin is
   null; there is no TTY. Child output is never printed or stored.
3. Right before every removal, including the first step of an Update, the file is re-read and the
   entry's hash compared with the hash it was planned from. A different hash is reported as `drift`
   and the entry is skipped. The small window between this check and the `remove` is accepted;
   absence is verified afterwards.
4. After every add, the file is re-read and the entry must have the sent hash; otherwise the entry
   fails with `harness-verify-failed` (exit 3), nothing is restored, and its pending record is
   settled against the file: for an Add the entry is not owned (the record is dropped, so a
   same-name entry is a `collision`); for an Update the record reverts to its previous hashes and
   stays owned, so the next sync reports the entry as `drift` (or `vanished` when it is gone).
5. If the add of an Update fails, the old entry, kept in memory from the drift check, is re-added
   (`rolled-back`), but only when its record carries the provenance marker (a dalo-mcp rendering) and
   with `--client-secret` when the variable is set. Otherwise, or when the rollback fails too, the
   entry is `lost`: the notice names the removed entry's fields (names only), the record reverts to
   its previous hashes, and the next sync re-adds the entry as `vanished`. The record is never
   dropped. The rollback passes the client secret of the new rendering (its `client_secret_env`).
   A `rolled-back` entry never reports the manual step of an added entry (the new entry is not in
   place); when the restored entry has an `oauth` object and no secret was passed, it reports the
   `note` gap "client secret needed; the restored entry has none" on `auth.client_secret_env`
   instead.
6. A CLI write that exits unsuccessfully is `harness-cli-failed` for that entry (exit 1; the hint
   names program, subcommand and exit status only). A write that does not finish within 30 s is
   stopped (`harness-cli-timeout`, exit 4); the outcome is unknown, so dalo-mcp re-reads the file and
   settles the pending record from it and never rolls back blindly: an Update whose entry is gone
   after the timeout is `lost`.
7. `claude mcp remove` clears Claude Code's stored OAuth tokens and client secret for the entry
   (verified against 2.1.310). An Update of a remote entry that can hold OAuth state therefore
   reports a `note` gap "re-login needed".

### Permission rules

For a definition whose [`tool_policy`](#neutral-tool-policy) reaches Claude Code, each rule becomes
exactly one element `mcp__<server>__<tool>` in `permissions.allow`, `permissions.ask` or
`permissions.deny` of the target's user `settings.json`. The sync report shows every rule change in
[`permission_rule_changes`](#permission_rule_changes); `status` and `doctor` check the owned `deny`
and `ask` rules read-only. The rules are written in one module, `src/adapter/claude/permissions.rs`,
and not through the CLI, because no checked Claude Code version offers a documented permissions
subcommand (see the evidence below).

- Only the elements dalo-mcp owns change. Every byte outside the changed array regions stays as it
  is, and foreign elements keep their text and order. A missing `permissions` object or array is
  inserted; an array dalo-mcp inserted is removed again once it is empty, while the file and the
  `permissions` object stay. A missing file is created with mode `0600`. A missing configuration
  directory (`$CLAUDE_CONFIG_DIR` or `$HOME/.claude`) is created with mode `0700`, one level only:
  when its parent is missing too, the write is refused.
- A symlinked `settings.json` is followed one hop, for reading and writing; the link survives.
  The writer refuses, without a write, a file it cannot edit safely: invalid JSON (comments
  included), a top level or `permissions` that is not an object, a rule list that is not an array,
  a duplicate key on the path `permissions` / `permissions.<array>`, a file over 1 MiB or not a
  regular file, a dangling link, a chain of links, a link to a `settings.local.json` or into
  another `.claude` directory, a configuration directory whose parent is missing
  (`config-root-parent-missing`), and an unknown location (`unknown-location`: an empty
  `CLAUDE_CONFIG_DIR`, or no `HOME`). A refusal
  blocks the Claude Code entries of that target that have a `tool_policy` or rule records
  (`claude-settings-refused`, exit 3; see `refused` in
  [`permission_rule_changes`](#permission_rule_changes)). Fix the file, then sync again.
- Right before the persist, dalo-mcp re-reads the file and compares it with the bytes it edited; a
  change aborts the write as `stale`, and nothing is written. After the persist it reads the file
  back and restores the original bytes on a mismatch, as long as the file still holds what dalo-mcp
  wrote. No hash of the whole file is kept.
- **Accepted write race.** A Claude Code write that lands between that recheck and the atomic
  rename is not detected and is overwritten. The Codex adapter accepts the same window (its write
  rule 3). Closing it would need a separate issue.

**Evidence per version.** The mapping was established by reading the Claude Code source of each
verified version, 2.1.292, 2.1.310, 2.1.312 and 2.1.316 (ADR 0009, appendix "Claude Code", which
lists the byte offsets of every finding). The findings are the same for all four versions:

- **Rule format.** A rule `mcp__<server>__<tool>` matches one tool by exact string equality with
  the tool's normalized full name. `mcp__<server>` and `mcp__<server>__*` match every tool of the
  server; dalo-mcp never writes them.
- **Name normalization.** Every character outside `[A-Za-z0-9_-]` becomes `_`, one for one,
  including `.`; case is kept, and nothing is truncated. A dalo-mcp server name never changes, and a
  tool name changes only at `.` (see [Client differences](#client-differences)). A tool whose full
  name is longer than 128 characters is not sent to the model, so dalo-mcp allows at most 128
  characters for the full rule.
- **Precedence.** Deny, then ask, then allow, over the rules of every settings source, so an owned
  `deny` in the user settings beats an `allow` from any other source.
- **Permissions subcommand.** No checked version offers a documented one. Each has the hidden
  `claude edit-permission-rules --json`, which Claude Code's VS Code extension uses. dalo-mcp never
  calls it; [release-gate step (e)](release-gate.md#e-harness-re-verification) uses it only to
  check that a version accepts a settings file `dalo mcp sync` wrote.
- **Reload after an external write.** A running session watches the user `settings.json` on its
  default watcher path and reloads it once a change settles. But its settings writer merges each
  change onto its cached view and does not re-read the file first, and some windows and modes have
  no reload (before a change settles, after a blocking `ConfigChange` hook, within 5 seconds of the
  session's own write, and modes without a watcher). A stale view is therefore not excluded. The
  permission arrays change only after a user decision (a prompt, `/permissions`, the auto-mode
  setup, or an SDK host the user configured), and the session writes only the resolved settings
  file.

| Finding | 2.1.292 | 2.1.310 | 2.1.312 | 2.1.316 |
|---|---|---|---|---|
| exact match of the full name | @207780591 | @243071668 | @244724343 | @279558955 |
| name normalization | @204076875 | @237505970 | @239035112 | @273587487 |
| full name over 128 characters not sent | @219150786 | @245584424 | @247331249 | @282193243 |
| decision order deny, ask, allow | @214742521 | @249809696 | @251405587 | @286205982 |
| hidden `edit-permission-rules` | @220197963 | @254391064 | @255971477 | @290501181 |
| settings watcher | @207831625 | @243114355 | @244766584 | @279595121 |
| writer's cached read | @205596135 | @238851297 | @240390318 | @274936697 |

The offsets are bytes into `package/claude` of the `@anthropic-ai/claude-code-linux-x64` tarball of
each version. For a new Claude Code version,
[release-gate step (e)](release-gate.md#e-harness-re-verification) repeats the written-file check
and the reload source check. That source check decides only the stop conditions (an automatic path
that edits the permission arrays, or a settings write outside the resolved path); its result does
not change the sync output.

**Running sessions.** A running Claude Code session rewrites the whole user `settings.json` from its
cached view whenever it saves a setting (`/model`, `/config`, `/permissions`, startup migrations
and more). A session whose view is stale can therefore:

- not enforce rules that were added after it started;
- silently drop owned `deny` and `ask` rules again, even after the next `sync` re-added them;
- drop owned `allow` rules.

The window lasts until the session restarts and the next `dalo mcp sync` runs. This is an accepted
limitation. Restart running Claude Code sessions after every change of a `tool_policy` that reaches
Claude Code. The sync report says so: the Claude Code harness report carries the notice "restart
running Claude Code sessions: a running session may not enforce tightened permission rules and can
drop them when it rewrites settings.json" once in its `notices` whenever at least one rule change
is `tightening` and `applied` or `planned`, for every Claude Code version, because the source check
does not exclude a stale view. The next sync re-adds a lost owned `deny` or `ask` (fail closed),
and until then `status` (`permission_rules`) and `doctor` (`permission-rules`) report it as missing.
A lost owned `allow` is not re-added: it is per-rule `drift`, because losing it only removes a
permission and may be a deliberate removal through `/permissions`. It can also come from a stale
rewrite in a running session. The remedy is to restart the running sessions, then run `dalo mcp sync
--harness claude --take-over <server>`, which writes it again.

**Limitations.** dalo-mcp writes the rules but cannot guarantee how Claude Code applies them:

- `ask` is not a guaranteed prompt: a noninteractive Claude Code mode may deny the call instead of
  asking.
- Managed settings can override the user settings: `allowManagedPermissionRulesOnly` clears the
  rules of the user, project and local settings, the owned rules included. Managed and enterprise
  settings, and the project settings of other repositories, are not inspected; whenever a rule
  change is applied or planned, the Claude Code report says so in a harness notice. Only the working
  directory's trusted project settings are read, for conflicts.
- Claude Code ignores the whole user `settings.json` when any key fails its schema, and the owned
  `deny` and `ask` rules then have no effect. dalo-mcp does not check the keys it does not own. The
  `permission-rules` check of `doctor` points to the `Invalid settings` section of `claude doctor`.
- "Yes, and don't ask again" on a prompt of the Claude Code CLI saves an `allow` rule in the local
  settings (`.claude/settings.local.json`), never in the user settings, so it does not change an
  owned rule. The VS Code extension lets the user choose the destination, the user settings
  included; a rule saved there is a manual rule, reported as a conflict when it contradicts the
  policy.

### Login state

The adapter can read the login state of managed entries: one `claude mcp get <name>` per entry
that can hold OAuth state (a remote entry with an `oauth` object or without static headers), run
from a neutral working directory with the child environment above. Every other entry is
`not-applicable` without a call; there is no `list` fallback. The `Status:` line maps as follows
(recorded outputs of 2.1.310 are test fixtures in `tests/fixtures/claude/get/`):

| `Status:` | State |
|---|---|
| `✔ Connected` | `logged-in` |
| `! Needs authentication` | `needs-login` |
| anything else (`✘ Failed to connect`), an absent entry, a missing binary, a failure, a timeout or oversized output | `unknown` |

`sync` never calls it and never runs `--version`; `status --auth` and `doctor --auth` use it, and
warn that `claude mcp get` connects to the server to check its health. Only `doctor` runs
`--version` (see [Doctor](#doctor)). dalo-mcp never reads Claude Code's token storage.

### Limits

- A running Claude Code session rewrites the file from memory, so it can undo a dalo-mcp add (the
  entry is `vanished` on the next sync and re-added) or bring back an entry dalo-mcp removed (it is
  then unowned and a `collision` if still selected). It rewrites the user `settings.json` the same
  way, which can drop owned permission rules; see [Permission rules](#permission-rules).
- A same-name local-scope entry shadows the managed user entry in that project. `sync` reports it
  as a notice per project path. `add-json -s user` accepts a name that exists in local scope
  (verified against 2.1.310).
- Managed-policy deny lists can block user servers; dalo-mcp does not see them. `doctor` states this
  as its informational `managed-policy` check.

## `state.toml`

```toml
schema_version = 1

[[records]]
harness = "codex"
scope = "user"
name = "github"
file = "/home/me/.codex/config.toml"
status = "owned"
sent = "<64 hex>"
readback = "<64 hex>"
definition_hash = "<64 hex>"
written = true
adopted_from = { harness = "claude", scope = "project", root = "/home/me/work/app" }
replaced_fields = [{ field = "env.GITHUB_TOKEN", var = "GITHUB_TOKEN" }]
vanish_count = 2
last_vanish = 1793145600
time = 1793145600
version = "0.1.0"
```

- A record is keyed by `harness`, `scope` and `name`. `file` is the harness file as resolved before
  following symlinks, always valid UTF-8. `sent` is the hash of the entry as rendered, `readback`
  the semantic hash of the entry as read back, `definition_hash` the source definition hash (the
  hash an approval in `approvals.toml` binds to). `time` is in Unix epoch seconds; `version` is the dalo-mcp version that
  wrote the record.
- `status` is `owned` or `pending`. A `pending` record has `op` (`add`, `update` or `remove`), the
  expected `sent`, `readback` and `definition_hash` (not for `remove`), and the previous owned
  `prev_sent`, `prev_readback` and `prev_definition_hash` (not for an `add` of a new entry).
- `written = true` (and `prev_written = true` for the previous hashes) is the provenance marker:
  dalo-mcp itself wrote the entry with these hashes. It is absent after `--take-over`; `false` is
  never written. Records written before the marker existed have none.
- `adopted_from` (only on records created by `dalo mcp adopt`): the origin's `harness`, `scope`
  (`user` or `project`) and, for `project`, the absolute repository `root`. `replaced_fields` (only
  with `adopted_from`, non-empty, sorted): the native fields whose literals adoption replaced, each
  with the variable the entry reads instead; never a value.
- `vanish_count` (at least 1) and `last_vanish` (Unix epoch seconds), always together: how often a
  `vanished` re-add of the entry was promoted, and when last. Absent until the first one.
- There is no downgrade path before 1.0: `schema_version` stays 1 when keys are added, and an older
  dalo-mcp refuses a file with keys it does not know as `state-corrupt` (exit 3); for example, dalo-mcp
  builds before the Claude Code adapter reject `written` and `prev_written`. Downgrading means
  removing `state.toml` by hand, which forgets every record.
- dalo-mcp writes the file atomically and in canonical form, records sorted by harness, scope and
  name. Any deviation makes it corrupt: `state-corrupt` (exit 3), reported by line, column and
  field path; another schema version fails with `schema-unsupported` (exit 3). dalo-mcp never
  rewrites a corrupt file.

## `lock.toml`

```toml
schema_version = 1

[[pins]]
source = "personal"
commit = "4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39"
ref = "refs/heads/main"
```

One pin per Git source: the commit its snapshot was materialized from (40 or 64 lowercase hex
characters) and `ref`, the followed ref fully qualified (`refs/heads/<name>` or
`refs/tags/<name>`, see [Git sources](#git-sources)). `ref` is optional within schema version 1:
a pin without it is still valid and is qualified by the next `source refresh`. The file follows the `config.toml` rules: created on the first write, written
atomically under the lock, parsed strictly; a corrupt file is `lock-corrupt` (exit 3) and is never
rewritten, and `doctor` reports it as a `lock` `error`.

## `approvals.toml`

```toml
schema_version = 1

[[approvals]]
source = "personal"
server = "github"
url = "git@github.com:me/mcp.git"
hashes = ["<definition_hash>", "<definition_hash>"]

[[revoked]]
source = "personal"
server = "linear"
url = "git@github.com:me/mcp.git"

[[accepted_risks]]
source = "personal"
server = "fetch"
url = "git@github.com:me/mcp.git"
definition_hash = "<definition_hash>"
findings_hash = "<findings hash>"
reason = "pinned by digest upstream"
accepted_at = 1793462400
```

- `approvals`: the approved `definition_hash` values of a (source, server), bound to the source
  URL at approval time. A set, so a rollback to an earlier approved commit needs no new approval.
- `revoked`: the (source, server) pairs `revoke` marked, with the source URL at revoke time;
  `approve` clears a marker. A marker blocks its (source, server) under any URL; the URL only
  decides whether it is reported as orphaned.
- `accepted_risks`: one per (source, server, `definition_hash`), bound to the URL and the findings
  hash; `accepted_at` is in Unix epoch seconds. The reason is stored here only and never printed.
- The file follows the `config.toml` rules like `lock.toml`; a corrupt file is
  `approvals-corrupt` (exit 3), never rewritten, and an `approvals` `error` in `doctor`. Entries of
  a source that is no longer a registered Git source with the recorded URL are orphaned (see
  [`orphaned-approval`](#problems)).
- Stored URLs (here and in `config.toml`) are parsed with the syntax and transport checks only;
  the secret rules run when a URL is entered (`source add-git`), so a later, stricter secret
  heuristic never turns a stored file corrupt. dalo-mcp never writes content its own parser would
  reject: a write that would not read back is refused (`approvals-corrupt`) with nothing
  written.

## Exit codes

| Code | Meaning | Cases |
|---|---|---|
| 0 | Success | Including resolution problems, holds, `note` gaps and warnings |
| 1 | Expected failure | Store not initialized; invalid arguments; rejected `source add`; `init` into a non-empty directory that is not a store; a blocked sync entry; a failed harness CLI call; `unmanage` of an unmanaged server; a refused adoption (`adopt-refused`); an uninstall that left entries (`uninstall-incomplete`) or could not purge (`purge-blocked`, also `local-is-git`); a doctor check at `error` (`doctor-failed`); a rejected `source add-git` URL or ref (`source-url-invalid`, `source-ref-invalid`); a commit that is not reachable (`source-commit-unreachable`); a refused rewrite or a deleted ref on refresh (`source-rewrite`, `source-ref-deleted`); a blocked or unnecessary approval (`approval-blocked`, `approval-not-needed`); `approve` or `accept-risk` without `--expect` (`expect-required`); an invalid risk reason (`reason-invalid`); a refused skill folder (`assistant-target-foreign`, `assistant-target-modified`, `assistant-target-changed`, `claude-target-unknown`) or `assistant install` with Dalo on `PATH` (`dalo-present`) |
| 2 | Usage error | clap usage errors (unknown flags, missing arguments, non-integer priority, an unknown `--harness` value, a malformed `adopt` argument, `--follow-store-link` without `--purge`); clap prints them as text on stderr, also with `--json` |
| 3 | Unsafe state | Corrupt or hand-broken `config.toml`, `state.toml`, `lock.toml` (`lock-corrupt`) or `approvals.toml` (`approvals-corrupt`); unsupported schema version; `store-locked`; a harness file that changed, is invalid, could not be edited or did not verify; an entry that changed after the adoption preview (`adopt-entry-changed`); a definition or pin that changed after the approval preview (`approval-changed`); a Git source removed or re-pinned during a command (`source-changed`) |
| 4 | Environment problem | A missing `HOME`; an unknown current directory; a harness path that is not UTF-8; a harness CLI that is missing or timed out; a failed file-system operation; a missing `git` (`git-not-found`), a `git` call that timed out (`git-timeout`) or failed (`git-auth-failed`, `git-host-unknown`, `git-unreachable`, `git-ref-not-found`, `git-failed`); a `dalo` whose `--version` fails (`dalo-unknown`) |

## Error codes

Every error has a stable code, a hint and an exit code. Hints name paths, ids, positions and rule
codes, never values. A hint about an unknown server name or source id (`source-not-found`,
`not-selected`, `not-managed`, `unknown-take-over`, and `approval-not-needed` when nothing offers
the server) ends with `` (did you mean `a`, `b`?)`` when similar names exist (see
[Suggestions](#suggestions)); the code and the exit code stay the same.

<!-- error-codes:start -->
| Code | Exit | Meaning |
|---|---|---|
| `release-state-save-failed` | 3 | Initial ownership/intent save failed; ownership is unchanged; retry the scoped command in the hint. |
| `release-config-incomplete` | 3 | Ownership is released; selection persistence is incomplete; retry the scoped command in the hint. |
| `release-cleanup-incomplete` | 3 | Selections persisted; the release intent still needs cleanup; retry the scoped command in the hint. |
| `release-conflict` | 3 | An overlapping command or changed selection cannot advance a pending release; the hint gives recovery guidance. |
| `target-invalid` | 3 | A target registry, filter, origin or destination failed validation; the hint contains the specific target failure reason. |
| `store-not-initialized` | 1 | The store directory has no `config.toml`; run `dalo mcp init`. |
| `store-path-invalid` | 1 | The store path exists but is not a directory (a dangling symlink or a link to a non-directory included), or `local/` or `sources/` inside it is not a real directory (a symlink is refused). |
| `foreign-directory` | 1 | `init` into a non-empty directory that is not a store. |
| `invalid-name` | 1 | A source id or server name breaks the name rule, also as an argument of `approve`, `accept-risk`, `revoke`, `source trust` or `select --all-from`. |
| `source-id-reserved` | 1 | `local` is the built-in source; it cannot be added or removed. |
| `source-id-taken` | 1 | A source with this id exists. |
| `priority-invalid` | 1 | The priority is 0. |
| `priority-taken` | 1 | Another source uses this priority. |
| `source-path-not-found` | 1 | The source path does not exist. |
| `source-path-not-directory` | 1 | The source path is not a directory. |
| `source-path-not-utf8` | 1 | The canonical source path is not valid UTF-8. |
| `source-path-registered` | 1 | The path is registered under another id. |
| `source-path-in-store` | 1 | The path lies inside the store. |
| `source-not-found` | 1 | No source with this id exists. |
| `not-selected` | 1 | `unselect` of a server that is not selected. |
| `config-corrupt` | 3 | `config.toml` breaks a rule; it is never rewritten. |
| `schema-unsupported` | 3 | A persisted file has a `schema_version` other than 1. |
| `store-locked` | 3 | Another process holds the store lock after all retries. |
| `harness-file-changed` | 3 | A harness file or its link target changed between read and persist; nothing was written. |
| `harness-config-invalid` | 3 | A harness file is not valid TOML, not UTF-8 or not a regular file; reported by position only. |
| `harness-verify-failed` | 3 | A harness file did not read back as written; the original was restored (or the restore failed, as the hint says). For a harness written through its CLI (Claude Code) nothing is restored: after an Add the entry is not owned; after an Update the record keeps its previous hashes and the next sync reports `drift`. |
| `harness-edit-failed` | 3 | dalo-mcp could not produce a valid edit of a harness file (the spliced text did not parse, or it changed something outside the plan); nothing was written. |
| `harness-path-not-utf8` | 4 | A harness configuration path (such as `$CODEX_HOME/config.toml`) is not valid UTF-8, so the write state cannot record it; that harness is skipped. |
| `harness-cli-not-found` | 4 | A harness that dalo-mcp writes through its CLI (Claude Code: `claude`) has operations, but the CLI is not on `PATH`; nothing was journaled or written for that harness. |
| `harness-cli-failed` | 1 | A harness CLI call exited unsuccessfully (per entry); the hint names only the program, the subcommand and the exit status, never the output. |
| `harness-no-neutral-dir` | 1 | No neutral working directory exists for a harness CLI (Claude Code: `claude`): the store root and a fresh temporary directory are both disqualified by a `.mcp.json` at or above them or an exact working-directory `projects` entry of the harness configuration; nothing was run for that harness. Remove the marker or point `TMPDIR` elsewhere. |
| `harness-cli-timeout` | 4 | A harness CLI call did not finish in time (Claude Code writes: 30 s); dalo-mcp re-read the file and settled the write. |
| `state-corrupt` | 3 | `state.toml` breaks a rule; it is never rewritten. |
| `sync-blocked` | 1 | At least one sync entry is blocked (drift, collision, location change, unsupported style, important gap). |
| `not-managed` | 1 | `unmanage` of a server without a write-state record. |
| `unknown-take-over` | 1 | `sync --take-over` names a server that is neither selected nor recorded. |
| `adopt-refused` | 1 | `adopt` refused at least one entry (see [Adoption refusals](#refusals)); nothing was written. The `adopt` document names every refusal. |
| `adopt-entry-changed` | 3 | An entry to adopt changed since the preview, or its `--expect` display hash does not match; nothing was written for it. |
| `claude-settings-refused` | 3 | Per sync entry: the target's Claude Code user `settings.json` was refused (the hint names the path and the refusal code, such as `invalid-json` or `stale`); the entry and its permission rules are not written, except after a refusal in the loosening half, where the entry step already ran and only the remaining rules wait (see [`permission_rule_changes`](#permission_rule_changes)). |
| `doctor-failed` | 1 | At least one `doctor` check is at `error`; the `doctor` document lists every check. |
| `uninstall-incomplete` | 1 | `uninstall` left entries in the harnesses (drifted, location changed or unsupported); their records are kept unless `--purge`. |
| `purge-blocked` | 1 | `uninstall --purge` was blocked (a location-changed record, a missing harness CLI, a failed harness or removal, a symlinked store root without `--follow-store-link`, or a `local/` that is a Git repository without `--include-local-repo`); nothing was purged. |
| `claude-target-unknown` | 1 | `assistant install` or `assistant uninstall` with `CLAUDE_CONFIG_DIR` set but empty, or a relative path: Claude Code then resolves its skills folder against its own working directory, so nothing is done for Claude Code (see [Assistant](#assistant)). |
| `assistant-target-foreign` | 1 | A skill folder holds something dalo-mcp did not write (no receipt), is a symlink that is not a Dalo link, lies in a symlinked `skills` folder, or a probed Codex folder holds a dalo-mcp skill dalo-mcp did not write; it is never touched. |
| `assistant-target-modified` | 1 | dalo-mcp's skill folder was changed after dalo-mcp wrote it (a file differs, is missing or was added, or the receipt is invalid); it is never overwritten or removed. |
| `assistant-target-changed` | 1 | A skill folder appeared, disappeared or was replaced by another dalo-mcp run while `assistant install` or `assistant uninstall` was writing it; nothing was changed there; run the command again. |
| `dalo-present` | 1 | `assistant install` while `dalo` is on `PATH`: dalo-mcp writes no skill folder and lists the Dalo commands. |
| `dalo-unknown` | 4 | `dalo` is on `PATH`, but `dalo --version` failed, timed out or printed no version; dalo-mcp writes no skill folder (fail closed). |
| `home-unset` | 4 | `HOME` is unset or empty but needed. |
| `cwd-unavailable` | 4 | The current directory cannot be determined. |
| `hash-key-corrupt` | 3 | `<store>/.hash-key` is not a regular file or does not hold a key; it is never replaced. Remove it and run `dalo mcp init`. Read-only commands show no display hashes instead. |
| `hash-key-unavailable` | 4 | The system random source is unavailable, so no display-hash key can be created. |
| `source-url-invalid` | 1 | `source add-git` got a URL that is not accepted (another scheme, a password, user info on `https`/`file`, a query or fragment, a leading `-`, a secret-looking path segment); the hint names the rule, never the URL. |
| `source-ref-invalid` | 1 | A ref fails `git check-ref-format` or starts with `-`, or a commit id is not 40 or 64 hex characters. |
| `source-commit-unreachable` | 1 | The requested commit does not exist or is not reachable from the ref. |
| `source-rewrite` | 1 | A refresh found a rewritten ref (force-push or moved tag), or the source has no pin to check against; refused without `--allow-rewrite`. |
| `source-ref-deleted` | 1 | The ref of a Git source no longer exists on the remote. |
| `approval-blocked` | 1 | At least one server is blocked from approval: audit findings without a matching `accept-risk`, an invalid definition, or (for `--all-from`) a revoked server or an untrusted source. The report lists the blocked servers; the others of `--all-from` are approved. |
| `approval-not-needed` | 1 | `approve`, `accept-risk` or `revoke` of a server that needs none: no source offers it, its definition comes from a directory source, the named Git source does not offer it, or (`accept-risk`) it has no audit findings. |
| `expect-required` | 1 | `approve` or `accept-risk` without `--expect` outside a dry run; run it with `--dry-run` first and pass the shown `definition_hash` (or, for `approve --all-from`, the pinned commit). |
| `reason-invalid` | 1 | The `accept-risk --reason` is empty, longer than 500 characters, not one line, or looks like a secret; it is never echoed. |
| `approval-changed` | 3 | The definition or pin changed since the preview, or `--expect` does not match; nothing was written. |
| `source-changed` | 3 | A Git source was removed or re-pinned while a command worked on it; nothing was written. |
| `lock-corrupt` | 3 | `lock.toml` breaks a rule; it is never rewritten. |
| `approvals-corrupt` | 3 | `approvals.toml` breaks a rule; it is never rewritten. Also a write whose content would not read back (refused, nothing written). |
| `git-auth-failed` | 4 | `git` reported failed authentication; dalo-mcp never prompts. Its output is never shown. |
| `git-host-unknown` | 4 | `git` refused an unknown or changed SSH host key. |
| `git-unreachable` | 4 | `git` could not reach the host or the repository. |
| `git-ref-not-found` | 4 | The requested ref does not exist on the remote. |
| `git-failed` | 4 | Any other `git` failure; the hint names the subcommand and the exit status only. Also a `servers/` tree of more than 1000 entries. |
| `git-not-found` | 4 | `git` is not on `PATH`; only `source add-git` and `source refresh` need it. |
| `git-timeout` | 4 | A `git` call did not finish in time (network calls: 120 s) and was stopped. |
| `io-error` | 4 | A file-system operation failed; only the error kind is reported. |
<!-- error-codes:end -->

## Rule codes

Rule codes appear in `rule` of problems and in `config-corrupt` hints.

| Code | Where | Meaning |
|---|---|---|
| `toml-syntax` | file, config | Not valid TOML (including duplicate keys). |
| `not-utf8` | file, config | Not UTF-8. |
| `file-too-large` | file | Larger than 64 KiB. |
| `not-regular-file` | file | A symlink, FIFO or other special file. |
| `unreadable` | file | The file cannot be read. |
| `invalid-stem` | file | The file stem breaks the name rule. |
| `unknown-key` | file, config | A key that the table does not allow. |
| `missing-field` | file, config | A required field is missing. |
| `wrong-type` | file, config | A field has the wrong TOML type. |
| `unsupported-type` | file | Unknown `transport.type` or `auth.type`. |
| `invalid-env-entry` | file | An env entry is not exactly `{ forward = true }` or `{ value = "..." }`. |
| `transport-mismatch` | file | `env` on http, or `auth` on stdio. |
| `non-finite-float` | file | NaN or infinity in an override table. |
| `name-rule` | file, config | A name or id breaks the name rule. |
| `name-mismatch` | file | `name` differs from the file stem. |
| `variable-name` | file | A variable name breaks `^[A-Za-z_][A-Za-z0-9_]*$`. |
| `header-name` | file | A header name is not an RFC 9110 token. |
| `client-secret-without-client-id` | file | `client_secret_env` without `client_id`. |
| `command-rule` | file | `command` is empty, relative or starts with `~`. |
| `url-invalid` | file | `url` is not URL-shaped (including whitespace, control characters, an unclosed `[` or an invalid port) or has no host. |
| `url-scheme` | file | Not `https`, or non-loopback `http` without `transport.allow_insecure_http = true`. |
| `url-query` | file | `url` carries a query. |
| `url-userinfo` | file | A URL-shaped value or a Go DSN carries user info. |
| `variable-syntax` | file | Variable syntax in a checked position. |
| `secret-name` | file | The name heuristic matched. |
| `secret-prefix` | file | A known secret prefix. |
| `secret-jwt` | file | A JWT. |
| `secret-hex` | file | A hex run of at least 32 characters outside digest contexts. |
| `secret-entropy` | file | A high-entropy token. |
| `override-key` | file | A `harness.<id>` key that the adapter does not allow, or deliberately excludes, or a key other than `approval_mode` in a `harness.codex.tools.<tool>` table, `output_token_limit` included (`validate`). |
| `override-type` | file | A `harness.<id>` value of the wrong type or outside its range (`validate`). |
| `override-transport` | file | A `harness.<id>` key that is not valid for the definition's transport, such as `harness.codex.cwd` on http (`validate`). |
| `override-tool-name` | file | A `harness.codex.tools` tool name that is not 1–128 characters from `[A-Za-z0-9_.-]` or looks like a secret (secret prefix, JWT or hex run); the name is never shown (`validate`). |
| `policy-ownership-conflict` | file | Local Codex approval ownership is combined with centrally managed `default_tools_approval_mode` or `tools` values; remove the conflicting desired policy before validation can succeed (`validate`). |
| `tool-policy-empty` | file | `[tool_policy]` is empty, or its `tools` table is missing or empty (see [Neutral tool policy](#neutral-tool-policy)). |
| `tool-policy-limit-to-invalid` | file | `tool_policy.limit_to` is empty, or an entry is not `codex` or `claude`, or is repeated. |
| `tool-policy-value-invalid` | file | A `tool_policy.tools` value is not `allow`, `ask` or `deny`; the value is never shown. |
| `tool-policy-tool-name-too-long` | file | A `tool_policy.tools` tool name is longer than 128 characters; the name is never shown. |
| `tool-policy-tool-name-invalid` | file | A `tool_policy.tools` tool name is not from `[A-Za-z0-9_.-]` or looks like a secret; the name is never shown. |
| `tool-policy-full-name-too-long` | file | The policy reaches Claude Code and `mcp__<server>__<tool>` is longer than 128 characters; the message names the tool and the rule. |
| `tool-policy-tool-name-ambiguous` | file | The policy reaches Claude Code and two tool names map to one Claude Code rule (`.` becomes `_`); the message names both tools and the Claude Code rule they share. |
| `tool-policy-dotted-allow` | file | The policy reaches Claude Code and `allow` names a tool with `.`; the message names the tool and the rule. `limit_to = ["codex"]` removes the whole policy from Claude Code. |
| `tool-policy-native-conflict` | file | `tool_policy` next to `harness.codex.tools`, `default_tools_approval_mode`, `enabled_tools`, `disabled_tools` or `approval_policy = "local"`. |
| `invalid-value` | config | A value outside its allowed set or range. |
| `duplicate-entry` | config | A duplicate id, path, priority, selection or harness. |
| `hidden-file` | notice | A hidden entry in `servers/`. |
| `non-toml-file` | notice | A non-`.toml` entry in `servers/`. |
| `subdirectory` | notice | A subdirectory in `servers/`. |

## JSON documents

### Envelope

With `--json`, stdout carries exactly one JSON document:

```json
{
  "schema_version": 1,
  "ok": true,
  "data": {},
  "problems": [],
  "error": null
}
```

- `schema_version`: always `1`.
- `ok`: `true` on exit 0, `false` otherwise.
- `data`: the command's document on success, `null` on failure. `sync`, `adopt`, `uninstall` and
  `doctor` are the exception: on a non-zero exit after planning (1, 3, or 4 for a harness-level
  environment problem) they still carry their document, together with `ok: false` and the
  aggregate `error`. So do a blocked [`approve`](#approve) and an
  [`approve --all-from`](#approve---all-from) with blocked servers (`approval-blocked`, exit 1),
  and the [`assistant`](#assistant-1) commands on every exit. Global errors carry `data: null`.
- There are no per-document versions: documents only grow by added keys under `schema_version` 1.
- `problems`: an array of problems; only `resolve` and `sync` report any.
- `error`: `null` on success, otherwise `{ "code": "<error code>", "hint": "<text>" }`.

Warnings go to stderr as `warning: ...` lines, never to stdout. Usage errors (exit 2) are printed
by clap as text on stderr, with nothing on stdout.

In text output (without `--json`), control characters in names and messages, such as an ESC in a
file name, are escaped `escape_debug`-style (`\u{1b}`), so they cannot drive the terminal; the
layout's own line breaks and tabs are kept. JSON output carries the real value, escaped by JSON.

### Problems

Every problem has all of these keys; keys that do not apply are `null`.

```json
{
  "code": "invalid-definition",
  "server": "github",
  "source": "team",
  "file": "servers/github.toml",
  "rule": "secret-prefix",
  "field": "transport.args[1]",
  "line": 6,
  "column": 22,
  "message": "servers/github.toml in source `team` breaks rule `secret-prefix`"
}
```

The closed list of problem codes:

| Code | Keys set | Meaning |
|---|---|---|
| `invalid-definition` | `source`, `file`, `rule`; `server` when the stem is a valid name; `field`, `line`, `column` for problems inside the file | A file in an available source is invalid. |
| `invalid-winner` | `server`, `source`, `file`, `rule`, and the position when known | A selected server is held because its highest-priority file is invalid. |
| `not-offered` | `server` | A selected server is offered by no source. |
| `source-unavailable` | `source`; `server` for a held server | A source is unavailable (one problem per source), and a selected server is held because of it (one problem per server). |
| `shadowed` | `server`, `source`, `file` | A definition is shadowed by a higher-priority one. |
| `notice` | `source`, `file`, `rule` | An entry of `servers/` was ignored. |
| `pending-approval` | `server`, `source`, `file` | A selected server is held because its Git-source winner is not approved. |
| `risk-not-accepted` | `server`, `source`, `file` | A selected server is held because the audit findings of its winner are not accepted. |
| `audit-finding` | `server`, `source`, `file` | A selected server's winner has a launcher audit finding (one problem per finding; the message names the rule and the launcher). For a directory source it is a warning only. |
| `orphaned-approval` | `server`, `source` | An approval, accepted risk or revoked marker in `approvals.toml` belongs to a source that is no longer a registered Git source with the recorded URL (removed, re-added with another URL, or now a directory source). An approval or risk applies to nothing; a revoked marker still blocks the server from that source id, and while the id is not a registered Git source it still revokes the server when no source offers it. |

Problems are sorted by code, server, source, file, line and column, in the order of the table
above. Messages are built from codes, names and paths only.

### `init`

```json
{ "store": "/home/me/.dalo/mcp", "created": ["/home/me/.dalo/mcp", "/home/me/.dalo/mcp/.lock", "/home/me/.dalo/mcp/config.toml", "/home/me/.dalo/mcp/local", "/home/me/.dalo/mcp/local/servers", "/home/me/.dalo/mcp/.hash-key"], "dry_run": false }
```

`created` lists absolute paths in creation order: root, `.lock`, `config.toml`, `local`,
`local/servers`, `.hash-key`; empty when the store is complete. A dry run lists what would be created, in the
same order.

### Source object

`source add`, `source add-git`, `source list` and `source remove` share this object:

```json
{ "id": "team", "kind": "directory", "path": "/home/me/team-mcp", "priority": 10, "builtin": false, "available": true, "url": null, "ref": null, "commit": null, "trusted": null }
```

`url`, `ref`, `commit` and `trusted` are `null` for a directory source. For a Git source, `path` is
its location `<store>/sources/<id>`, `commit` is the pin from `lock.toml` (`null` when none is
recorded), and `available` is `false` unless the snapshot is stamped with the pin.

### `source add`

```json
{ "source": { "id": "team", "kind": "directory", "path": "/home/me/team-mcp", "priority": 10, "builtin": false, "available": true, "url": null, "ref": null, "commit": null, "trusted": null }, "dry_run": false }
```

### `source add-git`

```json
{ "source": { "id": "personal", "kind": "git", "path": "/home/me/.dalo/mcp/sources/personal", "priority": 11, "builtin": false, "available": true, "url": "git@github.com:me/mcp.git", "ref": "main", "commit": "4f2a9c0d8e7b6a5f4e3d2c1b0a9f8e7d6c5b4a39", "trusted": true }, "offered": ["github", "linear"], "dry_run": false }
```

`offered` lists the names the new snapshot offers (valid or not), sorted. A dry run reports the
same document from a clone under `TMPDIR`, which is deleted afterwards.

### `source refresh`

```json
{ "source": { "id": "personal", "kind": "git", "path": "/home/me/.dalo/mcp/sources/personal", "priority": 11, "builtin": false, "available": true, "url": "git@github.com:me/mcp.git", "ref": "main", "commit": "<new commit>", "trusted": true },
  "previous_commit": "<old commit>", "commit": "<new commit>", "rewrite": false, "recloned": false,
  "changes": [
    { "server": "github", "change": "changed", "file": "servers/github.toml", "definition_hash": "<64 hex>", "previous_hash": "<64 hex>",
      "problem": { "rule": "secret-prefix", "field": "transport.args[1]", "line": 6, "column": 22 },
      "findings": [{ "rule": "unpinned-npm-package", "launcher": "npx", "args": ["pkg@latest"] }],
      "approval_policy_changes": {
        "before": { "default_mode": null, "tools": [{ "tool": "web_fetch", "mode": "prompt" }], "hidden": [] },
        "after": { "default_mode": null, "tools": [{ "tool": "web_fetch", "mode": "approve" }], "hidden": [] },
        "changes": [{ "field": "tools.web_fetch.approval_mode", "tool": "web_fetch", "before": "prompt", "after": "approve" }] },
      "tool_policy_changes": {
        "tools": [{ "tool": "web_fetch", "before": "ask", "after": "allow" }],
        "limit_to": { "before": null, "after": ["codex"] } },
      "view": { "transport": "stdio", "url": null, "allow_insecure_http": false, "insecure_http_warning": null, "env": ["GITHUB_TOKEN"], "headers": [], "variables": ["GITHUB_TOKEN"], "auth": null, "override_keys": [], "oauth_client_id": false, "policy_ownership": null, "local_policy": null, "approval_policy": null, "hidden": [], "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@2025.4.8"], "url_path": null, "cwd": null },
      "approval": "pending-approval" }
  ], "dry_run": false }
```

`changes` is sorted by server; `change` is `added`, `changed` or `removed`. `definition_hash`,
`problem`, `findings`, `view` and `approval` describe the new definition (`null` for a removed
one; `problem` is `null` for a valid one and `definition_hash` and `view` for an invalid one).
`previous_hash` is the old `definition_hash`. `approval` is the gate verdict under the current
approvals: `approved`, `pending-approval`, `risk-not-accepted` or `revoked`. `view` is the
[approval view](#approval-view): the redacted view plus `command`, `args`, `url_path` and `cwd`.
`approval_policy_changes` is the pin-to-pin Codex policy diff of two valid definitions (`null`
otherwise or when unchanged); under a neutral policy it carries the `disabled_tools` change as in
the sync report (`deny_changes`, left out when empty). `tool_policy_changes` is the pin-to-pin diff
of the [neutral tool policy](#neutral-tool-policy) of two valid definitions: `tools` lists each tool
whose permission was added, removed or changed (`before` and `after` are `allow`, `ask`, `deny` or
`null` when the tool is not listed; sorted by tool, accepted names only), and `limit_to` is `null`
when unchanged, else `{ "before", "after" }` (each sorted, `null` when absent). It is `null` when
neither definition has `tool_policy`, when they have the same one, and for an added, removed or
invalid definition; a dropped `tool_policy` lists every tool as removed. Text: `tool_policy:
<tool>: <before> -> <after>` (`absent` for an unlisted tool), `tool_policy: limit_to: <before> ->
<after>` (`all` when absent), and the new-`allow` warning for a tool that becomes `allow` (see
[Approval](#approval)).
On a directory source, `previous_commit` and `commit` are `null` and `changes` is empty.

### `source trust`

```json
{ "source": { "id": "personal", "kind": "git", "path": "/home/me/.dalo/mcp/sources/personal", "priority": 11, "builtin": false, "available": true, "url": "git@github.com:me/mcp.git", "ref": "main", "commit": "<commit>", "trusted": true }, "changed": true, "dry_run": false }
```

### `source list`

```json
{ "sources": [
  { "id": "team", "kind": "directory", "path": "/home/me/team-mcp", "priority": 10, "builtin": false, "available": true, "url": null, "ref": null, "commit": null, "trusted": null },
  { "id": "local", "kind": "directory", "path": "/home/me/.dalo/mcp/local", "priority": 0, "builtin": true, "available": true, "url": null, "ref": null, "commit": null, "trusted": null }
] }
```

Sources are sorted by descending priority, so `local` comes last.

### `source remove`

```json
{ "source": { "id": "team", "kind": "directory", "path": "/home/me/team-mcp", "priority": 10, "builtin": false, "available": true, "url": null, "ref": null, "commit": null, "trusted": null }, "no_longer_offered": ["github"], "dry_run": false }
```

### `source remove` (leftover cleanup)

```json
{ "source": null, "cleanup": { "id": "personal", "pin": false, "checkout": true }, "no_longer_offered": [], "dry_run": false }
```

When the id is no longer registered but a Git source removal left its pin or checkout behind,
`source remove` only cleans that up: `source` is `null`, `cleanup.pin` and `cleanup.checkout` tell
whether the pin in `lock.toml` and the directory `sources/<id>` were (in a dry run: would be)
removed, and `no_longer_offered` is always empty. `config.toml` is not rewritten.

### `select`

```json
{ "server": "githb", "harnesses": ["all"], "offered": false, "suggestions": ["github"], "replaced": false, "dry_run": false }
```

`harnesses` is `["all"]` or the sorted list of `claude` and `codex`. `offered` tells whether any
source offers the name; `suggestions` lists up to three similar offered names when it is not
offered, and is empty otherwise (see [Suggestions](#suggestions)); `replaced` whether an existing
selection was replaced.

### `select --all-from`

```json
{ "source": "personal", "selected": ["github", "linear"], "already_selected": ["fetch"], "dry_run": false }
```

`selected` lists the newly selected servers, `already_selected` the offered ones that kept their
selection; both sorted.

### `unselect`

```json
{ "server": "github", "dry_run": false }
```

### `approve`

```json
{ "server": "github", "source": "personal", "url": "git@github.com:me/mcp.git", "file": "servers/github.toml",
  "definition_hash": "<64 hex>", "view": { "transport": "stdio", "url": null, "allow_insecure_http": false, "insecure_http_warning": null, "env": ["GITHUB_TOKEN"], "headers": [], "variables": ["GITHUB_TOKEN"], "auth": null, "override_keys": [], "oauth_client_id": false, "policy_ownership": null, "local_policy": null, "approval_policy": null, "hidden": [], "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@2025.4.8"], "url_path": null, "cwd": null },
  "findings": [{ "rule": "unpinned-npm-package", "launcher": "npx", "args": ["pkg@latest"] }], "findings_hash": "<64 hex>",
  "problem": { "rule": "toml-syntax", "field": null, "line": 1, "column": 8 },
  "approved": true, "newly_approved": true, "blocked": null,
  "dropped_hashes": [{ "definition_hash": "<64 hex>", "reason": "broader-approve" }], "dry_run": false }
```

`findings_hash` is `null` without findings; `problem` is set (and `definition_hash` and `view` are
`null`) for an invalid definition. `blocked` is `null`, `risk-not-accepted` or
`invalid-definition`; a blocked approval exits 1 with `approval-blocked` and this document as
`data`. `approved` tells whether the hash is approved after the command (in a dry run: already
approved), `newly_approved` whether it was (or would be) added.

### `approve --all-from`

```json
{ "source": { "id": "personal", "kind": "git", "path": "/home/me/.dalo/mcp/sources/personal", "priority": 11, "builtin": false, "available": true, "url": "git@github.com:me/mcp.git", "ref": "main", "commit": "<commit>", "trusted": true },
  "commit": "<commit>",
  "approved": [{ "server": "github", "file": "servers/github.toml", "definition_hash": "<64 hex>", "newly_approved": true,
    "approval_policy": { "default_mode": "prompt", "tools": [{ "tool": "web_fetch", "mode": "approve" }], "hidden": [] },
    "dropped_hashes": [{ "definition_hash": "<64 hex>", "reason": "broader-approve" }] }],
  "blocked": [{ "server": "fetch", "file": "servers/fetch.toml", "reason": "risk-not-accepted", "definition_hash": "<64 hex>", "findings": [{ "rule": "unpinned-npm-package", "launcher": "npx", "args": ["pkg@latest"] }],
    "approval_policy": null }],
  "dry_run": false }
```

`reason` is `risk-not-accepted`, `invalid-definition` or `revoked`. Any blocked server makes the
command exit 1 with `approval-blocked`; the clean servers are approved anyway.

### `accept-risk`

```json
{ "server": "fetch", "source": "personal", "url": "git@github.com:me/mcp.git", "file": "servers/fetch.toml",
  "definition_hash": "<64 hex>", "view": { "transport": "stdio", "url": null, "allow_insecure_http": false, "insecure_http_warning": null, "env": ["GITHUB_TOKEN"], "headers": [], "variables": ["GITHUB_TOKEN"], "auth": null, "override_keys": [], "oauth_client_id": false, "policy_ownership": null, "local_policy": null, "approval_policy": null, "hidden": [], "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github@2025.4.8"], "url_path": null, "cwd": null },
  "findings": [{ "rule": "unpinned-npm-package", "launcher": "npx", "args": ["pkg@latest"] }], "findings_hash": "<64 hex>", "problem": null,
  "approved": false, "dry_run": false }
```

The reason is stored in `approvals.toml` and never shown. `approved` tells whether the server is
approved for its current definition after the acceptance.

### `revoke`

```json
{ "server": "github", "source": "personal", "url": "git@github.com:me/mcp.git", "had_approval": true, "dry_run": false }
```

### `resolve`

```json
{ "store": "/home/me/.dalo/mcp", "servers": [
  { "name": "github", "status": "resolved", "reason": null, "source": "team", "file": "servers/github.toml",
    "harnesses": ["all"], "transport": "stdio", "auth": null, "forwarded_env": ["GITHUB_TOKEN"],
    "definition_hash": "<64 hex>", "core_hash": "<64 hex>", "findings": [], "audited": false },
  { "name": "linear", "status": "hold", "reason": "invalid-winner", "source": "local", "file": "servers/linear.toml",
    "harnesses": ["claude"], "transport": null, "auth": null, "forwarded_env": null,
    "definition_hash": null, "core_hash": null, "findings": [], "audited": false },
  { "name": "fetch", "status": "hold", "reason": "pending-approval", "source": "personal", "file": "servers/fetch.toml",
    "harnesses": ["all"], "transport": null, "auth": null, "forwarded_env": null,
    "definition_hash": "<64 hex>", "core_hash": null,
    "findings": [{ "rule": "unpinned-python-package", "launcher": "uvx", "args": ["mcp-server-fetch"] }], "audited": true }
] }
```

Servers are sorted by name. `resolve` shows only name, status, reason, origin source
and file, harnesses, transport kind, auth kind (`null` for stdio), forwarded variable names,
both hashes, audit findings and audit state. Apart from the finding arguments described below,
it never shows literal values, `args` or override contents. `forwarded_env` lists the
env forwards of a stdio server, or the auth variables (`var`, `client_secret_env`) of an HTTP
server. For `hold`, `source` names the source that causes the hold; the definition fields are
`null` unless the status is `resolved`. For a valid winner from a Git source with gate data,
`definition_hash` is also set for `hold(pending-approval)`, `hold(risk-not-accepted)` and `revoked`.

Every server has `findings` as an array (never `null`) and `audited` as a boolean. `audited: true`
means the reported winner carries the Git-source approval/audit gate result in this resolution;
`findings` contains that result's findings through the [approval view](#approval-view), or `[]`
when there are none. This applies to valid gated Git winners in `resolved`,
`hold(pending-approval)`, `hold(risk-not-accepted)` and `revoked`. It does not mean the definition
is approved or safe; approval and risk acceptance remain separate decisions.

Without gate data, `audited` is `false` and `findings` is `[]`: local/directory winners, invalid
winners, `hold(source-unavailable)` and `not-offered` selections, and revoked entries without a
valid winning definition. An audited lower-priority Git candidate does not make an unavailable-source
hold audited, and `revoked` alone does not establish audit state. `audited: false` does not mean
the raw launcher audit never ran: local definitions still run it and report findings as warning
problems, not as server gate findings.

### `sync`

```json
{ "store": "/home/me/.dalo/mcp", "dry_run": false, "harnesses": [
  { "harness": "codex", "scope": "user", "file": "/home/me/.codex/config.toml", "status": "synced",
    "created": false, "error": null, "notices": ["harness not present"],
    "entries": [
      { "name": "linear", "operation": "add", "outcome": "applied", "reason": null, "notice": null,
        "policy_ownership": "managed", "hash_domain": "dalo-mcp-entry-v1",
        "local_policy": null, "revocation_blocked": false,
        "hash": "<64 hex>", "display_hash": null, "error": null,
        "gaps": [ { "field": "auth.client_secret_env", "severity": "note", "reason": "manual step: ..." } ],
        "approval_policy_changes": { "kind": "add", "take_over_preview": false,
          "before": { "default_mode": null, "tools": [], "hidden": [] },
          "after": { "default_mode": "prompt", "tools": [ { "tool": "web_fetch", "mode": "approve" } ], "hidden": [] },
          "changes": [ { "field": "tools.web_fetch.approval_mode", "tool": "web_fetch", "before": null, "after": "approve" } ] },
        "permission_rule_changes": null, "widening": null }
    ] }
] }
```

- `status`: `synced`, `not-present` (nothing created), `location-changed`, `unsupported` (an inline
  or dotted `mcp_servers` root, or a Claude Code `mcpServers` that is not an object) or `failed`
  (with `error`; for a harness-CLI adapter also when an entry failed).
- `error` of a harness: `null`, or `{ "code", "hint" }`: its own error, or the most severe entry
  error.
- `operation`: see [Operations](#operations); a `drift` found by the Claude Code adapter right
  before a removal replaces the planned operation. `outcome`: `applied` (written), `planned` (a
  dry run would write or record it), `failed` (the harness write failed), `rolled-back` (an Update
  failed and the previous entry was restored), `lost` (an Update removed the entry and could not
  add it again; the next sync re-adds it), `recorded` (only the write state changed: take-over,
  refresh, relocate, orphaned), `unchanged`, `blocked` (counts toward exit 1) or `kept` (held).
- `error` of an entry: `null`, or its own `{ "code", "hint" }` (Claude Code: `harness-cli-failed`,
  `harness-cli-timeout`, `harness-verify-failed`, ...).
- `reason`: the hold reason for `held`: `invalid-winner`, `source-unavailable` or `not-offered`.
- `notice`: a hint such as how to resolve drift, or `null`.
- `hash`: the read-back hash of an owned entry that dalo-mcp wrote itself (`written`), `null`
  otherwise. `display_hash`: the keyed display hash of an owned entry dalo-mcp did not write (a
  take-over), `null` otherwise or without a `.hash-key` (see [Display hashes](#display-hashes)).
  Never the plain hash of a foreign entry.
- `gaps`: `field`, `severity` (`note` or `important`) and `reason`.
- `approval_policy_changes`: for a Codex entry whose tool approval policy changes, `kind` (`add`,
  `update`, `remove` or `drift`), `before` (the policy read from the actual entry), `after` (the
  policy of the rendering; for `drift` what `sync --take-over` would write, marked by
  `take_over_preview`, and empty for a server that is no longer desired) and `changes` (per
  `field`, the `tool` or `null` for the server default, and the mode `before` and `after`, `null`
  when absent). Only validated modes and accepted tool names are shown. `null` for every other
  entry. Under a neutral `tool_policy` ([Neutral tool policy](#neutral-tool-policy)), `before` and
  `after` also carry `disabled_tools` (the accepted names of the denied tools, sorted and
  deduplicated), and `deny_changes` lists each tool that enters or leaves `disabled_tools`:
  `{ "tool", "before", "after" }`, with `before` and `after` `true` when the tool is listed, sorted
  by `tool`. Both keys are left out when empty, so the output without `tool_policy` is unchanged.
  Text: `approval policy (<kind>): disabled_tools: <tool>: absent -> listed` (or `listed ->
  absent`). A Codex `deny` removed by hand is re-added as an `update` (fail closed), not reported
  as drift, when it is the only difference; its notice reads "a denied tool was removed from
  `disabled_tools` outside dalo-mcp and is denied again; change `tool_policy` to allow it" (see
  [Drift and take-over of a policy](#drift-and-take-over-of-a-policy)). The policy keys come from
  the current definition: when `tool_policy` is dropped from it, or its server is no longer
  desired, the `update` or `remove` is shown in the native scope, so the modes that leave are
  `changes` but the `disabled_tools` elements that leave with the policy are not listed in
  `deny_changes` (dalo-mcp keeps no record of the scope an entry was written under, and a native
  `disabled_tools` override is never a deny change); the write removes them all the same.
- `permission_rule_changes`: the owned Claude Code permission rules of the entry's server, see
  [`permission_rule_changes`](#permission_rule_changes); `null` for a Codex entry and for a Claude
  Code entry whose server is not resolved with a `tool_policy` that reaches Claude Code while the
  target holds no rule records for it (a held server that was never synced included).
- `widening`: `null`, or `{ "harness", "target" }`, see [`widening`](#widening).
- `policy_ownership`: `managed` or `local` for a recorded Codex entry, otherwise `null`.
- `hash_domain`: `dalo-mcp-entry-v1` for managed ownership or `codex-connection-v1` for local
  ownership, otherwise `null`; domains are not interchangeable.
- `local_policy`: the safe user-layer observation, or `null`; it includes scope, machine-local and
  effective-scope disclosures, validation, inherited defaults, and safe tool observations.
- `revocation_blocked`: whether persistent state blocks silent reactivation after revocation.

Harnesses come in adapter order (`codex`, then `claude`), entries sorted by name; problems are the
resolver's (see [Problems](#problems)). In text
mode each harness prints one line, then one line per entry (`operation`, name, outcome), then its
notices and gaps; a dry run ends with "Dry run: nothing was written."

#### `permission_rule_changes`

The value for a Claude Code entry whose server is resolved with a `tool_policy` that reaches Claude
Code, or whose target holds rule records (owned or pending) for the server. It is `null` for every
other entry, also for a held server (for example `hold(pending-approval)`) that was never synced
and so has no rule records:

```json
{ "settings": "/home/me/.claude/settings.json",
  "rules": [
    { "array": "allow", "rule": "mcp__github__read_file", "change": "add", "phase": "loosening", "outcome": "applied" },
    { "array": "ask", "rule": "mcp__github__create_issue", "change": "keep", "phase": null, "outcome": "unchanged" },
    { "array": "deny", "rule": "mcp__github__delete_repo", "change": "re-add", "phase": "tightening", "outcome": "applied" }
  ],
  "conflicts": [
    { "kind": "server-wide", "source": "project-settings", "array": "allow", "rule": "mcp__github__*" }
  ],
  "other_rules": 1, "refused": null }
```

- `settings`: the user settings path the rules are written to or recorded for, as resolved before
  following a symlink. For `location-changed` without `--relocate`, the recorded path. When the
  target's current settings file is refused, the refused file, also for rules recorded at another
  path.
- `rules`: every rule of the rendering and every rule record of the server, sorted by array
  (`allow`, `ask`, `deny`) and rule. A rule that moves to another array appears twice: a `remove`
  and an `add`.
- `rules[].array`: `allow`, `ask` or `deny`. `rules[].rule`: `mcp__<server>__<tool>`.
- `rules[].change`: `add` (a rule of the definition that dalo-mcp writes and then owns), `re-add` (an
  owned rule missing from its array, written again: a lost `deny` or `ask` always, fail closed; a
  lost `allow` only with `sync --harness claude --take-over <server>`), `remove` (an owned rule
  that dalo-mcp removes), `keep` (an owned rule that is present and still wanted) or `take-over` (an
  identical manual rule adopted as owned without a write, with `--take-over`).
- `rules[].phase`: `tightening` (an added or re-added `deny` or `ask`, a removed `allow`; written
  before the entry step) or `loosening` (a removed `deny` or `ask`, an added or re-added `allow`;
  written after the entry step verifies); `null` for `keep` and `take-over`. One exception: the
  removal of the owned `allow` of an update that ends `lost` is a `tightening` change written after
  the entry step, because there is no entry left that could use it.
- `rules[].outcome`: `planned`, `applied`, `failed`, `blocked`, `skipped`, `unchanged`, `recorded`,
  `drift`, `collision`, `frozen` or `waiting`:

| Outcome | When | Exit code |
|---|---|---|
| `planned` | a dry run would write it, or record a take-over | the entry's |
| `applied` | written and settled (a removal: gone) | the entry's |
| `failed` | the settings write failed; the entry has `outcome` `failed` and the error `io-error` (exit 4) or, when the read-back does not match, `harness-verify-failed` (exit 3) | the entry's |
| `blocked` | the settings file was refused; see below | 3 |
| `skipped` | a loosening change whose entry step did not verify in this run; the next sync retries it | the entry's |
| `unchanged` | a `keep` | the entry's |
| `recorded` | a `take-over`: only the write state changed | the entry's |
| `drift` | a lost owned `allow` (change `re-add`): per-rule drift; the entry operation does not change | the entry's |
| `collision` | an identical manual rule exists (change `add`); it stays unowned; the entry and the other rules are still written | the entry's |
| `frozen` | the entry is `drift`, `held` (also `hold(pending-approval)`), `unsupported` or `location-changed` without `--relocate` | the entry's |
| `waiting` | the entry is `collision`, `identical-collision` or `blocked` | the entry's |

- While an entry is frozen or waiting, owned rules are kept (`keep`), and every other change of the
  plan, a removed `allow` included, has the outcome `frozen` or `waiting`. The re-add of a lost
  owned `deny` or `ask` is never frozen or waiting: it is always attempted.
- **Recorded settings path.** Rules recorded for another user settings path than the target
  resolves to now (after `CLAUDE_CONFIG_DIR` changed, or after `target set-path`) are frozen
  without `--relocate`, whatever the entry operation, and `settings` names the recorded path. A
  lost owned `deny` or `ask` is still re-added there (change `re-add`), for every entry that is not
  being removed (`remove`, `orphaned`); nothing else is written there, and every refusal of the
  writer applies to that file as well (a refusal blocks the entry, `claude-settings-refused`). The
  recorded path must be absolute and named `settings.json`; otherwise, and when a server's records
  span several settings paths, the rules stay frozen without a read. A recorded configuration
  directory that no longer exists is never created again: the rules stay `frozen` without a write
  (a lost `deny` or `ask` included), and a harness notice reads "the recorded Claude Code settings
  location <directory> no longer exists; its permission rules stay frozen and are not written
  there; run `dalo mcp sync --relocate` or `dalo mcp unmanage <server> --harness claude` to resolve it".
  A missing `settings.json` in an existing recorded directory is still created for the re-add.
  The recorded path stays reserved as a destination of its target.
- **`sync --relocate`** releases the rule records of the old settings path, as it releases
  relocated entries, and plans the rules fresh at the current path (an `add` each, written in the
  write order). It never edits the old file. A harness notice names every rule left behind there:
  `relocated permission rules from <old path>: dalo-mcp no longer owns `<rule>` (<array>), ...; any of
  them still in that file stays there as a manual rule`. A dry run releases nothing and says what
  it would do: `would relocate permission rules from <old path>: dalo-mcp would no longer own
  `<rule>` (<array>), ...; any of them still in that file would stay there as a manual rule`.
- `conflicts`: manual rules that conflict with the policy. They are reported only and never block.
  Sorted by source (`user-settings` first), array and rule.
- `conflicts[].kind`: `contradicting` (the identifier of a policy rule in another array),
  `same-rule` (the identifier of a policy rule in the same array of the project settings; in the
  user settings, an identical manual rule is the rule-level `collision` above) or `server-wide`
  (`mcp__<server>` or `mcp__<server>__*`).
- `conflicts[].source`: `user-settings` (the target's user `settings.json`, the file its rules are
  read from) or `project-settings` (the working directory's `.claude/settings.json` and
  `.claude/settings.local.json`). The project files are read only when the workspace is trusted
  (`hasTrustDialogAccepted` of the working directory's project entry, the rule of the approval
  read), without following a symlink and capped at 1 MiB; only `permissions.allow`, `ask` and
  `deny` are deserialized, and of their elements only the forms above leave the read. A project
  file that is the user settings file (the working directory is the home directory) is not read
  twice. A project file that exists but cannot be read (a symlink, invalid JSON, a
  `permissions` that is not an object) is named in a harness notice, "the project settings file
  <path> cannot be read; its permission rules are not checked for conflicts", and not inspected.
  A rule dalo-mcp owns in another array of the user settings (a rule moving arrays) is not a
  conflict. `conflicts[].array`: `allow`, `ask` or `deny`.
- `other_rules`: the number of further distinct manual rules (per array and file) in the inspected
  settings files whose identifier starts with `mcp__<server>__` and that no shown form covers, such
  as rules for tools outside the policy or patterns. They are never shown.
- `refused`: the refusal code of the user settings file (such as `invalid-json`, `duplicate-key` or
  `stale`), or `null`. A refused file blocks every Claude Code entry of that target that has a
  `tool_policy` or rule records: `operation` and `outcome` `blocked`, every rule `blocked`, and the
  entry `error` `{ "code": "claude-settings-refused", "hint" }`, whose hint names the refused
  settings path and the refusal code. The command exits 3. Other entries proceed. A `take-over` in
  a refused write is not recorded (`blocked`). A refusal in the loosening half, after the entry
  step ran (a file changed while dalo-mcp was editing it, `stale`), keeps the entry's own `operation`
  and `outcome` (for example `add` and `applied`): only the rules that write did not write are
  `blocked`, the rules already settled keep their outcome, and the entry still carries the error
  `claude-settings-refused` (exit 3) and the notice part "the Claude Code user settings file was
  refused after the entry step; the remaining permission rules of this entry wait until it is
  fixed". The next sync writes them. An update that ends `lost` keeps its `lost` error, the
  primary failure, also when the removal of its owned `allow` is then refused: the refusal shows
  only in `refused`, the `blocked` rule and that notice part. The owned `allow` then stays without
  its entry until the next sync, which re-adds the entry first (as `vanished`).
- Entry notices: the entry `notice` gains these parts, joined with `; ` after the operation notice
  and in this order:
  - a re-added `deny` or `ask`: "a managed `deny` or `ask` rule was removed outside dalo-mcp and
    re-added; run `dalo mcp unmanage <server> --harness claude` to stop managing its rules";
  - a `drift` rule: "a managed `allow` rule was removed outside dalo-mcp; run `dalo mcp sync --harness
    claude --take-over <server>` to restore it";
  - a `collision` rule: "an identical permission rule exists and is not managed by dalo-mcp; run
    `dalo mcp sync --harness claude --take-over <server>` to manage it";
  - a tool that loses its last owned rule: "removed permission rules fall back to Claude Code's own
    prompting". A Codex entry whose tool loses its `tool_policy` mode or `disabled_tools` element
    gets "removed approval rules fall back to the server default mode or the tool annotations".
- Harness notices of a Claude Code report, each added once:
  - when a rule change is `tightening` and `applied` or `planned`: "restart running Claude Code
    sessions: a running session may not enforce tightened permission rules and can drop them when
    it rewrites settings.json";
  - when any rule change is `applied` or `planned`: "managed and enterprise settings and the
    project settings of other repositories are not inspected; they can add or override permission
    rules".
- Text: below the entry line, one line per rule except a `keep`, `permission rule: <change>
  <array> <rule> (<outcome>)`; a refusal as `permission rules: <settings> refused (<code>)`; one
  line per conflict, `permission rule conflict (<kind>, <source>): <array> <rule>`; and, when
  `other_rules` is not 0, `permission rules: <n> other rule(s) for this server not shown`.
- Exit code: the field has no effect of its own. Per-rule `drift`, `collision`, `frozen`,
  `waiting` and `skipped`, and every conflict, never raise the exit code above the entry's own; only
  a refusal (exit 3) and a failed write (the entry error) do.

#### `widening`

```json
{ "harness": "claude", "target": "default-claude" }
```

`widening` is set when this run applies, or a dry run would apply, rules or a Codex policy from a
`tool_policy` to a (harness, target) pair that holds no records for the server, while the
server's `definition_hash` is unchanged since the last applied hash: for example after `select`
adds a harness or after a new target. `harness` and `target` (the target id) name the pair. The
first application after an approval or a hash change is not widening (`null`), and so is every
entry without a `tool_policy`. A Claude Code entry widens when a rule of it is added or re-added
(`applied` or `planned`), a Codex entry when it is written (`add` or `update`, `applied` or
`planned`) with a policy that reaches Codex. The baseline is the records of every target at the
start of the run: a pair holds records for a server when it has an entry record (owned or pending)
or a permission-rule record of it, and the last applied hashes are the `definition_hash`es of the
server's owned entry records in every harness and target. A server without any record, and a hash
that no record carries (after an approval of a new hash or another hash change), is not widening.
Each target of a multi-target `sync` is its own run, so a target synced earlier by the same command
is part of the baseline of a later one. No confirmation is needed, and the exit code does not
change. Text:
`widening: tool_policy reaches target <target> (<harness>) for the first time, without a new
approval`.

### `adopt`

The `data` of a preview, also on exit 1 (refusals) and 3 or 4; after `--apply` it adds `written`
and the `sync` document of the scoped sync.

```json
{ "store": "/home/me/.dalo/mcp", "repository": "/home/me/work/app", "apply": false,
  "display_hashes": true,
  "servers": [
    { "name": "tasks", "harnesses": ["claude", "codex"], "verdict": "duplicate", "from": null,
      "file": "/home/me/.dalo/mcp/local/servers/tasks.toml",
      "definition": { "transport": "stdio", "url": null, "allow_insecure_http": false,
                      "insecure_http_warning": null, "env": ["TASKS_TOKEN"], "headers": [],
                      "variables": ["TASKS_TOKEN"], "auth": null, "override_keys": [],
                      "oauth_client_id": false, "policy_ownership": null, "local_policy": null,
                      "approval_policy": null, "hidden": ["args", "command"] },
      "entries": [
        { "entry": "claude:user:tasks", "harness": "claude", "scope": "user", "path": null,
          "file": "/home/me/.claude.json", "display_hash": "<64 hex>", "write": "update",
          "before": { "transport": "stdio", "url": null, "allow_insecure_http": false,
                      "insecure_http_warning": null, "env": ["TASKS_TOKEN"], "headers": [],
                      "variables": [], "auth": null, "override_keys": [], "oauth_client_id": false,
                      "policy_ownership": null, "local_policy": null,
                      "approval_policy": null, "hidden": ["args", "command", "env.values"] },
          "after": { "transport": "stdio", "url": null, "allow_insecure_http": false,
                     "insecure_http_warning": null, "env": ["TASKS_TOKEN"], "headers": [],
                     "variables": ["TASKS_TOKEN"], "auth": null, "override_keys": [],
                     "oauth_client_id": false, "policy_ownership": null, "local_policy": null,
                     "approval_policy": null, "hidden": ["args", "command"] },
          "changed": ["env.TASKS_TOKEN"], "gaps": [],
          "replaced_fields": [ { "field": "env.TASKS_TOKEN", "var": "TASKS_TOKEN" } ],
          "outcome": null, "error": null }
      ],
      "replaced": [ { "origin": "claude:user:tasks", "field": "env.TASKS_TOKEN", "kind": "env", "var": "TASKS_TOKEN" } ],
      "kept_literals": [],
      "normalizations": [ { "origin": "claude:user:tasks", "field": "env.TASKS_HOME", "kind": "empty-default" } ],
      "variables": [ { "name": "TASKS_TOKEN", "field": "env.TASKS_TOKEN", "origin": "claude:user:tasks",
                       "status": "ok", "accepted": false } ],
      "refusals": [], "notices": [] }
  ],
  "refusals": [], "notices": [], "written": null, "sync": null, "retry": null }
```

- `verdict`: `single`, `duplicate`, `conflict`, or `null` when an origin cannot be imported.
  `from`: the `--from` origin, or `null`. `harnesses`: the selection the apply writes.
  `definition`: the redacted view of the definition, `null` when it cannot be built.
- `entries[]`: one per origin. `scope`: `user`, `local` or `project`; `path`: the repository root
  of a project-scope origin. `write`: `none`, `update`, `add` or `null` (not planned).
  `before`, `after`: redacted views (see [Redaction](#redaction)). `changed`: native field names.
  `gaps`: the rendering's `note` gaps. `replaced_fields`: what the record will carry. `outcome`,
  `error`: the scoped sync's outcome (see [`sync`](#sync-1)) and error after an apply, else
  `null`; a harness that failed as a whole gives its status (such as `failed`) and error.
- `replaced[].kind`: `env`, `bearer-header` or `header`. `normalizations[].kind`: `empty-default`,
  `default-dropped`, `scopes-sorted` or `env-vars-sorted`. `variables[].status`: `ok`, `missing`
  or `differs`; `origin` is the entry whose literal was compared (`null` for the client secret);
  `accepted` tells whether an `--allow-*` flag accepted it. Variable names (`replaced[].var`,
  `replaced_fields[].var`, `variables[].name`) are shown as `<redacted-key>` when they do not look
  like a name.
- `kept_literals`: the names of the env literals kept with `--keep-literal`.
- `refusals[]` (per server, and at the top for flags): `entry` (or `null`), `field` (or `""`),
  `reason` (see [Refusals](#refusals)) and `suggestions` (similar entry references for
  `not-found`, else empty).
- `written`: after an apply, `{ "definitions": [paths], "selections": [names] }`, also when the
  scoped sync failed; `null` otherwise. `sync`: the scoped sync's `sync` document, or `null`.

In text mode, each server prints one line (name, file, verdict, `from`, selection), the definition
view, per origin a line with `write`, `display_hash` and the outcome, its `before`, `after`,
`changed` and gaps, then the replaced literals, normalizations, variables, refusals and notices.
A preview ends with the `--expect` flags for `--apply`.

### `unmanage`

Ownership and selections are released under the shared store lock. If selection changes
are needed, the ownership save also persists a minimal recovery intent in `state.toml`
(`pending_releases`, a JSON-encoded metadata string). It contains the normalized request
scope, selection before/after values and retained-rule/local-policy disclosures, never
native entry contents or secrets. Existing state files remain readable.

A failed initial state save leaves ownership unchanged (`release-state-save-failed`). A
failed config save leaves ownership released and recovery pending (`release-config-incomplete`).
A failed final intent cleanup leaves the config persisted (`release-cleanup-incomplete`).
All three return nonzero status and a scoped retry command in text and JSON errors.
Repeat that command to finish; a dry run previews recovery without changing bytes.
After successful completion another repeat returns `not-managed` as usual.

Recovery requires an equivalent server/target/harness scope. Omitted filters and equivalent
explicit compatibility-target filters are interchangeable; narrower, broader and overlapping
different requests cannot advance an intent. A partially completed multi-target retry skips
completed targets and finishes the pending ones; unrelated `not-managed` results remain errors.
Changed affected selections cause `release-conflict` and retain the intent. Restore the
recorded selection and repeat the indicated command before making other changes.

Cooperating CLI commands block overlapping selection mutations, re-adoption, mutating sync
(including `--take-over`), target removal/path changes and destructive uninstall while recovery
is pending. Unrelated scopes and read-only commands continue. Complete recovery before directly
editing the affected selections: equality cannot distinguish an external edit that restores
exactly the recorded before value. Native entries, Claude permission rules and Codex machine-local
approvals stay unchanged throughout recovery; successful retry reports the original disclosures.

```json
{ "server": "github", "harnesses": ["codex"], "selection": ["claude"], "converted_from_all": true, "selection_removed": false, "local_policy_released": false, "notice": null, "rules_left_behind": [ { "settings": "/home/me/.claude/settings.json", "array": "deny", "rule": "mcp__github__delete_repo" } ], "dry_run": false }
```

`harnesses` lists the harnesses whose records were removed; `selection` is the server's harness list
afterwards (`null` when the server is not selected any more); `converted_from_all` tells whether an
`all` selection became an explicit list; `local_policy_released` discloses that a Codex local-policy
release left the complete native entry and machine-local approvals unchanged.
`rules_left_behind` is `null` when no permission-rule record was released, otherwise every released
Claude Code rule as `{"settings", "array", "rule"}` (the recorded user settings path, `allow`, `ask`
or `deny`, and the rule `mcp__<server>__<tool>`), sorted by settings path, array and rule. Nothing
is written to the settings file: the rules stay there as manual rules. In text mode each rule adds
a line `Left behind the permission rule `<rule>` (<array>) in <settings>: dalo-mcp no longer owns it`
(`Would leave behind ...` in a dry run).

### `inventory`

```json
{ "store": "/home/me/.dalo/mcp", "initialized": true, "repository": "/home/me/work/app",
  "display_hashes": true, "notices": [],
  "harnesses": [
    { "harness": "codex", "notices": [], "scopes": [
      { "scope": "user", "path": null, "file": "/home/me/.codex/config.toml", "present": true,
        "trust": null, "orphaned": false, "error": null, "entries": [
        { "name": "github", "class": "unmanaged", "hash": null, "display_hash": "<64 hex>",
          "policy_ownership": null, "hash_domain": null, "revocation_blocked": false,
          "shadowed_in": [ { "scope": "project", "path": "/home/me/work/app" } ], "approval": null,
          "view": { "transport": "stdio", "url": null, "allow_insecure_http": false,
                    "insecure_http_warning": null, "env": ["GITHUB_TOKEN"], "headers": [],
                    "variables": ["GITHUB_TOKEN"], "auth": null,
                    "override_keys": ["default_tools_approval_mode", "tools"], "oauth_client_id": false,
                    "policy_ownership": "managed", "local_policy": null,
                    "approval_policy": { "default_mode": "prompt",
                                         "tools": [ { "tool": "web_fetch", "mode": "approve" } ],
                                         "hidden": [] },
                    "hidden": ["args", "command", "env.values"] },
          "import": { "ok": true, "gaps": [],
                      "replaced": [ { "field": "env.GITHUB_TOKEN", "kind": "env", "var": "GITHUB_TOKEN" } ],
                      "normalizations": [] } }
      ] },
      { "scope": "project", "path": "/home/me/work/app", "file": "/home/me/work/app/.codex/config.toml",
        "present": true, "trust": "trusted", "orphaned": false, "error": null, "entries": [] }
    ] }
  ],
  "same_name": [
    { "name": "github", "verdict": "conflict", "places": [
      { "harness": "codex", "scope": "user", "file": "/home/me/.codex/config.toml" },
      { "harness": "claude", "scope": "user", "file": "/home/me/.claude.json" } ] }
  ] }
```

- Harnesses come in adapter order (`codex`, then `claude`). Scopes: `user` first, then Claude
  Code's `local` scopes by project path, then the `project` scopes (Codex layers root first);
  entries are sorted by name.
- `scope`: `user`, `local` or `project`; `path`: the project path (`local`) or repository root
  (`project`), `null` for `user`. `present`: the file exists (for `user` also when only the
  harness binary is on `PATH`). `trust`: `trusted`, `untrusted` or `unknown-trust` for a project
  scope, `null` otherwise. `orphaned`: a local scope whose project path no longer exists.
  `error`: `null` or `{ "code", "hint" }`, by path and position only.
- `class`: see [Inventory](#inventory). `hash` and `display_hash`: see
  [Display hashes](#display-hashes). `approval`: `approved`, `disabled`, `pending` or `unknown` for
  a Claude Code `.mcp.json` entry, `null` otherwise. `view`: the redacted view (see
  [Redaction](#redaction)), `null` for names-only and absent entries. `import`: `ok`, the import
  `gaps` (`field`, `reason`), the `replaced` literals (`field`, `kind` `env`, `bearer-header` or
  `header`, `var`) and the declared `normalizations` (`field`, `kind`), `null` for names-only and
  absent entries.
- `same_name`: `verdict` `duplicate`, `conflict` or `undetermined`, with the places in discovery
  order.
- `policy_ownership`: `managed` or `local` for a recorded Codex entry, otherwise `null`.
- `hash_domain`: the ownership hash domain, or `null`.
- `revocation_blocked`: whether persistent state blocks silent reactivation after revocation.

In text mode the inventory prints the repository, then per scope a heading (harness, scope,
path, file, trust, orphaned), its error and one tab-separated line per entry (name, class, hashes,
approval, view, import gaps, shadowing), then the same-name groups and the notices.

### `status`

```json
{ "store": "/home/me/.dalo/mcp", "initialized": true, "display_hashes": true, "auth": true,
  "missing_variables": ["GITHUB_TOKEN"],
  "notices": ["variables are checked in this shell only; a harness launched from a GUI (a desktop app, a dock or a launcher) can see a different environment"],
  "harnesses": [
    { "harness": "codex", "scope": "user", "file": "/home/me/.codex/config.toml", "status": "read",
      "error": null, "notices": [],
      "entries": [
        { "name": "github", "desired": "resolved", "reason": null, "source": "team",
          "recorded": "owned", "adopted_from": null, "vanish_count": 0, "actual": "present",
          "policy_ownership": "managed", "hash_domain": "dalo-mcp-entry-v1",
          "local_policy": null, "revocation_blocked": false, "management_notices": [],
          "hash": "<64 hex>", "display_hash": null, "operation": "unchanged",
          "missing_variables": ["GITHUB_TOKEN"], "login": "not-applicable",
          "permission_rules": null }
      ] }
  ] }
```

- Harnesses come in adapter order (`codex`, then `claude`), entries sorted by name.
  `missing_variables` (top level) is the sorted union of the entries' lists. `notices` always
  starts with the GUI caveat; with `--auth` it also holds the `claude mcp get` warning.
- `status` of a harness: `read`, `not-present`, `failed` (with `error` `{ "code", "hint" }`),
  `location-changed` or `unsupported`.
- `desired`: `resolved`, `held`, `revoked` or `not-selected`; `reason` (for `held`):
  `invalid-winner`, `source-unavailable`, `not-offered`, `pending-approval` or
  `risk-not-accepted`; `source`: the source of the winning or holding definition.
  `recorded`: `owned`, `pending` or `none`. `adopted_from`: `<harness>:<scope>` or `null`.
  `actual`: `present`, `absent` or `unknown`. `hash`, `display_hash`: see
  [Display hashes](#display-hashes). `operation`: an [operation](#operations) such as `add`,
  `update`, `remove`, `drift`, `vanished`, `held` or `unchanged`, or `null` when the harness was not
  planned. `login`: `logged-in`, `needs-login`, `not-applicable` or `unknown` with `--auth`, `null`
  otherwise.
- `permission_rules`: `null` for a Codex entry and for a Claude Code entry whose target holds no
  owned `deny` or `ask` rule record of that server, otherwise
  `{ "state", "missing": [{ "array", "rule" }], "reason" }`. `state`: `ok`, `missing` or
  `cannot-verify`. `missing` lists the owned rules not in the target's user `settings.json`, sorted
  (`array`: `deny` or `ask`), and is empty unless `state` is `missing`. `reason`: for
  `cannot-verify`, the refusal code of the settings file (such as `invalid-json` or
  `duplicate-key`) or `location-changed` when the rules are recorded for another settings file;
  `null` otherwise. A lost owned `allow` and pending rule records are not reported here. The field
  is read-only, never blocks and does not change `operation` or the exit code; the next sync re-adds
  a missing `deny` or `ask` (see [`permission_rule_changes`](#permission_rule_changes), change
  `re-add`). In text mode a `missing` state adds `permission rules missing: <array> <rule>, ...` to
  the entry line and a `cannot-verify` state `permission rules: cannot verify (<reason>)`; `ok` and
  `null` add nothing.

In text mode each harness prints one line (harness, scope, file, status), its error and notices,
then one tab-separated line per entry (`desired`, `recorded`, `actual`, the next sync operation,
hashes, origin, vanishes, missing variables, login, and missing or unverifiable permission rules),
then the missing variables and the notes.

### `doctor`

The `data` of every run, also on exit 1 (`doctor-failed`).

```json
{ "store": "/home/me/.dalo/mcp", "repository": "/home/me/work/app", "auth": false,
  "summary": { "ok": 15, "warn": 0, "error": 0 },
  "checks": [
    { "check": "harness-version", "severity": "ok", "harness": "claude", "server": null, "code": null,
      "message": "`claude --version` reports 2.1.317 (Claude Code), which is newer than the newest verified version 2.1.316; it is not verified yet",
      "hint": "dalo-mcp may still work; check `dalo mcp sync --dry-run` before writing",
      "verified": false }
  ] }
```

- `check`: `store`, `state`, `hash-key`, `lock`, `approvals`, `source-leftover`,
  `harness-version`, `git`, `discovery`, `harness-config`, `drift`, `location-changed`, `pending`,
  `recurring-vanish`, `shadowing`, `static-token`, `insecure-http`, `pending-approval`,
  `name-length`, `permission-rules`, `credential-names`, `managed-policy` or `login`, in this order
  (see [Doctor](#doctor)). `severity`: `ok`, `warn` or `error`. `harness`, `server`: what the check
  is about, or `null`. `code`: the error code behind the check (such as `config-corrupt` or
  `git-not-found`), the problem code `orphaned-approval` for an orphaned approval or
  `source-leftover` for leftover Git-source state, the reason code of a `permission-rules` check
  that cannot verify, or `null`. `hint`: what to do, or `null`.
  `verified`: on a `harness-version` check that read a version, `true` for a verified version and
  `false` otherwise (also when its severity is `ok`); `null` on every other check.
- `repository`: the current repository, `null` when the store could not be read. `summary`: the
  number of checks per severity.

In text mode each check prints one tab-separated line (severity, check, harness, message, error
code) and its hint indented below, then the summary.

### `next`

```json
{ "action": "select", "command": "dalo-mcp select --all-from examples --dry-run",
  "reason": "nothing is selected yet, and source `examples` offers servers", "server": null }
```

- `action`: `init`, `sync`, `doctor`, `inspect-sync`, `resolve`, `check-name`, `approve`,
  `accept-risk`, `set-variables`, `not-offered`, `select`, `adopt`, `add-source` or `none` (see
  [Next](#next)). `command`: the command to run (a preview where one exists), or `null`.
  `reason`: one sentence; it names servers, files and variable names, never values. `server`: the
  server the advice is about, or `null`.

### `uninstall`

The `data` of every run after planning, also on exit 1, 3 and 4.

```json
{ "store": "/home/me/.dalo/mcp", "apply": true, "dry_run": false,
  "harnesses": [
    { "harness": "claude", "scope": "user", "file": "/home/me/.claude.json", "status": "ready",
      "error": null, "notices": [],
      "entries": [
        { "name": "notes", "action": "release", "outcome": "applied", "adopted_from": "claude:project",
          "replaced_fields": [ { "field": "env.NOTES_TOKEN", "var": "NOTES_TOKEN" } ],
          "notice": "dalo-mcp drops its ownership and writes nothing; the entry stays as it is; it reads these variables instead of the literals adoption replaced: NOTES_TOKEN (env.NOTES_TOKEN)" }
      ] }
  ],
  "purge": { "requested": true, "follow_store_link": false, "include_local_repo": false,
             "local_is_git": false, "store_root_symlink": false,
             "target": "/home/me/.dalo/mcp",
             "entries": ["/home/me/.dalo/mcp/config.toml", "/home/me/.dalo/mcp/local", "/home/me/.dalo/mcp/.lock"],
             "blocked": [ { "reason": "location-changed", "harness": "codex" } ], "deleted": false },
  "sync": null, "notices": [] }
```

- `apply`: whether `--apply` was given; `dry_run`: whether nothing was written (a preview, or
  `--apply --dry-run`).
- `status` of a harness: `ready`, `not-present`, `failed` (with `error`, such as
  `harness-cli-not-found`), `location-changed` or `unsupported`.
- `action`: `remove`, `release`, `forget`, `drifted`, `location-changed` or `unsupported` (see
  [Uninstall](#uninstall)). `outcome`: `planned` (preview), `applied`, `failed` (the removal failed;
  see `sync`; or the step that removes or releases the entry stopped at an error) or `left` (the entry and its record are left). `adopted_from`: `<harness>:<scope>` or
  `null`. `replaced_fields`: the fields whose literals adoption replaced, with their variables.
- `purge`: `requested` (`--purge`), `follow_store_link`, `include_local_repo`, `local_is_git`
  (`local/.git` exists in the target), `store_root_symlink`, `target` (the directory the entries
  are deleted from), `entries` (the existing known entries, in deletion order), `blocked` (`reason`
  `location-changed`, `harness-cli-not-found`, `harness-failed`, `store-root-symlink` or
  `local-is-git`, with the `harness` or `null`) and `deleted`.
- `sync`: after an apply with removals, the [`sync`](#sync-1) document of the scoped removals (one
  entry in `harnesses` per harness with removals); `null` otherwise.

For a Codex local-policy release, the complete native entry and machine-local approvals remain
unchanged. The notice says that the server remains configured and potentially callable; release is
not server removal or security revocation.

In text mode each harness prints one line, its error and notices, then per entry a line (action,
name, outcome, origin) with its notice; then the purge (`Purge would delete`, `Purged` or `Purge
blocked`) and the notices.

### `assistant`

The `data` of `assistant install`, `assistant status` and `assistant uninstall`, on every exit
except a global error.

```json
{ "command": "install", "version": "0.1.0", "dry_run": false,
  "dalo": { "state": "absent", "version": null },
  "targets": [
    { "harness": "claude", "path": "/home/me/.claude/skills/dalo-mcp", "state": "missing", "reason": null,
      "own": false, "installed_version": null, "action": "install", "outcome": "applied", "error": null },
    { "harness": "codex", "path": "/home/me/.agents/skills/dalo-mcp", "state": "modified", "reason": "extra-file",
      "own": true, "installed_version": null, "action": "refuse", "outcome": null,
      "error": { "code": "assistant-target-modified", "hint": "/home/me/.agents/skills/dalo-mcp was changed after dalo-mcp wrote it; dalo-mcp leaves it as it is (review it and remove it by hand)" } }
  ],
  "probes": [
    { "harness": "codex", "path": "/home/me/.codex/skills/dalo-mcp", "state": "missing", "reason": null }
  ],
  "leftovers": [
    { "harness": "claude", "path": "/home/me/.claude/skills/.dalo-mcp-staging.x1Yz9Q", "own": true,
      "in_progress": false, "action": "remove", "outcome": "applied", "error": null }
  ],
  "dalo_commands": [],
  "notices": [] }
```

- `command`: `install`, `status` or `uninstall`. `version`: the version the embedded skill is
  stamped with. `dry_run`: whether nothing was written (`status`, or `--dry-run`).
- `dalo.state`: `absent`, `present` or `unknown`; `dalo.version`: the reported version, or `null`.
- `targets`: the Claude Code folder, then the Codex folder. `path`: `null` for `target-unknown`.
  `state`: `missing`, `update-available`, `current`, `modified`, `foreign`, `superseded`,
  `dalo-present`, `dalo-unknown` or `target-unknown`, before the command ran (see
  [Assistant](#assistant)). `reason`: why a folder is `foreign` or `modified`, otherwise `null`.
  `own`: whether the folder carries a dalo-mcp receipt. `installed_version`: the `dalo_version` of
  an own, unmodified folder, otherwise `null`. `action`: `install`, `update`, `remove`, `none` or
  `refuse`; for `status` it is the action `install` would take, and an install refusal shows as
  `none` with its `error`. `outcome`: `planned`, `applied` or `failed` for `install`, `update` and
  `remove`, otherwise `null`. `error`: `{ "code", "hint" }` of a refusal or a failed write, or
  `null`.
- `probes`: the probed Codex folders, with `state` `missing`, `update-available`, `current`,
  `modified`, `foreign` or `superseded`, and `reason`.
- `leftovers`: the leftovers of interrupted writes in the targets' `skills` folders (see
  [Assistant](#assistant)), as found before the command ran. `own`: whether it provably holds
  only dalo-mcp's files. `in_progress`: whether it was modified in the last 10 minutes, so that
  another dalo-mcp run may still be writing it; it is then never touched. `leftovers[].action`:
  `remove` or `none`; for `status` the action `install` would take. `leftovers[].outcome`:
  `planned`, `applied` or `failed` for `remove`, otherwise `null`. `leftovers[].error`:
  `{ "code", "hint" }` of a failed removal (`io-error`), or `null`.
- `dalo_commands`: the Dalo commands when Dalo is present and some folder is `dalo-present`,
  otherwise empty. `notices`: plain sentences for the user.

In text mode the first line names the skill version and Dalo's state; each folder prints one
tab-separated line (harness, state with reason, action with outcome, path) with its error below;
then each probe that holds something, each leftover (`<harness> leftover`, `in-progress`, `own`
or `changed`, action with outcome, path), the Dalo commands and the notices.
