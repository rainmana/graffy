//! ADR-0010 acceptance journeys for `graffy chat`, through the real CLI and
//! the real runtime, using only the offline invoker.
mod support;

use graffy_core::{
    journal::{JournalReader, wire},
    spec::GraphSpec,
};
use std::{
    collections::BTreeSet,
    io::Write,
    path::PathBuf,
    process::{Output, Stdio},
    time::Duration,
};
use wire::run_event::Event;

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "graffy-cli-chat-{}",
            graffy_core::id::RunId::generate()
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn chat(&self, args: &[&str], input: &str) -> Output {
        self.chat_env(args, input, &[])
    }
    fn chat_env(&self, args: &[&str], input: &str, env: &[(&str, &str)]) -> Output {
        let mut child = support::command(env!("CARGO_BIN_EXE_graffy"))
            .env("GRAFFY_HOME", &self.0)
            .env_remove("GRAFFY_DATA_DIR")
            // The decider is configured only by what a test passes in.
            .env_remove("GRAFFY_DECIDER_URL")
            .env_remove("GRAFFY_DECIDER_MODEL")
            .env_remove("GRAFFY_EMBEDDING_URL")
            .env_remove("GRAFFY_EMBEDDING_MODEL")
            .env_remove("GRAFFY_EMBEDDING_API_KEY")
            .env_remove("GRAFFY_ROUTER_MIN_SIMILARITY")
            .env_remove("GRAFFY_DECIDER_TIMEOUT_SECS")
            .env_remove("GRAFFY_DECIDER_API_KEY")
            .env_remove("GRAFFY_ROUTER_MIN_CONFIDENCE")
            .env_remove("GRAFFY_RESEARCH_TOOL")
            .envs(env.iter().copied())
            .arg("chat")
            .arg("--offline")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).ok();
        child.wait_with_output().unwrap()
    }
    /// Every run's manifest plus its event stream, oldest first.
    fn runs(&self) -> Vec<(wire::RunManifest, Vec<wire::RunEvent>)> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(self.0.join("runs"))
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|s| s == "journal"))
            .collect();
        paths.sort();
        paths
            .iter()
            .map(|p| {
                let events = JournalReader::read_all(p).unwrap();
                let manifest = events
                    .iter()
                    .find_map(|e| match &e.event {
                        Some(Event::RunStarted(m)) => Some(m.clone()),
                        _ => None,
                    })
                    .unwrap();
                (manifest, events)
            })
            .collect()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}
fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}
fn delivered(events: &[wire::RunEvent]) -> usize {
    events
        .iter()
        .filter(
            |e| matches!(&e.event, Some(Event::BoundaryEvent(b)) if b.visibility == "delivered"),
        )
        .count()
}

impl Sandbox {
    fn lookup(&self, args: &[&str]) -> Output {
        support::command(env!("CARGO_BIN_EXE_graffy"))
            .env("GRAFFY_HOME", &self.0)
            .env_remove("GRAFFY_DATA_DIR")
            // These commands must never attempt a lookup or start a graph.
            .env("GRAFFY_RESEARCH_TOOL", "unregistered/tool")
            .args(args)
            .output()
            .unwrap()
    }
    fn json(&self, args: &[&str]) -> serde_json::Value {
        let o = self.lookup(args);
        assert!(o.status.success(), "{}", err(&o));
        serde_json::from_slice(&o.stdout).unwrap()
    }
}

#[test]
fn find_resume_and_hand_off_a_routed_chat_without_reexecuting_it() {
    let h = Sandbox::new();
    assert_eq!(h.json(&["sessions", "--json"]), serde_json::json!([]));
    let o = h.chat(&["--route"], "/help\n/session\nCompare caching approaches\n/correct Use Redis instead\n/session\n/new\nsecond topic\n");
    assert!(o.status.success(), "{}", err(&o));
    assert!(out(&o).contains("graffy handoff ses_"));
    let runs = h.runs();
    assert_eq!(runs.len(), 6, "only the three real messages start runs");
    let latest = h.json(&["sessions", "--limit", "1", "--json"]);
    assert_eq!(latest.as_array().unwrap().len(), 1);
    assert_eq!(latest[0]["preview"], "second topic");
    let matches = h.json(&["sessions", "CACHING", "--json"]);
    let session = matches[0]["session_id"].as_str().unwrap();
    assert_eq!(matches[0]["preview"], "Compare caching approaches");
    assert_eq!(
        h.json(&["sessions", "redis", "--json"])[0]["session_id"],
        session
    );
    assert_ne!(latest[0]["session_id"], session);
    let record = h.json(&["handoff", session, "--json"]);
    assert_eq!(record["format"], "graffy.handoff.v1");
    assert_eq!(record["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(record["messages"].as_array().unwrap().len(), 4);
    assert_eq!(record["messages"][2]["role"], "correction");
    assert_eq!(record["messages"][2]["content"], "Use Redis instead");
    assert_eq!(
        record["messages"][2]["attempt_group_id"],
        record["attempts"][1]["attempt_group_id"]
    );
    assert!(!record.to_string().contains("second topic"));
    let source = record["messages"][2]["sources"][0].as_str().unwrap();
    let replay = h.lookup(&["replay", source]);
    assert!(replay.status.success(), "{}", err(&replay));
    assert!(out(&replay).contains("correction\nUse Redis instead"));
    assert!(
        !h.lookup(&["replay", &format!("{source}9999")])
            .status
            .success()
    );
    let text = h.lookup(&["handoff", session]);
    assert!(out(&text).contains("You · correction"));
    assert!(out(&text).contains(source));
    assert_eq!(h.runs(), runs);
    let resumed = h.chat(&["--session", session], "");
    assert!(out(&resumed).contains("human> Use Redis instead"));
}

#[test]
fn handoff_omits_approval_payloads_and_responses_without_delivery_receipts() {
    use graffy_core::journal::JournalWriter;
    let h = Sandbox::new();
    let mut journal = JournalWriter::create(&h.0.join("runs/test.journal"), "run_1").unwrap();
    journal
        .append(Event::RunStarted(wire::RunManifest {
            session_id: "ses_test".into(),
            run_id: "run_1".into(),
            ..Default::default()
        }))
        .unwrap();
    for (actor, role, visibility, content) in [
        ("human", "prompt", "visible", "hello\x1b[2J"),
        ("ai", "approval_question", "visible", "PRIVATE PAYLOAD"),
        ("human", "approval_decision", "visible", "PRIVATE CODE"),
        ("ai", "response", "released", "PRIVATE ANSWER"),
    ] {
        journal
            .append(Event::BoundaryEvent(wire::BoundaryEventRecord {
                actor: actor.into(),
                role: role.into(),
                visibility: visibility.into(),
                content: content.into(),
                ..Default::default()
            }))
            .unwrap();
    }
    let unfinished = h.lookup(&["handoff", "ses_test", "--json"]);
    assert!(!unfinished.status.success() && unfinished.stdout.is_empty());
    journal
        .append(Event::RunFinished(wire::RunFinished {
            status: wire::RunStatus::Succeeded as i32,
            ..Default::default()
        }))
        .unwrap();
    drop(journal);
    let record = h.json(&["handoff", "ses_test", "--json"]);
    assert_eq!(record["messages"].as_array().unwrap().len(), 1);
    assert_eq!(record["messages"][0]["content"], "hello\x1b[2J");
    assert_eq!(record["omitted_unconfirmed"], 1);
    assert_eq!(record["omitted_other"], 2);
    assert!(!record.to_string().contains("PRIVATE"));
    for args in [&["handoff", "ses_test"][..], &["sessions"][..]] {
        let text = out(&h.lookup(args));
        assert!(text.contains("hello"));
        assert!(!text.contains('\x1b') && !text.contains("PRIVATE"));
    }
}

#[test]
fn handoff_stops_when_an_indexed_journal_was_replaced() {
    let h = Sandbox::new();
    let session = session_of(&h.chat(&[], "first\n"));
    h.chat(&[], "second\n");
    let paths: Vec<_> = std::fs::read_dir(h.0.join("runs"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let (first, second) = if matches!(&JournalReader::read_all(&paths[0]).unwrap()[0].event, Some(Event::RunStarted(m)) if m.session_id == session)
    {
        (&paths[0], &paths[1])
    } else {
        (&paths[1], &paths[0])
    };
    std::fs::copy(second, first).unwrap();
    let output = h.lookup(&["handoff", &session, "--json"]);
    assert!(!output.status.success() && output.stdout.is_empty());
    assert!(err(&output).contains("identity changed"));
}

fn register_research_fixture(h: &Sandbox, option: &str) {
    let stdio = format!("python3 crates/graffy-mcp/tests/fixture/mini_server.py {option}");
    let output = support::command(env!("CARGO_BIN_EXE_graffy"))
        .env("GRAFFY_HOME", &h.0)
        .env_remove("GRAFFY_DATA_DIR")
        .args([
            "mcp",
            "add",
            "fixture",
            "--stdio",
            &stdio,
            "--no-facades",
            "--skip-interview",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", err(&output));
}

#[test]
fn chat_research_links_the_stdio_result_to_the_draft() {
    let h = Sandbox::new();
    register_research_fixture(&h, "");
    let first = h.chat(&[], "private earlier message\n");
    let session = session_of(&first);
    let prompt = "Which shelf holds \"café\"?";
    let chat = h.chat_env(
        &["--session", &session],
        prompt,
        &[("GRAFFY_RESEARCH_TOOL", "fixture/echo")],
    );
    assert!(chat.status.success(), "{}", err(&chat));
    let result = format!("fixture-echo: {prompt}");
    assert!(out(&chat).contains(&result));
    let runs = h.runs();
    assert_eq!(runs.len(), 2);
    assert!(
        !runs[0]
            .1
            .iter()
            .any(|e| matches!(e.event, Some(Event::ToolCall(_))))
    );
    let events = &runs[1].1;
    let calls: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::ToolCall(c)) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1);
    let call = calls[0];
    assert!(call.success);
    assert_eq!(
        (&*call.node_id, &*call.tool_name),
        ("ground", "fixture/echo")
    );
    let args = serde_json::json!({"message": prompt}).to_string();
    assert_eq!(
        call.args_sha256,
        graffy_core::exec::sha256_hex(args.as_bytes())
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(&e.event, Some(Event::EvidenceRecorded(a))
        if a.id == call.result_evidence_id
        && a.kind == graffy_proto::mcw::v1::EvidenceKind::McpResult as i32
        && a.level == graffy_proto::mcw::v1::SupportLevel::Observational as i32
        && a.content_hash == graffy_core::exec::sha256_hex(result.as_bytes())))
    );
    for role in ["research-result", "draft"] {
        assert!(events.iter().any(|e| matches!(&e.event, Some(Event::IuRecorded(iu))
            if iu.attributes.get("role").is_some_and(|r| r == role)
            && iu.payload_text.contains(&result) && iu.evidence_ids.contains(&call.result_evidence_id))));
    }
    assert_eq!(delivered(events), 1);
    let handoff = h.json(&["handoff", &session, "--json"]);
    let receipt = &handoff["attempts"][1]["tools"][0];
    assert_eq!(receipt["name"], "fixture/echo");
    assert_eq!(
        receipt["result_sha256"],
        graffy_core::exec::sha256_hex(result.as_bytes())
    );
    let event = h.lookup(&["replay", receipt["result_source"].as_str().unwrap()]);
    assert!(out(&event).contains(receipt["result_sha256"].as_str().unwrap()));
    assert!(!out(&event).contains(&result));
}

#[test]
fn failed_research_releases_no_answer_and_creates_no_source_receipt() {
    let too_large = "x".repeat(16 * 1024);
    for (option, tool, prompt, expected, dispatched) in [
        (
            "--destructive",
            "echo",
            "lookup",
            "read-only annotation",
            false,
        ),
        ("", "absent", "lookup", "not advertised", false),
        (
            "--tool-error",
            "echo",
            "lookup",
            "reported an MCP error",
            true,
        ),
        ("--empty", "echo", "lookup", "no usable evidence", true),
        ("", "echo", too_large.as_str(), "research limit", true),
    ] {
        let h = Sandbox::new();
        register_research_fixture(&h, option);
        let binding = format!("fixture/{tool}");
        let chat = h.chat_env(&[], prompt, &[("GRAFFY_RESEARCH_TOOL", &binding)]);
        assert!(!chat.status.success());
        assert!(
            err(&chat).contains(expected),
            "{} {}",
            out(&chat),
            err(&chat)
        );
        let runs = h.runs();
        assert_eq!(runs.len(), 1);
        let events = &runs[0].1;
        assert!(
            events
                .iter()
                .any(|e| matches!(&e.event, Some(Event::RunFinished(done))
            if done.status == wire::RunStatus::Failed as i32))
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(&e.event, Some(Event::ToolCall(c))
            if !c.success && c.result_evidence_id.is_empty()))
                .count(),
            usize::from(dispatched)
        );
        assert!(!events.iter().any(|e| matches!(
            &e.event,
            Some(Event::ModelCall(_))
                | Some(Event::ToolCall(wire::ToolCallRecord { success: true, .. }))
        )));
        assert!(
            !events
                .iter()
                .any(|e| matches!(&e.event, Some(Event::EvidenceRecorded(a))
            if a.kind == graffy_proto::mcw::v1::EvidenceKind::McpResult as i32))
        );
        assert_eq!(delivered(events), 0);
    }
}
const NOTEBOOK: &str = "fixture/05ed3fa0-bed8-44a5-b2de-1bc7cd204733";
const OTHER: &str = "fixture/20512fc2-aa35-4caf-a750-913e67b10a14";

#[test]
fn tinybrain_search_retrieves_and_links_only_verified_originals() {
    let home = Sandbox::new();
    register_research_fixture(&home, "--notebook");
    let output = home.chat_env(
        &["--tinybrain", NOTEBOOK],
        "first question\nfind café\n",
        &[("GRAFFY_RESEARCH_TOOL", "unrelated/echo")],
    );
    assert!(output.status.success(), "{}", err(&output));
    let stdout = out(&output);
    assert!(stdout.contains("Search limit reached"));
    assert!(stdout.contains(&format!("--offline --tinybrain {NOTEBOOK}")));
    assert!(!stdout.contains("content_base64"));
    let runs = home.runs();
    assert_eq!(runs.len(), 2);
    let (manifest, events) = &runs[1];
    assert_eq!(manifest.session_id, runs[0].0.session_id);
    assert_eq!(delivered(events), 1);
    let calls: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::ToolCall(c)) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(
        calls.iter().map(|c| c.node_id.as_str()).collect::<Vec<_>>(),
        ["scope", "search", "retrieve"]
    );
    assert_eq!(
        calls[1].args_sha256,
        graffy_core::exec::sha256_hex(
            serde_json::json!({"query":"find café", "limit":3})
                .to_string()
                .as_bytes()
        )
    );
    let docs: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::EvidenceRecorded(a))
                if a.kind == graffy_proto::mcw::v1::EvidenceKind::Document as i32 =>
            {
                Some(a)
            }
            _ => None,
        })
        .collect();
    assert_eq!(docs.len(), 3);
    assert_eq!(
        docs[0].content_hash,
        graffy_core::exec::sha256_hex("cobalt café closed Thursday\r\n".as_bytes())
    );
    for role in ["research-result", "draft", "response"] {
        let iu = events
            .iter()
            .find_map(|e| match &e.event {
                Some(Event::IuRecorded(iu))
                    if iu.attributes.get("role").is_some_and(|v| v == role) =>
                {
                    Some(iu)
                }
                _ => None,
            })
            .unwrap();
        assert!(
            calls
                .iter()
                .all(|c| c.success && iu.evidence_ids.contains(&c.result_evidence_id))
        );
        assert!(docs.iter().all(|d| iu.evidence_ids.contains(&d.id)));
        assert!(iu.payload_text.contains("cobalt café closed Thursday"));
        if role != "research-result" {
            assert!(iu.payload_text.contains("[3] \"Lab log\" · \"marble\""));
        }
    }
    let session = manifest.session_id.as_str();
    for args in [
        vec!["--session", session],
        vec!["--session", session, "--tinybrain", OTHER],
    ] {
        let blocked = home.chat(&args, "do not send\n");
        assert!(!blocked.status.success());
        assert!(err(&blocked).contains("TinyBrain"));
        assert!(!out(&blocked).contains("closed Thursday"));
    }
    let resumed = home.chat(
        &[
            "--session",
            session,
            "--retry",
            "auto",
            "--tinybrain",
            NOTEBOOK,
        ],
        "/quit\n",
    );
    assert!(resumed.status.success(), "{}", err(&resumed));
    assert!(out(&resumed).contains("closed Thursday"));
    assert!(out(&resumed).contains(&format!(
        "chat --session {session} --offline --retry auto --tinybrain {NOTEBOOK}"
    )));
    assert_eq!(home.runs().len(), 2);
}

#[test]
fn tinybrain_invalid_evidence_never_reaches_either_model() {
    for (option, expected, calls) in [
        ("--unannotated", "read-only", 0),
        ("--changed", "read-only", 2),
        ("--duplicate", "duplicate", 2),
        ("--no-hits", "no matching", 2),
        ("--mcp-error", "MCP error", 3),
        ("--huge", "research limit", 3),
        ("--binary", "UTF-8", 3),
        ("--partial", "batch size", 3),
        ("--wrong-batch", "notebook", 3),
        ("--foreign", "identity", 3),
        ("--swapped", "identity", 3),
        ("--source", "attribution", 3),
        ("--time", "attribution", 3),
        ("--corrupt", "SHA-256", 3),
        ("--bad-size", "byte count", 3),
        ("--bad-base64", "base64", 3),
        ("--wrong-scope", "question was not sent", 1),
    ] {
        let home = Sandbox::new();
        register_research_fixture(&home, &format!("--notebook {option}"));
        let binding = if option == "--wrong-scope" {
            OTHER
        } else {
            NOTEBOOK
        };
        let output = home.chat(&["--tinybrain", binding, "--retry", "auto"], "lookup\n");
        assert!(!output.status.success(), "{option}");
        assert!(err(&output).contains(expected), "{option} {}", err(&output));
        let runs = home.runs();
        assert_eq!(runs.len(), 1);
        let events = &runs[0].1;
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e.event, Some(Event::ToolCall(_))))
                .count(),
            calls,
            "{option}"
        );
        assert_eq!(delivered(events), 0);
        assert!(events.iter().any(|e| matches!(&e.event, Some(Event::RunFinished(r)) if r.status == wire::RunStatus::Failed as i32)));
        assert!(
            !events
                .iter()
                .any(|e| matches!(e.event, Some(Event::ModelCall(_))))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(&e.event, Some(Event::EvidenceRecorded(a))
            if a.kind == graffy_proto::mcw::v1::EvidenceKind::Document as i32))
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(&e.event, Some(Event::IuRecorded(iu))
            if iu.attributes.get("role").is_some_and(|v| v=="research-result")))
        );
    }
}

#[test]
fn tinybrain_requires_exclusive_explicit_scope_and_read_only_registration() {
    let home = Sandbox::new();
    for args in [
        vec!["--tinybrain", "fixture"],
        vec!["--tinybrain", NOTEBOOK, "--route"],
        vec![
            "--tinybrain",
            NOTEBOOK,
            "--graph",
            "graffy.builtin.conversation",
        ],
    ] {
        assert!(!home.chat(&args, "lookup\n").status.success());
    }
    let missing = home.chat(&["--tinybrain", NOTEBOOK], "lookup\n");
    assert!(err(&missing).contains("not registered"));
    register_research_fixture(&home, "--notebook --allow-write");
    let writable = home.chat(&["--tinybrain", NOTEBOOK], "lookup\n");
    assert!(err(&writable).contains("without --allow-write"));
    assert!(home.runs().is_empty());
    let ordinary = home.chat(&[], "ordinary conversation\n");
    assert!(ordinary.status.success());
    let blocked = home.chat(
        &["--session", &session_of(&ordinary), "--tinybrain", NOTEBOOK],
        "lookup\n",
    );
    assert!(err(&blocked).contains("does not belong"));
    assert_eq!(home.runs().len(), 1);
}

fn session_of(o: &Output) -> String {
    out(o)
        .lines()
        .find_map(|l| l.strip_prefix("resume this chat: graffy chat --session "))
        .expect("chat prints how to resume")
        .strip_suffix(" --offline")
        .expect("the resume command preserves offline mode")
        .to_owned()
}

#[test]
fn follow_up_shares_one_session_and_identical_prompts_are_two_turns() {
    let h = Sandbox::new();
    let o = h.chat(
        &[],
        "the code word is ZEPHYR\n\nsame\nsame\n/quit\nNEVER-SENT\n",
    );
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    let runs = h.runs();
    assert_eq!(
        runs.len(),
        3,
        "blank lines and text after /quit send nothing"
    );

    // One session, three external turns: identical prompts are not retries.
    let sessions: BTreeSet<_> = runs.iter().map(|(m, _)| m.session_id.clone()).collect();
    let groups: BTreeSet<_> = runs
        .iter()
        .map(|(m, _)| m.attempt_group_id.clone())
        .collect();
    assert_eq!(sessions.len(), 1);
    assert_eq!(groups.len(), 3);
    assert_eq!(runs[0].0.run_kind, wire::RunKind::InitialAttempt as i32);
    assert_eq!(runs[1].0.run_kind, wire::RunKind::ExternalFollowup as i32);

    // The follow-up actually carried the earlier exchange, and each answer
    // shown has exactly one delivery receipt.
    assert!(out(&o).matches("ZEPHYR").count() >= 2);
    assert!(runs.iter().all(|(_, events)| delivered(events) == 1));
    assert_eq!(out(&o).matches("==== reviewed response ====").count(), 3);
    assert!(!out(&o).contains("NEVER-SENT"));
    // Step progress is on stderr, so stdout stays the conversation.
    assert!(err(&o).contains("step: draft"));
    assert!(!out(&o).contains("step: draft"));
}

#[test]
fn resume_restores_the_transcript_and_unknown_sessions_fail_loudly() {
    let h = Sandbox::new();
    let first = h.chat(&[], "remember MARIGOLD\n");
    let session = session_of(&first);

    let resumed = h.chat(&["--session", &session], "and now?\n");
    assert!(resumed.status.success(), "{}", err(&resumed));
    assert!(out(&resumed).contains("human> remember MARIGOLD"));
    assert_eq!(session_of(&resumed), session);
    let runs = h.runs();
    assert_eq!(runs.len(), 2, "restoring a transcript re-executes nothing");
    assert_eq!(runs[1].0.run_kind, wire::RunKind::ExternalFollowup as i32);

    let unknown = h.chat(&["--session", "ses_does_not_exist"], "hello\n");
    assert!(!unknown.status.success());
    assert!(err(&unknown).contains("unknown session"));
    assert_eq!(h.runs().len(), 2);
}

#[test]
fn a_failed_turn_is_not_an_answer_and_the_chat_carries_on() {
    let h = Sandbox::new();
    // An evidence floor the offline graph cannot meet: every turn fails review.
    let mut spec =
        GraphSpec::from_toml_str(include_str!("../graphs/conversation.default.toml")).unwrap();
    spec.policy.evidence.min_level = "L3".into();
    let path = h.0.join("strict.toml");
    std::fs::write(&path, spec.to_toml_string().unwrap()).unwrap();

    let o = h.chat(
        &["--graph", path.to_str().unwrap()],
        "/correct too early\nfirst\nsecond\n",
    );
    assert!(!o.status.success(), "unreleased turns exit nonzero");
    assert!(err(&o).contains("nothing to correct yet"));
    assert!(err(&o).contains("2 turn(s) released no answer"));
    assert!(out(&o).contains("no answer released"));
    assert!(!out(&o).contains("reviewed response"));
    let runs = h.runs();
    assert_eq!(
        runs.len(),
        2,
        "the second prompt still ran after the first failed"
    );
    assert!(runs.iter().all(|(_, events)| delivered(events) == 0));
}

const GATED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/graphs/conversation.gated.toml"
);

#[test]
fn piped_chat_lines_are_never_read_as_approvals() {
    let h = Sandbox::new();
    // Before the fix, "yes" was consumed as approval of the first answer.
    let o = h.chat(&["--graph", GATED], "hello\nyes\n");
    assert!(!o.status.success());
    assert!(err(&o).contains("abandoned, nothing released"));
    assert!(!out(&o).contains("reviewed response"));
    let runs = h.runs();
    assert_eq!(runs.len(), 2, "both lines are external turns");
    assert!(runs.iter().all(|(_, events)| delivered(events) == 0));
    assert!(runs.iter().all(|(_, events)| {
        !events.iter().any(
            |e| matches!(&e.event, Some(Event::Approval(a)) if a.decided_by.starts_with("human")),
        )
    }));
}

#[cfg(unix)]
#[test]
fn bare_graffy_opens_the_chat_composer_in_a_terminal() {
    let h = Sandbox::new();
    let driver = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/pty_drive.py");
    let output = support::command("python3")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("TERM", "xterm-256color")
        .env("GRAFFY_HOME", &h.0)
        .env("GRAFFY_MODEL_BALANCED", "ollama:fixture")
        .env("OLLAMA_API_BASE_URL", "http://127.0.0.1:1")
        .args([
            driver,
            "15",
            env!("CARGO_BIN_EXE_graffy"),
            "---",
            "expect=\x1b[?1049h",
            "expect=graffy chat",
            "expect=ready",
            "send=/quit\r",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        err(&output),
        out(&output)
    );
    assert!(
        out(&output).contains("\x1b[?1049l"),
        "chat restored the terminal"
    );
    assert!(h.runs().is_empty());
}

/// Issue #35. Approvals are only read from a terminal, so this drives the real
/// binary inside a pseudo-terminal (`tests/fixture/pty_drive.py`, python3 —
/// already required by the MCP fixture) and types what a human would.
#[cfg(unix)]
#[test]
fn a_line_typed_after_an_abandoned_approval_is_the_next_chat_message() {
    let h = Sandbox::new();
    check_abandoned_approval(&h, GATED, &["interrupt"], wire::RunStatus::Cancelled);
}

#[cfg(unix)]
#[test]
fn a_line_typed_after_an_approval_deadline_is_the_next_chat_message() {
    let h = Sandbox::new();
    let mut spec =
        GraphSpec::from_toml_str(include_str!("../graphs/conversation.gated.toml")).unwrap();
    spec.policy.budget.max_seconds = Some(3);
    let path = h.0.join("deadline.toml");
    std::fs::write(&path, spec.to_toml_string().unwrap()).unwrap();
    check_abandoned_approval(
        &h,
        path.to_str().unwrap(),
        &[],
        wire::RunStatus::BudgetExhausted,
    );
}

#[cfg(unix)]
#[test]
fn a_queued_yes_cannot_release_a_draft_before_the_payload_is_shown() {
    let h = Sandbox::new();
    let driver = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/pty_drive.py");
    let result = support::command("python3")
        .env("GRAFFY_HOME", &h.0)
        .env_remove("GRAFFY_DATA_DIR")
        .env_remove("GRAFFY_RESEARCH_TOOL")
        .args([
            driver,
            "15",
            env!("CARGO_BIN_EXE_graffy"),
            "chat",
            "--offline",
            "--graph",
            GATED,
            "---",
        ])
        .args([
            "expect=you> ",
            "send=First request\nyes\n",
            "expect=Still waiting for this decision.",
            "send=n\n",
            "expect=you> ",
            "send=Second request\ny\n",
            "expect=Still waiting for this decision.",
            "approve",
            "expect==== reviewed response ====",
            "expect=you> ",
            "send=/quit\n",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        err(&result),
        out(&result)
    );
    let runs = h.runs();
    assert_eq!(runs.len(), 2);
    assert_eq!(delivered(&runs[0].1), 0);
    assert_eq!(delivered(&runs[1].1), 1);
}

#[cfg(unix)]
fn check_abandoned_approval(
    h: &Sandbox,
    graph: &str,
    steps_at_first_gate: &[&str],
    expected_status: wire::RunStatus,
) {
    let driver = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/pty_drive.py");
    let o = support::command("python3")
        .env("GRAFFY_HOME", &h.0)
        .env("GRAFFY_CONTEXT_MAX_BYTES", "512")
        .env_remove("GRAFFY_RESEARCH_TOOL")
        .env_remove("GRAFFY_DATA_DIR")
        .args([driver, "30", env!("CARGO_BIN_EXE_graffy")])
        .args(["chat", "--offline", "--graph", graph, "---"])
        .args([
            "expect=you> ",
            "send=first\n",
            "expect=approval required at node 'release'",
        ])
        .args(steps_at_first_gate)
        .args([
            "expect=you> ",
            // Typed at the chat prompt: a message, not a late answer to the
            // gate that was abandoned. Before the fix this line vanished.
            "send=SECOND-MESSAGE\n",
            "expect=approval required at node 'release'",
            "approve",
            "expect==== reviewed response ====",
            "expect=you> ",
            "send=/quit\n",
        ])
        .output()
        .expect("python3 runs the pseudo-terminal driver");
    assert!(
        o.status.success(),
        "{}\n--- terminal transcript ---\n{}",
        err(&o),
        out(&o)
    );

    let runs = h.runs();
    assert_eq!(runs.len(), 2, "each typed line is one turn");
    let prompt = |events: &[wire::RunEvent]| {
        events.iter().find_map(|e| match &e.event {
            Some(Event::BoundaryEvent(b)) if b.actor == "human" && b.role == "prompt" => {
                Some(b.content.clone())
            }
            _ => None,
        })
    };
    let decisions = |events: &[wire::RunEvent]| -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match &e.event {
                Some(Event::BoundaryEvent(b)) if b.role == "approval_decision" => {
                    Some(b.content.clone())
                }
                _ => None,
            })
            .collect()
    };
    assert!(runs[0].1.iter().any(|e| matches!(&e.event,
        Some(Event::RunFinished(done)) if done.status == expected_status as i32)));
    assert!(decisions(&runs[0].1).is_empty());
    assert_eq!(delivered(&runs[0].1), 0);
    // The next line ran as its own turn, and only the answer typed at that
    // turn's own gate released it.
    assert_eq!(prompt(&runs[1].1).as_deref(), Some("SECOND-MESSAGE"));
    let recorded = decisions(&runs[1].1);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].len(), 6);
    assert!(out(&o).contains(&format!(
        "To approve, type {} and press Enter.",
        recorded[0]
    )));
    assert_eq!(delivered(&runs[1].1), 1);
    assert_eq!(runs[0].0.session_id, runs[1].0.session_id);
    let inputs = draft_inputs(&runs[1].1);
    assert_eq!(inputs.len(), 1);
    assert!(inputs[0].contains("human: first"));
    assert!(inputs[0].len() <= 512);
}

#[test]
fn resume_stays_on_the_sessions_graph() {
    let h = Sandbox::new();
    let first = h.chat(&["--graph", GATED], "hello\n");
    let resume = out(&first)
        .lines()
        .find(|l| l.starts_with("resume this chat:"))
        .unwrap()
        .to_owned();
    assert!(
        resume.ends_with(&format!(" --graph \"{GATED}\"")),
        "{resume}"
    );
    let session = resume.split_whitespace().nth(6).unwrap().to_owned();

    // No --graph on resume: the session's graph is restored, gate included.
    let resumed = h.chat(&["--session", &session], "again\n");
    assert!(
        err(&resumed).contains("abandoned, nothing released"),
        "{}",
        err(&resumed)
    );
    let runs = h.runs();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].0.graph_id, runs[1].0.graph_id);

    // An explicit different pin wins, and says so.
    let pinned = h.chat(
        &[
            "--session",
            &session,
            "--graph",
            "graffy.builtin.conversation",
        ],
        "third\n",
    );
    assert!(pinned.status.success(), "{}", err(&pinned));
    assert!(err(&pinned).contains("because --graph pins it"));
}

#[test]
fn routed_chat_runs_the_router_as_its_own_journaled_run() {
    let h = Sandbox::new();
    let o = h.chat(
        &["--route"],
        "hello\nwhat are the pros and cons of renting?\nhelp me decide, step by step\n/chat pros and cons, but just chat\n",
    );
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    let runs = h.runs();
    let (routing, turns): (Vec<_>, Vec<_>) = runs
        .iter()
        .partition(|(m, _)| m.run_kind == wire::RunKind::Routing as i32);
    // Four messages are four exchanges; three were routed, `/chat` skipped it.
    assert_eq!((routing.len(), turns.len()), (3, 4));
    let decision = |events: &[wire::RunEvent]| graffy_core::route::decision_from(events).unwrap();

    // 1. No phrase: the conversation floor, and the reason is said plainly.
    assert!(decision(&routing[0].1).fallback);
    // 2. One graph's phrase: that graph runs, linked to the routing run.
    let chosen = decision(&routing[1].1);
    assert_eq!(
        chosen.chosen_graph_id,
        "graffy.builtin.reasoning.decision-framework"
    );
    let routed_turn = turns
        .iter()
        .find(|(m, _)| m.routed_by_run_id == routing[1].0.run_id)
        .expect("the target run names its routing run");
    assert_eq!(routed_turn.0.graph_id, chosen.chosen_graph_id);
    assert!(out(&o).contains(
        "routing : running 'Decision Framework' because your message says \"pros and cons\""
    ));
    // 3. Two graphs' phrases: ambiguous, so nothing is guessed.
    let ambiguous = decision(&routing[2].1);
    assert!(ambiguous.fallback && ambiguous.matched.len() == 2);
    // 4. `/chat` is the human override: no routing run, plain conversation.
    let plain = turns.last().unwrap();
    assert!(plain.0.routed_by_run_id.is_empty());
    assert_eq!(plain.0.graph_id, "graffy.builtin.conversation");

    // Routing runs are not conversation turns: resuming shows four human
    // messages, not seven, and one session holds all four exchanges.
    let session = out(&o)
        .lines()
        .find_map(|l| l.strip_prefix("resume this chat: graffy chat --session "))
        .unwrap()
        .to_owned();
    assert!(session.ends_with(" --route"), "{session}");
    let id = session.strip_suffix(" --offline --route").unwrap();
    let resumed = h.chat(&["--session", id, "--route"], "");
    assert_eq!(out(&resumed).matches("human> ").count(), 4);

    // A pin and the router cannot both choose the graph.
    let both = h.chat(&["--route", "--graph", "graffy.builtin.conversation"], "");
    assert!(!both.status.success());
}

#[cfg(unix)]
#[test]
fn graphify_routing_saves_and_runs_only_the_approved_prompt() {
    let h = Sandbox::new();
    let prompt = "Summarize my field notes";
    let driver = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/pty_drive.py");
    let o = support::command("python3")
        .env("GRAFFY_HOME", &h.0)
        .env_remove("GRAFFY_RESEARCH_TOOL")
        .env_remove("GRAFFY_DATA_DIR")
        .args([
            driver,
            "20",
            env!("CARGO_BIN_EXE_graffy"),
            "chat",
            "--offline",
            "--route=graphify",
            "---",
        ])
        .args([
            "expect=you> ",
            &format!("send={prompt}\n"),
            "approve",
            "expect=you> ",
            &format!("send={prompt}\n"),
            "approve",
            "expect=you> ",
            "send=Decline this one\n",
            "expect=and press Enter.",
            "send=n\n",
            "expect=you> ",
            "send=help me decide, step by step\n",
            "expect=you> ",
            "send=pros and cons of renting\n",
            "expect=you> ",
            "send=/chat hello\n",
            "expect=you> ",
            "send=Cancel this one\n",
            "expect=and press Enter.",
            "interrupt",
            "expect=you> ",
            "send=/quit\n",
        ])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}\n{}", err(&o), out(&o));
    assert!(out(&o).contains(" --route=graphify"));
    let runs = h.runs();
    let (routes, turns): (Vec<_>, Vec<_>) = runs
        .iter()
        .partition(|(m, _)| m.run_kind == wire::RunKind::Routing as i32);
    assert_eq!((routes.len(), turns.len()), (6, 6));
    let decisions: Vec<_> = routes
        .iter()
        .filter_map(|(_, events)| graffy_core::route::decision_from(events))
        .collect();
    assert_eq!(decisions.len(), 5);
    let id = &decisions[0].chosen_graph_id;
    assert!(id.starts_with("graffy.prompt."));
    assert_eq!(decisions[1].chosen_graph_id, *id);
    for (route, decision) in routes.iter().zip(&decisions).take(2) {
        assert_eq!(decision.router, "graphify");
        assert!(!decision.fallback && decision.matched.is_empty());
        let turn = turns
            .iter()
            .find(|(m, _)| m.routed_by_run_id == route.0.run_id)
            .unwrap();
        assert_eq!(turn.0.graph_id, *id);
        assert_eq!(delivered(&turn.1), 1);
        assert!(route.1.iter().any(|e| matches!(&e.event, Some(Event::Approval(a))
            if a.decision == wire::ApprovalDecision::Approved as i32 && a.decided_by.starts_with("human"))));
    }
    assert!(decisions[2].fallback);
    assert!(routes[2].1.iter().any(|e| matches!(&e.event, Some(Event::Approval(a)) if a.decision == wire::ApprovalDecision::Rejected as i32)));
    assert!(decisions[3].fallback && decisions[3].matched.len() == 2);
    assert_eq!(
        decisions[4].chosen_graph_id,
        "graffy.builtin.reasoning.decision-framework"
    );
    assert!(routes[3..5].iter().all(|(_, events)| {
        events
            .iter()
            .all(|e| !matches!(&e.event, Some(Event::Approval(_))))
    }));
    assert!(turns[5].0.routed_by_run_id.is_empty());
    assert!(routes[5].1.iter().any(|e| matches!(&e.event, Some(Event::RunFinished(r)) if r.status == wire::RunStatus::Cancelled as i32)));

    let path = h.0.join("export.toml");
    let exported = support::command(env!("CARGO_BIN_EXE_graffy"))
        .env("GRAFFY_HOME", &h.0)
        .env_remove("GRAFFY_DATA_DIR")
        .args(["graph", "export", id, "--out"])
        .arg(&path)
        .output()
        .unwrap();
    assert!(exported.status.success(), "{}", err(&exported));
    let toml = std::fs::read_to_string(path).unwrap();
    let graph = GraphSpec::from_toml_str(&toml).unwrap();
    assert!(graph.graph.route_on.is_empty());
    assert!(toml.contains(prompt));
    let pinned = h.chat(&["--graph", id], "Here are today's notes\n");
    assert!(pinned.status.success(), "{}", err(&pinned));
    let (manifest, events) = h.runs().pop().unwrap();
    assert_eq!(manifest.graph_id, *id);
    assert!(manifest.routed_by_run_id.is_empty());
    assert_eq!(delivered(&events), 1);
}

#[test]
fn piped_graphify_messages_cannot_approve_graph_creation() {
    let h = Sandbox::new();
    let o = h.chat(&["--route=graphify"], "Collect field notes\nyes\n");
    assert!(o.status.success(), "{}", err(&o));
    let runs = h.runs();
    assert_eq!(runs.len(), 4);
    for (manifest, events) in runs {
        if manifest.run_kind == wire::RunKind::Routing as i32 {
            assert!(graffy_core::route::decision_from(&events).unwrap().fallback);
            assert!(
                events
                    .iter()
                    .all(|e| !matches!(&e.event, Some(Event::Approval(_))))
            );
        } else {
            assert_eq!(manifest.graph_id, "graffy.builtin.conversation");
            assert_eq!(delivered(&events), 1);
        }
    }
}

/// A local stand-in for a decision-model server: answers every
/// `POST /v1/systemone` with the same choice. Returns its base URL.
fn decider_fixture(choice: &'static str, confidence: f64, body_delay: Duration) -> String {
    http_fixture(body_delay, move |_| {
        format!(
            r#"{{"model":"fixture-decider-1","answers":{{"route":{{"type":"choice","choice":"{choice}","confidence":{confidence},"probabilities":{{"{choice}":{confidence}}}}}}},"usage":{{"input_tokens":50,"output_tokens":1}}}}"#
        )
    })
}

fn http_fixture(body_delay: Duration, reply: impl Fn(&[u8]) -> String + Send + 'static) -> String {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap_or(0);
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request);
                let done = text.split_once("\r\n\r\n").is_some_and(|(head, sent)| {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                        })
                        .unwrap_or(0);
                    sent.len() >= length
                });
                if done || read == 0 {
                    break;
                }
            }
            let body = reply(&request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            )
            .ok();
            std::thread::sleep(body_delay);
            stream.write_all(body.as_bytes()).ok();
        }
    });
    url
}

#[test]
fn embedding_routing_matches_meaning_and_journals_measured_similarity() {
    const DECISION: &str = "graffy.builtin.reasoning.decision-framework";
    let url = http_fixture(Duration::ZERO, |request| {
        let request = std::str::from_utf8(request).unwrap();
        let (headers, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("POST /v1/embeddings "));
        assert!(
            headers
                .to_ascii_lowercase()
                .contains("authorization: bearer test-key")
        );
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["model"], "routing-fixture");
        assert_eq!(json["encoding_format"], "float");
        let texts = json["input"].as_array().unwrap();
        assert_eq!(texts.len(), 3, "only two registered graphs opted in");
        let vectors: Vec<_> = texts
            .iter()
            .enumerate()
            .rev()
            .map(|(index, text)| {
                let vector = match text.as_str().unwrap() {
                    "Which lease fits my family?" => vec![1.0, 0.0],
                    "Fold laundry" => vec![-1.0, 0.0],
                    "Both fit equally" => vec![1.0, 1.0],
                    "Malformed vector" => vec![1.0],
                    profile if profile.starts_with("Decision Framework\n") => {
                        assert!(
                            profile.contains("Options, criteria")
                                && profile.contains("clear-thought")
                                && profile.contains("pros and cons")
                        );
                        vec![1.0, 0.0]
                    }
                    profile if profile.starts_with("Sequential Thinking\n") => vec![0.0, 1.0],
                    _ => panic!("unexpected input in embedding request"),
                };
                serde_json::json!({"index": index, "embedding": vector})
            })
            .collect();
        serde_json::json!({"model": "actual-embedding-model", "data": vectors, "usage": {"prompt_tokens": 42}}).to_string()
    });
    let endpoint = format!("{url}/v1/embeddings");
    let env = [
        ("GRAFFY_EMBEDDING_URL", endpoint.as_str()),
        ("GRAFFY_EMBEDDING_MODEL", "routing-fixture"),
        ("GRAFFY_ROUTER_MIN_SIMILARITY", "0.5"),
        ("GRAFFY_EMBEDDING_API_KEY", "test-key"),
    ];
    let h = Sandbox::new();
    let o = h.chat_env(
        &["--route=embeddings"],
        "Which lease fits my family?\nFold laundry\nBoth fit equally\n/chat private message\n",
        &env,
    );
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    assert!(out(&o).contains(&format!(
        "sent to {} for embedding",
        url.trim_start_matches("http://")
    )));
    assert!(out(&o).contains(" --route=embeddings"));
    let runs = h.runs();
    let (routes, turns): (Vec<_>, Vec<_>) = runs
        .iter()
        .partition(|(m, _)| m.run_kind == wire::RunKind::Routing as i32);
    assert_eq!((routes.len(), turns.len()), (3, 4));
    for (route, turn) in routes.iter().zip(&turns) {
        let decision = graffy_core::route::decision_from(&route.1).unwrap();
        assert_eq!(decision.router, "embeddings");
        assert_eq!(decision.min_similarity, Some(0.5));
        assert!(decision.confidence.is_none() && decision.probabilities.is_empty());
        assert_eq!(decision.decided_by_model, "actual-embedding-model");
        assert_eq!(decision.cosine_similarities.len(), 2);
        assert_eq!(
            decision.decided_at_endpoint,
            url.trim_start_matches("http://")
        );
        assert_eq!(turn.0.graph_id, decision.chosen_graph_id);
        assert_eq!(turn.0.routed_by_run_id, route.0.run_id);
        assert!(route.1.iter().any(|e| matches!(&e.event, Some(Event::ModelCall(m)) if m.purpose == "route" && m.input_tokens == 42 && m.request_sha256.len()==64)));
    }
    let first = graffy_core::route::decision_from(&routes[0].1).unwrap();
    assert_eq!(first.cosine_similarities[DECISION], 1.0);
    assert_eq!(first.chosen_graph_id, DECISION);
    assert_eq!(turns[1].0.graph_id, "graffy.builtin.conversation");
    assert_eq!(turns[2].0.graph_id, "graffy.builtin.conversation");
    assert!(out(&o).contains("below your minimum") && out(&o).contains("tied for closest"));
    assert!(turns[3].0.routed_by_run_id.is_empty());
    let bad = Sandbox::new();
    let o = bad.chat_env(&["--route=embeddings"], "Malformed vector\n", &env);
    assert!(!o.status.success());
    let runs = bad.runs();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].1.iter().any(|e| matches!(&e.event, Some(Event::RunFinished(r)) if r.status == wire::RunStatus::Failed as i32)));
    assert!(graffy_core::route::decision_from(&runs[0].1).is_none());
}

#[test]
fn embedding_routing_requires_an_explicit_endpoint_model_and_cutoff() {
    let h = Sandbox::new();
    let url = ("GRAFFY_EMBEDDING_URL", "https://example.com/v1/embeddings");
    let model = ("GRAFFY_EMBEDDING_MODEL", "sample");
    for (env, missing) in [
        (vec![], "GRAFFY_EMBEDDING_URL"),
        (vec![url], "GRAFFY_EMBEDDING_MODEL"),
        (vec![url, model], "GRAFFY_ROUTER_MIN_SIMILARITY"),
        (
            vec![url, model, ("GRAFFY_ROUTER_MIN_SIMILARITY", "NaN")],
            "GRAFFY_ROUTER_MIN_SIMILARITY",
        ),
    ] {
        let o = h.chat_env(&["--route=embeddings"], "", &env);
        assert!(
            !o.status.success() && err(&o).contains(missing),
            "{}",
            err(&o)
        );
    }
}

#[test]
fn decider_routing_follows_the_model_only_above_the_configured_threshold() {
    const DECISION: &str = "graffy.builtin.reasoning.decision-framework";
    // No trigger phrase in this message: only the decision model can route it.
    let message = "Should I rent or buy a flat?\n";

    let h = Sandbox::new();
    let url = decider_fixture(DECISION, 0.97, Duration::ZERO);
    let env = [
        ("GRAFFY_DECIDER_URL", url.as_str()),
        ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.9"),
    ];
    let o = h.chat_env(&["--route=decider"], message, &env);
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    // The human is told, before anything is sent, where messages go.
    let endpoint = url.trim_start_matches("http://");
    assert!(out(&o).contains(&format!("your message is SENT to {endpoint}")));
    assert!(out(&o).contains("chose it with confidence 0.97 (your threshold 0.90)"));
    let runs = h.runs();
    let routing = runs
        .iter()
        .find(|(m, _)| m.run_kind == wire::RunKind::Routing as i32)
        .unwrap();
    let decision = graffy_core::route::decision_from(&routing.1).unwrap();
    assert_eq!(
        (decision.router.as_str(), decision.chosen_graph_id.as_str()),
        ("decider", DECISION)
    );
    assert_eq!(decision.decided_by_model, "fixture-decider-1");
    assert_eq!(
        (decision.confidence, decision.min_confidence),
        (Some(0.97), Some(0.9))
    );
    assert!(
        runs.iter()
            .any(|(m, _)| m.graph_id == DECISION && m.routed_by_run_id == routing.0.run_id)
    );

    // The same answer under a stricter threshold is not followed.
    let h = Sandbox::new();
    let strict = [
        ("GRAFFY_DECIDER_URL", url.as_str()),
        ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.99"),
    ];
    let o = h.chat_env(&["--route=decider"], message, &strict);
    assert!(o.status.success(), "{}", err(&o));
    assert!(out(&o).contains("below your threshold 0.99"));
    assert!(h.runs().iter().all(|(m, _)| m.graph_id != DECISION));
}

/// Only the routing call uses a live model. The sandbox supplies the built-in
/// catalog and the offline invoker delivers the target graph's answer.
#[tokio::test]
#[ignore = "needs a local Strands Decider server (docs/decider.md)"]
async fn live_local_strands_decider_routes_a_chat_turn() -> anyhow::Result<()> {
    use anyhow::Context;
    #[derive(serde::Deserialize)]
    struct Health {
        status: String,
        model: String,
    }

    // Accept only a port so a configured hosted URL or API key cannot be used.
    let port = std::env::var("GRAFFY_TEST_STRANDS_PORT")
        .unwrap_or_else(|_| "8000".into())
        .parse::<std::num::NonZeroU16>()
        .context("GRAFFY_TEST_STRANDS_PORT must be a TCP port (1–65535)")?;
    let endpoint = format!("127.0.0.1:{port}");
    let url = format!("http://{endpoint}");
    let health: Health = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()?
        .get(format!("{url}/health"))
        .send()
        .await
        .with_context(|| format!("start a Strands Decider server on {endpoint} (docs/decider.md)"))?
        .error_for_status()?
        .json()
        .await?;
    assert_eq!(health.status, "ok");
    assert!(!health.model.trim().is_empty());

    let h = Sandbox::new();
    let o = h.chat_env(
        &["--route=decider"],
        "Should I rent or buy a flat?\n",
        &[
            ("GRAFFY_DECIDER_URL", &url),
            ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0"),
            ("NO_PROXY", "127.0.0.1"),
            ("no_proxy", "127.0.0.1"),
        ],
    );
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    let runs = h.runs();
    let [(router, events), (target, turns)] = runs.as_slice() else {
        anyhow::bail!(
            "expected a routing run and its target, got {} runs",
            runs.len()
        );
    };
    assert_eq!(router.run_kind, wire::RunKind::Routing as i32);
    let d = graffy_core::route::decision_from(events).context("missing routing decision")?;
    assert_eq!(d.router, "decider");
    assert_eq!(d.decided_at_endpoint, endpoint);
    assert_eq!(d.decided_by_model, health.model);
    let confidence = d.confidence.context("missing reported confidence")?;
    assert!((0.0..=1.0).contains(&confidence));
    let mut offered: BTreeSet<_> = d.considered.iter().map(String::as_str).collect();
    offered.insert("graffy.builtin.conversation");
    assert!(offered.contains(d.chosen_graph_id.as_str()));
    assert_eq!(
        d.probabilities
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        offered
    );
    assert!(d.probabilities.values().all(|p| (0.0..=1.0).contains(p)));
    let call = events
        .iter()
        .find_map(|e| match &e.event {
            Some(Event::ModelCall(c)) if c.purpose == "route" => Some(c),
            _ => None,
        })
        .context("missing routing model call")?;
    assert_eq!(call.model, health.model);
    assert_eq!(call.provider, endpoint);
    assert!(call.input_tokens > 0 && call.output_tokens > 0);
    assert_eq!(target.routed_by_run_id, router.run_id);
    assert_eq!(target.graph_id, d.chosen_graph_id);
    assert_eq!(delivered(turns), 1);
    eprintln!(
        "{} chose {} (confidence {confidence}, {} input / {} output tokens)",
        call.model, target.graph_id, call.input_tokens, call.output_tokens
    );
    Ok(())
}

#[test]
fn decider_routing_refuses_to_start_on_guessed_or_missing_configuration() {
    let h = Sandbox::new();
    let none = h.chat_env(&["--route=decider"], "hi\n", &[]);
    assert!(!none.status.success());
    assert!(err(&none).contains("GRAFFY_DECIDER_URL is not set"));

    // No threshold: graffy ships no default.
    let url = decider_fixture("graffy.builtin.conversation", 0.5, Duration::ZERO);
    let no_threshold = h.chat_env(
        &["--route=decider"],
        "hi\n",
        &[("GRAFFY_DECIDER_URL", url.as_str())],
    );
    assert!(!no_threshold.status.success());
    assert!(err(&no_threshold).contains("graffy ships no default"));

    // An unreachable decider fails the turn loudly; nothing is routed by guess.
    let dead = [
        ("GRAFFY_DECIDER_URL", "http://127.0.0.1:9"),
        ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.9"),
    ];
    let unreachable = h.chat_env(&["--route=decider"], "hi\n", &dead);
    assert!(!unreachable.status.success());
    assert!(err(&unreachable).contains("routing failed"));
    assert!(!out(&unreachable).contains("reviewed response"));
    assert!(
        h.runs()
            .iter()
            .all(|(m, _)| m.run_kind == wire::RunKind::Routing as i32)
    );
}

#[test]
fn decider_timeout_covers_the_response_body() {
    let url = decider_fixture("graffy.builtin.conversation", 0.99, Duration::from_secs(2));
    let route = |home: &Sandbox, seconds: &str| {
        home.chat_env(
            &["--route=decider"],
            "Hello\n",
            &[
                ("GRAFFY_DECIDER_URL", &url),
                ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.9"),
                ("GRAFFY_DECIDER_TIMEOUT_SECS", seconds),
            ],
        )
    };

    let home = Sandbox::new();
    let timed_out = route(&home, "1");
    assert!(!timed_out.status.success());
    let runs = home.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0.run_kind, wire::RunKind::Routing as i32);
    assert!(runs[0].1.iter().any(|event| matches!(&event.event,
        Some(Event::NodeTransition(t)) if t.note.contains("decider HTTP request timed out"))));

    let completed = route(&Sandbox::new(), "10");
    assert!(completed.status.success(), "{}", err(&completed));
    assert!(out(&completed).contains("reviewed response"));
}

#[test]
fn decider_rejects_invalid_timeouts_before_routing() {
    let home = Sandbox::new();
    for invalid in ["", "0", "-1", "1.5", "soon", "18446744073709551616"] {
        let output = home.chat_env(
            &["--route=decider"],
            "Hello\n",
            &[
                ("GRAFFY_DECIDER_URL", "http://127.0.0.1:9"),
                ("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.9"),
                ("GRAFFY_DECIDER_TIMEOUT_SECS", invalid),
            ],
        );
        assert!(!output.status.success(), "accepted {invalid:?}");
        assert!(
            err(&output).contains("GRAFFY_DECIDER_TIMEOUT_SECS must be a positive whole number"),
            "{}",
            err(&output)
        );
    }
    assert!(home.runs().is_empty());
}

#[cfg(unix)]
#[test]
fn doctor_reports_a_non_utf8_decider_timeout() {
    use std::os::unix::ffi::OsStrExt;

    let home = Sandbox::new();
    let output = support::command(env!("CARGO_BIN_EXE_graffy"))
        .arg("doctor")
        .env("GRAFFY_HOME", &home.0)
        .env_remove("GRAFFY_DATA_DIR")
        .env("GRAFFY_DECIDER_URL", "http://127.0.0.1:9")
        .env("GRAFFY_ROUTER_MIN_CONFIDENCE", "0.9")
        .env(
            "GRAFFY_DECIDER_TIMEOUT_SECS",
            std::ffi::OsStr::from_bytes(&[0xff]),
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", err(&output));
    assert!(out(&output).contains("not usable: --route=decider: GRAFFY_DECIDER_TIMEOUT_SECS"));
}

/// The text a draft node was sent, recovered from the offline echo's answer.
fn draft_inputs(events: &[wire::RunEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::IuRecorded(iu))
                if iu.attributes.get("role").map(String::as_str) == Some("draft") =>
            {
                iu.payload_text
                    .strip_prefix("[offline echo — no real model was consulted]\n")
                    .map(str::to_owned)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_chat_sends_verified_compact_history_and_records_its_source_receipts() {
    const LIMIT: usize = 2000;
    let h = Sandbox::new();
    // The offline echo repeats its whole input, so every answer is longer
    // than the last: without a policy this chat's input grows without bound.
    let mut input = String::from("RULE-OPAL: answer in metric units only\n");
    for n in 0..4 {
        input.push_str(&format!("filler question {n}\n"));
    }
    let o = h.chat_env(&[], &input, &[("GRAFFY_CONTEXT_MAX_BYTES", "2000")]);
    assert!(o.status.success(), "{}\n{}", out(&o), err(&o));
    let runs = h.runs();
    let (compactions, runs): (Vec<_>, Vec<_>) = runs
        .into_iter()
        .partition(|(m, _)| m.run_kind == wire::RunKind::Compaction as i32);
    assert_eq!(runs.len(), 5, "every message ran and released");
    assert_eq!(compactions.len(), 1);
    let (control, frames) = &compactions[0];
    let receipt = frames
        .iter()
        .find_map(|f| match &f.event {
            Some(Event::ConversationCompaction(r)) => Some(r),
            _ => None,
        })
        .unwrap();
    assert!(receipt.preserved && receipt.rendered_bytes <= LIMIT as u64);
    assert_eq!(receipt.units.len(), 8);
    assert!(
        frames
            .iter()
            .all(|f| !matches!(f.event, Some(Event::ModelCall(_) | Event::BoundaryEvent(_))))
    );
    let dictionary: std::collections::HashMap<_, _> = receipt
        .legend
        .split('\n')
        .skip(1)
        .map(|line| line.split_once('=').unwrap())
        .collect();
    assert!(!dictionary.is_empty());
    for unit in &receipt.units {
        assert_eq!(unit.source_refs.len(), 1);
        let original = runs
            .iter()
            .flat_map(|(_, events)| events)
            .find(|e| unit.source_refs[0] == format!("journal://{}/{}", e.run_id, e.seq))
            .unwrap();
        let Some(Event::IuRecorded(iu)) = &original.event else {
            panic!("expected a source IU")
        };
        assert_eq!(unit.source_iu_ids, [iu.id.as_str()]);
        let expanded = unit
            .rendered_text
            .split('\n')
            .map(|s| dictionary.get(s).copied().unwrap_or(s))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            expanded, iu.payload_text,
            "the portable receipt reconstructs the source IU"
        );

        assert_eq!(
            unit.original_sha256,
            graffy_core::exec::sha256_hex(iu.payload_text.as_bytes())
        );
    }
    assert!(runs.iter().all(|(_, events)| delivered(events) == 1));

    let mut bounded_turns = 0;
    for (_, events) in &runs {
        let inputs = draft_inputs(events);
        assert_eq!(inputs.len(), 1);
        assert!(
            inputs[0].len() <= LIMIT,
            "a draft was sent {} bytes; the limit is {LIMIT}",
            inputs[0].len()
        );
        assert!(
            inputs[0].contains("RULE-OPAL: answer in metric units only"),
            "the opening constraint was trimmed away"
        );
        // A trimmed turn says so to the model, and the journal keeps that line.
        let disclosed = events.iter().any(|e| {
            matches!(&e.event, Some(Event::IuRecorded(iu))
                if iu.attributes.get("actor").map(String::as_str) == Some("graffy")
                    && iu.payload_text.starts_with("[context policy]")
                    && iu.produced_by_compaction_id == control.run_id)
        });
        assert_eq!(disclosed, inputs[0].contains("graffy: [context policy]"));
        bounded_turns += usize::from(disclosed);
    }
    assert!(bounded_turns > 0, "the chat never grew past the limit");
    // The human is told once per trimmed turn, where warnings go.
    assert_eq!(
        err(&o)
            .matches("warning: context policy: compacted")
            .count(),
        bounded_turns
    );
    assert!(err(&o).contains("set by GRAFFY_CONTEXT_MAX_BYTES"));
}

#[test]
fn resumed_chat_pins_a_recorded_correction_or_refuses_the_turn() {
    let h = Sandbox::new();
    let correction = "Keep the unit label exactly as µm.";
    let condition = "If the blank control fluoresces, discard the measurement.";
    let filler = "padding ".repeat(75);
    let seed = h.chat(
        &[],
        &format!("Opening task\n{condition}\n/correct {correction}\n{filler}\n"),
    );
    assert!(seed.status.success(), "{}", err(&seed));
    let session = session_of(&seed);
    let resume = h.chat_env(
        &["--session", &session],
        "continue\n",
        &[("GRAFFY_CONTEXT_MAX_BYTES", "3000")],
    );
    assert!(resume.status.success(), "{}", err(&resume));
    assert!(err(&resume).contains("1 explicit correction"));
    let runs = h.runs();
    let (_, events) = runs
        .iter()
        .rfind(|(m, _)| m.run_kind != wire::RunKind::Compaction as i32)
        .unwrap();
    let inputs = draft_inputs(events);
    let [draft] = inputs.as_slice() else {
        panic!("expected one draft");
    };
    assert!(draft.len() <= 3000);
    assert!(draft.contains(condition));
    assert!(draft.contains(&format!("human: {correction}")));
    let retained: Vec<_> = events
        .iter()
        .filter_map(|e| match &e.event {
            Some(Event::IuRecorded(iu))
                if iu
                    .attributes
                    .get("source_boundary_role")
                    .is_some_and(|r| r == "correction") =>
            {
                Some(iu)
            }
            _ => None,
        })
        .collect();
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].payload_text, correction);
    assert_eq!(retained[0].attributes["role"], "boundary-history");

    let refused = h.chat_env(
        &["--session", &session],
        "continue\n",
        &[("GRAFFY_CONTEXT_MAX_BYTES", "400")],
    );
    assert!(!refused.status.success());
    assert!(
        err(&refused).contains("turn not sent") && err(&refused).contains("1 explicit correction")
    );
    assert_eq!(
        h.runs().len(),
        runs.len() + 1,
        "only the refusal receipt was added"
    );
}

#[test]
fn routed_chat_applies_the_tier_limits_of_the_graph_it_selected() {
    let home = Sandbox::new();
    let seed = home.chat(&[], "Keep measurements in centimeters.\n");
    let session = session_of(&seed);
    let output = home.chat_env(
        &["--session", &session, "--route"],
        "Hello there\nWhat are the pros and cons of renting?\n",
        &[("GRAFFY_CONTEXT_MAX_BYTES_FAST", "1")],
    );
    assert!(!output.status.success());
    assert!(out(&output).contains("running 'Decision Framework'"));
    assert!(
        err(&output).contains("turn not sent")
            && err(&output).contains("GRAFFY_CONTEXT_MAX_BYTES_FAST")
    );
    let runs = home.runs();
    assert_eq!(
        runs.iter()
            .filter(|(_, events)| delivered(events) == 1)
            .count(),
        2,
        "the seed and conversation-floor follow-up both fit"
    );
    assert!(!runs.iter().any(|(manifest, _)| manifest.graph_id == "graffy.builtin.reasoning.decision-framework"));
}

#[test]
fn invalid_tier_context_limits_stop_chat_and_are_reported_by_doctor() {
    let home = Sandbox::new();
    let key = "GRAFFY_CONTEXT_MAX_BYTES_LOCAL_REVIEW";
    for value in ["", "0", "1.5", "-5"] {
        let o = home.chat_env(&[], "hello\n", &[(key, value)]);
        assert!(
            !o.status.success()
                && err(&o).contains(&format!("{key} must be a positive whole number"))
        );
    }
    assert!(home.runs().is_empty());
    for (value, expected) in [
        ("450", "GRAFFY_CONTEXT_MAX_BYTES_LOCAL_REVIEW: 450 bytes"),
        ("0", "not usable: GRAFFY_CONTEXT_MAX_BYTES_LOCAL_REVIEW"),
    ] {
        let o = support::command(env!("CARGO_BIN_EXE_graffy"))
            .env("GRAFFY_HOME", &home.0)
            .env(key, value)
            .arg("doctor")
            .output()
            .unwrap();
        assert!(
            o.status.success() && out(&o).contains(expected),
            "{}",
            out(&o)
        );
    }
}

#[test]
fn a_turn_too_large_for_the_limit_stops_loudly_and_a_bad_limit_never_starts_a_chat() {
    let h = Sandbox::new();
    let o = h.chat_env(
        &[],
        "RULE-OPAL: answer in metric units only\nand then?\n",
        &[("GRAFFY_CONTEXT_MAX_BYTES", "60")],
    );
    assert!(!o.status.success(), "a refused turn is not a success");
    assert!(
        err(&o).contains("turn not started: context policy: turn not sent"),
        "{}",
        err(&o)
    );
    assert!(err(&o).contains("No model was called"));
    let runs = h.runs();
    assert_eq!(runs.len(), 2);
    let (_, frames) = runs
        .iter()
        .find(|(m, _)| m.run_kind == wire::RunKind::Compaction as i32)
        .unwrap();
    let signal = frames
        .iter()
        .find_map(|e| match &e.event {
            Some(Event::FailureRaised(s)) => Some(s),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        signal.mode,
        graffy_proto::mcw::v1::FailureMode::Overcompression as i32
    );
    assert_eq!(signal.implicated_iu_ids.len(), 2);
    assert!(frames.iter().any(|f| matches!(&f.event, Some(Event::EvidenceRecorded(e)) if signal.evidence_ids.contains(&e.id))));
    assert!(!frames.iter().any(|f| matches!(
        &f.event,
        Some(Event::ModelCall(_) | Event::BoundaryEvent(_))
    )));

    for bad in ["0", "lots", "-5"] {
        let o = h.chat_env(&[], "hello\n", &[("GRAFFY_CONTEXT_MAX_BYTES", bad)]);
        assert!(!o.status.success());
        assert!(
            err(&o).contains("GRAFFY_CONTEXT_MAX_BYTES must be a positive whole number"),
            "{}",
            err(&o)
        );
    }
    assert_eq!(h.runs().len(), runs.len(), "a bad limit sends nothing");
}
