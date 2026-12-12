//! Provider layer (ADR-0005) — rig-core carries the wire clients.
//!
//! Five providers are first-class in M2: **Anthropic**, **OpenAI**,
//! **Ollama** (local), plus **Venice** and **OpenRouter** (rig 0.42 ships
//! native clients for both). Any other OpenAI-compatible endpoint (LM Studio
//! etc.) lands with the generic base-URL client in a follow-up milestone.
//!
//! Routing speaks capability *tiers*, not vendor names. Bind tiers with
//! environment variables:
//!
//! ```text
//! GRAFFY_MODEL_FAST=anthropic:claude-haiku-…
//! GRAFFY_MODEL_BALANCED=ollama:qwen2.5:14b
//! GRAFFY_MODEL_FRONTIER=openrouter:some/frontier-model
//! ```
//!
//! plus the matching credentials (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`,
//! `OPENROUTER_API_KEY`, `VENICE_API_KEY`; Ollama needs none, honoring
//! `OLLAMA_API_BASE_URL`). graffy hardcodes no model names — vendors rename
//! models faster than releases ship, and stale defaults are silent lies.
//!
//! Invariant enforcement: this crate exposes no free "complete this prompt"
//! function. The only consumer is the executor, via [`ModelInvoker`], and the
//! only reachable path to it is a scheduled graph node. Completions are
//! wrapped into Information Units by the node behaviors in graffy-core.

pub mod decider;
pub mod embeddings;
mod output;
#[cfg(test)]
mod test_http;

/// Validate the URL before sending routing inputs, and disclose only its authority.
fn routing_url(raw: &str, label: &str, key_var: &str) -> Result<(reqwest::Url, String), String> {
    let url =
        reqwest::Url::parse(raw.trim()).map_err(|err| format!("{label} URL is invalid: {err}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| format!("{label} URL has no host"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!(
            "{label} URL must not contain a username or password; use {key_var}"
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(format!("{label} URL must not contain a query or fragment"));
    }
    match url.scheme() {
        "https" => {}
        "http" if matches!(host, "localhost" | "127.0.0.1" | "[::1]") => {}
        "http" => {
            return Err(format!(
                "{label} URL uses plain http:// for a non-local host; use https://"
            ));
        }
        _ => return Err(format!("{label} URL must start with https:// or http://")),
    }
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    Ok((url, authority))
}

use std::collections::HashMap;
use std::time::Instant;

use futures_util::StreamExt;
use graffy_core::progress::ModelProgress;
use rig_core::streaming::StreamedAssistantContent;

use graffy_core::error::ModelError;
use graffy_core::exec::{ModelInvoker, ModelRequest, ModelResponse};
use output::{AnthropicLimits, OutputPolicy};
use rig_core::client::{CompletionClient, Nothing};
use rig_core::completion::CompletionModel;
use rig_core::completion::message::AssistantContent;
use rig_core::providers::{anthropic, ollama, openai, openrouter, venice};

/// Re-export so downstream crates name one rig. NOTE: the crate is
/// `rig-core`, but its library target is `rig_core`.
pub use rig_core;

/// Providers graffy can bind tiers to in M2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    Anthropic,
    OpenAi,
    OpenRouter,
    Venice,
    Ollama,
}

impl ProviderKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Some(Self::Anthropic),
            "openai" => Some(Self::OpenAi),
            "openrouter" => Some(Self::OpenRouter),
            "venice" => Some(Self::Venice),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
            Self::Venice => "venice",
            Self::Ollama => "ollama",
        }
    }
}

/// One tier's concrete target.
#[derive(Debug, Clone)]
pub struct TierBinding {
    pub provider: ProviderKind,
    pub model: String,
}

/// Parse `GRAFFY_MODEL_<TIER>=provider:model` bindings from the environment.
pub fn bindings_from_env() -> HashMap<String, TierBinding> {
    let mut bindings = HashMap::new();
    for (key, value) in std::env::vars_os() {
        let Some(key) = key.to_str() else { continue };
        let Some(tier) = key.strip_prefix("GRAFFY_MODEL_") else {
            continue;
        };
        let Some((provider_raw, model)) = value.to_str().and_then(|v| v.split_once(':')) else {
            tracing::warn!(%key, "ignoring malformed binding (want provider:model)");
            continue;
        };
        let Some(provider) = ProviderKind::parse(provider_raw) else {
            tracing::warn!(%key, provider = provider_raw, "ignoring unknown provider");
            continue;
        };
        bindings.insert(
            tier.to_ascii_lowercase(),
            TierBinding {
                provider,
                model: model.trim().to_owned(),
            },
        );
    }
    bindings
}

enum ClientHandle {
    Anthropic(anthropic::Client),
    OpenAi(openai::Client),
    OpenRouter(openrouter::Client),
    Venice(venice::Client),
    Ollama(ollama::Client),
}

/// rig-backed [`ModelInvoker`]: resolves tiers via env bindings and journals
/// nothing itself — the executor owns the journal.
pub struct RigInvoker {
    progress: ModelProgress,
    bindings: HashMap<String, TierBinding>,
    clients: HashMap<ProviderKind, ClientHandle>,
    output_limits: HashMap<String, OutputPolicy>,
    anthropic_limits: Option<AnthropicLimits>,
}

impl RigInvoker {
    /// Build from environment bindings + credentials. Fails with actionable
    /// hints rather than limping into a run that would guess.
    pub fn from_env() -> Result<Self, ModelError> {
        Self::from_bindings(bindings_from_env(), |name| {
            Err(ModelError::Provider(format!("{name} is not set")))
        })
    }

    /// Build clients for the resolved tiers. A frontend may supply a credential
    /// for this process when the corresponding environment variable is missing.
    pub fn from_bindings(
        bindings: HashMap<String, TierBinding>,
        missing_key: impl Fn(&str) -> Result<String, ModelError>,
    ) -> Result<Self, ModelError> {
        let credential = |name: &str| match std::env::var(name) {
            Ok(value) if !value.is_empty() => Ok(value),
            _ => missing_key(name),
        };
        if bindings.is_empty() {
            return Err(ModelError::UnboundTier {
                tier: "(none configured)".to_owned(),
                hint: "set GRAFFY_MODEL_FAST / GRAFFY_MODEL_BALANCED / GRAFFY_MODEL_FRONTIER \
                       to 'provider:model' (providers: anthropic, openai, openrouter, venice, \
                       ollama), or run with --offline"
                    .to_owned(),
            });
        }

        let output_limits = bindings
            .iter()
            .map(|(tier, binding)| {
                let key = format!("GRAFFY_MAX_OUTPUT_TOKENS_{}", tier.to_ascii_uppercase());
                let value = match std::env::var(&key) {
                    Ok(value) => Some(value),
                    Err(std::env::VarError::NotPresent) => None,
                    Err(_) => {
                        return Err(ModelError::Provider(format!("{key} must be valid Unicode")));
                    }
                };
                let policy = OutputPolicy::parse(&key, value.as_deref())?;
                policy.validate(binding.provider, &key)?;
                Ok((tier.clone(), policy))
            })
            .collect::<Result<HashMap<_, _>, ModelError>>()?;

        let mut clients = HashMap::new();
        let mut anthropic_limits = None;
        for binding in bindings.values() {
            if clients.contains_key(&binding.provider) {
                continue;
            }
            let handle = match binding.provider {
                ProviderKind::Anthropic => {
                    let key = credential("ANTHROPIC_API_KEY")?;
                    anthropic_limits = Some(AnthropicLimits::new(&key)?);
                    ClientHandle::Anthropic(anthropic::Client::new(&key).map_err(provider_err)?)
                }
                ProviderKind::OpenAi => {
                    let key = credential("OPENAI_API_KEY")?;
                    ClientHandle::OpenAi(openai::Client::new(&key).map_err(provider_err)?)
                }
                ProviderKind::OpenRouter => {
                    let key = credential("OPENROUTER_API_KEY")?;
                    ClientHandle::OpenRouter(openrouter::Client::new(&key).map_err(provider_err)?)
                }
                ProviderKind::Venice => {
                    let key = credential("VENICE_API_KEY")?;
                    ClientHandle::Venice(venice::Client::new(&key).map_err(provider_err)?)
                }
                ProviderKind::Ollama => {
                    let client = match std::env::var("OLLAMA_API_BASE_URL") {
                        Ok(url) if !url.is_empty() => ollama::Client::builder()
                            .api_key(Nothing)
                            .base_url(&url)
                            .build()
                            .map_err(provider_err)?,
                        _ => ollama::Client::new(Nothing).map_err(provider_err)?,
                    };
                    ClientHandle::Ollama(client)
                }
            };
            clients.insert(binding.provider, handle);
        }

        Ok(Self {
            progress: ModelProgress::default(),
            bindings,
            clients,
            output_limits,
            anthropic_limits,
        })
    }

    /// Observe live counts without exposing the content of unreleased responses.
    pub fn progress(&self) -> ModelProgress {
        self.progress.clone()
    }

    /// Tier names currently bound (for doctor output).
    pub fn bound_tiers(&self) -> Vec<(String, String)> {
        let mut tiers: Vec<(String, String)> = self
            .bindings
            .iter()
            .map(|(tier, b)| (tier.clone(), format!("{}:{}", b.provider.name(), b.model)))
            .collect();
        tiers.sort();
        tiers
    }
}

fn provider_err(err: impl std::fmt::Display) -> ModelError {
    ModelError::Provider(err.to_string())
}

fn output_token_limit(
    request: &ModelRequest,
    configured_limit: Option<u64>,
    minimum_output: u64,
) -> Result<Option<u64>, ModelError> {
    let Some(remaining) = request.remaining_token_budget else {
        return Ok(configured_limit);
    };
    // Reserve one token per UTF-8 byte plus message framing. This intentionally
    // conservative estimate is not provider usage or a universal tokenizer bound.
    // The executor still accounts for actual input + output reported by the provider.
    let input_reserve = (request.system.len() as u64)
        .saturating_add(request.prompt.len() as u64)
        .saturating_add(64);
    let minimum_output = if configured_limit.is_some() {
        minimum_output
    } else {
        1
    };
    if remaining.saturating_sub(input_reserve) < minimum_output {
        return Err(ModelError::TokenBudgetExhausted {
            remaining,
            input_reserve,
            minimum_output,
        });
    }
    // Omission is deliberate. A graph budget cannot make a parameter supported.
    // Usage is still accounted for after the call; omission is not a hard cap.
    Ok(configured_limit.map(|limit| limit.min(remaining - input_reserve)))
}

/// Receiving the terminal record establishes usage independently of whether
/// all text frames could be decoded.
#[derive(Debug)]
struct CompletedStream {
    text: Result<String, String>,
    usage: rig_core::completion::Usage,
}

impl CompletedStream {
    fn into_response(
        self,
        provider: &str,
        model: &str,
        latency_ms: u64,
    ) -> Result<ModelResponse, ModelError> {
        let text = self.text.map_err(|reason| ModelError::RejectedResponse {
            provider: provider.to_owned(),
            model: model.to_owned(),
            input_tokens: self.usage.input_tokens,
            output_tokens: self.usage.output_tokens,
            reason,
        })?;
        Ok(ModelResponse {
            provider: provider.to_owned(),
            model: model.to_owned(),
            text,
            input_tokens: self.usage.input_tokens,
            output_tokens: self.usage.output_tokens,
            // No price table is configured.
            cost_usd: 0.0,
            latency_ms,
        })
    }
}

async fn send_request<M>(
    model: M,
    request: &ModelRequest,
    output_limit: Option<u64>,
    progress: &ModelProgress,
) -> Result<CompletedStream, ModelError>
where
    M: CompletionModel + Clone,
{
    let max_tokens = output_token_limit(request, output_limit, 1)?;
    let call = progress.begin(&request.purpose);
    let mut response = model
        .completion_request(request.prompt.as_str())
        .preamble(request.system.clone())
        .temperature_opt(request.temperature)
        .max_tokens_opt(max_tokens)
        .stream()
        .await
        .map_err(provider_err)?;

    let mut usage = None;
    let mut frame_error = None;
    while let Some(item) = response.next().await {
        match item {
            Ok(StreamedAssistantContent::Text(delta)) => call.received(delta.text.len()),
            Ok(StreamedAssistantContent::Final(final_record)) => usage = Some(final_record.usage),
            Ok(_) => {}
            Err(err) => frame_error = Some(err.to_string()),
        }
    }
    let Some(usage) = usage else {
        return Err(ModelError::Provider(frame_error.unwrap_or_else(|| {
            "model stream ended before the provider confirmed completion".to_owned()
        })));
    };
    if let Some(reason) = frame_error {
        return Ok(CompletedStream {
            text: Err(reason),
            usage,
        });
    }

    let mut text = String::new();
    for content in &response.choice {
        if let AssistantContent::Text(t) = content {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&t.text);
        }
    }
    let text = if text.is_empty() {
        Err("model returned no text content".to_owned())
    } else {
        Ok(text)
    };
    Ok(CompletedStream { text, usage })
}

#[async_trait::async_trait]
impl ModelInvoker for RigInvoker {
    async fn complete(&self, request: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let binding = self
            .bindings
            .get(&request.tier)
            .ok_or_else(|| ModelError::UnboundTier {
                tier: request.tier.clone(),
                hint: format!(
                    "set GRAFFY_MODEL_{}=provider:model",
                    request.tier.to_ascii_uppercase()
                ),
            })?;
        let client = self.clients.get(&binding.provider).ok_or_else(|| {
            ModelError::Provider(format!("no client built for {}", binding.provider.name()))
        })?;

        // Keep the input preflight ahead of even a metadata request.
        output_token_limit(request, None, 1)?;
        let discovered;
        let (model, limit) = match self.output_limits[&request.tier] {
            OutputPolicy::Limit(limit) => (binding.model.as_str(), Some(limit)),
            OutputPolicy::Auto if binding.provider == ProviderKind::Anthropic => {
                let key = format!(
                    "GRAFFY_MAX_OUTPUT_TOKENS_{}",
                    request.tier.to_ascii_uppercase()
                );
                discovered = self
                    .anthropic_limits
                    .as_ref()
                    .ok_or_else(|| provider_err("Anthropic metadata client is unavailable"))?
                    .get(&binding.model, &key)
                    .await?;
                (discovered.id.as_str(), Some(discovered.max_tokens))
            }
            OutputPolicy::Auto | OutputPolicy::Omit => (binding.model.as_str(), None),
        };
        let limit = output_token_limit(request, limit, output::minimum_output(binding.provider))?;
        let started = Instant::now();
        let stream = match client {
            ClientHandle::Anthropic(c) => {
                send_request(c.completion_model(model), request, limit, &self.progress).await?
            }
            ClientHandle::OpenAi(c) => {
                send_request(c.completion_model(model), request, limit, &self.progress).await?
            }
            ClientHandle::OpenRouter(c) => {
                send_request(c.completion_model(model), request, limit, &self.progress).await?
            }
            ClientHandle::Venice(c) => {
                send_request(c.completion_model(model), request, limit, &self.progress).await?
            }
            ClientHandle::Ollama(c) => {
                send_request(c.completion_model(model), request, limit, &self.progress).await?
            }
        };

        stream.into_response(
            binding.provider.name(),
            model,
            started.elapsed().as_millis() as u64,
        )
    }

    fn streams_responses(&self) -> bool {
        true
    }

    fn tier_candidates(&self, tier: &str) -> Vec<String> {
        self.bindings
            .get(tier)
            .map(|b| vec![format!("{}:{}", b.provider.name(), b.model)])
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::{ModelProgress, ProviderKind};

    #[test]
    fn provider_names_roundtrip() {
        for kind in [
            ProviderKind::Anthropic,
            ProviderKind::OpenAi,
            ProviderKind::OpenRouter,
            ProviderKind::Venice,
            ProviderKind::Ollama,
        ] {
            assert_eq!(ProviderKind::parse(kind.name()), Some(kind));
        }
        assert_eq!(ProviderKind::parse("unknown"), None);
    }

    #[derive(Clone, Default)]
    struct CappedModel {
        truncated: bool,
        reject_limit: bool,
        output_tokens: u64,
        requests: std::sync::Arc<std::sync::Mutex<Vec<rig_core::completion::CompletionRequest>>>,
    }

    impl rig_core::completion::CompletionModel for CappedModel {
        async fn completion(
            &self,
            _request: rig_core::completion::CompletionRequest,
        ) -> Result<rig_core::completion::CompletionResponse, rig_core::completion::CompletionError>
        {
            unreachable!("the provider adapter must use streaming")
        }

        async fn stream(
            &self,
            request: rig_core::completion::CompletionRequest,
        ) -> Result<
            rig_core::streaming::StreamingCompletionResponse,
            rig_core::completion::CompletionError,
        > {
            use rig_core::streaming::{
                RawStreamingChoice, StreamFinal, StreamingCompletionResponse,
            };
            let cap = request.max_tokens;
            self.requests.lock().unwrap().push(request);
            if (self.reject_limit && cap.is_some())
                || cap.is_some_and(|cap| !(1..=4096).contains(&cap))
            {
                return Err(rig_core::completion::CompletionError::ProviderError(
                    "output limit rejected by fixture model".into(),
                ));
            }
            let mut chunks = vec![
                RawStreamingChoice::Message("PA".into()),
                RawStreamingChoice::Message("SS".into()),
            ];
            if !self.truncated {
                chunks.push(RawStreamingChoice::FinalResponse(StreamFinal::new(
                    "fixture",
                    rig_core::completion::Usage {
                        output_tokens: self.output_tokens,
                        ..Default::default()
                    },
                )));
            }
            Ok(StreamingCompletionResponse::stream(
                "fixture",
                Box::pin(futures_util::stream::iter(chunks.into_iter().map(Ok))),
            ))
        }
    }

    #[tokio::test]
    async fn run_budget_does_not_override_an_explicit_output_limit() {
        let model = CappedModel::default();
        let request = graffy_core::exec::ModelRequest {
            tier: "balanced".into(),
            purpose: "draft".into(),
            system: "Be concise.".into(),
            prompt: "Hello".into(),
            temperature: None,
            remaining_token_budget: Some(200_000),
        };
        let response = super::send_request(
            model.clone(),
            &request,
            Some(4096),
            &ModelProgress::default(),
        )
        .await
        .unwrap();
        assert_eq!(response.text.unwrap(), "PASS");
        assert_eq!(model.requests.lock().unwrap()[0].max_tokens, Some(4096));
    }

    fn request_with_budget(remaining_token_budget: Option<u64>) -> graffy_core::exec::ModelRequest {
        graffy_core::exec::ModelRequest {
            tier: "balanced".into(),
            purpose: "draft".into(),
            system: "guide".into(),
            prompt: "é🙂".into(),
            temperature: None,
            remaining_token_budget,
        }
    }

    #[test]
    fn output_cap_configuration_accepts_auto_omit_or_positive_integer() {
        use super::OutputPolicy;
        let key = "GRAFFY_MAX_OUTPUT_TOKENS_BALANCED";
        assert_eq!(OutputPolicy::parse(key, None).unwrap(), OutputPolicy::Auto);
        for (value, expected) in [
            ("auto", OutputPolicy::Auto),
            ("omit", OutputPolicy::Omit),
            (" 512 ", OutputPolicy::Limit(512)),
        ] {
            assert_eq!(OutputPolicy::parse(key, Some(value)).unwrap(), expected);
        }
        for invalid in ["", "0", "-1", "1.5", "nope", "18446744073709551616"] {
            let error = OutputPolicy::parse(key, Some(invalid)).unwrap_err();
            assert!(error.to_string().contains(key));
            assert!(error.to_string().contains("positive integer"));
        }
    }

    #[test]
    fn openai_minimum_is_validated_before_sending_a_budget_clamped_limit() {
        use super::{OutputPolicy, output_token_limit};
        let key = "GRAFFY_MAX_OUTPUT_TOKENS_BALANCED";
        assert!(
            OutputPolicy::Limit(15)
                .validate(ProviderKind::OpenAi, key)
                .unwrap_err()
                .to_string()
                .contains("at least 16")
        );
        OutputPolicy::Limit(16)
            .validate(ProviderKind::OpenAi, key)
            .unwrap();
        // 75 bytes reserved; 15 remaining cannot satisfy the endpoint's minimum.
        assert!(matches!(
            output_token_limit(&request_with_budget(Some(90)), Some(512), 16),
            Err(graffy_core::error::ModelError::TokenBudgetExhausted {
                minimum_output: 16,
                ..
            })
        ));
        assert_eq!(
            output_token_limit(&request_with_budget(Some(91)), Some(512), 16).unwrap(),
            Some(16)
        );
        assert_eq!(
            output_token_limit(&request_with_budget(Some(76)), None, 16).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn partial_text_without_provider_confirmation_is_an_error() {
        let model = CappedModel {
            truncated: true,
            ..Default::default()
        };
        let progress = ModelProgress::default();
        let error = super::send_request(model, &request_with_budget(None), Some(512), &progress)
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("before the provider confirmed completion")
        );
        assert_eq!(progress.status(), None);
    }

    #[tokio::test]
    async fn small_budgets_reserve_system_and_unicode_prompt_before_generation() {
        // 5 system bytes + 6 prompt bytes + 64 framing reserve = 75.
        for (budget, expected) in [(Some(160), 85), (Some(10_000), 512), (None, 512)] {
            let model = CappedModel::default();
            super::send_request(
                model.clone(),
                &request_with_budget(budget),
                Some(512),
                &ModelProgress::default(),
            )
            .await
            .unwrap();
            assert_eq!(model.requests.lock().unwrap()[0].max_tokens, Some(expected));
        }
    }

    #[tokio::test]
    async fn input_reserve_exhaustion_never_reaches_provider() {
        for remaining in [0, 74, 75] {
            let model = CappedModel::default();
            let error = super::send_request(
                model.clone(),
                &request_with_budget(Some(remaining)),
                Some(512),
                &ModelProgress::default(),
            )
            .await
            .unwrap_err();
            assert!(
                matches!(error, graffy_core::error::ModelError::TokenBudgetExhausted {
                remaining: actual, input_reserve: 75, minimum_output: 1,
            } if actual == remaining)
            );
            assert!(model.requests.lock().unwrap().is_empty());
        }
    }

    #[async_trait::async_trait]
    impl graffy_core::exec::ModelInvoker for CappedModel {
        async fn complete(
            &self,
            request: &graffy_core::exec::ModelRequest,
        ) -> Result<graffy_core::exec::ModelResponse, graffy_core::error::ModelError> {
            super::send_request(
                self.clone(),
                request,
                (!self.reject_limit).then_some(4096),
                &ModelProgress::default(),
            )
            .await?
            .into_response("fixture", "capped", 0)
        }
    }

    #[tokio::test]
    async fn graph_caps_each_completion_and_records_preflight_budget_exhaustion() {
        use graffy_core::{
            control::RemainingBudget,
            exec::{AutoApprove, Executor, RunInput},
            journal::{JournalReader, wire},
            spec::GraphSpec,
        };
        let spec_text = include_str!("../../../graphs/conversation.default.toml");
        let spec = GraphSpec::from_toml_str(spec_text).unwrap();
        assert_eq!(spec.policy.budget.max_tokens, Some(200_000));
        for (budget, status, expected_calls, omit, output_tokens) in [
            (200_000, wire::RunStatus::Succeeded, 2, false, 0),
            (64, wire::RunStatus::BudgetExhausted, 0, false, 0),
            (200_000, wire::RunStatus::BudgetExhausted, 1, true, 250_000),
        ] {
            let path = std::env::temp_dir().join(format!(
                "graffy-provider-{}-{budget}-{}.journal",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            let model = CappedModel {
                reject_limit: omit,
                output_tokens,
                ..Default::default()
            };
            let executor = Executor {
                remaining_budget: RemainingBudget {
                    tokens: Some(budget),
                    ..Default::default()
                },
                ..Default::default()
            };
            let out = executor
                .run(
                    &spec,
                    spec_text,
                    RunInput {
                        prompt: "Hello".into(),
                        ..Default::default()
                    },
                    &path,
                    &model,
                    &AutoApprove,
                )
                .await
                .unwrap();
            assert_eq!(out.status, status);
            assert_eq!(
                out.final_text.is_some(),
                status == wire::RunStatus::Succeeded
            );
            let requests = model.requests.lock().unwrap();
            assert_eq!(requests.len(), expected_calls);
            assert!(
                requests
                    .iter()
                    .all(|r| r.max_tokens == (!omit).then_some(4096))
            );
            let events = JournalReader::read_all(&path).unwrap();
            assert!(events.iter().any(|e| matches!(
                &e.event,
                Some(wire::run_event::Event::RunFinished(f)) if f.status == status as i32
            )));
            if status == wire::RunStatus::BudgetExhausted && !omit {
                assert!(
                    out.notes
                        .iter()
                        .any(|note| note.contains("reserved for input"))
                );
            }
            std::fs::remove_file(path).unwrap();
        }
    }

    #[tokio::test]
    async fn omission_survives_graph_budget_and_still_checks_input_reserve() {
        for remaining in [None, Some(200_000), Some(76)] {
            let model = CappedModel {
                reject_limit: true,
                ..Default::default()
            };
            let response = super::send_request(
                model.clone(),
                &request_with_budget(remaining),
                None,
                &ModelProgress::default(),
            )
            .await
            .unwrap();
            assert_eq!(response.text.unwrap(), "PASS");
            assert_eq!(model.requests.lock().unwrap()[0].max_tokens, None);
        }
        let model = CappedModel {
            reject_limit: true,
            ..Default::default()
        };
        let error = super::send_request(
            model.clone(),
            &request_with_budget(Some(75)),
            None,
            &ModelProgress::default(),
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error,
            graffy_core::error::ModelError::TokenBudgetExhausted { .. }
        ));
        assert!(model.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn real_sdk_wire_fields_follow_each_provider_and_omission_is_absence() {
        use super::{ClientHandle, ModelInvoker, OutputPolicy, RigInvoker, TierBinding};
        use rig_core::client::Nothing;
        use rig_core::providers::{anthropic, ollama, openai, openrouter, venice};
        use std::collections::HashMap;
        for provider in [
            ProviderKind::OpenAi,
            ProviderKind::OpenRouter,
            ProviderKind::Venice,
            ProviderKind::Ollama,
            ProviderKind::Anthropic,
        ] {
            for policy in [
                OutputPolicy::Auto,
                OutputPolicy::Omit,
                OutputPolicy::Limit(512),
            ] {
                let limit = match policy {
                    OutputPolicy::Limit(n) => Some(n),
                    _ => None,
                };
                if provider == ProviderKind::Anthropic && limit.is_none() {
                    continue;
                }
                let (url, server) = super::test_http::serve(vec![(400, "{}")]);
                let request = request_with_budget(Some(200_000));
                let client = match provider {
                    ProviderKind::OpenAi => ClientHandle::OpenAi(
                        openai::Client::builder()
                            .api_key("fixture-key")
                            .base_url(&url)
                            .build()
                            .unwrap(),
                    ),
                    ProviderKind::OpenRouter => ClientHandle::OpenRouter(
                        openrouter::Client::builder()
                            .api_key("fixture-key")
                            .base_url(&url)
                            .build()
                            .unwrap(),
                    ),
                    ProviderKind::Venice => ClientHandle::Venice(
                        venice::Client::builder()
                            .api_key("fixture-key")
                            .base_url(&url)
                            .build()
                            .unwrap(),
                    ),
                    ProviderKind::Ollama => ClientHandle::Ollama(
                        ollama::Client::builder()
                            .api_key(Nothing)
                            .base_url(&url)
                            .build()
                            .unwrap(),
                    ),
                    ProviderKind::Anthropic => ClientHandle::Anthropic(
                        anthropic::Client::builder()
                            .api_key("fixture-key")
                            .base_url(&url)
                            .build()
                            .unwrap(),
                    ),
                };
                let invoker = RigInvoker {
                    progress: Default::default(),
                    bindings: HashMap::from([(
                        "balanced".into(),
                        TierBinding {
                            provider,
                            model: "fixture-model".into(),
                        },
                    )]),
                    clients: HashMap::from([(provider, client)]),
                    output_limits: HashMap::from([("balanced".into(), policy)]),
                    anthropic_limits: None,
                };
                let result = invoker.complete(&request).await;
                assert!(
                    result.is_err(),
                    "fixture intentionally rejects after capturing payload"
                );
                let requests = server.join().unwrap();
                let (head, body) = requests[0].split_once("\r\n\r\n").unwrap();
                let body: serde_json::Value = serde_json::from_str(body).unwrap();
                let (path, field) = match provider {
                    ProviderKind::OpenAi => ("/responses", "/max_output_tokens"),
                    ProviderKind::Anthropic => ("/v1/messages", "/max_tokens"),
                    ProviderKind::OpenRouter | ProviderKind::Venice => {
                        ("/chat/completions", "/max_tokens")
                    }
                    ProviderKind::Ollama => ("/api/chat", "/options/num_predict"),
                };
                assert!(head.starts_with(&format!("POST {path} ")), "{head}");
                assert_eq!(
                    body.pointer(field),
                    limit.map(serde_json::Value::from).as_ref(),
                    "{provider:?}: {body}"
                );
                for absent in [
                    "max_tokens",
                    "max_completion_tokens",
                    "max_output_tokens",
                    "num_predict",
                    "temperature",
                ] {
                    if format!("/{absent}") != field {
                        assert!(
                            body.get(absent).is_none(),
                            "{provider:?} unexpectedly sent {absent}: {body}"
                        );
                    }
                }
                assert!(body.pointer("/options/temperature").is_none());
                assert_eq!(body["stream"], true);
            }
        }
    }
}
