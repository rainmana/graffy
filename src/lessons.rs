//! C4 lessons are operator judgments about specific repairs. The distiller never
//! infers target resolution from run success, a rating, or legacy recurrence data.
use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result, ensure};
use graffy_core::{
    error::ExecError,
    exec::{
        AutoApprove, Executor, NodeBehavior, NodeCtx, NodeExecutionResult, OfflineEcho, RunInput,
    },
    journal::{
        JournalReader,
        wire::{self, run_event::Event},
    },
    spec::GraphSpec,
};
use graffy_proto::mcw::v1::{FailureMode, FailureSignal, RepairAction, RepairOperation};

const SPEC: &str = include_str!("../graphs/lesson-distiller.toml");

#[derive(clap::Subcommand)]
pub enum LessonCommand {
    /// Inspect a routing decision or teach a preferred graph for this exact message.
    Reroute {
        /// A router journal or the journal of the turn it selected.
        journal: PathBuf,
        /// Confirm the registered graph to use for this message.
        #[arg(long, value_name = "GRAPH_ID")]
        to: Option<String>,
        /// Confirm that this message should use ordinary conversation.
        #[arg(long, conflicts_with = "to")]
        plain: bool,
    },
    /// Inspect a failure journal and the journal of its immediate retry.
    Distill {
        failure_journal: PathBuf,
        retry_journal: PathBuf,
        /// Attest that this specific repair resolved its linked failure.
        #[arg(long, value_name = "REPAIR_ID")]
        confirm: Option<String>,
    },
}

struct Pair<'a> {
    failure: &'a FailureSignal,
    repair: &'a RepairAction,
    failure_seq: u64,
    repair_seq: u64,
}

pub(super) fn manifest(events: &[wire::RunEvent]) -> Result<&wire::RunManifest> {
    let Some(Event::RunStarted(m)) = events.first().and_then(|f| f.event.as_ref()) else {
        anyhow::bail!("journal does not begin with a run manifest")
    };
    ensure!(
        events
            .iter()
            .skip(1)
            .all(|e| !matches!(e.event, Some(Event::RunStarted(_))))
            && events
                .iter()
                .filter(|e| matches!(e.event, Some(Event::RunFinished(_))))
                .count()
                == 1,
        "expected a single completed run per journal"
    );
    Ok(m)
}

fn pairs<'a>(prior: &'a [wire::RunEvent], retry: &'a [wire::RunEvent]) -> Result<Vec<Pair<'a>>> {
    let p = manifest(prior)?;
    let r = manifest(retry)?;
    ensure!(
        r.run_kind == wire::RunKind::AutomaticRetry as i32
            && matches!(
                wire::RunKind::try_from(p.run_kind),
                Ok(wire::RunKind::InitialAttempt
                    | wire::RunKind::ExternalFollowup
                    | wire::RunKind::AutomaticRetry)
            )
            && r.retry_of_run_id == p.run_id
            && r.run_id != p.run_id
            && p.attempt_index > 0
            && p.attempt_index.checked_add(1) == Some(r.attempt_index)
            && !p.attempt_group_id.is_empty()
            && p.attempt_group_id == r.attempt_group_id
            && !p.session_id.is_empty()
            && p.session_id == r.session_id
            && !p.graph_id.is_empty()
            && p.graph_id == r.graph_id
            && p.spec_sha256.len() == 64
            && p.spec_sha256 == r.spec_sha256,
        "journals must describe consecutive linked attempts of the same session, group and graph revision"
    );
    let mut pairs = Vec::new();
    for frame in retry {
        let Some(Event::RepairExecuted(repair)) = &frame.event else {
            continue;
        };
        ensure!(
            repair.run_id == r.run_id && repair.session_id == r.session_id && !repair.id.is_empty(),
            "invalid repair identity"
        );
        if repair.triggered_by_failure_id.is_empty() {
            continue;
        }
        let mut matches = prior.iter().filter_map(|f| match &f.event {
            Some(Event::FailureRaised(s)) if s.id == repair.triggered_by_failure_id => {
                Some((f.seq, s))
            }
            _ => None,
        });
        let (seq, failure) = matches
            .next()
            .context("referenced failure is missing from the preceding attempt")?;
        ensure!(
            matches.next().is_none()
                && failure.run_id == p.run_id
                && failure.session_id == p.session_id,
            "ambiguous or inconsistent failure identity"
        );
        pairs.push(Pair {
            failure,
            repair,
            failure_seq: seq,
            repair_seq: frame.seq,
        });
    }
    Ok(pairs)
}

struct Distiller {
    graph_id: String,
    spec_sha256: String,
    failure_id: String,
    repair_id: String,
    failure_ref: String,
    repair_ref: String,
    mode: FailureMode,
    operation: RepairOperation,
}

#[async_trait::async_trait]
impl NodeBehavior for Distiller {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let (label, hint) = match self.mode {
            FailureMode::Drift => (
                "Drift",
                "Restate the original goal before changing direction.",
            ),
            FailureMode::AsymmetricStateAdvancement => (
                "Asymmetric State Advancement",
                "Say what changed since the last exchange and check that both sides have the update.",
            ),
            FailureMode::FalseAlignment => (
                "False Alignment",
                "Ask for a concrete example to check that shared terms mean the same thing.",
            ),
            FailureMode::Overcompression => (
                "Overcompression",
                "List the distinctions and exceptions a summary needs to preserve.",
            ),
            FailureMode::ConstraintOpacity => (
                "Constraint Opacity",
                "State the constraint explicitly and explain what would violate it.",
            ),
            FailureMode::RepairSuppression => (
                "Repair Suppression",
                "Invite clarifying questions before continuing an uncertain step.",
            ),
            FailureMode::Unspecified => {
                return Err(ExecError::NodeFailed(
                    ctx.node.id.clone(),
                    "failure has no MCW mode".into(),
                ));
            }
        };
        let op = self
            .operation
            .as_str_name()
            .trim_start_matches("REPAIR_OPERATION_")
            .to_ascii_lowercase();
        ctx.records
            .push(Event::LessonConfirmed(wire::ConfirmedLesson {
                graph_id: self.graph_id.clone(),
                spec_sha256: self.spec_sha256.clone(),
                failure_id: self.failure_id.clone(),
                repair_id: self.repair_id.clone(),
                failure_ref: self.failure_ref.clone(),
                repair_ref: self.repair_ref.clone(),
                mode: self.mode as i32,
                operation: self.operation as i32,
                advice: format!("{label} ({op}): {hint}"),
            }));
        Ok(NodeExecutionResult::Continue(Default::default()))
    }
}

pub async fn run(command: Option<LessonCommand>) -> Result<()> {
    let store = super::open_store().await?;
    if let Some(LessonCommand::Reroute { journal, to, plain }) = command {
        return super::misroutes::confirm(
            &store,
            &journal,
            if plain {
                Some(super::misroutes::FLOOR)
            } else {
                to.as_deref()
            },
        )
        .await;
    }
    let Some(LessonCommand::Distill {
        failure_journal,
        retry_journal,
        confirm,
    }) = command
    else {
        let lessons = store.lessons(None).await?;
        let routes = store.route_lessons(None).await?;
        if lessons.is_empty() && routes.is_empty() {
            println!(
                "No confirmed lessons. Use 'graffy lessons reroute' to inspect a routing choice or 'graffy lessons distill' to inspect a repair."
            );
        }
        for l in routes {
            println!(
                "Routing lesson for prompt {}: {} → {} @ {} (receipt {})",
                l.prompt_sha,
                l.prior_graph_id,
                l.preferred_graph_id,
                l.preferred_sha,
                l.confirmation_ref
            );
        }
        for l in lessons {
            println!(
                "{} @ {} — {} ({} confirmed; receipt {})",
                l.graph_id, l.spec_sha256, l.advice, l.count, l.confirmation_ref
            );
        }
        return Ok(());
    };
    let prior = JournalReader::read_all(&failure_journal)
        .with_context(|| failure_journal.display().to_string())?;
    let retry = JournalReader::read_all(&retry_journal)
        .with_context(|| retry_journal.display().to_string())?;
    let candidates = pairs(&prior, &retry)?;
    let Some(id) = confirm else {
        for pair in &candidates {
            println!(
                "{} targets {}\n  failure: {}\n  repair: {}",
                pair.repair.id, pair.failure.id, pair.failure.early_signal, pair.repair.summary
            );
        }
        println!(
            "{} linked repair(s). Inspect both journals before confirming a resolution with --confirm <REPAIR_ID>.",
            candidates.len()
        );
        return Ok(());
    };
    let mut matching = candidates.iter().filter(|pair| pair.repair.id == id);
    let pair = matching
        .next()
        .context("confirmed repair ID does not match a linked repair")?;
    ensure!(matching.next().is_none(), "duplicate repair ID");
    let m = manifest(&prior)?;
    let operation = RepairOperation::try_from(pair.repair.operation)?;
    ensure!(
        operation != RepairOperation::Unspecified,
        "repair operation is unspecified"
    );
    let distiller = Distiller {
        graph_id: m.graph_id.clone(),
        spec_sha256: m.spec_sha256.clone(),
        failure_id: pair.failure.id.clone(),
        repair_id: id,
        failure_ref: format!("journal://{}/{}", m.run_id, pair.failure_seq),
        repair_ref: format!("journal://{}/{}", pair.repair.run_id, pair.repair_seq),
        mode: FailureMode::try_from(pair.failure.mode)?,
        operation,
    };
    let (path, frames) = distill(SPEC, Arc::new(distiller)).await?;
    let (seq, lesson) = frames
        .iter()
        .find_map(|frame| match &frame.event {
            Some(Event::LessonConfirmed(lesson)) => Some((frame.seq, lesson)),
            _ => None,
        })
        .context("distillation produced no lesson")?;
    let receipt = format!("journal://{}/{}", frames[0].run_id, seq);
    let inserted = store.record_lesson(lesson, &receipt).await?;
    if inserted {
        println!("Confirmed lesson: {}", lesson.advice)
    } else {
        println!("This repair was already counted.")
    }
    println!("Distillation journal: {}", path.display());
    Ok(())
}

pub(super) async fn distill(
    spec_text: &str,
    node: Arc<dyn NodeBehavior>,
) -> Result<(PathBuf, Vec<wire::RunEvent>)> {
    let mut executor = Executor::default();
    executor.registry.register("lesson.distill", node);
    let path = super::runs_dir().join(format!("{}.journal", super::ulid_like_stamp()));
    let spec = GraphSpec::from_toml_str(spec_text)?;
    let outcome = executor
        .run(
            &spec,
            spec_text,
            RunInput {
                run_kind: wire::RunKind::LessonDistillation as i32,
                ..Default::default()
            },
            &path,
            &OfflineEcho,
            &AutoApprove,
        )
        .await?;
    ensure!(
        outcome.status == wire::RunStatus::Succeeded,
        "distillation failed; inspect {}",
        path.display()
    );
    super::index_run(&spec, spec_text, &outcome).await?;
    let frames = JournalReader::read_all(&path)?;
    Ok((path, frames))
}
