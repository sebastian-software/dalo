# Setup

## Find the CLI

Run `dalo mcp --version` to check whether the installed Dalo provides the MCP
beta. If the subcommand is missing, update Dalo through its existing install
channel. See the [Dalo installation guide](https://dalo.sh/docs/getting-started.html).

## Create the store

1. `dalo mcp init --dry-run --json` lists in `created` what would be created.
2. After the user confirms, run `dalo mcp init --json`.

The MCP store is the `mcp/` subdirectory of the selected Dalo store, normally
`~/.dalo/mcp`. Use Dalo’s `--store <path>` flag to select another parent store.
`dalo mcp` never uses a project store, even inside a project, and rejects
`--project`, because it writes user-level client configuration.
`init` is idempotent and initializes MCP config and state at schema 2.

## Install this skill

The installed Dalo binary includes this skill. `dalo mcp assistant install`
writes it to `local/skills/dalo-mcp` in the Dalo store, which needs an
initialized store (`dalo init`). Run `dalo mcp assistant status --json` to
inspect it. Preview with `dalo mcp assistant install --dry-run --json`, then
install with `dalo mcp assistant install --json` after the user confirms, and
run `dalo sync` to link it into the agent skill folders. Later Dalo commands
keep an unmodified copy current. On `assistant-blocked`, relay the hint: a
modified or foreign `local/skills/dalo-mcp` stays as it is until the user
decides.

## First run

1. `dalo mcp inventory --json` shows what is already configured. Existing entries can become
   definitions: see [adoption](adoption.md).
2. Add the sources that hold definitions (`servers/<name>.toml`, one per server):
   - a directory: `dalo mcp source add <path> --id <id> --priority <n> --dry-run --json`, then the
     same without `--dry-run`. A higher priority wins a name; the built-in `local` source has 0;
     priorities are unique;
   - a Git repository: see [sources and approval](sources-and-approval.md);
   - a Dalo team repository: use its existing Dalo source registration. Find
     its inherited source ID in `dalo mcp source list --json` and use that ID
     with `--source` to resolve same-named offers.
3. `dalo mcp source list --json` shows every source, `local` included.
4. Select servers: `dalo mcp select <server> --dry-run --json`, then without `--dry-run`. Without
   `--harness` the server goes to every harness, future ones included; `--harness claude` or
   `--harness codex` limits it. To remove a selection, preview with
   `dalo mcp unselect <server> --dry-run --json`, explain the planned operation and any refusal, then
   run `dalo mcp unselect <server> --json` after the user confirms. A local-policy Codex entry is not
   silently deleted: deselection refuses loss of local approvals and keeps the entry until the
   user explicitly unmanages it.
5. `dalo mcp resolve --json` shows what every selection resolves to:

<!-- json-fields: resolve -->
- `servers[].name`
- `servers[].status`: `resolved`, `hold`, `revoked`, `not-offered`
- `servers[].reason`: `pending-approval`, `risk-not-accepted`, `invalid-winner`, `source-unavailable`
- `servers[].source`
- `servers[].findings[].rule`

6. Sync: `dalo mcp sync --dry-run --json`, confirm, `dalo mcp sync --json`, then the after-sync check in
   `SKILL.md`.
7. Logins for OAuth servers: [auth and logins](auth-and-logins.md).

## Several machines

The personal flow keeps the definitions in a Git repository that dalo mcp reads but never writes.

**First machine.** The user turns the store's `local/` source into a Git repository and pushes it
by hand; dalo mcp never commits or pushes:

```sh
cd <store>/local   # <store>: mcp/ under the selected Dalo store
git init -b main && git add servers && git commit -m "MCP servers"
git remote add origin <remote-url> && git push -u origin main   # (ask first)
```

To add servers later, adopt them into `local`; then the user commits, and (ask first) runs
`git push` again. While `local/.git` exists, the store cannot be purged: (ask first) the preview
`dalo mcp uninstall --purge --json` reports `local-is-git`.

**Every other machine.** One setup run, with a confirmation at each step:

```sh
dalo mcp init --dry-run --json
dalo mcp init --json
dalo mcp source add-git <remote-url> --id personal --trusted --dry-run --json   # (ask first): trust
dalo mcp source add-git <remote-url> --id personal --trusted --json             # (ask first)
dalo mcp approve --all-from personal --dry-run --json
dalo mcp approve <server> --source personal --dry-run --json   # for every server in approved[]
dalo mcp approve --all-from personal --expect <commit> --json  # one confirmation for the batch
dalo mcp select --all-from personal --dry-run --json
dalo mcp select --all-from personal --json
dalo mcp sync --dry-run --json
dalo mcp sync --json
```

- `--commit <sha>` on `source add-git` pins exactly the commit the first machine pushed.
- Show every server of the batch before the one confirmation. If the user rejects or doubts any
  of them, do not batch: approve the others one by one, each with its own `--expect`
  ([sources and approval](sources-and-approval.md)).
- A server with audit findings is blocked from the batch; it needs `accept-risk` and its own
  `approve`. The batch then exits 1 (`approval-blocked`), but its clean servers are approved:
  continue with `select`.
- After the sync, run the after-sync check in `SKILL.md`. Name the variables in
  `missing_variables` of `dalo mcp status --json` for the user to set on this machine, and run the
  login flow for OAuth servers ([auth and logins](auth-and-logins.md)).
- On this machine, `adopt` of a name the personal source offers is refused (`not-winning`):
  change that definition in the repository instead.
