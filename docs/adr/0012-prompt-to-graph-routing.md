# ADR-0012: Prompt-to-graph routing

- Status: **Accepted; deterministic and decision-model routers implemented (2026-11-16)**
- Date: 2026-11-15
- Decider: W. Alec Akin (@rainmana)
- Related: ADR-0010 ("Later routing"), GitHub issue #17

It records decisions the owner made on 2026-11-15, plus verified facts about
two external models he proposed.

**Implemented:** the deterministic router, behind `graffy chat --route` —
`route_on` in the graph spec, `graffy_core::route`, the built-in
`graffy.builtin.router` graph, run kind `ROUTING`, the `graph_routing` event,
`routed_by_run_id` on the target run's manifest, and the `/chat` override.
The initial rollout used an explicit `--route` flag. The no-subcommand entry
point now enables phrase routing by default (see below).
**Implemented:** the decision-model router, behind `graffy chat --route=decider`
— the `Decider` seam in `graffy_core::route`, the HTTP adapter in
`graffy-providers/src/decider.rs`, `route_when` criteria in graph specs, and
the decider fields on the `graph_routing` event. One live three-message check
against hosted Jev routed as expected; that is a wiring check, not an accuracy
evaluation. On 2026-12-05, the same adapter routed a chat turn through a
local Strands Decider on CPU. Graffy followed its pick at threshold 0 and
used the conversation floor at 0.95. [Local check and tested revisions](../decider.md#repeat-the-local-compatibility-check)
**Added 2026-12-05:** `graffy chat --route=graphify` lets the human choose to
create a reusable local graph when no trigger phrase matches.

## Decisions (owner)

1. **The router is its own lawful graph run.** A routed turn first runs a small
   built-in router graph with its own journal, budget and events. It is not an
   event tucked into the target run.
2. **Graphs opt in by declaring trigger phrases.** A graph is eligible for
   automatic selection only if its TOML declares phrases (working name
   `route_on`). No phrases means explicit-only. This is deliberately more
   conservative than issue #17's "everything unless marked explicit-only":
   an imported tool-using graph can never be picked by accident.
3. **Deterministic routing is the default; a decision model is an option**
   (owner's idea): besides the phrase matcher, routing may be delegated to a
   small "decision model" — hosted **Jev** (TypeSafe AI) or a local
   **Strands Decider** — chosen by configuration.
4. **Order:** owner tries the TUI chat first; routing follows.

Already fixed by ADR-0010 and issue #17: an explicit graph pin always wins;
uncertain selection falls back to the conversation floor; the choice is
explained in one plain line with a way to override it.

## Deterministic router (default)

A graph matches when the prompt contains one of its declared phrases
(case-insensitive, whole words). **Exactly one** matching graph is selected.
Zero matches, or matches on more than one graph, fall back to conversation.
There is no score and no threshold, so there is nothing to tune or to
misreport, and the explanation is exact: *"running Decision Framework because
your message says 'pros and cons'"*.

## Create a graph for an unmatched prompt (optional)

In graphify mode, a unique phrase match still wins. With zero matches, both
interactive frontends ask whether to store the full message as instructions
and run it. The router journals the human choice and names the selected graph.
Declining, a phrase conflict, or an unmatched message on a pipe selects the
conversation floor. Cancelling the offer stops the turn.

The existing auto-tier prompt importer supplies the graph. Its ID derives from
the message digest, and the registry compiles the spec before saving it.
Repeated approvals reuse identical TOML. An occupied ID with different contents
fails the turn and preserves the registered graph. The generated graph has no
trigger phrases. The routing explanation gives its ID for explicit reuse.

## Embedding router (optional, added 2026-12-05)

`graffy chat --route=embeddings` sends the prompt and one text profile per
eligible graph in a single OpenAI-compatible embeddings request. Profiles
contain the name, description, tags, `route_when` and `route_on`. Explicit-only
graphs and prior conversation history are excluded. Both chat interfaces
disclose the endpoint, and `/chat` bypasses it for one turn.

Graffy compares the returned vectors locally using cosine similarity. A unique
closest graph at or above the configured minimum runs. Scores tied within
1e-12, or a best score below the minimum, select the conversation floor.
The endpoint, model and minimum are explicit choices. A malformed batch or a
failed call stops routing. The graph budget covers the call.

The router records each candidate's measured cosine similarity and the cutoff
in dedicated journal fields. The model call records the reported model, token
usage and request digest. Embedding the small catalog with the prompt keeps
the vectors in the same model space for each decision. This first version
re-embeds the eligible catalog on each routed turn. A persistent vector index
would need to track both the graph text and the model used to encode it.

## Decision-model router (optional)

Verified on 2026-11-15, not from memory:

- **Jev** — `GET https://api.typesafe.ai/v1/models` lists `jev-latest` and
  `jev-preview`. `POST /v1/systemone` takes `model`, `state` (the content) and
  named `questions`; a `choice` question takes `criteria` (choice name →
  when it applies) and returns `choice`, `confidence` and per-choice
  `probabilities`, plus `usage` token counts and the concrete model that
  answered. One live request with three candidate graphs returned a choice with
  its probabilities; that is a wiring check, not an accuracy evaluation.
- **Strands Decider** (github.com/strands-labs/strands-decider, Apache-2.0) —
  a family of open decision models that run locally, including on CPU. Its
  bundled server exposes the same `POST /v1/systemone` shape (`state`,
  `questions`, answers with `choice`/`noul`/`score`). It is a Python package
  the user installs and runs; graffy would talk to it over HTTP and bundle
  nothing, so there is no license inflow (ADR-0013).

Because both speak the same wire shape, one adapter with a configurable base
URL can serve either. Design constraints:

- A new seam in `graffy-core` (working name `Decider`), implemented outside
  core, in the same spirit as `ModelInvoker`: the only doorway to a decision
  model. The router node calls the seam; it never issues HTTP itself.
- **No hardcoded model names or endpoints.** Base URL and model come from
  configuration; a missing or unreachable decider fails loudly — it does not
  silently degrade to another router unless the user configured that fallback.
- The decider only chooses among **opted-in** graphs plus the conversation
  floor. Each candidate's criterion text is authored in that graph's TOML.
- The journal records what the decider reported — choice, confidence,
  probabilities, the answering model, token usage — attributed to that model.
  A confidence is the model's own report, not a graffy measurement, and a
  routing choice is never presented as proof the graph was the right one.
- **Threshold — resolved for now as "no default":**
  `GRAFFY_ROUTER_MIN_CONFIDENCE` is required and graffy refuses to start
  decider routing without it. The owner was asked whether to default to 0.9
  (citing Strands) and had not answered when this was built, so the option
  that invents nothing was taken; adopting a cited default later is a
  one-line change. Background:
- **The acceptance threshold was an open question.** Strands publishes a
  calibration claim for its own models (answers at confidence ≥ 0.9 are right
  about 95% of the time on its short unseen classification tasks). graffy has
  no such evidence for either model on graffy prompts, so it must not ship an
  invented default: either the user sets the threshold explicitly, or a
  default is adopted only with a cited source and a stated scope.
- **Hosted means the prompt leaves the machine.** Using Jev sends the user's
  prompt to api.typesafe.ai. It must be explicit opt-in and disclosed in the
  routing explanation. A local Strands Decider keeps the prompt local.
- `cost_usd` stays 0.0 (no pricing tables, AGENT.md rule 3); reported token
  usage is journaled as reported.

## Identity and MCW requirements

A router run is not a conversation turn. It needs a distinct run kind and a
routing-decision event (protobuf additions), and — exactly like rating runs
today — it must be excluded from session history hydration, boundary
exchanges, HRDM windows and the per-turn attempt counts in `graffy metrics`.
One human message stays one external exchange whether or not it was routed.
The target run should reference the router run that selected it.

MCW reading (from issue #17): routing is a Selection-stage act on the user's
intent IUs; a mis-route is an early Drift signal; the one-line explanation
keeps the constraint legible (anti-Constraint-Opacity). "No, just chat" is a
human correction and keeps its boundary role.

## Confirmed routing corrections (C4)

An operator can confirm a Selection-stage Drift correction with
`graffy lessons reroute <journal> --to <graph-id>` or `--plain`. Previewing
a journal, bypassing a turn with `/chat`, and editing an answer with `/correct`
make no durable routing change. A successful router journal identifies the
original human goal IU and graph decision. A routed turn can locate that
journal through its manifest link. The local lesson distiller records both
source event references, the chosen and preferred graph IDs, the prompt digest
and the relevant spec revisions in a separate control run.

Every routing mode consults the newest distinct confirmation for the exact
prompt digest and router revision before invoking its usual strategy. Only the
conversation floor or a currently opted-in graph at the confirmed revision can
be selected. If the preferred revision no longer fits, ordinary routing runs.
The learned decision names the confirmation receipt; its source and later use
can both be replayed. Confirmation applies across sessions within this Graffy
home. The prompt text and graph instructions stay out of the lesson index.
Exact matching limits what one operator judgment can teach.

## Default entry point (2026-12-05)

Running `graffy` starts a new live chat with the phrase router. A terminal on
both stdin and stdout opens the full-screen composer. Redirecting either
stream selects the line-by-line frontend. Both paths use the same routing
graph, lessons, per-message `/chat` override and resume commands.

The explicit commands retain their roles. `graffy tui` opens the journal
browser. `graffy chat` takes its routing, graph, session and model options
from the user. The default entry point uses the usual configured model tiers
for the graph that answers.
