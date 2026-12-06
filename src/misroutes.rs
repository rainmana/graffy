//! Operator-confirmed corrections to a particular recorded routing decision.
use std::{collections::HashMap, path::Path, sync::Arc};

use anyhow::{Context, Result, ensure};
use graffy_core::{
    error::ExecError,
    exec::{NodeBehavior, NodeCtx, NodeExecutionResult, sha256_hex},
    journal::{
        JournalReader,
        wire::{self, run_event::Event},
    },
    route::record_decision,
    spec::GraphSpec,
};
use graffy_memory::{Store, lessons::RouteLesson};
use graffy_proto::mcw::v1::{IuKind, actor_ref::ActorKind};

pub(super) const FLOOR: &str = "graffy.builtin.conversation";
const ROUTER: &str = "graffy.builtin.router";
const DISTILLER: &str = include_str!("../graphs/route-lesson-distiller.toml");

/// Extract a single prompt and the later decision about it from a successful routing run.
fn source(events: &[wire::RunEvent]) -> Result<(wire::ConfirmedRouteLesson, &str)> {
    let m = super::lessons::manifest(events)?;
    ensure!(
        m.run_kind == wire::RunKind::Routing as i32
            && m.graph_id == ROUTER
            && m.spec_sha256.len() == 64
            && m.spec_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(events.last().and_then(|f| f.event.as_ref()), Some(Event::RunFinished(r)) if r.status == wire::RunStatus::Succeeded as i32),
        "expected a successful prompt-router journal"
    );
    let mut prompts = events.iter().filter_map(|f| match &f.event {
        Some(Event::IuRecorded(iu))
            if iu.kind == IuKind::Goal as i32
                && iu
                    .source
                    .as_ref()
                    .is_some_and(|a| a.kind == ActorKind::Human as i32) =>
        {
            Some((f.seq, iu))
        }
        _ => None,
    });
    let (prompt_seq, iu) = prompts.next().context("missing original human prompt")?;
    ensure!(
        prompts.next().is_none()
            && !iu.payload_text.is_empty()
            && iu.run_id == m.run_id
            && iu.session_id == m.session_id,
        "ambiguous or inconsistent router prompt"
    );
    let mut decisions = events.iter().filter_map(|f| match &f.event {
        Some(Event::GraphRouting(d)) => Some((f.seq, d)),
        _ => None,
    });
    let (seq, d) = decisions.next().context("missing graph routing decision")?;
    ensure!(
        decisions.next().is_none() && !d.chosen_graph_id.is_empty() && prompt_seq < seq,
        "ambiguous or inconsistent routing decision"
    );
    Ok((
        wire::ConfirmedRouteLesson {
            router_spec_sha256: m.spec_sha256.clone(),
            prompt_sha256: sha256_hex(iu.payload_text.as_bytes()),
            prompt_ref: format!("journal://{}/{prompt_seq}", m.run_id),
            decision_ref: format!("journal://{}/{seq}", m.run_id),
            prior_graph_id: d.chosen_graph_id.clone(),
            ..Default::default()
        },
        &iu.payload_text,
    ))
}

pub async fn confirm(store: &Store, journal: &Path, to: Option<&str>) -> Result<()> {
    let mut events =
        JournalReader::read_all(journal).with_context(|| journal.display().to_string())?;
    let m = super::lessons::manifest(&events)?;
    // The first routing run may predate its chat session. The target links it by run ID.
    let mut executed_graph = None;
    let mut target_prompts = Vec::new();
    if m.run_kind != wire::RunKind::Routing as i32 {
        ensure!(
            !m.routed_by_run_id.is_empty()
                && matches!(
                    wire::RunKind::try_from(m.run_kind),
                    Ok(wire::RunKind::InitialAttempt
                        | wire::RunKind::ExternalFollowup
                        | wire::RunKind::AutomaticRetry)
                ),
            "this journal is neither a routing run nor a routed chat turn"
        );
        let id = m.routed_by_run_id.clone();
        executed_graph = Some(m.graph_id.clone());
        for frame in &events {
            if let Some(Event::BoundaryEvent(b)) = &frame.event
                && b.actor == "human"
                && matches!(b.role.as_str(), "prompt" | "correction")
            {
                target_prompts.push(sha256_hex(b.content.as_bytes()));
            }
        }
        let path = store.journal_path_for_run(&id).await?.context(
            "linked router journal is not indexed locally; supply its journal path directly",
        )?;
        events = JournalReader::read_all(&path).with_context(|| path.display().to_string())?;
        ensure!(
            super::lessons::manifest(&events)?.run_id == id,
            "linked journal has the wrong run ID"
        );
    }
    let (mut lesson, prompt) = source(&events)?;
    ensure!(
        executed_graph
            .as_ref()
            .is_none_or(|id| id == &lesson.prior_graph_id),
        "routing decision does not match the executed graph"
    );
    ensure!(
        target_prompts
            .iter()
            .all(|sha| sha == &lesson.prompt_sha256),
        "router prompt differs from the linked turn"
    );
    println!(
        "Prompt: {prompt:?}\nSelected graph: {}\nDecision: {}",
        lesson.prior_graph_id, lesson.decision_ref
    );
    let Some(id) = to else {
        println!(
            "Use --to <GRAPH_ID> to confirm a correction for this exact message, or --plain for ordinary conversation."
        );
        return Ok(());
    };
    ensure!(
        id != lesson.prior_graph_id,
        "the router already chose that graph"
    );
    let record = store
        .get_graph(id)
        .await?
        .context("preferred graph is not registered")?;
    ensure!(
        id == FLOOR
            || !GraphSpec::from_toml_str(&record.spec_toml)?
                .graph
                .route_on
                .is_empty(),
        "the preferred graph must opt in to routing with route_on"
    );
    lesson.preferred_graph_id = record.id;
    lesson.preferred_spec_sha256 = record.spec_sha256;
    if let Some(receipt) = store.route_confirmation(&lesson).await? {
        println!("Already confirmed: {receipt}");
        return Ok(());
    }
    let (path, frames) = super::lessons::distill(DISTILLER, Arc::new(Confirm(lesson))).await?;
    let (frame, lesson) = frames
        .iter()
        .find_map(|f| match &f.event {
            Some(Event::RouteLessonConfirmed(l)) => Some((f, l)),
            _ => None,
        })
        .context("distillation produced no routing lesson")?;
    let receipt = format!("journal://{}/{}", frame.run_id, frame.seq);
    if store.record_route_lesson(lesson, &receipt).await? {
        println!(
            "Confirmed routing lesson: {} → {}\nReceipt: {receipt}\nDistillation journal: {}",
            lesson.prior_graph_id,
            lesson.preferred_graph_id,
            path.display()
        );
    } else {
        println!(
            "Already confirmed: {}",
            store
                .route_confirmation(lesson)
                .await?
                .context("missing routing lesson receipt")?
        );
    }
    Ok(())
}

struct Confirm(wire::ConfirmedRouteLesson);

#[async_trait::async_trait]
impl NodeBehavior for Confirm {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        ctx.records
            .push(Event::RouteLessonConfirmed(self.0.clone()));
        Ok(NodeExecutionResult::Continue(Default::default()))
    }
}

pub struct RoutingLessons {
    pub store: Store,
    pub router_sha: String,
    // Eligible graphs (plus the floor) and exact revisions this chat can actually run.
    pub targets: HashMap<String, (String, String)>,
}

impl RoutingLessons {
    async fn find(&self, prompt: &str) -> Result<Option<(RouteLesson, &str)>> {
        let Some(lesson) = self
            .store
            .route_lessons(Some((&self.router_sha, &sha256_hex(prompt.as_bytes()))))
            .await?
            .pop()
        else {
            return Ok(None);
        };
        let Some((sha, name)) = self.targets.get(&lesson.preferred_graph_id) else {
            return Ok(None);
        };
        if sha != &lesson.preferred_sha
            || !self
                .store
                .get_graph(&lesson.preferred_graph_id)
                .await?
                .is_some_and(|g| &g.spec_sha256 == sha)
        {
            return Ok(None);
        }
        Ok(Some((lesson, name)))
    }
}

pub struct LessonAwareRouter {
    pub lessons: Arc<RoutingLessons>,
    pub normal: Arc<dyn NodeBehavior>,
}

#[async_trait::async_trait]
impl NodeBehavior for LessonAwareRouter {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let hit = self.lessons.find(ctx.prompt).await.map_err(|e| {
            ExecError::NodeFailed(ctx.node.id.clone(), format!("reading routing lessons: {e}"))
        })?;
        let Some((lesson, name)) = hit else {
            return self.normal.execute(ctx).await;
        };
        let mut considered: Vec<_> = self
            .lessons
            .targets
            .keys()
            .filter(|id| id.as_str() != FLOOR)
            .cloned()
            .collect();
        considered.sort();
        Ok(record_decision(
            ctx,
            wire::GraphRoutingDecision {
                node_id: ctx.node.id.clone(),
                router: "lesson".into(),
                considered,
                chosen_graph_id: lesson.preferred_graph_id,
                chosen_graph_name: name.to_owned(),
                reason: format!(
                    "running '{name}': you confirmed this graph for this exact message (lesson {})",
                    lesson.confirmation_ref
                ),
                lesson_ref: lesson.confirmation_ref,
                ..Default::default()
            },
        ))
    }
}
