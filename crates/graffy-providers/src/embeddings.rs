//! Batched requests to an OpenAI-compatible embeddings endpoint.
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use graffy_core::{exec::sha256_hex, progress::ModelProgress};
use serde::Deserialize;

pub struct HttpEmbeddings {
    client: reqwest::Client,
    url: reqwest::Url,
    authority: String,
    model: String,
    key: Option<String>,
    progress: ModelProgress,
}

#[derive(Deserialize)]
struct Response {
    model: String,
    data: Vec<Row>,
    usage: Usage,
}

#[derive(Deserialize)]
struct Row {
    index: usize,
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: u64,
}

pub struct EmbeddingBatch {
    rows: Vec<Row>,
    pub model: String,
    pub input_tokens: u64,
    pub request_sha256: String,
    pub latency_ms: u64,
}

impl EmbeddingBatch {
    /// Validate indices after the caller has recorded reported model usage.
    pub fn into_vectors(self, count: usize) -> Result<Vec<Vec<f32>>> {
        ordered_vectors(self.rows, count)
    }
}

impl HttpEmbeddings {
    pub fn from_env(progress: ModelProgress) -> Result<Self> {
        let required = |name| {
            std::env::var(name)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .with_context(|| format!("--route=embeddings requires {name}"))
        };
        let (url, authority) = crate::routing_url(
            &required("GRAFFY_EMBEDDING_URL")?,
            "embedding",
            "GRAFFY_EMBEDDING_API_KEY",
        )
        .map_err(anyhow::Error::msg)?;
        Ok(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            url,
            authority,
            model: required("GRAFFY_EMBEDDING_MODEL")?,
            key: std::env::var("GRAFFY_EMBEDDING_API_KEY")
                .ok()
                .filter(|v| !v.is_empty()),
            progress,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.authority
    }

    pub async fn embed(&self, inputs: &[&str]) -> Result<EmbeddingBatch> {
        let body = serde_json::to_vec(&serde_json::json!({
            "model": self.model, "input": inputs, "encoding_format": "float"
        }))?;
        let request_sha256 = sha256_hex(&body);
        let mut request = self
            .client
            .post(self.url.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let _call = self.progress.begin("route");
        let started = Instant::now();
        let response = request.send().await.map_err(reqwest::Error::without_url)?;
        ensure!(
            response.status().is_success(),
            "embedding endpoint returned HTTP {}",
            response.status()
        );
        let batch: Response = response.json().await.map_err(reqwest::Error::without_url)?;
        ensure!(
            !batch.model.trim().is_empty(),
            "embedding response omitted the model name"
        );
        Ok(EmbeddingBatch {
            rows: batch.data,
            model: batch.model,
            input_tokens: batch.usage.prompt_tokens,
            request_sha256,
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }
}

fn ordered_vectors(mut rows: Vec<Row>, count: usize) -> Result<Vec<Vec<f32>>> {
    ensure!(
        rows.len() == count,
        "embedding count differs from the request"
    );
    rows.sort_unstable_by_key(|r| r.index);
    ensure!(
        rows.iter().enumerate().all(|(i, row)| row.index == i),
        "embedding response has duplicate or missing input indices"
    );
    Ok(rows.into_iter().map(|r| r.embedding).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedding_rows_require_a_complete_permutation() {
        let rows = |indices: &[usize]| {
            indices
                .iter()
                .map(|&index| Row {
                    index,
                    embedding: vec![index as f32],
                })
                .collect()
        };
        assert_eq!(
            ordered_vectors(rows(&[1, 0]), 2).unwrap(),
            [vec![0.0], vec![1.0]]
        );
        for invalid in [&[0][..], &[0, 0], &[1, 2], &[0, 1, 2]] {
            assert!(ordered_vectors(rows(invalid), 2).is_err());
        }
    }
}
