# ADR 0016: Registry Package Layout and Foundational Contracts

Status: Accepted  
Date: 2026-12-16  
Source: [Issue 962](https://github.com/sebastian-software/dalo/issues/962), [Epic 949](https://github.com/sebastian-software/dalo/issues/949), [Issue 964](https://github.com/sebastian-software/dalo/issues/964)

## Context

Dalo distributes skills and instruction packs through Git repositories (`local`,
`team`, and `catalog` sources). Teams that publish versioned skills through npm
or private npm-compatible package registries need immutable tarball artifacts,
SemVer range resolution, exact artifact-bound approvals, and cryptographic
provenance verification without running package manager install scripts or
pulling arbitrary npm dependency trees.

Before metadata fetching, provenance verification, tarball staging, and
resolver activation are implemented in follow-up increments
([#963](https://github.com/sebastian-software/dalo/issues/963)–[#967](https://github.com/sebastian-software/dalo/issues/967)),
Dalo needs a small, shared contract and an unambiguous package layout so those
increments can proceed independently without disturbing existing Git sources or
the Dalo 2.0 declarative store model ([ADR 0014](0014-unified-agent-stack-and-declarative-store.md)).

## Decision

Dalo adopts an additive registry contract and a package layout compatible with
pnpm's established agent-skill packaging convention. Registry acquisition and
activation remain planned/foundational and explicitly blocked until the full
delivery gates ([#967](https://github.com/sebastian-software/dalo/issues/967))
land, and registry project activation remains blocked until
[#971](https://github.com/sebastian-software/dalo/issues/971).

### Package layout and `package.json` contract

- **pnpm-compatible one-level skill layout:** Following pnpm's established
  convention for agent skills in npm packages, skills live strictly one level
  under `skills/<directory>/SKILL.md`, where `<directory>` is a valid portable
  slot name. Nested skill paths below `skills/` are rejected. A plain skills
  package needs no `dalo` field in `package.json`.
- **Explicit instruction pack extension:** A package may ship a standing
  instruction pack at the package root as `INSTRUCTIONS.md`.
- **Optional versioned `package.json` `dalo` metadata:** A package may declare
  an optional `dalo` object in `package.json` with `schema_version = 1`
  (currently supporting optional `instructions` metadata for root
  `INSTRUCTIONS.md` and optional `skills` annotations referencing one-level
  `skills/<directory>` paths). Unknown `schema_version` values and unknown
  fields fail closed.
- **No lifecycle scripts and no npm dependency installation:** Packages defining
  `preinstall`, `install`, or `postinstall` in `package.json` `scripts` are
  rejected unconditionally. Dalo never runs npm install scripts and never
  installs npm `dependencies`.

### Source, selection, and multi-package identity

- `SourceKind::Registry` (`kind = "registry"`) sits beside `local`, `team`, and
  `catalog` in `config.toml` (schema version `4`). A registry source configures
  a normalized HTTPS `registry` base URL (default `https://registry.npmjs.org`),
  a `scope` and/or explicit `packages` list, optional `auth` credential
  reference (`env` var name or `.npmrc` lookup, never stored in lockfiles),
  optional `channel` dist-tag (default `latest`), optional `publisher_policy`,
  and typed package requests.
- One registry source may contain multiple package artifacts and chooses at most
  one active exact SemVer 2.0.0 version per package per source. Selected skill
  version constraints for the same package are intersected; an empty
  intersection blocks.
- Tarball artifacts never carry a synthetic Git commit. Locked artifacts carry
  normalized registry URL, package name, exact SemVer version, validated HTTPS
  tarball URL, and SRI integrity (`sha512`, `sha384`, or `sha256`).
- User-facing references remain `<source>:<skill>`. Locked selections retain
  the owning package name and package-relative path (`skills/<directory>` or
  `INSTRUCTIONS.md`) so multiple packages can share a source without losing
  package-to-skill identity. Duplicate skill or pack identities within one
  registry source are blocked rather than resolved by discovery order.

### Exact approvals, provenance, and trust freshness

- Registry authorization is exact: an approval in `approvals.toml` (schema
  version `2`) binds `source_id`, normalized `registry` URL, `package`, exact
  `version`, `integrity`, `member_kind`, `member_id`, and `member_path`.
  Content equality across versions does not transfer approval.
- Neither `trusted = true` nor broad `source`, `author`, or `org` approvals may
  activate a registry skill, instruction pack, or agent.
- Provenance verification is modeled with four distinct states: `verified`,
  `absent`, `invalid`, and `unverified`. Reading registry attestation fields is
  not verification (`unverified`), and `invalid` provenance always blocks
  rather than degrading to `absent`.
- Trust metadata freshness (`fresh` vs `stale`) is modeled separately from
  cryptographic verification, alongside TUF `TrustGeneration` metadata and a
  `ProvenanceVerificationReceipt` binding artifact bytes integrity, bundle
  digest, selected member identity/path, canonical publisher-policy digest,
  trust generation, and verifier identity.
- Fresh current-time TUF authentication is required for new approvals.
  Historical offline replay (`stale`) is allowed only for an unchanged, already
  authorized and previously verified exact artifact, member, publisher-policy,
  trust-generation, and verifier tuple.
- Project declaration approval remains governed by
  [ADR 0010](0010-project-declarations-as-approval-authority.md); registry
  project activation remains blocked until
  [#971](https://github.com/sebastian-software/dalo/issues/971).

### Persisted schema migrations and narrow seams

- Affected persisted schemas advance to their next unused versions while
  preserving all supported `1.x` and `2.0` stores and Git semantics:
  - `config.toml`: `version = 4` (reads `1`–`4`; rejects registry fields in `1`–`3`)
  - `source-lock.toml`: `schema_version = 4` (reads `1`–`4`; rejects `registries` in `1`–`3`)
  - `lock.toml`: `schema_version = 7` (reads `1`–`7`; rejects registry entries in `1`–`6`)
  - `approvals.toml`: `schema_version = 2` (reads `1`–`2`; rejects `registry_approvals` in `1`)
- Unknown future schema versions and ambiguous registry selections fail closed.
- `src/registry/` defines four narrow seams (`MetadataAcquisition`,
  `ArtifactPreparation`, `ProvenanceVerifier`, and `RegistryResolverInput`)
  without introducing a general source-backend framework.

## Consequences

- Downstream registry work ([#963](https://github.com/sebastian-software/dalo/issues/963),
  [#964](https://github.com/sebastian-software/dalo/issues/964),
  [#965](https://github.com/sebastian-software/dalo/issues/965), and
  [#966](https://github.com/sebastian-software/dalo/issues/966)) can implement
  against concrete, reviewed types and invariants in parallel.
- Existing `1.x` and `2.0` Git stores continue to open, migrate, and resolve
  without changes to Git semantics or Tier 1 JSON report contracts.
- Until [#967](https://github.com/sebastian-software/dalo/issues/967) enables
  the full delivery gates, registry sources fail closed across config
  validation, resolution, approvals, instructions, and `doctor`, and cannot
  activate through any existing trusted-source shortcut.
