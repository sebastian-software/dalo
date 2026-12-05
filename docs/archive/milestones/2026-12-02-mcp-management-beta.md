# Add MCP management to Dalo as beta

**Plan status:** Implemented
**Source:** effective-flow plan
**Recommended workflow:** Feature (`effective-flow build`)

## Requirement

Ship the MCP server management for Codex and Claude Code. Mark the new MCP management commands as beta and preserve Dalo's existing CLI, automation, public library API, stores, and default behavior. The Feature workflow fits because this adds user-facing MCP management to Dalo.

## Outcome checkpoint

**Primary source:** User migration request. Dalo baseline `fc75de00d3d517801db39009e24d57de879a7c3e`.
**Original outcome:** Complete MCP management in Dalo, labeled beta, with existing Dalo compatibility and reuse of matching infrastructure.
**Last evaluated attempt:** Initial source comparison. No implementation attempt.
**No-progress count:** 0
**Cumulative approach:** Preserve the MCP behavior and state formats, integrate through an additive Dalo command, and verify shared primitives before replacing upstream code.
**Continuation decision:** Use the pinned main snapshot for implementation and verification.

## Alignment with the Dalo core

The beta uses Dalo's top-level error document and exit codes. MCP errors
include a machine-readable `reason`, and successful JSON reports expose
their data and `problems` at the top level. Dalo-owned values use
`snake_case`. Older MCP rule records still load and are written in the
current spelling at the next save.

Earlier beta risk acceptances bind the previous audit rule IDs. Review the
new findings and run `dalo mcp accept-risk` again. Definition approvals
remain valid.

Core and MCP Git commands share the process runner. Core Git keeps uncapped
output and ordinary user hooks. MCP reads team checkouts with restricted
transports, capped output and hooks disabled. Both honor
`DALO_GIT_TIMEOUT_SECS`.

Both stores reject lock files that are symlinks, non-regular files or owned
by another user or have another hard link. Each uses its own guard file and the same retry interval.
Core records the lock holder PID. The MCP guard records no diagnostic
metadata, so a failed or no-op command leaves the existing store unchanged.
Both reject an empty `HOME` when locating the default store. Terminal output
escapes directional controls and other invisible characters while preserving
combining marks in names.

## Architecture decisions

- Add `dalo mcp` to the existing binary. Label the command group and its leaf help, generated reference and assistant guidance as beta. Define Tier 2 coverage in `docs/compatibility.md` for MCP commands, flags, JSON and persisted MCP formats. Keep the existing Tier 1 commitments intact. Add the subcommand through a binary-facing clap command builder that extends the existing command and dispatches MCP matches separately. Keep the public exhaustive `dalo::cli::Command` enum and the shapes of `Cli` and `GlobalOptions` intact. Generate CLI artifacts from the same binary-facing command tree. Keep MCP opt-in. Existing Dalo init, sync, autosync, discovery, status and updates retain their current scope.
- Keep MCP definitions, selection, trust, ownership and recovery in a private module and a dedicated store under the reserved `mcp/` subtree of the selected Dalo store. Use Dalo’s existing scope flags to select the parent store and preserve them in rendered next commands. Refuse overlapping or aliased managed paths, with the reserved subtree as the sole allowed nesting.
- Share Dalo primitives where their contracts match. Keep MCP trust separate from Dalo skill, hook and plugin approvals. Dalo's client registry can supply matching harness identity and shared path helpers. The MCP registry still represents explicit configuration roots, including several roots for a single harness. The Dalo plugin compatibility specification deliberately leaves MCP outside its current contract.
- Use the core JSON error shape and exit statuses for MCP, with a top-level report on success and a separate error on stderr on failure. Document the MCP-specific behavior for store selection, rendered commands and assistant delivery. Keep new Rust types private or crate-visible for beta. Ship with Dalo's existing release pipeline under Dalo's MIT or Apache-2.0 licensing.

- Discover enabled Dalo team sources in the selected Dalo store as additional MCP sources. One registration serves both workflows. The team puts standalone dalo-mcp TOML definitions under `servers/<name>.toml` relative to the registered source root, including its configured `--subpath`. Keep Dalo’s team manifest and both store configuration files separate. Existing MCP directory and Git sources remain supported.

## Affected files

| File | Description |
|---|---|
| `src/cli.rs`, `src/main.rs`, `src/lib.rs` | Add dispatch, help, completions and manpage integration. Keep existing error handling and public APIs stable. |
| `src/mcp/` | Port the neutral model, CLI behavior, adapters, resolver, store contracts, audit, approvals, privacy handling and lifecycle. |
| `src/git.rs`, `src/store.rs`, `src/target.rs`, `src/assistant.rs` | Reuse compatible utilities and distribution. Extract narrow internal primitives only where both caller contracts permit it. |
| `Cargo.toml`, `Cargo.lock`, license notices | Integrate the required HMAC, randomness and serialization support and preserve provenance. |
| `tests/`, `.github/workflows/ci.yml` | Port the upstream fixtures and acceptance cases. Check integration through the packaged Dalo executable. Adjust CI only for demonstrated coverage or platform needs. |
| `skills/dalo/`, bundled MCP skill, `docs/reference.md`, `docs/upgrading.md`, `docs/compatibility.md`, `docs/spec/compatibility.md`, generated site docs | Document beta commands, setup, unsupported schema diagnostics, compatibility limits and assistant flows. |

## Implementation details

### Approach

1. **Establish parity before refactoring.** Use the pinned upstream `docs/reference.md`, `src/cli.rs`, `src/lib.rs`, nine ADRs and tests as the inventory. Record a disposition for every command, module and integration suite. Cover init, directory and Git source registration, pin/refresh/trust/list/remove, selection and resolution, approval/risk acceptance/revocation, target add/list/show/relocate/remove, inventory/adopt, sync/unmanage, status/doctor/next, uninstall/purge, and assistant install/status/uninstall. Include global flags, generated suggestions, machine output, examples and the skill. Record obsolete schema and standalone store behavior as intentionally superseded. Supersede standalone build and release machinery with Dalo equivalents.
2. **Integrate the state and command boundary.** Initialize MCP `config.toml` and `state.toml` directly with `schema_version = 2`, including for the default Claude and Codex targets. Use only the target-aware v2 model. Refuse v1, mixed v1/v2 pairs and unknown versions before writing store state or client files. Drop v1 parsing and conversion paths. Keep recovery for interrupted writes and pending ownership in v2. Keep definition syntax, overrides, validation, canonical bytes, approval hashes, and the independent approval, source-lock and JSON schema versions. Scope source affiliation and target ownership to the MCP store. Resolve global Dalo flags explicitly and reject ambiguous combinations before writes.
3. **Reuse compatible infrastructure.**
   - Compare upstream `src/git.rs` and `src/source/` with Dalo `git.rs` and `source.rs`. Reuse validated Git operations and timeout/process plumbing where parity tests pass. Keep MCP-specific snapshot validation, trust, pins and rewrite handling. Confirm untrusted remotes, checkout paths, Git configuration, subprocess environments and diagnostics retain upstream protections.
   - Compare both `store.rs` modules. Share path identity and atomic-write primitives only after verifying symlink handling, safe replacement, private modes, locking, and crash behavior. Keep the state schemas and ownership journals domain-specific.
   - Compare dalo-mcp `audit/` and `approval/` with Dalo `audit.rs`, `approval.rs`, `tool.rs` and `hook_dispatch.rs`. Reuse matched bounded process or filesystem utilities. Preserve MCP launcher audit, definition-hash gates and explicit risk acceptance as their own policy.
   - Use Dalo assistant delivery and managed skill links for a separately owned MCP skill bundled in the Dalo binary. Port the workflows for proposals and review before approval, authorization, troubleshooting and uninstall. Keep `dalo mcp assistant` install/status/uninstall entry points. Track the MCP bundle with its own receipt. MCP removal only addresses its own unmodified assets and links. Surface old source-linked and standalone bundled skills, and replace or remove them only through an explicit, ownership-checked action. Preserve edited or foreign folders and links. MCP operation remains available without skill installation.
4. **Expose Dalo team sources to MCP.** Feed enabled team sources from the selected Dalo store into discovery, source listing, selection and resolution. Enumerate and validate regular blobs from the exact Dalo-resolved commit and scoped source root with the upstream limits. Share the existing checkout. Dalo advances the checkout through its usual source lifecycle. MCP operations leave that checkout untouched, and normal Dalo operations leave MCP stores and clients untouched.
   - Bind each inherited source to a persisted identity comprising the canonical parent Dalo store, its source registration ID, remote URL and normalized subpath. Use distinct identities for inherited and native sources, even when their display IDs match. Bind approvals, accepted risks, revocations and snapshot validation to this identity and the applicable server or definition hash. A different store, URL or subpath cannot reuse the old approval, even with identical definition bytes. A new commit in the same source keeps approval for unchanged definitions. Dalo source trust grants no MCP approval or bulk approval eligibility.
   - Keep native MCP precedence for native-only offers. Require an explicit source choice if an inherited offer shares a server name with any other offer. Display source-qualified alternatives and their provenance. Preserve an existing native or inherited affiliation when another offer appears. Persist the inherited affiliation with the MCP selection before any client write and carry it into pending and owned records so recovery, revocation and cleanup retain the original source. On disablement, removal, an unavailable or dirty checkout, or a missing selected definition, hold the affected entries and report the reason. A switch to a different source requires explicit reselection, approval and ownership handoff. A healthy source without a `servers/` tree offers zero servers.
   - Read-only commands and dry runs inspect the current commit directly from the local checkout within the same blob and path limits. They can discover a new registration before any MCP snapshot exists. Use a last validated snapshot only for labeled stale or unavailable diagnostics when the current commit cannot be inspected. Atomic snapshot publication happens during explicit MCP source refresh and real MCP sync after validation. A snapshot carries its exact source identity, commit, and definition file names, keys, and hashes. The diagnostic reader also accepts earlier snapshots that included raw Git blobs. A failed refresh preserves the last good snapshot and blocks writes for the affected source. Resolve historical approval hashes from the inherited checkout under the same normalized subpath and bounded upstream history rules. Preserve the upstream conservative rollback guard when a historical definition cannot be verified.
   - For inherited-source mutations, coordinate with Dalo’s parent store lock. Acquire the parent shared lock before the MCP store lock and any client destination lock. Standard Dalo source writers keep their exclusive parent lock. Hold the parent lock from validating registration and checkout commit through the dependent snapshot, approval or client operation. Recheck destination identity and drift at write time. Keep parent-lock contention observable and cover Dalo source edits, removal and sync with deterministic interleaving tests.
5. **Preserve harness behavior.** Port Codex TOML editing, local approval ownership, disabling and reactivation blocks, and Claude Code CLI server writes and local JSON permission rule editing. Preserve client-local and project discovery, literal redaction, OAuth-first handling and explicit insecure HTTP opt-in. Carry over preflight collision checks across actual roots, store aliases and old destinations. Keep adopt preflight, display-hash expectations, explicit take-over and scope widening, drift detection and pending recovery. Preserve acknowledged limitations by client and scope. Credentials and sessions stay with the harness.
6. **Ship the beta with Dalo.** Verify CLI help, nested command examples, completion and manpage generation, usage from the existing package channels, and Dalo's supported platforms. Bring forward upstream adapter smoke fixtures and document any manual harness checks separately from hermetic checks. Publish one coherent user-facing beta after all acceptance criteria pass. Preparatory commits may land independently if they preserve behavior and do not expose an incomplete command.

### Edge cases

- Reject unsafe target roots, unknown schema versions, store/client aliases, dirty or unavailable sources and stale expectations through the existing guarded paths. Leave unsupported MCP stores untouched and provide a clear schema diagnostic.
- Test permissions and collision handling when Claude and Dalo use the same settings file for distinct sections. Preserve unrelated settings byte-for-byte where the existing writer guarantees it. Serialize cooperating Dalo writers that edit the same file with a lock on the file's parent directory (the nearest existing ancestor while it is missing), and retain destination identity and drift checks against external edits; where that lock stays busy or the file system cannot take it, write with a warning and rely on those checks.
- Preserve per-target results on partial failures, pending-operation recovery, and idempotent retry. Keep MCP purge confined to the verified MCP store. Audit Dalo uninstall and cleanup paths for the reserved subtree. Document that deleting the entire Dalo directory also deletes its nested MCP store. Change any automated purge path that would silently discard active MCP ownership.
- Keep read-only and dry-run flows free of file creation and client edits. Preserve stdout JSON even when beta notices or diagnostics are displayed.

## Acceptance criteria

- [ ] Every pinned upstream command and integration suite has a tested Dalo equivalent or a documented and tested replacement. Existing script semantics pass the upstream JSON/error/dry-run contracts with only the declared integration differences.
- [ ] Fresh MCP stores use schema 2 from initialization with and without named targets. V1, mixed and unknown schemas fail before any store or client mutation. V2 retry tests preserve pins, approvals and pending ownership, and a no-op sync leaves client files unchanged.
- [ ] Both adapters pass fixture tests for discovery, adoption, diff and ownership, drift, tool policy, auth observation, release and uninstall. Privacy fixtures verify that secret literals and captured client diagnostics do not appear in reports. Approval, alias, permission, and partial-write regression tests remain effective after reuse.
- [ ] CI passes Dalo's existing suite and packaged CLI checks. A downstream compile fixture constructs `Cli` and exhaustively matches the public `Command` enum against both versions. CLI regression fixtures compare existing Dalo commands, state, exit codes and JSON against baseline and demonstrate that normal Dalo operations neither create MCP state nor modify MCP client entries.
- [ ] `dalo mcp` is labeled beta at CLI and documentation entry points. Documentation checks cover the Tier 2 exception and the existing Tier 1 guarantees. Dalo packaging ships the commands and skill content with no additional executable. Skill migration preserves unmanaged content and leaves standard Dalo skill operations working.

- [ ] A team repo registered once in Dalo exposes a Stellara-style fixture from its separate `servers/` directory. The user can select, approve and sync it through `dalo mcp`, then authenticate in the client. A skills-only commit preserves approval. A changed URL or tool policy requires approval even for a Dalo-trusted source. Removing or disabling the team source reports the affected entries without changing client files.

- [ ] An MCP-only team repo containing `servers/stellara.toml` and zero skills can be registered and updated through ordinary Dalo commands. Dalo creates no skill links and the server is available through `dalo mcp`.

- [ ] Inherited approval remains valid across an unchanged definition at a later commit. An identical definition from another store or registered subpath requires its own approval. A disabled or missing source cannot silently fall back to an already approved same-named offer. Negative or tied Dalo priorities never change native MCP precedence or resolve an inherited collision implicitly.
- [ ] Read-only commands discover inherited servers before any snapshot exists without writing files. A failed snapshot refresh preserves the previous snapshot for diagnostics. Interleaving tests prove ordinary Dalo writers cannot alter inherited source provenance between validation and a dependent MCP write.

## Validation plan

- Run the pinned and ported test cases using temporary stores and fake harnesses, local Git repositories and fixture output. Prioritize upstream `json_contract`, `git_hardening`, `approval_hardening`, `targets`, `permission_rule_targets`, `tool_policy_*`, `codex_local_policy*`, `adoption`, `unmanage_recovery`, `uninstall`, `assistant` and `skill_lint` suites. Use schema 2 for the ported behavior fixtures and v1 or mixed fixtures only for refusal tests. Include interrupted v2 writes. Verify cross-writer safety between Dalo MCP and standard Dalo writers.
- Exercise a mixed Team Skills/MCP Git fixture with a configured subpath, commit advances, missing or rejected snapshots, duplicate IDs and names, source URL changes and offline discovery. Check that approvals and client entries remain bound to the correct source and that skill sync alone leaves client MCP settings untouched.
- Use Dalo's canonical preflight via the project runner. Run `cargo fmt --check`, `cargo test --locked`, `sh tests/install.sh`, `sh tests/docs.sh`, `sh tests/workflows.sh`, npm package tests, `cargo clippy --locked --all-targets --all-features -- -D warnings` and rustdoc with warnings denied. Use CI for MSRV, dependency policy, coverage and the release-platform matrix.
- Map each pinned `docs/release-gate.md` scenario to a Dalo check or a documented substitute. Require evidence for each behavior covered by the upstream release gate before shipping the beta. Test real Claude Code and Codex against disposable profiles. For real OAuth, isolate the OS credential store with a separate OS user, VM or equivalent. Record versions, failures and unsupported scenarios. Keep personal profiles and credentials outside the test.

## Assumptions and open points

- The plan selects a single Dalo binary and a `dalo mcp` namespace. Adoption starts in a fresh Dalo-managed MCP store.
- Complete migration means feature parity and fixture coverage, with schema 2 as the sole MCP config and state format. Dalo's existing packaging and bundled guidance replace standalone tooling. No Dalo plugin manifest or project approval schema extension is required.
- The worktree lacks a configured Effective Flow plan language. The plan follows Dalo's English project convention.

## Plan review

**Result:** Approved

The findings cover the initial plan and the deep review of the team-source extension.

### Summary

| Area | Critical | Important | Note |
|---|---:|---:|---:|
| Architecture | 0 | 2 | 0 |
| Security | 0 | 1 | 0 |
| Data protection | 0 | 0 | 1 |
| Error cases | 0 | 2 | 0 |
| Testability | 0 | 0 | 0 |
| Scope | 0 | 2 | 0 |
| Maintainability | 0 | 0 | 0 |

### Findings

- **Architecture (Important, addressed).** Keep the public CLI types intact through binary dispatch and cover them with a downstream compile fixture.
- **Scope (Important, addressed).** Document the MCP Tier 2 contract in Dalo’s compatibility policy and verify its generated presentation.
- **Data protection (Note, addressed).** Isolate real OAuth credentials and map the upstream release gate to the Dalo beta checks.

- **Security (Important, addressed).** Persist full inherited source identity so approval cannot cross store, remote or subpath boundaries.
- **Architecture (Important, addressed).** Hold the parent Dalo lock across inherited-source validation and the dependent mutation.
- **Error cases (Important, addressed).** Retain source affiliation in selections and ownership state so source loss cannot activate an alternate offer.
- **Scope (Important, addressed).** Preserve native ordering and require a source choice when an inherited offer collides.
- **Error cases (Important, addressed).** Define snapshot creation, refresh, stale diagnostics and historical lookup for inherited sources.

## Open points

- No open points.
