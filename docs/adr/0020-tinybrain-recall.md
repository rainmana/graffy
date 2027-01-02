# ADR-0020 — Read original observations from one TinyBrain notebook

## Decision

An operator starts plain or Ratatui chat with
`--tinybrain SERVER/ENGAGEMENT_UUID`. This pins the
[notebook conversation graph](../../graphs/conversation.tinybrain.toml).
The UUID scopes the graph ID and thus the spec hash used for confirmed lessons.
Graffy registers the compiled graph without replacing an occupied ID. Only the
explicit chat option installs the three notebook node implementations.
A graph import cannot choose a local server or switch on this access.

Each attempt uses the ordinary turn runner, journal, model tiers, cancellation
and budget checks. Revisions inside an attempt reuse its selected sources.
A new attempt reruns the lookup. History and corrections go through the same
context policy as ordinary chat. Resume requires the same notebook and
graph revision across the session. The
server process starts inside the first scope node. Opening a transcript or
replaying a journal initiates no MCP call.

## Read path

The interface follows the [TinyBrain v4 MCP contract](https://github.com/rainmana/tinybrain/blob/v4.0.0-beta.8/v4/README.md#mcp-stdio).
The operator trusts a local, launch-bound server. Each call requires exactly
one live declaration of its tool with a positive read-only hint and no
destructive hint. Explicit write-enabled registrations are rejected.

1. **Scope.** `list_observations` with a fixed all-zero digest filter and a
   limit of one checks the engagement UUID before disclosing the question.
   This tool supplies the UUID that search omits. Ignore any returned rows.
2. **Search.** Send just the current message to `search_observations`, with
   a limit of three. Stop on zero, duplicate, malformed or excess matches.
3. **Retrieval.** `read_artifacts` takes exactly the ordered IDs. Verify the
   batch and item UUIDs, cardinality, order, source and ingestion time.
   Decode base64, check the length and SHA-256 on the original bytes, then
   require nonempty UTF-8 text without NUL. Reject the entire selection on
   error. Bound search plus read responses and formatted evidence plus source
   list separately at 16 KiB each. This bounds accepted material after MCP
   transport decoding. A full page discloses possible omissions.
4. **Draft and review.** Include numbered JSON observations as untrusted data.
   Attach the source list to the draft before the existing review gate. The
   model receipt hashes the completion alone. Review, release and delivery
   refer to the same draft including the list. Inline references are requested
   from the model. The list identifies material provided to it, without
   guaranteeing support for each claim.

## MCW and trust boundaries

Each successful MCP call has a distinct argument hash and result receipt.
A failed semantic check can follow a successful call. Only a fully validated
batch produces document artifacts hashed over original bytes and a
`research-result` Information Unit linking those and the three tool receipts.
Its observational support ceiling stays at L1. The draft inherits those links.
A mismatch halts before model dispatch, preventing false alignment between
search metadata and source content.

The server supplies its own digest. These checks detect corruption and
inconsistent responses. They cannot authenticate a malicious server, prove
a statement true or detect a consistent replacement in an untrusted restore.
Selected notes, labels and questions can persist in plaintext journals and
the local database and may reach different model providers. Use an approved
notebook and trusted executable. No notebook writes or imports occur.
Independent [handoff receipts](https://github.com/rainmana/tinybrain/blob/v4.0.0-beta.8/v4/README.md#resume-work-in-another-ai-client)
and change review are future work.
