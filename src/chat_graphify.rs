//! Optional human choice inside the journaled phrase router.
use std::sync::{Arc, OnceLock};

use graffy_core::{
    error::ExecError,
    exec::{
        ApprovalHandler, ApprovalOutcome, NodeBehavior, NodeCtx, NodeExecutionResult, now_ts,
        sha256_hex,
    },
    journal::wire::{self, run_event::Event},
    route::{RouterNode, record_decision},
    spec::GraphSpec,
};

pub struct GraphifyRouter {
    pub phrases: RouterNode,
    pub approvals: Arc<dyn ApprovalHandler>,
    // Hand the exact proposed spec to the frontend only after the router run succeeds.
    pub approved: Arc<OnceLock<GraphSpec>>,
}

#[async_trait::async_trait]
impl NodeBehavior for GraphifyRouter {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let mut decision = self.phrases.decision(ctx).await?;
        if !decision.fallback || !decision.matched.is_empty() || !self.approvals.is_human() {
            return Ok(record_decision(ctx, decision));
        }
        let digest = sha256_hex(ctx.prompt.as_bytes());
        let name = format!("Chat prompt {}", &digest[..16]);
        let spec = graffy_graphs::graphify::graphify_prompt(&name, ctx.prompt, "auto")
            .map_err(|err| ExecError::NodeFailed(ctx.node.id.clone(), err.to_string()))?;
        let question = format!(
            "No registered phrase matched. Save this message as a reusable local graph and run it now? Its instructions will contain the full prompt. Decline for plain conversation.\nGraph: {}",
            spec.graph.id
        );
        ctx.records.push(Event::Approval(wire::ApprovalRecord {
            node_id: ctx.node.id.clone(),
            prompt: question.clone(),
            decision: wire::ApprovalDecision::Pending as i32,
            ..Default::default()
        }));
        let reply = self.approvals.resolve(&ctx.node.id, &question).await;
        let choice = match &reply {
            ApprovalOutcome::Approved | ApprovalOutcome::ApprovedInput(_) => {
                wire::ApprovalDecision::Approved
            }
            ApprovalOutcome::Abandoned => wire::ApprovalDecision::Unspecified,
            ApprovalOutcome::Rejected
            | ApprovalOutcome::RejectedInput(_)
            | ApprovalOutcome::Edited(_) => wire::ApprovalDecision::Rejected,
        };
        ctx.records.push(Event::Approval(wire::ApprovalRecord {
            node_id: ctx.node.id.clone(),
            prompt: question,
            decision: choice as i32,
            decided_by: self.approvals.describe().into(),
            decided_at: Some(now_ts()),
            note: match reply {
                ApprovalOutcome::ApprovedInput(input) | ApprovalOutcome::RejectedInput(input) => {
                    input
                }
                ApprovalOutcome::Abandoned => "no decision received".into(),
                _ => String::new(),
            },
        }));
        if choice == wire::ApprovalDecision::Unspecified {
            return Err(ExecError::NodeFailed(
                ctx.node.id.clone(),
                "graph creation prompt abandoned".into(),
            ));
        }
        if choice == wire::ApprovalDecision::Approved {
            decision.chosen_graph_id = spec.graph.id.clone();
            decision.chosen_graph_name = spec.graph.name.clone();
            decision.router = "graphify".into();
            decision.fallback = false;
            decision.reason = format!(
                "running '{}' because you chose to save this prompt as a reusable graph. Reuse it with --graph {}",
                spec.graph.name, spec.graph.id
            );
            self.approved.set(spec).map_err(|_| {
                ExecError::NodeFailed(
                    ctx.node.id.clone(),
                    "graph creation was already selected for this run".into(),
                )
            })?;
        }
        Ok(record_decision(ctx, decision))
    }
}
