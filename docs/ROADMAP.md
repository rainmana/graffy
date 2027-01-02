# graffy roadmap

## Release targets

[Alpha.8](https://github.com/rainmana/graffy/releases/tag/v0.1.0-alpha.8)
shipped graph-backed CLI and Ratatui chat, routing, read-only MCP research,
progress, replay, corrections and verified context compaction. See the
[current checklist](../README.md#available-in-alpha8) and [changelog](../CHANGELOG.md)
for what has shipped and what is still unreleased.

1. **Alpha.9 · Evidence-backed notebook chat.** Keep provider defaults and
   required output limits accurate, stop retries that repeat the same draft
   and review, and support optional [read-only TinyBrain recall](adr/0020-tinybrain-recall.md).
   Verify scope, source bytes and citations in both interfaces. A request
   without usable evidence must explain why no answer was released.
2. **Alpha.10 · Durable memory.** Add explicit snapshot handoffs with omissions
   and next steps. Use [TinyBrain's recall_handoff](https://github.com/rainmana/tinybrain/blob/v4.0.0-beta.8/v4/README.md#resume-work-in-another-ai-client)
   with an independently saved receipt. Recheck pinned evidence each turn.
   Pair [Graffy #6](https://github.com/rainmana/graffy/issues/6)
   with [TinyBrain #11](https://github.com/rainmana/tinybrain/issues/11) for
   portable bundles. Preserve the original journal frames and graph bytes,
   including delivery receipts after graph completion. Keep private drafts
   out of default recall. Surface changed evidence for human reassessment.
3. **Alpha.11 · Execution quality.** Measure retry convergence, evaluate
   critiques against human calibration, improve graph selection and add
   provider pricing before claiming meaningful dollar budgets.

These are milestone targets. Native Windows builds remain a low-priority
distribution follow-up. Test extracted archives on a clean Windows runner.

The dated sections below record earlier plans.

> Canonical TODO tracking lives in [GitHub Issues](https://github.com/rainmana/graffy/issues). This file keeps design
> breadcrumbs for tabled ideas; when picking up work, check Issues first.

## After alpha.8

Routed chat, setup, read-only MCP grounding and session continuation shipped in alpha.8. [ADR-0019](adr/0019-chat-handoff.md) adds local session discovery, handoffs and an in-chat trace in source builds.

Two integration candidates for future work are worth testing with disposable workspaces.

- **[TinyBrain v4](https://github.com/rainmana/tinybrain/blob/main/v4/README.md#mcp-stdio)** offers read-only stdio MCP. Start with an explicit notebook and a user-selected TinyBrain receipt for `recall_handoff`. Keep its engagement ID, record revisions and verification results alongside the Graffy tool receipt. Surface changed revisions before using them. A Graffy transcript alone cannot serve as a TinyBrain receipt. Creating a snapshot would need a separately authorized write with a reviewed payload.
- **[Strandcase](https://github.com/rainmana/strandcase/blob/main/docs/MCP.md)** uses an authenticated Streamable HTTP owner endpoint. Graffy's stdio transport cannot connect directly yet. After [#10](https://github.com/rainmana/graffy/issues/10), start with a scoped read of one selected workspace and keep document and passage references with the result. Keep owner credentials outside graph specs, journals and exports.

## Historical planning (2026-10-17)

See [release readiness](RELEASE-READINESS.md) for the verified source/issue audit,
release blockers, and remaining MCW work. The phase descriptions below include
historical planning; they are not a current implementation checklist.

The [chat plan](adr/0010-chat-through-graphs.md) and prompt routing have since shipped.

Desktop/web interfaces are **tabled indefinitely** by owner direction. Ratatui and
CLI are the only interface work in scope.

## Phase 0 — Foundation ✅

Workspace scaffold (11 crates), ADRs 0001–0009, MCW + journal protobuf schemas, TOML graph spec
format with parser + cycle-guard compiler, default conversation graph, CI (fmt/clippy/test on
Linux + macOS) and tag-triggered release binaries.

## Phase 1 — The thesis, visibly true

Goal: a stranger can watch a prompt refuse to run raw.

- **M1 — journal writer/reader**: length-delimited RunEvent frames + replay fold.
- **M2 — executor**: tokio step loop over the compiled topology; guarded back-edges consume
  budget; provider calls via rig (Anthropic, OpenAI + compatibles, Ollama); routing ladder with
  journaled `RoutingDecision`s; `agent.conversation` nodes via rigs.
- **M3 — TUI**: live run view (node states, edge pulses), step inspector (IUs, evidence, model
  calls), novice-mode explanations.
- **M4 — persistence**: libSQL schema v1 — sessions, journal mirror, graph registry.
- **M5 — durable sharing**: `graffy graph export/import` (TOML + provenance + spec hash);
  `graffy run --replay <journal>`.
- **M6 — acceptance demo**: `graffy run graphs/conversation.default.toml --prompt "..."`
  executes against a real provider, visibly, and exports a shareable bundle.

## Phase 2 — Tools and graphification

- MCP client via rmcp: every connected server's tools become `tool` nodes; results become
  evidence artifacts.
- **Skill/prompt ingestion** with three involvement modes: *adopt* (existing graphs absorb the
  skill, light oversight), *guided* (user checkpoints on outcomes), *collaborative* (node-by-node
  co-design). Output is always a durable TOML graph.
- Built-in catalog expansion: Clear-Thought-derived templates (mental models, OODA loop,
  Ulysses protocol, collaborative reasoning, socratic method…), each optionally embeddable as a
  subgraph in user graphs.
- Quality-gate escalation live end-to-end (verify → routing ladder → stronger model / local
  fine-tune / section-level regeneration).

## Phase 3 — Memory and MCW, live

- libSQL memory stack: verbatim episodic log (FTS), native vector search (fastembed local or
  cloud embeddings), temporal knowledge graph with validity windows, MemPalace-style layered
  wake-up (identity → essentials → scoped recall → deep search).
- MCW detectors watching journal streams (drift, overcompression, false alignment…);
  repair graphs (`repair.*`) triggerable automatically or by hand.
- **Compaction-by-graph** runs on context pressure. Repeated IU lines share a
  verbatim dictionary. The graph verifies exact reconstruction, retains corrections
  and falsification conditions, and raises `Overcompression` with receipts if
  preservation within the limit fails ([ADR-0017](adr/0017-conversation-compaction.md)).
- H/R/D/M heuristic + model-judge sampling over time.

## Phase 4 — Evals, surveys, sharing

- Benchmark runner: industry-standard adapters + MCW-native metrics; results as portable
  bundles (data + the process that produced it: spec hash + journal).
- In-TUI human survey flow with anchored ordinal rubrics (versioned; MCW test-bed aligned).
- Over-time dashboards (H/R/D/M series, benchmark trends) in the TUI.
- New benchmarks as data: a benchmark bundle = task set + rubric + runner graph, shareable and
  forkable like any graph.

## Phase 5 — The learning loop

- Hermes-inspired closed loop: repeated successful patterns propose new graph templates;
  proposals are versioned, human-approved, roll-back-able (capability snapshots).
- Graph registry UX: install/inspect/diff/pin shared graphs; provenance and signing.
- Novice onboarding polish; docs site.

## Tabled by request (post-Phase-1, recorded so they cannot get lost)

- **Native Windows builds — low priority, after Ratatui/CLI chat** (owner request,
  2026-10-17): add Windows x64 build/test coverage to GitHub Actions, then a
  release ZIP containing `graffy.exe`, LICENSE, NOTICE, and README. Evaluate the
  hosted MSVC toolchain first; the successful local GNU LLVM alpha.6 build is
  feasibility evidence, not a settled distribution/toolchain decision. Verify
  dependencies and the Python MCP fixture, Windows process/argument handling,
  tag/version agreement, and offline init/run/replay/chat smoke journeys before
  adding the artifact to releases. Check native Windows Terminal/PowerShell
  approvals, cancellation, keyboard input, Unicode, and resize separately from
  headless CI. WSL testing does not substitute for native Windows validation.
- **Signed + notarized macOS releases**: @rainmana holds a paid Apple Developer
  membership; wire Developer ID Application signing (`codesign`) and notarization
  (`notarytool` submit + staple) into the release workflow via GitHub secrets so
  downloads run without Gatekeeper exceptions. Parked by request — the unsigned
  binary is field-verified working on macOS as of v0.1.0-alpha.3.
- **Brand & visual identity**: exploratory brand/theme work for graffy already exists from
  side efforts (logo routes, palettes, light/dark mode studies). Not integrated anywhere yet —
  when the theme engine lands, that work is the natural seed for graffy's default identity
  and first-party theme.
- **Richer chat TUI — after chat works end to end as graffy** (owner request,
  2026-11-15): the first `graffy chat --tui` is deliberately plain. Later: a more
  interactive feel and fuller mouse support (click to focus/select, not only
  wheel scroll); live visualizations — @rainmana's **friendo** project
  (github.com/rainmana/friendo) has a live map, an "Understanding" panel that
  separates recorded intent from model-reported interpretation, and stale markers
  after corrections, all of which map onto graffy's journal and MCW boundary
  records; and "flair" drawn from the Ratatui showcase projects (a cyberpunk
  aura). Breadcrumbs: friendo is the owner's own code and he has offered it, but
  it is licensed GPL-3.0-only while graffy is Apache-2.0 (ADR-0013). GPL code
  cannot be copied into graffy as is: the owner must first release the borrowed
  parts under Apache-2.0, and the inflow is then recorded in `NOTICE.md`. Ideas
  and designs carry no such restriction. Keep the accessibility rules (glyph AND word,
  minimal motion, plain-terminal parity) when adding motion or color.
- **Home page and docs site at graffy.dev — lower priority than the tool**
  (owner request, 2026-11-16; issue #25): a clean, minimal static site on a
  small static-site generator, using the README logo (`assets/graffy-logo-*.svg`),
  hosted on the owner's Cloudflare domain. Breadcrumbs: generate docs from the
  README, ADRs and CHANGELOG rather than keeping a second copy; the honest-values
  rule and the "Current boundaries" list apply to marketing copy too; record the
  generator choice in an ADR and any theme or asset inflow in `NOTICE.md`;
  reproducible `--offline` terminal demos explain the tool faster than prose.
- **Provider tokenizer accounting** could refine the byte-based context limits
  from #30. It needs a per-provider tokenizer and an inflow review first.
- **Theme engine**: first-class TUI themes — Catppuccin, Dracula, and Nord out of the box,
  plus user-defined theme files (a `themes/*.toml` format in the same durable spirit as graph
  specs); optional Unicode / Nerd-Font icon sets with a plain-ASCII fallback that is always
  available.
- **Accessibility as a design principle** (neurodivergence-aware and beyond): already in place —
  no color-only signaling (every node state renders a glyph AND a word), minimal motion, and a
  plain-language novice strip. Tracked follow-ups: honoring `NO_COLOR`, high-contrast and
  reduced-motion modes, configurable tick rates, keyboard-only operation audits, predictable
  layout (no reflow surprises), and plain-output parity for every TUI view so screen readers
  and pipes get the same information (`replay` without `--tui` already is that parity for
  inspection).

- **LangGraph export** (idea to investigate, far future): `graffy graph export
  --format langgraph` emitting a self-contained Python package that runs the
  graph *without graffy* — nodes/edges/guards map cleanly onto a LangGraph
  StateGraph with conditional edges. Design breadcrumbs for when this comes up:
  @rainmana's earlier **graphc** project (YAML/TOML → governed LangGraph with
  approval gates, retries, checkpoints) is the reference compiler for the
  target side, and LangConfig's export-as-runnable-package pattern is prior
  art for the packaging. The honest hard part is governance parity: evidence
  artifacts, the epistemic floor, MCW journaling, visit caps, and tier routing
  have no native LangGraph equivalents — an export must compile them to
  wrapper nodes + checkpointer state where possible and ship a "parity
  disclosure" naming which invariants survive export and which degrade.
  Export is one-way by design; importing LangGraph graphs is a separate,
  unscoped question.

Out of scope (explicitly, per ADR-0002): GUI/web/Tauri clients. graffy is terminal-native.
