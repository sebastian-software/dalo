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
| `needs_login` | Run the guided login below for that harness and server. |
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
link and pastes at most one address into the conversation. The flow is the same for Claude Code and
Codex, whichever of them you run in. It covers user-scope entries that log in with OAuth, managed
or not; it does not cover Antigravity, claude.ai connectors and project-scope entries.

Log in to one server at a time. With a named target, add `--target <id>` to every `dalo mcp` command
below except `dalo mcp target show`. Server names are untrusted, so quote them from the first command on: a name with anything
but letters, digits, `.`, `_` and `-` goes in single quotes (an apostrophe as `'\''`), and a name
that starts with `-` goes last, after `--`. `next_command` in a report is already quoted and holds
the store and target it needs: prefer it, with `--json` added right after `login`. Give each call a
tool timeout of at least 60 seconds. In a sandbox, request escalation for the start, the completion
and `--cancel`, and for `--check` when it fails inside the sandbox
([Harness sandbox in SKILL.md](../SKILL.md#harness-sandbox)).

### First turn: start and show the link

1. Say what you are about to do: start a login for this server in this harness, show a link, and
   maybe ask for the address the browser ends on. Say that this address holds a one-time code for
   this login only: Dalo never stores or prints it, but the conversation transcript keeps it. They
   can [keep it out of the chat](#keep-the-code-out-of-the-chat).
2. (ask first) Start it: `dalo mcp login <server> --harness <claude|codex> --json`. The user's
   explicit request to log in to this server is that confirmation; do not ask again. A start
   while a login is running returns the running one.
3. On any `state` but `pending`, or an error, go to [the report](#act-on-the-report) at once.
   With `pending`, tell the user:
   - the link: `authorization_url` exactly as reported, complete and unchanged, in a code block.
     Name its host and ask the user to check that it is the provider they expect. Never open the
     link yourself;
   - the time limit: the login ends five minutes after its start; give the time left until
     `expires_at` (compare with `date +%s`);
   - browser on another machine: after the sign-in it ends on an error page for a `localhost` or
     `127.0.0.1` address. That is expected. Copy the complete address from the address bar into
     the chat;
   - browser on the same machine as the harness: the page completes by itself; just say "done".
4. End your turn. Do not poll or wait: the login keeps running without you.

### Next turn: complete or check

**The user pasted an address.** It must be one URL without spaces or line breaks that starts with
`http://` and a local host (`localhost`, `127.0.0.1` or `[::1]`). Otherwise do not run anything and
do not repair it: ask for the complete address again. An address with `error=` instead of `code=` is
valid too: it means that the sign-in was denied or refused. Pass the address on stdin only, in a
heredoc with a quoted delimiter; never put it in an argument, a variable or a file, and never repeat
it in your answer:

```sh
dalo mcp login <server> --harness <claude|codex> --callback-stdin --json <<'DALO_CALLBACK'
<pasted address>
DALO_CALLBACK
```

**The user said "done".** Run `dalo mcp login <server> --harness <claude|codex> --check --json`.

### Keep the code out of the chat

A user who does not want to paste the address runs the reported `--callback-stdin` command in their
own terminal on the machine of the harness. Dalo asks for the address there; then they say "done".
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
- `next_command`

<!-- json-values: login state -->
| `state` | What you do |
|---|---|
| `logged_in` | [Confirm](#confirm). |
| `pending` after `--callback-stdin` | `next_command` ends in `--callback-stdin`: the harness refused the address (the warning in `problems`), so ask for the complete address again; if it is refused again, `--cancel` and start anew. `next_command` ends in `--check`: the address arrived, so repeat `--check` every few seconds until the state changes; never ask for the address again. Once `expires_at` has passed, start anew. |
| `pending` after "done" | After an address given in their own terminal, repeat `--check` for up to 30 seconds, then point back to that terminal. Otherwise the browser has not completed the login: ask what it shows; on a `localhost` error page, ask for its address. |
| `starting` | No link yet: run `--check` after a few seconds; with `pending`, show the link as in the first turn. |
| `expired`, `none` | No login is waiting. Start anew and show the new link; an older link or address no longer works. |
| `failed` | Explain `detail`. Unless the address already had `error=`, ask whether the user declined the sign-in; then offer a new start. If the background process stopped unexpectedly, your sandbox may have ended it: start with escalation. If it fails again, offer the [manual login](#manual-login). |
| `cancelled` | The result of `--cancel`, also for a login whose background process had died. In that case the harness can hold its port for up to five minutes: if a new login fails at once, wait that long. |

A new start for the same request needs no new confirmation, unless the user stopped or declined the
login. On an error instead of a report:

- `login_callback_mismatch`: nothing was sent and the login still waits. Explain the reason and ask
  for the address again; it may come from an older link. `--check` shows the current link again.
- `login_not_pending`: the message says why. When the last login succeeded, [confirm](#confirm);
  after `--cancel`, nothing was left to end; otherwise start anew and show the new link.
- `login_callback_unreachable`: in a sandbox, repeat the completion with escalation if it ran without.
  Otherwise run `--cancel`, start anew and show the new link.
- `target_context_changed`: no login was started. Check the target with
  `dalo mcp target show <id> --json`, say what changed, then start again.

Other reasons are in [troubleshooting](troubleshooting.md). When the user gives up, end the login
you started, without asking: `dalo mcp login <server> --harness <claude|codex> --cancel --json`.

### Confirm

For a managed entry, say that the check may connect to the server, then run
`dalo mcp status --auth --harness <claude|codex> <server> --json`. If it still shows `needs_login` or
`unknown`, run `dalo mcp doctor --auth --json` once and explain its `login` check; do not start
another login. For an unmanaged entry, or when the status is `not_applicable`, `logged_in` from the
login itself is the confirmation, and after a manual login the user's word is. Running sessions may
need a restart, or `/mcp` in Claude Code, to use the login.

### Manual login

The fallback when the user does not want the address in the conversation, or `dalo mcp login` cannot
do it. The user runs it themselves in a terminal on the machine of the harness, never you:

- Claude Code: `claude mcp login --no-browser -- <name>`, or `/mcp` in a session;
- Codex: `codex mcp login --no-browser -- <name>`.

Quote the name as above. Put `CLAUDE_CONFIG_DIR=<dir>` or `CODEX_HOME=<dir>` in front for a named
target, with the quoted `config_dir` from `dalo mcp target show <id> --json`, and for a default
target whose `file` is not in the standard place ([how to tell](#keep-the-code-out-of-the-chat));
`/mcp` then needs a session started with it.
A `login_failed` message already names the complete command. Then [confirm](#confirm).

## Re-login after token clearing

Removing and adding a Claude Code OAuth entry clears its stored tokens and client secret. Run the
guided login for an entry when:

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
  4. Run the guided login.

## Static tokens

A server without OAuth reads its token from a variable (`bearer_env` or `header_env`). Name the
variable, never ask for its value, and recommend a secret manager or an untracked env file with
mode 0600 sourced by the shell profile. `dalo mcp status --json` lists unset variables in
`missing_variables`. A definition that keeps a static token but marks OAuth support makes
`dalo mcp doctor --json` warn `static_token`: suggest switching to OAuth when the user is ready.
