# ADR-0019 · Finding and handing off conversations

## Decision

Treat session discovery, transcript export and link resolution as local views of recorded work. They do not start a graph, call a model or tool, confirm delivery, or add history. The existing runner still owns every chat turn. F2 changes the layout while the same turn runs. The trace shows the current attempt's recorded steps, calls and token counts. Tab retains the full inspector after the turn.

## What crosses the boundary

A handoff is a new view of the external conversation boundary (ADR-0011). It addresses MCW Asymmetric State Advancement by distinguishing the answer released internally from the one with an output receipt. It preserves the user's correction role and journal references across clients. A receipt establishes output only. A reviewer can still be wrong and a tool result may be irrelevant.

* `graffy sessions [QUERY]` scans local journals and indexed custom paths, one file at a time. It matches visible human prompts and corrections or a session ID. The newest matching request sets the preview, graph and Unix timestamp (`matched_at`, seconds). Discovery warns about unreadable files and can find a chat that still needs repair. It stores no new prompt index.
* `graffy handoff ID` uses the strict session loader used by chat. Missing indexed journals, mismatched identities, unfinished runs and conflicting copies prevent export. The loader excludes router, lesson, compaction and rating runs. It reads the current files, so concurrent writes can require a retry.
* `--json` on handoff emits `graffy.handoff.v1`. The ordered `messages` array carries `role`, verbatim `content`, `sources` and `attempt_group_id`. Roles are `prompt`, `correction`, `response` and `verified_response`. Automatic retries share a group and one prompt can have multiple sources. `omitted_unconfirmed` counts projected entries with unknown visibility. `omitted_other` counts remaining excluded entries, including approval exchanges.
* `attempts` records run and group IDs, graph ID, spec digest, status and tool calls. A tool call gives its name, success flag and event reference. The result reference and recorded SHA-256 are nullable and require a matching user-visible artifact in that run. This records tool activity at the attempt level. It makes no claim about which specific statements a source supports.
* `graffy replay journal://RUN/SEQ` resolves the run through the local index and checks the run ID and sequence against the journal. The plain view identifies the event and shows matching transcript text or receipt details. With `--tui` it opens the run inspector. References require the original local data. This export has no integrity seal, import mechanism or embedded journal files.

## Disclosure

Prompts and delivered answers can contain code, credentials or quotes from tools. Neither text nor JSON is redacted. The text view strips terminal control characters. Treat the content as untrusted data and review it before sharing. An external client must make its own decisions about execution and approvals.
