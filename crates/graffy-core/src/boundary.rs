//! External-boundary transcript projection (HRDM adaptation §2).
//!
//! Canonical H/R/D/M is scored only over contributions that actually crossed
//! the HCW/ACW boundary. A graffy run, node, model call, retry attempt, or
//! journal file is an implementation container — NOT automatically a
//! canonical turn or exchange. This module derives `BoundaryTurn` records
//! from full journal event streams, pairs them into completed exchanges,
//! proposes complete five-exchange windows and external repair episodes, and
//! separates internal orchestration (drafts, judge critiques, automatic
//! retries) into a distinct telemetry class that is never silently relabeled
//! as canonical data.
//!
//! Everything here is a MECHANICAL PROPOSAL for a human rater to confirm or
//! correct (adaptation §5.1). Proposals never become scores by themselves,
//! and when boundary visibility cannot be proven the projection says
//! `Unknown` — it does not guess.

use crate::journal::wire;
use graffy_proto::mcw::v1 as mcw;
use graffy_proto::prost_types;
use wire::run_event::Event;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryActor {
    Human,
    Ai,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryRole {
    Prompt,
    /// A human correction/clarification captured at intake (source = human).
    Correction,
    /// An AI approval/clarification question shown to the human.
    ApprovalQuestion,
    /// A human approval decision (approve / edit) on a gate.
    ApprovalDecision,
    /// The verified response actually shown to the human.
    VerifiedResponse,
    /// Delivered output without a passing review of that exact draft.
    Response,
    Unknown,
}

/// Whether the content provably crossed the human/AI boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    /// Cannot be proven from the journal — affected units are unratable.
    Unknown,
}

/// One contribution that crossed (or may have crossed) the boundary.
#[derive(Debug, Clone)]
pub struct BoundaryTurn {
    pub actor: BoundaryActor,
    /// The external attempt group whose runs produced this turn — duplicate
    /// prompts collapse ONLY within one group (P0.1); identical text in two
    /// real exchanges stays two turns.
    pub attempt_group_id: String,
    pub role: BoundaryRole,
    /// Verbatim boundary-visible content.
    pub content: String,
    pub at: Option<prost_types::Timestamp>,
    /// Immutable journal references: `journal://<run_id>/<seq>`. Duplicate
    /// prompts across automatic retry attempts collapse into ONE turn whose
    /// refs list every occurrence (dedup provenance).
    pub refs: Vec<String>,
    pub visibility: Visibility,
}

/// An adjacent human→AI pair of boundary turns (canonical exchange).
#[derive(Debug, Clone)]
pub struct Exchange {
    pub human_turn: usize,
    pub ai_turn: usize,
    /// Which party initiated this exchange (canonical exchanges run in both
    /// directions: Human→AI and AI→Human, e.g. approval question → decision).
    pub initiated_by: BoundaryActor,
}

/// A candidate EXTERNAL repair episode: opens at a human repair-initiating
/// boundary turn; closes at the first later completed exchange that does not
/// re-raise a correction (v1 proxy for "both parties proceed without
/// re-raising"). `closed_at_exchange = None` means the episode never closed
/// in the observed session.
#[derive(Debug, Clone)]
pub struct RepairEpisode {
    pub initiating_turn: usize,
    pub closed_at_exchange: Option<usize>,
}

/// Internal orchestration telemetry — reported SEPARATELY from canonical
/// units, never as H/R/D/M (adaptation §1.2).
#[derive(Debug, Default, Clone)]
pub struct InternalTelemetry {
    pub runs: u64,
    /// Runs that carried automatic retry feedback (internal repair attempts).
    pub retry_runs: u64,
    pub failure_signals: u64,
    pub repair_actions: u64,
    /// Runs that ended without a verified response (not exchanges).
    pub runs_without_verified_response: u64,
}

/// The full projection for one session.
#[derive(Debug, Default, Clone)]
pub struct BoundaryProjection {
    pub session_id: String,
    pub turns: Vec<BoundaryTurn>,
    /// Completed exchanges only (both boundary turns present).
    pub exchanges: Vec<Exchange>,
    /// COMPLETE five-exchange windows, as inclusive (start, end) exchange
    /// indices. An incomplete trailing group is never included.
    pub complete_windows: Vec<(usize, usize)>,
    /// Exchanges left over after the last complete window (reported, not
    /// silently scored).
    pub trailing_exchanges: usize,
    pub repair_episodes: Vec<RepairEpisode>,
    pub internal: InternalTelemetry,
    /// Blinding note: this projection intentionally carries NO provider,
    /// model, tier, routing, spec/graph-name, judge-verdict, or
    /// machine-assigned failure-label fields (adaptation §5.3).
    pub blinding_profile: &'static str,
}

pub const BLINDING_PROFILE: &str = "boundary-v2";

/// Order a session's runs by validated manifest timestamps (falling back to
/// the first event's timestamp), tie-broken deterministically by run id —
/// NEVER by filename (P0.1: custom journal names cannot reorder a session).
pub fn order_runs(runs: &mut [Vec<wire::RunEvent>]) {
    fn key(events: &[wire::RunEvent]) -> (i64, i32, String) {
        let run_id = events
            .iter()
            .find(|e| !e.run_id.is_empty())
            .map(|e| e.run_id.clone())
            .unwrap_or_default();
        let ts = events
            .iter()
            .find_map(|e| match &e.event {
                Some(Event::RunStarted(m)) => m.started_at,
                _ => None,
            })
            .or_else(|| events.iter().find_map(|e| e.at));
        match ts {
            Some(t) => (t.seconds, t.nanos, run_id),
            None => (i64::MAX, i32::MAX, run_id),
        }
    }
    runs.sort_by_key(|events| key(events));
}

/// A confirmed prior contribution or a disclosure inserted by the context policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub source_refs: Vec<String>,
    pub source_iu_ids: Vec<String>,
    pub actor: &'static str,
    pub content: String,
    pub role: BoundaryRole,
}

impl HistoryEntry {
    pub fn actor_and_content(&self) -> (&str, &str) {
        (self.actor, &self.content)
    }

    pub fn is_correction(&self) -> bool {
        self.actor == "human" && self.role == BoundaryRole::Correction
    }
}

/// Carry the recorded role through selection. Legacy turns with unconfirmed
/// delivery still cannot enter the model's history.
pub fn hydration_from(projection: &BoundaryProjection) -> Vec<HistoryEntry> {
    projection
        .turns
        .iter()
        .filter(|t| t.visibility == Visibility::Visible)
        .map(|t| HistoryEntry {
            source_refs: t.refs.clone(),
            source_iu_ids: Vec::new(),
            actor: match t.actor {
                BoundaryActor::Human => "human",
                BoundaryActor::Ai => "ai",
            },
            content: t.content.clone(),
            role: t.role,
        })
        .collect()
}

/// Resolve the projection's receipts to original IUs. A gate can point
/// directly to a boundary event; it still has a receipt but no IU ID.
pub fn hydration_with_sources(
    projection: &BoundaryProjection,
    runs: &[Vec<wire::RunEvent>],
) -> Vec<HistoryEntry> {
    let mut history = hydration_from(projection);
    // Sequence numbers increase strictly within a decoded journal. Resolve
    // just the visible references rather than indexing every historical
    // draft and every hydrated copy of the previous transcript.
    let by_run: std::collections::HashMap<_, _> = runs
        .iter()
        .filter_map(|events| Some((events.first()?.run_id.as_str(), events)))
        .collect();
    for entry in &mut history {
        entry.source_iu_ids = entry
            .source_refs
            .iter()
            .filter_map(|r| {
                let (run_id, seq) = r.strip_prefix("journal://")?.rsplit_once('/')?;
                let events = by_run.get(run_id)?;
                let index = events
                    .binary_search_by_key(&seq.parse::<u64>().ok()?, |f| f.seq)
                    .ok()?;
                match &events[index].event {
                    Some(Event::IuRecorded(iu))
                        if iu.payload_text == entry.content && !iu.id.is_empty() =>
                    {
                        Some(iu.id.clone())
                    }
                    _ => None,
                }
            })
            .collect();
    }
    history
}

fn is_human(source: &Option<mcw::ActorRef>) -> bool {
    source
        .as_ref()
        .is_some_and(|a| a.kind == mcw::actor_ref::ActorKind::Human as i32)
}

/// Project a session's runs (each run's full event stream, in session order)
/// into the external-boundary transcript.
pub fn project(runs: &[Vec<wire::RunEvent>]) -> BoundaryProjection {
    let mut p = BoundaryProjection {
        blinding_profile: BLINDING_PROFILE,
        ..Default::default()
    };

    for events in runs {
        p.internal.runs += 1;
        let run_id = events
            .iter()
            .find(|e| !e.run_id.is_empty())
            .map(|e| e.run_id.clone())
            .unwrap_or_default();
        // Attempt-group identity: from the manifest when present; legacy
        // journals (pre-P0.1) fall back to the run id, i.e. no cross-run
        // dedup — the conservative reading.
        let group = events
            .iter()
            .find_map(|e| match &e.event {
                Some(Event::RunStarted(m)) if !m.attempt_group_id.is_empty() => {
                    Some(m.attempt_group_id.clone())
                }
                _ => None,
            })
            .unwrap_or_else(|| run_id.clone());
        let kind = events
            .iter()
            .find_map(|e| match &e.event {
                Some(Event::RunStarted(m)) => wire::RunKind::try_from(m.run_kind).ok(),
                _ => None,
            })
            .unwrap_or(wire::RunKind::Unspecified);
        let mut run_succeeded = false;
        let mut had_retry_feedback = kind == wire::RunKind::AutomaticRetry;
        // Candidate turns from this run, applied after we know run status.
        let mut human_candidates: Vec<BoundaryTurn> = Vec::new();
        let mut response_candidate: Option<BoundaryTurn> = None;
        // P0.2: explicit journaled boundary events — when present they ARE
        // the transcript, and reconstruction is skipped for this run.
        let mut explicit_turns: Vec<BoundaryTurn> = Vec::new();

        for frame in events {
            match &frame.event {
                Some(Event::RunStarted(man)) => {
                    if p.session_id.is_empty() {
                        p.session_id = man.session_id.clone();
                    }
                }
                Some(Event::RunFinished(fin)) => {
                    run_succeeded = fin.status == wire::RunStatus::Succeeded as i32;
                }
                Some(Event::IuRecorded(iu)) => {
                    let role = iu.attributes.get("role").map(String::as_str);
                    if iu.kind == mcw::IuKind::Goal as i32 && is_human(&iu.source) {
                        human_candidates.push(BoundaryTurn {
                            actor: BoundaryActor::Human,
                            attempt_group_id: group.clone(),
                            role: BoundaryRole::Prompt,
                            content: iu.payload_text.clone(),
                            at: iu.created_at,
                            refs: vec![format!("journal://{}/{}", frame.run_id, frame.seq)],
                            visibility: Visibility::Visible,
                        });
                    } else if iu.kind == mcw::IuKind::Correction as i32 {
                        if is_human(&iu.source) {
                            // A correction the HUMAN externalized.
                            human_candidates.push(BoundaryTurn {
                                actor: BoundaryActor::Human,
                                attempt_group_id: group.clone(),
                                role: BoundaryRole::Correction,
                                content: iu.payload_text.clone(),
                                at: iu.created_at,
                                refs: vec![format!("journal://{}/{}", frame.run_id, frame.seq)],
                                visibility: Visibility::Visible,
                            });
                        } else {
                            // Automatic retry feedback (judge critique carried
                            // by the harness): INTERNAL, never a boundary turn.
                            had_retry_feedback = true;
                        }
                    } else if role == Some("response") {
                        response_candidate = Some(BoundaryTurn {
                            actor: BoundaryActor::Ai,
                            attempt_group_id: group.clone(),
                            role: BoundaryRole::Response,
                            content: iu.payload_text.clone(),
                            at: iu.created_at,
                            refs: vec![format!("journal://{}/{}", frame.run_id, frame.seq)],
                            visibility: Visibility::Unknown,
                        });
                    }
                }
                Some(Event::Approval(a)) => {
                    // A human decision at a gate crossed the boundary in both
                    // directions; record the human's contribution.
                    human_candidates.push(BoundaryTurn {
                        actor: BoundaryActor::Human,
                        attempt_group_id: group.clone(),
                        role: BoundaryRole::ApprovalDecision,
                        content: format!(
                            "[approval:{}] {}",
                            wire::ApprovalDecision::try_from(a.decision)
                                .unwrap_or(wire::ApprovalDecision::Unspecified)
                                .as_str_name()
                                .trim_start_matches("APPROVAL_DECISION_")
                                .to_ascii_lowercase(),
                            a.note
                        ),
                        at: a.decided_at,
                        refs: vec![format!("journal://{}/{}", frame.run_id, frame.seq)],
                        visibility: Visibility::Unknown,
                    });
                }
                Some(Event::BoundaryEvent(b)) => {
                    explicit_turns.push(BoundaryTurn {
                        actor: if b.actor == "human" {
                            BoundaryActor::Human
                        } else {
                            BoundaryActor::Ai
                        },
                        attempt_group_id: if b.attempt_group_id.is_empty() {
                            group.clone()
                        } else {
                            b.attempt_group_id.clone()
                        },
                        role: match b.role.as_str() {
                            "prompt" => BoundaryRole::Prompt,
                            "correction" => BoundaryRole::Correction,
                            "approval_question" => BoundaryRole::ApprovalQuestion,
                            "approval_decision" => BoundaryRole::ApprovalDecision,
                            "verified_response" => BoundaryRole::VerifiedResponse,
                            "response" => BoundaryRole::Response,
                            _ => BoundaryRole::Unknown,
                        },
                        content: b.content.clone(),
                        at: frame.at,
                        refs: vec![if b.source_ref.is_empty() {
                            format!("journal://{}/{}", frame.run_id, frame.seq)
                        } else {
                            b.source_ref.clone()
                        }],
                        visibility: if (b.visibility == "delivered"
                            || (b.visibility == "visible"
                                && !matches!(b.role.as_str(), "response" | "verified_response")))
                            && matches!(b.actor.as_str(), "human" | "ai")
                            && matches!(
                                b.role.as_str(),
                                "prompt"
                                    | "correction"
                                    | "approval_question"
                                    | "approval_decision"
                                    | "verified_response"
                                    | "response"
                            ) {
                            Visibility::Visible
                        } else {
                            Visibility::Unknown
                        },
                    });
                }
                Some(Event::FailureRaised(_)) => p.internal.failure_signals += 1,
                Some(Event::RepairExecuted(_)) => p.internal.repair_actions += 1,
                _ => {}
            }
        }
        let _ = run_id;
        if had_retry_feedback {
            p.internal.retry_runs += 1;
        }

        if !explicit_turns.is_empty() {
            // Explicit path: the journal already says what crossed. Dedup is
            // still scoped to the attempt group (retries re-emit the prompt).
            for cand in explicit_turns {
                if cand.actor == BoundaryActor::Ai
                    && matches!(
                        cand.role,
                        BoundaryRole::Response | BoundaryRole::VerifiedResponse
                    )
                    && let Some(existing) = p.turns.iter_mut().find(|t| {
                        t.actor == cand.actor
                            && t.role == cand.role
                            && t.attempt_group_id == cand.attempt_group_id
                            && t.refs == cand.refs
                            && t.content == cand.content
                    })
                {
                    // A delivery receipt upgrades this released candidate, not a second turn.
                    if cand.visibility == Visibility::Visible {
                        existing.visibility = Visibility::Visible;
                        existing.at = cand.at;
                    }
                    continue;
                }
                if cand.actor == BoundaryActor::Human
                    && matches!(cand.role, BoundaryRole::Prompt | BoundaryRole::Correction)
                    && let Some(existing) = p.turns.iter_mut().find(|t| {
                        t.actor == BoundaryActor::Human
                            && t.role == cand.role
                            && t.content == cand.content
                            && t.attempt_group_id == cand.attempt_group_id
                    })
                {
                    existing.refs.extend(cand.refs);
                } else {
                    p.turns.push(cand);
                }
            }
            if !events.iter().any(|e| matches!(&e.event, Some(Event::BoundaryEvent(b)) if b.role == "verified_response" && b.visibility == "delivered")) {
                p.internal.runs_without_verified_response += 1;
            }
            continue;
        }
        // Dedup: the same human content re-entering across automatic attempts
        // stays ONE boundary turn — later occurrences append refs only.
        for cand in human_candidates {
            if let Some(existing) = p.turns.iter_mut().find(|t| {
                t.actor == BoundaryActor::Human
                    && t.role == cand.role
                    && t.content == cand.content
                    && t.attempt_group_id == cand.attempt_group_id
            }) {
                existing.refs.extend(cand.refs);
            } else {
                p.turns.push(cand);
            }
        }
        // Legacy output has no delivery receipt. Preserve it with unknown visibility;
        // it cannot establish an exchange or enter continuation context.
        p.internal.runs_without_verified_response += 1;
        if let (true, Some(resp)) = (run_succeeded, response_candidate) {
            p.turns.push(resp);
        }
    }

    // Exchanges: canonical ADJACENT pairs, one turn from each party — in
    // either direction (Human→AI prompt/response, AI→Human question/decision).
    let mut pending: Option<usize> = None;
    for (idx, turn) in p.turns.iter().enumerate() {
        if turn.visibility != Visibility::Visible {
            pending = None;
            continue;
        }
        match pending {
            Some(prev) if p.turns[prev].actor != turn.actor => {
                let (h, a) = if p.turns[prev].actor == BoundaryActor::Human {
                    (prev, idx)
                } else {
                    (idx, prev)
                };
                p.exchanges.push(Exchange {
                    human_turn: h,
                    ai_turn: a,
                    initiated_by: p.turns[prev].actor,
                });
                pending = None;
            }
            _ => pending = Some(idx),
        }
    }

    // Complete five-exchange windows ONLY.
    let full = p.exchanges.len() / 5;
    for w in 0..full {
        p.complete_windows.push((w * 5, w * 5 + 4));
    }
    p.trailing_exchanges = p.exchanges.len() % 5;

    // External repair episodes: opened by a human Correction boundary turn;
    // closed at the first later completed exchange whose human turn is not
    // itself another correction (v1 closure proxy — the rater confirms).
    for (idx, turn) in p.turns.iter().enumerate() {
        if turn.visibility == Visibility::Visible
            && turn.actor == BoundaryActor::Human
            && turn.role == BoundaryRole::Correction
        {
            // Closure requires evidence of PROCEEDING: a later completed
            // exchange whose human turn is not itself a correction. A
            // session ending at/after the correction leaves the episode
            // OPEN (right-censored) — absence of another correction is not
            // closure (P0.2).
            let closed = p.exchanges.iter().position(|ex| {
                ex.human_turn > idx && p.turns[ex.human_turn].role != BoundaryRole::Correction
            });
            p.repair_episodes.push(RepairEpisode {
                initiating_turn: idx,
                closed_at_exchange: closed,
            });
        }
    }

    p
}

/// Canonical R_ev: distinct repair episodes per 10 completed exchanges,
/// computed ONLY from confirmed external episodes (never internal retries).
/// `None` when there are no exchanges — a rate over nothing is not 0.
pub fn r_ev(confirmed_episodes: usize, exchanges: usize) -> Option<f64> {
    if exchanges == 0 {
        return None;
    }
    Some(confirmed_episodes as f64 / (exchanges as f64 / 10.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repair_rate_distinguishes_missing_exchanges_from_no_repairs() {
        assert_eq!(r_ev(0, 0), None);
        assert_eq!(r_ev(0, 1), Some(0.0));
    }

    fn ev(run: &str, seq: u64, event: Event) -> wire::RunEvent {
        wire::RunEvent {
            run_id: run.to_owned(),
            seq,
            at: None,
            event: Some(event),
        }
    }

    fn manifest(run: &str) -> Event {
        manifest_in_group(run, run)
    }

    fn manifest_in_group(run: &str, group: &str) -> Event {
        Event::RunStarted(wire::RunManifest {
            run_id: run.to_owned(),
            session_id: "ses_T".to_owned(),
            graph_id: "graffy.test".to_owned(),
            graph_name: "SECRET-ARM-B-frontier".to_owned(), // must never leak
            attempt_group_id: group.to_owned(),
            ..Default::default()
        })
    }

    fn human_goal(text: &str) -> Event {
        Event::BoundaryEvent(wire::BoundaryEventRecord {
            actor: "human".into(),
            role: "prompt".into(),
            content: text.into(),
            visibility: "visible".into(),
            ..Default::default()
        })
    }

    fn graph_correction(text: &str) -> Event {
        Event::IuRecorded(mcw::InformationUnit {
            kind: mcw::IuKind::Correction as i32,
            payload_text: text.to_owned(),
            source: Some(mcw::ActorRef {
                kind: mcw::actor_ref::ActorKind::Graph as i32,
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn human_correction(text: &str) -> Event {
        Event::BoundaryEvent(wire::BoundaryEventRecord {
            actor: "human".into(),
            role: "correction".into(),
            content: text.into(),
            visibility: "visible".into(),
            ..Default::default()
        })
    }

    fn response(text: &str) -> Event {
        Event::BoundaryEvent(wire::BoundaryEventRecord {
            actor: "ai".into(),
            role: "verified_response".into(),
            content: text.into(),
            visibility: "delivered".into(),
            ..Default::default()
        })
    }

    fn finished(ok: bool) -> Event {
        Event::RunFinished(wire::RunFinished {
            status: if ok {
                wire::RunStatus::Succeeded as i32
            } else {
                wire::RunStatus::Failed as i32
            },
            ..Default::default()
        })
    }

    /// One exchange: prompt in, verified response out.
    fn ok_run(run: &str, prompt: &str, resp: &str) -> Vec<wire::RunEvent> {
        vec![
            ev(run, 1, manifest(run)),
            ev(run, 2, human_goal(prompt)),
            ev(run, 3, response(resp)),
            ev(run, 4, finished(true)),
        ]
    }

    #[test]
    fn retry_attempts_collapse_to_one_exchange() {
        // Attempt 1: fails (no verified response). Attempt 2: same prompt +
        // automatic feedback, succeeds. Canonically: ONE human turn (deduped,
        // refs from both attempts), ONE AI turn, ONE exchange.
        let attempt1 = vec![
            ev("r1", 1, manifest_in_group("r1", "g1")),
            ev("r1", 2, human_goal("same prompt")),
            ev("r1", 3, finished(false)),
        ];
        let attempt2 = vec![
            ev("r2", 1, manifest_in_group("r2", "g1")),
            ev("r2", 2, graph_correction("judge critique — internal")),
            ev("r2", 3, human_goal("same prompt")),
            ev("r2", 4, response("verified answer")),
            ev("r2", 5, finished(true)),
        ];
        let p = project(&[attempt1, attempt2]);
        let humans = p
            .turns
            .iter()
            .filter(|t| t.actor == BoundaryActor::Human)
            .count();
        assert_eq!(humans, 1, "duplicate prompt collapses to one human turn");
        assert_eq!(
            p.turns
                .iter()
                .find(|t| t.actor == BoundaryActor::Human)
                .unwrap()
                .refs
                .len(),
            2,
            "dedup keeps provenance from both attempts"
        );
        assert_eq!(p.exchanges.len(), 1, "one completed exchange, not two");
        assert_eq!(p.internal.retry_runs, 1, "retry stays internal telemetry");
        assert_eq!(p.internal.runs_without_verified_response, 1);
        assert!(
            p.repair_episodes.is_empty(),
            "automatic retry is NOT an external repair episode"
        );
    }

    #[test]
    fn same_text_in_two_real_exchanges_stays_two_turns() {
        // P0.1 regression: dedup may collapse duplicates only WITHIN one
        // automatic attempt group. Two REAL exchanges that happen to use
        // identical text are two distinct human turns.
        let p = project(&[
            ok_run("r1", "what time is it?", "noon"),
            ok_run("r2", "what time is it?", "still noon"),
        ]);
        let humans = p
            .turns
            .iter()
            .filter(|t| t.actor == BoundaryActor::Human)
            .count();
        assert_eq!(humans, 2, "distinct exchanges must not be merged");
        assert_eq!(p.exchanges.len(), 2);
    }

    #[test]
    fn windows_require_five_complete_exchanges() {
        let mut runs = Vec::new();
        for i in 0..6 {
            runs.push(ok_run(&format!("r{i}"), &format!("q{i}"), &format!("a{i}")));
        }
        let p = project(&runs);
        assert_eq!(p.exchanges.len(), 6);
        assert_eq!(p.complete_windows, vec![(0, 4)], "only the full window");
        assert_eq!(
            p.trailing_exchanges, 1,
            "trailing exchange reported, not scored"
        );
    }

    #[test]
    fn failed_runs_are_not_exchanges() {
        let failed = vec![
            ev("rf", 1, manifest("rf")),
            ev("rf", 2, human_goal("q")),
            ev("rf", 3, finished(false)),
        ];
        let p = project(&[failed]);
        assert_eq!(p.exchanges.len(), 0);
        assert_eq!(p.internal.runs_without_verified_response, 1);
    }

    #[test]
    fn human_corrections_open_external_episodes_and_graph_ones_do_not() {
        let correction_run = vec![
            ev("rc", 1, manifest("rc")),
            ev("rc", 2, human_correction("no — I meant the OTHER config")),
            ev("rc", 3, response("fixed answer")),
            ev("rc", 4, finished(true)),
        ];
        let follow_up = ok_run("rn", "next question", "next answer");
        let p = project(&[
            ok_run("r0", "first question", "first answer"),
            correction_run,
            follow_up,
        ]);
        assert_eq!(p.repair_episodes.len(), 1, "one external episode");
        assert!(p.repair_episodes[0].closed_at_exchange.is_some());
        assert_eq!(r_ev(1, p.exchanges.len()), Some(1.0 / 0.3));
    }

    #[test]
    fn order_runs_uses_timestamps_never_input_order() {
        fn stamped(run: &str, secs: i64) -> Vec<wire::RunEvent> {
            vec![ev(
                run,
                1,
                Event::RunStarted(wire::RunManifest {
                    run_id: run.to_owned(),
                    session_id: "ses_T".to_owned(),
                    started_at: Some(prost_types::Timestamp {
                        seconds: secs,
                        nanos: 0,
                    }),
                    ..Default::default()
                }),
            )]
        }
        // Handed over in reverse (as a hostile filename sort would produce).
        let mut runs = vec![
            stamped("z-late", 300),
            stamped("a-mid", 200),
            stamped("m-early", 100),
        ];
        order_runs(&mut runs);
        let ids: Vec<&str> = runs.iter().map(|r| r[0].run_id.as_str()).collect();
        assert_eq!(ids, vec!["m-early", "a-mid", "z-late"]);
        // Deterministic tie-break by run id, never input position.
        let mut tied = vec![stamped("bbb", 500), stamped("aaa", 500)];
        order_runs(&mut tied);
        assert_eq!(tied[0][0].run_id, "aaa");
    }

    #[test]
    fn five_dependent_exchanges_project_and_hydrate() {
        let mut runs = Vec::new();
        for i in 0..5 {
            runs.push(ok_run(&format!("r{i}"), &format!("q{i}"), &format!("a{i}")));
        }
        let p = project(&runs);
        assert_eq!(p.exchanges.len(), 5);
        assert_eq!(p.complete_windows, vec![(0, 4)]);
        assert_eq!(p.internal.retry_runs, 0);
        let hydration = hydration_from(&p);
        assert_eq!(hydration.len(), 10, "5 prompts + 5 responses, in order");
        assert_eq!(
            (hydration[0].actor, hydration[0].content.as_str()),
            ("human", "q0")
        );
        assert_eq!(
            (hydration[1].actor, hydration[1].content.as_str()),
            ("ai", "a0")
        );
    }

    #[test]
    fn episode_at_session_end_is_right_censored_not_closed() {
        // P0.2 regression: closure requires evidence of PROCEEDING (a later
        // completed non-correction exchange). A correction at session end has
        // no such evidence — the episode stays open/right-censored. Absence
        // of another correction is not closure.
        let correction_run = vec![
            ev("rc", 1, manifest("rc")),
            ev("rc", 2, human_correction("no — the OTHER config")),
            ev("rc", 3, response("fixed")),
            ev("rc", 4, finished(true)),
        ];
        let p = project(&[ok_run("r0", "q0", "a0"), correction_run]);
        assert_eq!(p.repair_episodes.len(), 1);
        assert_eq!(
            p.repair_episodes[0].closed_at_exchange, None,
            "session ends at the correction exchange — right-censored, not closed"
        );
    }

    fn explicit_event(
        run: &str,
        seq: u64,
        actor: &str,
        role: &str,
        content: &str,
        group: &str,
    ) -> wire::RunEvent {
        ev(
            run,
            seq,
            Event::BoundaryEvent(wire::BoundaryEventRecord {
                actor: actor.to_owned(),
                role: role.to_owned(),
                content: content.to_owned(),
                visibility: if role == "verified_response" {
                    "delivered"
                } else {
                    "visible"
                }
                .to_owned(),
                attempt_group_id: group.to_owned(),
                source_ref: format!("journal://{run}/{seq}"),
            }),
        )
    }

    #[test]
    fn explicit_boundary_events_are_preferred_and_pair_both_directions() {
        // A run whose journal carries explicit events: prompt, AI approval
        // question, human decision, verified response. Reconstruction must
        // NOT run (the goal IU below would otherwise duplicate the prompt),
        // and pairing must produce BOTH a Human→AI and an AI→Human exchange.
        let run = vec![
            ev("rx", 1, manifest_in_group("rx", "g1")),
            ev("rx", 2, human_goal("deploy the fix")),
            explicit_event("rx", 3, "human", "prompt", "deploy the fix", "g1"),
            explicit_event("rx", 4, "ai", "approval_question", "Deploy to prod?", "g1"),
            explicit_event("rx", 5, "human", "approval_decision", "[approved]", "g1"),
            explicit_event("rx", 6, "ai", "verified_response", "deployed", "g1"),
            ev("rx", 7, finished(true)),
        ];
        let p = project(&[run]);
        assert_eq!(
            p.turns.len(),
            4,
            "explicit transcript, no reconstruction duplicates"
        );
        // Canonical adjacent non-overlapping pairs: (prompt↔question) and
        // (decision↔response) — both Human-initiated in this sequence.
        assert_eq!(p.exchanges.len(), 2);
        assert_eq!(p.exchanges[0].initiated_by, BoundaryActor::Human);
        assert_eq!(
            p.turns[p.exchanges[0].ai_turn].role,
            BoundaryRole::ApprovalQuestion,
            "the AI question pairs as the response slot of exchange 1"
        );
        // A session OPENING with an AI clarification is an AI→Human exchange.
        let ai_first = vec![
            ev("ry", 1, manifest_in_group("ry", "g2")),
            explicit_event("ry", 2, "ai", "approval_question", "Which env?", "g2"),
            explicit_event(
                "ry",
                3,
                "human",
                "approval_decision",
                "[edited] staging",
                "g2",
            ),
            ev("ry", 4, finished(true)),
        ];
        let p2 = project(&[ai_first]);
        assert_eq!(p2.exchanges.len(), 1);
        assert_eq!(
            p2.exchanges[0].initiated_by,
            BoundaryActor::Ai,
            "AI question → human decision is an AI-initiated exchange"
        );
        assert!(
            p.turns
                .iter()
                .all(|t| !t.refs.is_empty() && t.refs[0].starts_with("journal://")),
            "every explicit turn carries its source reference"
        );
    }

    #[test]
    fn projection_is_condition_blind_by_construction() {
        let p = project(&[ok_run("r1", "question", "answer")]);
        let dump = format!("{p:?}");
        assert!(
            !dump.contains("SECRET-ARM-B-frontier"),
            "graph/spec names must not leak into the projection"
        );
        assert!(!dump.to_lowercase().contains("provider"));
        assert_eq!(p.blinding_profile, BLINDING_PROFILE);
    }
}
