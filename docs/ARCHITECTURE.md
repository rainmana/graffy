# graffy architecture

This guide describes the development tree as of 2026-12-05. The previous
architecture review covered alpha.6. Alpha.7 (2026-11-16) included terminal
chat and opt-in prompt routing. [Architecture decisions](adr/README.md)

## Runtime and ownership

Nothing executes outside a graph. The Rust binary hosts CLI, Ratatui, Tokio
execution, model/tool adapters, and embedded libSQL.

```text
Chat message (plain CLI or Ratatui)
  │
  ├─ Optional router graph → record choice in its own journal
  │
  └─ Run the selected graph through the shared turn runner
       └─ executor → models / tools / approvals → attempt journal
                                                    ├─ replay / metrics / boundary projection
                                                    └─ libSQL indexes
```

| Crate | Implemented responsibility |
| --- | --- |
| graffy-proto | Canonical protobuf schemas compiled by protox; no system protoc |
| graffy-core | Specs, compiler, execution traits, cancellation, journals, projection, metrics |
| graffy-providers | rig-backed model tiers and the HTTP decision-model adapter |
| graffy-mcp | rmcp stdio discovery/interview, facade generation and tool receipts |
| graffy-graphs | Five built-in TOML graphs and fixed-floor graphification |
| graffy-memory | Graph/MCP registries, session/run indexes, journal mirror |
| graffy-tui | Chat composer and transcript, live/replay inspection, graphify review, exact-payload approvals |
| graffy-mcw | Type exports and repair names, no executable repair registry |
| graffy-agents / graffy-evals | Scaffolds, no active persona/evaluation runner |
| graffy root | Plain and TUI orchestration, graph selection, shared turn runner, session history, delivery receipts, human ratings |

Core defines the `ModelInvoker`, `ToolInvoker`, `ApprovalHandler` and `Decider`
traits. The frontend supplies their implementations. The executor visits nodes
serially. A fresh registry lists Default Conversation, Gated Conversation,
Sequential Thinking, Decision Framework and Prompt Router.
[Built-in specs](../crates/graffy-graphs/src/lib.rs)

## From chat message to graph run

`graffy chat` reads a line. `graffy chat --tui` receives the same input from
the Ratatui composer. In both frontends, `ChatGraphs::pick` selects the graph.
Bare `graffy` enables phrase routing and selects the composer when both stdin
and stdout are terminals. With either stream redirected it selects plain chat.
Explicit `graffy chat` starts on Default Conversation unless the user pins a
graph with `--graph` or enables routing. Desktop and web interfaces remain tabled.
[Chat orchestration](../src/main.rs) · [Chat design](adr/0010-chat-through-graphs.md)

- With `--route`, Graffy runs the built-in router over registered graphs that
  declare `route_on`. A whole-word phrase match on exactly one graph selects
  it. Zero or ambiguous matches select Default Conversation.
- With `--route=graphify`, a phrase miss offers an interactive choice to save
  the message as graph instructions and run the graph. The router journals the
  choice, and the registry validates and stores the approved spec.
- With `--route=embeddings`, the router embeds the message and eligible graphs’
  routing metadata together. A unique closest graph meeting the configured
  cosine similarity runs. Ties and weak matches select Default Conversation.
- With `--route=decider`, the router asks the configured decision model. A
  valid choice below the configured confidence threshold selects Default
  Conversation. A failed request or unusable answer fails the turn.
- In a routed chat, `/chat <message>` sends that message directly to Default
  Conversation. An explicit graph pin and routing are mutually exclusive.
  [Routing decision](adr/0012-prompt-to-graph-routing.md)

An operator can teach a different choice from a routing journal with
`graffy lessons reroute`. Every routed turn first checks for a confirmed exact
match in the local lesson index. A hit records the lesson receipt and selects
the eligible graph at its confirmed revision.

The router has its own budget and journal. Its run kind is `RUN_KIND_ROUTING`.
A `graph_routing` event records the choice and reason. The selected graph's
manifest links back through `routed_by_run_id`. Session history excludes the
router prompt, and metrics count routing runs and tokens separately from
execution attempts. [Journal schema](../src/protos/journal.proto)

Both chat frontends and `graffy run` drive `TurnRunner::attempt` for the
selected graph. Each human request starts an attempt group. Each automatic
retry gets a fresh run ID and journal within that group. The default graph
runs intake → ground → draft → verify → respond, with a guarded edge from
verify back to draft for revision. [Shared runner](../src/turn.rs) ·
[Default graph](../graphs/conversation.default.toml)

`graffy replay` inspects an existing journal. `graffy chat --session <ID>`
restores the visible transcript from recorded boundary events and accepts a
new message. The smallest applicable context limit across the selected graph’s
model tiers and possible revision tiers governs its shared history. When a
continued request and its history exceed that limit,
the context policy keeps the opening human turn, each explicit correction, and the newest
turns that fit, and discloses omissions to the human, the model and the journal.
If the required context cannot fit, the selected graph does not start.
[Context policy](adr/0014-context-policy-stopgap.md)

## Execution and release

The compiler validates TOML specs. Each run creates a new journal of
length-delimited protobuf frames carrying run and sequence identity. The
manifest pins the SHA-256 of the exact TOML. Reproducing the graph requires
the matching spec from a file or the registry. Portable research bundles
remain future work.

While a provider is working, chat can show transient progress. Only a
successful execution can release an answer. Plain chat writes and
flushes the answer before appending its delivery receipt. Ratatui chat draws
the answer before recording delivery. Projection merges that receipt with the
released candidate, counts confirmed exchanges, and separates internal retries.
Legacy unconfirmed output stays unknown. Delivery does not prove attention or
understanding. See [ADR-0011](adr/0011-release-and-boundary-receipts.md).

Approval exposes the exact payload and hash. Edits require rejection and a new
correction turn. Human decisions differ from abandonment and automatic approval.
A review pass applies only to the exact draft IU. New MCP facades run intake →
prepare → [approve] → invoke → digest → verify → respond. Revisions repeat
digest/review, not the tool effect. Stored facades are not silently upgraded.

## Policies and limits

Within the selected graph, model tiers resolve through environment bindings.
`escalate` advances eligible successors after review failure. `halt` stops.
Unsupported policies fail compilation.
Different tiers can still resolve to the same provider/model.

Deadlines interrupt model, tool and approval waits. Retries share remaining tokens,
recorded USD cost and time. Providers apply a separate per-call output cap (4,096
by default, configurable per tier) bounded by the remaining aggregate allowance
after a conservative input reserve. No model-limit discovery or exact tokenizer
is implemented; reported usage can still overshoot the estimate. Live prices
remain unavailable, so USD ceilings cannot enforce actual spend. Cancellation
cannot roll back external effects. See ADR-0011 for the reserve policy.

Operational `SupportLevel` is separate from study-level `McwEvidenceLayer`.
Verification first checks receipts and support, then asks the configured reviewer
about the original request, draft and consumed source IUs. That provider may differ
from the drafter. This is lineage plus judgment, not deterministic claim entailment.
Intake records one whole-prompt IU. In the default and gated conversations the
research node resolves the local `GRAFFY_RESEARCH_TOOL` binding through the
tool plane. It checks the live tool annotations and sends the current message
as a single string argument. A successful result produces an observational
MCP artifact and a `research-result` IU. The draft consumes that IU through
`context_roles`, which also makes its source available to the verifier.
Leaving the binding unset collects no external evidence.

## MCW measurement boundary

Failure labels are uncalibrated hypotheses with source artifacts. Assigned salience
is labeled; unobserved five-stage fidelity is absent. Internal repairs record cost
and run-passed outcomes, not demonstrated target resolution. Human HRDM collection
uses confirmed boundary units with frozen proposals and separately recorded
corrections. The [v2 adaptation](mcw/alpha6-adaptation.md) remains draft/calibration only.

The lesson distiller takes an operator-confirmed failure/repair pair from two
linked attempts. It journals the source references and indexes prompting advice
in libSQL. The shared turn runner looks up advice by graph ID and spec hash.
Distillations have their own run kind and are excluded from execution metrics.
[Confirmed repair lessons](adr/0016-confirmed-repair-lessons.md)

Model raters, executable repair graphs, fine-grained IU/claim
grounding, FTS/vectors/temporal recall, compaction, pricing and research bundles
remain future work.
