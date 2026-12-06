# ADR-0016 — Prompting lessons from confirmed repairs

Issue #3 asks Graffy to learn from resolved repairs. An automatic retry identifies
the failure it targeted. Success records the outcome of the run. Historical
target-resolution flags measured same-mode non-recurrence, and HRDM ratings
judge external episodes. Neither establishes that a particular internal repair
resolved its target.

## Decision

The operator inspects an attempt and its immediate retry with
`graffy lessons distill`. Passing `--confirm <REPAIR_ID>` declares that the
named repair resolved its linked failure. The command checks the run IDs,
session, attempt group, attempt order, graph ID, spec hash and failure ID.
It leaves the source journals intact. The separate distillation graph records
a `lesson_confirmed` event citing both source events, their MCW mode and repair
operation, and the resulting advice. The receipt represents the operator's
judgment. It adds no empirical support to model outputs or repair metrics.

The local distiller uses a fixed prompting suggestion for each named MCW mode
and labels the observed repair operation. Future prompts receive this short
guidance. The original critique and conversation stay in their source journals.
Each unique repair event contributes one observation in libSQL. The CLI reports
a count and a representative confirmation receipt for each piece of advice.

The shared turn runner selects by graph ID and SHA-256 of the exact TOML,
then holds that selection across the turn's retries. Model nodes receive the
advice as context. The attempt journal records a separate IU and its receipt.
Session history continues to use visible boundary events. Editing a graph
starts a new revision with its own lessons.
