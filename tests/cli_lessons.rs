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
