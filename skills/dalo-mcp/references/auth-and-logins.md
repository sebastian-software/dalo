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
| `not_applicable` | Say nothing (stdio servers and static tokens). |

<!-- json-fields: doctor --auth -->
- `checks[].check`: `login`
- `checks[].harness`
- `checks[].server`
- `checks[].message`
- `checks[].hint`

For Google Antigravity, Dalo reports `unknown`. Ask the user to verify login
in the client. Do not run Claude Code or Codex login commands for Antigravity.

## Guided login

### Claude Code

`claude mcp login` needs an interactive terminal; started from your shell tool it fails at once
("stdin isn't a terminal"). So ask the user to do one of these themselves:

- run `/mcp` inside a Claude Code session and pick the server; or
- run `claude mcp login <name>` in their own terminal.

Then confirm narrowly: `dalo mcp status --auth --harness claude <server> --json`. If you try the
command anyway, give it a short timeout, and treat a failure as the signal to hand it to the user.
Never paste a redirect URL or a code on the user's behalf.

### Codex

1. Tell the user that a browser window opens and that the sign-in must be finished within five
   minutes.
2. Run `codex mcp login <name>` with a tool timeout of about 330 seconds: Codex waits up to five
   minutes for the browser's callback. If your shell tool cannot wait that long, run it in a
   terminal session (PTY) that you poll until it exits. In a sandbox, request escalation for this
   one command: it opens a browser, listens on a local callback port and reaches the OAuth server.
3. On a timeout or a non-zero exit, give the user the same command to run in their own terminal.
4. Confirm narrowly: `dalo mcp status --auth --harness codex <server> --json`.

When you run in one harness and the login is for the other, the same per-harness rule applies:
Claude Code logins always go to `/mcp` or the user's terminal.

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
