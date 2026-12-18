# Get started with MCP servers

Dalo manages user-level Model Context Protocol (MCP) servers for Claude Code,
Codex, and Google Antigravity. A team repository can publish definitions in
`servers/<name>.toml` alongside its other Dalo content. You choose which
servers to use and approve the exact definition for each one.

## From team update to working MCP server

```mermaid
sequenceDiagram
    accTitle: From team update to working MCP server
    accDescr: Core sync updates the team checkout and MCP inherits its definitions. Select a server, preview and approve its exact hash, optionally bind a local credential helper, then sync to the client and log in if needed. If a team update changes the definition, preview and approve the new hash before syncing it.
    participant User as You
    participant Core as Dalo core
    participant MCP as Dalo MCP
    participant Client as MCP client
    User->>Core: dalo sync
    Core-->>MCP: Inherited definition from team checkout
    User->>MCP: dalo mcp select
    User->>MCP: dalo mcp approve --dry-run
    MCP-->>User: Definition and hash
    User->>MCP: dalo mcp approve --expect HASH
    opt Local header helper
        User->>MCP: dalo mcp bind
    end
    User->>MCP: dalo mcp sync
    MCP->>Client: Write approved server
    opt OAuth login
        User->>MCP: dalo mcp login
        MCP->>Client: Start client login
    end
    opt Team update changes the definition
        User->>Core: dalo sync
        Core-->>MCP: Changed definition
        MCP-->>User: Hold for fresh approval
        User->>MCP: Review and approve the new hash
        User->>MCP: dalo mcp sync
        MCP->>Client: Write newly approved server
    end
```

## Find the team source and choose a server

If the team repository is new to your machine, register it once with
`dalo source add <id> <git-url>`. From outside a project, refresh the team
checkout and initialize the MCP store:

```sh
dalo sync
dalo mcp init
dalo mcp source list
```

The source list shows the inherited MCP source ID, a hash that approvals bind
to. You can pass the ID you used with `dalo source add` instead; Dalo resolves
it to the inherited ID. In the commands below, replace `MCP_SOURCE` with either
ID and `team-search` with the server name. Pass `--target <id>` to
`select` if you only want the server on a specific [MCP target](reference.md#mcp-adapters-named-targets-and-sync-flags).

```sh
dalo mcp select team-search --source MCP_SOURCE
dalo mcp approve team-search --source MCP_SOURCE --dry-run
```

Review the preview for transport, connection or command details, and any audit
findings. Copy the hash it reports into `HASH` when you approve:

```sh
dalo mcp approve team-search --source MCP_SOURCE --expect HASH
```

Selection records what you want. Approval binds the selected source and server
to the exact definition hash. A team source's core skill trust does not grant
MCP approval. If the preview reports a hold, check `dalo mcp next` before
continuing. When a team update changes the definition later, `dalo next`
points at `dalo mcp next` until you approve the new hash, with
`--target <id>` when only a named target selects the server.

## Connect and verify

If the definition uses environment-based HTTP authentication, supply the
named variables to your client. For Claude Code or Codex, you can optionally
bind a machine-local [header helper](reference.md#dalo-mcp-bind-and-dalo-mcp-unbind)
to supply those headers. Use a helper you control at an absolute path:

```sh
dalo mcp bind team-search --headers-helper /absolute/path/to/header-helper --target default-codex --dry-run
dalo mcp bind team-search --headers-helper /absolute/path/to/header-helper --target default-codex
```

Apply the server to your selected client targets, then check their status:

```sh
dalo mcp sync --dry-run
dalo mcp sync
dalo mcp status
```

For servers that require OAuth, use your client's login flow. With Claude Code
or Codex, Dalo can start it and check the result. For example, with Codex:

```sh
dalo mcp login team-search --provider codex
dalo mcp login team-search --provider codex --check
```

Open the authorization URL before running `--check`. For a browser on another
machine or a named target, see the [login reference](reference.md#dalo-mcp-login).

## Update a server

Run core `dalo sync` to refresh a tracking team repository, then preview
`dalo mcp sync --dry-run` to see what the MCP change would do. An unchanged
definition keeps its approval. A changed definition is held until you preview
and approve its new hash with `dalo mcp approve --expect`, then run
`dalo mcp sync` again. The existing selection still identifies the server.

MCP uses the user store (`~/.dalo` by default, or `--store` / `DALO_STORE`) even
when you run it from inside a project. With `--global` it always uses the home
store. See the [MCP command reference](reference.md#dalo-mcp) for definition
files, client paths, named targets, and diagnostics.
