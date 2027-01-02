//! Research-grade metrics folded from run journals (Phase 3, C5 v1).
//!
//! A journal is already an MCW dataset; this module turns one (or many) into
//! the numbers a researcher needs: outcomes, failure-mode frequencies, repair
//! counts and costs, evidence-level distributions, and convergence behavior.
//! Everything here is *folded from recorded events* — nothing is estimated,
//! nothing is imputed. If a value was never journaled, it is absent, not
//! guessed (the honest-values rule applies to research output most of all).
//!
//! `graffy metrics` in the CLI scans a directory of journals, folds each with
//! [`RunMetrics::fold`], and aggregates with [`AggregateMetrics::from_rows`].
//! `--json` emits the same structures via serde for portable analysis.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::journal::wire;
use graffy_proto::mcw::v1 as mcw;
use wire::run_event::Event;

/// Strip a protobuf enum prefix and lowercase the remainder:
/// `FAILURE_MODE_DRIFT` → `drift`, `SUPPORT_LEVEL_L2` → `l2`.
fn label(raw: &str, prefix: &str) -> String {
    raw.strip_prefix(prefix).unwrap_or(raw).to_ascii_lowercase()
}

fn failure_mode_label(mode: i32) -> String {
    let name = mcw::FailureMode::try_from(mode)
        .unwrap_or(mcw::FailureMode::Unspecified)
        .as_str_name();
    label(name, "FAILURE_MODE_")
}

fn repair_op_label(op: i32) -> String {
    let name = mcw::RepairOperation::try_from(op)
        .unwrap_or(mcw::RepairOperation::Unspecified)
        .as_str_name();
    label(name, "REPAIR_OPERATION_")
}

fn support_level_label(level: i32) -> String {
    let name = mcw::SupportLevel::try_from(level)
        .unwrap_or(mcw::SupportLevel::Unspecified)
        .as_str_name();
    label(name, "SUPPORT_LEVEL_")
}

fn run_status_label(status: i32) -> String {
    let name = wire::RunStatus::try_from(status)
        .unwrap_or(wire::RunStatus::Unspecified)
        .as_str_name();
    label(name, "RUN_STATUS_")
}

/// Metrics for a single run, folded from its journal events.
#[derive(Debug, Default, Clone, Serialize)]
pub struct RunMetrics {
    pub run_id: String,
    pub graph_id: String,
    pub graph_name: String,
    pub spec_sha256: String,
    pub graffy_version: String,
    /// Coordination session this run belonged to (links retry attempts).
    pub session_id: String,
    /// External attempt group (one prompt→response attempt group). Legacy
    /// journals leave it empty; convergence then treats the run as its own
    /// group (conservative).
    pub attempt_group_id: String,
    /// wire::RunKind of this journal (0 for legacy journals).
    pub run_kind: i32,
    /// Terminal status label (`succeeded`, `failed`, `budget_exhausted`, …);
    /// `unfinished` when the journal has no RunFinished frame.
    pub status: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: u64,
    pub events: u64,
    pub model_calls: u64,
    pub tool_calls: u64,
    pub ius_recorded: u64,
    /// Total journaled failure signals, and their breakdown by MCW mode.
    pub failure_signals: u64,
    pub failures_by_mode: BTreeMap<String, u64>,
    /// Repairs executed, by MCW repair operation, plus observed repair cost.
    pub repairs: u64,
    pub repairs_by_op: BTreeMap<String, u64>,
    pub repair_cost_tokens: u64,
    /// Repairs whose attempt's RUN succeeded (deprecated `successful`); not target resolution.
    pub repairs_run_passed: u64,
    /// Legacy mode-recurrence proxy only; never evidence that the target IU failure was repaired.
    pub legacy_recurrence_assessed: u64,
    pub legacy_mode_not_repeated: u64,
    /// Evidence artifacts recorded, by OPERATIONAL support level (not
    /// the MCW Article IV ladder — see Blocker A).
    pub evidence_artifacts: u64,
    pub evidence_by_level: BTreeMap<String, u64>,
    /// Routing decisions with escalation_level > 0 — each one is a quality
    /// failure that routed UP the ladder instead of bouncing back.
    pub escalations: u64,
    pub max_escalation_level: u32,
    /// Nodes skipped because they exhausted their visit cap (convergence
    /// failure — the run stopped retrying rather than looping forever).
    pub visit_cap_hits: u64,
    /// Highest number of times any single node ran (1 = straight-through).
    pub max_node_visits: u64,
    pub approvals_approved: u64,
    pub approvals_rejected: u64,
    pub hrdm_samples: u64,
}

impl RunMetrics {
    /// Fold a run's journal events into metrics. Purely mechanical: every
    /// number is a count or sum over recorded frames.
    pub fn fold(events: &[wire::RunEvent]) -> Self {
        let mut m = RunMetrics {
            status: "unfinished".to_owned(),
            ..Default::default()
        };
        let mut visits: BTreeMap<String, u64> = BTreeMap::new();
        for frame in events {
            m.events += 1;
            if m.run_id.is_empty() && !frame.run_id.is_empty() {
                m.run_id = frame.run_id.clone();
            }
            let Some(event) = &frame.event else { continue };
            match event {
                Event::RunStarted(man) => {
                    m.graph_id = man.graph_id.clone();
                    m.graph_name = man.graph_name.clone();
                    m.spec_sha256 = man.spec_sha256.clone();
                    m.graffy_version = man.graffy_version.clone();
                    m.session_id = man.session_id.clone();
                    m.attempt_group_id = man.attempt_group_id.clone();
                    m.run_kind = man.run_kind;
                }
                Event::RunFinished(fin) => {
                    m.status = run_status_label(fin.status);
                    m.input_tokens = fin.total_input_tokens;
                    m.output_tokens = fin.total_output_tokens;
                    m.cost_usd = fin.total_usd;
                    m.duration_ms = fin.duration_ms;
                }
                Event::ModelCall(_) => m.model_calls += 1,
                Event::ToolCall(_) => m.tool_calls += 1,
                Event::IuRecorded(_) => m.ius_recorded += 1,
                Event::FailureRaised(f) => {
                    m.failure_signals += 1;
                    *m.failures_by_mode
                        .entry(failure_mode_label(f.mode))
                        .or_default() += 1;
                }
                Event::RepairExecuted(r) => {
                    m.repairs += 1;
                    if r.successful {
                        m.repairs_run_passed += 1;
                    }
                    if let Some(resolved) = r.target_failure_resolved {
                        m.legacy_recurrence_assessed += 1;
                        if resolved {
                            m.legacy_mode_not_repeated += 1;
                        }
                    }
                    m.repair_cost_tokens += r.cost_tokens;
                    *m.repairs_by_op
                        .entry(repair_op_label(r.operation))
                        .or_default() += 1;
                }
                Event::EvidenceRecorded(a) => {
                    m.evidence_artifacts += 1;
                    *m.evidence_by_level
                        .entry(support_level_label(a.level))
                        .or_default() += 1;
                }
                Event::RoutingDecision(d) => {
                    if d.escalation_level > 0 {
                        m.escalations += 1;
                        m.max_escalation_level = m.max_escalation_level.max(d.escalation_level);
                    }
                }
                Event::NodeTransition(t) => {
                    if t.to == wire::NodeState::Running as i32 {
                        let v = visits.entry(t.node_id.clone()).or_default();
                        *v += 1;
                    }
                    if t.to == wire::NodeState::Skipped as i32 && t.note.contains("visit cap") {
                        m.visit_cap_hits += 1;
                    }
                }
                Event::Approval(a) => match wire::ApprovalDecision::try_from(a.decision) {
                    Ok(wire::ApprovalDecision::Approved) | Ok(wire::ApprovalDecision::Edited) => {
                        m.approvals_approved += 1;
                    }
                    Ok(wire::ApprovalDecision::Rejected) => {
                        m.approvals_rejected += 1;
                    }
                    _ => {}
                },
                Event::HrdmSampled(_) => m.hrdm_samples += 1,
                Event::Budget(_)
                | Event::McwSnapshot(_)
                | Event::BoundaryEvent(_)
                | Event::Segmentation(_)
                | Event::GraphRouting(_)
                | Event::LessonConfirmed(_)
                | Event::RouteLessonConfirmed(_)
                | Event::ConversationCompaction(_) => {}
            }
        }
        m.max_node_visits = visits.values().copied().max().unwrap_or(0);
        m
    }
}

/// Session-level convergence view: one row per coordination session,
/// folding its runs IN ORDER (C2 retry chains are repair episodes).
#[derive(Debug, Serialize)]
pub struct SessionMetrics {
    pub session_id: String,
    pub runs: u64,
    /// 1-based index of the first succeeded run, if any (attempts-to-pass).
    pub attempts_to_pass: Option<u32>,
    pub converged: bool,
    pub repairs: u64,
    pub repairs_run_passed: u64,
    pub repair_cost_tokens: u64,
    pub failure_signals: u64,
}

/// Is this row an HRDM rating observation (never an execution run)?
pub fn is_rating_observation(r: &RunMetrics) -> bool {
    r.run_kind == wire::RunKind::RatingObservation as i32 || r.graph_id == "graffy.mcw.rating"
}

/// Is this row a routing run (ADR-0012)? It selects a graph for a prompt and
/// is never an execution attempt, exchange or session turn.
pub fn is_routing_run(r: &RunMetrics) -> bool {
    r.run_kind == wire::RunKind::Routing as i32
}

fn is_execution(r: &RunMetrics) -> bool {
    !is_rating_observation(r)
        && !is_routing_run(r)
        && r.run_kind != wire::RunKind::LessonDistillation as i32
        && r.run_kind != wire::RunKind::Compaction as i32
}

/// Convergence view per EXTERNAL ATTEMPT GROUP (P0.1): one prompt→response
/// attempt group and its automatic retries. Convergence is computed here,
/// never per whole session — a session of five clean exchanges is five
/// groups with one attempt each, not one five-attempt struggle.
#[derive(Debug, Clone, Serialize)]
pub struct AttemptGroupMetrics {
    pub attempt_group_id: String,
    pub session_id: String,
    pub attempts: u64,
    /// 1-based attempt index of the first passing run, if any.
    pub attempts_to_pass: Option<u32>,
    pub converged: bool,
    pub repairs: u64,
    pub repair_cost_tokens: u64,
}

/// Group execution rows (rating observations excluded) into attempt groups,
/// preserving row order. Legacy rows without a group id are their own group.
pub fn attempt_groups_from_rows(rows: &[RunMetrics]) -> Vec<AttemptGroupMetrics> {
    let mut order: Vec<String> = Vec::new();
    let mut map: BTreeMap<String, AttemptGroupMetrics> = BTreeMap::new();
    for r in rows {
        if !is_execution(r) {
            continue;
        }
        let gid = if r.attempt_group_id.is_empty() {
            r.run_id.clone()
        } else {
            r.attempt_group_id.clone()
        };
        let entry = map.entry(gid.clone()).or_insert_with(|| {
            order.push(gid.clone());
            AttemptGroupMetrics {
                attempt_group_id: gid.clone(),
                session_id: r.session_id.clone(),
                attempts: 0,
                attempts_to_pass: None,
                converged: false,
                repairs: 0,
                repair_cost_tokens: 0,
            }
        });
        entry.attempts += 1;
        if r.status == "succeeded" && entry.attempts_to_pass.is_none() {
            entry.attempts_to_pass = Some(entry.attempts as u32);
            entry.converged = true;
        }
        entry.repairs += r.repairs;
        entry.repair_cost_tokens += r.repair_cost_tokens;
    }
    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}

/// Group per-run rows into session rows, preserving row order. Rating
/// pseudo-runs are excluded — a rating observes a session, it is not an
/// attempt within one.
pub fn sessions_from_rows(rows: &[RunMetrics]) -> Vec<SessionMetrics> {
    let mut order: Vec<String> = Vec::new();
    let mut map: BTreeMap<String, SessionMetrics> = BTreeMap::new();
    for r in rows {
        if r.session_id.is_empty() || !is_execution(r) {
            continue;
        }
        let entry = map.entry(r.session_id.clone()).or_insert_with(|| {
            order.push(r.session_id.clone());
            SessionMetrics {
                session_id: r.session_id.clone(),
                runs: 0,
                attempts_to_pass: None,
                converged: false,
                repairs: 0,
                repairs_run_passed: 0,
                repair_cost_tokens: 0,
                failure_signals: 0,
            }
        });
        entry.runs += 1;
        if r.status == "succeeded" && entry.attempts_to_pass.is_none() {
            entry.attempts_to_pass = Some(entry.runs as u32);
            entry.converged = true;
        }
        entry.repairs += r.repairs;
        entry.repairs_run_passed += r.repairs_run_passed;
        entry.repair_cost_tokens += r.repair_cost_tokens;
        entry.failure_signals += r.failure_signals;
    }
    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}

/// Mechanical window proposal per the HRDM adaptation: five consecutive
/// exchanges (runs) per window, final partial window included. Inclusive
/// (start, end) row indices — the human rater confirms or corrects.
pub fn propose_windows(runs: usize) -> Vec<(usize, usize)> {
    if runs == 0 {
        return Vec::new();
    }
    (0..runs)
        .step_by(5)
        .map(|s| (s, (s + 4).min(runs - 1)))
        .collect()
}

/// Mechanical repair-episode proposal: a span opening at the first
/// non-succeeded run and closing at the first succeeded run at-or-after a
/// repair-carrying run (or the last run). Proposed only when some run
/// actually journaled repairs; v1 proposes at most one episode. A proposal
/// is an assist for the rater, never a score.
pub fn propose_episodes(rows: &[RunMetrics]) -> Vec<(usize, usize)> {
    let Some(first_repair) = rows.iter().position(|r| r.repairs > 0) else {
        return Vec::new();
    };
    let start = rows[..first_repair]
        .iter()
        .position(|r| r.status != "succeeded")
        .unwrap_or(first_repair);
    let end = rows
        .iter()
        .enumerate()
        .skip(first_repair)
        .find(|(_, r)| r.status == "succeeded")
        .map(|(i, _)| i)
        .unwrap_or(rows.len() - 1);
    vec![(start, end)]
}

/// Cross-run aggregate — the numbers a paper cites.
#[derive(Debug, Default, Serialize)]
pub struct AggregateMetrics {
    pub runs: u64,
    pub runs_by_status: BTreeMap<String, u64>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub model_calls: u64,
    pub tool_calls: u64,
    pub ius_recorded: u64,
    pub failure_signals: u64,
    pub failures_by_mode: BTreeMap<String, u64>,
    pub repairs: u64,
    pub repairs_by_op: BTreeMap<String, u64>,
    pub repair_cost_tokens: u64,
    pub evidence_artifacts: u64,
    pub evidence_by_level: BTreeMap<String, u64>,
    pub hrdm_samples: u64,
    /// Runs where at least one quality failure escalated the routing ladder.
    pub runs_with_escalation: u64,
    /// Of those, how many still finished `succeeded` — the ladder's win rate.
    /// `null` in JSON when no run escalated (never a fabricated 0 or 1).
    pub escalation_success_rate: Option<f64>,
    /// Success rate of runs that never needed escalation, for comparison.
    pub baseline_success_rate: Option<f64>,
    /// Runs where some node exhausted its visit cap (convergence exhaustion).
    pub runs_with_cap_hits: u64,
    pub mean_escalations_per_run: f64,
    /// Distinct coordination sessions among execution rows.
    pub sessions: u64,
    /// Convergence per EXTERNAL ATTEMPT GROUP (P0.1) — never per session.
    pub attempt_groups: u64,
    pub groups_with_retries: u64,
    pub groups_converged_after_retry: u64,
    pub mean_attempts_to_converge: Option<f64>,
    /// HRDM rating observation journals seen (counted separately; they
    /// contribute samples and NOTHING else).
    pub rating_observations: u64,
    /// Routing runs (ADR-0012) — counted here and in no execution aggregate.
    pub routing_runs: u64,
    /// Tokens a decision-model router reported spending — kept out of the
    /// execution token totals, never dropped.
    pub routing_tokens: u64,
    pub repairs_run_passed: u64,
    /// Run-passed / all repairs (`null` when none ran). NOT causal efficacy.
    pub repair_run_passed_rate: Option<f64>,
    pub legacy_recurrence_assessed: u64,
    pub legacy_mode_not_repeated: u64,
    /// Legacy same-mode non-recurrence ratio, not target resolution or causal effectiveness.
    pub legacy_mode_nonrecurrence_rate: Option<f64>,
}

/// Keep an unobserved rate distinct from an observed zero.
fn ratio(count: u64, total: u64) -> Option<f64> {
    if total == 0 {
        return None;
    }
    Some(count as f64 / total as f64)
}

impl AggregateMetrics {
    pub fn from_rows(rows: &[RunMetrics]) -> Self {
        let mut a = AggregateMetrics::default();
        // P0.1: rating observations are ABOUT sessions — they contribute
        // their HRDM samples and nothing else to any aggregate.
        // Routing runs likewise: counted once as routing, never as execution.
        let exec_rows: Vec<&RunMetrics> = rows.iter().filter(|r| is_execution(r)).collect();
        for r in rows.iter().filter(|r| is_routing_run(r)) {
            a.routing_runs += 1;
            a.routing_tokens += r.input_tokens + r.output_tokens;
        }
        for r in rows.iter().filter(|r| is_rating_observation(r)) {
            a.rating_observations += 1;
            a.hrdm_samples += r.hrdm_samples;
        }
        let mut esc_runs = 0u64;
        let mut esc_succeeded = 0u64;
        let mut base_runs = 0u64;
        let mut base_succeeded = 0u64;
        let mut escalations_total = 0u64;
        for r in exec_rows.iter().copied() {
            a.runs += 1;
            *a.runs_by_status.entry(r.status.clone()).or_default() += 1;
            a.input_tokens += r.input_tokens;
            a.output_tokens += r.output_tokens;
            a.cost_usd += r.cost_usd;
            a.model_calls += r.model_calls;
            a.tool_calls += r.tool_calls;
            a.ius_recorded += r.ius_recorded;
            a.failure_signals += r.failure_signals;
            a.repairs += r.repairs;
            a.repairs_run_passed += r.repairs_run_passed;
            a.legacy_recurrence_assessed += r.legacy_recurrence_assessed;
            a.legacy_mode_not_repeated += r.legacy_mode_not_repeated;
            a.repair_cost_tokens += r.repair_cost_tokens;
            a.evidence_artifacts += r.evidence_artifacts;
            a.hrdm_samples += r.hrdm_samples;
            for (k, v) in &r.failures_by_mode {
                *a.failures_by_mode.entry(k.clone()).or_default() += v;
            }
            for (k, v) in &r.repairs_by_op {
                *a.repairs_by_op.entry(k.clone()).or_default() += v;
            }
            for (k, v) in &r.evidence_by_level {
                *a.evidence_by_level.entry(k.clone()).or_default() += v;
            }
            escalations_total += r.escalations;
            let succeeded = r.status == "succeeded";
            if r.escalations > 0 {
                esc_runs += 1;
                if succeeded {
                    esc_succeeded += 1;
                }
            } else {
                base_runs += 1;
                if succeeded {
                    base_succeeded += 1;
                }
            }
            if r.visit_cap_hits > 0 {
                a.runs_with_cap_hits += 1;
            }
        }
        a.runs_with_escalation = esc_runs;
        a.escalation_success_rate = ratio(esc_succeeded, esc_runs);
        a.baseline_success_rate = ratio(base_succeeded, base_runs);
        a.mean_escalations_per_run = if a.runs > 0 {
            escalations_total as f64 / a.runs as f64
        } else {
            0.0
        };
        let sessions = sessions_from_rows(rows);
        a.sessions = sessions.len() as u64;
        // P0.1: convergence is a property of one external attempt group —
        // its automatic retries — NEVER of a whole session of exchanges.
        let groups = attempt_groups_from_rows(rows);
        a.attempt_groups = groups.len() as u64;
        let mut attempts_sum = 0u64;
        for g in &groups {
            if g.attempts > 1 {
                a.groups_with_retries += 1;
                if let Some(n) = g.attempts_to_pass {
                    a.groups_converged_after_retry += 1;
                    attempts_sum += u64::from(n);
                }
            }
        }
        a.mean_attempts_to_converge = ratio(attempts_sum, a.groups_converged_after_retry);
        a.repair_run_passed_rate = ratio(a.repairs_run_passed, a.repairs);
        a.legacy_mode_nonrecurrence_rate =
            ratio(a.legacy_mode_not_repeated, a.legacy_recurrence_assessed);
        a
    }
}

/// Everything `graffy metrics --json` emits: per-run rows + the aggregate.
#[derive(Debug, Serialize)]
pub struct MetricsReport {
    pub generated_by: String,
    pub runs: Vec<RunMetrics>,
    pub sessions: Vec<SessionMetrics>,
    pub attempt_groups: Vec<AttemptGroupMetrics>,
    pub aggregate: AggregateMetrics,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unobserved_rates_are_absent() {
        let a = AggregateMetrics::from_rows(&[]);
        assert_eq!(a.escalation_success_rate, None);
        assert_eq!(a.baseline_success_rate, None);
        assert_eq!(a.mean_attempts_to_converge, None);
        assert_eq!(a.repair_run_passed_rate, None);
        assert_eq!(a.legacy_mode_nonrecurrence_rate, None);
    }

    fn ev(seq: u64, event: Event) -> wire::RunEvent {
        wire::RunEvent {
            run_id: "run_T".to_owned(),
            seq,
            at: None,
            event: Some(event),
        }
    }

    fn sample_events() -> Vec<wire::RunEvent> {
        vec![
            ev(
                1,
                Event::RunStarted(wire::RunManifest {
                    run_id: "run_T".to_owned(),
                    graph_id: "graffy.test".to_owned(),
                    graph_name: "Test Graph".to_owned(),
                    spec_sha256: "abc123".to_owned(),
                    graffy_version: "0.1.0-test".to_owned(),
                    ..Default::default()
                }),
            ),
            ev(
                2,
                Event::NodeTransition(wire::NodeTransition {
                    node_id: "draft".to_owned(),
                    from: wire::NodeState::Queued as i32,
                    to: wire::NodeState::Running as i32,
                    note: String::new(),
                }),
            ),
            ev(
                3,
                Event::NodeTransition(wire::NodeTransition {
                    node_id: "draft".to_owned(),
                    from: wire::NodeState::Queued as i32,
                    to: wire::NodeState::Running as i32,
                    note: String::new(),
                }),
            ),
            ev(4, Event::ModelCall(wire::ModelCallRecord::default())),
            ev(
                5,
                Event::RoutingDecision(wire::RoutingDecision {
                    node_id: "draft".to_owned(),
                    escalation_level: 1,
                    ..Default::default()
                }),
            ),
            ev(
                6,
                Event::FailureRaised(mcw::FailureSignal {
                    mode: mcw::FailureMode::FalseAlignment as i32,
                    ..Default::default()
                }),
            ),
            ev(
                7,
                Event::RepairExecuted(mcw::RepairAction {
                    operation: mcw::RepairOperation::Regrounding as i32,
                    cost_tokens: 120,
                    successful: true,
                    ..Default::default()
                }),
            ),
            ev(
                8,
                Event::EvidenceRecorded(mcw::EvidenceArtifact {
                    level: mcw::SupportLevel::Observational as i32,
                    ..Default::default()
                }),
            ),
            ev(9, Event::IuRecorded(mcw::InformationUnit::default())),
            ev(
                10,
                Event::NodeTransition(wire::NodeTransition {
                    node_id: "verify".to_owned(),
                    from: wire::NodeState::Queued as i32,
                    to: wire::NodeState::Skipped as i32,
                    note: "visit cap exceeded".to_owned(),
                }),
            ),
            ev(
                11,
                Event::RunFinished(wire::RunFinished {
                    status: wire::RunStatus::Succeeded as i32,
                    total_input_tokens: 500,
                    total_output_tokens: 200,
                    total_usd: 0.0,
                    duration_ms: 42,
                    failure_signal_count: 1,
                    repair_count: 1,
                    summary: String::new(),
                }),
            ),
        ]
    }

    #[test]
    fn fold_counts_only_what_was_journaled() {
        let m = RunMetrics::fold(&sample_events());
        assert_eq!(m.run_id, "run_T");
        assert_eq!(m.graph_id, "graffy.test");
        assert_eq!(m.status, "succeeded");
        assert_eq!(m.input_tokens, 500);
        assert_eq!(m.model_calls, 1);
        assert_eq!(m.escalations, 1);
        assert_eq!(m.max_escalation_level, 1);
        assert_eq!(m.failure_signals, 1);
        assert_eq!(m.failures_by_mode.get("false_alignment"), Some(&1));
        assert_eq!(m.repairs, 1);
        assert_eq!(m.repairs_by_op.get("regrounding"), Some(&1));
        assert_eq!(m.repair_cost_tokens, 120);
        assert_eq!(m.evidence_by_level.get("observational"), Some(&1));
        assert_eq!(m.visit_cap_hits, 1);
        assert_eq!(m.max_node_visits, 2);
        assert_eq!(m.ius_recorded, 1);
    }

    #[test]
    fn unfinished_journal_reports_unfinished_never_a_guess() {
        let events = &sample_events()[..3];
        let m = RunMetrics::fold(events);
        assert_eq!(m.status, "unfinished");
        assert_eq!(m.input_tokens, 0, "no RunFinished frame means no totals");
    }

    #[test]
    fn sessions_fold_retry_chains_into_convergence_rows() {
        let r1 = RunMetrics {
            session_id: "s1".into(),
            attempt_group_id: "g1".into(),
            status: "failed".into(),
            failure_signals: 2,
            ..Default::default()
        };
        let r2 = RunMetrics {
            session_id: "s1".into(),
            attempt_group_id: "g1".into(),
            status: "succeeded".into(),
            repairs: 1,
            repairs_run_passed: 1,
            legacy_recurrence_assessed: 1,
            legacy_mode_not_repeated: 1,
            repair_cost_tokens: 40,
            ..Default::default()
        };
        let solo = RunMetrics {
            session_id: "s2".into(),
            status: "succeeded".into(),
            ..Default::default()
        };
        let sessions = sessions_from_rows(&[r1.clone(), r2.clone(), solo.clone()]);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].runs, 2);

        let a = AggregateMetrics::from_rows(&[r1, r2]);
        assert_eq!(a.sessions, 1);
        assert_eq!(a.attempt_groups, 1, "both attempts share one group");
        assert_eq!(a.groups_with_retries, 1);
        assert_eq!(a.groups_converged_after_retry, 1);
        assert_eq!(a.mean_attempts_to_converge, Some(2.0));

        // P0.1: five clean exchanges = five one-attempt groups, zero retries
        // — never a five-attempt struggle.
        let five: Vec<RunMetrics> = (0..5)
            .map(|i| RunMetrics {
                session_id: "s9".into(),
                attempt_group_id: format!("g{i}"),
                status: "succeeded".into(),
                ..Default::default()
            })
            .collect();
        let a5 = AggregateMetrics::from_rows(&five);
        assert_eq!(a5.attempt_groups, 5);
        assert_eq!(a5.groups_with_retries, 0);
        assert_eq!(a5.mean_attempts_to_converge, None);
        assert_eq!(a.repair_run_passed_rate, Some(1.0));
        assert_eq!(a.legacy_mode_nonrecurrence_rate, Some(1.0));

        let none = AggregateMetrics::from_rows(&[]);
        assert_eq!(
            none.legacy_mode_nonrecurrence_rate, None,
            "unassessed → null, never 0"
        );
    }

    #[test]
    fn routing_runs_are_counted_once_and_never_as_execution() {
        // ADR-0012: a routing run is about a prompt. It must not add a run,
        // an attempt group, or a session turn to any execution view.
        let turn = RunMetrics {
            session_id: "s1".into(),
            attempt_group_id: "g1".into(),
            status: "succeeded".into(),
            ..Default::default()
        };
        let routing = RunMetrics {
            session_id: "s1".into(),
            attempt_group_id: "g-router".into(),
            run_kind: wire::RunKind::Routing as i32,
            status: "succeeded".into(),
            input_tokens: 40,
            output_tokens: 1,
            ..Default::default()
        };
        let rows = vec![routing, turn.clone()];
        let with = AggregateMetrics::from_rows(&rows);
        let without = AggregateMetrics::from_rows(&[turn]);
        assert_eq!(with.runs, without.runs);
        assert_eq!(with.runs_by_status, without.runs_by_status);
        assert_eq!((with.routing_runs, without.routing_runs), (1, 0));
        assert_eq!(with.input_tokens, without.input_tokens);
        assert_eq!(
            with.routing_tokens, 41,
            "decider tokens are reported, separately"
        );
        assert_eq!(attempt_groups_from_rows(&rows).len(), 1);
        assert_eq!(sessions_from_rows(&rows)[0].runs, 1);
    }

    #[test]
    fn rating_observations_change_no_execution_aggregate() {
        // P0.1 regression: HRDM rating pseudo-runs are observations ABOUT a
        // session, not runs within it. They must not perturb any execution
        // aggregate while their samples are still counted.
        let exec_rows = vec![
            RunMetrics {
                session_id: "s1".into(),
                status: "succeeded".into(),
                input_tokens: 10,
                ..Default::default()
            },
            RunMetrics {
                session_id: "s1".into(),
                status: "failed".into(),
                ..Default::default()
            },
        ];
        let rating = RunMetrics {
            session_id: "s1".into(),
            graph_id: "graffy.mcw.rating".into(),
            status: "succeeded".into(),
            hrdm_samples: 3,
            ..Default::default()
        };
        let without = AggregateMetrics::from_rows(&exec_rows);
        let mut with_rating = exec_rows.clone();
        with_rating.push(rating);
        let with = AggregateMetrics::from_rows(&with_rating);
        assert_eq!(with.runs, without.runs, "rating rows are not runs");
        assert_eq!(with.runs_by_status, without.runs_by_status);
        assert_eq!(with.input_tokens, without.input_tokens);
        assert_eq!(with.baseline_success_rate, without.baseline_success_rate);
        assert_eq!(
            with.hrdm_samples,
            without.hrdm_samples + 3,
            "samples still counted"
        );
        assert_eq!(with.rating_observations, 1);
    }

    #[test]
    fn window_and_episode_proposals_are_mechanical() {
        assert_eq!(propose_windows(7), vec![(0, 4), (5, 6)]);
        assert!(propose_windows(0).is_empty());
        assert!(propose_episodes(&[]).is_empty());
        let rows = vec![
            RunMetrics {
                status: "failed".into(),
                ..Default::default()
            },
            RunMetrics {
                status: "succeeded".into(),
                repairs: 1,
                ..Default::default()
            },
        ];
        assert_eq!(propose_episodes(&rows), vec![(0, 1)]);
        let no_repairs = vec![RunMetrics {
            status: "failed".into(),
            ..Default::default()
        }];
        assert!(
            propose_episodes(&no_repairs).is_empty(),
            "no repairs → no proposed episode"
        );
    }

    #[test]
    fn aggregate_computes_escalation_efficacy_honestly() {
        let escalated_and_won = RunMetrics {
            status: "succeeded".to_owned(),
            escalations: 2,
            ..Default::default()
        };
        let straight_through_failed = RunMetrics {
            status: "failed".to_owned(),
            visit_cap_hits: 1,
            ..Default::default()
        };
        let a = AggregateMetrics::from_rows(&[escalated_and_won, straight_through_failed]);
        assert_eq!(a.runs, 2);
        assert_eq!(a.runs_with_escalation, 1);
        assert_eq!(a.escalation_success_rate, Some(1.0));
        assert_eq!(a.baseline_success_rate, Some(0.0));
        assert_eq!(a.runs_with_cap_hits, 1);
        assert_eq!(a.mean_escalations_per_run, 1.0);

        let empty = AggregateMetrics::from_rows(&[]);
        assert_eq!(
            empty.escalation_success_rate, None,
            "no escalated runs must serialize as null, never a fabricated rate"
        );
    }
}
