# Troubleshooting and FAQ

This page maps Dalo status and doctor codes to concrete recovery steps. Start with:

```sh
dalo status
dalo doctor
```

Use `--json` when scripting recovery:

```sh
dalo --json status
dalo --json doctor
```

## Fast Recovery Paths

| Symptom or code | What happened | Recovery |
| --- | --- | --- |
| `unmanaged_same_name_blocker`, sync `blocked` with `a folder you own is already there` (JSON reason `real unmanaged entry exists at target slot`) | A real folder already occupies the target slot Dalo wanted to link. | Keep it intentionally with `dalo resolve keep <id>` (undo with `dalo resolve unkeep <target>:<slot>`), or adopt and replace it with `dalo adopt <id> --replace` (`dalo adopt <id>` without `--replace` copies it into `local` and deliberately leaves the original folder blocking the slot). `status`, `sync`, and `doctor` print the keep and replace commands for the exact slot. |
| `pending_approval` | A skill would become active, but no approval rule covers it. | Review the skill, then run `dalo approve skill <source-id>:<skill>` (or grant a reviewed source/author/org scope), or set the source `trusted = true` if the whole source is trusted. Run `dalo status` again. |
| error `security audit blocked ...` | A selected or trusted skill has an unaccepted high or critical finding. Trust skips per-skill approval; it does not bypass the security gate. | Inspect it with `dalo audit <source-id>:<skill>`. If the risk is understood, record a reason with `dalo audit <source-id>:<skill> --accept-risk "<reason>"`, or use `dalo approve skill <source-id>:<skill> --accept-risk "<reason>"` for a catalog skill. Then rerun `dalo sync`. |
| `dirty_source` | A Git-backed source has local edits. Team sources block refresh when dirty. | Commit, stash, discard, or promote the edits outside Dalo. Then run `dalo sync`. |
| sync reason `scan degraded`, output `degraded source:` | Dalo could not safely scan an enabled source. Recorded owned links are preserved so an incomplete scan cannot delete them. | Restore or re-clone the source checkout, or remove the source with `dalo source remove <id>`. Do not adopt or delete the preserved target link as an unmanaged blocker. |
| output `degraded team catalog:` | A team catalog's `skills` filters do not resolve at its declared version or tracked branch, so sync skipped that catalog only. A previously synced catalog keeps its commit and selection, still subject to your approvals; a new one is not added. | Fix the filters in the team repository with `dalo team catalog skills <id> <filter>...`, push `dalo.toml`, then run `dalo sync`. |
| output `team catalog warning:` | A team catalog filter matches several directories that share one skill name, so sync keeps selecting the first, as earlier releases did. Or no reference can name exactly the selected skills, so the catalog keeps its 2.x selection, which also delivers a skill the filters leave out (`keeps its 2.x selection`). Or a skipped catalog could not be recorded for `doctor` and `status`. | Name one path in the team's `dalo.toml` filters; for `keeps its 2.x selection`, rename or move one of the named skills upstream; for a recording warning, follow the message. |
| error `source checkout already exists at ... Dalo has no record of creating it` | Something Dalo did not record, such as another Git repository or a directory with a broken `.git` link, sits at a team catalog's managed checkout path. It can also be Dalo's own checkout after `source-lock.toml` was deleted or lost the catalog's pin: without the pin Dalo cannot prove it created the checkout (a [compatibility exception](compatibility.md#a-team-catalog-checkout-without-a-pin-is-not-reused) since 2.1.0). Sync neither reuses, clones over, nor removes it; tracking team sources were refreshed before the check. | If `source-lock.toml` went missing, restore it from a backup and run `dalo sync`. Otherwise move the directory aside, run `dalo sync`, and delete the moved copy once it holds nothing you need. |
| `waiting for sync` | A source, skill, approval, or plugin was added or removed since the last sync. | Run `dalo sync` to record it. |
| `lock drift` | Something recorded in the last `lock.toml` moved, such as a source commit or a delivered artifact. | Run `dalo status` to inspect the drift, then `dalo sync` when the change is expected. |
| `source_provenance_mismatch` | A catalog's checkout HEAD and `source-lock.toml` pin disagree; a manifest-derived catalog can also disagree with its declaration or generated config. | Restore the expected checkout first. For an intentional direct-catalog update, review `dalo --dry-run source refresh <id> --advance`, then apply it without `--dry-run`. For a manifest catalog, review the declaring team's `dalo.toml` and run `dalo sync`. |
| `InvalidStorePath`, error text `store file is a symlink whose target cannot be resolved`, `store file is a symlink to ..., which is not a regular file`, or `store file is not a regular file`; or a read error ending in `not a regular file` | A core store TOML file such as `config.toml` or `lock.toml` is a dangling symlink, a link to a directory or special file, or itself a special file such as a FIFO. Dalo reads and writes through a link only to an existing regular file, so the command stopped before writing. | Restore the file the link points at, for example by checking it out again in your dotfiles repository, or replace the entry with a regular file. |
| `InvalidStorePath`, error text `store file link no longer resolves to the file ... Dalo read` or `store file was replaced by a symlink while Dalo was writing it` | The store file, its link, or the file the link points at changed while the command ran, for example because a dotfiles tool relinked it. Dalo wrote nothing. | Check that the link points where you expect, then rerun the command. |
| `StoreLocked`, error text `another dalo operation is running` | Another Dalo command currently holds the store lock. | Wait for the other command and retry. The lock is an advisory lock the operating system releases when that process exits, so the `.lock` file staying behind is normal and never the cause; do not delete it. |
| `owned_path_real_entry` | Dalo has an ownership record, but a real file or directory now exists at that path. | A real skill folder there already shows up as an ordinary unmanaged skill, and `dalo resolve keep <id>` or `dalo adopt <id> --replace` settles it and drops the stale record; so does the next `dalo sync`. To drop only the record, run `dalo resolve remove-owned <id>`. It leaves the real entry intact, and it reports `blocked_real_entry` and exits `1` to say the link itself was not removed — that is the expected outcome here, not a failure. Rename or remove anything that is not a skill folder. |
| `missing_owned_symlink`, `broken_owned_symlink`, `foreign_owned_symlink` | A recorded owned symlink is missing, broken, or points outside the store. | Run `dalo resolve remove-owned <id>`, then `dalo sync` if the skill should be linked again. |
| `instruction_block_drift` | A managed instruction block is missing, malformed, stale, or points to a missing pack. | `dalo status` and `dalo doctor` print the command for each block. Restore a missing block, or discard an edit, with `dalo instructions enable <pack> <file>`: it re-renders only that file and keeps the binding as it was. To remove a global pack (listed under `global instruction packs` by `dalo instructions list`), run `dalo instructions disable <pack>`; the sync re-renders a global pack, so disabling it for one file does not stick. Remove a file or `--target` binding with `dalo instructions disable <pack> <file>` (or the same `--target` list). A block edited in the instruction file stops `dalo sync`; see [Instruction Block Drift](#instruction-block-drift) to keep or discard the edit. |
| `instruction_block_orphaned` | Every target of a global instruction block was removed from `config.toml`, so `dalo sync` leaves the block and its lock entry in place and no longer refreshes it. | Sync never removes it on its own. Keep the text without Dalo, remove the block, or keep it as a file binding; see [Blocks of Removed Targets](#blocks-of-removed-targets). |
| `selected_removed` from catalog drift | A selected catalog skill disappeared upstream. | Unselect it with `dalo source unselect <catalog> <skill>`, or wait for a catalog fix before syncing. |
| catalog drift | A catalog's upstream inventory differs from its pinned snapshot. | Run `dalo source refresh <id>` to inspect it. Add `--check` for CI, or preview the reviewed update with `dalo --dry-run source refresh <id> --advance` before applying it without `--dry-run`. |
| `autosync_disabled` | Dalo has install metadata, but the native scheduler no longer reports the job enabled. | Reinstall idempotently with `dalo autosync install --schedule <hourly\|daily\|weekly>`, or remove it with `dalo autosync uninstall`. |
| `autosync_run_blocked` | The latest scheduled run encountered a dirty source, malformed state, pending approval, audit finding, or target conflict. | Run `dalo autosync status` for the durable reason, resolve it with the suggested normal Dalo command, then retry or wait for the next schedule. |
| `autosync_run_stale` | A scheduled run is still marked `running` well past its schedule interval, so it was likely interrupted (crash or power loss) before recording an outcome. | Run `dalo autosync status` to confirm, then trigger a fresh run (`dalo sync`) or wait for the next schedule to overwrite the state. |
| autosync `skipped` | Another interactive Dalo process held the store lock. | No action is normally required. The next scheduled run retries without contention. |

## The three words status uses

The first time `status` says something surprising, it is almost always one of
these three. The transcripts below are real output from a linked `claude`
target.

### Pending approval

A skill is available but untrusted, so Dalo will not link it. Catalog sources
and catalogs pinned by a team manifest start here by design.

```text
needs you:
  review-helper (public): waiting for approval
    run: dalo approve skill -- public:review-helper
  public (source): waiting for sync
    run: dalo sync
```

The skill waits for your approval, not for a sync, so it appears there once.
The new catalog itself is recorded by the next sync. Further down,
`pending approval:` lists the skill with any compatibility note it declares. `sync` still does all the other work and repeats the command
at the end:

```text
existing noop       target[claude]:/dalo -> store:/local/skills/dalo
existing noop       target[claude]:/incident-review -> store:/sources/company/checkout/skills/incident-review
existing noop       target[claude]:/release-notes -> store:/sources/company/checkout/skills/release-notes
synced: 3 skills across 1 target (links: 3 unchanged)
pending approval: public:review-helper (run: dalo approve skill -- public:review-helper)
```

Read the skill first — `dalo audit public:review-helper` prints the deterministic
findings and the exact content hash — then run the command status gave you:

```sh
dalo approve skill public:review-helper
dalo sync
```

A clean approval is one line:

```text
approved public:review-helper (checked, no findings)
next: dalo sync to link it
```

Approvals are per skill, per machine, and bound to exact content. They are
never inherited from a teammate and never granted by a sync.

### Shadowed

Two sources offer the same skill name. Dalo links exactly one of them and keeps
the other visible instead of discarding it:

```text
unlinked skills:
  release-notes -> company:release-notes reason=shadowed by=personal:release-notes
resolution diagnostics:
  shadowed: skill `company:release-notes` is unlinked because `personal:release-notes` wins the same slot
```

`sync` prints the `shadowed` diagnostic once, on the sync that records the new
winner. After that the outcome is a steady state you chose, so only `status`
keeps showing it.

The lower priority number wins. If you want to change the winner, first inspect
the source authority with `dalo source list --json`, then preview the
source-wide priority change:

```sh
dalo --dry-run source priority company 1
```

The built-in local source priority is fixed. If `declared_by` in the source list
names a team source, that source's catalog settings belong to its `dalo.toml`
and must be changed through the team's workflow.

If you choose that change, apply it and then preview the full store sync under
the new priority before changing target links:

```sh
dalo source priority company 1
dalo --dry-run sync
```

The two dry-runs alone do not compose: the sync preview still uses the current
priority. If both variants should stay installed side by side, namespace one
source only if changing the installed name of every skill from that source is
acceptable. Preview the namespace change, apply it if you choose it, then
preview the full store sync under the new namespace. A namespace produces
names such as `acme__release-notes`; it does not rename just the colliding
skill or edit references. Team skills with a namespace still receive upstream
changes through their usual refresh and sync.

### Conflict

Dalo wants a slot that is already occupied by a real, unmanaged directory —
usually a skill an agent wrote directly into its own folder.

```text
needs you:
  target[claude]:/standup-notes: a folder you own is already there
    keep yours:   dalo resolve keep standup-notes
    bring it in:  dalo adopt standup-notes --replace
```

The slot appears once more, without the commands, under `unmanaged skills:`.
`sync` reports the block with the same two ways out and leaves your folder
alone:

```text
existing noop       target[claude]:/dalo -> store:/local/skills/dalo
blocked  conflict   target[claude]:/standup-notes: a folder you own is already there
                    keep yours:   dalo resolve keep standup-notes
                    bring it in:  dalo adopt standup-notes --replace
synced: 2 skills across 1 target (links: 1 unchanged, 1 blocked)
```

For a real unmanaged directory, first inspect exact IDs and paths with
`dalo --json resolve list`. Then choose the option that matches what you want:

```sh
dalo resolve adopt <id>              # copy it to the local source; leave original in place
dalo resolve adopt <id> --replace    # also replace this directory with a Dalo link
dalo resolve keep <id>               # retain it unmanaged at this target slot
```

Adoption is audited and makes a local snapshot, so it no longer follows the old
installer or upstream. Its dry-run does not create that local skill for a
following sync preview. Applying adoption can make the local copy win over a
same-named managed source across other linked agents. Review the adoption audit
and exact copy or replacement effect, apply only the choice you intended, then
inspect status and preview the full store sync before any further target
changes. Without `--replace`, the original stays in place and may continue
blocking that target slot. `keep` records the unmanaged choice; the managed
skill remains unavailable at that occupied slot. A foreign symlink is not an
adoptable directory: preserve it and use the migration guidance for foreign
entries only when that handover is explicitly requested. Sync has no per-target
filter.

## Status Codes

Human `status` output opens with `needs you`: every pending approval, occupied
target slot, security block, unreadable or dirty tracking source, and change
waiting for sync, each with the command that clears it. A dirty tracking source
appears there because the next `sync` stops on it; `status --check` does not
count it, while `doctor --check` reports it as `dirty_source`. The codes below
are the ones JSON reports and the detail sections name.

### Resolver Diagnostics

These appear in `status.resolution.diagnostics` and in related text output.

| Code | What it means | Recovery |
| --- | --- | --- |
| `pending_approval` | A would-be winner is held until locally approved. | Run `dalo approve skill <source-id>:<skill>`, trust the source, or leave it pending. |
| `local_override` | A local skill wins over another managed source for the same slot. | No action required if intentional. Rename/remove the local skill if the team/catalog skill should win. |
| `shadowed` | A lower-priority managed skill lost to another managed skill with the same slot. | No action required if expected. Adjust source priorities or rename one skill if the loser should be active. |
| `required_expanded` | A selected catalog skill pulled in a same-catalog dependency through `requires`. | No action required if the dependency is expected. Review the dependency before syncing. |
| `cross_source_require` | A `requires` entry points at another source. Dalo reports it but does not auto-install across sources. | Select or add the dependency explicitly, or change the skill metadata to use a same-source requirement. |
| `required_blocked` | A skill was held back because a required closure cannot be linked. | Use the closure block reason below to fix the dependency, approval, shadowing, or target conflict. |
| `undeclared_project_skill` | A project store resolved a skill outside `dalo-project.toml`'s selectors and their required closure, for example after a global command such as `dalo --store <project>/.dalo source select` changed the store's selection outside project scope. Dalo holds it back and does not link it. | Run `dalo install` to restore the declared selection. To deliver the skill, add it to the declaration through review with `dalo project update <source> --skill ...`. |
| `blocked_winner_alternate_available` | A higher-precedence winner was blocked by its required closure while an approved lower-precedence alternate for the same slot remains shadowed. This advisory does not auto-promote the alternate or itself make `--check` fail; the related `required_blocked` diagnostic does. | Resolve the winner's blocked requirement(s), or give the approved alternate higher precedence with a lower `dalo source priority` value. |
| `legacy_bare_approval` | An older skill approval names only the skill and is no longer accepted because it is ambiguous across sources. | Re-grant it with `dalo approve skill <source-id>:<skill>` as suggested by the diagnostic. |
| `audit_failed` | Dalo could not complete the security audit for one active skill. The owning source is degraded and existing owned links are preserved until the audit succeeds. | Inspect `status.audit_failures`, restore the reported path or permissions, then rerun `dalo status` or `dalo sync`. |

### Required-Closure Block Reasons

These appear in `status` under `blocked skills`.

| Reason | What it means | Recovery |
| --- | --- | --- |
| `missing` | The required reference exists in no enabled source. | Add/select the required skill, enable its source, or remove/fix the `requires` entry. |
| `pending approval` | The required skill exists but is not approved. | Approve the required skill or its source/owner. |
| `shadowed but not satisfied` | The required skill is shadowed by a different winner. | Adjust priorities, rename skills, or require the winner instead. |
| `blocked by a same-name target entry` | The required skill would be blocked by an unmanaged target entry. | Adopt, replace, rename, or keep the unmanaged entry. |
| `unlinked` | The required skill exists but is otherwise not linkable. | Inspect `dalo status` and resolve the related unlinked/blocking reason first. |

### Unlinked Skills

| Reason | What it means | Recovery |
| --- | --- | --- |
| `shadowed` | Another managed source won the same slot name. | No action required if expected. Change source priority, remove/rename one skill, or select a different catalog skill if the loser should win. |

### Lock Drift

Lock drift compares the previous `lock.toml` with the current live resolution.
JSON reports every item in `lock.drift[]`, and `status --check` fails on any of
them. Human output separates two kinds:

- **Waiting for sync.** A source, active or shadowed skill, pending approval, or
  plugin appeared or disappeared since the last sync. That is what adding,
  selecting, approving, or removing content produces, and the next `sync` simply
  records it. When every item is of this kind, `status` prints a
  `waiting for sync:` section that names each subject and what changes, and
  `status --check` reports, for example,
  `check failed: 1 skill waiting for sync (run: dalo sync)`. A skill that now
  waits for approval is waiting for approval, not for sync: it is listed once
  under `needs you` with its `dalo approve skill` command and under
  `pending approval`, and it is left out of the waiting-for-sync count.
- **Lock drift.** Something the lock recorded moved underneath it: a source
  commit or inventory directory, a delivered artifact, a target slot, or a
  plugin's state. When any item is of this kind, `status` keeps the
  `lock drift:` section with every item's code, subject, and message.

| Code | Status shows | What it means | Recovery |
| --- | --- | --- | --- |
| `source_commit_changed` | lock drift | A source commit changed since the lock was written. | Review source changes, then run `dalo sync` to write a fresh lock. |
| `source_subpath_changed` | lock drift | A source's configured inventory directory differs from the lock. | Review the directory change and its skills, then run `dalo sync` to write a fresh lock. |
| `source_removed` | waiting for sync | A source from the lock is no longer configured. | Run `dalo sync` to reconcile, or restore the source config. |
| `source_added` | waiting for sync | A new source is configured but absent from the lock. | Run `dalo sync` after reviewing the source. |
| `active_removed` | waiting for sync | A previously active skill is no longer active. | Review why it disappeared, then run `dalo sync` if expected. |
| `active_added` | waiting for sync | A skill is now active but was not active in the lock. | Review the skill and approvals, then run `dalo sync`. |
| `unlinked_removed` | waiting for sync | A previously unlinked skill is no longer unlinked. | Usually no action; run `dalo sync` if the new resolution is expected. |
| `unlinked_added` | waiting for sync | A skill is now unlinked. | Inspect the reason, usually shadowing, then adjust priority/selection/name if needed. |
| `pending_approval_removed` | waiting for sync | A previously pending skill is no longer pending. | Usually no action; run `dalo sync` if the new resolution is expected. |
| `pending_approval_added` | pending approval | A skill now needs approval. | Approve it or leave it pending. |
| `skill_delivery_changed` | lock drift | A provider mapping, manifest provenance, or delivered-artifact fingerprint changed. | Review the source and delivery change, then run `dalo sync` if it is expected. |
| `skill_materialization_changed` | lock drift | A skill's materialized target slot changed without changing its source identity. | Review the skill name and target mapping, then run `dalo sync` if the new slot is expected. |
| `plugin_added` | waiting for sync | A selected plugin appeared in the live canonical graph. | Review the plugin and its source, then run `dalo sync` if it is expected. |
| `plugin_removed` | waiting for sync | A previously selected plugin left the live canonical graph. | Review the plugin selection and source configuration, then run `dalo sync` if the removal is expected. |
| `plugin_changed` | lock drift | A plugin package, closure, state, origin, or member outcome changed. | Review the plugin source and dependencies, then run `dalo sync` if the change is expected. |

### Inventory Warnings

| Code | What it means | Recovery |
| --- | --- | --- |
| `malformed_frontmatter` | `SKILL.md` frontmatter could not be parsed. | Fix the YAML frontmatter fences and fields, then rerun `dalo status`. |
| `invalid_slot_name` | Frontmatter `name` or folder name is not a portable slot name. | Rename the folder or frontmatter `name` to a lowercase portable token. |
| `duplicate_slot_name` | One source contains multiple skills with the same slot name. | Rename one skill or split the source. |
| `unreadable_path` | Dalo could not read a skill path. | Fix filesystem permissions, broken links, or the source checkout. |
| `skipped_symlink` | Dalo skipped a symlinked directory or an out-of-tree `SKILL.md` metadata symlink to keep source discovery and skill identity inside a bounded checkout. | Replace it with a real in-tree path, or remove the symlink. In project scope, unrelated symlinks are ignored only when the declared skill selection and its required closure were fully inventoried. |
| `invalid_binary_declaration` | A `binaries` declaration in `SKILL.md` frontmatter is invalid, so the skill was dropped. The message names the binary id and the rule it breaks. | Correct the declaration named in the warning (id, repo, tag, platform key, asset name, or 64-character lowercase SHA-256), then rerun `dalo status`. |
| `invalid_delivery` | The skill's `DELIVERY.toml` or a provider artifact it names is invalid or unsafe, so the skill was dropped. The message names the problem. | Fix `DELIVERY.toml` as described in [`DELIVERY.toml` Provider Builds](reference.md#deliverytoml-provider-builds), then rerun `dalo status`. |

For a local source, make the repair in its local source path. For Git-backed
team or catalog sources, do not edit Dalo's managed checkout: fix the upstream
repository, push the change, then run `dalo sync`.

### Agent Inventory Warnings

These appear in `status.agent_inventory_warnings` and `dalo agent list`, and
they make `dalo status --check` fail. The JSON `code` field and the label in
text output differ: match on the JSON code in scripts.

| JSON `code` | Text label | What it means | Recovery |
| --- | --- | --- | --- |
| `invalid_package` | `invalid_agent_package` | `AGENT.md` is malformed, misses required frontmatter such as `schema_version: 1`, or exceeds a safety bound. | Fix the frontmatter and package layout, then rerun `dalo status`. |
| `unsafe_package_entry` | `unsafe_agent_package_entry` | The package contains a symlink or unsupported special filesystem entry. | Replace it with a real in-tree file or directory. |
| `duplicate_slot_name` | `duplicate_agent_slot_name` | Two packages in one source declare the same canonical agent name. | Rename one package or split the source. |
| `unreadable_path` | `unreadable_agent_path` | Dalo could not read an agent package or one of its entries. | Restore the checkout or fix permissions, then rerun `dalo status`. |

### Plugin Inventory Warnings

These appear in `status.plugin_inventory_warnings` and in the text output of
`dalo status`, and they make `dalo status --check` fail. The plugin is left out
of the inventory until the warning is fixed. As with agent warnings, match on
the JSON code in scripts.

| JSON `code` | Text label | What it means | Recovery |
| --- | --- | --- | --- |
| `invalid_package` | `invalid_plugin_package` | `PLUGIN.toml` has an invalid schema, identity, or reference, or the package exceeds a safety bound. | Fix the manifest named in the message, then rerun `dalo status`. |
| `unsafe_package_entry` | `unsafe_plugin_package_entry` | The package contains a symlink or unsupported special filesystem entry. | Replace it with a real in-tree file or directory. |
| `duplicate_stable_id` | `duplicate_plugin_stable_id` | Two valid packages declare the same stable plugin identity. | Change `plugin.id` in one `PLUGIN.toml`, or remove it there, or split the source. Renaming the directory or `plugin.name` does not clear the warning. |
| `unreadable_path` | `unreadable_plugin_path` | Dalo could not read a plugin package or one of its entries. | Restore the checkout or fix permissions, then rerun `dalo status`. |
| `unsupported_active_component_schema` | `unsupported_active_component_schema` | A tool or hook descriptor uses a schema version this Dalo does not support (only `1` is). | Use descriptor `schema_version = 1`, or upgrade Dalo if the plugin needs a newer descriptor schema. |

### Target Scan Warnings

| Code | What it means | Recovery |
| --- | --- | --- |
| `unreadable_target_dir` | A linked target directory or child entry could not be scanned. | Fix permissions or remove the unreadable entry, then rerun `dalo status` or `dalo doctor`. |

### Sync Operations

`dalo sync --json` reports materialization operations.

| Kind/status | What it means | Recovery |
| --- | --- | --- |
| `create` / `applied` | Dalo created an owned symlink. | No action. |
| `relink` / `applied` | Dalo moved an owned symlink to the desired store path. | No action. |
| `remove` / `applied` | Dalo removed a no-longer-desired owned symlink. | No action. |
| `drop_record` / `applied` | Dalo dropped stale ownership state without touching a real entry. | No action unless the skill should be linked again; then run `dalo sync`. |
| `conflict` / `blocked`, reason says a real entry or foreign symlink occupies the slot | Dalo refused to touch unmanaged or foreign content. | Adopt, keep, rename, or remove the blocker, then rerun `dalo sync`. |
| `conflict` / `blocked`, reason contains `source <id> scan degraded` | Dalo preserved a recorded owned link because its source could not be scanned safely. | Restore or re-clone the source checkout, or run `dalo source remove <id>`. Leave the preserved target link in place. |
| any kind / `planned` | `--dry-run` showed what would happen. | Rerun without `--dry-run` if the plan is correct. |
| any kind / `existing` | The filesystem already matched the desired state. | No action. |

### Catalog Drift

| Code | What it means | Recovery |
| --- | --- | --- |
| `new_available` | Upstream added an unselected catalog skill. | Inspect/select it if wanted. |
| `selected_changed` | A selected skill changed content or metadata upstream. | Review `dalo --dry-run source refresh <id> --advance`, then apply the reviewed pin. |
| `selected_moved` | A selected skill moved but still has a stable ID. | Review the advance plan. A real advance canonicalizes the selection to the stable ID and relinks owned targets transactionally. |
| `selected_removed` | A selected skill no longer exists upstream. | Unselect it, restore it upstream, or keep the old pin until resolved. |

### Instruction Block Drift

A global pack is listed under `global instruction packs` by
`dalo instructions list` and is recorded in `config.toml`; `dalo sync` delivers
it to every linked target. A binding is listed under `scoped bindings`: a pack
enabled for one explicit file or for a `--target` list. Remove a global pack
with the command that takes no file, because the next sync restores a block
that a file-specific command removes from a linked target's instruction file.
To restore or re-render one block, name its file:
`dalo instructions enable <pack> <file>` touches only that file, so edits in
the pack's other files stay, and it keeps the binding a global or `--target`
one. `dalo status` and `dalo doctor` print the exact command for each block.

| Kind | What it means | Recovery |
| --- | --- | --- |
| `missing` | The target file or managed block is missing. | Restore it with `dalo instructions enable <pack> <file>`. This works while another block of the pack waits for sync or the target is disabled, where `dalo instructions reconcile` can refuse. If the pack is no longer wanted, disable it: `dalo instructions disable <pack>` for a global pack, `dalo instructions disable <pack> <file>` for a binding. |
| `malformed` | Managed block markers are duplicated, reversed, unreadable, or ambiguous: a marker shares its line with other text, the block holds anything that looks like a Dalo marker, such as a damaged `<!-- dalo:en style -->` or a `dalo:end` in another letter case, or the end marker sits inside a code fence, including one in a list item or block quote, that opens within the block and closes after it. A block that is exactly what `lock.toml` recorded, or what the pack renders now, is never `malformed` because of a code fence. | Repair the markers by hand so each sits alone on its own line with only the block between them, or delete the block by hand, then run `dalo sync`. No command rewrites or removes a block in any of these cases: `dalo instructions enable` refuses, and `dalo instructions disable` drops only the lock entry and leaves the file untouched. Commands that remove a block also compare its text with the render hash recorded in `lock.toml`, which treats CRLF and LF line endings alike and every other byte as is, so a block whose end marker you deleted outright is never removed. `dalo instructions enable <pack> <file>`, which discards edits on purpose, and `dalo instructions adopt` rely on the markers alone: if the exact end marker appears again later on a line of its own outside a code fence, they take that line as the block's end, so quote marker text only inside code fences or inline code. |
| `stale` | The block exists but no longer matches the pack body. | If the pack itself changed (an edited local pack file or an updated team source), `dalo sync` refreshes the block. If the block was edited in the instruction file, `dalo sync` stops until you decide. To keep the edit of a team or catalog pack, preview `dalo --dry-run instructions adopt <source:pack> <file>`, then run it without `--dry-run`; `adopt` refuses when `local/instructions/<pack>.md` already exists, and `status` and `doctor` then name no adopt command, so copy the edited text out by hand. To keep the edit of a local pack, copy it into `local/instructions/<pack>.md`. To discard the edit, run `dalo instructions enable <pack> <file>` for that file; `dalo instructions enable <pack>` without a file re-renders every file of the pack and would overwrite edits in the others too. An edited block of a global pack that `dalo instructions disable <pack> <file>` left in place has no lock entry, so sync no longer restores it there and stops on it instead; `status` reports it as `untracked`. Keep the edit by copying it into the pack, then run `dalo sync`; discard it with `dalo instructions enable <pack> <file>`; delete the block by hand, then run `dalo sync`, which renders the pack there again; or stop delivering the pack everywhere with `dalo instructions disable <pack>`, which leaves the edited block in place. |
| `source_missing` | The active lock entry points to a pack that cannot be read. | Restore the pack file or its source, or disable the pack: `dalo instructions disable <pack>` for a global pack, `dalo instructions disable <pack> <file>` for a binding. Dalo still finds an edit by the render hash recorded in `lock.toml`, and disabling never removes an edited block: it stays in place, edits included, and `status` names its file. Delete it by hand if you want it gone. |

### Blocks of Removed Targets

When you remove a target from `[[targets]]` in `config.toml` by hand, the next
`dalo sync` removes its skill links but never removes the blocks of global
instruction packs from its instruction file. The lock cannot always tell a
block Dalo delivered for a global pack from one you requested with `--target`
or for the file itself, so sync leaves each such block and its lock entry in
place, stops refreshing it, and reports `instruction left_in_place`. A block
whose file another linked target still uses stays maintained as before.

`status` lists an orphaned block under `needs you`, `next` points at it, and
`doctor` reports `instruction_block_orphaned` as a warning. An unedited
orphaned block does not make `status --check` fail, even after its pack
changes; an edited, missing, or damaged one still counts as instruction block
drift there, as before. Only you decide what happens to the block. Choose one:

- Keep the text without Dalo: delete the two Dalo marker lines around it,
  then run `dalo instructions disable <pack> <file>` to drop the lock entry.
- Remove the block: `dalo instructions disable <pack> <file>`. Disabling never
  removes an edited block, so delete an edited one from the file by hand first,
  then run the same command to drop the lock entry.
- Keep the block managed as a file binding that sync refreshes:
  `dalo instructions enable <pack> <file>` re-renders it, discarding edits.
- Drop the pack everywhere: `dalo instructions disable <pack>` removes it
  from `[instructions].global` and disables its orphaned blocks with its other
  global blocks. An edited block stays in place, edits included.

If the block's markers are damaged or ambiguous, `status` offers only a manual
repair: delete the block or fix its markers by hand, then run
`dalo instructions disable <pack> <file>`.

If the orphaned block's file is the same file as another binding's of the
same pack, for example because the removed target's file is now a link to a
project file you bound with `dalo instructions enable <pack> <file>`, `status`
offers no command: any command that names the file would also remove or
re-render the other binding's block and drop its lock entry. Leave it, since it
never stops sync, or make the removed target's file a file of its own, for
example by removing the link, then run `dalo status` again: once the files are
separate it offers the commands for the orphaned entry, such as
`dalo instructions disable <pack> <file>`. `dalo target unlink <id>` is the
command that removes a target together with its global blocks.

When the orphaned entry is recorded for the very path of another binding, for
example a project file the removed target's file already linked to when the
pack was enabled, there is no link to remove: `status` only suggests leaving it.
The entry never stops sync, and the other binding keeps the block current.

## Doctor Findings

Doctor includes `ok` and `info` codes as well as warnings/errors. Codes not listed as requiring action are informational. Text output prints every error, warning, and info finding; `ok` findings are counted in the summary line and listed in full with `--json`.

| Code | Severity | Recovery |
| --- | --- | --- |
| `store_missing` | error | Run `dalo init` or pass the right `--store`. |
| `store_layout_missing` | error | Run `dalo init` to recreate missing store paths. |
| `config_invalid` | error | Fix `config.toml` or restore it from version control/backups. |
| `state_invalid` | error | Run `dalo init`; corrupt state is backed up and regenerated. Relink targets afterward if needed. |
| `lock_invalid` | error | Inspect and repair `lock.toml`, or restore a known-good backup before running `dalo sync`. Do not remove it: it is the sole record of active instruction packs and their managed target blocks. |
| `source_lock_invalid` | error | Inspect or restore `source-lock.toml`; do not sync until the intended catalog pins are understood. |
| `source_provenance_mismatch` | error | Restore the intended catalog checkout. For a direct catalog, review `dalo --dry-run source refresh <id> --advance` before intentionally advancing its pin; for a manifest catalog, compare `dalo source list` with the declaring team's `dalo.toml`, then run `dalo sync`. |
| `team_catalog_selector_unresolved` | warning | A team catalog's `skills` filters match no skill, or name two different skills, in its checkout or in the candidate the last sync fetched, so sync skips that catalog: a synced catalog keeps its previous selection, a new one is not added. Fix the filters in the team repository with `dalo team catalog skills <id> <filter>...`, push `dalo.toml`, then run `dalo sync`. |
| `team_catalog_record_invalid` | warning | `team-catalog-failures.toml` is not a readable Dalo record (for example a symlink, a FIFO, or an unknown schema version), so Dalo neither trusts nor replaces it. Move it aside, then run `dalo sync`. |
| `team_catalog_not_synced` | warning | A team manifest declares a catalog that no sync has added. Run `dalo sync`; if it reports a `degraded team catalog`, fix the reported filter in the team's `dalo.toml`. |
| `source_store_debris` | warning | Inspect and remove the reported unconfigured source content or interrupted-operation directory when it is no longer needed. |
| `approvals_invalid` | error | Fix `approvals.toml`; doctor suppresses approval-dependent warnings while it is invalid. |
| `git_missing` | error | Install Git and ensure `git` is on `PATH`. |
| `local_git_missing` | error | Run `dalo init` to restore the local source Git repository. |
| `target_missing` | warning | Recreate the directory or run `dalo target link <target> [path]`. |
| `cloud_synced_target` | warning | Prefer a non-cloud-synced target path if sync software interferes with symlinks. |
| `foreign_owned_symlink` | error | Run `dalo resolve remove-owned <id>`. |
| `broken_owned_symlink` | error | Run `dalo resolve remove-owned <id>`, then `dalo sync` if it should be recreated. |
| `owned_path_real_entry` | error | Run `dalo resolve remove-owned <id>`; the real entry stays in place and the command reports `blocked_real_entry` with exit `1` while still dropping the record. See [Fast Recovery Paths](#fast-recovery-paths). |
| `missing_owned_symlink` | warning | Run `dalo resolve remove-owned <id>`, then `dalo sync` if needed. |
| `owned_symlink_repointed` | warning | Run `dalo sync` to restore the recorded store path. |
| `dirty_source` | error for team/catalog, warning for local | The checkout has local edits to tracked files (untracked files such as `.DS_Store` no longer count). Commit, stash, discard, or intentionally keep them. |
| `insecure_git_transport` | warning | The source URL uses unencrypted `git://`, so its content can be altered in transit. Remove the source and add it again with an `https://` or `ssh://` URL, then run `dalo sync`. |
| `source_missing` | error | The enabled source's checkout is missing from disk or could not be read. Restore/re-clone it (or fix its permissions), or run `dalo source remove <id>`. For a catalog a team's `dalo.toml` declares, restore the team checkout if it is missing too, then run `dalo sync`, which clones the catalog again. |
| `source_inventory_degraded` | error | For listed inventory warnings, follow the reported repair hint and then run `dalo sync`. If the inventory could not be scanned at all, inspect the reported source path and error, restore its checkout or permissions, and rerun `dalo doctor`; `dalo status` provides detail but is not itself a repair. Existing links are preserved until the source can be scanned safely. |
| `skill_command_missing` | warning | Install the command named in the finding (the skill's `compatibility` text usually says how), or ignore it if you do not need that part of the skill; rerun `dalo doctor`. |
| `pending_approval` | warning | Add the needed approval or leave the skill pending. |
| `required_closure_blocked` | warning | Resolve the closure block reason shown in the message. |
| `security_audit_blocked` | error | An active skill has an unaccepted high/critical audit finding; `sync` will refuse to link it. Review with `dalo audit <ref>` and accept the risk or remove/replace the skill. |
| `security_audit_failed` | warning | An active skill's deterministic security audit could not be completed (for example unreadable content). Investigate with `dalo audit <ref>`. |
| `tool_pending_approval` | warning | Review the exact tool contract, then run the reported `dalo approve tool <source-ref>` command. |
| `tool_hash_drift` | error | Inspect the changed contract with the reported `dalo tool audit <source-ref>` command. Approve it again only after review. |
| `tool_runtime_missing` | error | Install or restore the runtime named in the finding, then run `dalo status` to recheck the tool. |
| `tool_platform_mismatch` | warning | Use a platform supported by the tool contract, or change the selected plugin/tool configuration. |
| `tool_approval_revoked` | warning | Review the immutable tool bytes and run the reported `dalo approve tool <source-ref>` command if execution is still intended. |
| `tool_audit_failed` | error | Run the reported `dalo tool audit <source-ref>` command; repair the immutable staging or approval problem before using the tool. |
| `tool_ready` | ok | The tool's exact execution contract is approved and staged; no recovery is required. |
| `tool_staging_debris` | warning | After confirming no sync or approval is running, remove the reported `.tool-stage-*` directory; it was never approved or promoted. |
| `binary_pending_approval` | warning (info when the binary is `optional`) | Check the declared asset and digest in the reviewed skill, then run the reported `dalo approve binary <identity>` command. |
| `binary_hash_drift` | warning | The declared tag, repository, or digest changed since its last approval. Review the new declaration, then run `dalo approve binary <identity>` to approve it. |
| `binary_platform_unsupported` | warning (info when the binary is `optional`) | The skill declares no asset for this host, so nothing is downloaded. Run the skill on a supported host, or accept that it runs without the binary. |
| `binary_approval_revoked` | warning | The approval was revoked, but cleanup kept its verified bytes, so they remain staged. The revoke output names each kept entry as a `warning:` line; resolve that cause, then run `dalo approve binary <identity>` if the binary should run again. |
| `binary_audit_failed` | error | The staged bytes no longer match the pinned digest, or the approved binary is not staged and linked to its verified bytes. Run `dalo approve revoke binary <identity>`, then `dalo approve binary <identity>`. The second command re-verifies the staged bytes, and downloads and verifies the asset again when they are missing or altered. |
| `binary_ready` | ok | The binary is exactly approved, its verified bytes are staged, and `bin/<id>` links to them; no recovery is required. |
| `binary_staging_debris` | warning | After confirming no `dalo approve binary` is running, remove the reported `.binary-download-*` file; it was never verified or staged. |
| `binary_slot_conflict` | warning | Another skill declares the same binary id and owns `bin/<id>`, so this declaration is `blocked` and never exposed. Run the reported `dalo binary show <owner>` to see the owning declaration; to use this one instead, change the source priority or stop selecting the other skill, and then approve it. |
| `hook_pending_approval` | warning/error | Review the hook and its referenced tool. Run the reported `dalo approve hook <source-ref>` command when the hook itself is pending; also resolve any provider blocker in the finding. |
| `hook_hash_drift` | error | Inspect the changed contract with the reported `dalo hook show <source-ref>` command, then approve the reviewed hook again. |
| `hook_tool_unavailable` | error | Review and approve the referenced tool with the reported `dalo approve tool <source-ref>` command. |
| `hook_ready` | ok | The hook and its referenced tool are independently approved; no recovery is required. |
| `hook_provider_disabled` | warning | Enable hook projection for the reported provider/target, or keep the hook managed only if native projection is not required. |
| `hook_provider_unverified` | error | Dalo gates native hook projection on verified provider contract baselines (`codex` `0.175.0`, `claude` `2.1.337`, `antigravity` `1.5.27`) and accepts newer minor or patch releases within the same major version. Older releases or major version jumps are blocked so hook enforcement does not silently degrade. Install or update the reported provider runtime to a supported release, then run `dalo status`. |
| `hook_native_conflict` | error | Restore the Dalo-owned native sidecar or move conflicting provider content out of the reported target path. |
| `plugin_projection_blocked` | error | Run `dalo plan` and resolve the required component blocker before projecting the plugin. |
| `plugin_projection_conflict` | error | Restore the Dalo-owned native plugin link or move foreign provider content out of the target path. |
| `generated_delivery_invalid` | error | Inspect the reported generated cache path. Move a corrupt hash directory out of `generated/sha256`, then rerun `dalo sync` so the approved derivation can be rebuilt. |
| `generated_delivery_staging_debris` | warning | Inspect and remove the reported `.delivery-stage-*` directory after confirming no sync is running; staging debris was never activated. |
| `instruction_pack_topic_overlap` | warning | Rename topics or disable one overlapping pack if the overlap is not intended. |
| `instruction_block_drift` | warning | Re-render or disable the pack. |
| `instruction_block_orphaned` | warning | Sync leaves a removed target's block in place and no longer refreshes it; keep its text without Dalo, remove it, or keep it as a file binding. See [Blocks of Removed Targets](#blocks-of-removed-targets). |
| `autosync_installed` | ok | The native scheduler is installed and enabled. |
| `autosync_not_installed` | info | Install it with `dalo autosync install` if recurring synchronization is desired. |
| `autosync_disabled` | warning | Reinstall with `dalo autosync install`, or remove stale metadata with `dalo autosync uninstall`. |
| `autosync_executable_missing` | warning | The executable path recorded during installation is missing or no longer executable. Reinstall with `dalo autosync install` from a persistent launcher. |
| `autosync_run_blocked` | warning | Inspect `dalo autosync status`, resolve its recorded reason, and retry. |
| `autosync_run_stale` | warning | A run is still `running` long after it started; it was likely interrupted. Trigger a fresh `dalo sync` or wait for the next schedule. |
| `autosync_state_invalid` | error | Run `dalo autosync uninstall` to quarantine malformed or newer-schema `autosync.toml` and clean reconstructed scheduler artifacts, then reinstall. Repair or remove malformed `autosync-run.toml` separately. |
| `unreadable_target_directory` | warning | Fix permissions or remove unreadable entries. |
| `unmanaged_same_name_blocker` | error | Adopt, keep, rename, or remove the unmanaged blocker. |
| `stale_protected_skill` | warning | Relink the target if it moved, or remove the stale marker with the suggested `dalo resolve unkeep` command. |
| `protected_skill_kept` | info | The unmanaged slot was intentionally kept; no recovery is required. |
| `assistant_external` | info | A Dalo skill that another installer or another store owns occupies a known agent slot, so this store keeps its own bundle out of the way. In a custom or project store this is usually the global store's companion, and normal commands do not repeat it. Inspect it with `dalo assistant status`; no recovery is required unless you want this store to deliver its own copy. |
| `schema_migration_pending` | info | A file written by an older Dalo is read at the current schema. A `config.toml` below schema version 3 keeps its old schema through ordinary config writes until you run `dalo --dry-run migrate-v2` and then `dalo migrate-v2`. Other files are rewritten the next time Dalo writes them. See [the FAQ entry](#i-upgraded-and-doctor-reports-schema_migration_pending) and [Upgrade and downgrade](compatibility.md#upgrade-and-downgrade). |
| `legacy_approval_record` | warning | An approval record predates source-qualified approvals, so it cannot prove which source was approved and is not honored. Review the skill, then run the reported `dalo approve skill <source-id>:<skill>` command. |
| `store_exists`, `store_layout_ok`, `config_ok`, `state_ok`, `lock_ok`, `source_lock_ok`, `approvals_ok`, `git_available`, `local_git_ok`, `target_exists`, `duplicate_target_directory`, `owned_symlink_ok`, `source_clean`, `source_provenance_ok`, `skill_commands_available` | ok/info | No recovery required. |

## FAQ

### Do I need a team repository to use Dalo?

No. Every store has a private local source under `local/skills/`, and a public
catalog works without any repository of your own: add it, select the skills you
want, approve them, and sync. The
[getting started guide](getting-started.md#pick-your-starting-point) lists the
starting points, including one for skills that already sit in an agent folder.
A team repository becomes useful once a second person or machine should resolve
the same set.

### Can I move skills I installed with skills.sh to Dalo?

For a project with a version 1 `skills-lock.json`, yes:

```sh
dalo migrate skills-sh
```

The default is a preview. Dalo compares every installed copy with its recorded
source, and `--apply` writes nothing unless every entry verifies: a local edit
or an upstream change blocks the migration instead of being overwritten. See
[Migrate a skills.sh project](projects.md#migrate-a-skillssh-project) for what
is imported, what is backed up, and the approval steps that follow.

Globally installed skills are not imported by that command, and Dalo never
overwrites them. A real skill directory can be adopted with
`dalo adopt <skill>`; a symlinked install needs a deliberate handover, which
the [Dalo assistant](assistant.md) can plan with you.

### Why did `sync` not overwrite my folder?

Dalo treats real folders in target directories as user/project content. Use `dalo adopt <id>` to copy the folder into the local source, `dalo adopt <id> --replace` to replace it with an owned symlink, or `dalo resolve keep <id>` to leave it intentionally unmanaged without failing checks. Undo that decision with `dalo resolve unkeep <target>:<slot>`.

### How do I approve a pending skill?

Review the reported source-qualified skill, then run:

```sh
dalo approve skill <source-id>:<skill>
```

Use `dalo approve list` to inspect existing rules and [the user reference](reference.md#dalo-approve) for broader source, author, and organization scopes. Rerun `dalo status` before syncing.

### How do I recover from a security-audit block?

An audit block means deterministic or optional semantic review found an
unaccepted `high` or `critical` risk. Semantic review is optional and can add
findings, but a review with no additional findings is not an approval or safety
guarantee. This applies to trusted team sources too:
trust removes the catalog-style approval requirement, but it never bypasses the
security gate.

Inspect the exact source-qualified skill first:

```sh
dalo audit <source-id>:<skill>
```

If the behavior is expected and you accept the risk, record a specific reason:

```sh
dalo audit <source-id>:<skill> --accept-risk "reviewed pinned installer"
```

For a catalog skill that still needs approval, combine both decisions:

```sh
dalo approve skill <source-id>:<skill> \
  --accept-risk "reviewed pinned installer"
```

Then rerun `dalo sync`. Acceptance is bound to the source, exact content,
engine versions, coverage, and findings; a relevant change invalidates it and
requires a fresh review.

The [security overview](security.md) explains which findings block, what the
optional reviewer adds, and what an accepted risk does and does not mean.

### Can Dalo manage my repository's `.claude/skills`?

Yes. Use a [project installation](projects.md): commit a `dalo-project.toml`
that pins sources to exact commits, and `dalo install` restores those skills
into the repository's own agent folders from an isolated `.dalo/` store. A
teammate who clones the repository runs the same command. Project scope shipped
in Dalo 1.1 ([#851](https://github.com/sebastian-software/dalo/issues/851)).

```sh
dalo --project . init   # writes dalo-project.toml
dalo install            # restores the pinned skills, in this and every clone
```

Sources are added with `dalo project add`; the guide walks through its preview,
the apply step, and the local approvals. A team that reviews the declaration in
pull requests can let it approve the selection with `approval = "declaration"`,
so fresh clones and worktrees install without per-skill approvals; see
[Approval modes](projects.md#approval-modes).

The older alternative is a per-machine recipe: redirect a target of your
existing store at a folder inside the repository. It needs no definition file,
but nothing in the repository records it.

Point targets at the repository's own agent folders. This sequence was verified
against the 1.0 binary:

```sh
dalo init
dalo target link claude /path/to/repo/.claude/skills
dalo target link generic /path/to/repo/.agents/skills
dalo sync
ls -la /path/to/repo/.claude/skills
ls -la /path/to/repo/.agents/skills
```

`sync` reports `synced: 1 skill across 2 targets`, and both directories hold one
symlink per active skill pointing into the store. Use the project path of the
agent you care about from [the support matrix](agents.md#support-matrix):
`.claude/skills` (Claude Code), `.agents/skills` (Codex, OpenClaw),
`.opencode/skills` (OpenCode), `.hermes/skills` (Hermes).

Caveats:

- **One path per target ID.** `dalo target link generic <path>` a second time
  prints `updated target generic -> …` and replaces the first path; it does not
  add a target. Two folders in one repository therefore need two different
  target IDs — for example `claude` and `generic` above — and a second
  repository has no ID left. Pointing `claude` at a repository also removes the
  link to your own `~/.claude/skills`.
- **Per-machine, not per-repository.** The target is recorded in the store's
  `state.toml`. A teammate who clones the repository, or you on a second
  machine, must run the same `target link` commands again. Nothing in the
  repository records the binding.
- **Do not commit the symlinks.** After `sync`, `git status` in the repository
  reports `?? .claude/` and `?? .agents/`. The links point at absolute store
  paths and are meaningless on another machine, so ignore them:

  ```gitignore
  /.claude/skills/
  /.agents/skills/
  ```

- **`dalo target detect` does not link project folders.** It scans the
  user-level paths. When the working directory holds `.claude/skills` or
  `.agents/skills` that no linked target covers, it prints one informational
  line pointing at this recipe.

Undo the redirection by linking the target back to its default path, for example
`dalo target link claude` with no path argument, or drop it with
`dalo target unlink generic`.

### How do I recover from a dirty team source?

Go to the checkout shown by `dalo doctor`, or by the `inspect:` line under `needs you` in `dalo status`, then commit, stash, or discard the edits with normal Git commands. Dalo does not decide this for you because the edits may be user or agent work.

### I upgraded and doctor reports `schema_migration_pending`

For `config.toml`, preview `dalo --dry-run migrate-v2` and review the planned
targets and instruction packs. Run `dalo migrate-v2` when you are ready.
Changing a setting or adding a source leaves the schema unchanged.

Run `dalo sync` for pending lock, state, and instruction-block updates.
`source-lock.toml` updates on the next `source select`, `source unselect`,
or `source refresh`. These findings are informational and do not fail
`doctor --check`. See [Upgrading Dalo](upgrading.md).

### My script uses a flag Dalo no longer accepts

Each removed spelling produces clap's ordinary unknown-argument error, and
clap's "a similar argument exists" hint can name an unrelated flag. Replace the
spelling with the supported form below.

Removed in 2.0, without aliases (see [Upgrading Dalo](upgrading.md)):

| Removed spelling | Replacement |
| --- | --- |
| `promote <skill> --target <team>` | `promote <skill> --to <team>`. Clap suggests `--store`, which is wrong; `--target` now only names agent targets. |
| `source add ... --subpath <dir>` | `source add ... --path <dir>` |
| `team catalog add ... --version <rev>` | `team catalog add ... --ref <rev>` |

Removed before 1.0, when the 1.0 line froze the supported spellings:

| Removed spelling | Replacement |
| --- | --- |
| `--yes` (global no-op) | Nothing. The flag never confirmed anything; drop it. |
| `audit --agent <reviewer>` | `audit --reviewer <reviewer>` |
| `source select <id> --unselect <skill>...` | `source unselect <id> <skill>...` |
| `--refresh` (audit, adopt, approve skill, resolve adopt) | `--refresh-audit` |

### How long should `sync` take?

Measured numbers for a store of 10 sources and 200 skills, and the caveats that
come with them, are in
[Designed scale and performance envelope](compatibility.md#designed-scale-and-performance-envelope).
If your own `sync` is much slower than that, the usual cause is network round
trips: a no-op `sync` still fetches every tracking team source. `dalo status`
and `dalo doctor` never fetch, so use them in a shell prompt or a watch loop.

### How do I remove Dalo completely?

Use the uninstall guide: [Uninstall Dalo](uninstall.md).

### Is native Windows or my agent coming?

Remaining proposals are tracked in
[open feature issues](https://github.com/sebastian-software/dalo/issues?q=is%3Aissue+is%3Aopen+label%3Atype%3Afeature),
including native [Windows](https://github.com/sebastian-software/dalo/issues/830)
and [more verified agent adapters](https://github.com/sebastian-software/dalo/issues/831).
Priority follows demand, so react to the issue you care about or describe your
case in a comment. Issues marked `help wanted` welcome community contributions.
For a usage question instead, use
[Discussions Q&A](https://github.com/sebastian-software/dalo/discussions/categories/q-a).
