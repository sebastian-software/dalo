# Auth and logins

## OAuth first

Prefer OAuth for remote servers: the tokens stay inside the harness, and no secret sits in the
environment. A static token (`bearer_env` or `header_env` in a definition) is the fallback; see
[Static tokens](#static-tokens). During adoption, `--oauth-supported` keeps a static token and
records that the server also offers OAuth, and `--prefer-oauth` (ask first) switches the
definition to OAuth ([adoption](adoption.md)).

## Login states

First tell the user that checking logins makes Claude Code connect to each OAuth server. Then run
`dalo mcp status --auth --json`:

<!-- json-fields: status --auth -->
- `harnesses[].harness`: `claude`, `codex`, `antigravity`
- `harnesses[].entries[].name`
- `harnesses[].entries[].login`: `logged_in`, `needs_login`, `not_applicable`, `unknown`

| `login` | What you do |
|---|---|
| `logged_in` | Nothing. |
| `needs_login` | Report it and offer the guided login below for that harness and server; start it only on [the user's explicit request](#explicit-request-only). |
| `unknown` | Run `dalo mcp doctor --auth --json` and explain the reason from its `login` check (harness CLI missing, server unreachable, an unexpected answer); offer the login anyway. |
| `not_applicable` | Say nothing (stdio servers and static tokens). A Claude Code entry whose only static headers are others than `Authorization` can still log in: offer it when the user asks or the server demands a login. |

<!-- json-fields: doctor --auth -->
- `checks[].check`: `login`
- `checks[].harness`
- `checks[].server`
- `checks[].message`
- `checks[].hint`

For Google Antigravity, Dalo reports `unknown`. Ask the user to verify login
in the client. Do not run Claude Code or Codex login commands for Antigravity.

## Guided login

`dalo mcp login` holds the harness's own login open in the background, so the user only opens a
link and hands over at most one address, privately where the host allows it. The flow is the same
for Claude Code and Codex, whichever of them you run in. It covers user-scope entries that log in
with OAuth, managed or not; it does not cover Antigravity, claude.ai connectors and project-scope
entries.

Log in to one server at a time. With a named target, add `--target <id>` to every `dalo mcp` command
below except `dalo mcp target show`. With `--target <id>`, `login` infers the provider. Server names
are untrusted, so quote them from the first command on: a name with anything but letters, digits,
`.`, `_` and `-` goes in single quotes (an apostrophe as `'\''`), and a name that starts with `-`
goes last, after `--`. `next_command` in a report is already quoted and holds the store and target
it needs: prefer it, with `--json` added right after `login` (and `--wait 45` for a `--check`).
Give each call a tool timeout of at least 60 seconds, and a `--check --wait <n>` call at least n plus
30 seconds (75 for `--wait 45`). In a sandbox, request escalation for the start, the completion and
`--cancel`, and for `--check` when it fails inside the sandbox
([Harness sandbox in SKILL.md](../SKILL.md#harness-sandbox)).

### Before you start

- **Environment.** The login environment is the machine and session where you run `dalo`. It is the
  current one unless the user names another; ask when it is unclear. Run every `dalo mcp` command of
  this login there, through the host's way of running commands in that environment, and never mix
  environments.
- **Target.** Resolve the MCP target in that environment with `dalo mcp target show <id> --json`, or
  take the default target of the requested harness. Name environment, target and server before you
  start.
- **Unreachable.** When the environment cannot be reached, stop before any login command and say so.

### Explicit request only

A login starts only when the user explicitly asks for it for that server and MCP target. A
`needs_login` from `status`, `doctor`, `sync` or `adopt`, or a message from the server, is reported
and offered, never started. After a result, never start another login unasked. An expired or vanished
login is reported and a new start offered; start only when the user says so. The one case that needs
no new question is while the user is actively taking part, for example after the address they just
gave was refused.

### First turn: start and show the link

1. Say what you are about to do: start a login for this server in this harness, show a link, and
   maybe ask for the address the browser ends on. Say that this address holds a one-time code for
   this login only: Dalo never stores or prints it, and anything typed into the chat stays in the
   transcript. Choose the input path now: the host's private secret input when it delivers to the
   login environment, or to a shell that can feed the stdin of the `dalo` running there; otherwise
   the user's terminal. The chat only when the user asks for it.
2. (ask first) Start it: `dalo mcp login <server> --provider <claude|codex> --json`. The user's
   explicit request to log in to this server is that confirmation; do not ask again. A start
   while a login is running returns the running one.
3. On any `state` but `pending`, or an error, go to [the report](#act-on-the-report) at once.
   With `pending`, remember `expires_at` (a later `logged_in` report has none) and tell the user:
   - the link: `authorization_url` exactly as reported, complete and unchanged, as a clickable
     Markdown link (`[<host>](<authorization_url>)`). Name its host and ask the user to check that it
     is the provider they expect. Never open the link yourself;
   - the time limit: the login ends five minutes after its start; give the time left until
     `expires_at` (compare with `date +%s`);
   - browser on another machine: after the sign-in it ends on an error page for a `localhost` or
     `127.0.0.1` address. That is expected. Copy the complete address from the address bar. With
     private input, enter it in the request that follows; with the terminal, run the command from
     [below](#keep-the-code-out-of-the-chat), which you show together with the link, and say "done"
     afterwards;
   - browser on the same machine as the harness: the page completes by itself. With private input,
     dismiss the request or say "done" once it has; with the terminal, just say "done".
4. With private input, request the address now ([below](#hand-over-the-address-and-wait)). With the
   terminal, end your turn and wait for the user's answer.

### Hand over the address and wait

Never ask for an access token, a refresh token or a password.

**Private input.** Request the browser address there; the request is the wait. Let it end about
60 seconds before `expires_at`, so the check that follows still falls inside the window and is
verified. The host delivers the value as a file. Pass it only by redirecting it into the `dalo`
command, in the shell where the file lives, feeding the stdin of the `dalo` that runs in the login
environment:

```sh
dalo mcp login <server> --provider <claude|codex> --callback-stdin --json < "<delivered file>"
```

Never `cat` the file, substitute it, put it in a variable or an argument, read it, or copy or move it
anywhere else; when the redirection is not possible where the file lives, use the terminal. Dalo
validates the value and sends nothing on a mismatch. Afterwards let the host discard the file as its
secret mechanism defines.

**What follows.** `--callback-stdin` already waits and verifies: act on its own report first
([table](#act-on-the-report)). Run `dalo mcp login <server> --provider <claude|codex> --check --wait 45 --json`
only when that report is `pending` with a `next_command` ending in `--check`, after the user said
"done", or when the private request was dismissed or timed out (the page may have completed by
itself). Wait once; repeat once while `expires_at` lies ahead; then hand back to the user. After a
dismissed or timed-out request, wait only once: when that still ends `pending`, offer the terminal
path while `expires_at` lies ahead; otherwise report the expiry and offer a new start.

### The address in the chat

Only when the user explicitly asks to paste the address into the chat. Say that the conversation
transcript, and maybe the log of your shell call, keeps this one-time code. It must be one URL
without spaces or line breaks that starts with `http://` and a local host (`localhost`, `127.0.0.1`
or `[::1]`). Otherwise do not run anything and do not repair it: ask for the complete address again,
the same way as before. An address with `error=` instead of `code=` is valid too: it means that the
sign-in was denied or refused. Pass the address on stdin only, in a heredoc with a quoted delimiter;
never put it in an argument, a variable or a file, and never repeat it in your answer:

```sh
dalo mcp login <server> --provider <claude|codex> --callback-stdin --json <<'DALO_CALLBACK'
<pasted address>
DALO_CALLBACK
```

### Keep the code out of the chat

The terminal path. The user runs the `next_command` of the start report, the one that ends in
`--callback-stdin`, exactly as reported in their own terminal on the machine of the harness. Dalo asks for the address there; then they say "done".
Their terminal may lack your environment: for a default target, read `file` from
`dalo mcp target show default-<harness> --json`. Unless it is `~/.claude.json` or
`~/.codex/config.toml`, put `CLAUDE_CONFIG_DIR=<dir>` (Claude Code) or `CODEX_HOME=<dir>` (Codex) in
front of the command, with the quoted directory of that file.
If they prefer the [manual login](#manual-login) and a login is already running, run `--cancel`
first.

### Act on the report

<!-- json-fields: login -->
- `state`
- `authorization_url`
- `expires_at`: Unix seconds
- `detail`
- `verification`: `null` unless `state` is `logged_in` within the login window
- `verification.state`: `connected`, `authenticated`, `needs_login`, `unknown`
- `verification.check`
- `verification.detail`
- `next_command`

<!-- json-values: login state -->
| `state` | What you do |
|---|---|
| `logged_in` | [Result](#result). |
| `pending` after `--callback-stdin` | `next_command` ends in `--callback-stdin`: the harness refused the address (the warning in `problems`), so ask for the complete address again, the same way as before; if it is refused again, `--cancel` and start anew. `next_command` ends in `--check`: the address arrived, so [wait](#hand-over-the-address-and-wait); never ask for the address again. Once `expires_at` has passed, report it and offer a new start. |
| `pending` after "done" or a wait | After an address given in their own terminal, point back to that terminal once the waits are used. Otherwise the browser has not completed the login: ask what it shows; on a `localhost` error page, ask for its address, the same way as before. |
| `starting` | No link yet: run a plain `--check` after a few seconds; with `pending`, show the link as in the first turn. |
| `expired`, `none` | No login is waiting; an older link or address no longer works. Report it and offer a new start; start only when the user says so ([explicit request](#explicit-request-only)). |
| `failed` | Explain `detail`; no link is shown for a login that failed before it waited. Unless the address already had `error=`, ask whether the user declined the sign-in; then offer a new start. If the background process stopped unexpectedly, your sandbox may have ended it: offer a start with escalation. If it fails again, offer the [manual login](#manual-login). |
| `cancelled` | The result of `--cancel`, also for a login whose background process had died. In that case the harness can hold its port for up to five minutes: if a new login fails at once, wait that long. |

On an error instead of a report:

- `login_callback_mismatch`: nothing was sent and the login still waits. Explain the reason and ask
  for the address again, the same way as before; it may come from an older link. `--check` shows the
  current link again.
- `login_not_pending`: the message says why. When the last login succeeded, [report the result](#result);
  after `--cancel`, nothing was left to end; otherwise report that no login waits and offer a new start.
- `login_callback_unreachable`: in a sandbox, repeat the completion with escalation if it ran without.
  Otherwise run `--cancel`, start anew and show the new link (the user is taking part).
- `target_context_changed`: no login was started. Check the target with
  `dalo mcp target show <id> --json`, say what changed, then start again.

Other reasons are in [troubleshooting](troubleshooting.md). When the user gives up, end the login
you started, without asking: `dalo mcp login <server> --provider <claude|codex> --cancel --json`.

### Result

The login report already carries the verification, so run no `status --auth` for it. Report one
line: environment, target, server, `state` and `verification.state`, for example "In <environment>,
target <id>: <server> is `logged_in`, verification `connected`." Then by `verification.state`:

| `verification.state` | What you say and do |
|---|---|
| `connected` | Claude Code connected to the server. Done. |
| `authenticated` | Codex holds stored OAuth credentials; this is weaker than a connection test, so say that. |
| `needs_login` | The login ended well but the harness still wants one. Follow the warning's follow-up once: `dalo mcp doctor --auth --target <id> --json` for a managed entry; for any other, the harness's own check in the user's terminal (with the target's variable). Ask only for the status shown for this server, and tell the user not to paste the output, which can hold header and environment values. Do not start another login. |
| `unknown` | With the detail "the login state could not be determined": outside a sandbox follow the warning once as for `needs_login`; inside a sandbox repeat `--check` with escalation while the `expires_at` you remembered lies ahead, then follow the warning. With "Dalo cannot read a login state for this entry": no follow-up; the harness's `logged_in` stands. |
| `null` | The login succeeded, but its window had closed, so nothing was verified. Say so and offer the follow-up above on request. |

After a [manual login](#manual-login) the user's word is the confirmation. Running sessions may need
a restart, or `/mcp` in Claude Code, to use the login.

### Manual login

The fallback when `dalo mcp login` cannot do it, or the user prefers it. The user runs it themselves
in a terminal on the machine of the harness, never you:

- Claude Code: `claude mcp login --no-browser -- <name>`, or `/mcp` in a session;
- Codex: `codex mcp login --no-browser -- <name>`.

Quote the name as above. Put `CLAUDE_CONFIG_DIR=<dir>` or `CODEX_HOME=<dir>` in front for a named
target, with the quoted `config_dir` from `dalo mcp target show <id> --json`, and for a default
target whose `file` is not in the standard place ([how to tell](#keep-the-code-out-of-the-chat));
`/mcp` then needs a session started with it.
A `login_failed` message already names the complete command. Then take the user's word as the
[result](#result).

## Re-login after token clearing

Removing and adding a Claude Code OAuth entry clears its stored tokens and client secret. Offer the
[guided login](#explicit-request-only) for an entry when:

- a `sync` result has a gap on it whose reason starts with "re-login needed" (dalo mcp updated a
  remote Claude Code entry);
- an `adopt --apply` used `--accept-relogin` (ask first) for it.

## Client secrets

Some OAuth servers need a client secret next to the client id.

- **Codex** has no environment form for it. Sync reports a manual step (a `note` gap on
  `auth.client_secret_env`): the user opens their Codex configuration in their own editor and
  enters `client_secret` in the server's `oauth` table. You never edit the file and never ask for
  the value.
- **Claude Code** gets it from the variable named in the definition. When the variable was unset
  during sync, the entry was added without a secret (a `note` gap). Then:
  1. The user sets the variable (secret rules in `SKILL.md`) and restarts the agent session, so
     dalo mcp sees it.
  2. (ask first) Run `claude mcp remove -s user <name>`, after saying that it deletes the entry
     together with its stored tokens.
  3. `dalo mcp sync --dry-run --json`, confirm, `dalo mcp sync --json`: dalo mcp adds the entry again, with
     the secret.
  4. Offer the [guided login](#explicit-request-only).

## Static tokens

A server without OAuth reads its token from a variable (`bearer_env` or `header_env`). Name the
variable, never ask for its value, and recommend a secret manager or an untracked env file with
mode 0600 sourced by the shell profile. `dalo mcp status --json` lists unset variables in
`missing_variables`. A definition that keeps a static token but marks OAuth support makes
`dalo mcp doctor --json` warn `static_token`: suggest switching to OAuth when the user is ready.
A machine that cannot hand the variable to its harness can bind a header helper instead
([local credential bindings](#local-credential-bindings)).

## Local credential bindings

A team definition names its token variable (`bearer_env` or `header_env`), and that is the right
default for a machine whose harness inherits the variable. A machine whose harness does not (a
desktop-launched Claude Code or Codex on macOS) or that reads its token from a secret manager binds
the server to a header helper instead. The binding lives only in this machine's
`mcp/bindings.toml`; the definition and the team repository stay the same, so unbound machines keep
the environment token and no machine shows drift. The helper is a program the user owns and the
harness runs; Dalo never runs it, reads its output or stores a header value. A binding never
replaces an approval ([sources and approval](sources-and-approval.md)) and is not part of the
definition hash.

It fits `auth = none`, `bearer_env` and `header_env` over HTTP. An OAuth server refuses it
(`binding_auth_conflict`), a stdio server too (`binding_unsupported`), and Google Antigravity has
no helper setting: its entry keeps the environment token and sync adds a note. Say this when the
user asks.

### Bind a team server

1. The team source offers the server, and the user has approved and selected it
   ([sources and approval](sources-and-approval.md)). `bind` refuses a held, revoked or unselected
   server.
2. Ask first, then preview:
   - (ask first) `dalo mcp bind <server> --from-harness --dry-run --json` takes the helper each
     target's existing same-name entry already has: the user scope, or for Claude Code a
     local-scope entry. A `.mcp.json` helper is never captured.
   - (ask first) `dalo mcp bind <server> --headers-helper <absolute-path> [--arg <a>]... --dry-run --json`
     names the helper the user wrote. Add `--target <id>` to bind one target; different harnesses
     on one machine may use different helper paths. Ask for the path and arguments; never for the
     token. Arguments are stored in plain text, so the user must not put a secret value in one: a
     reference such as an item name is fine.

   <!-- json-fields: bind --dry-run -->
   - `targets[].target`
   - `targets[].origin`
   - `targets[].native_key`
   - `targets[].command`
   - `targets[].args`
   - `targets[].captured_from`: `user`, `local`
   - `targets[].replaces`
   - `targets[].dropped_timeout`
   - `targets[].next`: `sync`, `take_over`
   - `skipped[].target`
   - `skipped[].reason`
   - `skipped[].command`
   - `notices`
   - `helper_time_limit_seconds`
   - `command`
3. Show the user, per target: the origin the binding is pinned to, the native key and the helper
   with its arguments (the preview is the one place that shows them; they can hold a secret-manager
   reference, so show them only to the user), the environment header the entry drops
   (`replaces`), any hand-set timeout a take-over drops (`dropped_timeout`), the `skipped` targets
   and the `notices`, such as a local-scope entry that keeps shadowing in its project. A
   `binding_no_native_helper` target had no helper to capture; its `command` binds it explicitly.
   Relay warnings in `problems`, such as a helper or directory that others can write.
4. State the 10 s limit of the clients ([below](#the-10-second-limit)). Ask whether the helper
   answers from a cache.
5. After the user confirms this preview, (ask first) run the same command without `--dry-run`. It
   writes only `bindings.toml`, never a harness file.
6. Apply the binding with the sync the preview names in `command`. For an existing unmanaged or
   hand-edited entry that is `dalo mcp sync --take-over <server> --dry-run --json`, then
   `dalo mcp sync --take-over <server> --json` (ask first): the entry is replaced by the
   definition rendered with the helper, so the static token header and any hand-set timeout are
   gone ([conflicts and drift](conflicts-and-drift.md#drift)). Otherwise it is
   `dalo mcp sync --dry-run --json`, then `dalo mcp sync --json`. Finish with
   `dalo mcp status --json`: the entry shows `credential_binding` without the command, and a
   second sync reports `unchanged`.

(ask first) `dalo mcp unbind <server> --dry-run --json`, then without `--dry-run`, removes the
binding of the named targets; the next sync renders the environment token again. A rebind shows the
previous helper in `targets[].previous`.

A binding is pinned to the origin (scheme, host and port) of the definition's URL. If a team update
moves the URL to another origin, `dalo mcp sync` blocks that entry (`binding_origin_changed`) and
writes nothing until the user confirms the new origin with `dalo mcp bind` again; a path change on
the same origin needs nothing. `dalo mcp doctor --json` reports a `credential_binding` check for a
helper that is missing or not executable, a helper or directory that others can write, and a
binding whose target or server is gone. It cannot tell whether the helper works, because nothing
runs it.

### The 10-second limit

Claude Code and Codex give a header helper a fixed 10 seconds per connection (measured with Claude
Code 2.1.346 and codex-cli 0.177.4). No setting extends it, and the Codex `startup_timeout_sec`
does not cover the helper. A slow or failing helper fails quietly in the client: Claude Code
connects without headers and shows no error, and Codex skips the server. The usual symptom is a
server that connects but answers `401`, or that is missing in Codex, while `status` and `doctor`
look fine ([troubleshooting](troubleshooting.md#a-bound-server-has-no-credentials)). A secret
manager that asks for a fingerprint or a password can take longer than that, so the helper should
answer from a cache.

### Helper examples

These are examples for the user to adapt, not something Dalo installs or you run. Never read a
secret manager or run a helper yourself; offer the example, and let the user write the file, make it
executable for the owner only (mode `0700`) and keep it out of shared repositories and team
sources. Use absolute paths inside the helper too: a desktop-launched client lacks the terminal
`PATH`, so `jq` and the secret tool need their full paths.

The contract of every helper (the harness runs it without stdin):

- Print one JSON object of header names to string values on stdout, and nothing else. Send
  diagnostics to stderr.
- Exit `0` on success and nonzero on failure, so the client sees "no headers" instead of a broken
  header.
- JSON-escape the token. `jq` does it:
  `jq -n --arg t "$token" '{Authorization: ("Bearer " + $t)}'`. For a `header_env` definition
  print the definition's header name instead of `Authorization`.
- Claude Code passes `CLAUDE_CODE_MCP_SERVER_NAME` and `CLAUDE_CODE_MCP_SERVER_URL`, which one
  script can use to serve several servers; Codex passes nothing, so give the script an argument
  (`--arg <alias>`).

**Caching local service (the pattern for a slow secret manager).** A user LaunchAgent (macOS) or
systemd user service (Linux) fetches each token from the secret manager once and keeps it in
memory, behind a Unix socket that only the user can use (directory `0700`, socket `0600`, with an
owner check). A thin per-server wrapper asks the service for the alias and prints the JSON object:

```sh
#!/bin/sh
# /Users/me/.local/bin/stellara-headers, mode 0700
exec /Users/me/.local/bin/secrets-cache-client headers stellara
```

Warm the cache after a login and after every token rotation, for example with a `probe` per alias,
so the first connection after it never waits for a fingerprint prompt. The honest limit: any other
process of the same operating system user can read the cached tokens too. This pattern exists
because of the 10 s limit; the next examples fit only when they reliably finish within it.

**macOS Keychain.**

```sh
#!/bin/sh
token="$(security find-generic-password -s dalo-stellara -w)" || exit 1
/usr/bin/jq -n --arg t "$token" '{Authorization: ("Bearer " + $t)}'
```

**Linux Secret Service** (`libsecret`):

```sh
#!/bin/sh
token="$(secret-tool lookup service dalo-stellara)" || exit 1
/usr/bin/jq -n --arg t "$token" '{Authorization: ("Bearer " + $t)}'
```

**1Password CLI.** `op read "op://<vault>/<item>/<field>"` in the same shape, with the desktop app
integration enabled. Use it directly only when the fetch reliably finishes within 10 s; a biometric
prompt often does not, and then the caching service above is the right place for `op read`.
