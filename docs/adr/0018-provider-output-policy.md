# ADR-0018: Provider output limits and parameter omission

Status: Accepted
Date: 2026-12-12

## Context

The alpha.6 adapter separated the graph budget from an individual completion
with an application cap of 4,096. It still forced that value on every provider
and model. The owner reported a rejection from an OpenAI chat alias when a
limit was forced. The exact live error has not been reproduced here.

A model's maximum output length is not its recommended default, and neither
is the run's remaining input-plus-output allowance. Optional parameters can
be unsupported by individual models even when the endpoint documents them.
No model-name prefix, guessed ceiling, or mutable documentation table is an
adequate source for runtime defaults.

## Decision

`GRAFFY_MAX_OUTPUT_TOKENS_<TIER>` selects one of these policies:

| Value | Behavior |
| --- | --- |
| unset or `auto` | Omit optional output limits. For Anthropic Messages, discover the required limit from its Models API. |
| `omit` | Leave the field absent. Reject this configuration for Anthropic, whose endpoint requires `max_tokens`. |
| positive integer | Explicit operator override, bypassing discovery. The provider still validates it; this is the escape hatch when metadata is unavailable. |

OpenAI Responses documents a minimum explicit output limit of 16. Smaller
overrides are rejected at configuration time. If budget clamping would leave
less than 16, the run stops as budget-exhausted before dispatch; omission does
not turn into an invented minimum-length request.

Anthropic `GET /v1/models/{model_id}` supplies `id` and `max_tokens`. Graffy
uses the resolved ID for completion and caches it together with its ceiling
for at most five minutes per invoker. It refreshes expired entries; it never
uses stale data after a failed refresh. The lookup sends the existing provider
credential and model ID only, with a 15-second timeout, no redirects, and a
1 MiB response bound. Missing, null, zero, or malformed limits stop before
inference and identify the tier's override. Rig 0.42's model listing drops
these fields, so this small metadata request uses reqwest directly.

OpenAI Responses, OpenRouter and Venice chat completions, and Ollama chat
receive no output limit in automatic mode. Their servers own the default.
OpenAI's Models API exposes no token ceiling or parameter-support map.
OpenRouter and Venice do publish model metadata, but those ceilings do not
require us to send a limit or establish a recommended default; this change
does not query them. No unsupported capability is inferred from a model name.

Rig 0.42 maps an explicit limit to `max_output_tokens` (OpenAI Responses),
`max_tokens` (Anthropic, OpenRouter, Venice), or `options.num_predict` (Ollama).
Venice still accepts `max_tokens` but documents it as deprecated in favor of
`max_completion_tokens`; this preserves the installed SDK mapping. Optional
temperature stays absent unless the graph request explicitly supplies it.
There is no automatic retry, parameter stripping after a paid request, or
fallback to another model/provider.

## Budget consequences and validation

The conservative input reserve (system and prompt UTF-8 bytes plus 64 for
framing) remains a preflight check. When a limit is present it is the minimum
of the selected ceiling/override and remaining budget after that reserve.
With omission, one completion can overshoot the run allowance: the provider
owns its length. Actual reported usage is still accounted for and prevents
further graph execution once exhausted. This is not a hard billing cap, and
the reserve is not an exact provider tokenizer or context-window check.

Hermetic tests cover policy parsing, required-field rejection, discovery,
alias refresh, failed refresh, invalid metadata, usage accounting, and actual
SDK HTTP payloads for all five providers. Loopback fixtures confirm omitted
fields are absent rather than JSON null and preserve streaming behavior.
These checks do not establish live provider compatibility or reproduce the
owner's exact OpenAI error. The opt-in live smoke tests remain the live check.

## Provider sources checked 2026-12-12

- [Anthropic Messages](https://platform.claude.com/docs/en/api/messages/create): required `max_tokens`.
- [Anthropic model retrieval](https://platform.claude.com/docs/en/api/models/retrieve) and [model overview](https://platform.claude.com/docs/en/models/overview): alias resolution and reported limits. Metadata uses the documented `2026-10-21` API version; the existing Rig completion version is unchanged.
- [OpenAI Responses create](https://developers.openai.com/api/reference/resources/responses/methods/create): optional `max_output_tokens`.
- [OpenAI model retrieval](https://developers.openai.com/api/reference/resources/models/methods/retrieve): identity metadata, not token limits.
- [OpenRouter parameters](https://openrouter.ai/docs/api_reference/parameters): optional output limit.
- [Venice chat completions](https://docs.venice.ai/api-reference/endpoint/chat/completions): optional output limit and deprecated `max_tokens` alias.
- [Ollama API](https://github.com/ollama/ollama/blob/main/docs/api.md): optional generation settings under `options`.

The published `rig-core-0.42.0` source was inspected for each wire mapping
and its `skip_serializing_if` behavior; no new model catalogue is embedded.
