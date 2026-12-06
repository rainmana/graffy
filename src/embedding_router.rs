//! Compare a prompt to the routing metadata of explicitly eligible graphs.
use anyhow::{Context, Result, ensure};
use graffy_core::{
    error::ExecError,
    exec::{NodeBehavior, NodeCtx, NodeExecutionResult},
    journal::wire::{self, run_event::Event},
    progress::ModelProgress,
    route::record_decision,
    spec::GraphMeta,
};
use graffy_providers::embeddings::HttpEmbeddings;

struct Candidate {
    id: String,
    name: String,
    profile: String,
}

pub struct EmbeddingRouter {
    provider: HttpEmbeddings,
    minimum: f64,
    catalog: Vec<Candidate>,
    floor_id: String,
    floor_name: String,
}

impl EmbeddingRouter {
    pub fn new<'a>(
        floor: &GraphMeta,
        candidates: impl Iterator<Item = &'a GraphMeta>,
        progress: ModelProgress,
    ) -> Result<Self> {
        let provider = HttpEmbeddings::from_env(progress)?;
        let minimum = std::env::var("GRAFFY_ROUTER_MIN_SIMILARITY")
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .filter(|n| (-1.0..=1.0).contains(n))
            .context("--route=embeddings requires GRAFFY_ROUTER_MIN_SIMILARITY between -1 and 1")?;
        let mut catalog: Vec<_> = candidates
            .map(|g| Candidate {
                id: g.id.clone(),
                name: g.name.clone(),
                profile: format!(
                    "{}\n{}\n{}\n{}\n{}",
                    g.name,
                    g.description,
                    g.tags.join(", "),
                    g.route_when.as_deref().unwrap_or_default(),
                    g.route_on.join(", ")
                ),
            })
            .collect();
        catalog.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(Self {
            provider,
            minimum,
            catalog,
            floor_id: floor.id.clone(),
            floor_name: floor.name.clone(),
        })
    }

    pub fn disclosure(&self) -> String {
        format!(
            "routing : unless a confirmed routing lesson matches, your message and the eligible graphs' names, descriptions, tags and routing criteria are sent to {} for embedding. Minimum cosine similarity: {}. Start a message with /chat to skip routing.",
            self.provider.endpoint(),
            self.minimum
        )
    }

    async fn choose(&self, ctx: &mut NodeCtx<'_>) -> Result<wire::GraphRoutingDecision> {
        let mut decision = wire::GraphRoutingDecision {
            node_id: ctx.node.id.clone(),
            router: "embeddings".into(),
            considered: self.catalog.iter().map(|c| c.id.clone()).collect(),
            chosen_graph_id: self.floor_id.clone(),
            chosen_graph_name: self.floor_name.clone(),
            fallback: true,
            min_similarity: Some(self.minimum),
            ..Default::default()
        };
        if self.catalog.is_empty() {
            decision.reason = format!(
                "running '{}': no registered graph opted into routing",
                self.floor_name
            );
            return Ok(decision);
        }
        let inputs = std::iter::once(ctx.prompt)
            .chain(self.catalog.iter().map(|c| c.profile.as_str()))
            .collect::<Vec<_>>();
        let batch = self.provider.embed(&inputs).await?;
        decision.decided_at_endpoint = self.provider.endpoint().into();
        decision.decided_by_model = batch.model.clone();
        ctx.records.push(Event::ModelCall(wire::ModelCallRecord {
            node_id: ctx.node.id.clone(),
            provider: decision.decided_at_endpoint.clone(),
            model: batch.model.clone(),
            purpose: "route".into(),
            input_tokens: batch.input_tokens,
            request_sha256: batch.request_sha256.clone(),
            latency_ms: batch.latency_ms,
            ..Default::default()
        }));
        let vectors = batch.into_vectors(inputs.len())?;
        let (prompt, profiles) = vectors.split_first().context("missing prompt embedding")?;
        for (candidate, profile) in self.catalog.iter().zip(profiles) {
            decision
                .cosine_similarities
                .insert(candidate.id.clone(), cosine(prompt, profile)?);
        }
        let best = decision
            .cosine_similarities
            .values()
            .copied()
            .reduce(f64::max)
            .context("missing graph embeddings")?;
        // Treat round-off from normalized, collinear vectors as a tie.
        let mut leaders = self
            .catalog
            .iter()
            .filter(|c| best - decision.cosine_similarities[&c.id] <= 1e-12);
        let picked = leaders.next().context("no closest graph")?;
        if best < self.minimum {
            decision.reason = format!(
                "running '{}': highest cosine similarity {best} is below your minimum {}",
                self.floor_name, self.minimum
            );
        } else if leaders.next().is_some() {
            decision.reason = format!(
                "running '{}': several graphs tied for closest at cosine similarity {best}",
                self.floor_name
            );
        } else {
            decision.chosen_graph_id = picked.id.clone();
            decision.chosen_graph_name = picked.name.clone();
            decision.fallback = false;
            decision.reason = format!(
                "running '{}': closest graph by cosine similarity ({best}, minimum {})",
                picked.name, self.minimum
            );
        }
        Ok(decision)
    }
}

#[async_trait::async_trait]
impl NodeBehavior for EmbeddingRouter {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let decision = self.choose(ctx).await.map_err(|err| {
            ExecError::NodeFailed(
                ctx.node.id.clone(),
                format!("embedding router at {}: {err:#}", self.provider.endpoint()),
            )
        })?;
        Ok(record_decision(ctx, decision))
    }
}

fn cosine(a: &[f32], b: &[f32]) -> Result<f64> {
    ensure!(
        !a.is_empty() && a.len() == b.len(),
        "embedding vectors must have the same nonzero dimension"
    );
    let (mut dot, mut norm_a, mut norm_b) = (0.0, 0.0, 0.0);
    for (&a, &b) in a.iter().zip(b) {
        let (a, b) = (f64::from(a), f64::from(b));
        dot += a * b;
        norm_a += a * a;
        norm_b += b * b;
    }
    let score = dot / (norm_a * norm_b).sqrt();
    ensure!(
        score.is_finite(),
        "embedding vectors must be finite and have nonzero norm"
    );
    Ok(score.clamp(-1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cosine_rejects_unusable_vectors_and_accepts_finite_scales() {
        for (a, b) in [
            (&[][..], &[][..]),
            (&[1.0][..], &[1.0, 2.0][..]),
            (&[0.0], &[1.0]),
            (&[f32::INFINITY], &[1.0]),
        ] {
            assert!(cosine(a, b).is_err());
        }
        assert_eq!(cosine(&[f32::MAX], &[-f32::MIN_POSITIVE]).unwrap(), -1.0);
    }
}
