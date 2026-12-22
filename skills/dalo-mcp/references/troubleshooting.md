# Troubleshooting

## Exit codes

0 success (relay the warnings in `problems`); 1 an expected refusal (`error.reason`, and the stdout
report for `sync`, `adopt`, `uninstall`, `doctor`, a blocked `approve`, a `login` that ended without
success (exit 4) and the `assistant` commands); 2 a usage error,
nothing ran (fix the command against `--help`); 3 an unsafe state (stop, explain, preview again,
never force); 4 an environment problem (look up `error.reason` below; `dalo mcp doctor --json` for a
harness or store problem). The rules are in `SKILL.md`.

## Error reasons

Relay `error.message` in plain words, then take the next step:

<!-- json-values: error error.reason -->
| Reason | Next step |
|---|---|
| `store_not_initialized` | Create the store: `dalo mcp init --dry-run --json`, then `dalo mcp init --json`. |
| `store_locked` | Another dalo mcp run, or a core Dalo command that changes its sources (such as `dalo sync`), holds the lock file the message names. Wait a few seconds and retry once. |
| `unsafe_store_lock` | The lock path is a symlink, is not a regular file, has another hard link, or is owned by another user. Inspect the path and its ownership before retrying. |
| `config_corrupt`, `state_corrupt`, `approvals_corrupt` | dalo mcp never rewrites a broken file. The message names the line, column and field; the user fixes the file by hand or restores it from a backup. An older dalo mcp also reports `state_corrupt` for a store into which a newer dalo mcp wrote Claude Code permission rules: update dalo mcp instead ([setup](setup.md)). |
| `schema_unsupported` | The message names the `schema_version` found. MCP `config.toml`, `state.toml` and `approvals.toml` need version 2. A higher version than that was written by a newer Dalo: update Dalo ([setup](setup.md)). Version 1 in `approvals.toml` comes from an earlier beta that also stored source URLs; updating never helps. The user, not you, notes every server listed under `[[revoked]]` first, moves `approvals.toml` aside by hand, approves again, and revokes each noted server again (ask first). Version 1 in `config.toml` or `state.toml` is an old schema-1 MCP store, or a mixed store where one file is still at version 1: updating never helps, because Dalo has no conversion and refuses such a store before writing anything. Never edit or delete the store files. Tell the user; the store and its harness entries stay as they are. The user removes the old entries with the tool that wrote that store, or moves the old store aside by hand; then a fresh store starts with `dalo mcp init --dry-run --json` and existing harness entries come back through [adoption](adoption.md). |
| `hash_key_corrupt` | The user removes the store's `.hash-key`; `dalo mcp init --json` creates a new key. Previews made before are void: run them again. |
| `expect_required` | A preview step was skipped: run the preview, show it, then apply with its value. |
| `approval_changed`, `adopt_entry_changed` | Something changed after the preview: stop, preview again, ask again. |
| `approval_blocked` | Audit findings without an acceptance, or an invalid definition ([sources and approval](sources-and-approval.md)). |
| `approval_not_needed` | The definition comes from a directory source, has no findings to accept, or no source offers the server: nothing to do. |
| `bindings_corrupt` | `bindings.toml` breaks a rule (an unknown key, another schema version, a duplicate server and target pair). dalo mcp never rewrites it, and every command that reads it stops. The message names the line, column and field; the user fixes the file by hand or restores it from a backup. |
| `binding_unsupported` | `bind` cannot bind this server or target: it is a stdio server, is held, revoked or not offered, or the target is Google Antigravity, which has no header helper setting. The message says which. In a `sync` report the same reason is an `important` gap on `credential_binding`: a bound definition stopped being an HTTP server, so the entry is blocked until the user runs `dalo mcp unbind <server>` (ask first). |
| `binding_auth_conflict` | The definition authenticates through OAuth, which a header helper cannot replace. Use the guided login instead. In a `sync` report it blocks an entry whose definition switched to OAuth after a bind: (ask first) `dalo mcp unbind <server> --dry-run --json`, then without `--dry-run`. |
| `binding_command_invalid` | The helper path is relative, does not exist, is not an executable regular file or has a control character; nothing was written. Ask the user for the absolute path of the helper ([auth and logins](auth-and-logins.md#local-credential-bindings)). |
| `binding_no_native_helper` | `bind --from-harness` found no helper to capture in the target's existing entry (a static header only, an unusual command, or no entry). The message names the `dalo mcp bind <server> --headers-helper <path> --target <id>` command that binds it; ask the user for the helper path. |
| `binding_origin_changed` | Not an error: an `important` gap on `credential_binding` in `sync` and `status`. A team update moved the definition's URL to another origin, so the bound entry is blocked and nothing is written. If the new origin is expected, (ask first) `dalo mcp bind <server> --headers-helper <path> --dry-run --json` again and apply it, then sync; otherwise leave it or unbind. A change of path on the same origin never causes it. |
| `reason_invalid` | Ask the user for a shorter one-line reason without secrets. |
| `sync_blocked` | Read each blocked entry ([conflicts and drift](conflicts-and-drift.md)). |
| `adopt_refused` | See the refusal table in [adoption](adoption.md). |
| `uninstall_incomplete`, `purge_blocked` | See [uninstall](uninstall.md). |
| `doctor_failed` | Read the checks at `error` (below). |
| `not_selected`, `not_managed`, `unknown_take_over` | The server is not selected, not managed, or unknown: check `dalo mcp status --json`. The message may name a similar name ("did you mean"); confirm it with the user. |
| `login_unsupported` | Dalo cannot log in here, for the reason in the message: Google Antigravity, a stdio server, a static token or an unusual name. For Antigravity, the user logs in inside the client. |
| `login_entry_not_found` | The harness has no user-scope entry of this name. The message may name a similar one; confirm it with the user. A selected server may only need a sync; for a claude.ai connector or a project-scope entry, the user logs in inside the harness. |
| `login_not_pending` | No login is waiting; the message says why. Unless the last one succeeded, report it and offer a new start; start only when the user says so ([auth and logins](auth-and-logins.md#explicit-request-only)). |
| `login_callback_mismatch` | The address given is incomplete or belongs to another login. Nothing was sent and the login still waits: ask for the complete address of the current link, the same way as before. |
| `login_callback_unreachable` | The harness no longer listens for the address, or not on this machine; in a sandbox, escalate and retry first. Otherwise `--cancel`, start anew and show the new link (the user is taking part). |
| `login_failed` | The login ended without success; `detail` in the report says why. Offer a new start; if it fails again, give the user the command from the message for their own terminal. |
| `login_target_invalid` | `login` takes one target. Pass `--target <id>` or choose a default root with `--provider <provider>`. |
| `login_state_unsafe` | Stop (exit 3): an entry in the store's `mcp/logins/` is not what dalo mcp wrote. The user checks the named path and removes it by hand. |
| `harness_cli_not_found` | The harness CLI (`claude` for Claude Code writes, `claude` or `codex` for a login) is not on `PATH` for dalo mcp; the user installs it or fixes `PATH`. |
| `harness_cli_failed` | The harness CLI rejected a write. Run `dalo mcp doctor --json` and check `harness_version`. |
| `harness_cli_timeout` | The write took too long; dalo mcp settled it from the file. Preview and sync again. |
| `harness_file_changed` | Something changed the harness file during the write (often a running session). Preview again. |
| `harness_config_invalid` | The harness file is broken (the message gives the position). A running Claude Code session may be writing it: preview again and ask again, never retry on your own; if it stays broken, the user repairs it. |
| `harness_verify_failed`, `harness_edit_failed` | Stop. Run `dalo mcp doctor --json`, check `harness_version`, and report it to the user. |
| `harness_no_neutral_dir` | No neutral working directory for `claude`: follow the message. |
| `claude_settings_refused` | The user's Claude Code settings file cannot be edited safely, so a server with Claude Code permission rules stays as it is (exit 3). See the refused settings file in [conflicts and drift](conflicts-and-drift.md#claude-code-permission-rules). |
| `harness_path_not_utf8`, `home_unset`, `cwd_unavailable` | The environment is broken (`HOME`, the working directory or a harness path); the user fixes it. |
| `io_error` | A file operation failed. In a sandbox, this is the escalation trigger (`SKILL.md`). |
| `git_timeout`, `git_failed`, `git_not_found` | The `git` process is missing, timed out or failed while dalo mcp read an inherited team source's checkout; the user installs `git` or checks the checkout with core Dalo. |
| `source_selection_required` | Several sources offer the server, or earlier syncs recorded different sources for it; the message lists their ids. Ask the user which one they mean, then repeat the command with `--source <id>`. `accept-risk` has no `--source`: (ask first) select the source with `dalo mcp select <server> --source <id> --json`, then run `accept-risk` again. |
| `server_not_offered` | The source named with `--source`, or the selected source, does not offer the server (`revoke` also accepts a server `approvals.toml` already lists for that source): check the name and `available` in `dalo mcp source list --json`. |
| `inherited_source_unavailable` | An inherited team source cannot be used, for the fixed reason in the message (disabled, a dirty or empty checkout, a missing or unusual `servers` tree, an unsafe subpath, no URL, an id collision, or an unreadable Dalo configuration). The user fixes it with core Dalo (`dalo doctor` shows a broken configuration); dalo mcp never changes the checkout. |
| `foreign_directory` | The store path holds something else: choose another path. |
| `store_path_invalid` | When the message names the store path itself, it holds something else: choose another path. When it names `local/` or `sources/` inside the store, that entry is a symlink or not a directory, and dalo mcp never follows it: the user replaces it with a real directory. |
| `invalid_name`, `source_id_reserved`, `source_id_taken`, `priority_taken`, `priority_invalid` | Choose another name, id or priority. |
| `source_not_found`, `source_path_not_found`, `source_path_not_directory`, `source_path_registered`, `source_path_in_store` | Check the id or path with `dalo mcp source list --json`. |
| `assistant_blocked` | The skill in `local/skills/dalo-mcp` was left unchanged: relay the message. See the skill installation in [setup](setup.md). |
| `target_...` reasons, `selection_source_invalid`, `mcp_store_redirected` | A target, selector, filter or store path problem. Relay the message; it names the problem and the next step. `target_context_changed`, `target_adoption_origin_mismatch` and `target_harness_mismatch` exit 3: stop and preview again; for a login, see [auth and logins](auth-and-logins.md#act-on-the-report). |

## Next step

`dalo mcp next --json` names one recommended step from the current state: `action`, the
`command` to run (a read or a preview, or `null`) and the `reason`. Start there when you
do not know what to do next; it is read-only and runs no harness CLI. Error messages and the
`select` warning name similar values when a name looks mistyped ("did you mean"); confirm the
intended name with the user before you use it.

## Doctor

`dalo mcp doctor --json` runs read-only health checks (it exits 1 with `doctor_failed` when a check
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
| `harness_version` | The installed Claude Code or Codex is not a version this dalo mcp was verified with (`verified` is `false`), or its CLI is missing. Present a `warn` as a warning. An `ok` with `verified: false` is a newer patch release of the newest verified version, not verified yet: present it as a note. Neither is a failure: preview with `dalo mcp sync --dry-run --json` before writing. |
| `store`, `state`, `approvals` | A store file is corrupt (see the error codes above); `approvals` also warns about orphaned approvals of removed sources. |
| `hash_key` | Without `.hash-key` there are no display hashes; `dalo mcp init --json` creates it. |
| `git` | An inherited team source is registered but `git` is not on `PATH`; dalo mcp needs it to read that checkout. |
| `discovery`, `harness_config` | A harness file could not be found or read. |
| `drift`, `location_changed`, `pending` | See [conflicts and drift](conflicts-and-drift.md); `pending` is settled by the next sync. |
| `recurring_vanish` | A running Claude Code session keeps undoing dalo mcp's changes; close other sessions before syncing. |
| `shadowing` | A project or local entry wins over a managed entry in that project. |
| `static_token` | A static token where OAuth is possible ([auth and logins](auth-and-logins.md)). |
| `pending_approval` | A selected server from an inherited source waits for approval or risk acceptance. |
| `name_length` | An entry name is longer than 32 characters; dalo mcp cannot manage it. |
| `permission_rules` | An owned Claude Code `deny` or `ask` rule is missing from the user settings, or the file cannot be verified (`code`). The next sync re-adds a missing rule; a running Claude Code session may have dropped it, so suggest restarting running sessions. Never open the settings file to check; see [conflicts and drift](conflicts-and-drift.md#claude-code-permission-rules). The hint points the user to the `Invalid settings` section of `claude doctor`: Claude Code ignores the whole settings file when a key fails its schema. |
| `credential_binding` | Only when `bindings.toml` has a binding. `code` is `helper_missing`, `helper_uninspectable`, `helper_not_regular` or `helper_not_executable` (error: the harness cannot run the helper), `helper_writable` or `helper_directory_writable` (warn: others can change what the helper prints), `binding_orphaned` (warn: the target no longer selects the server, or no source offers it; dalo mcp never removes a binding by itself, so offer `dalo mcp unbind <server> --target <id>` (ask first) or keep it), or `binding_origin_changed`, `binding_auth_conflict` or `binding_unsupported` (warn: sync blocks the entry, see above). Nothing runs the helper, so a slow or failing one is not found here ([below](#a-bound-server-has-no-credentials)). |
| `credential_names`, `managed_policy` | Informational limits of what dalo mcp can see. |
| `login` | Only with `--auth`: a managed entry needs a login, or its state is unknown. |

## Variables the harness does not see

dalo mcp checks variables in the shell it runs in. A harness started from a desktop app, a dock or a
launcher can see a different environment than a terminal, so a server can work in a
terminal-started session and fail from the app. The user then sets the variable where that app
gets its environment, or starts the harness from a terminal.

## A bound server has no credentials

A server bound to a header helper ([auth and logins](auth-and-logins.md#local-credential-bindings))
connects without credentials, answers `401`, or is missing in Codex, although `dalo mcp status --json`
and `dalo mcp doctor --json` show nothing wrong. Dalo never runs the helper, so it cannot see why. The
usual cause is the clients' fixed 10 second limit: a helper that takes longer, such as a secret manager
that waits for a fingerprint, fails quietly. Claude Code then connects without headers and shows no
error; Codex skips the server. A helper that exits nonzero, prints anything but one JSON object of
string headers, or cannot start has the same effect. Ask the user to run the helper in their own
terminal and check its time, exit status and output themselves; never run it yourself or read its
output. Fix it, or make it answer from a cache (see the caching service in
[auth and logins](auth-and-logins.md#helper-examples)). The client reads the helper once per
connection, so start a new session after the fix.

## Login verification

A login report with `state: logged_in` carries `verification`; it never changes the exit code.
`needs_login` and `unknown` add a warning to `problems`; when it names a command, follow it once
([auth and logins](auth-and-logins.md#result)). `verification: null` means the login window had
closed, so nothing was checked. Inside a sandbox, `unknown` with "the login state could not be
determined" usually means the check could not reach the server or the harness: repeat `--check` with
escalation.

## Sandboxes

In a sandboxed harness, local previews and reads run inside the sandbox. Each apply, and each
command that reaches the network even as a preview or read (`status --auth`, `doctor --auth`) or
handles a `login`, needs an escalation for that one dalo mcp command, naming the store, harness file or skill folders
it writes, or the OAuth servers it reaches. Never
suggest a prefix rule for dalo mcp as a whole, and never ask for blanket bypass modes
([Harness sandbox in SKILL.md](../SKILL.md)).
