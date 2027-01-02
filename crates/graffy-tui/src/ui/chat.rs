//! Conversation view (ADR-0010 step 3): composer, scrollable transcript, one
//! active turn at a time, inline approvals, and the existing step inspector
//! as optional run details.
//!
//! The view owns no execution. The caller's `start` closure runs each turn
//! (through the shared turn runner) and hands back a [`ChatReply`]; this
//! module only renders what was recorded and released. An answer's output
//! receipt is recorded after the frame that shows it has been drawn.

use std::pin::Pin;

use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, KeyEvent,
    KeyModifiers, MouseEventKind,
};
use ratatui::crossterm::execute;
use unicode_segmentation::UnicodeSegmentation;

use super::*;

const BASE: Color = Color::Rgb(13, 16, 23);
const PANEL: Color = Color::Rgb(21, 27, 38);
const EDGE: Color = Color::Rgb(63, 76, 95);
const INK: Color = Color::Rgb(226, 234, 245);
const MUTED: Color = Color::Rgb(163, 177, 199);
const CYAN: Color = Color::Rgb(94, 224, 224);
const MAGENTA: Color = Color::Rgb(239, 154, 234);
const AMBER: Color = Color::Rgb(255, 202, 117);

fn bold(color: Color) -> Style {
    Style::new().fg(color).add_modifier(Modifier::BOLD)
}

fn single_line(text: &str) -> String {
    clean(text).replace('\n', " ")
}

pub const CHAT_HELP: &str = "/chat <text>      Skip routing for one message
/correct <text>   Correct an earlier message
/session          Show the session ID and handoff command
/new              Start fresh without earlier messages
/quit             Leave chat
Run graffy sessions in your shell to find saved conversations.";

pub fn session_help(session: Option<&str>) -> String {
    match session {
        Some(id)
            if id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
        {
            format!(
                "Export this chat in your shell\ngraffy handoff {id} --json\nReview the transcript for private data before sharing."
            )
        }
        Some(id) => format!(
            "Session {}. Use graffy handoff with the quoted ID.",
            single_line(id)
        ),
        None => {
            "Send a message to start a session. Find earlier chats with graffy sessions.".into()
        }
    }
}

/// One submitted message.
pub struct ChatTurn {
    pub prompt: String,
    /// Explicit human declaration (`/correct`), never inferred from wording.
    pub correction: bool,
    /// `/chat`: the human asked for plain conversation, skipping any routing.
    pub plain: bool,
}

/// What a finished turn hands back to the view.
#[derive(Default)]
pub struct ChatReply {
    /// (honest label, content) of the released answer. `None`: nothing was
    /// released, and nothing is shown as an answer.
    pub answer: Option<(String, String)>,
    /// Plain-language notes: failed attempts, retries, warnings.
    pub notices: Vec<String>,
    /// The session after this turn, for the header.
    pub session: Option<String>,
    /// Awaited once the answer has actually been drawn; records the receipt.
    pub confirm_shown: Option<Pin<Box<dyn Future<Output = Result<()>> + Send>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Human,
    Ai,
    Note,
}

struct Entry {
    who: Who,
    label: String,
    text: String,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    None,
    Submit {
        prompt: String,
        correction: bool,
        plain: bool,
    },
    NewSession,
    Session,
    /// Stop the turn in flight.
    Cancel,
    Quit,
    /// Open the step inspector on the latest run.
    Details,
}

/// Terminal-free conversation state — everything the keys can change.
#[derive(Default)]
struct ChatState {
    entries: Vec<Entry>,
    input: String,
    /// Byte offset of the cursor in `input`, always on a grapheme-cluster
    /// boundary: what a person sees as one character, such as a joined emoji
    /// or a letter with a combining accent, is never split.
    cursor: usize,
    /// Lines scrolled up from the newest line (0 = following the bottom).
    scroll_back: u16,
    busy: bool,
    trace: Option<bool>,
    hint: Option<String>,
}

/// Recorded text is data, not terminal instructions: drop control characters
/// (escape sequences in model output must not reach the terminal).
fn clean(text: &str) -> String {
    text.replace('\t', "    ")
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect()
}

impl ChatState {
    /// The state a chat opens with: the restored transcript, then anything
    /// the human must be told before their first message is sent.
    fn opening(history: &[(String, String)], notices: &[String]) -> Self {
        let mut chat = Self::default();
        for (actor, content) in history {
            match actor.as_str() {
                "human" => chat.push(Who::Human, "you", content),
                "correction" => chat.push(Who::Human, "you · correction", content),
                _ => chat.push(Who::Ai, "graffy · earlier response", content),
            }
        }
        if !notices.is_empty() {
            chat.push(Who::Note, "note", &notices.join("\n"));
        }
        chat
    }

    fn push(&mut self, who: Who, label: &str, text: &str) {
        self.entries.push(Entry {
            who,
            label: label.to_owned(),
            text: clean(text),
        });
        self.scroll_back = 0;
    }

    /// Scroll the transcript; positive is toward older messages.
    fn scroll(&mut self, lines: i16) {
        self.scroll_back = self.scroll_back.saturating_add_signed(lines);
    }

    fn on_paste(&mut self, text: &str) {
        self.insert(&clean(&text.replace("\r\n", "\n").replace('\r', "\n")));
    }

    /// Insert text at the cursor.
    fn insert(&mut self, text: &str) {
        self.input.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    /// Byte offset of the grapheme boundary before the cursor.
    fn before_cursor(&self) -> usize {
        self.input[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    /// Byte offset of the grapheme boundary after the cursor.
    fn after_cursor(&self) -> usize {
        self.input[self.cursor..]
            .graphemes(true)
            .next()
            .map_or(self.cursor, |cluster| self.cursor + cluster.len())
    }

    fn on_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => {
                return if self.busy {
                    Action::Cancel
                } else {
                    Action::Quit
                };
            }
            KeyCode::Enter => return self.submit(),
            KeyCode::Backspace => {
                let start = self.before_cursor();
                self.input.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Delete => {
                let end = self.after_cursor();
                self.input.replace_range(self.cursor..end, "");
            }
            // Ctrl-W: delete the word before the cursor, and the spaces after it.
            KeyCode::Char('w') if ctrl => {
                let before = &self.input[..self.cursor];
                let word_end = before.trim_end_matches(char::is_whitespace).len();
                let start = before[..word_end]
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| {
                        i + before[i..].chars().next().map_or(1, char::len_utf8)
                    });
                self.input.replace_range(start..self.cursor, "");
                self.cursor = start;
            }
            KeyCode::Left => self.cursor = self.before_cursor(),
            KeyCode::Right => self.cursor = self.after_cursor(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.input.len(),
            // Scrolling needs no PageUp/PageDown key (laptop keyboards): arrows
            // move a line, Ctrl-U / Ctrl-D half a page as in vim. Plain letters
            // stay text, so j/k cannot scroll while the composer has focus.
            KeyCode::Up => self.scroll(1),
            KeyCode::Down => self.scroll(-1),
            KeyCode::Char('u') if ctrl => self.scroll(10),
            KeyCode::Char('d') if ctrl => self.scroll(-10),
            KeyCode::PageUp => self.scroll(10),
            KeyCode::PageDown => self.scroll(-10),
            KeyCode::Tab if !self.busy => return Action::Details,
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.insert(c.encode_utf8(&mut [0; 4]));
                self.hint = None;
            }
            _ => {}
        }
        Action::None
    }

    fn show_trace(&self, width: u16, height: u16) -> bool {
        self.trace.unwrap_or(width >= 104 && height >= 22)
    }

    fn toggle_trace(&mut self, width: u16, height: u16) {
        self.trace = Some(!self.show_trace(width, height));
    }

    fn submit(&mut self) -> Action {
        let text = self.input.trim().to_owned();
        if text.is_empty() {
            return Action::None;
        }
        if text == "/quit" {
            return Action::Quit;
        }
        if self.busy {
            // The draft is kept, never queued or sent behind the user's back.
            self.hint = Some(
                "still working — your draft is kept. Press Enter again when this turn \
                 finishes, or Ctrl-C to stop it."
                    .into(),
            );
            return Action::None;
        }
        self.input.clear();
        self.cursor = 0;
        self.hint = None;
        if text == "/help" {
            self.push(Who::Note, "commands", CHAT_HELP);
            return Action::None;
        }
        if text == "/session" {
            return Action::Session;
        }
        if text == "/new" {
            self.push(
                Who::Note,
                "note",
                "new conversation — earlier messages above are not carried into it",
            );
            return Action::NewSession;
        }
        let (text, plain) = match text.strip_prefix("/chat ") {
            Some(rest) => (rest.trim().to_owned(), true),
            None => (text, false),
        };
        let (prompt, correction) = match text.strip_prefix("/correct ") {
            Some(rest) => (rest.trim().to_owned(), true),
            None => (text, false),
        };
        self.push(
            Who::Human,
            if correction {
                "you · correction"
            } else {
                "you"
            },
            &prompt,
        );
        Action::Submit {
            prompt,
            correction,
            plain,
        }
    }

    /// The transcript as pre-wrapped lines. Every speaker has a glyph AND a
    /// word — never color alone.
    fn lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut out = Vec::new();
        if self.entries.iter().all(|entry| entry.who == Who::Note) && !self.busy {
            out.extend([
                Line::default(),
                Line::styled("  What are you working on?", bold(INK)),
                Line::default(),
            ]);
            for line in wrap(
                "Paste a failing test, ask for a code review, or compare two approaches. Include the code you want Graffy to see.",
                width.saturating_sub(4) as usize,
            ) {
                out.push(Line::styled(format!("  {line}"), Style::new().fg(MUTED)));
            }
            out.push(Line::default());
        }
        for entry in &self.entries {
            let (glyph, color) = match entry.who {
                Who::Human => ("▸", CYAN),
                Who::Ai => ("◂", MAGENTA),
                Who::Note => ("!", AMBER),
            };
            out.push(Line::from(Span::styled(
                format!(" {glyph} {}", single_line(&entry.label)),
                bold(color),
            )));
            for line in wrap(&entry.text, width.saturating_sub(4) as usize) {
                out.push(Line::from(vec![
                    Span::styled(" │ ", Style::new().fg(color)),
                    Span::raw(line),
                ]));
            }
            out.push(Line::default());
        }
        out
    }
}

/// Break text into lines of at most `width` cells, between any two grapheme
/// clusters. Unlike [`wrap`] it never moves or drops anything, so a position
/// in the text maps to exactly one place on screen — what a text cursor
/// needs. A cluster (a joined emoji, a letter plus accent) is measured and
/// kept whole.
fn hard_wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut cells = 0;
        for cluster in paragraph.graphemes(true) {
            let w = Span::raw(cluster).width();
            if cells + w > width && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                cells = 0;
            }
            line.push_str(cluster);
            cells += w;
        }
        out.push(line);
    }
    out
}

/// Greedy word wrap by display width; over-long words are split. A line's
/// leading indentation is kept, and repeated on its continuation lines, so
/// code and YAML in a recorded answer keep their structure.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let full_width = width.max(1);
    let cells = |s: &str| Span::raw(s.to_owned()).width();
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let body = paragraph.trim_start_matches(' ');
        // Never let indentation take more than half the line.
        let indent = " ".repeat((paragraph.len() - body.len()).min(full_width / 2));
        let width = full_width - indent.len();
        let paragraph = body;
        let first = out.len();
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let mut word = word.to_owned();
            if !line.is_empty() && cells(&line) + 1 + cells(&word) > width {
                out.push(std::mem::take(&mut line));
            }
            while cells(&word) > width {
                let mut head = String::new();
                while let Some(cluster) = word.graphemes(true).next().map(str::to_owned) {
                    if !head.is_empty() && cells(&head) + cells(&cluster) > width {
                        break;
                    }
                    head.push_str(&cluster);
                    word.drain(..cluster.len());
                }
                out.push(head);
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&word);
        }
        out.push(line);
        for line in &mut out[first..] {
            if !line.is_empty() {
                line.insert_str(0, &indent);
            }
        }
    }
    out
}

/// Approval keys inside chat. The composer invites typing, so a plain letter
/// must never decide a gate: only deliberate Ctrl chords do. Returns false
/// for keys that were ignored.
fn approval_key(key: KeyEvent, ui: &mut UiState) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('a') if ctrl => {
            respond_approval(ui, ApprovalOutcome::ApprovedInput("ctrl-a".into()))
        }
        KeyCode::Char('r') if ctrl => {
            respond_approval(ui, ApprovalOutcome::RejectedInput("ctrl-r".into()))
        }
        KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
            handle_approval_key(key.code, ui);
        }
        _ => return false,
    }
    true
}

struct ActiveTurn {
    task: tokio::task::JoinHandle<Result<ChatReply>>,
    cancellation: Cancellation,
    tap: tokio::sync::mpsc::UnboundedReceiver<wire::RunEvent>,
}

/// Run the conversation view until the user leaves.
///
/// * `spec` — the graph a turn runs on unless something else selects one;
///   shown in the header until a run says otherwise.
/// * `spec_for` — the spec of a graph id, so run details describe the graph
///   that actually executed (with routing, that differs turn by turn).
/// * `history` — the recorded visible transcript of a resumed session.
/// * `notices` — shown before any message can be sent (for example, where a
///   decision-model router sends messages).
/// * `start` — executes one turn; must go through the shared turn runner.
/// * `new_session` — the user asked for a fresh conversation (`/new`).
pub async fn run_chat<'a, S, Fut, N>(
    view: impl Into<LiveView<'a>>,
    spec_for: impl Fn(&str) -> Option<GraphSpec>,
    history: Vec<(String, String)>,
    notices: Vec<String>,
    mut session: Option<String>,
    mut start: S,
    mut new_session: N,
) -> Result<()>
where
    S: FnMut(ChatTurn, EventTap, Arc<dyn ApprovalHandler>, Cancellation) -> Fut,
    Fut: Future<Output = Result<ChatReply>> + Send + 'static,
    N: FnMut(),
{
    let (approval_tx, mut approval_rx) = tokio::sync::mpsc::unbounded_channel();
    let approvals: Arc<dyn ApprovalHandler> = Arc::new(TuiApprovalHandler { tx: approval_tx });
    let mut chat = ChatState::opening(&history, &notices);
    let mut app = AppState::default();
    let LiveView {
        spec,
        model_progress,
    } = view.into();
    let mut ui = UiState::new(View::Inspect);
    ui.model_progress = model_progress;
    let mut active: Option<ActiveTurn> = None;
    let mut confirm: Option<Pin<Box<dyn Future<Output = Result<()>> + Send>>> = None;

    let mut terminal = ratatui::init();
    // Without bracketed paste, a pasted newline would submit a half message.
    // Mouse capture gives wheel scrolling. Cost: selecting text then needs the
    // terminal's modifier (Option on macOS terminals, Shift on most others).
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableMouseCapture);
    let result: Result<()> = async {
        loop {
            // Check completion before draining. A turn finishing during the
            // drain may send its final frames just after try_recv returns.
            let finished = active.as_ref().is_some_and(|t| t.task.is_finished());
            if let Some(turn) = &mut active {
                while let Ok(frame) = turn.tap.try_recv() {
                    if let Some(wire::run_event::Event::RunStarted(manifest)) = &frame.event {
                        app = AppState::default();
                        // Seed from the graph this run names, never from an
                        // assumed one; an unknown graph is shown unseeded.
                        if let Some(running) = spec_for(&manifest.graph_id) {
                            app.seed_from_spec(&running);
                        }
                    }
                    app.apply(&frame);
                }
                while let Ok(request) = approval_rx.try_recv() {
                    ui.approval = Some(ApprovalPrompt {
                        node_id: request.node_id,
                        question: request.question,
                        scroll: 0,
                        reply: request.reply,
                    });
                }
            }
            if finished {
                let turn = active.take().expect("checked above");
                ui.approval = None;
                chat.busy = false;
                match turn.task.await {
                    Ok(Ok(reply)) => {
                        for notice in &reply.notices {
                            chat.push(Who::Note, "note", notice);
                        }
                        match reply.answer {
                            Some((label, content)) => {
                                chat.push(Who::Ai, &format!("graffy · {label}"), &content);
                                confirm = reply.confirm_shown;
                            }
                            None => {
                                chat.push(Who::Note, "note", "no answer was released for this turn")
                            }
                        }
                        if reply.session.is_some() {
                            session = reply.session;
                        }
                    }
                    Ok(Err(err)) => chat.push(
                        Who::Note,
                        "note",
                        &format!("turn failed: {err} — no answer was released"),
                    ),
                    Err(join) => chat.push(Who::Note, "note", &format!("turn crashed: {join}")),
                }
            }

            terminal.draw(|f| draw_chat(f, spec, session.as_deref(), &chat, &app, &ui))?;
            // The answer is on screen now — only now may it count as delivered.
            if let Some(shown) = confirm.take()
                && let Err(err) = shown.await
            {
                chat.push(
                    Who::Note,
                    "note",
                    &format!("warning: the delivery receipt could not be recorded: {err}"),
                );
            }

            if !event::poll(Duration::from_millis(50))? {
                continue;
            }
            let action = match event::read()? {
                TermEvent::Mouse(mouse) => {
                    let lines = match mouse.kind {
                        MouseEventKind::ScrollUp => 3,
                        MouseEventKind::ScrollDown => -3,
                        _ => 0,
                    };
                    match &mut ui.approval {
                        // With a payload on screen the wheel scrolls the payload.
                        Some(prompt) => prompt.scroll = prompt.scroll.saturating_add_signed(-lines),
                        None => chat.scroll(lines),
                    }
                    Action::None
                }
                TermEvent::Paste(text) if ui.approval.is_none() => {
                    chat.on_paste(&text);
                    Action::None
                }
                TermEvent::Key(key) if key.kind == KeyEventKind::Press => {
                    let ctrl_c = key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL);
                    if ui.approval.is_some() && !ctrl_c {
                        if !approval_key(key, &mut ui) {
                            chat.hint = Some(
                                "an approval is waiting — Ctrl-A approves, Ctrl-R rejects; \
                                 typing is paused so a keystroke cannot decide it"
                                    .into(),
                            );
                        }
                        Action::None
                    } else if key.code == KeyCode::F(2) {
                        let area = terminal.size()?;
                        chat.toggle_trace(area.width, area.height);
                        Action::None
                    } else {
                        chat.on_key(key)
                    }
                }
                _ => Action::None,
            };
            match action {
                Action::None => {}
                Action::Quit => return Ok(()),
                Action::Cancel => {
                    respond_approval(&mut ui, ApprovalOutcome::Abandoned);
                    if let Some(turn) = &active {
                        turn.cancellation.cancel();
                        chat.push(
                            Who::Note,
                            "note",
                            "stopping this turn — tool effects already performed are not undone",
                        );
                    }
                }
                Action::Session => {
                    chat.push(Who::Note, "session", &session_help(session.as_deref()))
                }
                Action::NewSession => {
                    app = AppState::default();
                    new_session();
                    session = None;
                }
                Action::Details => {
                    if app.run_id.is_empty() {
                        chat.hint = Some("no run to inspect yet — send a message first".into());
                    } else {
                        // Read-only: opening details never executes anything.
                        static_loop(&mut terminal, &app, &mut ui)?;
                    }
                }
                Action::Submit {
                    prompt,
                    correction,
                    plain,
                } => {
                    app = AppState::default();
                    ui.node_list = ListState::default();
                    ui.detail_scroll = 0;
                    let (tap_tx, tap) = tokio::sync::mpsc::unbounded_channel();
                    let cancellation = Cancellation::default();
                    let task = tokio::spawn(start(
                        ChatTurn {
                            prompt,
                            correction,
                            plain,
                        },
                        tap_tx,
                        approvals.clone(),
                        cancellation.clone(),
                    ));
                    active = Some(ActiveTurn {
                        task,
                        cancellation,
                        tap,
                    });
                    chat.busy = true;
                }
            }
        }
    }
    .await;
    let _ = execute!(
        std::io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture
    );
    ratatui::restore();

    // Leaving with a turn in flight cancels it; EOF/closed UI is never a decision.
    approval_rx.close();
    ui.approval.take();
    if let Some(turn) = active {
        turn.cancellation.cancel();
        eprintln!("Turn cancellation requested; already-started tool effects may have occurred.");
        let _ = turn.task.await;
    }
    result
}

fn trace_status(app: &AppState, busy: bool) -> &'static str {
    if !busy && app.status.is_none() {
        "incomplete"
    } else {
        status_word(app.status)
    }
}

/// What the tap has recorded for this attempt. No model text or tool payloads.
fn draw_trace(f: &mut Frame, area: Rect, app: &AppState, busy: bool) {
    let panel = Block::default()
        .borders(Borders::LEFT)
        .border_style(Style::new().fg(EDGE))
        .style(Style::new().bg(PANEL));
    let inner = panel.inner(area);
    f.render_widget(panel, area);
    let heading = |text| Line::styled(text, bold(CYAN));
    let muted = |text| Line::styled(text, Style::new().fg(MUTED));
    let mut lines = vec![heading("  RUN TRACE"), Line::default()];
    if app.run_id.is_empty() {
        lines.push(muted(if busy {
            "  Starting a turn…"
        } else {
            "  Waiting for a message"
        }));
        lines.extend([
            Line::default(),
            Line::raw("  Follow each step here."),
            Line::raw("  Tab opens run details"),
            Line::raw("  after the turn ends."),
            Line::default(),
            heading("  SHORTCUTS"),
            Line::default(),
            Line::raw("  /help      Commands"),
            Line::raw("  /session   Handoff"),
            Line::raw("  /new       Fresh chat"),
        ]);
    } else {
        let status = trace_status(app, busy);
        lines.push(Line::styled(
            format!("  {status}"),
            bold(if busy || app.status == Some(wire::RunStatus::Succeeded) {
                CYAN
            } else {
                AMBER
            }),
        ));
        lines.push(Line::default());
        // Reserve space for counters and the last tool, even on a short screen.
        let reserve = if app.tool_calls.is_empty() { 10 } else { 11 };
        let capacity = usize::from(inner.height.saturating_sub(reserve)).max(1);
        let active = app.nodes.iter().position(|row| {
            matches!(
                row.state,
                wire::NodeState::Running | wire::NodeState::AwaitingApproval
            )
        });
        let start = active
            .unwrap_or(app.nodes.len().saturating_sub(1))
            .saturating_sub(capacity - 1);
        for row in app.nodes.iter().skip(start).take(capacity) {
            let color = match row.state {
                wire::NodeState::Running | wire::NodeState::Succeeded => CYAN,
                wire::NodeState::Failed
                | wire::NodeState::AwaitingApproval
                | wire::NodeState::Cancelled => AMBER,
                _ => MUTED,
            };
            lines.push(Line::from(vec![
                Span::styled(
                    format!(
                        "  {} {:<10} ",
                        state_glyph(row.state),
                        state_word(row.state)
                    ),
                    Style::new().fg(color),
                ),
                Span::raw(single_line(&row.id)),
            ]));
        }
        if app.nodes.len() > capacity {
            lines.push(muted("  … Tab for all steps"));
        }
        lines.extend([
            Line::default(),
            Line::raw(format!("  Model calls   {}", app.model_calls)),
            Line::raw(format!(
                "  Tokens in/out {}/{}",
                app.input_tokens, app.output_tokens
            )),
            Line::raw(format!("  Tool calls    {}", app.tool_calls.len())),
        ]);
        if let Some((name, success)) = app.tool_calls.last() {
            lines.push(Line::styled(
                format!(
                    "  {} {}",
                    if *success { "OK" } else { "Failed" },
                    single_line(name)
                ),
                Style::new().fg(if *success { CYAN } else { AMBER }),
            ));
        }
        lines.push(Line::default());
        lines.push(muted("  Latest attempt · Tab details"));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_chat(
    f: &mut Frame,
    spec: &GraphSpec,
    session: Option<&str>,
    chat: &ChatState,
    app: &AppState,
    ui: &UiState,
) {
    let draft_width = f.area().width.saturating_sub(2) as usize;
    let draft: Vec<String> = hard_wrap(&format!("> {}", chat.input), draft_width);
    // Where the cursor falls: wrap only the text before it. Hard wrapping is
    // prefix-stable, so this is exact.
    let before = hard_wrap(&format!("> {}", &chat.input[..chat.cursor]), draft_width);
    let cursor_line = before.len() - 1;
    let mut cursor_col = before.last().map_or(0, |l| Span::raw(l.clone()).width());
    // At the right edge the next character starts a new line.
    let cursor_line = if cursor_col >= draft_width.max(1) && cursor_line + 1 < draft.len() {
        cursor_col = 0;
        cursor_line + 1
    } else {
        cursor_line
    };
    let composer_height = draft.len().clamp(1, 6) as u16 + 2;
    let modal_height = if ui.approval.is_some() { 10 } else { 0 };
    let [header, body, modal, composer, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(modal_height),
        Constraint::Length(composer_height),
        Constraint::Length(2),
    ])
    .areas(f.area());

    f.render_widget(
        Block::default().style(Style::new().bg(BASE).fg(INK)),
        f.area(),
    );
    let (graph, version) = if app.graph_name.is_empty() {
        (&spec.graph.name, &spec.graph.version)
    } else {
        (&app.graph_name, &app.graph_version)
    };
    let trace = chat.show_trace(f.area().width, f.area().height);
    let side = trace && body.width >= 74 && body.height >= 10;
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(" graffy chat ", bold(BASE).bg(CYAN)),
            Span::styled(
                format!("  {} v{}  ", single_line(graph), single_line(version)),
                bold(INK),
            ),
            Span::styled(
                format!(
                    "· session {}",
                    single_line(session.unwrap_or("not started"))
                ),
                Style::new().fg(MUTED),
            ),
        ]))
        .style(Style::new().bg(PANEL)),
        header,
    );

    let body = if side {
        let [transcript, panel] =
            Layout::horizontal([Constraint::Min(40), Constraint::Length(32)]).areas(body);
        draw_trace(f, panel, app, chat.busy);
        transcript
    } else {
        body
    };
    let lines = chat.lines(body.width);
    let overflow = lines.len().saturating_sub(body.height as usize);
    let back = usize::from(chat.scroll_back).min(overflow);
    let visible: Vec<_> = lines
        .into_iter()
        .skip(overflow - back)
        .take(body.height as usize)
        .collect();
    f.render_widget(Paragraph::new(visible), body);

    if ui.approval.is_some() {
        draw_modal(
            f,
            ui,
            modal,
            "Ctrl-A approve · Ctrl-R reject · ↑/↓ scroll · Ctrl-C stops the turn",
        );
    }

    // Show the window of a long draft that contains the cursor line.
    let visible = (composer_height - 2) as usize;
    let first = cursor_line
        .saturating_sub(visible.saturating_sub(1))
        .min(draft.len().saturating_sub(visible));
    let window = &draft[first..(first + visible).min(draft.len())];
    f.render_widget(
        Paragraph::new(window.join("\n")).block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(ratatui::widgets::BorderType::Rounded)
                .border_style(Style::new().fg(CYAN))
                .style(Style::new().bg(PANEL))
                .title(if chat.busy {
                    " message (a turn is running) "
                } else {
                    " message "
                }),
        ),
        composer,
    );
    if ui.approval.is_none() && composer.width > 2 && composer.height > 2 {
        f.set_cursor_position((
            composer.x + 1 + (cursor_col as u16).min(composer.width.saturating_sub(3)),
            composer.y + 1 + (cursor_line - first) as u16,
        ));
    }

    let status = match (&chat.hint, chat.busy) {
        (Some(hint), _) => format!(" {hint}"),
        (None, true) => format!(
            " working — {}",
            ui.model_progress
                .status()
                .as_deref()
                .unwrap_or(&app.novice_line)
        ),
        (None, false) if back > 0 => {
            " ready — scrolled up; scroll down to return to the newest message".into()
        }
        (None, false) => " ready".into(),
    };
    let shortcuts = if trace && !side {
        if app.run_id.is_empty() {
            " F2 hide trace · Waiting for a message".to_owned()
        } else {
            format!(
                " F2 hide · {} · Model calls {} · Tools {} · Tab details",
                trace_status(app, chat.busy),
                app.model_calls,
                app.tool_calls.len()
            )
        }
    } else {
        format!(
            " Enter send · F2 {}trace · Tab details · /help · Ctrl-C stop or quit",
            if side { "hide " } else { "" }
        )
    };
    f.render_widget(
        Paragraph::new(vec![
            Line::styled(
                single_line(&status),
                Style::new().fg(if chat.hint.is_some() { AMBER } else { CYAN }),
            ),
            Line::styled(shortcuts, Style::new().fg(MUTED)),
        ]),
        footer,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn type_text(chat: &mut ChatState, text: &str) {
        for c in text.chars() {
            assert_eq!(chat.on_key(key(KeyCode::Char(c))), Action::None);
        }
    }
    const CTRL_C: KeyEvent = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

    #[test]
    fn letters_are_text_and_enter_submits_one_turn() {
        let mut chat = ChatState::default();
        type_text(&mut chat, "quit? yes, really");
        assert_eq!(
            chat.on_key(key(KeyCode::Enter)),
            Action::Submit {
                prompt: "quit? yes, really".into(),
                correction: false,
                plain: false
            }
        );
        assert!(chat.input.is_empty());
        assert_eq!(chat.entries.len(), 1);
        // Blank input sends nothing.
        assert_eq!(chat.on_key(key(KeyCode::Enter)), Action::None);
    }

    #[test]
    fn enter_during_a_turn_keeps_the_draft_and_sends_nothing() {
        let mut chat = ChatState {
            busy: true,
            ..Default::default()
        };
        type_text(&mut chat, "next thought");
        assert_eq!(chat.on_key(key(KeyCode::Enter)), Action::None);
        assert_eq!(chat.input, "next thought");
        assert!(chat.hint.is_some());
        assert!(chat.entries.is_empty());
    }

    #[test]
    fn ctrl_c_stops_a_running_turn_and_only_quits_when_idle() {
        let mut chat = ChatState {
            busy: true,
            ..Default::default()
        };
        assert_eq!(chat.on_key(CTRL_C), Action::Cancel);
        chat.busy = false;
        assert_eq!(chat.on_key(CTRL_C), Action::Quit);
    }

    #[tokio::test]
    async fn typing_cannot_decide_an_approval_only_ctrl_chords_can() {
        let (reply, mut decision) = tokio::sync::oneshot::channel();
        let mut ui = UiState::new(View::Inspect);
        ui.approval = Some(ApprovalPrompt {
            node_id: "release".into(),
            question: "Release?".into(),
            scroll: 0,
            reply,
        });
        // A sentence typed as the modal appears contains 'a', 'r', 'q', 'y'.
        for c in "a really quick yes".chars() {
            assert!(!approval_key(key(KeyCode::Char(c)), &mut ui));
        }
        assert!(!approval_key(key(KeyCode::Enter), &mut ui));
        assert!(decision.try_recv().is_err(), "nothing was decided");
        assert!(approval_key(
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            &mut ui
        ));
        assert_eq!(
            decision.await.unwrap(),
            ApprovalOutcome::ApprovedInput("ctrl-a".into())
        );
    }

    #[test]
    fn view_names_every_speaker_in_words_and_survives_tiny_terminals() {
        let spec =
            GraphSpec::from_toml_str(include_str!("../../../../graphs/conversation.default.toml"))
                .unwrap();
        let mut chat = ChatState::default();
        chat.push(Who::Human, "you", "hello");
        chat.push(Who::Ai, "graffy · reviewed response", "hi there");
        chat.push(Who::Note, "note", "no answer was released for this turn");
        let (app, ui) = (AppState::default(), UiState::new(View::Inspect));
        let render = |width, height| {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|f| draw_chat(f, &spec, None, &chat, &app, &ui))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let screen = render(80, 24);
        for words in [
            "▸ you",
            "◂ graffy · reviewed response",
            "! note",
            "ready",
            "session not started",
        ] {
            assert!(screen.contains(words), "missing {words:?}");
        }
        // After a run on another graph, the header names that graph.
        let mut routed = AppState::default();
        routed.graph_name = "Decision Framework".into();
        routed.graph_version = "0.1.0".into();
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        terminal
            .draw(|f| draw_chat(f, &spec, Some("ses_1"), &chat, &routed, &ui))
            .unwrap();
        let header: String = terminal.backend().buffer().content[..80]
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(header.contains("Decision Framework v0.1.0"), "{header}");
        assert!(!header.contains("Default Conversation"));
        // Resize down to almost nothing: must not panic.
        for (width, height) in [(20, 6), (4, 3), (1, 1)] {
            render(width, height);
        }
    }

    #[test]
    fn trace_tracks_the_current_attempt_without_exposing_drafts_or_changing_input() {
        let spec =
            GraphSpec::from_toml_str(include_str!("../../../../graphs/conversation.default.toml"))
                .unwrap();
        let mut chat = ChatState::default();
        chat.on_paste("draft 🦀");
        chat.busy = true;
        let mut app = AppState::default();
        app.seed_from_spec(&spec);
        app.apply(&wire::RunEvent {
            run_id: "run_test".into(),
            event: Some(wire::run_event::Event::ToolCall(wire::ToolCallRecord {
                tool_name: "notes/search".into(),
                success: false,
                error: "PRIVATE ERROR".into(),
                ..Default::default()
            })),
            ..Default::default()
        });
        app.apply(&wire::RunEvent {
            run_id: "run_test".into(),
            event: Some(wire::run_event::Event::IuRecorded(
                graffy_proto::mcw::v1::InformationUnit {
                    payload_text: "PRIVATE DRAFT".into(),
                    ..Default::default()
                },
            )),
            ..Default::default()
        });
        let render = |chat: &ChatState, width, height| {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|f| draw_chat(f, &spec, None, chat, &app, &UiState::new(View::Inspect)))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let screen = render(&chat, 112, 26);
        assert!(screen.contains("RUN TRACE") && screen.contains("Failed notes/search"));
        assert!(!screen.contains("PRIVATE"));
        chat.toggle_trace(112, 26);
        assert!(!render(&chat, 112, 26).contains("RUN TRACE"));
        chat.toggle_trace(60, 14);
        assert!(render(&chat, 60, 14).contains("Tools 1"));
        assert!(render(&chat, 80, 24).contains("RUN TRACE"));
        render(&chat, 1, 1);
        assert_eq!(chat.input, "draft 🦀");
        assert_eq!(chat.cursor, chat.input.len());
        assert!(chat.busy);
    }

    #[test]
    fn busy_chat_reports_streamed_text_counts_and_clears_a_dropped_call() {
        let spec =
            GraphSpec::from_toml_str(include_str!("../../../../graphs/conversation.default.toml"))
                .unwrap();
        let chat = ChatState {
            busy: true,
            ..Default::default()
        };
        let app = AppState::default();
        let ui = UiState::new(View::Inspect);
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
        let mut screen = || {
            terminal
                .draw(|f| draw_chat(f, &spec, None, &chat, &app, &ui))
                .unwrap();
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|c| c.symbol())
                .collect::<String>()
        };
        let call = ui.model_progress.begin("verify");
        assert!(screen().contains("verify · waiting for model"));
        call.received(8);
        assert!(screen().contains("verify · 8 text bytes received"));
        drop(call);
        assert!(!screen().contains("text bytes received"));
    }

    #[test]
    fn scrolling_works_without_page_keys_and_letters_stay_text() {
        let mut chat = ChatState::default();
        chat.on_key(key(KeyCode::Up));
        chat.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
        assert_eq!(chat.scroll_back, 11);
        chat.on_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        chat.on_key(key(KeyCode::Down));
        chat.on_key(key(KeyCode::Down)); // cannot scroll below the newest line
        assert_eq!(chat.scroll_back, 0);
        type_text(&mut chat, "jk");
        assert_eq!((chat.input.as_str(), chat.scroll_back), ("jk", 0));
        // A new message always returns the view to the bottom.
        chat.scroll(7);
        chat.push(Who::Note, "note", "hi");
        assert_eq!(chat.scroll_back, 0);
    }

    #[test]
    fn opening_notices_are_on_screen_before_anything_can_be_sent() {
        let chat = ChatState::opening(
            &[("human".into(), "earlier".into())],
            &["every routed message is SENT to decider.example".into()],
        );
        assert!(chat.input.is_empty() && !chat.busy);
        let last = chat.entries.last().unwrap();
        assert_eq!(last.who, Who::Note);
        assert!(last.text.contains("SENT to decider.example"));
        let screen: String = chat
            .lines(80)
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("! note") && screen.contains("SENT to decider.example"));
    }

    #[test]
    fn the_draft_can_be_edited_anywhere_including_multibyte_text() {
        let ctrl = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        let mut chat = ChatState::default();
        type_text(&mut chat, "helo wörld");
        // Fix the typo near the start without deleting what follows.
        chat.on_key(key(KeyCode::Home));
        for _ in 0..3 {
            chat.on_key(key(KeyCode::Right));
        }
        chat.on_key(key(KeyCode::Char('l')));
        assert_eq!(chat.input, "hello wörld");
        // Left/Right and Backspace/Delete step over whole characters.
        chat.on_key(key(KeyCode::End));
        for _ in 0..3 {
            chat.on_key(key(KeyCode::Left));
        }
        chat.on_key(key(KeyCode::Backspace)); // removes 'ö' (two bytes)
        chat.on_key(key(KeyCode::Delete)); // removes 'r'
        assert_eq!(chat.input, "hello wld");
        // Moving past either end is harmless.
        chat.on_key(key(KeyCode::Home));
        chat.on_key(key(KeyCode::Left));
        chat.on_key(key(KeyCode::Backspace));
        chat.on_key(key(KeyCode::End));
        chat.on_key(key(KeyCode::Right));
        chat.on_key(key(KeyCode::Delete));
        assert_eq!(chat.input, "hello wld");
        // Ctrl-W removes the word before the cursor.
        type_text(&mut chat, "  extra ");
        chat.on_key(ctrl('w'));
        assert_eq!(chat.input, "hello wld  ");
        chat.on_key(ctrl('w'));
        assert_eq!(chat.input, "hello ");
        // Paste lands at the cursor, and sending resets it.
        chat.on_key(key(KeyCode::Home));
        chat.on_paste(">> ");
        assert_eq!(chat.input, ">> hello ");
        assert!(matches!(
            chat.on_key(key(KeyCode::Enter)),
            Action::Submit { .. }
        ));
        assert_eq!((chat.input.as_str(), chat.cursor), ("", 0));
    }

    #[test]
    fn hard_wrap_never_moves_a_character() {
        assert_eq!(hard_wrap("abcdefg", 3), ["abc", "def", "g"]);
        assert_eq!(hard_wrap("a b  c", 4), ["a b ", " c"]);
        assert_eq!(hard_wrap("one\n\ntwo", 10), ["one", "", "two"]);
        assert_eq!(hard_wrap("日本語", 4), ["日本", "語"]);
        assert_eq!(hard_wrap("", 5), [""]);
        // A joined emoji is one glyph: it moves to the next line whole, and is
        // never split into its pictographs.
        let coder = "\u{1F469}\u{200D}\u{1F4BB}";
        let cells = Span::raw(coder).width();
        let lines = hard_wrap(&format!("> aaaa{coder}"), 6 + cells);
        assert_eq!(lines, [format!("> aaaa{coder}")]);
        let lines = hard_wrap(&format!("> aaaa{coder}"), 6 + cells - 1);
        assert_eq!(lines, ["> aaaa".to_owned(), coder.to_owned()]);
        assert_eq!(wrap(&format!("{coder}{coder}"), cells), [coder, coder]);
    }

    #[test]
    fn the_cursor_treats_a_joined_emoji_or_accented_letter_as_one_character() {
        let coder = "\u{1F469}\u{200D}\u{1F4BB}";
        let accented = "e\u{301}"; // 'e' + combining acute accent
        let mut chat = ChatState::default();
        chat.on_paste(&format!("a{coder}{accented}b"));
        chat.on_key(key(KeyCode::Left)); // before 'b'
        chat.on_key(key(KeyCode::Left)); // before the accented letter, not inside it
        assert_eq!(&chat.input[chat.cursor..], format!("{accented}b"));
        chat.on_key(key(KeyCode::Backspace)); // the whole emoji goes
        assert_eq!(chat.input, format!("a{accented}b"));
        chat.on_key(key(KeyCode::Delete)); // the letter and its accent go together
        assert_eq!(chat.input, "ab");
    }

    #[test]
    fn slash_commands_are_explicit() {
        let mut chat = ChatState::default();
        type_text(&mut chat, "/correct use ZEBRA");
        assert_eq!(
            chat.on_key(key(KeyCode::Enter)),
            Action::Submit {
                prompt: "use ZEBRA".into(),
                correction: true,
                plain: false
            }
        );
        // `/chat` is the routing override, and combines with a correction.
        type_text(&mut chat, "/chat /correct pros and cons");
        assert_eq!(
            chat.on_key(key(KeyCode::Enter)),
            Action::Submit {
                prompt: "pros and cons".into(),
                correction: true,
                plain: true
            }
        );
        type_text(&mut chat, "/new");
        assert_eq!(chat.on_key(key(KeyCode::Enter)), Action::NewSession);
        // Anything else starting with '/' is an ordinary message.
        type_text(&mut chat, "/etc/hosts looks odd");
        assert!(matches!(
            chat.on_key(key(KeyCode::Enter)),
            Action::Submit {
                correction: false,
                ..
            }
        ));
    }

    #[test]
    fn paste_keeps_newlines_and_recorded_text_cannot_drive_the_terminal() {
        let mut chat = ChatState::default();
        chat.on_paste("line one\r\nline two");
        assert_eq!(chat.input, "line one\nline two");
        chat.push(Who::Ai, "graffy", "safe\x1b[2Jtext\x07");
        assert_eq!(chat.entries[0].text, "safe[2Jtext");
    }

    #[test]
    fn wrap_respects_width_including_long_and_wide_words() {
        assert_eq!(wrap("aa bb cc", 5), ["aa bb", "cc"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("one\n\ntwo", 10), ["one", "", "two"]);
        // Indentation is content: kept, and carried onto continuation lines.
        assert_eq!(wrap("    return value", 80), ["    return value"]);
        assert_eq!(wrap("  key: aa bb", 9), ["  key: aa", "  bb"]);
        assert_eq!(wrap("a  b", 80), ["a  b"]);
        assert!(wrap("          deep", 6).iter().all(|l| l.len() <= 6));
        // Wide characters take two cells each.
        assert!(
            wrap("日本語日本語", 4)
                .iter()
                .all(|l| Span::raw(l.clone()).width() <= 4)
        );
    }
}
