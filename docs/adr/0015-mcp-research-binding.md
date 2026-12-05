# ADR-0015 — Bind the conversation research node to one MCP query tool

## Decision

A graph opts into local MCP research by setting `source = "mcp.research"` on
its research node. The operator selects one registered `server/tool` with
`GRAFFY_RESEARCH_TOOL`. Both built-in conversation graphs declare the source
and consume `research-result` in their draft nodes. With the binding unset,
they run without an external lookup.

The scheduled research node asks the tool plane for live metadata on each
visit. The chosen tool must advertise read-only behavior and have no positive
destructive hint. Its query is the current message, serialized into one string
field determined from the input schema. This keeps the recipient and data
sent predictable across repeated turns. The operator controls which MCP
server to trust. The ordinary facade path supports tools needing prepared
arguments and approval.

## Evidence and failures

The shared tool invocation path records the name, arguments hash, and result
receipt. A usable result of at most 16 KiB produces an L1 observation linked
to a source IU. The draft records consumption of that IU and the verifier sees
the same evidence. This records what the tool returned. The verifier still
judges whether the response supports a particular claim.

A missing or ineligible configured tool, an unusable response, and a failed
lookup stop the turn. A dispatched failure has a tool-call record and no
result receipt. The executor applies the graph deadline and cancellation to
the research node. The response limit bounds source content added to the
models' inputs after history selection.
