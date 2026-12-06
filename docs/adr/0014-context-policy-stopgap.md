# ADR-0014: Context policy for continued sessions (stop-gap)

- Status: **Implemented as a stop-gap (2026-11-19); to be superseded by a compaction graph**
- Date: 2026-11-19
- Decider: W. Alec Akin (@rainmana) set the rule in issue #30. The specific
  choices under "Choices made while implementing" were made by the implementing
  agent and are his to change.
- Related: GitHub issue #30, ADR-0010 (chat through graphs), ADR-0011 (token
  reserve), `docs/design/phase-3-learning.md` (compaction)

## Problem

Every continued turn hydrates the session's whole visible boundary history and
each `model` node puts all of it in front of the request. Nothing bounded it.
A long chat ended in one of two ways, both without guidance:

- the provider rejected a request larger than the model's context window; or
- the adapter's input reserve (one token per UTF-8 byte, ADR-0011) left no
  output allowance and the run stopped as budget-exhausted.

## The rule (owner, issue #30)

Before a turn, either warn and stop, or apply a **disclosed** bounded selection.
Never silently drop earlier constraints. IU-aware compaction comes later as its
own graph with its own evidence.

## What is implemented

`graffy_core::context` holds the policy as pure functions. `src/turn.rs` applies
it through `TurnHistory::select`, the only way a frontend can give history to
the shared turn runner, so `graffy run --session`, `graffy chat` and
`graffy chat --tui` cannot differ.

1. **Measure.** The request plus the hydrated history is measured exactly as a
   model node assembles it (`context::assemble` builds that text for both), in
   UTF-8 bytes.
2. **Fits:** the history is carried whole. Nothing changes and nothing is said.
3. **Over the limit.** Keep the opening human turn and every visible human
   correction verbatim in chronological order, including corrections made with
   `/correct` or `run --correction`. Mark each gap separately. Keep short
   spans when their disclosure would take more bytes than the original text,
   then restore as many recent entries as fit, newest first.
4. **Disclose, three ways.**
   - To the model: a line labelled `graffy: [context policy] …` stands exactly
     where the turns were left out. It gives the count and size and tells the
     model not to guess what they said.
   - To the journal: that line is hydrated like any other history entry, so it
     is a recorded IU (`role = boundary-history`, `actor = graffy`). The
     artifact shows what the model was and was not given.
   - To the human: the frontend shows a `context policy:` notice for that turn
     (stderr `warning:` in the plain frontends, a notice line in the chat TUI)
     with the counts, the limit and where the limit came from.
5. **Required history exceeds the limit.** Refuse the target run before drafting
   and report the required bytes. The user can shorten the request, start a
   new chat, or raise the limit. Routed chat may already have selected a graph.

A new conversation (no history) is never measured here. An oversized single
request is the token budget's business and already fails loudly.

## Choices made while implementing

**Bytes, not tokens.** graffy has no tokenizer and does not know any model's
vocabulary. A token is at least one byte, so bytes are an upper bound on
tokens, and it is the unit the adapter already reserves input with. Reporting
"tokens" here would be an invented number.

**How tier settings determine the limit.**

- A tier uses `GRAFFY_CONTEXT_MAX_BYTES_<TIER>` first. Unspecified tiers use
  `GRAFFY_CONTEXT_MAX_BYTES` when set. Both take positive whole UTF-8 byte
  counts. Custom tiers use the same uppercase environment suffix convention as
  output-token limits. Invalid settings are reported by `graffy doctor` and
  stop chat and run at startup.
- Otherwise, from the graph's own token budget: `policy.budget.max_tokens`
  divided by the number of `model` and `verify` nodes. Each of those nodes
  dispatches the history once on a clean pass, and the adapter reserves one
  token per byte each time, so under that same accounting this is the most the
  history can take. For the built-in conversation graph that is
  200,000 ÷ 2 = 100,000 bytes.
- A graph with no token budget, or no model-calling node, implies no limit.
  graffy does not invent one; the history is carried whole, as before.

Graffy selects history once for the target graph. It takes the smallest limit
among its model and verify nodes (default tier `balanced`). When a verifier
can send a revision to a model-calling node, Graffy reserves for the higher
rungs of that target's ladder as well. The plan includes those higher rungs
even if the current run succeeds on its first draft. A halt policy, a pass-only
edge, or a tier outside the ladder introduces no escalation rungs. This gives
each attempt the same preserved corrections and gives the reviewer the sources
consumed by its draft. Routed chat plans for the graph chosen for that message.
When a tier setting triggers trimming, the frontend notice and each journaled
omission marker identify its environment key.

The derived limit is a planning share, **not a guarantee**. System text,
outputs and revise loops also spend the budget, and a real tokenizer usually
needs far fewer tokens than bytes. Running out is still a loud
`BudgetExhausted`. It is conservative on purpose: it can trim a session that
would have fit a real tokenizer's count. The human's override is the way out.

**Correction identity.** Selection uses the role from the visible boundary
projection. Ordinary messages containing correction-like wording receive the
usual recency treatment. Hydrated corrections keep the journal role
`boundary-history` and the attribute `source_boundary_role = correction`.
The original event remains the single external correction in the session.
An opening correction is kept once. When there are several corrections,
the model sees each in its original order.

## MCW reading

Trimming context is compression of the shared record. Done silently it is
Overcompression that neither party can see, which is Constraint Opacity: the
human believes a constraint is still in force and the model no longer has it.
The disclosure does not restore the omitted turns. It makes the loss visible on
both sides of the boundary so the human can repair it by restating — the
omission notice is an invitation to repair, not a repair.

## Limits of this stop-gap (honest list)

- A constraint stated in an ordinary middle turn can still be omitted.
  Each omission is disclosed. Use `/correct` to mark an explicit correction.
- The measure covers the request and the history. A node's system text,
  context passed from earlier nodes and review feedback are not counted.
- Nothing is summarized. That is deliberate: a summary is model output and
  would need its own graph, evidence and review.

## Superseded by

An IU-aware compaction graph that preserves IUs and their falsification
conditions (ROADMAP, Phase 3). When it lands, this selection becomes its
fallback or goes away; the disclosure rule stays.
