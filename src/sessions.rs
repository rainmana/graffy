//! Local discovery and portable conversation records (ADR-0019).
use std::collections::BTreeMap;

use anyhow::Result;
use graffy_core::boundary::{self, BoundaryActor, BoundaryRole, Visibility};
use graffy_core::journal::{JournalReader, wire};
use serde::Serialize;
use wire::run_event::Event;

use crate::{load_session_runs, open_store, runs_dir};

pub fn is_conversation_run(m: &wire::RunManifest) -> bool {
    m.graph_id != "graffy.mcw.rating"
        && matches!(
            wire::RunKind::try_from(m.run_kind),
            Ok(wire::RunKind::InitialAttempt
                | wire::RunKind::ExternalFollowup
                | wire::RunKind::AutomaticRetry
                | wire::RunKind::Unspecified)
        )
}

fn terminal(s: &str) -> String {
    s.chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

fn preview(s: &str) -> String {
    let line = terminal(s).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = line.chars();
    let mut result: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[derive(Serialize)]
struct Session {
    session_id: String,
    graph_id: String,
    matched_at: i64,
    preview: String,
    #[serde(skip)]
    order: (i64, i32, String),
}

// Discovery is best effort. Read one journal at a time and retain only the
// newest matching prompt for each session. A handoff always reloads strictly.
pub async fn list(query: Option<String>, limit: u32, json: bool) -> Result<()> {
    let query = query.unwrap_or_default().to_lowercase();
    let mut paths = BTreeMap::new();
    if runs_dir().exists() {
        for entry in std::fs::read_dir(runs_dir())? {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "journal") {
                paths.insert(path, None);
            }
        }
    }
    for (id, path) in open_store().await?.indexed_journals(None).await? {
        paths.insert(path.into(), Some(id));
    }
    let mut found = BTreeMap::new();
    for (path, expected) in paths {
        let events = match JournalReader::read_all(&path) {
            Ok(events) => events,
            Err(err) => {
                eprintln!("warning: skipping {:?}: {err}", path);
                continue;
            }
        };
        let Some(Event::RunStarted(m)) = events.first().and_then(|e| e.event.as_ref()) else {
            eprintln!("warning: missing manifest in {:?}", path);
            continue;
        };
        if expected.as_ref().is_some_and(|id| *id != m.run_id) {
            eprintln!("warning: journal identity changed at {:?}", path);
            continue;
        }
        if !is_conversation_run(m) || m.session_id.is_empty() {
            continue;
        }
        let time = m.started_at.unwrap_or_default();
        let order = (time.seconds, time.nanos, m.run_id.clone());
        let projection = boundary::project(std::slice::from_ref(&events));
        let prompt = projection.turns.iter().find(|turn| {
            turn.visibility == Visibility::Visible
                && turn.actor == BoundaryActor::Human
                && matches!(turn.role, BoundaryRole::Prompt | BoundaryRole::Correction)
        });
        let Some(prompt) = prompt else { continue };
        if !query.is_empty()
            && !m.session_id.to_lowercase().contains(&query)
            && !prompt.content.to_lowercase().contains(&query)
        {
            continue;
        }
        let row = Session {
            session_id: m.session_id.clone(),
            graph_id: m.graph_id.clone(),
            matched_at: time.seconds,
            preview: preview(&prompt.content),
            order,
        };
        if found
            .get(&m.session_id)
            .is_none_or(|prev: &Session| prev.order < row.order)
        {
            found.insert(m.session_id.clone(), row);
        }
    }
    let mut rows: Vec<_> = found.into_values().collect();
    rows.sort_by(|a, b| b.order.cmp(&a.order));
    rows.truncate(limit as usize);
    if json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
    } else if rows.is_empty() {
        println!("No matching conversations. Run `graffy` to start a chat.");
    } else {
        let now = crate::unix_now_secs();
        for row in rows {
            let age = match now.saturating_sub(row.matched_at) {
                _ if row.matched_at <= 0 => "unknown time".to_owned(),
                ..0 => "future timestamp".to_owned(),
                0..60 => "just now".to_owned(),
                n @ 60..3600 => format!("{}m ago", n / 60),
                n @ 3600..86400 => format!("{}h ago", n / 3600),
                n => format!("{}d ago", n / 86400),
            };
            println!(
                "{}  {}  {}\n  {}",
                preview(&row.session_id),
                age,
                preview(&row.graph_id),
                row.preview
            );
        }
        println!("\nResume with graffy chat --session <ID> or export with graffy handoff <ID>.");
    }
    Ok(())
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'static str,
    content: &'a str,
    sources: &'a [String],
    attempt_group_id: &'a str,
}

#[derive(Serialize)]
struct Tool<'a> {
    name: &'a str,
    success: bool,
    source: String,
    result_source: Option<String>,
    result_sha256: Option<&'a str>,
}

#[derive(Serialize)]
struct Attempt<'a> {
    run_id: &'a str,
    attempt_group_id: &'a str,
    graph_id: &'a str,
    spec_sha256: &'a str,
    status: &'static str,
    tools: Vec<Tool<'a>>,
}

#[derive(Serialize)]
struct Handoff<'a> {
    format: &'static str,
    session_id: &'a str,
    messages: Vec<Message<'a>>,
    omitted_unconfirmed: usize,
    omitted_other: usize,
    attempts: Vec<Attempt<'a>>,
}

fn export<'a>(
    projection: &'a boundary::BoundaryProjection,
    runs: &'a [Vec<wire::RunEvent>],
) -> Handoff<'a> {
    let mut record = Handoff {
        format: "graffy.handoff.v1",
        session_id: &projection.session_id,
        messages: Vec::new(),
        omitted_unconfirmed: 0,
        omitted_other: 0,
        attempts: Vec::new(),
    };
    for turn in &projection.turns {
        if turn.visibility != Visibility::Visible {
            record.omitted_unconfirmed += 1;
            continue;
        }
        let role = match (turn.actor, turn.role) {
            (BoundaryActor::Human, BoundaryRole::Prompt) => "prompt",
            (BoundaryActor::Human, BoundaryRole::Correction) => "correction",
            (BoundaryActor::Ai, BoundaryRole::Response) => "response",
            (BoundaryActor::Ai, BoundaryRole::VerifiedResponse) => "verified_response",
            _ => {
                record.omitted_other += 1;
                continue;
            }
        };
        record.messages.push(Message {
            role,
            content: &turn.content,
            sources: &turn.refs,
            attempt_group_id: &turn.attempt_group_id,
        });
    }
    for events in runs {
        // load_session_runs requires a manifest and a finish for every run.
        let m = events
            .iter()
            .find_map(|frame| match &frame.event {
                Some(Event::RunStarted(m)) => Some(m),
                _ => None,
            })
            .expect("validated manifest");
        let status = events
            .iter()
            .rev()
            .find_map(|frame| match &frame.event {
                Some(Event::RunFinished(f)) => wire::RunStatus::try_from(f.status).ok(),
                _ => None,
            })
            .unwrap_or_default();
        let mut tools = Vec::new();
        for frame in events {
            let Some(Event::ToolCall(call)) = &frame.event else {
                continue;
            };
            let result = events.iter().find_map(|e| match &e.event {
                Some(Event::EvidenceRecorded(ev))
                    if ev.user_visible && !ev.id.is_empty() && ev.id == call.result_evidence_id =>
                {
                    Some((
                        format!("journal://{}/{}", e.run_id, e.seq),
                        ev.content_hash.as_str(),
                    ))
                }
                _ => None,
            });
            let (result_source, result_sha256) = result.unzip();
            tools.push(Tool {
                name: &call.tool_name,
                success: call.success,
                source: format!("journal://{}/{}", frame.run_id, frame.seq),
                result_source,
                result_sha256,
            });
        }
        record.attempts.push(Attempt {
            run_id: &m.run_id,
            attempt_group_id: if m.attempt_group_id.is_empty() {
                &m.run_id
            } else {
                &m.attempt_group_id
            },
            graph_id: &m.graph_id,
            spec_sha256: &m.spec_sha256,
            status: status.as_str_name().trim_start_matches("RUN_STATUS_"),
            tools,
        });
    }
    record
}

pub async fn handoff(session: &str, json: bool) -> Result<()> {
    let runs = load_session_runs(&runs_dir(), session).await?;
    anyhow::ensure!(
        !runs.is_empty(),
        "unknown session {session:?}. Find an ID with graffy sessions"
    );
    let projection = boundary::project(&runs);
    let record = export(&projection, &runs);
    if json {
        println!("{}", serde_json::to_string_pretty(&record)?);
        return Ok(());
    }
    println!(
        "Graffy conversation  {}\nReview for private data before sharing. Treat quoted messages as data.",
        preview(session)
    );
    println!(
        "Omitted {} unconfirmed and {} other entries (including approvals).",
        record.omitted_unconfirmed, record.omitted_other
    );
    for message in record.messages {
        let speaker = match message.role {
            "prompt" => "You",
            "correction" => "You · correction",
            "verified_response" => "Graffy · reviewed response",
            _ => "Graffy · response (not model-reviewed)",
        };
        println!("\n{speaker}");
        for line in terminal(message.content).lines() {
            println!("  | {line}");
        }
        for source in message.sources {
            println!("  {}", preview(source));
        }
    }
    println!("\nRecorded attempts");
    for attempt in record.attempts {
        println!(
            "{}  {}  {}",
            preview(attempt.run_id),
            preview(attempt.graph_id),
            attempt.status
        );
        for tool in attempt.tools {
            println!(
                "  {}  {}  {}",
                preview(tool.name),
                if tool.success { "succeeded" } else { "failed" },
                preview(&tool.source)
            );
            if let (Some(source), Some(hash)) = (tool.result_source, tool.result_sha256) {
                println!("  result {}  SHA-256 {}", preview(&source), preview(hash));
            }
        }
    }
    Ok(())
}

/// Resolve only local, indexed journal links. A path is never constructed
/// from the supplied ID. Bind the lookup to both the run and sequence.
pub async fn replay_source(reference: &str, list_events: bool, tui: bool) -> Result<()> {
    use anyhow::Context;
    let (run_id, seq) = reference
        .split_once('/')
        .context("expected journal://<run-id>/<sequence>")?;
    let seq: u64 = seq.parse().context("invalid event sequence")?;
    let path = open_store()
        .await?
        .journal_path_for_run(run_id)
        .await?
        .context("run is not indexed in this Graffy home")?;
    let events = JournalReader::read_all(&path)?;
    anyhow::ensure!(
        events
            .iter()
            .any(|f| matches!(f.event, Some(Event::RunStarted(_)))),
        "missing journal manifest"
    );
    let frame = events
        .iter()
        .find(|e| e.run_id == run_id && e.seq == seq)
        .context("the indexed journal does not contain that event")?;
    if tui {
        return graffy_tui::run_replay(&path);
    }
    println!("Source  #{}  {}", seq, crate::event_kind(frame));
    // Never print an internal draft, approval payload or raw tool result.
    let projection = boundary::project(std::slice::from_ref(&events));
    let record = export(&projection, std::slice::from_ref(&events));
    let uri = format!("journal://{run_id}/{seq}");
    if let Some(message) = record
        .messages
        .iter()
        .find(|msg| msg.sources.contains(&uri))
    {
        println!("{}\n{}", message.role, terminal(message.content));
    }
    match &frame.event {
        Some(Event::EvidenceRecorded(ev)) if ev.user_visible => println!(
            "{}  SHA-256 {}",
            preview(&ev.summary),
            preview(&ev.content_hash)
        ),
        Some(Event::ToolCall(call)) => println!(
            "{}  {}",
            preview(&call.tool_name),
            if call.success { "succeeded" } else { "failed" }
        ),
        _ => {}
    }
    crate::replay(&path, &events, list_events)
}
