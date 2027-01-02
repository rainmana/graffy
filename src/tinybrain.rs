//! Read-only TinyBrain v4 notebook chat. Each external call has its own
//! scheduled node and MCP receipt. Only verified originals reach the models.
use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;

use anyhow::{Context, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use graffy_core::{
    error::ExecError,
    exec::{
        MAX_RESEARCH_BYTES, NodeBehavior, NodeCtx, NodeExecutionResult, NodeOutput, NodeRegistry,
        node_actor, now_ts, sha256_hex,
    },
    id::{EvidenceId, IuId},
    journal::wire::{RunEvent, run_event::Event},
    spec::GraphSpec,
};
use graffy_mcp::{RegistryToolInvoker, ServerBinding};
use graffy_proto::mcw::v1 as mcw;
use serde::Deserialize;
use serde_json::json;

const PREFIX: &str = "graffy.tinybrain.";
const LIMIT: usize = 3;
const SPEC: &str = include_str!("../graphs/conversation.tinybrain.toml");

#[derive(Clone, Debug)]
pub struct Binding {
    server: String,
    engagement: uuid::Uuid,
}

impl FromStr for Binding {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid =
            "expected a registered server name and engagement UUID as SERVER/ENGAGEMENT_UUID";
        let (server, id) = value.split_once('/').ok_or(invalid)?;
        if server.is_empty()
            || !server
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(invalid);
        }
        let engagement = uuid::Uuid::parse_str(id).map_err(|_| invalid)?;
        if engagement.is_nil() {
            return Err(invalid);
        }
        Ok(Self {
            server: server.into(),
            engagement,
        })
    }
}

impl Binding {
    fn graph_id(&self) -> String {
        format!("{PREFIX}{}", self.engagement)
    }

    pub fn graph(&self) -> anyhow::Result<String> {
        let mut spec = GraphSpec::from_toml_str(SPEC)?;
        // Sessions and approved repair lessons are scoped to this engagement.
        // The registered transport and its local path stay out of shared TOML.
        spec.graph.id = self.graph_id();
        Ok(spec.to_toml_string()?)
    }

    pub fn disclosure(&self) -> String {
        format!(
            "TinyBrain {}/{} receives each current message, including /chat.\nSelected notes enter the journal and the draft and review model requests.",
            self.server, self.engagement
        )
    }

    pub fn resume_flags(&self, offline: bool) -> String {
        let mode = if offline { " --offline" } else { "" };
        format!(" --tinybrain {}/{}{mode}", self.server, self.engagement)
    }

    pub async fn bind(&self, store: &graffy_memory::Store) -> anyhow::Result<Arc<Notebook>> {
        let record = store.get_mcp_server(&self.server).await?.with_context(|| {
            format!(
                "TinyBrain server '{}' is not registered. Use graffy mcp add first.",
                self.server
            )
        })?;
        ensure!(
            record.transport == "stdio",
            "TinyBrain needs a registered stdio server"
        );
        let args: Vec<_> = record.args.split_whitespace().map(str::to_owned).collect();
        ensure!(
            !args
                .iter()
                .any(|a| a.split('=').next() == Some("--allow-write")),
            "register a read-only TinyBrain server without --allow-write"
        );
        Ok(Arc::new(Notebook {
            binding: self.clone(),
            server: ServerBinding {
                name: record.name,
                command: record.command,
                args,
            },
            tools: Default::default(),
        }))
    }
}

/// A resume must never switch notebooks, silently disable recall, or bypass
/// an existing session's graph (which could contain a human approval gate).
pub fn check_session(runs: &[Vec<RunEvent>], binding: Option<&Binding>) -> anyhow::Result<()> {
    let expected = binding
        .map(|b| -> anyhow::Result<_> { Ok((b.graph_id(), sha256_hex(b.graph()?.as_bytes()))) })
        .transpose()?;
    for event in runs.iter().flatten() {
        if let Some(Event::RunStarted(m)) = &event.event {
            match &expected {
                Some((id, hash)) => ensure!(
                    m.graph_id == *id && m.spec_sha256 == *hash,
                    "session does not belong to this TinyBrain notebook. Start a new chat or use the original binding"
                ),
                None => ensure!(
                    !m.graph_id
                        .strip_prefix(PREFIX)
                        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()),
                    "resume this TinyBrain session with graffy chat --tinybrain SERVER/ENGAGEMENT_UUID"
                ),
            }
        }
    }
    Ok(())
}

pub struct Notebook {
    pub binding: Binding,
    server: ServerBinding,
    tools: tokio::sync::OnceCell<RegistryToolInvoker>,
}

impl Notebook {
    pub fn install(self: &Arc<Self>, registry: &mut NodeRegistry) {
        for kind in ["tinybrain.scope", "tinybrain.search", "tinybrain.retrieve"] {
            registry.register(kind, self.clone());
        }
    }

    async fn call(
        &self,
        ctx: &mut NodeCtx<'_>,
        name: &str,
        args: serde_json::Value,
    ) -> Result<(String, String), ExecError> {
        // Resume alone launches nothing. The first handshake runs inside
        // the scope node's cancellation, deadline and budget checks.
        let tools = self
            .tools
            .get_or_try_init(|| RegistryToolInvoker::connect_all(vec![self.server.clone()]))
            .await
            .map_err(|_| failed(ctx, "could not connect to the registered notebook server"))?;
        let call = tools
            .prepare_read_only(&self.binding.server, name, args)
            .await?;
        ctx.call_research(tools, call).await
    }
}

#[derive(Deserialize)]
struct Scope {
    engagement_id: String,
}

#[derive(Deserialize)]
struct Search {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    key: String,
    source: String,
    // Search returns a decimal string, reads return a JSON integer.
    ingested_unix_ms: String,
}

#[derive(Deserialize)]
struct Batch {
    engagement_id: String,
    observations: Vec<Observation>,
}

#[derive(Deserialize)]
struct Observation {
    engagement_id: String,
    observation_id: String,
    ingested_unix_ms: u64,
    source: String,
    bytes: usize,
    sha256: String,
    content_base64: String,
}

fn failed(ctx: &NodeCtx<'_>, reason: &str) -> ExecError {
    ExecError::NodeFailed(ctx.node.id.clone(), format!("TinyBrain {reason}"))
}

fn previous<'a>(ctx: &NodeCtx<'a>, role: &str) -> Result<&'a mcw::InformationUnit, ExecError> {
    ctx.ledger
        .iter()
        .rev()
        .find(|iu| iu.attributes.get("role").is_some_and(|r| r == role))
        .ok_or_else(|| failed(ctx, "missing prerequisite receipt"))
}

fn unit(
    ctx: &NodeCtx<'_>,
    role: &str,
    text: String,
    evidence: Vec<String>,
) -> mcw::InformationUnit {
    mcw::InformationUnit {
        id: IuId::generate().to_string(),
        kind: mcw::IuKind::Other as i32,
        payload_text: text,
        created_at: Some(now_ts()),
        source: Some(node_actor(&ctx.node.id)),
        session_id: ctx.session_id.to_owned(),
        run_id: ctx.run_id.to_owned(),
        evidence_ids: evidence,
        support_ceiling: mcw::SupportLevel::Observational as i32,
        attributes: [("role".to_owned(), role.to_owned())].into(),
        ..Default::default()
    }
}

#[async_trait::async_trait]
impl NodeBehavior for Notebook {
    fn may_call_externally(&self) -> bool {
        true
    }

    async fn execute(&self, ctx: &mut NodeCtx<'_>) -> Result<NodeExecutionResult, ExecError> {
        let expected = self.binding.engagement.to_string();
        let mut out = NodeOutput::default();
        match ctx.node.kind.as_str() {
            "tinybrain.scope" => {
                // Search has no engagement_id. Check the launch-bound server
                // first with a digest filter independent of the user's prompt.
                let (raw, receipt) = self
                    .call(
                        ctx,
                        "list_observations",
                        json!({"limit": 1, "sha256": "0".repeat(64)}),
                    )
                    .await?;
                let scope: Scope = serde_json::from_str(&raw)
                    .map_err(|_| failed(ctx, "invalid notebook identity"))?;
                if scope.engagement_id != expected {
                    return Err(failed(ctx, "notebook mismatch. The question was not sent"));
                }
                out.ius
                    .push(unit(ctx, "notebook-scope", expected, vec![receipt]));
            }
            "tinybrain.search" => {
                let scope = previous(ctx, "notebook-scope")?;
                if scope.payload_text != expected {
                    return Err(failed(ctx, "notebook mismatch"));
                }
                let (raw, receipt) = self
                    .call(
                        ctx,
                        "search_observations",
                        json!({"query": ctx.prompt, "limit": LIMIT}),
                    )
                    .await?;
                let search: Search =
                    serde_json::from_str(&raw).map_err(|_| failed(ctx, "invalid search result"))?;
                if search.hits.is_empty() {
                    return Err(failed(
                        ctx,
                        "found no matching observations. Try a more specific term",
                    ));
                }
                let mut ids = HashSet::new();
                if search.hits.len() > LIMIT
                    || search.hits.iter().any(|h| {
                        h.key.trim().is_empty() || h.source.trim().is_empty() || !ids.insert(&h.key)
                    })
                {
                    return Err(failed(ctx, "invalid or duplicate search hits"));
                }
                let mut receipts = scope.evidence_ids.clone();
                receipts.push(receipt);
                out.ius.push(unit(ctx, "notebook-hits", raw, receipts));
            }
            "tinybrain.retrieve" => {
                let selection = previous(ctx, "notebook-hits")?;
                let search: Search = serde_json::from_str(&selection.payload_text)
                    .map_err(|_| failed(ctx, "invalid selection"))?;
                let ids: Vec<_> = search.hits.iter().map(|h| &h.key).collect();
                let (raw, receipt) = self.call(ctx, "read_artifacts", json!({"ids":ids})).await?;
                if selection.payload_text.len() + raw.len() > MAX_RESEARCH_BYTES {
                    return Err(failed(
                        ctx,
                        "selection exceeds the 16 KiB research limit. Narrow your query",
                    ));
                }
                let batch: Batch = serde_json::from_str(&raw)
                    .map_err(|_| failed(ctx, "invalid observation batch"))?;
                let mut ids = selection.evidence_ids.clone();
                ids.push(receipt);
                out = verified_sources(ctx, &expected, &search.hits, batch, ids)?;
            }
            _ => return Err(failed(ctx, "unknown operation")),
        }
        Ok(NodeExecutionResult::Continue(out))
    }
}

fn verified_sources(
    ctx: &NodeCtx<'_>,
    expected: &str,
    hits: &[Hit],
    batch: Batch,
    mut receipts: Vec<String>,
) -> Result<NodeOutput, ExecError> {
    if batch.engagement_id != expected || batch.observations.len() != hits.len() {
        return Err(failed(
            ctx,
            "notebook or batch size changed between search and retrieval",
        ));
    }
    let mut out = NodeOutput::default();
    let mut notes = Vec::new();
    let mut sources = format!("TinyBrain sources ({expected})");
    for (hit, obs) in hits.iter().zip(batch.observations) {
        if obs.engagement_id != expected
            || obs.observation_id != hit.key
            || obs.source != hit.source
            || obs.ingested_unix_ms.to_string() != hit.ingested_unix_ms
        {
            return Err(failed(
                ctx,
                "observation identity or attribution changed since search",
            ));
        }
        let bytes = STANDARD
            .decode(&obs.content_base64)
            .map_err(|_| failed(ctx, "invalid base64"))?;
        if bytes.len() != obs.bytes || sha256_hex(&bytes) != obs.sha256 {
            return Err(failed(ctx, "original byte count or SHA-256 mismatch"));
        }
        let text =
            std::str::from_utf8(&bytes).map_err(|_| failed(ctx, "original is not UTF-8 text"))?;
        if text.trim().is_empty() || text.contains('\0') {
            return Err(failed(ctx, "original is empty or binary"));
        }
        let n = notes.len() + 1;
        let label = json!(&obs.source);
        let key = json!(&obs.observation_id);
        sources.push_str(&format!("\n[{n}] {label} · {key} · SHA-256 {}", obs.sha256));
        notes.push(json!({"number":n, "source":label, "observation_id":key, "text":text, "sha256": obs.sha256}));
        let id = EvidenceId::generate().to_string();
        receipts.push(id.clone());
        out.evidence.push(mcw::EvidenceArtifact {
            id,
            kind: mcw::EvidenceKind::Document as i32,
            uri: format!(
                "graffy://run/{}/node/{}/original/{n}",
                ctx.run_id, ctx.node.id
            ),
            content_hash: obs.sha256,
            collected_at: Some(now_ts()),
            producer: Some(node_actor(&ctx.node.id)),
            run_id: ctx.run_id.to_owned(),
            summary: format!("TinyBrain {expected} observation {key} from {label}"),
            level: mcw::SupportLevel::Observational as i32,
            user_visible: ctx.evidence_visible,
        });
    }
    if notes.len() == LIMIT {
        sources.push_str("\nSearch limit reached. More matches may exist.");
    }
    let payload =
        json!({"engagement_id":expected, "observations":notes, "limit":LIMIT}).to_string();
    if payload.len() + sources.len() > MAX_RESEARCH_BYTES {
        return Err(failed(
            ctx,
            "formatted evidence exceeds the 16 KiB research limit",
        ));
    }
    let mut iu = unit(ctx, "research-result", payload, receipts);
    iu.attributes.insert("source_list".into(), sources);
    out.ius.push(iu);
    Ok(out)
}
