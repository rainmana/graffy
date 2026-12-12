//! Output policy is distinct from the aggregate graph budget (ADR-0018).
//! Optional parameters stay absent; required limits come from the provider.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use graffy_core::error::ModelError;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::{ProviderKind, provider_err};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputPolicy {
    Auto,
    Omit,
    Limit(u64),
}

impl OutputPolicy {
    pub(crate) fn parse(key: &str, value: Option<&str>) -> Result<Self, ModelError> {
        match value.map(str::trim) {
            None | Some("auto") => Ok(Self::Auto),
            Some("omit") => Ok(Self::Omit),
            Some(value) => value
                .parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .map(Self::Limit)
                .ok_or_else(|| {
                    provider_err(format!("{key} must be auto, omit, or a positive integer"))
                }),
        }
    }

    pub(crate) fn validate(self, provider: ProviderKind, key: &str) -> Result<(), ModelError> {
        let minimum = minimum_output(provider);
        if let Self::Limit(limit) = self
            && limit < minimum
        {
            return Err(provider_err(format!(
                "{key} must be at least {minimum} for {}",
                provider.name()
            )));
        }
        if self == Self::Omit && provider == ProviderKind::Anthropic {
            return Err(provider_err(format!(
                "{key}=omit is incompatible with Anthropic Messages, which requires max_tokens; \
                 use auto or a positive integer from the model's documentation"
            )));
        }
        Ok(())
    }
}

pub(crate) fn minimum_output(provider: ProviderKind) -> u64 {
    // Endpoint schema, not a model-name heuristic. See ADR-0018 sources.
    if provider == ProviderKind::OpenAi {
        16
    } else {
        1
    }
}

/// The resolved ID and its limit must travel together: an alias can change.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct ModelLimit {
    pub(crate) id: String,
    pub(crate) max_tokens: u64,
}

/// Only Anthropic requires a caller-supplied output limit. Its Models API
/// exposes max_tokens; Rig 0.42's model listing discards that field.
/// Never derive a number from a model name, or scrape mutable documentation.
pub(crate) struct AnthropicLimits {
    client: reqwest::Client,
    models_url: reqwest::Url,
    cache: Mutex<HashMap<String, (Instant, ModelLimit)>>,
    ttl: Duration,
}

impl AnthropicLimits {
    pub(crate) fn new(key: &str) -> Result<Self, ModelError> {
        Self::build(
            key,
            "https://api.anthropic.com/v1/models/",
            Duration::from_secs(300),
        )
    }

    fn build(key: &str, url: &str, ttl: Duration) -> Result<Self, ModelError> {
        let mut headers = reqwest::header::HeaderMap::new();
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| provider_err("invalid Anthropic credential header"))?;
        auth.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, auth);
        headers.insert(
            "anthropic-version",
            reqwest::header::HeaderValue::from_static("2026-10-21"),
        );
        Ok(Self {
            client: reqwest::Client::builder()
                .default_headers(headers)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(provider_err)?,
            models_url: reqwest::Url::parse(url).map_err(provider_err)?,
            cache: Mutex::new(HashMap::new()),
            ttl,
        })
    }

    pub(crate) async fn get(&self, model: &str, key: &str) -> Result<ModelLimit, ModelError> {
        self.fetch(model).await.map_err(|reason| {
            provider_err(format!(
                "could not discover Anthropic output limit for {model}: {reason}; \
                 retry discovery or set {key} to a positive integer from the provider's \
                 documentation (omit is not supported by Anthropic)"
            ))
        })
    }

    async fn fetch(&self, model: &str) -> Result<ModelLimit, String> {
        // Serialize cache misses. Cancellation drops the guard; failed lookups
        // are not cached and no stale entry is used when a refresh fails.
        let mut cache = self.cache.lock().await;
        if let Some((fetched, limit)) = cache.get(model)
            && fetched.elapsed() < self.ttl
        {
            return Ok(limit.clone());
        }
        let mut url = self.models_url.clone();
        url.path_segments_mut()
            .map_err(|_| "invalid metadata endpoint")?
            .pop_if_empty()
            .push(model);
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| "metadata request failed or timed out".to_owned())?;
        if !response.status().is_success() {
            // Do not echo arbitrary response bodies or credential-bearing URLs.
            return Err(format!(
                "metadata endpoint returned HTTP {}",
                response.status()
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "invalid metadata body")?
        {
            if bytes.len().saturating_add(chunk.len()) > 1024 * 1024 {
                return Err("metadata response exceeded 1 MiB".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let limit: ModelLimit = serde_json::from_slice(&bytes)
            .map_err(|_| "metadata must include id and a positive integer max_tokens")?;
        if limit.id.trim().is_empty() || limit.max_tokens == 0 {
            return Err("metadata must include id and a positive integer max_tokens".into());
        }
        cache.insert(model.to_owned(), (Instant::now(), limit.clone()));
        Ok(limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::serve;

    const KEY: &str = "GRAFFY_MAX_OUTPUT_TOKENS_BALANCED";

    fn local(url: &str, ttl: Duration) -> AnthropicLimits {
        AnthropicLimits::build("fixture-key", &format!("{url}/v1/models/"), ttl).unwrap()
    }

    #[test]
    fn only_required_parameters_disallow_omission() {
        for provider in [
            ProviderKind::OpenAi,
            ProviderKind::OpenRouter,
            ProviderKind::Venice,
            ProviderKind::Ollama,
        ] {
            OutputPolicy::Omit.validate(provider, KEY).unwrap();
        }
        let error = OutputPolicy::Omit
            .validate(ProviderKind::Anthropic, KEY)
            .unwrap_err();
        assert!(error.to_string().contains(KEY));
        OutputPolicy::Auto
            .validate(ProviderKind::Anthropic, KEY)
            .unwrap();
        OutputPolicy::Limit(512)
            .validate(ProviderKind::Anthropic, KEY)
            .unwrap();
    }

    #[tokio::test]
    async fn discovery_uses_provider_value_and_caches_alias_and_resolved_id_together() {
        let (url, server) = serve(vec![(
            200,
            r#"{"id":"resolved-revision","max_tokens":12345}"#,
        )]);
        let client = local(&url, Duration::from_secs(300));
        let first = client.get("fixture-alias", KEY).await.unwrap();
        assert_eq!(
            first,
            ModelLimit {
                id: "resolved-revision".into(),
                max_tokens: 12345
            }
        );
        let requests = server.join().unwrap();
        // The server is gone: this must use the cache.
        assert_eq!(first, client.get("fixture-alias", KEY).await.unwrap());
        assert!(requests[0].starts_with("GET /v1/models/fixture-alias HTTP/1.1"));
        assert!(requests[0].contains("authorization: Bearer fixture-key"));
        assert!(requests[0].contains("anthropic-version: 2026-10-21"));
        assert!(!requests[0].contains("prompt"));
    }

    #[tokio::test]
    async fn expiry_refreshes_both_alias_and_limit() {
        let (url, server) = serve(vec![
            (200, r#"{"id":"revision-one","max_tokens":1024}"#),
            (200, r#"{"id":"revision-two","max_tokens":2048}"#),
        ]);
        let client = local(&url, Duration::ZERO);
        assert_eq!(client.get("alias", KEY).await.unwrap().max_tokens, 1024);
        assert_eq!(
            client.get("alias", KEY).await.unwrap(),
            ModelLimit {
                id: "revision-two".into(),
                max_tokens: 2048,
            }
        );
        assert_eq!(server.join().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn failed_refresh_does_not_reuse_stale_limit_or_echo_response_body() {
        let (url, server) = serve(vec![
            (200, r#"{"id":"revision-one","max_tokens":1024}"#),
            (401, "secret-response-must-not-appear"),
            (200, r#"{"id":"revision-two","max_tokens":2048}"#),
        ]);
        let client = local(&url, Duration::ZERO);
        client.get("alias", KEY).await.unwrap();
        let error = client.get("alias", KEY).await.unwrap_err().to_string();
        assert!(error.contains("401"));
        assert!(error.contains(KEY));
        assert!(!error.contains("secret-response"));
        assert!(!error.contains("fixture-key"));
        assert_eq!(client.get("alias", KEY).await.unwrap().id, "revision-two");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn invalid_metadata_is_unknown_never_a_fabricated_default() {
        for body in [
            "not json",
            "{}",
            r#"{"id":"x","max_tokens":0}"#,
            r#"{"id":"x","max_tokens":null}"#,
            r#"{"id":"x","max_tokens":-1}"#,
            r#"{"id":"x","max_tokens":1.5}"#,
            r#"{"id":"","max_tokens":500}"#,
        ] {
            let (url, server) = serve(vec![(200, body)]);
            let error = local(&url, Duration::ZERO)
                .get("alias", KEY)
                .await
                .unwrap_err();
            assert!(error.to_string().contains(KEY));
            server.join().unwrap();
        }
    }

    #[tokio::test]
    async fn automatic_anthropic_request_uses_resolved_id_and_discovered_limit() {
        use crate::{ClientHandle, ModelInvoker, ModelRequest, RigInvoker, TierBinding};
        use rig_core::providers::anthropic;
        let (url, server) = serve(vec![
            (200, r#"{"id":"resolved-revision","max_tokens":4567}"#),
            (400, "{}"),
        ]);
        let invoker = RigInvoker {
            progress: Default::default(),
            bindings: HashMap::from([(
                "balanced".into(),
                TierBinding {
                    provider: ProviderKind::Anthropic,
                    model: "alias".into(),
                },
            )]),
            output_limits: HashMap::from([("balanced".into(), OutputPolicy::Auto)]),
            clients: HashMap::from([(
                ProviderKind::Anthropic,
                ClientHandle::Anthropic(
                    anthropic::Client::builder()
                        .api_key("fixture-key")
                        .base_url(&url)
                        .build()
                        .unwrap(),
                ),
            )]),
            anthropic_limits: Some(local(&url, Duration::from_secs(300))),
        };
        let request = ModelRequest {
            tier: "balanced".into(),
            purpose: "draft".into(),
            system: "guide".into(),
            prompt: "hello".into(),
            temperature: None,
            remaining_token_budget: Some(200_000),
        };
        assert!(invoker.complete(&request).await.is_err());
        let requests = server.join().unwrap();
        let body: serde_json::Value =
            serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["model"], "resolved-revision");
        assert_eq!(body["max_tokens"], 4567);
    }
}
