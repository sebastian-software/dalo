# Troubleshooting

## Exit codes

0 success (relay stderr warnings); 1 an expected refusal (`error.code`, and `data` for `sync`,
`adopt`, `uninstall`, `doctor`, a blocked `approve` and the `assistant` commands); 2 a usage error,
nothing ran (fix the command against `--help`); 3 an unsafe state (stop, explain, preview again,
never force); 4 an environment problem (look up `error.code` below; `dalo mcp doctor --json` for a
harness or store problem). The rules are in `SKILL.md`.

## Error codes

Relay `error.hint` in plain words, then take the next step:

<!-- json-values: envelope error.code -->
| Code | Next step |
|---|---|
| `store-not-initialized` | Create the store: `dalo mcp init --dry-run --json`, then `dalo mcp init --json`. |
| `store-locked` | Another dalo mcp run holds the store. Wait a few seconds and retry once. |
| `config-corrupt`, `state-corrupt`, `lock-corrupt`, `approvals-corrupt` | dalo mcp never rewrites a broken file. The hint names the line, column and field; the user fixes the file by hand or restores it from a backup. An older dalo mcp also reports `state-corrupt` for a store into which a newer dalo mcp wrote Claude Code permission rules: update dalo mcp instead ([setup](setup.md)). |
| `schema-unsupported` | The hint names the `schema_version` found. MCP `config.toml` and `state.toml` need version 2; `approvals.toml` and `lock.toml` need version 1. A higher version than that was written by a newer Dalo: update Dalo ([setup](setup.md)). Version 1 in `config.toml` or `state.toml` is an old schema-1 MCP store, or a mixed store where one file is still at version 1: updating never helps, because Dalo has no conversion and refuses such a store before writing anything. Never edit or delete the store files. Tell the user; the store and its harness entries stay as they are. The user removes the old entries with the tool that wrote that store, or moves the old store aside by hand; then a fresh store starts with `dalo mcp init --dry-run --json` and existing harness entries come back through [adoption](adoption.md). |
| `hash-key-corrupt` | The user removes the store's `.hash-key`; `dalo mcp init --json` creates a new key. Previews made before are void: run them again. |
| `expect-required` | A preview step was skipped: run the preview, show it, then apply with its value. |
| `approval-changed`, `adopt-entry-changed`, `source-changed` | Something changed after the preview: stop, preview again, ask again. |
| `approval-blocked` | Audit findings without an acceptance, an invalid definition, or (batch) an untrusted source or a revoked server ([sources and approval](sources-and-approval.md)). |
| `approval-not-needed` | The definition comes from a directory source, or has no findings to accept: nothing to do. |
| `reason-invalid` | Ask the user for a shorter one-line reason without secrets. |
| `sync-blocked` | Read each blocked entry ([conflicts and drift](conflicts-and-drift.md)). |
| `adopt-refused` | See the refusal table in [adoption](adoption.md). |
| `uninstall-incomplete`, `purge-blocked` | See [uninstall](uninstall.md). |
| `doctor-failed` | Read the checks at `error` (below). |
| `not-selected`, `not-managed`, `unknown-take-over` | The server is not selected, not managed, or unknown: check `dalo mcp status --json`. The hint may name a similar name ("did you mean"); confirm it with the user. |
| `harness-cli-not-found` | Claude Code is written only through `claude`, which is not on `PATH` for dalo mcp; the user installs it or fixes `PATH`. |
| `harness-cli-failed` | The harness CLI rejected a write. Run `dalo mcp doctor --json` and check `harness-version`. |
| `harness-cli-timeout` | The write took too long; dalo mcp settled it from the file. Preview and sync again. |
| `harness-file-changed` | Something changed the harness file during the write (often a running session). Preview again. |
| `harness-config-invalid` | The harness file is broken (the hint gives the position). A running Claude Code session may be writing it: preview again and ask again, never retry on your own; if it stays broken, the user repairs it. |
| `harness-verify-failed`, `harness-edit-failed` | Stop. Run `dalo mcp doctor --json`, check `harness-version`, and report it to the user. |
| `harness-no-neutral-dir` | No neutral working directory for `claude`: follow the hint. |
| `claude-settings-refused` | The user's Claude Code settings file cannot be edited safely, so a server with Claude Code permission rules stays as it is (exit 3). See the refused settings file in [conflicts and drift](conflicts-and-drift.md#claude-code-permission-rules). |
| `harness-path-not-utf8`, `home-unset`, `cwd-unavailable` | The environment is broken (`HOME`, the working directory or a harness path); the user fixes it. |
| `io-error` | A file operation failed. In a sandbox, this is the escalation trigger (`SKILL.md`). |
| `git-auth-failed`, `git-host-unknown` | The user's Git credentials or SSH host key; dalo mcp never prompts. |
| `git-unreachable`, `git-timeout`, `git-ref-not-found`, `git-failed`, `git-not-found` | Network, ref or `git` installation; in a sandbox, request escalation for the Git host. |
| `source-url-invalid`, `source-ref-invalid`, `source-commit-unreachable` | Correct the URL, ref or commit (no password in a URL). |
| `source-rewrite`, `source-ref-deleted` | See Refresh in [sources and approval](sources-and-approval.md). |
| `foreign-directory` | The store path holds something else: choose another path. |
| `store-path-invalid` | When the message names the store path itself, it holds something else: choose another path. When it names `local/` or `sources/` inside the store, that entry is a symlink or not a directory, and dalo mcp never follows it: the user replaces it with a real directory. |
| `invalid-name`, `source-id-reserved`, `source-id-taken`, `priority-taken`, `priority-invalid` | Choose another name, id or priority. |
| `source-not-found`, `source-path-not-found`, `source-path-not-directory`, `source-path-registered`, `source-path-in-store` | Check the id or path with `dalo mcp source list --json`. |
| `assistant-target-foreign`, `assistant-target-modified`, `claude-target-unknown`, `dalo-present`, `dalo-unknown` | See the skill installation in [setup](setup.md). |
| `assistant-target-changed` | Another dalo mcp run changed the skill folder during the command: run `dalo mcp assistant status --json` again, then repeat the step with its preview. |

## Next step

`dalo mcp next --json` names one recommended step from the current state: `data.action`, the
`data.command` to run (a read or a preview, or `null`) and the `data.reason`. Start there when you
do not know what to do next; it is read-only and runs no harness CLI. Error hints and the
`select` warning name similar values when a name looks mistyped ("did you mean"); confirm the
intended name with the user before you use it.

## Doctor

`dalo mcp doctor --json` runs read-only health checks (it exits 1 with `doctor-failed` when a check
is at `error`, still with the document):

<!-- json-fields: doctor -->
- `summary.error`
- `checks[].check`
- `checks[].severity`: `ok`, `warn`, `error`
- `checks[].harness`
- `checks[].server`
- `checks[].message`
- `checks[].hint`
- `checks[].code`
- `checks[].verified`

<!-- json-values: doctor checks[].check -->
| Check | What it means |
|---|---|
| `harness-version` | The installed Claude Code or Codex is not a version this dalo mcp was verified with (`verified` is `false`), or its CLI is missing. Present a `warn` as a warning. An `ok` with `verified: false` is a newer patch release of the newest verified version, not verified yet: present it as a note. Neither is a failure: preview with `dalo mcp sync --dry-run --json` before writing. |
| `store`, `state`, `lock`, `approvals` | A store file is corrupt (see the error codes above); `approvals` also warns about orphaned approvals of removed sources. |
| `hash-key` | Without `.hash-key` there are no display hashes; `dalo mcp init --json` creates it. |
| `source-leftover` | A Git source removal did not finish: its pin or checkout is left although the id is no longer registered. Finish it with `dalo mcp source remove <id> --json` (the hint names it; preview with `--dry-run`). When the id is now a directory source, follow the longer hint and confirm with the user first. |
| `git` | A Git source is registered but `git` is not on `PATH`; only `source add-git` and `source refresh` need it. |
| `discovery`, `harness-config` | A harness file could not be found or read. |
| `drift`, `location-changed`, `pending` | See [conflicts and drift](conflicts-and-drift.md); `pending` is settled by the next sync. |
| `recurring-vanish` | A running Claude Code session keeps undoing dalo mcp's changes; close other sessions before syncing. |
| `shadowing` | A project or local entry wins over a managed entry in that project. |
| `static-token` | A static token where OAuth is possible ([auth and logins](auth-and-logins.md)). |
| `pending-approval` | A selected Git-source server waits for approval or risk acceptance. |
| `name-length` | An entry name is longer than 32 characters; dalo mcp cannot manage it. |
| `permission-rules` | An owned Claude Code `deny` or `ask` rule is missing from the user settings, or the file cannot be verified (`code`). The next sync re-adds a missing rule; a running Claude Code session may have dropped it, so suggest restarting running sessions. Never open the settings file to check; see [conflicts and drift](conflicts-and-drift.md#claude-code-permission-rules). The hint points the user to the `Invalid settings` section of `claude doctor`: Claude Code ignores the whole settings file when a key fails its schema. |
| `credential-names`, `managed-policy` | Informational limits of what dalo mcp can see. |
| `login` | Only with `--auth`: a managed entry needs a login, or its state is unknown. |

## Variables the harness does not see

dalo mcp checks variables in the shell it runs in. A harness started from a desktop app, a dock or a
launcher can see a different environment than a terminal, so a server can work in a
terminal-started session and fail from the app. The user then sets the variable where that app
gets its environment, or starts the harness from a terminal.

## Sandboxes

In a sandboxed harness, local previews and reads run inside the sandbox. Each apply, and each
command that reaches the network even as a preview or read (`source add-git`, `source refresh`,
`status --auth`, `doctor --auth`), needs an escalation for that one dalo mcp command, naming the
store, harness file or skill folders it writes, or the Git host or OAuth servers it reaches. Never
suggest a prefix rule for dalo mcp as a whole, and never ask for blanket bypass modes
([Harness sandbox in SKILL.md](../SKILL.md)).
