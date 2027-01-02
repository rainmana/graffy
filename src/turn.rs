//! The shared turn runner (ADR-0010, step 1).
//!
//! One external request is one **turn**: one attempt group, with each attempt
//! its own run and journal. Plain CLI and Ratatui both drive this so identity,
//! whole-turn budgets and retry rules cannot drift between frontends. It never
//! prints and never delivers — rendering and output receipts belong to the
//! frontend that actually shows the answer.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use graffy_core::boundary::HistoryEntry;
use graffy_core::context::{self, ContextLimits};
use graffy_core::control::{Cancellation, RemainingBudget};
use graffy_core::exec::{
    ApprovalHandler, Executor, ModelInvoker, RepairFeedback, RetryReview, ReviewFingerprint,
    RunInput, RunOutcome, ToolInvoker,
};
use graffy_core::journal::{EventTap, JournalReader, wire};
use graffy_core::spec::GraphSpec;
use graffy_proto::mcw::v1::FailureMode;

/// Retry bounds belong to the whole turn. Only automatic retries check for a stalled review.
#[derive(Clone, Copy, Debug)]
pub enum RetryPolicy {
    Fixed { max_attempts: u32 },
    Auto,
}

impl RetryPolicy {
    pub fn parse(value: Option<&str>) -> anyhow::Result<Self> {
        if value == Some("auto") {
            return Ok(Self::Auto);
        }
        let value = value.unwrap_or("0");
        let retries = value
            .parse::<u32>()
            .map_err(|_| anyhow::anyhow!("--retry takes a number or 'auto', got '{value}'"))?;
        let max_attempts = retries
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("--retry is too large"))?;
        Ok(Self::Fixed { max_attempts })
    }

    pub fn max_attempts(self) -> u32 {
        match self {
            Self::Fixed { max_attempts } => max_attempts,
            Self::Auto => 4, // One initial attempt plus three retries.
        }
    }
}

/// Everything one turn needs. Owned, so a frontend can move it into a task.
pub struct Turn {
    pub spec: GraphSpec,
    pub spec_text: String,
    pub prompt: String,
    /// Explicit human declaration, never inferred from wording.
    pub correction: bool,
    /// Continue this session; `None` starts a new conversation.
    pub session: Option<String>,
    /// What the turn carries of the session so far, context policy applied.
    pub history: TurnHistory,
    pub retry_policy: RetryPolicy,
    /// Caller-chosen journal path for the first attempt only.
    pub journal: Option<PathBuf>,
    pub runs_dir: PathBuf,
    /// When the turn began — setup time (tool connection) spends budget too.
    pub started: Instant,
    pub invoker: Arc<dyn ModelInvoker>,
    pub tools: Option<Arc<dyn ToolInvoker>>,
    pub approvals: Arc<dyn ApprovalHandler>,
    pub cancellation: Cancellation,
    pub event_tap: Option<EventTap>,
    /// The routing run that selected this graph for the prompt (ADR-0012).
    pub routed_by: Option<String>,
}

/// The visible boundary history a turn carries, after the context policy
/// (ADR-0017). There is no way to hand a turn raw hydrated history: a frontend
/// has to come through [`TurnHistory::select`], so no frontend can skip the
/// policy and every attempt of a turn carries the same verified history.
pub struct TurnHistory {
    entries: Vec<HistoryEntry>,
    notice: Option<String>,
    compaction_run_id: String,
}

impl TurnHistory {
    /// A new conversation: there is no history to carry.
    pub fn none() -> Self {
        Self {
            entries: Vec::new(),
            notice: None,
            compaction_run_id: String::new(),
        }
    }

    /// Apply the context policy to a continued session's hydrated history.
    ///
    /// The selected graph's model tiers determine the common history limit.
    /// With no applicable limit, the turn carries the whole history. An error
    /// stops the target graph before it starts.
    pub async fn select(
        spec: &GraphSpec,
        prompt: &str,
        hydrated: Vec<HistoryEntry>,
        limits: &ContextLimits,
        session: Option<&str>,
        runs_dir: &std::path::Path,
    ) -> anyhow::Result<Self> {
        if let Some(limit) = limits.for_graph(spec)
            && !hydrated.is_empty()
            && context::assembled_bytes(
                prompt,
                hydrated.iter().map(HistoryEntry::actor_and_content),
            ) > limit.max_bytes
        {
            let session = session
                .ok_or_else(|| anyhow::anyhow!("cannot compact history without its session"))?;
            let (entries, notice, compaction_run_id) =
                crate::compaction::run(prompt, hydrated, limit, session, runs_dir).await?;
            return Ok(Self {
                entries,
                notice: Some(notice),
                compaction_run_id,
            });
        }
        Ok(Self {
            entries: hydrated,
            ..Self::none()
        })
    }

    /// Set when history was compacted. The frontend must show it to the
    /// human; the model and the journal are told by the selection itself.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
}

/// What a finished attempt means for the turn.
pub enum Verdict {
    /// The graph released an answer; the turn is over.
    Released,
    /// The attempt failed with a recorded repair signal; another may run.
    Retry,
}

pub struct TurnRunner {
    turn: Turn,
    continuing: bool,
    session_id: Option<String>,
    attempt_group: Option<String>,
    prior_run_id: Option<String>,
    feedback: Vec<RepairFeedback>,
    previous_review: Option<ReviewFingerprint>,
    lessons: Vec<graffy_core::exec::LessonHint>,
    tokens_spent: u64,
    usd_spent: f64,
    attempt: u32,
}

impl TurnRunner {
    pub fn new(turn: Turn) -> Self {
        Self {
            continuing: turn.session.is_some(),
            session_id: turn.session.clone(),
            turn,
            attempt_group: None,
            prior_run_id: None,
            feedback: Vec::new(),
            previous_review: None,
            lessons: Vec::new(),
            tokens_spent: 0,
            usd_spent: 0.0,
            attempt: 0,
        }
    }

    /// 1-based number of the most recent attempt (0 before the first).
    pub fn attempt_number(&self) -> u32 {
        self.attempt
    }

    pub fn max_attempts(&self) -> u32 {
        self.turn.retry_policy.max_attempts()
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Run the next attempt. `on_start(attempt, max)` fires only once the
    /// whole-turn budget check has passed, so a frontend never announces an
    /// attempt that did not start.
    pub async fn attempt(&mut self, on_start: impl FnOnce(u32, u32)) -> anyhow::Result<RunOutcome> {
        // Take one snapshot for the whole attempt group, including its retries.
        if self.attempt == 0 {
            let path = crate::db_path();
            let mut hints = Vec::new();
            if path.try_exists()? {
                let store = graffy_memory::Store::open(&path).await?;
                let sha = graffy_core::exec::sha256_hex(self.turn.spec_text.as_bytes());
                for summary in store
                    .lessons(Some((&self.turn.spec.graph.id, &sha)))
                    .await?
                {
                    hints.push(graffy_core::exec::LessonHint {
                        advice: summary.advice,
                        confirmation_ref: summary.confirmation_ref,
                    });
                }
            }
            self.lessons = hints;
        }
        let budget = &self.turn.spec.policy.budget;
        let remaining = RemainingBudget {
            tokens: budget
                .max_tokens
                .map(|cap| cap.saturating_sub(self.tokens_spent)),
            usd: budget.max_usd.map(|cap| (cap - self.usd_spent).max(0.0)),
            duration: budget.max_seconds.map(|seconds| {
                Duration::from_secs(seconds).saturating_sub(self.turn.started.elapsed())
            }),
        };
        if remaining.tokens == Some(0)
            || remaining.usd == Some(0.0)
            || remaining.duration.is_some_and(|d| d.is_zero())
        {
            anyhow::bail!("whole-turn budget exhausted; no further attempt started");
        }
        let attempt = self.attempt + 1;
        let path = match (&self.turn.journal, attempt) {
            (Some(path), 1) => path.clone(),
            _ => self
                .turn
                .runs_dir
                .join(format!("{}.journal", graffy_core::id::RunId::generate())),
        };
        on_start(attempt, self.max_attempts());
        let executor = Executor {
            tool_invoker: self.turn.tools.clone(),
            cancellation: self.turn.cancellation.clone(),
            remaining_budget: remaining,
            event_tap: self.turn.event_tap.clone(),
            ..Default::default()
        };
        let run_kind = if attempt > 1 {
            wire::RunKind::AutomaticRetry
        } else if self.continuing {
            wire::RunKind::ExternalFollowup
        } else {
            wire::RunKind::InitialAttempt
        };
        let outcome = executor
            .run(
                &self.turn.spec,
                &self.turn.spec_text,
                RunInput {
                    prompt: self.turn.prompt.clone(),
                    is_correction: self.turn.correction,
                    session_id: self.session_id.clone(),
                    feedback: std::mem::take(&mut self.feedback),
                    attempt_group_id: self.attempt_group.clone(),
                    attempt_index: attempt,
                    retry_of_run_id: self.prior_run_id.clone(),
                    routed_by_run_id: self.turn.routed_by.clone(),
                    run_kind: run_kind as i32,
                    previous_review: self.previous_review.take(),
                    prior_boundary: self.turn.history.entries.clone(),
                    compaction_run_id: self.turn.history.compaction_run_id.clone(),
                    lessons: self.lessons.clone(),
                },
                &path,
                self.turn.invoker.as_ref(),
                self.turn.approvals.as_ref(),
            )
            .await?;
        self.attempt = attempt;
        self.session_id = Some(outcome.session_id.clone());
        self.attempt_group = Some(outcome.attempt_group_id.clone());
        self.prior_run_id = Some(outcome.run_id.clone());
        self.tokens_spent = self
            .tokens_spent
            .saturating_add(outcome.input_tokens)
            .saturating_add(outcome.output_tokens);
        self.usd_spent += outcome.total_usd;
        Ok(outcome)
    }

    /// Decide what the attempt just returned by [`Self::attempt`] means.
    /// Errors are the honest ends of a turn that released nothing.
    pub fn verdict(&mut self, outcome: &RunOutcome) -> anyhow::Result<Verdict> {
        let status = outcome.status;
        if status == wire::RunStatus::Succeeded {
            return Ok(Verdict::Released);
        }
        if matches!(
            status,
            wire::RunStatus::Cancelled | wire::RunStatus::BudgetExhausted
        ) || self.attempt >= self.max_attempts()
            || matches!(outcome.retry_review, RetryReview::Repeated)
        {
            anyhow::bail!("run ended {status:?}; no answer released");
        }
        // The cap decides the final allowed attempt, even if its review also repeats.
        if matches!(self.turn.retry_policy, RetryPolicy::Auto)
            && self.attempt + 1 < self.max_attempts()
            && let RetryReview::Rejected(pair) = &outcome.retry_review
        {
            self.previous_review = Some(pair.clone());
        }
        match harvest_feedback(&outcome.journal_path, self.attempt) {
            Some(item) => {
                self.feedback = vec![item];
                Ok(Verdict::Retry)
            }
            None => {
                anyhow::bail!("run ended {status:?} with no repair signal; no further attempts")
            }
        }
    }
}

/// Pull the most recent failure signal out of a journal — judge-named modes
/// preferred over Unspecified — as the next attempt's repair context.
fn harvest_feedback(journal_path: &std::path::Path, attempt: u32) -> Option<RepairFeedback> {
    let events = JournalReader::read_all(journal_path).ok()?;
    let mut last_any = None;
    let mut last_named = None;
    for ev in &events {
        if let Some(wire::run_event::Event::FailureRaised(f)) = &ev.event {
            last_any = Some(f);
            if f.mode != FailureMode::Unspecified as i32 {
                last_named = Some(f);
            }
        }
    }
    let f = last_named.or(last_any)?;
    Some(RepairFeedback {
        failure_id: f.id.clone(),
        mode: FailureMode::try_from(f.mode).unwrap_or(FailureMode::Unspecified),
        critique: f.early_signal.clone(),
        source_attempt: attempt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use graffy_core::error::ModelError;
    use graffy_core::exec::{AutoApprove, ModelRequest, ModelResponse, OfflineEcho};
    use std::sync::Mutex;

    const CONSTRAINT: &str = "Standing rule: every answer must be in metric units.";

    fn temp_runs() -> PathBuf {
        std::env::temp_dir().join(graffy_core::id::RunId::generate().to_string())
    }

    /// The offline echo, remembering every draft prompt it was handed.
    #[derive(Default)]
    struct RecordingEcho(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl ModelInvoker for RecordingEcho {
        async fn complete(&self, request: &ModelRequest) -> Result<ModelResponse, ModelError> {
            if request.purpose == "draft" {
                self.0.lock().unwrap().push(request.prompt.clone());
            }
            OfflineEcho.complete(request).await
        }
    }

    /// The built-in conversation graph with its token budget set to `max_tokens`.
    fn conversation(max_tokens: u64) -> (GraphSpec, String) {
        let mut spec = GraphSpec::from_toml_str(graffy_graphs::DEFAULT_CONVERSATION_TOML).unwrap();
        spec.policy.budget.max_tokens = Some(max_tokens);
        let text = spec.to_toml_string().unwrap();
        (spec, text)
    }

    fn entry(actor: &'static str, content: impl Into<String>) -> HistoryEntry {
        HistoryEntry {
            source_refs: Vec::new(),
            source_iu_ids: Vec::new(),
            actor,
            content: content.into(),
            role: graffy_core::boundary::BoundaryRole::Unknown,
        }
    }

    /// A session that opened with a constraint and ran eight more exchanges.
    fn long_session() -> Vec<HistoryEntry> {
        let mut history = vec![
            entry("human", CONSTRAINT),
            entry("ai", "Understood: metric only."),
        ];
        for n in 0..8 {
            history.push(entry("human", format!("question-{n} about distances")));
            history.push(entry(
                "ai",
                format!(
                    "answer-{n}\nIf the reference changes, the measurement is invalid. {}",
                    "Calibration. ".repeat(40)
                ),
            ));
        }
        history
    }

    fn turn(
        spec: &GraphSpec,
        spec_text: &str,
        prompt: &str,
        history: TurnHistory,
        invoker: Arc<dyn ModelInvoker>,
        runs_dir: &std::path::Path,
    ) -> Turn {
        Turn {
            spec: spec.clone(),
            spec_text: spec_text.to_owned(),
            prompt: prompt.to_owned(),
            correction: false,
            session: Some("ses_context_policy".to_owned()),
            history,
            retry_policy: RetryPolicy::Fixed { max_attempts: 1 },
            journal: None,
            runs_dir: runs_dir.to_owned(),
            started: Instant::now(),
            invoker,
            tools: None,
            approvals: Arc::new(AutoApprove),
            cancellation: Cancellation::default(),
            event_tap: None,
            routed_by: None,
        }
    }

    #[tokio::test]
    async fn a_long_session_turn_is_bounded_disclosed_and_keeps_the_opening_constraint() {
        // 8000 tokens shared by the graph's two model-calling nodes (draft,
        // verify) is a 4000-byte input limit. No human override is set.
        let (spec, spec_text) = conversation(8_000);
        let limit = context::ContextLimit::from_graph(&spec).unwrap();
        assert_eq!(limit.max_bytes, 4_000);
        let hydrated = long_session();
        let whole: usize = hydrated
            .iter()
            .map(|e| e.actor.len() + e.content.len())
            .sum();
        assert!(whole as u64 > limit.max_bytes, "the session must not fit");

        let prompt = "how far is the moon?";
        let runs_dir = temp_runs();
        let history = TurnHistory::select(
            &spec,
            prompt,
            hydrated,
            &ContextLimits::default(),
            Some("ses_context_policy"),
            &runs_dir,
        )
        .await
        .unwrap();
        let notice = history.notice().expect("the human is told").to_owned();
        assert!(notice.contains("verified exact reconstruction"), "{notice}");
        assert!(notice.contains("8000-token budget"), "{notice}");

        let invoker = Arc::new(RecordingEcho::default());
        let mut runner = TurnRunner::new(turn(
            &spec,
            &spec_text,
            prompt,
            history,
            invoker.clone(),
            &runs_dir,
        ));
        let outcome = runner.attempt(|_, _| {}).await.unwrap();
        assert_eq!(outcome.status, wire::RunStatus::Succeeded);

        // What the model was actually sent stays under the limit...
        let drafts = invoker.0.lock().unwrap().clone();
        assert_eq!(drafts.len(), 1);
        let sent = &drafts[0];
        assert!(
            sent.len() as u64 <= limit.max_bytes,
            "sent {} bytes over a {}-byte limit",
            sent.len(),
            limit.max_bytes
        );
        assert!(sent.contains(CONSTRAINT));
        assert!(sent.contains("question-0") && sent.contains("answer-7"));
        assert!(sent.contains("If the reference changes, the measurement is invalid."));
        assert!(sent.contains("graffy: [context policy]") && sent.ends_with(prompt));

        // The journal records the same selection, disclosure included.
        let history_actors: Vec<String> = JournalReader::read_all(&outcome.journal_path)
            .unwrap()
            .iter()
            .filter_map(|event| match &event.event {
                Some(wire::run_event::Event::IuRecorded(iu))
                    if iu.attributes.get("role").map(String::as_str)
                        == Some("boundary-history") =>
                {
                    iu.attributes.get("actor").cloned()
                }
                _ => None,
            })
            .collect();
        assert_eq!(history_actors[..2], [context::POLICY_ACTOR, "human"]);
        assert_eq!(history_actors.len(), 1 + long_session().len());
        std::fs::remove_dir_all(&runs_dir).ok();
    }

    #[tokio::test]
    async fn a_turn_that_cannot_keep_the_opening_constraint_is_refused_before_any_model_call() {
        let (spec, _) = conversation(8_000);
        let runs_dir = temp_runs();
        let error = TurnHistory::select(
            &spec,
            "next",
            long_session(),
            &ContextLimits {
                global: Some(200),
                ..Default::default()
            },
            Some("ses_context_policy"),
            &runs_dir,
        )
        .await
        .err()
        .expect("200 bytes cannot hold the request, the opening turn and the notice");
        let message = error.to_string();
        assert!(message.contains("turn not sent"), "{message}");
        assert!(message.contains("GRAFFY_CONTEXT_MAX_BYTES"), "{message}");
        std::fs::remove_dir_all(runs_dir).unwrap();
    }

    #[test]
    fn each_model_tier_falls_back_independently_and_custom_tiers_can_widen_the_limit() {
        let (mut spec, _) = conversation(2_000);
        let mut limits = ContextLimits::default();
        limits.by_tier.insert("BALANCED".into(), 5_000);
        limits.by_tier.insert("FAST".into(), 1);
        // A frontier revision still needs the graph-derived 1,000-byte share.
        assert_eq!(limits.for_graph(&spec).unwrap().max_bytes, 1_000);
        limits.global = Some(800);
        assert_eq!(limits.for_graph(&spec).unwrap().max_bytes, 800);
        spec.policy.routing.on_quality_fail = Some("halt".into());
        assert_eq!(limits.for_graph(&spec).unwrap().max_bytes, 5_000);
        // A pass-only edge cannot escalate its target, even with a ladder.
        spec.policy.routing.on_quality_fail = Some("escalate".into());
        spec.edges
            .iter_mut()
            .find(|edge| edge.from == "verify" && edge.to == "draft")
            .unwrap()
            .when = Some("verdict == 'pass'".into());
        assert_eq!(limits.for_graph(&spec).unwrap().max_bytes, 5_000);
        // Undeclared model tiers use balanced. Custom tiers outside the ladder
        // have only their own limit, even on an unbudgeted graph.
        spec.policy.budget.max_tokens = None;
        limits.global = None;
        for node in &mut spec.nodes {
            node.model_tier = (node.kind == "verify").then(|| "local_review".into());
        }
        limits.by_tier.insert("LOCAL_REVIEW".into(), 600);
        assert_eq!(limits.for_graph(&spec).unwrap().max_bytes, 600);
        spec.nodes.retain(|n| n.kind == "intake");
        assert!(limits.for_graph(&spec).is_none());
    }

    #[tokio::test]
    async fn an_escalated_draft_receives_the_same_history_sized_for_its_tier() {
        #[derive(Default)]
        struct ReviseOnce(Mutex<Vec<ModelRequest>>);

        #[async_trait::async_trait]
        impl ModelInvoker for ReviseOnce {
            async fn complete(&self, request: &ModelRequest) -> Result<ModelResponse, ModelError> {
                let mut answer = OfflineEcho.complete(request).await?;
                let mut requests = self.0.lock().unwrap();
                if request.purpose == "verify" && !requests.iter().any(|r| r.purpose == "verify") {
                    answer.text = "REVISE: try again".into();
                }
                requests.push(request.clone());
                Ok(answer)
            }
        }

        let (spec, spec_text) = conversation(100_000);
        let limits = ContextLimits {
            global: Some(25_000),
            by_tier: [("FRONTIER".into(), 1_600)].into(),
        };
        let mut prior = long_session();
        prior[8].role = graffy_core::boundary::BoundaryRole::Correction;
        prior[8].content = "Keep all lengths in µm.".into();
        let runs_dir = temp_runs();
        let history = TurnHistory::select(
            &spec,
            "distance?",
            prior,
            &limits,
            Some("ses_context_policy"),
            &runs_dir,
        )
        .await
        .unwrap();
        assert!(
            history
                .notice()
                .unwrap()
                .contains("GRAFFY_CONTEXT_MAX_BYTES_FRONTIER")
        );
        let invoker = ReviseOnce::default();
        let journal =
            std::env::temp_dir().join(format!("{}.journal", graffy_core::id::RunId::generate()));
        let outcome = Executor::default()
            .run(
                &spec,
                &spec_text,
                RunInput {
                    prompt: "distance?".into(),
                    prior_boundary: history.entries,
                    ..Default::default()
                },
                &journal,
                &invoker,
                &AutoApprove,
            )
            .await
            .unwrap();
        assert_eq!(outcome.status, wire::RunStatus::Succeeded);
        let requests = invoker.0.lock().unwrap();
        let drafts: Vec<_> = requests.iter().filter(|r| r.purpose == "draft").collect();
        assert_eq!(
            drafts.iter().map(|r| r.tier.as_str()).collect::<Vec<_>>(),
            ["balanced", "frontier"]
        );
        let selected = &drafts[0].prompt;
        assert!(selected.len() <= 1_600);
        assert!(selected.contains("GRAFFY_CONTEXT_MAX_BYTES_FRONTIER"));
        assert!(selected.contains(CONSTRAINT) && selected.contains("Keep all lengths in µm."));
        assert!(drafts[1].prompt.starts_with(selected));
        std::fs::remove_file(journal).unwrap();
        std::fs::remove_dir_all(runs_dir).unwrap();
    }

    #[tokio::test]
    async fn a_session_that_fits_and_a_graph_without_a_budget_carry_history_whole() {
        let (mut spec, _) = conversation(200_000);
        let short = vec![entry("human", CONSTRAINT), entry("ai", "Understood.")];
        let runs_dir = temp_runs();
        let fits = TurnHistory::select(
            &spec,
            "next",
            short.clone(),
            &ContextLimits::default(),
            Some("ses_context_policy"),
            &runs_dir,
        )
        .await
        .unwrap();
        assert_eq!(fits.entries, short);
        assert!(fits.notice().is_none());

        // No budget, no override: graffy knows of no limit and invents none.
        spec.policy.budget.max_tokens = None;
        let unbounded = TurnHistory::select(
            &spec,
            "next",
            long_session(),
            &ContextLimits::default(),
            Some("ses_context_policy"),
            &runs_dir,
        )
        .await
        .unwrap();
        assert_eq!(unbounded.entries.len(), long_session().len());
        assert!(!runs_dir.exists());
        assert!(unbounded.notice().is_none());
    }
}
