# Uninstall

Uninstalling has up to three steps: stop managing the harness entries, optionally delete the
store, and remove this skill. Do them in this order.

## 1. Stop managing the entries

Preview: `dalo mcp uninstall --json`.

<!-- json-fields: uninstall -->
- `harnesses[].harness`
- `harnesses[].status`: `ready`, `not_present`, `failed`, `location_changed`, `unsupported`
- `harnesses[].entries[].name`
- `harnesses[].entries[].action`: `remove`, `release`, `forget`, `drifted`, `location_changed`, `unsupported`
- `harnesses[].entries[].outcome`: `planned`, `applied`, `failed`, `left`
- `harnesses[].entries[].adopted_from`
- `harnesses[].entries[].replaced_fields[].var`
- `harnesses[].entries[].notice`
- `purge.entries`
- `purge.local_is_git`
- `purge.blocked[].reason`: `location_changed`, `harness_cli_not_found`, `harness_failed`, `local_is_git`

Explain each action:

- `remove`: dalo mcp created the entry; it is removed.
- `release`: the entry was adopted (or taken over without a write). dalo mcp drops its ownership and
  writes nothing. The entry stays in dalo mcp's reference form: it reads the variables listed in
  `replaced_fields` instead of the literals adoption replaced. Those literals are not restored,
  because dalo mcp never stored them. For a Codex local-policy entry, the complete native entry and
  its machine-local approvals remain unchanged; the server remains configured and potentially
  callable. This is not server removal or security revocation. The user keeps the variables set,
  or enters the values in the harness by hand.
- `forget`: the entry is already gone; only the record is dropped.
- `drifted`, `location_changed`, `unsupported`: the entry is left as it is, and the run exits 1
  (`uninstall_incomplete`). Resolve them first ([conflicts and drift](conflicts-and-drift.md)), or
  accept leaving them.

After the user confirms: (ask first) `dalo mcp uninstall --apply --json`. Removing Claude Code
entries needs `claude` on `PATH` (`harness_cli_not_found` otherwise).

### Named targets

Without target flags, `uninstall` covers only the environment-based default targets. Entries in a
named target (a fixed configuration root registered with `dalo mcp target add`) stay managed, and
their selections and records block the purge in step 2. Check them first with
`dalo mcp target list --json`: every target with `root_mode` `fixed` is a named target, and
`selections`, `records` and `rule_records` show what it still holds.

For each named target with records, preview `dalo mcp uninstall --target <id> --json` and, after
the user confirms, apply `dalo mcp uninstall --target <id> --apply --json` (ask first). Repeat
`--target` for several targets, or use `--all-targets` to cover every registration, the default
targets included (ask first). Explain the actions exactly as above.

Uninstall drops only the selections of entries it removed, released or forgot. Selections that
never reached a harness, and those of entries it left, stay. Show the remaining ones with
`dalo mcp target show <id> --json` and clear them with `dalo mcp unselect <server> --target <id>`
(ask first). A named target is ready for the purge when `selections` is empty and `records` and
`rule_records` are 0. Removing the registration with `dalo mcp target remove <id>` (ask first) is
optional; it never deletes the client directory.

## 2. Delete the store (optional)

(ask first) Preview with `dalo mcp uninstall --purge --json` and show `purge.entries`: the store's
configuration, definitions, write state, approvals and inherited source snapshots. It cannot be undone. Directory
sources outside the store are never touched. Then, after explicit consent:
`dalo mcp uninstall --apply --purge --json` (ask first).

Before anything is deleted, the purge is refused with the error reason `target_purge_blocked`
(exit 1) while a named target still holds selections
or records, or any target still holds permission-rule records. Nothing is written then: finish
[named targets](#named-targets) and the uninstall of step 1, then preview again. `--purge` never
takes target flags (`target_filtered_purge`); it always covers the whole store.

The purge also ends every login still running through `dalo mcp login` and deletes its state; tokens
in the harnesses stay. It refuses with `login_state_unsafe` (exit 3), before writing anything, when
that state holds something dalo mcp did not write ([troubleshooting](troubleshooting.md#error-reasons)).

`purge.blocked` stops the purge:

- `local_is_git`: the store's `local/` is a Git repository that may hold unpushed work.
  (ask first) The user pushes it with `git push` first. (ask first) Only if the user wants it
  deleted anyway: add `--include-local-repo`.
- `location_changed`, `harness_cli_not_found`, `harness_failed`: resolve the harness problem first,
  then preview again.

## 3. Remove this skill

Deleting the MCP store never touches the skill. Remove it as a separate step:

1. `dalo mcp assistant uninstall --dry-run --json` shows whether the unmodified skill in
   `local/skills/dalo-mcp` would be removed.
2. After the user confirms, `dalo mcp assistant uninstall --json`, then `dalo sync` to remove its
   links from the agent skill folders. This removes these instructions as well, so do it last.

A modified or foreign `local/skills/dalo-mcp` is refused with `assistant_blocked` and left; the user
removes it by hand if they want.

## The CLI itself

The MCP commands ship with Dalo. Leave Dalo installed when removing only MCP
entries, the MCP store or the MCP assistant skill.
