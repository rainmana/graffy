//! A deterministic, journaled compaction graph. It only sees confirmed
//! boundary contributions, in their original order. No model classifies facts.
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use graffy_core::boundary::{BoundaryRole, HistoryEntry};
use graffy_core::context::{ContextLimit, POLICY_ACTOR, assembled_bytes};
use graffy_core::error::ExecError;
use graffy_core::exec::{
    AutoApprove, Executor, NodeBehavior, NodeCtx, NodeExecutionResult, OfflineEcho, RunInput,
    now_ts, sha256_hex,
};
use graffy_core::id::{EvidenceId, RunId};
use graffy_core::journal::{
    JournalReader,
    wire::{self, run_event::Event},
};
use graffy_core::spec::GraphSpec;
use graffy_proto::mcw::v1 as mcw;

const SPEC: &str = include_str!("../graphs/conversation-compaction.toml");

struct Compactor {
    history: Vec<HistoryEntry>,
    limit: ContextLimit,
}

fn disclosure(legend: String) -> HistoryEntry {
    HistoryEntry {
        actor: POLICY_ACTOR,
        role: BoundaryRole::Unknown,
        content: legend,
        source_refs: Vec::new(),
        source_iu_ids: Vec::new(),
    }
}

impl Compactor {
    fn encode(&self, prompt: &str) -> wire::ConversationCompaction {
        let opening = self.history.iter().position(|e| e.actor == "human");
        let pinned = |i, e: &HistoryEntry| Some(i) == opening || e.is_correction();
        let mut counts = HashMap::<&str, usize>::new();
        let mut order = Vec::new();
        let mut prefixes = HashSet::new();
        for (i, entry) in self.history.iter().enumerate() {
            for line in entry.content.split('\n') {
                if let Some((prefix, _)) = line.split_once(':') {
                    prefixes.insert(prefix);
                }
                if !pinned(i, entry) && !line.is_empty() {
                    let count = counts.entry(line).or_default();
                    if *count == 0 {
                        order.push(line);
                    }
                    *count += 1;
                }
            }
        }
        // An exact reference must never also be literal input. Pick a
        // namespace absent from every input line, including pinned turns.
        let namespace = (0..)
            .map(|i| format!("~{i}"))
            .find(|s| !prefixes.contains(s.as_str()))
            .unwrap();
        let mut legend = format!(
            "[context policy] Repeated IU lines use {namespace}:N. Replace each reference line with the exact text after its matching '=' below. Read each definition as part of the original speaker's message. Turns stay in order."
        );
        write!(
            legend,
            " Limit: {} bytes ({}).",
            self.limit.max_bytes,
            self.limit.describe()
        )
        .unwrap();
        for (i, _) in self
            .history
            .iter()
            .enumerate()
            .filter(|(_, e)| e.is_correction())
        {
            write!(legend, " Turn {} is a human correction.", i + 1).unwrap();
        }
        let mut keys = HashMap::new();
        for line in order {
            let key = format!("{namespace}:{}", keys.len() + 1);
            // Pay for the definition (newline, key, '=', original line)
            // only if all of its substitutions save more than that.
            if line
                .len()
                .saturating_sub(key.len())
                .saturating_mul(counts[line])
                > line.len() + key.len() + 2
            {
                write!(legend, "\n{key}={line}").expect("format into String");
                keys.insert(line, key);
            }
        }
        // Decode the actual model-facing legend, independently of the encoder's map.
        let dictionary: HashMap<_, _> = legend
            .split('\n')
            .skip(1)
            .filter_map(|s| s.split_once('='))
            .collect();
        let mut units = Vec::with_capacity(self.history.len());
        let mut preserved = true;
        for (i, original) in self.history.iter().enumerate() {
            let content = if pinned(i, original) {
                original.content.clone()
            } else {
                original
                    .content
                    .split('\n')
                    .map(|line| keys.get(line).map_or(line, String::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            preserved &= content
                .split('\n')
                .map(|line| dictionary.get(line).copied().unwrap_or(line))
                .eq(original.content.split('\n'));
            units.push(wire::CompactionUnit {
                source_refs: original.source_refs.clone(),
                source_iu_ids: original.source_iu_ids.clone(),
                actor: original.actor.into(),
                correction: original.is_correction(),
                original_sha256: sha256_hex(original.content.as_bytes()),
                rendered_text: content,
            });
        }
        let rendered_bytes = assembled_bytes(
            prompt,
            std::iter::once((POLICY_ACTOR, legend.as_str())).chain(
                units
                    .iter()
                    .map(|u| (u.actor.as_str(), u.rendered_text.as_str())),
            ),
        );
        if !preserved || rendered_bytes > self.limit.max_bytes {
            // On refusal only the measurements and source receipts are needed.
            for unit in &mut units {
                unit.rendered_text.clear();
            }
            legend.clear();
        }
        wire::ConversationCompaction {
            units,
            legend,
            original_bytes: assembled_bytes(
                prompt,
                self.history.iter().map(HistoryEntry::actor_and_content),
            ),
            rendered_bytes,
            limit_bytes: self.limit.max_bytes,
            limit_source: self.limit.describe(),
            preserved,
        }
    }
}

#[async_trait::async_trait]
impl NodeBehavior for Compactor {
    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let receipt = self.encode(ctx.prompt);
        if !receipt.preserved || receipt.rendered_bytes > receipt.limit_bytes {
            let evidence_id = EvidenceId::generate().to_string();
            let detector = mcw::ActorRef {
                id: ctx.node.id.clone(),
                kind: mcw::actor_ref::ActorKind::AgentNode as i32,
                display_name: "Verbatim IU preservation check".into(),
            };
            let uri = format!("graffy://run/{}/conversation_compaction", ctx.run_id);
            ctx.records
                .push(Event::EvidenceRecorded(mcw::EvidenceArtifact {
                    id: evidence_id.clone(),
                    kind: mcw::EvidenceKind::Document as i32,
                    producer: Some(detector.clone()),
                    user_visible: ctx.evidence_visible,
                    uri,
                    run_id: ctx.run_id.to_owned(),
                    collected_at: Some(now_ts()),
                    content_hash: sha256_hex(&graffy_proto::prost::Message::encode_to_vec(
                        &receipt,
                    )),
                    level: mcw::SupportLevel::Observational as i32,
                    summary: "Compaction measurements and original boundary receipts".into(),
                }));
            ctx.records.push(Event::FailureRaised(mcw::FailureSignal {
                id: EvidenceId::generate().to_string(),
                mode: mcw::FailureMode::Overcompression as i32,
                detected_at: Some(now_ts()),
                detector: Some(detector),
                session_id: ctx.session_id.to_owned(),
                run_id: ctx.run_id.to_owned(),
                early_signal:
                    "Stopped before dispatch: could not verify exact preservation within the limit."
                        .into(),
                implicated_iu_ids: receipt
                    .units
                    .iter()
                    .flat_map(|u| u.source_iu_ids.iter().cloned())
                    .collect(),
                evidence_ids: vec![evidence_id],
                ..Default::default()
            }));
        }
        ctx.records.push(Event::ConversationCompaction(receipt));
        Ok(NodeExecutionResult::Continue(Default::default()))
    }
}

pub(super) async fn run(
    prompt: &str,
    history: Vec<HistoryEntry>,
    limit: ContextLimit,
    session: &str,
    dir: &Path,
) -> Result<(Vec<HistoryEntry>, String, String)> {
    let spec = GraphSpec::from_toml_str(SPEC)?;
    let node = Arc::new(Compactor { history, limit });
    let mut executor = Executor::default();
    executor.registry.register("context.compact", node.clone());
    let path = dir.join(format!("{}-compaction.journal", RunId::generate()));
    let outcome = executor
        .run(
            &spec,
            SPEC,
            RunInput {
                session_id: Some(session.to_owned()),
                prompt: prompt.to_owned(),
                run_kind: wire::RunKind::Compaction as i32,
                ..Default::default()
            },
            &path,
            &OfflineEcho,
            &AutoApprove,
        )
        .await?;
    if dir == super::runs_dir()
        && let Err(error) = super::index_run(&spec, SPEC, &outcome).await
    {
        tracing::warn!(%error, path = %path.display(), "compaction indexing failed; receipt is in the journal");
    }
    let receipt = JournalReader::read_all(&path)?
        .into_iter()
        .find_map(|f| match f.event {
            Some(Event::ConversationCompaction(r)) => Some(r),
            _ => None,
        })
        .with_context(|| format!("missing compaction receipt in {}", path.display()))?;
    let correction_count = receipt.units.iter().filter(|u| u.correction).count();
    let corrections = if correction_count == 1 {
        "1 explicit correction".to_owned()
    } else {
        format!("{correction_count} explicit corrections")
    };
    ensure!(
        outcome.status == wire::RunStatus::Succeeded
            && receipt.preserved
            && receipt.rendered_bytes <= receipt.limit_bytes,
        "context policy: turn not sent. Overcompression: could not preserve all {} visible turns ({corrections}) within {} bytes ({}). Original: {} bytes; candidate: {} bytes. No model was called for the target graph. Shorten the request, raise the limit, or start a new chat. Receipt: {}",
        receipt.units.len(),
        receipt.limit_bytes,
        receipt.limit_source,
        receipt.original_bytes,
        receipt.rendered_bytes,
        path.display()
    );
    let notice = format!(
        "context policy: compacted {} visible turns from {} to {} bytes ({} bytes allowed, {}). Kept {corrections} verbatim and verified exact reconstruction. Receipt: {}",
        receipt.units.len(),
        receipt.original_bytes,
        receipt.rendered_bytes,
        receipt.limit_bytes,
        receipt.limit_source,
        path.display()
    );
    let mut entries = vec![disclosure(receipt.legend)];
    entries.extend(
        node.history
            .iter()
            .zip(receipt.units)
            .map(|(original, unit)| HistoryEntry {
                content: unit.rendered_text,
                ..original.clone()
            }),
    );
    Ok((entries, notice, outcome.run_id))
}
