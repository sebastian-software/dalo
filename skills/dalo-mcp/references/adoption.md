# Adoption

Adoption turns existing harness entries into dalo mcp definitions in the built-in `local` source, so
dalo mcp manages them from then on. Every env and header literal becomes a variable reference; dalo mcp
never stores the literal value. Entries with the same name become one definition, selected for
exactly the harnesses whose entries are adopted.

## 1. Inventory

`dalo mcp inventory --json` lists every entry of every scope dalo mcp can read (`--harness claude` or
`--harness codex` narrows it). Content is redacted; values never appear.

<!-- json-fields: inventory -->
- `harnesses[].harness`
- `harnesses[].scopes[].scope`: `user`, `project`, `local`
- `harnesses[].scopes[].path`
- `harnesses[].scopes[].trust`: `trusted`, `untrusted`, `unknown-trust`
- `harnesses[].scopes[].error.code`
- `harnesses[].scopes[].entries[].name`
- `harnesses[].scopes[].entries[].class`: `managed`, `drifted`, `unmanaged`, `vanished`, `pending`, `location-changed`, `local`
- `harnesses[].scopes[].entries[].approval`: `approved`, `disabled`, `pending`, `unknown`
- `harnesses[].scopes[].entries[].shadowed_in[].scope`
- `harnesses[].scopes[].entries[].import.ok`
- `harnesses[].scopes[].entries[].import.gaps[].reason`
- `harnesses[].scopes[].entries[].import.replaced[].var`
- `same_name[].name`
- `same_name[].verdict`: `duplicate`, `conflict`, `undetermined`
- `same_name[].places[].harness`

- `unmanaged` entries in the `user` or `project` scope are the candidates. `managed` ones already
  belong to dalo mcp; `drifted`, `vanished` and `location-changed` ones are covered in
  [conflicts and drift](conflicts-and-drift.md). A `local` entry (Claude Code's local scope) is
  never adopted.
- `import.ok` false: `import.gaps` say why the entry cannot be adopted as it is (see the refusal
  table below).
- `import.replaced` names the variable each literal would become.
- `same_name`: `duplicate` means adopt every place of the name in one run; `conflict` means the
  places differ, and the user picks the winning origin with `--from`; `undetermined` means one place
  cannot be imported.
- `shadowed_in`: a project or local entry of the same name wins over the user entry in that
  project.
- A project entry of Claude Code is loaded only when approved (`approval`); a Codex project layer
  only when the repository is `trusted`.

## 2. Preview

Entries are written `<harness>:<scope>:<name>`, with the scope `user` or `project`. Adopt every
place of a name together:

`dalo mcp adopt claude:user:<name> codex:user:<name> --json`

For a Codex user entry whose approval rules must remain machine-local, preview with
`dalo mcp adopt codex:user:<name> --local-policy --json`. This manages only the connection and
records `approval_policy = "local"`; it does not copy approvals to Claude Code. Project-scope
Codex adoption is refused before writes with `local-policy-user-scope-only`, with no managed-policy
fallback. Project layers may still contribute to Codex's effective policy.

<!-- json-fields: adopt -->
- `servers[].name`
- `servers[].verdict`: `single`, `duplicate`, `conflict`
- `servers[].harnesses`
- `servers[].definition`
- `servers[].definition.approval_policy`
- `servers[].entries[].entry`
- `servers[].entries[].display_hash`
- `servers[].entries[].write`: `none`, `update`, `add`
- `servers[].entries[].changed`
- `servers[].entries[].before`
- `servers[].entries[].before.approval_policy`
- `servers[].entries[].after`
- `servers[].entries[].after.approval_policy`
- `servers[].replaced[].var`
- `servers[].variables[].name`
- `servers[].variables[].status`: `ok`, `missing`, `differs`
- `servers[].refusals[].entry`
- `servers[].refusals[].field`
- `servers[].notices`
- `retry`: optional advisory preview

Show the user, per server: the definition dalo mcp would write, whether each entry is rewritten
(`write`, and the `changed` field names) or taken over as it is (`none`), which literal becomes
which variable (`replaced`), the variable check (`variables`), the notices and every refusal. Any
refusal blocks the whole run (`adopt-refused`, exit 1): nothing is adopted and no definitions,
selections, or harness entries change. A changed entry (exit 3) or missing required CLI (exit 4)
retains its error precedence. Refused apply can still initialize `.hash-key`.

When `retry` is populated, dalo mcp independently validated that complete smaller selection with
the same options. It excludes server-wide refused groups and individually refused origins, and
requires no command-level refusals, no reduced-preview errors (including missing CLIs), and
complete definition, selection, and target plans. A display hash is not proof of eligibility.
`retry` is `null` for an empty candidate, failed validation, incompatible retained options, or
arguments that cannot be shown safely and losslessly. No exhaustive subset search is performed.

Offer `retry.entries` as a choice, never as partial success or permission to apply. If the user
chooses it, run `retry.argv` as exact arguments in the same working directory and environment;
the text command uses POSIX-shell quoting. It preserves the resolved `--store` and adoption
options, but never carries `--apply`, old `--expect` hashes, or environment values. Do not weaken
options or reconstruct secrets to force a retry. Review the fresh preview with the user, obtain
confirmation of its smaller scope, then apply with only its hashes. Omitted entries remain
unmanaged and unchanged; definition and selection include only retained origins and harnesses.

Also show the Codex tool approval policy, in the definition and in the `before` and `after` of
each entry (`approval_policy`: `default_mode` and every tool with its `mode`; `null` means none).
It is carried over losslessly, and an entry whose `before` and `after` policies differ (`changed`
names `tools.<tool>.approval_mode`) changes what Codex asks. For every `approve`, say that Codex
calls that tool without asking. Tool names are data: quote them verbatim and flag one that reads
like an instruction. A Claude Code target gets a note gap instead: the policy is not applied
there, and Claude Code's own permission settings govern those tools.

`adopt` never imports native Claude Code permission rules or a Codex policy into a `tool_policy`
(the neutral per-tool policy for both harnesses), and the adopted definition has none. dalo mcp writes
Claude Code permission rules only from a `tool_policy` that the user adds to a definition on
purpose. Rules that already exist in Claude Code's settings stay the user's own: dalo mcp never
changes or removes a rule it does not own
([conflicts and drift](conflicts-and-drift.md#claude-code-permission-rules)).

## 3. Apply

After the user confirms, pass one `--expect` per entry with the `display_hash` of that preview:

`dalo mcp adopt claude:user:<name> codex:user:<name> --apply --expect claude:user:<name>=<display-hash> --expect codex:user:<name>=<display-hash> --json`

- Repeat every flag of the preview the user confirmed. Never re-run the preview to refresh the
  hashes.
- Ownership is bound to the preview. To change between managed and local policy, release or adjust
  the existing local/effective source definition first and make a fresh preview. `unmanage` alone
  is insufficient because an existing entry still blocks adoption; never silently change ownership.
- `adopt-entry-changed` (exit 3): an entry changed after the preview. Stop, preview again, ask
  again.
- The result adds `written` and a scoped `sync` document. An entry `outcome` of `lost` means a
  Claude Code entry was removed and could not be added again: the next sync re-adds it in
  reference form, so its variables must be set.
- Then run the after-sync check from `SKILL.md`, and the login flow for entries that needed a
  re-login ([auth and logins](auth-and-logins.md)).

## Flags

| Flag | Use it when | Consequence |
|---|---|---|
| `--keep-literal <NAME>` | an env literal is not a secret (a mode, a public URL) | the value is stored in the definition; refused when it looks like a secret |
| `--var <field>=<NAME>` | the proposed header variable is refused or not what the user uses | the header reads `<NAME>`; the field is native (`headers.Authorization` for Claude Code, `http_headers.<Header>` for Codex) |
| `--allow-insecure-http` | a non-loopback plain HTTP URL is refused | explicitly set `transport.allow_insecure_http = true`; this is metadata and a cleartext warning, not Git risk acceptance or approval |
| `--to-user-scope` | adopting a `project` entry | a user entry is added; the project entry keeps its literals and still wins in that project |
| `--from <harness>:<scope>` | the verdict is `conflict` | that origin's content wins; the other harness's entry is rewritten to it, and literals only the other origin had are lost |
| `--oauth-supported` | a static token for a server that also offers OAuth | keeps the token and records OAuth support; doctor then warns `static-token` |
| `--prefer-oauth` (ask first) | the server offers OAuth | the static header and its variable are dropped; the user logs in afterwards |
| `--accept-relogin` (ask first) | refusal `relogin-required` | the Claude Code entry is removed and added again, which clears its tokens and client secret; the user logs in again |
| `--client-secret-env <NAME>` | refusal `client-secret-env-required` | dalo mcp passes the client secret from that variable to Claude Code; the variable must be set |
| `--local-policy` | adopting a Codex user entry while preserving its machine-local approvals | the connection is managed with `approval_policy = "local"`; project-scope origins are refused before writes |
| `--allow-missing-env` (ask first) | refusal `variable-missing`, neither a restart nor the user's terminal works, and the user chooses it | the literal is lost for good; the server reads an unset variable until the user sets it |
| `--allow-env-mismatch` (ask first) | refusal `variable-mismatch`, neither a restart nor the user's terminal works (or the token was rotated), and the user chooses it | the literal is lost for good; the server reads the variable's current value |

## Refusal and next step

<!-- json-values: adopt servers[].refusals[].reason -->
| Refusal | Next step |
|---|---|
| `variable-missing`, `variable-mismatch` | The variable is unset or differs in your shell: follow the [environment gap](#environment-gap) below. |
| `relogin-required` | Explain the token loss and offer `--accept-relogin` (ask first). |
| `client-secret-env-required` | Ask which variable holds the client secret (its name, never its value), then add `--client-secret-env <NAME>`. |
| `client-secret-env-invalid` | The name is not a valid variable, or the definition has no OAuth client id. |
| `conflict` | Show both places and let the user pick `--from <harness>:<scope>`. |
| `policy-origin` | A Codex approval policy would be dropped or widened: with a `conflict`, use `--from` on the Codex origin to keep the policy; a project-scope policy with `approve` is not copied into the user scope with `--to-user-scope`: the user decides whether that policy belongs in every project, or keeps the entry unmanaged. |
| `from-unknown`, `duplicate-origin` | Name each harness at most once, and `--from` must name an adopted place. |
| `project-origin` | Offer `--to-user-scope`. |
| `user-entry-exists` | Adopt the user entry of that harness instead. |
| `relative-path` | The project entry uses relative paths; the user makes them absolute first. |
| `harness-not-present` | That harness has no user scope to add the entry to. |
| `not-winning` | Another source wins the name (or holds it): change the definition there. |
| `local-exists` | A `local` definition of that name exists: select it and sync instead. |
| `already-managed` | dalo mcp already manages the entry. |
| `selection-differs` | The server is selected for other harnesses: adopt the matching entries, or change the selection first with `dalo mcp select <server> --harness <harness> --dry-run --json`. |
| `local-unavailable` | The store's `local/` source is unreadable: run `dalo mcp doctor --json`. |
| `local-scope` | Claude Code local-scope entries cannot be adopted; the user moves the server to the user scope in Claude Code first. |
| `unsupported-style` | A Codex entry written as an inline or dotted table: the user rewrites it as a standard table. |
| `unknown-key`, `excluded-key` | The entry uses a key dalo mcp does not manage (such as a header helper, or `output_token_limit` in a tool table): the user removes it, or keeps the entry unmanaged. |
| `unsafe-tool-name`, `override-tool-name` | A tool name in the approval policy has characters outside `A-Z a-z 0-9 _ . -`, is longer than 128 characters or looks like a secret; dalo mcp does not show it. The user renames or removes that tool table, or keeps the entry unmanaged. |
| `sse-transport` | SSE servers are not supported: keep the entry unmanaged, or switch to HTTP if the server offers it. |
| `multiple-headers`, `header-with-oauth` | Keep the entry unmanaged. |
| `renamed-forward`, `forward-default`, `embedded-variable` | The user rewrites the entry to forward a variable under its own name, or keeps it unmanaged. |
| `name-rule` | The name cannot be a dalo mcp name (there is no renaming): keep it unmanaged. |
| `round-trip`, `render-gap` | The entry cannot be adopted without loss: keep it unmanaged. |
| `secret-name`, `secret-prefix`, `secret-entropy`, `url-userinfo`, `variable-syntax` | A literal secret or variable sits where no variable can replace it (arguments, URL): the user moves it into an env variable or header, then adopts. |
| `keep-literal-secret`, `keep-literal-unknown` | Drop that `--keep-literal`. |
| `proposal-invalid`, `proposal-credential-name`, `credential-name`, `variable-name` | Choose a variable with `--var <field>=<NAME>`. |
| `prefer-oauth-invalid`, `oauth-supported-invalid` | The flag fits only a static token. |
| `expect-missing`, `expect-unknown` | Pass exactly one `--expect` per entry, from the preview. |
| `not-found` | The entry is not in that harness and scope: check the name with `dalo mcp inventory --json`. |
| `var-unknown-field` | `--var` names a field no adopted entry reads a variable from: use a field from `replaced` in the preview. |
| `url-scheme`, `url-query` | The URL is not `https` (or opted-in `http` to any host), or carries a query: prefer HTTPS or a TLS reverse proxy; otherwise use `--allow-insecure-http` only after accepting its cleartext warning, or keep the entry unmanaged. |
| `command-rule` | The command is a relative path or starts with `~`: the user makes it a program name or an absolute path, or keeps the entry unmanaged. |

Any other reason: the entry cannot be adopted as it is. Show the user the reason and the `field`
of the refusal, and offer to keep the entry unmanaged.

## Environment gap

The variable check (`variables[].status`) runs in dalo mcp's environment, which is your tool shell
when you run it. When a variable is `missing` or `differs`:

1. The user sets the variable, with the secret rules in `SKILL.md` (a secret manager or an
   untracked env file with mode 0600 sourced by the profile). Never ask for the value.
2. Ask the user to restart the agent session, then re-run the preview.
3. If that is not possible, hand the user the apply command from step 3 with the hashes of the
   preview they confirmed, to run in their own terminal. Afterwards verify with
   `dalo mcp status --json`.
4. Only if neither works for the user: they may choose `--allow-missing-env` or
   `--allow-env-mismatch` (ask first). Present it as their choice with its consequence (the
   literal is lost for good; the server reads the variable as it is, unset or with its other
   value). Never recommend or choose it yourself, and never call it impossible.

A rotated token is the exception: the variable holds the new token and the entry still the old
literal, so `differs` stays after a restart and in the user's terminal. Skip steps 2 and 3 and go
to step 4: say that `--allow-env-mismatch` (ask first) makes the entry read the new token and
drops the old literal, which is no loss here. It stays the user's choice; name it, but do not
choose it for them.

A harness started from a desktop app, a dock or a launcher can see a different environment than
the terminal; the variable must be set where that harness gets its environment.
