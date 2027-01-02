# Architecture Decision Records

Locked decisions, in order. An ADR is superseded only by a newer ADR that names it.

For the unreleased notebook integration see [0020 — Read original observations from one TinyBrain notebook](0020-tinybrain-recall.md).

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-rust-single-process.md) | Rust workspace; single-process, single-binary runtime | Accepted |
| [0002](0002-terminal-native-ratatui.md) | Terminal-native UI (Ratatui); macOS + Linux; GitHub Actions distribution; no Tauri/GUI | Accepted |
| [0003](0003-protobuf-runtime-toml-specs.md) | Protobuf (prost/protox) for runtime + journal; TOML for graph specs | Accepted |
| [0004](0004-mcw-first-class-types.md) | MCW Framework modeled as first-class protobuf types | Accepted |
| [0005](0005-ecosystem-rig-rigs-graphflow.md) | rig-core providers; rigs conversation nodes; custom graph-flow-patterned executor; no-raw-execution invariant | Accepted |
| [0006](0006-libsql-storage.md) | Embedded libSQL (with vectors) for all local persistence | Accepted |
| [0007](0007-graph-sharing-durability.md) | Durable sharing: TOML specs in git + hash-pinned protobuf journal bundles | Accepted |
| [0008](0008-evidence-policy.md) | Evidence-backed execution and the epistemic floor | Accepted |
| [0009](0009-licensing-attribution.md) | GPLv3 project licensing and third-party inflow rules | Superseded by 0013 |
| [0010](0010-chat-through-graphs.md) | Chat over graph execution in Ratatui/CLI; optional reasoning view; desktop/web tabled indefinitely | Accepted direction; implementation proposed |
| [0011](0011-release-and-boundary-receipts.md) | Successful-run release, output receipts, exact-payload approvals, cancellation and calibration boundary | Accepted |
| [0012](0012-prompt-to-graph-routing.md) | Prompt-to-graph routing: router as its own run, opt-in trigger phrases, optional decision-model router (Jev / Strands Decider) | Accepted; phrase and decision-model routers implemented |
| [0013](0013-apache-2-relicensing.md) | Relicense graffy to Apache-2.0; permissive-only inflow rules | Accepted |
| [0014](0014-context-policy-stopgap.md) | Context policy for continued sessions: measure, then a disclosed bounded selection or a loud stop; never a silent trim | Omission policy superseded by ADR-0017 |
| [0015](0015-mcp-research-binding.md) | Bind conversation research to one local MCP query tool and carry its receipt into the draft | Implemented |
| [0016](0016-confirmed-repair-lessons.md) | Distill explicitly confirmed repairs into graph-revision-specific prompting advice | Implemented |
| [0017](0017-conversation-compaction.md) | Journaled, lossless conversation compaction under tier pressure | Implemented |
| [0018](0018-provider-output-policy.md) | Provider defaults for optional output limits; discovery for required limits; explicit overrides | Implemented |
| [0019](0019-chat-handoff.md) | Local session search, conversation handoffs, journal links and in-chat trace | Implemented |
