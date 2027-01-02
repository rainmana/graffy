# Changelog

## Unreleased
### Notebook chat

- CLI and Ratatui chat can query one explicitly selected TinyBrain notebook
  with `--tinybrain SERVER/ENGAGEMENT_UUID`. Each turn checks the notebook,
  retrieves up to three original text observations and adds citations before
  review. [Try it offline](README.md#ask-a-tinybrain-notebook-unreleased).

### Other changes

- Find chats with `graffy sessions`, export delivered conversations with
  `graffy handoff <ID> [--json]`, and follow indexed journal links with
  `graffy replay`. See [ADR-0019](docs/adr/0019-chat-handoff.md).
- Toggle the live chat trace with F2. Both chat interfaces support `/help`,
  `/session` and `/new`. Resume commands preserve `--offline`.

- Optional output limits now use provider defaults instead of forcing 4,096 on
  every model. Anthropic's required limit is discovered through its Models API.
  `GRAFFY_MAX_OUTPUT_TOKENS_<TIER>` accepts `auto`, `omit`, or a positive integer
  override. Omitted limits leave length to the provider; graph usage accounting
  still applies after the call. See [ADR-0018](docs/adr/0018-provider-output-policy.md).

## v0.1.0-alpha.8 — first-run setup, grounded chat, and session memory

- Run `graffy` from a fresh terminal to choose a provider and model or try an
  offline demo. `graffy setup` reopens the wizard. A hosted API key entered
  at the prompt lasts for the current process. The saved profile holds the
  provider and model, and individual tier environment settings take precedence.
- Chat and run display progress while waiting for a live model to draft or
  review an answer. The draft stays private until the graph releases it.

- Plain chat and run show a fresh six-character approval code with each
  payload. A `y` typed while waiting for the model can no longer release
  the answer, authorize a tool, or accept creation of a graph.

- Continued conversations now run a local compaction graph under context
  pressure. It preserves corrections and falsification conditions, verifies
  every visible contribution, and records a receipt for success or refusal (#30).

- Set `GRAFFY_CONTEXT_MAX_BYTES_<TIER>` to bound continued history for
  individual model tiers. Graffy uses the smallest applicable limit for the
  selected graph, including possible review escalations (#30).

- Continued chats and runs keep explicit human corrections when history
  exceeds its byte limit. If a correction cannot fit, Graffy stops before
  drafting and explains how to proceed (#30).

- Verified decision-model routing with a local Strands Decider server. The
  [opt-in test](docs/decider.md#repeat-the-local-compatibility-check) checks
  the model, probabilities, usage, and linked answer journal (#17).

- Running `graffy` opens chat with phrase routing. A terminal opens the
  full-screen composer, and redirected input or output uses line-by-line
  chat. Use `graffy tui` to browse run journals (#17).

- Teach a preferred graph for a misrouted message with `graffy lessons reroute
  <journal> --to <GRAPH_ID>` or `--plain`. Future routed turns for that exact
  message use the confirmed graph revision and cite the lesson receipt (#17).

- `graffy chat --route=embeddings` matches a message to an opted-in graph
  by meaning. The router records each cosine similarity and uses ordinary
  conversation for ties and scores below the configured cutoff (#17).

- `graffy chat --route=graphify` offers to turn an unmatched message into a
  reusable graph. Accept in plain chat or the TUI to save the prompt as
  instructions and run it. The router records the choice and graph ID (#17).

- `graffy lessons` lists prompting advice from confirmed failure/repair pairs.
  The distiller records the two source events. Future turns receive the advice
  only when their graph ID and spec hash match (#3).

- Decider chat accepts an optional HTTP deadline in `GRAFFY_DECIDER_TIMEOUT_SECS`.
  When unset, the routing graph's existing run budget sets the deadline (#38).

- Fixed a crash opening chat in the static Linux archives. libSQL 0.10.0
  includes the upstream fix for closing a local database connection twice.
- The local registry and run index use write-ahead logging. Other Graffy
  processes can read committed records during a write, and competing writes
  wait up to two seconds for a lock (#36).

- Conversation graphs can ground a turn in one registered read-only MCP tool
  using `GRAFFY_RESEARCH_TOOL=server/tool`. The draft and review share the
  returned evidence, and the journal links it to the exact tool call.
- Plain replay, metrics, and the terminal inspector now show an unavailable
  price when the journal contains the provider's zero placeholder. Recorded
  positive amounts still display in USD.
- **Quiet plain commands (issue #34):** plain commands no longer print `INFO` log
  lines by default — `graffy doctor` showed `registered/updated built-in graphs`
  and `graffy mcp add` showed the MCP client's `serve_inner` lines. The default
  filter for plain commands is now warnings and errors only, matching the rule
  already used for chat; a TUI still logs nothing. `-v` (debug), `-vv` (trace) or
  `RUST_LOG` (for example `RUST_LOG=info`) bring the lines back. Log lines are now
  written to stderr instead of stdout, so a warning can no longer land in the
  middle of a command's output. `graffy run` used those `INFO` lines as its
  progress display; it now prints one `· step: <node>` line per node on stderr,
  read from the journal, the same way `graffy chat` does.
- **Live-provider smoke test (issue #32):** `tests/live_provider.rs` adds two
  opt-in (`#[ignore]`) tests that run one turn of the default conversation through
  the real binary against a real hosted provider or a real Ollama server, using the
  ordinary `GRAFFY_MODEL_*` bindings and provider key, and then check the journal.
  An unconfigured live test fails with instructions rather than passing. The
  required offline gates gain hermetic tests for the same path: an unreachable
  provider fails loudly and releases nothing, and a loopback stub exercises the
  live acceptance check. The hosted test passed against Venice. See
  `docs/live-smoke.md` for the recorded result and the separate Ollama check.
- Continued turns measure the request and visible history in UTF-8 bytes.
  `graffy doctor` reports the configured limits. When history needs to be
  compacted, the turn records the outcome in the journal and explains any
  refusal before drafting.
- **Chat approvals (issue #35):** in plain `graffy chat`, a line typed after an
  approval prompt was abandoned (Ctrl-C or a deadline ended the turn) is now the
  next chat message. Before, a leftover reader thread from the abandoned prompt
  took that line and discarded it. Chat and the plain-terminal approval prompt
  now share one stdin reader (`src/input.rs`) that hands each line to whichever of
  them is waiting. A late line still never decides the abandoned gate.
- **Chat TUI composer:** the message box has a cursor. `←` / `→`, `Home` / `End`,
  `Delete`, and `Ctrl-W` edit the draft anywhere, and paste lands at the cursor.
  Movement, deletion and wrapping work on grapheme clusters, so a joined emoji or
  a letter with a combining accent is one character and is never split. The draft
  is wrapped cluster by cluster so the cursor is drawn where the next keystroke
  lands.
- **Decider setup:** `docs/decider.md` is a step-by-step guide for hosted Jev and a
  local Strands Decider server. `graffy doctor` now reports whether the
  decision-model router's settings are usable and where messages would be sent,
  without contacting the endpoint.

## v0.1.0-alpha.7 — chat, routing, Apache-2.0 (2026-11-16)

- **CLI help:** `graffy --help` now describes `run` and `init` correctly (their
  descriptions were attached to the wrong commands).
- **Decision-model router (ADR-0012; owner's idea):** `graffy chat --route=decider`
  asks a small decision model which opted-in graph a message should run on,
  instead of matching trigger phrases. One HTTP adapter
  (`graffy_providers::decider`) speaks the `/v1/systemone` shape shared by
  TypeSafe's hosted Jev and a local Strands Decider server. Configuration is
  explicit and nothing is defaulted: `GRAFFY_DECIDER_URL`, optional
  `GRAFFY_DECIDER_MODEL` and `GRAFFY_DECIDER_API_KEY`, and a required
  `GRAFFY_ROUTER_MIN_CONFIDENCE` — a pick the model reports below that confidence
  is not followed. The chat states up front where routed messages are sent; the
  journal records the model's own reported choice, confidence and probabilities,
  the answering model, the endpoint and the threshold; the call is journaled as a
  model call and its tokens are reported separately by `graffy metrics`
  (`routing_tokens`). A decider that is unreachable or answers unusably fails the
  turn loudly — it never falls back to phrases. Plain `http://` is accepted only
  for this machine. Graphs may add `route_when = "…"`, the criterion the model is
  given; only graphs with `route_on` are offered.
- **Prompt-to-graph routing, deterministic (ADR-0012, issue #17):**
  `graffy chat --route` (plain and `--tui`) routes each message onto a registered
  graph that opted in with `route_on` trigger phrases in its `[graph]` table.
  Matching is whole-phrase and case-insensitive; exactly one matching graph is
  chosen, and no match or more than one falls back to plain conversation — no
  scores, no threshold. The router is its own journaled graph run
  (`graffy.builtin.router`, run kind `ROUTING`, event `graph_routing`): it records
  the reason, is shown to the human as one line, and is excluded from session
  history, exchanges, attempt groups and execution metrics (`routing_runs` counts
  it). The target run's manifest names its routing run. `/chat <text>` skips
  routing for one message. Graphs without `route_on` — including every generated
  graph — stay explicit-only. Decision Framework and Sequential Thinking opt in.
  `--route` cannot be combined with `--graph`. The decision-model router
  (Jev / Strands Decider) is not implemented yet.
- **License: Apache-2.0** (owner decision, 2026-11-14; ADR-0013). graffy moves from
  GPL-3.0-or-later to Apache-2.0 from this point on. Releases up to v0.1.0-alpha.6 remain
  available under the GPL terms they shipped with. Package metadata, built-in graphs,
  schema headers, contribution terms and the inflow rule now say Apache-2.0; graphs that
  graffy generates (graphify, MCP facades) are stamped Apache-2.0 instead of GPL.
- **Shared turn runner (ADR-0010 step 1):** `src/turn.rs` owns attempt identity,
  whole-turn budgets and retry verdicts. `graffy run` and `graffy run --tui` both
  drive it; `graffy_tui::run_live` no longer builds its own executor. No behavior
  change is intended; `--retry`, `--session` and `--correction` still require
  plain CLI mode because the live view folds a single run.
- **`graffy chat` (ADR-0010 step 2):** a plain-terminal conversation on the
  default conversation graph (`--graph` pins another). Each line is one external
  turn through the shared runner; one session carries visible boundary history
  into follow-ups. `--session ID` restores the recorded transcript without
  re-executing anything; `/correct <text>` declares a human correction; `--retry`
  bounds automatic attempts per turn. Answers appear only after the graph's
  release decision, with a delivery receipt; a failed turn is reported as such,
  the chat continues, and the process exits nonzero. Step progress goes to stderr.
  End-of-input leaves without sending or approving anything. Ctrl-C cancels the
  turn in flight, or leaves when idle.
  Piped chat lines are never read as approvals: with non-terminal input an
  approval gate is abandoned and nothing is released. A resumed chat stays on the
  session's own graph unless `--graph` pins another (which is announced), and the
  printed resume command repeats an explicit pin.
- **`graffy chat --tui` (ADR-0010 step 3):** a Ratatui conversation view on the
  same turn runner — composer, scrollable transcript, one active turn at a time,
  plain-language progress, inline approvals, `/new` and `/correct`, and Tab for
  read-only run details (the existing step inspector). An answer's output receipt
  is recorded only after the frame showing it has been drawn
  (`JournalWriter::undelivered_response` / `confirm_delivery`). Pressing Enter
  while a turn runs keeps the draft instead of sending it (an idea from
  @rainmana's friendo). In chat, approvals take deliberate chords — Ctrl-A
  approve, Ctrl-R reject — so text typed as a prompt appears can never decide a
  gate. Recorded text is stripped of control characters before rendering. Paste
  keeps newlines. Ctrl-C stops the running turn, or leaves when idle.
  The transcript scrolls with the mouse wheel, ↑/↓, and Ctrl-U / Ctrl-D (no
  PageUp/PageDown key needed); with mouse capture on, selecting text needs the
  terminal's modifier key (Option on macOS terminals, Shift on most others).
- **TUI logging:** default log output is off while a TUI owns the screen (log
  lines were being drawn over the live view); `-v` or `RUST_LOG` still enables it.

## v0.1.0-alpha.6 — reliability and MCW recording (2026-11-15)

- **Release reliability:** invalid support floors, evidence modes and unsupported
  routing policies fail before execution. Existing journal paths are preserved.
  Failed, cancelled, and budget-exhausted runs exit nonzero and release no answer.
  `on_quality_fail = "halt"` stops on review failure; escalation remains available.
- **Concrete approvals:** show the exact draft/tool arguments, IU identity and
  hash. Approval edits no longer pretend to change a payload: reject and submit
  a correction turn instead. Human rejection and abandonment are distinct;
  actual decision input is preserved. Closing the TUI cancels unfinished work.
- **Bounded execution:** model, tool, and approval waits respect deadlines.
  Live calls use a separate per-completion output cap (default 4,096, configurable
  with `GRAFFY_MAX_OUTPUT_TOKENS_<TIER>`), bounded by remaining run tokens after
  reserving estimated prompt usage. Retry attempts share token, recorded-cost,
  and elapsed-time budgets. Actual input token use may still overshoot the
  estimate; live USD prices remain unavailable.
- **Review and release provenance:** the reviewer receives the original request
  and only source IUs consumed by the draft. Newly generated MCP facades review
  their digest. An exact-draft pass permits the "reviewed response" label;
  other graphs explicitly release unreviewed output. Frontend output receipts
  follow successful write/flush; legacy unconfirmed output is never assumed delivered.
- **Session continuity:** `run --session ID` hydrates confirmed boundary history,
  including indexed custom journal locations. Missing sessions, corrupt history,
  conflicting run identities and incomplete target runs fail clearly.
  `--correction` identifies a human repair initiation.
- **MCW recording:** automatic retries count once and remain internal attempts,
  distinct from external repair episodes. Run success is no longer recorded as
  proof of target-failure resolution. Historical recurrence proxies are explicitly
  labeled under `legacy_*` metric keys.
- **Human HRDM calibration:** pinned 0–3 anchors, HUMAN_RATER provenance,
  complete five-exchange windows, citation validation, condition-blinded display,
  required unratable reasons, and atomic abort. Full transcript proposals are
  frozen and hashed; `rate --segmentation FILE` applies separately recorded
  exchange/window/episode corrections. Open episodes have no numeric completed
  repair-cost score. The versioned v2 adaptation remains **draft/calibration only**.
- **Release pipeline:** named workflow, fmt/Clippy/Linux/macOS test gates before
  publication, locked builds, tag/version match checks, offline binary smoke
  journeys, normalized archive ownership, and alpha prerelease labeling.
- Ratatui/CLI chat is the next feature. Desktop/web is tabled indefinitely.
  Pricing, fine-grained claim grounding, validated MCW efficacy, model raters,
  learned lessons, executable repair graphs and research bundles remain future work.

## v0.1.0-alpha.5 — a home, and the numbers (2026-08-30)

- **`graffy init` + a real home**: everything now lives in `~/.graffy` —
  store at `~/.graffy/graffy.db`, journals in `~/.graffy/runs` — so the
  binary works from any directory. `GRAFFY_HOME`/`GRAFFY_DATA_DIR` relocate
  it; a pre-existing legacy platform-dir store keeps working (with a
  migration nudge from `graffy init`), and `graffy metrics` still reads a
  legacy `./graffy-runs` if that's where your journals are.
- **`graffy metrics`**: first research-grade output — folds run journals
  into per-run rows + an aggregate: outcomes, token totals, failure-mode
  frequencies (from the C1 detectors), repair counts and token costs,
  evidence-level distribution, escalation efficacy (success rate with vs
  without ladder escalation), convergence (visit-cap hits, mean escalations
  per run), HRDM sample counts. `--json` emits the same structures for
  external analysis. Every number is folded from recorded events — nothing
  estimated, nothing imputed.
- **C1 detectors** (landed just after the alpha.4 tag): verify judges must
  name the MCW coordination failure on REVISE (`MODE: <name>`), journaled as
  typed FailureSignals with the implicated draft IU; visit-cap exhaustion
  journals an honest `Unspecified` signal. Unknown names are never
  force-fit onto the taxonomy.
- **Continuity docs**: `AGENT.md` (canonical agent briefing) + `CLAUDE.md`;
  `docs/design/phase-3-learning.md` (MCW coverage matrix, metrics catalog,
  HRDM operationalization plan, benchmark protocol). Open TODOs now live as
  GitHub Issues.

## v0.1.0-alpha.4 — the trilogy, portable everywhere (2026-08-30)

- **All three graphification tiers**: `graffy graphify <path> --mode
  auto|guided|collaborative`. Guided opens a review TUI (rename, accept,
  reject — nothing persists until you accept; piped runs print the TOML and
  ask, EOF rejects). Collaborative adds co-design: edit node descriptions
  inline, cycle routing tiers, and open system knowledge in `$EDITOR`; the
  cycle-guard compiler gates every accept. A help overlay now opens first
  (`?` brings it back) and edited nodes carry a ✎ marker.
- **Artifacts stop lying**: graphified specs record the actual involvement
  tier in `authors` (a field-run TOML said "auto-adopt" for every mode).
- **Escalation fix**: generated specs (graphified skills/prompts and MCP
  facades) now carry the standard routing ladder, escalate-on-quality-fail,
  and budget defaults — a field-run TOML shipped `ladder = []`, leaving
  escalation nowhere to climb.
- **Portable Linux binaries**: release builds are musl-static (x86_64 +
  aarch64) — no glibc floor, runs on any distro — with a post-build smoke
  step so no release ships an unbootable binary again. (alpha.3's gnu
  binaries required glibc 2.38+.)
- Known-issues log started (WSL TUI overlap observation, parked); ROADMAP
  records Apple signing/notarization, brand-seed, and LangGraph-export ideas.

## v0.1.0-alpha.3 — the release that ships binaries (2026-08-30)

Supersedes the alpha.2 tag, which was pushed from a clone carrying a stale
local tag and therefore pointed at a pre-fix tree whose release workflow
requested a retired runner — no binaries ever attached. Fresh tag name, no
deletions required anywhere. Contents: everything below (alpha.2 + alpha.1)
plus graphify v1 — `graffy graphify <SKILL.md|prompt>` compiles skills and
raw prompts into durable graphs on the verified conversation floor
(auto-adopt mode; guided/collaborative gate until the TUI flows land).
Targets: Linux x86_64 + aarch64, macOS Apple Silicon.

## v0.1.0-alpha.2 — first version-correct release (2026-08-29)

Version strings match the tag; CHANGELOG and install docs land in-tree; the
Phase 2 MCP design doc arrives (facade subgraphs, MCW-aligned node taxonomy,
failure-mode-aware usage interview). The final tag additionally carries the
first two Phase 2 slices: the engine tool plane (ToolInvoker, tool.invoke
nodes, MCP evidence artifacts) and the rmcp client with `graffy mcp add`
(annotation-seeded roles, skill-fronted facade generation, hermetic
fixture-server protocol tests). Release targets: Linux x86_64 + aarch64,
macOS Apple Silicon (Intel Mac dropped by decision — retired runners,
retiring architecture).

## v0.1.0-alpha.1 — Phase 1 complete (2026-08-29)

*(Tagged at `a7525c1`, one commit before the version-bump landed — its
binaries report `0.1.0-alpha.0`. Everything below is in that tag.)*

First tagged release. Everything below shipped in one day, every push CI-green
on Linux + macOS, 25 tests.

### The invariant, working

No prompt, skill, or chat turn executes outside a graph. Even plain chat runs
`intake → ground → draft → verify → respond`, and the field test proved the
point: asked about a term the model couldn't ground (no research tools yet),
the verify gate issued REVISE three times, the visit cap tripped, and the run
**failed honestly instead of hallucinating** — with every receipt in the
journal.

### Engine (graffy-core)

- TOML graph specs: human-readable, git-friendly, shareable durable objects
- Cycle-guard compiler: unguarded cycles are unlawful; guarded back-edges +
  per-node visit caps + token/USD/time budgets make loops safe
- tokio executor with guard grammar (`==`, `!=`, truthy, `&&`), routing
  escalation ladders (quality failures route UP, never bounce back), and
  `NodeExecutionResult::{Continue, Escalate, PauseForDisambiguation}`
- Append-only run journal: length-delimited protobuf frames, flushed per
  event, replayable; live tap mirrors exactly what is written

### MCW Framework, first-class ([mcw-framework](https://github.com/rainmana/mcw-framework))

- `graffy.mcw.v1` protobuf schema: Information Units with the five-stage
  lifecycle, the six failure modes, the five repair operations as node kinds,
  H/R/D/M observables, evidence levels L0–L3
- Every journal is an MCW dataset; claims carry hash-addressed evidence
  artifacts with explicit epistemic levels

### Providers (rig-core)

- Anthropic, OpenAI, Ollama, Venice, OpenRouter behind capability tiers
  (`GRAFFY_MODEL_<TIER>=provider:model`) — no hardcoded model names, ever
- The only path to a model is an executor-scheduled graph node

### TUI (Ratatui)

- Live run view: pipeline states (glyph AND word — never color-only), live
  journal feed, MCW counter strip, plain-language novice line
- Step inspector: per-node IUs, evidence, model calls, routing decisions
- Interactive approvals: freeze-frame modal (approve / reject / edit);
  quitting mid-approval rejects — silence never releases
- CLI parity for everything, including stdin approvals where EOF rejects

### Persistence (libSQL, embedded)

- Graph registry (validated at the door; built-ins seed automatically),
  run history, queryable journal mirror, sessions — one `graffy.db` file

### Built-in graphs (forkable TOML like everything else)

- `graffy.builtin.conversation` — the floor every chat runs on
- `graffy.builtin.conversation.gated` — human release gate before respond
- `graffy.builtin.reasoning.sequential-thinking` — plan → think → critique
  (guarded revise loop) → synthesize (Clear-Thought lineage)
- `graffy.builtin.reasoning.decision-framework` — frame → evaluate →
  challenge → decide (Clear-Thought lineage)

### Coming in Phase 2

MCP servers as first-class citizens (tools become graph nodes, results become
evidence — see `docs/design/phase-2-mcp.md`), skill/prompt → graph
conversion with three involvement modes, and the reasoning-template catalog.
