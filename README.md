<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/graffy-logo-dark.svg">
  <img src="assets/graffy-logo-light.svg" alt="graffy" width="420">
</picture>

# graffy

**Chat with AI in your terminal. See what ran, check the sources and pick up where you left off.**

Every prompt, chat message, imported skill, tool call, and approval runs through a compiled TOML graph and produces an append-only run journal.

[![CI](https://github.com/rainmana/graffy/actions/workflows/ci.yml/badge.svg)](https://github.com/rainmana/graffy/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/rainmana/graffy?include_prereleases&sort=semver&label=release)](https://github.com/rainmana/graffy/releases)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache_2.0-blue.svg)](LICENSE)
[![Rust: stable, 2024 edition](https://img.shields.io/badge/rust-stable_%C2%B7_2024_edition-orange?logo=rust)](rust-toolchain.toml)
[![Platforms: Linux and macOS](https://img.shields.io/badge/platforms-linux_%C2%B7_macOS-informational)](#install-a-release-binary)
[![TUI: Ratatui](https://img.shields.io/badge/TUI-ratatui-8A2BE2)](https://ratatui.rs)
[![MCW Framework](https://img.shields.io/badge/built_on-MCW_Framework-0891b2)](https://github.com/rainmana/mcw-framework)

**[v0.1.0-alpha.8 prerelease](https://github.com/rainmana/graffy/releases/tag/v0.1.0-alpha.8)** · [Install and open chat](#quick-start) · [What's shipped and what's ahead](#project-checklist)

Start Graffy, choose a model or try the demo, and send a message. You can see which graph handled it, inspect the run journal, and resume the conversation in a new process.

</div>

## Try a developer workflow

**Source builds after alpha.8** add session search, handoffs and a live trace in chat. The alpha.8 downloads below predate these features.

Run `graffy` and choose a model or the echo demo. Try asking “What are the pros and cons of caching API responses?” Press **F2** to toggle the run trace and **Tab** after the answer to inspect the steps. Type `/correct Cache only public responses` to keep that correction with the conversation. The demo repeats input so you can try the workflow without a model key.

Type `/session` for the export command, then `/quit`. Back in your shell, try the following commands with the ID from the first one.

```console
$ graffy sessions "caching"
$ graffy handoff <ID>
$ graffy handoff <ID> --json > handoff.json
$ graffy chat --session <ID> --tui --route --offline
```

Omit `--offline` for a configured live model. Graffy reads code you paste into chat. It does not automatically read your working directory.

## At a glance

```console
$ graffy chat --offline --route
routing : on — may choose 'Decision Framework', 'Sequential Thinking'. Start a message with /chat to use plain conversation instead.

you> what are the pros and cons of renting?
routing : running 'Decision Framework' because your message says "pros and cons"
  · step: intake
  · step: ground
  · step: frame
  · step: evaluate
  · step: challenge
  · step: decide
  · step: respond

================ response (not model-reviewed) ================
[offline echo — no real model was consulted]
what are the pros and cons of renting?
details : graffy replay "~/.graffy/runs/<run-id>.journal" --tui
```

That is a plain-terminal chat turn (start-up lines trimmed, journal path shortened). The message was routed onto a registered graph by a rule you can read, the graph ran step by step, and the answer was released with an honest label. With the default configuration, this example runs locally with a deterministic echo model. An explicitly configured MCP tool or remote router can still make a network request. Add `--tui` for the full-screen conversation view.

## Why graffy?

Most agent harnesses treat the prompt as the program and leave orchestration hidden inside application code. graffy makes the orchestration a first-class artifact:

- **Graphs are data.** Nodes, edges, guards, budgets, evidence policy, and model-routing tiers live in readable TOML files that can be diffed, versioned, exported, and imported.
- **Runs are inspectable records.** Every run writes length-delimited protobuf events to an append-only `.journal` file and mirrors completed runs into embedded libSQL. `replay` folds those recorded events for inspection; it does not re-execute the graph.
- **Loops are bounded.** The compiler rejects unguarded cycles; the executor enforces visit caps and deadlines, requests remaining output-token ceilings, and stops on recorded budget exhaustion. Input token use and unpriced USD costs have limits described below.
- **Quality gates route visibly.** `verify` nodes return `PASS` or `REVISE`; revisions emit failure signals and move subsequent work up the graph's routing ladder.
- **Tools are graph nodes.** MCP tools are discovered over stdio and wrapped in generated facade graphs. Destructive or unannotated tools receive a human approval gate by default.
- **Human decisions are journaled.** Approvals show exact payloads and preserve decision input. Reject and resubmit a correction to change a payload. EOF and abandoned approvals release nothing and do not invent a human decision. In the plain terminal, enter the six-character code printed beneath the payload to approve, or `n` to reject. A fixed `yes` piped to `graffy run` rejects the gate.
- **Chat is graph execution.** `graffy chat` is a conversation in the plain terminal or a Ratatui view. Every message is one external turn through a compiled graph; one session carries the history; an answer appears only after the graph's release decision, with a delivery receipt.
- **Routing is journaled.** Starting `graffy` enables phrase routing. Each message can run on a graph that opted in. The router is itself a graph run that records why it chose, and you can override it per message.
- **MCW concepts are typed.** Information Units, evidence artifacts, the six coordination failure modes, five repair operations, and H/R/D/M samples are represented in the protobuf schema. The current runtime records IUs and evidence, detects judge-labelled failures and visit-cap exhaustion, and journals internal retry repair attempts, separately from human repair episodes.

## Quick start

### Install a release binary

Download the alpha.8 archive for the machine where you will run Graffy. Each contains the executable, license, notice, and README.

| Platform | Archive |
| --- | --- |
| macOS on Apple Silicon | [aarch64-apple-darwin.tar.gz](https://github.com/rainmana/graffy/releases/download/v0.1.0-alpha.8/graffy-v0.1.0-alpha.8-aarch64-apple-darwin.tar.gz) |
| Linux on x86-64 (static musl) | [x86_64-unknown-linux-musl.tar.gz](https://github.com/rainmana/graffy/releases/download/v0.1.0-alpha.8/graffy-v0.1.0-alpha.8-x86_64-unknown-linux-musl.tar.gz) |
| Linux on ARM64 (static musl) | [aarch64-unknown-linux-musl.tar.gz](https://github.com/rainmana/graffy/releases/download/v0.1.0-alpha.8/graffy-v0.1.0-alpha.8-aarch64-unknown-linux-musl.tar.gz) |

Extract the archive in an empty directory. From there, run:

```console
$ ./graffy --version
graffy 0.1.0-alpha.8
$ ./graffy
```

Choose a provider and model at the first-run prompt, or type `demo` to try the offline echo. To use `graffy` from other directories, put the executable in a directory on your `PATH`. The macOS binary is unsigned and unnotarized. The supported release targets are listed above.

### Build or install from source

Building from source uses stable Rust and a native C toolchain for bundled dependencies such as libSQL. Graffy compiles its protobuf schemas with the Rust `protox` crate.

```console
$ git clone https://github.com/rainmana/graffy
$ cd graffy
$ cargo install --locked --path .
```

Or build the whole workspace without installing:

```console
$ cargo build --workspace
```

### Open your first chat

For live chat, enter a model ID from your provider account or from `ollama list` when prompted. Type a message and press Enter. Type `/quit` to leave. After a completed turn, Graffy prints the command to resume that session.

Graffy saves the provider and model in `model-profile.json` in the Graffy data directory (normally `~/.graffy`). For a hosted provider, Graffy uses its API key from your environment or asks you to enter it privately for this process. A new process asks again unless you export the key. Run `graffy setup` to change your choice and open chat. The demo lasts one session.

Existing `GRAFFY_MODEL_*` settings skip first-run setup and override the saved model per tier. For scripts or redirected input, use a saved profile or set the model and credential environment variables. See [Live model configuration](#live-model-configuration).

### Initialize and run without a model

```console
$ graffy init
$ graffy graph list
$ graffy run graffy.builtin.conversation --prompt "hello" --offline
```

`--offline` uses a deterministic echo model. With `GRAFFY_RESEARCH_TOOL` unset, the default conversation exercises the real compiler, executor, journal, registry, and optional TUI locally. Graphs with `tool.invoke` nodes or an explicitly bound research source still call their MCP servers.

The run prints its journal path. Inspect it in plain text or in the TUI:

```console
$ graffy replay ~/.graffy/runs/<run-id>.journal --events
$ graffy replay ~/.graffy/runs/<run-id>.journal --tui
```

Use `graffy tui` to browse saved run journals.

## Chat

With your model tiers configured, run `graffy` to open full-screen chat with
phrase routing. If input or output is redirected, Graffy uses line-by-line
chat with the same routing. Start a message with `/chat` to skip the router
for that turn.

```console
$ graffy
$ printf '%s\n' 'help me decide between two apartments' | graffy
```

To try chat without configuring a model:

```console
$ graffy chat --offline --route    # line-by-line chat with phrase routing
$ graffy chat --offline            # plain terminal, line by line
$ graffy chat --offline --tui      # full-screen conversation view
```

Drop `--offline` once [model tiers are bound](#live-model-configuration). With `graffy chat`, each message runs the built-in conversation graph as its own journaled run in the session. Add `--route` to enable routing or `--graph <ID|PATH>` to pin a graph.

- **Follow-ups carry history.** Later messages receive the earlier visible exchanges. `graffy chat --session <ID>` reprints the recorded transcript without rerunning the graph. Resuming without `--graph` stays on the session's own graph. [Notebook chats](#ask-a-tinybrain-notebook-unreleased) also require the original TinyBrain engagement.
- **Answers appear only after release.** A turn that fails says that no answer was released, and the chat carries on. Plain chat then exits nonzero when it ends.
- **`--retry <N|auto>`** allows automatic extra attempts per turn, inside that turn's shared budget.
- **Piped input works** in plain chat: each line is a message, and end-of-input leaves. Piped lines are never read as approvals — with non-terminal input an approval gate is abandoned and nothing is released. `--tui` needs a real terminal.

Inside a chat:

| Input | Effect |
| --- | --- |
| `/correct <text>` | Sends a declared human correction (needs an earlier turn) |
| `/chat <text>` | Sends one message as plain conversation, skipping routing |
| `/help` | Shows chat commands locally |
| `/session` | Shows how to export this conversation in your shell |
| `/new` | Starts fresh without carrying earlier messages into the next turn |
| `/quit` or end-of-input | Leaves |
| `Ctrl-C` | Stops the running turn; when idle, leaves |

During a model call, chat and run show the step, elapsed seconds, and the number of text bytes received so far. The decision-model router shows elapsed time while it waits for its single reply. Plain terminals print progress to stderr. The answer appears after the graph releases it.

### Find a chat or hand it to another client

`graffy sessions` shows the ten most recent conversations. Pass a case-insensitive substring to find a prompt, correction or ID. The preview shows the newest matching request per chat. Use `--limit 5` to shorten the list or `--json` for scripts. Discovery scans journals locally, including custom paths in the index. An unreadable journal produces a warning.

`graffy handoff <ID>` prints the conversation and recorded attempts. It keeps corrections separate, includes only delivered answers, and leaves out approval exchanges, private drafts and internal retry feedback. The [versioned JSON format](docs/adr/0019-chat-handoff.md) links messages and tool receipts to local journal events. Run `graffy replay journal://<run-id>/<sequence>` with a link from the export to check its source on the original machine. Add `--tui` to open the full run inspector.

**Review before sharing.** The transcript may contain secrets or quoted tool output. The export writes to stdout and sends nothing to another client. Keep the original journals for replay. A handoff stops if the session loader detects missing, replaced or incomplete records.

### Routing messages onto graphs

```console
$ graffy chat --route              # deterministic trigger phrases
$ graffy chat --route=decider      # a decision model chooses
$ graffy chat --route=embeddings   # match the meaning of the message
$ graffy chat --route=graphify     # offer to save an unmatched message as a graph
$ graffy chat --tui --route        # all routing modes work in the TUI
```

A graph is eligible only if its spec opts in:

```toml
[graph]
id = "example.decide"
name = "Decide"
version = "0.1.0"
route_on = ["pros and cons", "help me decide"]
route_when = "The person wants help choosing between options."
```

Graphs without `route_on` — including everything graffy generates — are never selected automatically. Of the built-ins, Decision Framework and Sequential Thinking opt in. `--route` cannot be combined with `--graph`.

**`--route` (phrases).** A graph matches when the message contains one of its `route_on` phrases as whole words, ignoring case. Exactly one matching graph is selected. No match, or matches on more than one graph, runs plain conversation. There is no score and no threshold.

**`--route=graphify` (save a prompt).** Phrase matching works as above. If nothing matches, Graffy asks whether to save the full message as graph instructions and run it now. Accept to get a local graph you can reuse with `graffy chat --graph <ID>`. The graph uses the same draft and review steps as a prompt imported with `graffy graphify --prompt`. Sending the same message and accepting again reuses the same graph. Declining, ambiguous matches, and unmatched piped input all use plain conversation. Start a message with `/chat` to skip the router for that turn.

**`--route=embeddings` (match by meaning).** When no confirmed routing lesson applies, the routed message and the eligible graphs’ names, descriptions, tags, trigger phrases, and routing criteria go to your configured embeddings endpoint in one request. Graffy runs the single closest graph if its cosine similarity meets your cutoff. A tie or a score below the cutoff runs plain conversation. An unavailable endpoint or invalid response fails that turn. Use `/chat <message>` to skip the routing request.

| Setting | Value |
| --- | --- |
| `GRAFFY_EMBEDDING_URL` | Full OpenAI-compatible embeddings URL, including its path. HTTPS is required except on loopback. |
| `GRAFFY_EMBEDDING_MODEL` | Embedding model served at that URL. |
| `GRAFFY_ROUTER_MIN_SIMILARITY` | Minimum cosine similarity from −1 to 1. Choose a cutoff using examples from your catalog. |
| `GRAFFY_EMBEDDING_API_KEY` | Optional bearer token for that endpoint. |

The startup message identifies the endpoint before routing. The journal records the actual model, its reported input tokens, and the score for each candidate. `--offline` uses deterministic replies for drafting and review. Embedding routing can still contact its configured endpoint.

**`--route=decider` (decision model).** A small decision model is asked which opted-in graph fits, using each graph's `route_when` sentence (or its description). The adapter speaks the `POST /v1/systemone` shape used by TypeSafe's hosted Jev and by a self-hosted [Strands Decider](https://github.com/strands-labs/strands-decider) server. Nothing is defaulted:

| Variable | Meaning |
| --- | --- |
| `GRAFFY_DECIDER_URL` | Required. Service root, e.g. `https://api.typesafe.ai` or `http://127.0.0.1:8000` |
| `GRAFFY_ROUTER_MIN_CONFIDENCE` | Required. A number from 0 to 1; a pick the model reports below it is not followed |
| `GRAFFY_DECIDER_MODEL` | Optional. A model name the service accepts |
| `GRAFFY_DECIDER_API_KEY` | Optional. Sent as a Bearer token |
| `GRAFFY_DECIDER_TIMEOUT_SECS` | Optional. Positive whole seconds for the entire HTTP request. When unset, the routing graph alone sets the deadline (30 seconds in the shipped graph). |

- **Messages that need the decision model are sent to that endpoint.** The chat says which one before anything is sent. `/chat <text>` keeps a message out of routing.
- The confidence is the model's own report, journaled as such with the answering model, the endpoint, and your threshold. It is not a graffy measurement, and a routing choice is not evidence the graph was right.
- An unreachable decider, or an unusable answer, fails the turn. It never falls back to phrases.
- Plain `http://` is accepted only for `localhost`, `127.0.0.1`, and `[::1]`.

Graffy has routed chat turns through hosted Jev and a local Strands Decider server. The local check used the 2B Strands model on CPU with offline drafting and review. `graffy doctor` checks the settings without contacting the endpoint. [Setup and repeatable Strands test](docs/decider.md)

In all modes, a confirmed routing correction for the exact prompt takes precedence. The router is its own journaled run of `graffy.builtin.router`. It is never a conversation turn: it is excluded from session history and exchange counts, and `graffy metrics` reports it separately.

## Live model configuration

The setup choice supplies one default model for the built-in `fast`, `balanced`, and `frontier` tiers. Set an environment variable to choose a different model for a specific tier or to configure a custom tier.

```text
GRAFFY_MODEL_FAST=provider:model
GRAFFY_MODEL_BALANCED=provider:model
GRAFFY_MODEL_FRONTIER=provider:model
```

Supported providers:

| Provider prefix | Required configuration |
| --- | --- |
| `anthropic` | `ANTHROPIC_API_KEY` |
| `openai` | `OPENAI_API_KEY` |
| `openrouter` | `OPENROUTER_API_KEY` |
| `venice` | `VENICE_API_KEY` |
| `ollama` | No key; optional `OLLAMA_API_BASE_URL` |

A graph only requires the tiers it actually reaches, but the built-ins can use `fast`, `balanced`, and `frontier` as work escalates. Bind all three for predictable live runs:

```console
$ export GRAFFY_MODEL_FAST=ollama:<fast-model>
$ export GRAFFY_MODEL_BALANCED=ollama:<balanced-model>
$ export GRAFFY_MODEL_FRONTIER=ollama:<frontier-model>
$ graffy doctor
$ graffy run graffy.builtin.conversation --prompt "Explain the tradeoffs in this design" --tui
```

Replace the placeholders with model identifiers available from your provider. `graffy doctor` reports tier bindings and whether credential variables are present without printing their values.

Live calls use **provider defaults for optional output limits**. Anthropic
requires a limit: Graffy retrieves `max_tokens` and the resolved model ID from
Anthropic's Models API, caches them together for five minutes in this process,
and caps the request by the remaining graph budget. Discovery failures stop
before inference with instructions; Graffy does not guess a model limit.

`GRAFFY_MAX_OUTPUT_TOKENS_<TIER>` accepts `auto` (the default), `omit`, or a
positive integer such as `2048`. `omit` keeps the limit field absent, including
for OpenAI aliases that reject it; Anthropic cannot use `omit`. A numeric value
is an explicit override and bypasses discovery, so verify it against your
model's documentation. OpenAI's Models API does not report token ceilings.
See [provider policy and sources](docs/adr/0018-provider-output-policy.md).

Each call reserves one token per UTF-8 byte of system and prompt text, plus
64 for framing, before dispatch. This estimate can stop a call early; it is
not an exact tokenizer count. When a limit is sent, it is also capped by the
remaining budget after that reserve. **When omitted, the provider controls the
output length, so one call can exceed the remaining graph budget.** Actual
reported usage still controls accounting and stops further graph work when
exhausted. Neither mode guarantees an exact spend ceiling.

**Long conversations.** A continued chat or `run --session` measures the current
request and confirmed visible history in UTF-8 bytes. When they exceed the limit,
Graffy runs its conversation-compaction graph locally. The graph gives recurring
lines a short reference and includes their exact text in a legend for the model.
The opening human turn and explicit corrections stay verbatim. Every original
contribution must reconstruct exactly, including qualifications and falsification
conditions anywhere in a message.

Your notice reports the original and compacted sizes, the limiting setting and
the journal path. If distinct text still takes too much space, Graffy records an
`Overcompression` signal and stops before drafting. Raise the limit, shorten
the current request or start a new session. Use `/correct <text>` or
`run --session <ID> --correction` to identify a correction.
[Compaction and receipts](docs/adr/0017-conversation-compaction.md)

Set `GRAFFY_CONTEXT_MAX_BYTES_<TIER>` to a positive byte count for the model
bound to that tier. For example, with `GRAFFY_CONTEXT_MAX_BYTES=12000` and
`GRAFFY_CONTEXT_MAX_BYTES_FRONTIER=4000`, a continued default chat selects at
most 4,000 bytes of request and history because a revision can use `frontier`.
A graph that uses only `balanced` gets 12,000. `graffy doctor` lists the settings.

Each tier uses its own setting first, then the global setting, then the graph's
token budget divided by its number of model and verify nodes (100,000 bytes
for default chat). Graffy uses the smallest applicable limit so the draft, its
review, and any retries share one history. The selected graph determines
which tiers apply. A graph without a token budget has no derived limit.
System text, evidence, draft output and review feedback can add further bytes
to an individual provider request.


> [!NOTE]
> Provider token counts are recorded when the provider returns them. USD pricing tables are not implemented yet, so live model calls deliberately record `cost_usd = 0.0`; USD budget and cost output should not yet be treated as real spend accounting.

## Built-in graphs

Built-ins are ordinary TOML specs. They are automatically seeded into the registry and can be exported, edited, and re-imported.

| Graph ID | Pipeline | Purpose |
| --- | --- | --- |
| `graffy.builtin.conversation` | intake → ground → draft → verify → respond | Minimum governed conversation path with a guarded draft-revision loop |
| `graffy.builtin.conversation.gated` | conversation floor → human approval → respond | Shows the exact reviewed draft and requires human approval before release |
| `graffy.builtin.reasoning.sequential-thinking` | plan → think → critique → synthesize | Structured reasoning with a guarded critique loop |
| `graffy.builtin.reasoning.decision-framework` | frame → evaluate → challenge → decide | Options, criteria, weighted evaluation, challenge, and recommendation |
| `graffy.builtin.router` | intake → route | Chooses which opted-in graph a chat message runs on (see [routing](#routing-messages-onto-graphs)); run by `graffy chat --route`, not directly |

Run a built-in by registry ID or run a TOML file directly:

```console
$ graffy run graffy.builtin.reasoning.sequential-thinking --prompt "Design a falsifiable experiment" --offline
$ graffy run graphs/reasoning.decision-framework.toml --prompt "Choose a journal format" --offline
```

## Command reference

Global option: `-v` enables debug logs and `-vv` enables trace logs. Without it, plain commands log warnings and errors only, and a TUI logs nothing. `RUST_LOG` overrides either default (for example `RUST_LOG=info`). Log lines are written to stderr.

| Command | What it does | Important options |
| --- | --- | --- |
| `graffy` | Opens chat with phrase routing, using the full-screen composer in a terminal | — |
| `graffy tui` | Opens the journal browser | — |
| `graffy sessions [QUERY]` | Find chats by prompt, correction or ID | `--limit <N>`, `--json` |
| `graffy handoff <ID>` | Print a conversation and its recorded sources | `--json` |
| `graffy setup` | Chooses a default model and opens chat, or starts a one-session echo demo | — |
| `graffy init` | Creates the graffy home, run directory, database, and built-in graph records | — |
| `graffy doctor` | Shows version, data paths, store counts, tier bindings, and credential presence | — |
| `graffy run <SPEC> --prompt <TEXT>` | Runs a TOML path or registered graph ID | `--offline`, `--tui`, `--journal <PATH>`, `--retry <N|auto>`, `--session <ID>`, `--correction` |
| `graffy chat` | Conversation where every message runs as a graph turn | `--tui`, `--route[=phrases|decider|graphify|embeddings]`, `--graph <ID|PATH>`, `--session <ID>`, `--retry <N|auto>`, `--offline` |
| `graffy replay <JOURNAL>` | Folds a journal into a run summary | `--events`, `--tui` |
| `graffy lessons` | Lists confirmed repairs and routing preferences with their journal receipts | — |
| `graffy lessons distill <FAILURE_JOURNAL> <RETRY_JOURNAL>` | Previews a linked repair and saves advice when you confirm the repair ID | `--confirm <REPAIR_ID>` |
| `graffy lessons reroute <JOURNAL>` | Preview or correct the graph selected for a message | `--to <GRAPH_ID>`, `--plain` |
| `graffy runs` | Lists indexed runs | `--limit <N>`; default `10` |
| `graffy metrics` | Folds journals into per-run and aggregate MCW/runtime metrics | `--dir <PATH>`, `--json` |
| `graffy rate <SESSION>` | Human HRDM calibration over the boundary transcript | `--rater`, `--blinded`, `--segmentation <JSON>`, `--dir` |
| `graffy graph list` | Lists registered graphs | — |
| `graffy graph export <ID>` | Writes a registered graph as shareable TOML | `--out <PATH>`; default `<id>.toml` |
| `graffy graph import <PATH>` | Parses, compiles, validates, hashes, and registers a TOML graph | — |
| `graffy graphify <PATH>` | Converts a skill or prompt file into a governed graph | `--name <NAME>`, `--prompt`, `--mode auto|guided|collaborative` |
| `graffy mcp add <NAME> --stdio <COMMAND>` | Discovers a stdio MCP server and optionally generates one facade graph per tool | `--role`, `--evidence-level`, `--knowledge`, `--skip-interview`, `--no-facades` |
| `graffy mcp list` | Lists registered MCP transport bindings and metadata | — |

Run `graffy <command> --help` for the exact syntax supported by the installed version.

### Retries with repair feedback

```console
$ graffy run graffy.builtin.conversation --prompt "..." --retry 2
$ graffy run graffy.builtin.conversation --prompt "..." --retry auto
```

`--retry N` permits `N` extra attempts. `--retry auto` permits up to three extra attempts. Failed attempts only retry when graffy can harvest a failure signal; the judge's critique is injected into the next attempt as a correction IU, and all attempts share one session ID while keeping separate journal files.

Retries share one whole-turn token/time/recorded-cost budget. Deadline expiry
interrupts waiting models, tools, and approvals. Cancelling local work cannot undo
an external effect or guarantee a provider stopped. Failed runs return nonzero.

`graffy run --tui` shows a single run: retries and session continuation need
plain `graffy run`, or [`graffy chat --tui`](#chat) for an interactive session.

### Session continuation and calibration

```console
$ graffy run graffy.builtin.conversation --prompt "Follow up" --session <session-id>
$ graffy run graffy.builtin.conversation --prompt "Correction: use the other config" --session <session-id> --correction
$ graffy rate <session-id> --rater <name> --blinded
$ graffy rate <session-id> --rater <name> --segmentation correction.json
```

Continuation uses confirmed delivered history, including indexed custom journals.
Unknown sessions and incomplete/corrupt history fail explicitly. `--correction`
requires an existing session. For an interactive conversation use [`graffy chat`](#chat).

Ratings use pinned anchors and complete five-exchange windows, not five runs.
They remain **draft calibration data**. A reviewed segmentation file can correct
exchange/window/episode boundaries while preserving the full original proposal.
Open repair episodes are right-censored and receive no numeric total repair cost.
See [the v2 draft adaptation](docs/mcw/alpha6-adaptation.md) for the JSON format,
citation rules and prospective reliability protocol.

### Correct a routing mistake

If Graffy chooses the wrong graph, use the journal printed by chat or listed by
`graffy runs`. Preview the original prompt and choice, then confirm the graph
that should handle the same message next time.

```console
$ graffy lessons reroute turn.journal
$ graffy lessons reroute turn.journal --to graffy.builtin.reasoning.decision-framework
```

Use `--plain` to teach ordinary conversation. Both the router journal and the
journal of the turn it selected are accepted. A matching lesson applies across
routed chats and sessions, including the TUI. Graffy checks the exact prompt
and the revisions of the router and preferred graph before using it. Other
messages route normally. Pinned graphs and the one-turn `/chat` bypass take
precedence. To change a preference, confirm a different choice using a later
routed turn. `graffy lessons` lists confirmations and their journal receipts.

### Lessons from confirmed repairs

Use `graffy lessons distill` with an attempt journal and its immediate retry.
The preview shows each repair ID, the linked failure signal and the repair
summary. After inspecting both runs, confirm the repair that resolved the
specific failure. `graffy runs` lists indexed run IDs and journal paths.

```console
$ graffy lessons distill first.journal retry.journal
$ graffy lessons distill first.journal retry.journal --confirm <REPAIR_ID>
$ graffy lessons
```

The distiller runs a local graph and records both source event references.
Use `graffy replay <distillation-journal> --events` to inspect them.
The listing groups confirmed pairs by graph revision and prompting advice.
For example, a confirmed overcompression repair can remind a future draft
to list the distinctions and exceptions a summary must preserve. Future
`run` and `chat` turns on the same graph ID and exact TOML hash receive the
advice as a journaled `durable-lesson` IU. Reconfirming a repair counts it once.
[Lesson design and evidence limits](docs/adr/0016-confirmed-repair-lessons.md)

### Metrics

```console
$ graffy metrics
$ graffy metrics --json > metrics.json
$ graffy metrics --dir /path/to/journals
```

The metrics fold reports recorded run outcomes, tokens, model/tool calls, IUs, evidence levels, failure modes, repairs, visit-cap hits, escalation outcomes, and H/R/D/M sample counts. Routing runs and the tokens a decision-model router reported are counted separately, never as execution runs. It does not estimate missing values.

## Graphify skills and prompts

Graphification turns text into a five-node governed graph:

```text
intake → ground → apply → verify → respond
                   ▲         │
                   └─ revise ┘
```

A Markdown file with YAML-style frontmatter or a `#` heading is treated as a skill. Use `--prompt` to force raw-prompt handling.

```console
$ graffy graphify ./SKILL.md
$ graffy graphify ./prompt.txt --prompt --name daily-standup
$ graffy graphify ./SKILL.md --mode guided
$ graffy graphify ./SKILL.md --mode collaborative
```

Modes:

- `auto` generates, validates, and registers the graph immediately.
- `guided` opens a review surface before registration; non-interactive use prints the TOML and asks for confirmation. EOF rejects.
- `collaborative` adds node-description editing, model-tier cycling, and system-knowledge editing through `$EDITOR`. It requires an interactive terminal.

Generated artifacts record the actual involvement mode in their authorship metadata.

## MCP tools as graph facades

graffy currently supports MCP servers over **stdio**.

```console
$ graffy mcp add filesystem --stdio "npx -y @modelcontextprotocol/server-filesystem /path/to/share"
$ graffy mcp list
$ graffy graph list
```

During registration graffy:

1. starts the server and performs the MCP handshake;
2. discovers tools, annotations, and available no-required-argument prompts;
3. seeds each tool as `evidence` or `effector`;
4. records the logical server-to-transport binding in the local store;
5. generates and validates a facade graph unless `--no-facades` is set.

Facade shape:

```text
intake → prepare → [approve] → invoke → digest → verify → respond
```

On REVISE, the digest is regenerated and reviewed without re-invoking the tool. Existing stored facades are not silently rewritten; regenerate them to adopt this gate.

Read-only tools are treated as evidence tools. Destructive tools are effectors. Unannotated tools default conservatively to effectors unless `--role evidence` is explicitly supplied. Effector facades include the human approval node.

Useful registration options:

```console
$ graffy mcp add <name> --stdio "<command>" --role evidence
$ graffy mcp add <name> --stdio "<command>" --evidence-level L2
$ graffy mcp add <name> --stdio "<command>" --knowledge "How and when this server should be used"
$ graffy mcp add <name> --stdio "<command>" --skip-interview
$ graffy mcp add <name> --stdio "<command>" --no-facades
```

When the server provides no prompt-based usage knowledge and registration is interactive, graffy asks a three-question usage interview. The answers can refine the default role and become context for each generated facade's argument-preparation node.

Only complete MCP tool responses containing text or structured JSON are handled today. Streamable HTTP transport, elicitation/input-required responses, and MCP tasks are not yet implemented.

### Ground a conversation with an MCP tool

Set `GRAFFY_RESEARCH_TOOL` to one registered `server/tool` to send the current message to that tool at the ground step of each default or gated conversation turn. This works in plain chat, TUI chat, and `run`. The tool receives only the current message. The configured drafting and reviewing models receive the returned evidence.

Try it from the repository root with the included echo server and an offline model:

```sh
graffy mcp add fixture --stdio "python3 crates/graffy-mcp/tests/fixture/mini_server.py" --no-facades --skip-interview
GRAFFY_RESEARCH_TOOL=fixture/echo graffy chat --offline
```

In PowerShell, set `$env:GRAFFY_RESEARCH_TOOL = 'fixture/echo'` before starting chat. The fixture returns `fixture-echo:` followed by your message. `--offline` selects the echo **model**; an explicitly bound MCP tool still runs. Leave the variable unset for ordinary chat.

Graffy checks the tool's live read-only annotation before each lookup. It puts the message into the tool's one required string field (or its sole string field if all fields are optional). A successful text or structured JSON result up to 16 KiB becomes an L1 observation linked to the draft. A failed lookup stops the turn before drafting. A custom graph can opt in with `source = "mcp.research"` on its research node and `context_roles = "research-result"` on its model node.

### Ask a TinyBrain notebook (unreleased)

Use a dedicated [TinyBrain v4](https://github.com/rainmana/tinybrain) notebook
containing material you can share with your configured draft and review providers.
The following PowerShell example uses a new, disposable notebook and the offline
echo model. Run it with both executables on PATH, from a directory whose absolute
path has no spaces. Graffy's current `--stdio` registration splits on whitespace.

```powershell
$notes = Join-Path $PWD "graffy-notes"
tinybrain --data-dir $notes init
"The cobalt delivery moved to Thursday." | tinybrain --data-dir $notes observation put delivery --source "Shift log"
$id = (tinybrain --data-dir $notes observation show delivery | ConvertFrom-Json).engagement_id
graffy mcp add notebook --stdio "tinybrain --data-dir $notes mcp" --no-facades --skip-interview
graffy chat --offline --tinybrain "notebook/$id"
```

Ask **When is the cobalt delivery?** Add `--tui` for Ratatui. Omit `--offline`
for configured models. The offline echo shows the evidence verbatim. Each
message, including a correction or `/chat`, searches that notebook. Only the
current message goes to search. Both models see the selected notes and the
usual conversation context. The journal and local database retain evidence.

Graffy checks the engagement UUID, then reads up to three matching text originals.
It checks their IDs, attribution, timestamps, lengths and SHA-256 hashes, and
adds a numbered source list **before** review. A hash verifies the bytes.
Review still has to decide whether they support the answer. Empty searches,
oversized results (16 KiB research limit), missing tools and unverifiable
originals stop before drafting. Try narrower search terms if needed.

Use the printed resume command with the same notebook UUID. Opening the
transcript alone sends no query. Start a new chat to change notebooks or
return to ordinary chat. This mode excludes `--route` and `--graph` and
ignores `GRAFFY_RESEARCH_TOOL`. No TinyBrain writes are requested.
See [ADR-0020](docs/adr/0020-tinybrain-recall.md).

## TUI controls

### Chat view (`graffy chat --tui`)

| Key | Action |
| --- | --- |
| `Enter` | Send the message. While a turn is running, the draft is kept instead of sent |
| Mouse wheel, `↑` / `↓` | Scroll the transcript |
| `Ctrl-U` / `Ctrl-D`, `PageUp` / `PageDown` | Scroll half a page |
| `F2` | Toggle the live trace. It opens automatically at 104 columns by 22 rows or larger and uses a compact status line when space is tight |
| `Tab` | Open read-only run details for the latest run (`q` returns) |
| `Ctrl-A` / `Ctrl-R` | Approve / reject when an approval is showing |
| `Ctrl-C` | Stop the running turn; when idle, quit |

Approvals in chat take Ctrl chords on purpose: text typed as a prompt appears can never decide a gate. The delivery receipt is recorded only after the frame showing the answer has been drawn. Recorded text is stripped of control characters before it is rendered. Mouse capture provides wheel scrolling; selecting text then needs your terminal's modifier key (Option on macOS terminals, Shift on most others). In the message box, `←` / `→`, `Home` / `End`, `Backspace`, `Delete`, and `Ctrl-W` (delete the previous word) edit the draft anywhere; paste lands at the cursor.

### Run and replay views

| Key | Action |
| --- | --- |
| `Tab` | Switch between run overview and step inspector |
| `↑` / `↓` | Select a node |
| `j` / `k` or `PageDown` / `PageUp` | Scroll detail |
| `q` / `Esc` | Quit |

During an approval: `a` approves the displayed payload, `r` rejects, and arrows scroll it. `q`/`Esc` abandons the question and cancels unfinished execution. Edits require rejection and a new correction turn. The terminal output receipt confirms successful write/flush, not human attention or understanding.

### Graphify review

`a` or `Enter` accepts after a fresh compiler check; `r`, `q`, or `Esc` rejects; `n` renames; `↑`/`↓` selects nodes; `j`/`k` scrolls; `?` opens help. Collaborative mode additionally uses `d` to edit a node description, `t` to cycle a model tier, and `s` to edit system knowledge.

## Data and persistence

A new installation stores its data in `~/.graffy` by default.

```text
~/.graffy/
├── graffy.db           # embedded libSQL registry and queryable indexes
├── model-profile.json  # provider and model saved by setup, when configured
└── runs/               # canonical append-only .journal files
```

Override it with either variable; `GRAFFY_DATA_DIR` has precedence and is retained for compatibility:

```console
$ export GRAFFY_HOME=/path/to/graffy-home
# or
$ export GRAFFY_DATA_DIR=/path/to/graffy-home
```

Graffy also recognizes the earlier platform-specific data directory when it contains an existing `graffy.db`. The database stores graphs, run/session indexes, mirrored journal events, MCP server bindings, and confirmed lessons. The journal file remains the canonical run record.

## Graph format and runtime

A graph spec contains metadata, policies, nodes, and directed edges:

```toml
[graph]
id = "example.reviewed-answer"
name = "Reviewed Answer"
version = "0.1.0"

[policy.evidence]
mode = "strict"
min_level = "L1"

[policy.budget]
max_tokens = 200000
max_usd = 1.0
max_seconds = 300

[policy.routing]
ladder = ["fast", "balanced", "frontier"]
on_quality_fail = "escalate"

[[node]]
id = "intake"
kind = "intake"

[[node]]
id = "draft"
kind = "model"
model_tier = "balanced"

[[edge]]
from = "intake"
to = "draft"
```

The general-purpose executor provides `intake`, `research`, `model`, `verify`, `respond`, `approval`, and `tool.invoke`. Routed chat supplies the `router` node with its catalog. Conversation compaction and lesson confirmation each supply a specialized node to their own local graph. Unknown kinds fail loudly at runtime. Back-edges must be guarded; guards currently support truthy facts, `==`, `!=`, and `&&`.

Normal executor runs can journal the graph ID/version, graffy version, graph-spec SHA-256, session ID, evidence policy, node transitions, IUs, evidence, model and tool calls, routing decisions, approvals, budget events, failure signals, repair actions, routing decisions about which graph a message ran on, and final status. The manifest identifies the spec by its hash. Model-call and tool-call records include request or argument hashes. Other events can contain the message, reviewed answer, evidence, or prepared approval payload in readable form. Failed or truncated execution can leave a partial journal.

## Current boundaries

- Research supports one explicitly bound read-only MCP query tool. Memory recall, automatic source selection, and multi-source synthesis remain open.
- The `intake` node records the complete prompt as one L1 goal IU; it does not yet perform the decomposition described by the built-in graph prose.
- Reviewers receive the original request and source IUs already consumed by the draft, through the graph-configured reviewer provider. Receipt/support checks are deterministic; claim entailment remains model-judged. Prompt receipts alone do not prove factual claims.
- `policy.routing.on_quality_fail` accepts `escalate` or `halt`. Different tiers use a different provider/model only when environment bindings make them different.
- Human H/R/D/M ratings are available through `graffy rate`. Broader MCW streaming detectors and a model rater remain open. Current detection covers judge-labelled review failures, visit-cap exhaustion and compaction refusals.
- The database indexes runs, graphs, tools, and confirmed lessons. Episodic FTS memory, vector retrieval, temporal knowledge graphs, and layered recall are not implemented yet.
- Multi-persona `agent.conversation` execution and benchmark/evaluation runners are scaffolded, not active node kinds.
- Token counts are accounted after calls; a remaining output-token request is not a hard bound on total input plus output. Provider pricing tables and real USD spend accounting are still open.
- Conversation compaction can shorten repeated lines. Distinct text may still exceed the smallest applicable tier limit and stop a continued turn.
- Bare `graffy` starts phrase-routed chat. An explicit `graffy chat` enables routing with `--route`. `graffy run` runs the graph you name.
- The chat TUI has no click-to-select or multi-line cursor movement with `↑` / `↓` (those scroll the transcript), and with `--retry` its run details show only the latest attempt. The release workflow exercises first-run chat in a pseudo-terminal on Linux and macOS. Windows Terminal and WSL layout still need verification.
- MCP is stdio-only, and its stored argument tail is space-separated; complex shell quoting is not preserved as a shell would preserve it.
- Existing `--journal` paths are rejected. Legacy responses without delivery receipts remain inspectable but are excluded from confirmed conversation history.
- The TUI may show overlapping text under some Windows Terminal/WSL resize and glyph-width combinations; see [Known Issues](docs/KNOWN-ISSUES.md).

See [the roadmap](docs/ROADMAP.md) and [open GitHub issues](https://github.com/rainmana/graffy/issues) for planned work.

## Development

Required gates (Rust stable plus `python3`, which the hermetic MCP fixture uses):

```console
$ cargo fmt --all --check
$ cargo clippy --workspace --all-targets -- -D warnings
$ cargo test --workspace
```

CI runs formatting and Clippy on Linux and tests the workspace on Linux and macOS. On release tags, the native builders extract each archive, verify its version, send a message through the first-run demo, check its journals, and require a clean exit before publication. The MCP crate also contains an ignored live-server integration test:

```console
$ cargo test -p graffy-mcp -- --ignored
```

The required gates never contact a model. An opt-in smoke test drives one real provider through the real executor; bind `GRAFFY_MODEL_BALANCED` and `GRAFFY_MODEL_FRONTIER` to `provider:model`, set that provider's key, and run the test for its family by name:

```console
$ cargo test --test live_provider live_hosted -- --ignored --nocapture   # anthropic | openai | openrouter | venice
$ cargo test --test live_provider live_ollama -- --ignored --nocapture
```

See [the live smoke guide](docs/live-smoke.md) for the environment, what a pass means, and how to read a failure.

Project guidance:

- [AGENT.md](AGENT.md) — invariant, architecture seams, development discipline, and current project state
- [Architecture](docs/ARCHITECTURE.md) — design and crate map
- [ADRs](docs/adr/README.md) — architectural decisions and rationale
- [Roadmap](docs/ROADMAP.md) — phases and tabled design breadcrumbs
- [Known issues](docs/KNOWN-ISSUES.md) — observed field issues
- [Contributing](CONTRIBUTING.md) — contribution requirements
- [Changelog](CHANGELOG.md) — release history
- Logo: `assets/graffy-logo-*.svg`, original to this project and covered by its license
- [NOTICE](NOTICE.md) — third-party lineage and attribution

## License

[Apache-2.0](LICENSE). Releases up to and including v0.1.0-alpha.6 were published under
GPL-3.0-or-later; see [ADR-0013](docs/adr/0013-apache-2-relicensing.md).

Third-party concepts and dependencies are credited in [NOTICE.md](NOTICE.md), including the Apache-2.0 [Meta-Context Window Framework](https://github.com/rainmana/mcw-framework) by W. Alec Akin and the MIT-licensed projects that informed parts of graffy's design.

## Project checklist

### Available in alpha.8

- [x] Install a single binary on Apple Silicon or Linux x86-64/ARM64, choose a model in the terminal, or open the one-session demo. [Quick start](#quick-start)
- [x] Chat with visible model progress, cancel a turn, resume a session, and replay the journal. Apply per-tier context limits and preserve explicit corrections and falsification conditions during compaction. [Chat](#chat) · [Compaction policy](docs/adr/0017-conversation-compaction.md)
- [x] Route by phrase, decision model, or embeddings. Save an unmatched prompt as a graph and teach Graffy a corrected route for an exact message. [Routing](#routing-messages-onto-graphs)
- [x] Ground conversation in a registered read-only stdio MCP tool. Generate tool graphs with approval gates for effectful actions. [MCP tools](#mcp-tools-as-graph-facades)
- [x] Retry with recorded repair feedback under a shared turn budget. Confirm a repair to reuse its advice on the same graph revision. [Retries](#retries-with-repair-feedback) · [Lessons](#lessons-from-confirmed-repairs)
- [x] Export run metrics and collect human ratings of coordination health, drift, and misattribution over five-exchange windows. Rate repair cost per repair episode. [Metrics](#metrics) · [Human calibration](#session-continuation-and-calibration)

### Open work

- [ ] Stop automatic retries when feedback shows no improvement. Evaluate the quality of critiques and compare model ratings with human ratings. [Retry follow-up](https://github.com/rainmana/graffy/issues/1) · [Model rater](https://github.com/rainmana/graffy/issues/2) · [Calibration](https://github.com/rainmana/graffy/issues/4)
- [ ] Add provider pricing for USD budgets and portable research bundles containing journals, pinned specs, and metrics. [Pricing](https://github.com/rainmana/graffy/issues/5) · [Bundles](https://github.com/rainmana/graffy/issues/6)
- [ ] Let a model propose multi-node graphs and let a reviewer add, remove, or rewire nodes before registration. [Graph proposals](https://github.com/rainmana/graffy/issues/7) · [Structural editing](https://github.com/rainmana/graffy/issues/8)
- [ ] Support streamable HTTP MCP servers and extend memory beyond session history and confirmed lessons. [MCP transport](https://github.com/rainmana/graffy/issues/10) · [Memory roadmap](docs/ROADMAP.md)
- [ ] Reproduce the reported WSL text overlap and refine the terminal interface. [WSL report](https://github.com/rainmana/graffy/issues/15) · [TUI design](https://github.com/rainmana/graffy/issues/9)
- [ ] Explore configurable themes and accessibility settings, LangGraph export with documented execution differences, and graph-driven registry maintenance. These are deferred projects. [Themes](https://github.com/rainmana/graffy/issues/11) · [Export](https://github.com/rainmana/graffy/issues/13) · [Registry maintenance](https://github.com/rainmana/graffy/issues/14)
- [ ] Add signed and notarized macOS releases, a Homebrew tap, and a documentation site. These distribution items are deferred. [Signing](https://github.com/rainmana/graffy/issues/12) · [Homebrew](https://github.com/rainmana/graffy/issues/28) · [Docs site](https://github.com/rainmana/graffy/issues/25)
