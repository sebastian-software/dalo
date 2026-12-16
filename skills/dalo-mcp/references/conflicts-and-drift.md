# Conflicts and drift

`dalo mcp sync --dry-run --json` (or `dalo mcp status --json`) shows per entry what the next sync does.
A sync with a blocked entry exits 1 (`sync_blocked`) and still applies every other entry. A
take-over or relocate is a full sync too: show every change of its preview, not only the entry in
question.

<!-- json-fields: sync --dry-run -->
- `harnesses[].harness`
- `harnesses[].status`: `synced`, `not_present`, `location_changed`, `unsupported`, `failed`
- `harnesses[].entries[].name`
- `harnesses[].entries[].operation`: `drift`, `collision`, `identical_collision`, `vanished`, `held`, `location_changed`, `blocked`, `unsupported`, `orphaned`
- `harnesses[].entries[].reason`: `invalid_winner`, `source_unavailable`, `not_offered`
- `harnesses[].entries[].notice`
- `harnesses[].entries[].approval_policy_changes`
- `harnesses[].entries[].gaps[].field`
- `harnesses[].entries[].gaps[].severity`: `note`, `important`

## Drift

`drift`: an entry dalo mcp manages was changed outside dalo mcp. Sync never touches it on its own. Show
the user which entry changed and offer:

- Keep the definition, discarding the hand edit: (ask first) preview with
  `dalo mcp sync --take-over <server> --dry-run --json`, then apply with
  `dalo mcp sync --take-over <server> --json` (ask first).
- Keep the hand edit and stop managing the entry: (ask first)
  `dalo mcp unmanage <server> --provider <provider> --dry-run --json`, then the same without
  `--dry-run` (ask first).
- The hand edit is a header helper on an HTTP entry of a team definition: (ask first) bind it with
  `dalo mcp bind <server> --from-harness --dry-run --json` and the same without `--dry-run`, so
  the helper is part of this machine's render, then `dalo mcp sync --take-over <server>` as above
  (ask first). The entry then matches and the drift ends
  ([auth and logins](auth-and-logins.md#local-credential-bindings)).
- Make the change permanent: change the definition at its source (the directory or the team
  repository), then sync.
- Leave it: every sync keeps reporting it and changes nothing.

For a drifted entry that is no longer selected, a take-over removes the entry (ask first), and
`unmanage` keeps it with its approval policy, if it has one (ask first). The notice says both. Show
the removal preview (`approval_policy_changes` with `kind` `drift`, the actual policy as `before`,
nothing as `after`) and let the user choose; never pick either for them.

**Policy-only drift.** When the notice says the entry "changed outside dalo mcp in its approval
policy only", the tool/mode pairs it names differ from the definition. This is often Codex's own
"always allow" answer, but dalo mcp cannot tell who changed it, so do not claim it. Show the pairs
(`approval_policy_changes.changes[]`) and say what each choice does:

- (ask first) `dalo mcp sync --take-over <server> --dry-run --json`, then
  `dalo mcp sync --take-over <server> --json` (ask first): discards those modes, so Codex asks
  again for those tools.
- For a definition without `tool_policy`, keep the mode: add it to the definition first
  (`[harness.codex.tools.<tool>]` with `approval_mode`), then take over; the rendering then equals the entry. A definition from an inherited
  source cannot be changed locally: the user changes it upstream and approves it, or (ask first)
  stops managing the entry with `dalo mcp unmanage <server> --provider codex --dry-run --json` and
  then without `--dry-run` (ask first).

When the definition has a `tool_policy`, the remedy is to change `tool_policy`, never to add a
Codex override: dalo mcp rejects a native approval key next to it (`tool_policy_native_conflict`). To
keep an "always allow", the user sets that tool to `allow` in `tool_policy` at the definition's
source (an inherited definition changes upstream and needs a new approval). Then preview with
`dalo mcp sync --provider codex --take-over <server> --dry-run --json` and apply with
`dalo mcp sync --provider codex --take-over <server> --json` (ask first). Say that an `allow` also
reaches Claude Code when the policy does. A denied tool removed from `disabled_tools` by hand is no
drift: sync denies it again, and its notice says to change `tool_policy` to allow it.

A policy that Codex wrote into a project layer is not drift: dalo mcp reports it only as shadowing.

## Local Codex approval ownership

An entry adopted with `--local-policy` manages only the Codex connection. The user-layer approval
observation is machine-local, is not globally effective when project layers contribute, and is not
applied to Claude Code. Safe output names the scope, inheritance, validation result, and approved
tool paths; raw policy values are not shown. `policy_ownership` is `local` and its
`hash_domain` is `codex-connection-v1`, not the complete managed-entry domain.

Do not change ownership in place. Release or adjust the existing local/effective source definition,
then make a fresh adoption preview bound to the intended ownership. `unmanage` alone is
insufficient because an existing entry still blocks adoption. A project-to-user local-policy
adoption is refused before writes and never falls back to central managed policy.

## Collisions

`collision`: a selected server's name already exists in the harness, in an entry dalo mcp does not
manage.

- The definition should win: (ask first) `dalo mcp sync --take-over <server> --dry-run --json`, then
  without `--dry-run` (ask first); the existing entry is rewritten to the definition.
- The existing entry should stay: limit the server to the other harness with
  `dalo mcp select <server> --provider <provider> --dry-run --json`, or unselect it.

A collision whose existing entry carries a header helper the user wants to keep: (ask first) bind
it first with `dalo mcp bind <server> --from-harness --dry-run --json` and the same without
`--dry-run`, then take over as above; the sync renders the helper into the entry and drops the
static header and any hand-set timeout. `bind` names the right sync command.

`identical_collision`: the entry already equals the definition. (ask first) A take-over records it
without a write: preview with `dalo mcp sync --take-over <server> --dry-run --json`, then
`dalo mcp sync --take-over <server> --json` (ask first).

## Vanished

`vanished`: a managed entry is missing from the harness file; sync adds it again. A running Claude
Code session can rewrite its configuration from memory and undo dalo mcp's change. Sync once more
(preview first). If it keeps happening, `dalo mcp doctor --json` reports `recurring_vanish`: ask the
user to close other Claude Code sessions before syncing. To keep the entry removed instead:
(ask first) preview with `dalo mcp unmanage <server> --provider <provider> --dry-run --json`, then the
same without `--dry-run` (ask first).

## Held

`held`: sync leaves the existing entry unchanged. The `reason`, or `dalo mcp resolve --json`, says
why:

| Reason | Next step |
|---|---|
| `pending_approval` | Approve the inherited definition ([sources and approval](sources-and-approval.md)). |
| `risk_not_accepted` | Accept the audit findings, then approve ([sources and approval](sources-and-approval.md)). |
| `invalid_winner` | The winning definition is invalid; the `problems` of `dalo mcp resolve --json` name the file, position and rule. Fix it at its source; a lower copy is never used instead. |
| `source_unavailable` | A source is missing or unreadable: `dalo mcp source list --json` shows `available`. |
| `not_offered` | No source offers the name any more, or the name is mistyped (the `select` warning and `dalo mcp next` name a similar offered name): add a source, fix the name, or unselect it with `dalo mcp unselect <server> --dry-run --json`. |

`revoked` (in `status`): the server's approval was revoked; the next sync removes its entries.

## Location changed

`location_changed`: dalo mcp recorded the entries in another harness file, because `CODEX_HOME` or
`CLAUDE_CONFIG_DIR` changed. If the change was not intended, the user restores the variable. If it
was: (ask first) `dalo mcp sync --relocate --dry-run --json`, then `dalo mcp sync --relocate --json`
(ask first). The old file keeps its entries, no longer managed.

## Blocked and unsupported

- `blocked`: the definition has an `important` gap in that harness (a variable name Claude Code
  reads as empty, a reserved name, Codex tool filters that Claude Code cannot express). Select the
  server for the other harness only, or change the definition. A Claude Code entry `blocked` with
  the error `claude_settings_refused` is different: see
  [Claude Code permission rules](#claude-code-permission-rules).
- `blocked` with a gap on `credential_binding` (`binding_origin_changed`, `binding_auth_conflict`
  or `binding_unsupported`): this machine's header helper binding no longer fits the definition,
  so nothing is written for the entry. See [troubleshooting](troubleshooting.md#error-reasons).
- `unsupported`: a managed entry was rewritten in a style dalo mcp does not edit (a Codex inline or
  dotted table). The user rewrites it as a standard table, or (ask first) stops managing it:
  preview with `dalo mcp unmanage <server> --provider <provider> --dry-run --json`, then the same
  without `--dry-run` (ask first).
- `orphaned`: a recorded entry is gone and no longer wanted; sync drops the record.

## Claude Code permission rules

A definition with a `tool_policy` that reaches Claude Code makes dalo mcp own one
`mcp__<server>__<tool>` rule per tool in the user settings of each Claude Code target. The sync
report then carries `permission_rule_changes` on that server's Claude Code entry (`null` on every
other entry): `settings`, every rule with its `array`, `rule`, `change`, `phase` and `outcome`,
the manual `conflicts`, the count `other_rules` and `refused`. Show these changes in the preview
before the sync is applied. An `allow` means Claude Code calls that tool without asking.

- A `deny` or `ask` with the change `re_add`: the rule was removed outside dalo mcp and is written
  again (fail closed). To stop managing the server's rules: (ask first)
  `dalo mcp unmanage <server> --provider claude --dry-run --json`, then the same without `--dry-run`
  (ask first).
- The outcome `drift` on an `allow`: an owned `allow` is missing. A running Claude Code session may
  have rewritten its settings from a stale view, or the user removed the rule with `/permissions`;
  dalo mcp cannot tell which, so do not claim either. The entry is not drifted, the exit code does not
  change, and nothing is restored on its own. If the user wants the rule back, they restart their
  running Claude Code sessions first, then (ask first) preview with
  `dalo mcp sync --provider claude --take-over <server> --dry-run --json` and apply with
  `dalo mcp sync --provider claude --take-over <server> --json` (ask first).
- The outcome `collision`: an identical rule that dalo mcp does not own already exists. It stays
  unowned; the entry and the other rules are still written. The same take-over adopts it
  (ask first).
- `conflicts`: manual rules that contradict the policy, in the user settings or the trusted
  project settings of the working directory. They never block. Show them; the user decides whether
  to change them in Claude Code. `other_rules` counts further manual rules for the server that
  dalo mcp does not show.
- The outcomes `frozen` and `waiting`: the rules follow their entry (drift, held, unsupported,
  location changed, collision, blocked); resolve the entry first. A lost `deny` or `ask` is still
  re-added, and an owned `allow` the policy no longer wants (server revoked, deselected or
  removed, or the tool dropped from `tool_policy`) is still removed with the change `remove`; the
  hand-edited entry itself stays.
- `widening` (on a Codex or a Claude Code entry): the policy reaches a harness or target for the
  first time while the definition is unchanged, for example after `select` or a new target. It
  needs no new approval; name `widening.harness` and `widening.target` in the preview.

**Restart Claude Code.** When the Claude Code harness `notices` of a sync ask to restart running
Claude Code sessions, tell the user to restart every running session. A running session may not
enforce tightened rules, and it can drop them when it rewrites its settings; until the restart and
the next sync, the rules may not hold. Recommend the same after every `tool_policy` change.

**Refused settings file.** A Claude Code entry `blocked` with the error `claude_settings_refused`
(exit 3) means the user's Claude Code settings file cannot be edited safely; `refused` names the
reason (such as `invalid_json`, `duplicate_key` or `stale`). Its entry and rules stay as they are,
also after `source remove` or a dropped `tool_policy`. The user fixes the file in their own editor;
you never open or edit it. With `stale`, a running session changed the file during the write:
preview and sync again.

**Check the rules only through dalo mcp.** Read `permission_rules` of each Claude Code entry in
`dalo mcp status --json` (`state` `ok`, `missing` with the missing `deny` and `ask` rules, or
`cannot_verify` with a `reason`) and the `permission_rules` check of `dalo mcp doctor --json`. Never
open the settings file to look. The next sync re-adds a missing `deny` or `ask`.

**Unmanage leaves rules behind.** (ask first) The preview
`dalo mcp unmanage <server> --provider claude --dry-run --json` lists in `rules_left_behind` every rule
that would stay in the settings as a manual rule.
Tell the user that a leftover `allow` also applies to a later server with the same name, and that
they remove leftover rules themselves in Claude Code if they do not want them. Then the same
without `--dry-run` (ask first).

## Duplicates and conflicts between harnesses

The same name in several places of the inventory (`same_name`, verdict `duplicate` or `conflict`)
is resolved during adoption ([adoption](adoption.md)).

## Shadowing

`dalo mcp doctor --json` reports `shadowing` when a project entry (`.mcp.json`, a Codex project
layer) or a Claude Code local-scope entry with the same name wins over the managed user entry in
that project. The user decides whether to remove the narrower entry.
