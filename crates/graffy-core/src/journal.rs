//! Append-only run journal (ADR-0003) — Phase 1 milestone M1.
//!
//! On disk: length-delimited `graffy.journal.v1.RunEvent` protobuf frames.
//! A journal file is a self-contained, portable record of everything a run
//! did: node transitions, model + routing calls, budgets, approvals, and the
//! full MCW stream (IUs, failure signals, repairs, H/R/D/M, evidence).
//!
//! Writers assign a strictly increasing `seq` per run and flush every frame —
//! a crash loses at most the frame being written. An optional **tap** mirrors
//! every committed frame to an in-process channel; that tap is how the M3 TUI
//! renders runs live without a second source of truth (the journal stays
//! canonical — the tap receives exactly what was written).
//!
//! Readers replay by folding the stream; `summarize` is the reference fold.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use graffy_proto::prost::Message;

use crate::error::JournalError;

pub use graffy_proto::journal::v1 as wire;
use graffy_proto::journal::v1::run_event::Event;

/// Mirrors committed frames to a live consumer (e.g. the TUI).
pub type EventTap = tokio::sync::mpsc::UnboundedSender<wire::RunEvent>;

/// Appends length-delimited `RunEvent` frames to a journal file.
pub struct JournalWriter {
    out: BufWriter<File>,
    path: PathBuf,
    run_id: String,
    seq: u64,
    tap: Option<EventTap>,
}

impl JournalWriter {
    /// Exclusively create a new journal; an existing path is never overwritten.
    pub fn create(path: &Path, run_id: &str) -> Result<Self, JournalError> {
        Self::create_with_tap(path, run_id, None)
    }

    /// Create a journal that also mirrors every committed frame to `tap`.
    pub fn create_with_tap(
        path: &Path,
        run_id: &str,
        tap: Option<EventTap>,
    ) -> Result<Self, JournalError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create_new(true).write(true).open(path)?;
        Ok(Self {
            out: BufWriter::new(file),
            path: path.to_path_buf(),
            run_id: run_id.to_owned(),
            seq: 0,
            tap,
        })
    }

    /// The released response of a successful run that has no output receipt
    /// yet, with the sequence number of the journal's last frame.
    fn undelivered(
        path: &Path,
        run_id: &str,
    ) -> Result<Option<(wire::BoundaryEventRecord, u64)>, JournalError> {
        let events = JournalReader::read_all(path)?;
        let invalid = || {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "response delivery requires a successful matching journal",
            )
        };
        if events.iter().any(|e| e.run_id != run_id)
            || events.iter().rev().find_map(|e| match &e.event {
                Some(Event::RunFinished(f)) => Some(f.status),
                _ => None,
            }) != Some(wire::RunStatus::Succeeded as i32)
        {
            return Err(invalid().into());
        }
        let released = events
            .iter()
            .find_map(|e| match &e.event {
                Some(Event::BoundaryEvent(b)) if b.actor == "ai" && b.visibility == "released" => {
                    Some(b.clone())
                }
                _ => None,
            })
            .ok_or_else(invalid)?;
        if events.iter().any(|e| {
            matches!(&e.event, Some(Event::BoundaryEvent(b))
            if b.visibility == "delivered" && b.source_ref == released.source_ref)
        }) {
            return Ok(None);
        }
        Ok(Some((released, events.last().map_or(0, |e| e.seq))))
    }

    /// The honest label and content of a released response not yet shown to
    /// the human. `None` once a receipt exists. Frontends that render rather
    /// than write (the TUI) show this, then call [`Self::confirm_delivery`].
    pub fn undelivered_response(
        path: &Path,
        run_id: &str,
    ) -> Result<Option<(&'static str, String)>, JournalError> {
        Ok(Self::undelivered(path, run_id)?.map(|(released, _)| {
            let label = if released.role == "verified_response" {
                "reviewed response"
            } else {
                "response (not model-reviewed)"
            };
            (label, released.content)
        }))
    }

    /// Append the output receipt. Call only after the released answer has
    /// actually been shown. A single frontend owns delivery for each run.
    pub fn confirm_delivery(path: &Path, run_id: &str) -> Result<(), JournalError> {
        let Some((mut released, seq)) = Self::undelivered(path, run_id)? else {
            return Ok(());
        };
        released.visibility = "delivered".into();
        let mut writer = Self {
            out: BufWriter::new(OpenOptions::new().append(true).open(path)?),
            path: path.to_path_buf(),
            run_id: run_id.to_owned(),
            seq,
            tap: None,
        };
        writer.append(Event::BoundaryEvent(released))?;
        Ok(())
    }

    /// Append an output receipt only after the frontend successfully writes and
    /// flushes the released answer. A single frontend owns delivery for each run.
    pub fn deliver_response<W: std::io::Write>(
        path: &Path,
        run_id: &str,
        output: &mut W,
    ) -> Result<(), JournalError> {
        let Some((label, content)) = Self::undelivered_response(path, run_id)? else {
            return Ok(());
        };
        writeln!(
            output,
            "\n================ {label} ================\n{content}"
        )?;
        output.flush()?;
        Self::confirm_delivery(path, run_id)
    }

    /// Append one event; returns the assigned sequence number.
    pub fn append(&mut self, event: Event) -> Result<u64, JournalError> {
        self.seq += 1;
        let frame = wire::RunEvent {
            run_id: self.run_id.clone(),
            seq: self.seq,
            at: Some(crate::exec::now_ts()),
            event: Some(event),
        };
        let bytes = frame.encode_length_delimited_to_vec();
        self.out.write_all(&bytes)?;
        self.out.flush()?;
        if let Some(tap) = &self.tap {
            // A closed tap must never fail the run — the journal is canonical.
            let _ = tap.send(frame);
        }
        Ok(self.seq)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }
}

/// Stable, lowercase kind name for an event frame (CLI listings, the
/// store's queryable mirror, and anything else that needs a discriminator).
pub fn event_kind(frame: &wire::RunEvent) -> &'static str {
    match &frame.event {
        Some(Event::RunStarted(_)) => "run_started",
        Some(Event::NodeTransition(_)) => "node_transition",
        Some(Event::ModelCall(_)) => "model_call",
        Some(Event::ToolCall(_)) => "tool_call",
        Some(Event::RoutingDecision(_)) => "routing_decision",
        Some(Event::Approval(_)) => "approval",
        Some(Event::Budget(_)) => "budget",
        Some(Event::RunFinished(_)) => "run_finished",
        Some(Event::IuRecorded(_)) => "iu_recorded",
        Some(Event::FailureRaised(_)) => "failure_raised",
        Some(Event::RepairExecuted(_)) => "repair_executed",
        Some(Event::HrdmSampled(_)) => "hrdm_sampled",
        Some(Event::EvidenceRecorded(_)) => "evidence_recorded",
        Some(Event::McwSnapshot(_)) => "mcw_snapshot",
        Some(Event::BoundaryEvent(_)) => "boundary_event",
        Some(Event::Segmentation(_)) => "segmentation",
        Some(Event::GraphRouting(_)) => "graph_routing",
        Some(Event::LessonConfirmed(_)) => "lesson_confirmed",
        Some(Event::RouteLessonConfirmed(_)) => "route_lesson_confirmed",
        Some(Event::ConversationCompaction(_)) => "conversation_compaction",
        None => "empty",
    }
}

/// Reads a journal back into memory.
pub struct JournalReader;

impl JournalReader {
    /// Decode frames, rejecting broken sequence or run identity rather than silently hydrating partial history.
    pub fn read_all(path: &Path) -> Result<Vec<wire::RunEvent>, JournalError> {
        let data = std::fs::read(path)?;
        let mut cursor = data.as_slice();
        let mut events: Vec<wire::RunEvent> = Vec::new();
        while !cursor.is_empty() {
            let frame = wire::RunEvent::decode_length_delimited(&mut cursor)?;
            let expected = events.last().map_or(1, |e| e.seq + 1);
            if frame.seq != expected
                || frame.run_id.is_empty()
                || events.first().is_some_and(|e| e.run_id != frame.run_id)
                || matches!(&frame.event, Some(Event::RunStarted(m)) if m.run_id != frame.run_id)
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "journal sequence or run identity is inconsistent",
                )
                .into());
            }
            events.push(frame);
        }
        Ok(events)
    }
}

/// The reference fold over a journal stream.
#[derive(Debug, Default)]
pub struct RunSummary {
    pub run_id: String,
    pub graph_name: String,
    pub event_count: usize,
    pub status: Option<wire::RunStatus>,
    pub stopped_on_repeated_review: bool,
    /// Final observed state per node id.
    pub node_states: BTreeMap<String, wire::NodeState>,
    pub iu_count: usize,
    pub evidence_count: usize,
    pub failure_signal_count: usize,
    pub repair_count: usize,
    pub model_calls: usize,
    pub routing_decisions: usize,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_usd: f64,
}

/// Journals use zero when a provider supplies no price. Only a positive
/// recorded amount can be displayed as a monetary value.
pub fn format_recorded_usd(usd: f64) -> String {
    if !usd.is_finite() || usd <= 0.0 {
        "unavailable".to_owned()
    } else if usd < 0.0001 {
        "<$0.0001".to_owned()
    } else {
        format!("${usd:.4}")
    }
}

/// Fold a journal stream into a [`RunSummary`].
pub fn summarize(events: &[wire::RunEvent]) -> RunSummary {
    let mut s = RunSummary {
        event_count: events.len(),
        ..Default::default()
    };
    for frame in events {
        if s.run_id.is_empty() {
            s.run_id = frame.run_id.clone();
        }
        match &frame.event {
            Some(Event::RunStarted(m)) => s.graph_name = m.graph_name.clone(),
            Some(Event::NodeTransition(t)) => {
                s.node_states
                    .insert(t.node_id.clone(), t.to.try_into().unwrap_or_default());
            }
            Some(Event::ModelCall(c)) => {
                s.model_calls += 1;
                s.total_input_tokens += c.input_tokens;
                s.total_output_tokens += c.output_tokens;
                s.total_usd += c.cost_usd;
            }
            Some(Event::RoutingDecision(_)) => s.routing_decisions += 1,
            Some(Event::IuRecorded(_)) => s.iu_count += 1,
            Some(Event::EvidenceRecorded(_)) => s.evidence_count += 1,
            Some(Event::FailureRaised(_)) => s.failure_signal_count += 1,
            Some(Event::RepairExecuted(_)) => s.repair_count += 1,
            Some(Event::RunFinished(f)) => {
                s.status = Some(f.status.try_into().unwrap_or_default());
                s.stopped_on_repeated_review = f.stopped_on_repeated_review;
            }
            _ => {}
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_cost_distinguishes_missing_prices_and_small_charges() {
        for missing in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(format_recorded_usd(missing), "unavailable");
        }
        assert_eq!(format_recorded_usd(0.00001), "<$0.0001");
        assert_eq!(format_recorded_usd(0.0001), "$0.0001");
        assert_eq!(format_recorded_usd(1.25), "$1.2500");
    }

    fn temp_journal_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "graffy-journal-test-{tag}-{}",
            ulid::Ulid::generate()
        ))
    }

    #[test]
    fn frames_roundtrip_in_order() {
        let path = temp_journal_path("roundtrip");
        let mut w = JournalWriter::create(&path, "run_TEST").unwrap();
        w.append(Event::RunStarted(wire::RunManifest {
            run_id: "run_TEST".into(),
            graph_name: "t".into(),
            ..Default::default()
        }))
        .unwrap();
        w.append(Event::NodeTransition(wire::NodeTransition {
            node_id: "a".into(),
            from: wire::NodeState::Queued as i32,
            to: wire::NodeState::Running as i32,
            ..Default::default()
        }))
        .unwrap();
        w.append(Event::RunFinished(wire::RunFinished {
            status: wire::RunStatus::Succeeded as i32,
            ..Default::default()
        }))
        .unwrap();

        let events = JournalReader::read_all(&path).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(
            events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        let summary = summarize(&events);
        assert_eq!(summary.status, Some(wire::RunStatus::Succeeded));
        assert_eq!(
            summary.node_states.get("a"),
            Some(&wire::NodeState::Running)
        );
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn tap_mirrors_exactly_what_was_written() {
        let path = temp_journal_path("tap");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut w = JournalWriter::create_with_tap(&path, "run_TAP", Some(tx)).unwrap();
        w.append(Event::RunStarted(wire::RunManifest {
            run_id: "run_TAP".into(),
            ..Default::default()
        }))
        .unwrap();
        w.append(Event::RunFinished(wire::RunFinished {
            status: wire::RunStatus::Succeeded as i32,
            ..Default::default()
        }))
        .unwrap();
        drop(w);

        let mut tapped = Vec::new();
        while let Ok(frame) = rx.try_recv() {
            tapped.push(frame);
        }
        let written = JournalReader::read_all(&path).unwrap();
        assert_eq!(tapped, written, "tap must mirror the canonical journal");
        std::fs::remove_file(&path).ok();
    }
}
