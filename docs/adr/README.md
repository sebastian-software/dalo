# Architecture Decision Records

Accepted decisions that constrain further work on Dalo. Each record states the
context, the decision in present tense, and the consequences.

| ADR | Decision | Recorded from |
| --- | --- | --- |
| [0001](0001-project-language.md) | Project Language | — |
| [0002](0002-store-centered-skill-management.md) | Store-Centered Skill Management | [RFC 0001](../rfcs/0001-dalo-vision.md) |
| [0003](0003-rust-cli-shelling-out-to-git.md) | Rust CLI That Shells Out to Git | [RFC 0002](../rfcs/0002-technical-architecture.md) |
| [0004](0004-deterministic-resolution-and-safe-materialization.md) | Deterministic Resolution and Safe Materialization | [RFC 0003](../rfcs/0003-resolution-engine.md) |
| [0005](0005-portable-agent-profiles.md) | Portable Agent Profiles | [RFC 0004](../rfcs/0004-portable-agent-profiles.md) |
| [0006](0006-passive-portable-plugins.md) | Passive Portable Plugins | [RFC 0005](../rfcs/0005-portable-plugins-and-agent-stacks.md) |
| [0007](0007-compose-readme-with-mdtheme.md) | Compose the README with mdtheme | — |
| [0008](0008-compatibility-contract.md) | Compatibility Contract and Library API Stance | [Issue 802](https://github.com/sebastian-software/dalo/issues/802) |
| [0009](0009-explicit-project-scope.md) | Project Discovery and Explicit Scope Overrides | [Issue 851](https://github.com/sebastian-software/dalo/issues/851) |
| [0010](0010-project-declarations-as-approval-authority.md) | Project Declarations as Approval Authority | [Issue 939](https://github.com/sebastian-software/dalo/issues/939) |
| [0011](0011-verified-release-binaries.md) | Verified Release Binaries Declared in Skill Frontmatter | [RFC 0006](../rfcs/0006-verified-release-binaries.md) |
| [0012](0012-scoped-project-source-checkouts.md) | Scoped Project Source Checkouts | — |
| [0013](0013-shared-version-update-client.md) | Shared Version Update Client | [app-tracking issue #4](https://github.com/sebastian-software/app-tracking/issues/4) |
| [0014](0014-unified-agent-stack-and-declarative-store.md) | Unified Agent Stack and Declarative Store Model (Dalo 2.0) | [Epic #1063](https://github.com/sebastian-software/dalo/issues/1063) |
| [0015](0015-mcp-local-header-helper-bindings.md) | Machine-Local MCP Header Helper Bindings | [Issue 1117](https://github.com/sebastian-software/dalo/issues/1117) |
| [0016](0016-registry-package-layout-and-contracts.md) | Registry Package Layout and Foundational Contracts | [Issue 962](https://github.com/sebastian-software/dalo/issues/962) |

[`docs/rfcs/`](../rfcs/) keeps the long-form proposals these records summarize.
An RFC explains the reasoning and the rejected alternatives; the ADR is the
short, current decision. Where they disagree, the ADR wins.
