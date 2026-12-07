# ADR-0017 — Verified conversation compaction

## Decision

Continued chat (plain and TUI) and resumed runs use the shared, per-tier byte
budget from ADR-0014. History that fits goes directly to the target graph.
When it exceeds the budget, Graffy runs the built-in
`graffy.mcw.conversation-compaction` graph in the same session. The graph is
deterministic and works offline.

The input is the ordered, confirmed boundary projection. Each receipt points
back to the original information unit or boundary event. Retries can give a
single human turn several receipts. Gate interactions can have no source IU.
Unconfirmed output, private drafts and reviewer feedback stay outside the
projection. An input from an older journal follows the same visibility rules.

The graph counts recurring complete lines of visible IU payloads. It replaces a
line only when the substitutions save more bytes than its dictionary definition
costs. The model gets the dictionary, actor labels and all contributions in order.
The graph chooses a reference prefix absent from the source lines. The opening
human turn and each declared human correction remain verbatim. A unique
falsification clause stays in place. A repeated clause is available in full
in the dictionary. Neither recognition of a keyword nor a model's paraphrase
is needed to preserve it.

Before dispatch, the graph decodes its rendered entries using the rendered
dictionary and checks each against its original. It measures the result with
the same framing as the target model. This establishes textual fidelity.
The representation may still take more room than the limit or prove difficult
for a model to interpret. A history made of short or unique turns may offer
little opportunity for compaction.

## Receipts and refusals

The control journal records the original and proposed byte counts, effective
limit, source references, source IU IDs where present, and a SHA-256 digest per
original contribution. A successful receipt includes the representation consumed
by the target. Every hydrated target IU carries the compaction run ID, including
on retries. The human sees the receipt path and byte counts. Compaction journals
are excluded from conversation hydration, grading and execution-attempt counts.

A failed fit or reconstruction check records an `Overcompression` failure signal
with evidence linked to the receipt and stops the target before a model call.
The user can inspect it with `graffy replay <journal>`. The original session
journals remain the source of truth. Later attempts can retry with a different
limit. This supersedes ADR-0014's omission-based behavior in the CLI.
