//! A real failed run, a passing retry, operator confirmation and a later process.
use graffy_core::{
    error::ModelError,
    exec::{
        AutoApprove, Executor, ModelInvoker, ModelRequest, ModelResponse, OfflineEcho,
        RepairFeedback, RunInput,
    },
    id::RunId,
    journal::{
        JournalReader,
        wire::{self, run_event::Event},
    },
    spec::GraphSpec,
};
use graffy_proto::mcw::v1::FailureMode;
use std::{
    path::PathBuf,
    process::{Command, Output},
};

struct Home(PathBuf);
impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("graffy-lessons-{}", RunId::generate()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_graffy"))
            .current_dir(&self.0)
            .env("GRAFFY_HOME", &self.0)
            .env_remove("GRAFFY_DATA_DIR")
            .env_remove("GRAFFY_RESEARCH_TOOL")
            .env_remove("GRAFFY_CONTEXT_MAX_BYTES")
            .args(args)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let output = self.cli(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

struct RequestRevision;
#[async_trait::async_trait]
impl ModelInvoker for RequestRevision {
    async fn complete(&self, request: &ModelRequest) -> Result<ModelResponse, ModelError> {
        let mut response = OfflineEcho.complete(request).await?;
        if request.purpose == "verify" {
            response.text =
                "REVISE — fixture-specific detail omitted\nMODE: overcompression".into();
        }
        Ok(response)
    }
}

#[tokio::test]
async fn only_a_confirmed_linked_repair_teaches_matching_future_turns() {
    let home = Home::new();
    let text = graffy_graphs::DEFAULT_CONVERSATION_TOML;
    let spec = GraphSpec::from_toml_str(text).unwrap();
    let first_path = home.0.join("first.journal");
    let retry_path = home.0.join("retry.journal");
    let executor = Executor::default();
    let first = executor
        .run(
            &spec,
            text,
            RunInput {
                prompt: "Compare the alternatives.".into(),
                ..Default::default()
            },
            &first_path,
            &RequestRevision,
            &AutoApprove,
        )
        .await
        .unwrap();
    assert_ne!(first.status, wire::RunStatus::Succeeded);
    let failure = JournalReader::read_all(&first_path)
        .unwrap()
        .into_iter()
        .find_map(|f| match f.event {
            Some(Event::FailureRaised(s)) if s.mode == FailureMode::Overcompression as i32 => {
                Some(s)
            }
            _ => None,
        })
        .unwrap();
    let retry = executor
        .run(
            &spec,
            text,
            RunInput {
                prompt: "Compare the alternatives.".into(),
                session_id: Some(first.session_id),
                attempt_group_id: Some(first.attempt_group_id),
                retry_of_run_id: Some(first.run_id),
                attempt_index: 2,
                feedback: vec![RepairFeedback {
                    failure_id: failure.id,
                    mode: FailureMode::Overcompression,
                    critique: failure.early_signal,
                    source_attempt: 1,
                }],
                ..Default::default()
            },
            &retry_path,
            &OfflineEcho,
            &AutoApprove,
        )
        .await
        .unwrap();
    assert_eq!(retry.status, wire::RunStatus::Succeeded);
    let repair = JournalReader::read_all(&retry_path)
        .unwrap()
        .into_iter()
        .find_map(|f| match f.event {
            Some(Event::RepairExecuted(r)) => Some(r),
            _ => None,
        })
        .unwrap();
    assert_eq!(repair.target_failure_resolved, None);
    let distill = ["lessons", "distill", "first.journal", "retry.journal"];
    assert!(home.ok(&distill).contains(&repair.id));
    assert!(
        !home
            .cli(&[
                "lessons",
                "distill",
                "retry.journal",
                "retry.journal",
                "--confirm",
                &repair.id
            ])
            .status
            .success()
    );
    assert!(
        !home
            .cli(&[distill.as_slice(), &["--confirm", "wrong-id"]].concat())
            .status
            .success()
    );
    assert!(home.ok(&["lessons"]).contains("No confirmed lessons"));
    let confirm = [distill.as_slice(), &["--confirm", &repair.id]].concat();
    assert!(home.ok(&confirm).contains("Confirmed lesson"));
    assert!(home.ok(&confirm).contains("already counted"));
    let listing = home.ok(&["lessons"]);
    assert!(listing.contains("Overcompression") && listing.contains("1 confirmed"));
    let journals = std::fs::read_dir(home.0.join("runs")).unwrap();
    for entry in journals {
        let events = JournalReader::read_all(&entry.unwrap().path()).unwrap();
        assert!(events.iter().any(|f|matches!(&f.event,Some(Event::LessonConfirmed(l))
            if l.repair_id==repair.id && l.failure_id==repair.triggered_by_failure_id && l.repair_ref.starts_with(&format!("journal://{}/",retry.run_id)))));
    }
    let report: serde_json::Value = serde_json::from_str(&home.ok(&["metrics", "--json"])).unwrap();
    assert_eq!(report["aggregate"]["runs"], 0);
    assert!(report["attempt_groups"].as_array().unwrap().is_empty());
    let later = home.ok(&[
        "run",
        &spec.graph.id,
        "--offline",
        "--prompt",
        "New question",
        "--journal",
        "later.journal",
    ]);
    assert!(later.contains("List the distinctions"));
    assert!(!later.contains("fixture-specific detail"));
    let events = JournalReader::read_all(&home.0.join("later.journal")).unwrap();
    assert!(events.iter().any(|f|matches!(&f.event,Some(Event::IuRecorded(iu)) if
        iu.attributes.get("role").is_some_and(|r|r=="durable-lesson") && iu.attributes.contains_key("confirmation_ref") && iu.evidence_ids.is_empty())));
    std::fs::write(
        home.0.join("changed.toml"),
        format!("{text}\n# another revision\n"),
    )
    .unwrap();
    let other = home.ok(&[
        "run",
        "changed.toml",
        "--offline",
        "--prompt",
        "New question",
    ]);
    assert!(!other.contains("List the distinctions"));
}

impl Home {
    fn chat(&self, flags: &[&str], input: &str) -> Output {
        use std::{io::Write, process::Stdio};
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_graffy"));
        let mut child = cmd
            .current_dir(&self.0)
            .env("GRAFFY_HOME", &self.0)
            .env_remove("GRAFFY_DATA_DIR")
            .env_remove("GRAFFY_CONTEXT_MAX_BYTES")
            .env_remove("GRAFFY_RESEARCH_TOOL")
            // A learned decision takes precedence before contacting an embedding service.
            .env("GRAFFY_EMBEDDING_URL", "http://127.0.0.1:1/v1/embeddings")
            .env("GRAFFY_EMBEDDING_MODEL", "unused")
            .env("GRAFFY_ROUTER_MIN_SIMILARITY", "0.5")
            .args(["chat", "--offline"])
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn journals(&self) -> Vec<(PathBuf, Vec<wire::RunEvent>)> {
        let mut paths: Vec<_> = std::fs::read_dir(self.0.join("runs"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        paths
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "journal"))
            .map(|p| {
                let events = JournalReader::read_all(&p).unwrap();
                (p, events)
            })
            .collect()
    }
}

#[test]
fn confirmed_misroutes_change_only_the_exact_message_and_eligible_revision() {
    const FLOOR: &str = "graffy.builtin.conversation";
    const DECIDE: &str = "graffy.builtin.reasoning.decision-framework";
    const PROMPT: &str = "help me decide about tomorrow";
    let home = Home::new();
    let chat = |flags: &[&str], prompt: &str| {
        let o = home.chat(flags, prompt);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        home.journals().pop().unwrap()
    };
    let (target, first) = chat(&["--route"], PROMPT);
    let Some(Event::RunStarted(target_manifest)) = &first[0].event else {
        panic!("missing manifest")
    };
    assert_eq!(target_manifest.graph_id, DECIDE);
    let (router, original) = home
        .journals()
        .into_iter()
        .find(|(_, frames)| frames[0].run_id == target_manifest.routed_by_run_id)
        .unwrap();
    let source_decision = original
        .iter()
        .find(|frame| matches!(&frame.event, Some(Event::GraphRouting(_))))
        .unwrap();
    let source_goal = original
        .iter()
        .find(|frame| matches!(&frame.event,Some(Event::IuRecorded(iu)) if iu.payload_text==PROMPT))
        .unwrap();
    let router_journal = router.to_str().unwrap();
    let target_journal = target.to_str().unwrap();
    let command = |path, preferred| home.ok(&["lessons", "reroute", path, "--to", preferred]);
    let preview = home.ok(&["lessons", "reroute", target_journal]);
    assert!(preview.contains(PROMPT) && preview.contains(DECIDE));
    assert!(home.ok(&["lessons"]).contains("No confirmed lessons"));
    assert!(
        !home
            .cli(&["lessons", "reroute", router_journal, "--to", DECIDE])
            .status
            .success()
    );
    assert!(
        !home
            .cli(&[
                "lessons",
                "reroute",
                router_journal,
                "--to",
                "graffy.builtin.router"
            ])
            .status
            .success()
    );
    home.ok(&["lessons", "reroute", target_journal, "--plain"]);
    let (receipt_path, confirmations) = home.journals().pop().unwrap();
    let receipt = confirmations
        .iter()
        .find_map(|f| match &f.event {
            Some(Event::RouteLessonConfirmed(l)) => {
                assert_eq!(
                    l.decision_ref,
                    format!(
                        "journal://{}/{}",
                        source_decision.run_id, source_decision.seq
                    )
                );
                assert_eq!(
                    l.prompt_ref,
                    format!("journal://{}/{}", source_goal.run_id, source_goal.seq)
                );
                assert_eq!(
                    l.prompt_sha256,
                    graffy_core::exec::sha256_hex(PROMPT.as_bytes())
                );
                assert_eq!(l.preferred_graph_id, FLOOR);
                Some(format!("journal://{}/{}", f.run_id, f.seq))
            }
            _ => None,
        })
        .unwrap();
    assert!(home.ok(&["lessons"]).contains(&receipt));
    assert!(
        home.ok(&["replay", receipt_path.to_str().unwrap(), "--events"])
            .contains(&source_decision.run_id)
    );
    assert!(command(router_journal, FLOOR).contains(&receipt));
    assert_eq!(home.journals().len(), 3);
    let (learned_target, learned) = chat(&["--route=embeddings"], PROMPT);
    let Some(Event::RunStarted(m)) = &learned[0].event else {
        panic!()
    };
    assert_eq!(m.graph_id, FLOOR);
    let (_, learned_route) = home
        .journals()
        .into_iter()
        .find(|(_, fs)| fs[0].run_id == m.routed_by_run_id)
        .unwrap();
    let d = graffy_core::route::decision_from(&learned_route).unwrap();
    assert_eq!(
        (d.router.as_str(), d.lesson_ref.as_str()),
        ("lesson", receipt.as_str())
    );
    assert!(
        !learned_route
            .iter()
            .any(|f| matches!(f.event, Some(Event::ModelCall(_))))
    );
    let (_, neighbor) = chat(&["--route"], "help me decide about tonight");
    assert!(matches!(&neighbor[0].event,Some(Event::RunStarted(m)) if m.graph_id==DECIDE));

    // A fresh confirmation can supersede the first. Replaying the first
    // confirmation must never move that older preference back to the front.
    let mut graph = GraphSpec::from_toml_str(graffy_graphs::DEFAULT_CONVERSATION_TOML).unwrap();
    graph.graph.id = "example.route-lesson".into();
    graph.graph.route_on = vec!["different trigger".into()];
    let path = home.0.join("custom.toml");
    let import = |graph: &GraphSpec| {
        std::fs::write(&path, graph.to_toml_string().unwrap()).unwrap();
        home.ok(&["graph", "import", path.to_str().unwrap()]);
    };
    import(&graph);
    command(learned_target.to_str().unwrap(), &graph.graph.id);
    command(router_journal, FLOOR);
    let (_, replaced) = chat(&["--route"], PROMPT);
    assert!(matches!(&replaced[0].event,Some(Event::RunStarted(m)) if m.graph_id==graph.graph.id));
    let (_, bypass) = chat(&["--route"], &format!("/chat {PROMPT}"));
    assert!(
        matches!(&bypass[0].event,Some(Event::RunStarted(m)) if m.graph_id==FLOOR && m.routed_by_run_id.is_empty())
    );
    let (_, pin) = chat(&["--graph", DECIDE], PROMPT);
    assert!(
        matches!(&pin[0].event,Some(Event::RunStarted(m)) if m.graph_id==DECIDE && m.routed_by_run_id.is_empty())
    );
    graph.graph.description.push_str(" revised");
    import(&graph);
    let (_, stale) = chat(&["--route"], PROMPT);
    assert!(matches!(&stale[0].event,Some(Event::RunStarted(m)) if m.graph_id==DECIDE));
    graph.graph.route_on.clear();
    import(&graph);
    assert!(
        !home
            .cli(&[
                "lessons",
                "reroute",
                router_journal,
                "--to",
                &graph.graph.id
            ])
            .status
            .success()
    );
    assert_eq!(JournalReader::read_all(&router).unwrap(), original);
}

#[test]
fn incomplete_or_ambiguous_routing_journals_cannot_teach_a_preference() {
    use graffy_proto::prost::Message;
    let home = Home::new();
    assert!(home.chat(&["--route"], "help me decide").status.success());
    let (_, original) = home
        .journals()
        .into_iter()
        .find(|(_, fs)| graffy_core::route::decision_from(fs).is_some())
        .unwrap();
    let path = home.0.join("invalid.journal");
    let check = |mut frames: Vec<wire::RunEvent>| {
        let mut bytes = Vec::new();
        for (i, f) in frames.iter_mut().enumerate() {
            f.seq = i as u64 + 1;
            f.encode_length_delimited(&mut bytes).unwrap();
        }
        std::fs::write(&path, bytes).unwrap();
        assert!(
            !home
                .cli(&["lessons", "reroute", path.to_str().unwrap(), "--plain"])
                .status
                .success()
        );
    };
    let mut unfinished = original.clone();
    unfinished.pop();
    check(unfinished);
    let decision = original
        .iter()
        .find(|f| matches!(f.event, Some(Event::GraphRouting(_))))
        .unwrap();
    let mut ambiguous = original.clone();
    ambiguous.insert(ambiguous.len() - 1, decision.clone());
    check(ambiguous);
    let mut failed = original;
    if let Some(Event::RunFinished(r)) = &mut failed.last_mut().unwrap().event {
        r.status = wire::RunStatus::Failed as i32;
    }
    check(failed);
    assert!(home.ok(&["lessons"]).contains("No confirmed lessons"));
}
