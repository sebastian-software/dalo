# ADR 0015: Machine-Local MCP Header Helper Bindings

Status: Accepted
Date: 2026-12-14

## Context

Teams share MCP server definitions through Dalo team sources. A shared
definition authenticates only through environment variables (`bearer_env`,
`header_env`), which desktop-launched clients on macOS do not inherit. The
credential itself depends on the machine: one machine reads a secret manager
through a local caching service, another uses `secret-tool` or plain
environment variables.

Claude Code (`headersHelper`) and Codex (`http_headers_helper`) can run a
local command that prints the request headers. Dalo kept these keys out of
definitions and override blocks on purpose: the launcher audit covers only
the neutral definition, so no key Dalo writes may run a command that did not
come from it. A helper is machine-specific and must not travel through a
shared definition either.

## Decision

A user binds a team-managed HTTP server to a local header helper with
`dalo mcp bind`. The binding lives only in `~/.dalo/mcp/bindings.toml`
(`schema_version = 1`), never in a source, `config.toml` or `state.toml`.
It holds the server name, the targets, the absolute helper path, optional
arguments, the URL origin it was confirmed for, and its timestamps. The file
is parsed strictly; any deviation, including a duplicate (server, target)
pair, makes it corrupt (`bindings_corrupt`), and Dalo never rewrites it. It
is written atomically under the store lock with mode `0600`.

Trust model: the binding is configuration the user writes locally. The
explicit `bind` after its preview is the acceptance; there is no approval
record. This is a second kind of command-running key next to the audited
neutral definition: Dalo writes a helper key only from a binding, never from
a definition or a `[harness.*]` override, which keep rejecting it
(`override_key`). Dalo never runs the helper and never sees header values;
`bind` checks only that the path is absolute, exists and is executable, and
warns when the helper or its directory is group- or world-writable.

Rendering: a bound entry gets the native helper key with the POSIX
shell-quoted command and arguments, because both clients run the value as a
shell string once per connection (verified with Claude Code 2.1.346 and
codex-cli 0.177.4). A bound entry keeps no environment or static credential
header, since Codex lets a static `Authorization` silently win over the
helper. Both clients give the helper a fixed 10 s; a binding carries no
timeout. Antigravity has no helper key and keeps the environment rendering
with the note `binding_unsupported`.

A binding never enters `definition_hash` or `core_hash` and never bypasses
approval. It is pinned to the scheme, host and effective port of the
definition's URL: when the origin changes, sync blocks the entry with
`binding_origin_changed` until the user binds again. A bound definition that
switches to OAuth is blocked with `binding_auth_conflict`.

Capture: `dalo mcp bind --from-harness` takes each target's helper from its
existing same-name entry, in the user scope or a Claude Code local-scope
entry; adoption proposes the helper of a user-scope HTTP entry as a binding
instead of importing it. Both are private to the user and written by the
user. The helper is the one value Dalo reads from Claude Code's local scope;
a project's `.mcp.json` is never captured, because a repository author
writes it. Only a helper that is one absolute command with literal arguments
is captured; any other must be bound explicitly.

`command` and `args` may contain secret-manager item references. They
appear only in the previews of `bind`, `unbind` and adoption, a second
documented exception to the redaction contract next to the approval view.
`status`, `inventory` and `doctor` show only the kind, the origin, the
targets and a helper problem by its code.

## Consequences

- One team definition serves every machine: unbound machines keep the
  environment-based auth, bound machines use their own helper, and neither
  shows drift.
- The helper is the user's responsibility. A helper that exceeds the clients'
  10 s limit fails outside Dalo's view; the documentation recommends a
  caching, pre-warmed helper.
- The rendered helper feeds the existing sent and read-back hashes, so a
  binding change becomes an ordinary update and `state.toml` keeps its schema.
- Every caller of the adapter rendering passes the binding; a forgotten caller
  would report a bound entry as drift.

Tracked in [Dalo issue #1117](https://github.com/sebastian-software/dalo/issues/1117).
