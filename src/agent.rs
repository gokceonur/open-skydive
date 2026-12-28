//! The agent loop.
//!
//! One turn = newest frames from the live feed (+ anything the user said)
//! → streamed model response → each tool call executed the moment it is
//! complete, while the model keeps streaming the rest. The model request runs
//! on a worker thread so a stop, a takeover or new direction from the user is
//! handled instantly, even mid-response.

use crate::capture::{Frame, LiveFeed};
use crate::config::{Config, CoordinateSpace, ModelConfig, ToolProtocol};
use crate::control::{button_from, Controller, Interrupted};
use crate::guard::{self, Verdict};
use crate::llm::{self, ChatModel, Flow, Message, Part, Request, StreamEvent, ToolCall, ToolSpec, Turn};
use crate::{ax, mcp, skills};
use crate::shared::{Annotation, Caption, FeedKind, Mark, Review, Ripple, Shared, Status};
use crate::tools::{self, Action, AnnotateKind};
use crate::transcript::Transcript;
use crate::usage::Usage;
use anyhow::Result;
use crossbeam_channel::{select, Receiver, Sender};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod live;
#[cfg(target_os = "linux")]
mod linux_apps;

#[derive(Debug, Clone)]
pub enum AgentCmd {
    /// Text from the user (typed, or a transcribed voice phrase).
    Message(String),
    /// A task from another app (MCP): always goes to the model, whose steps
    /// pass the guard; never run as an instant command. Only the Unix
    /// socket bridge sends it.
    #[cfg_attr(not(unix), allow(dead_code))]
    FromApp(String),
    Stop,
    /// Continue after a takeover.
    Resume,
    ApproveReview,
    CancelReview,
    /// Forget the conversation.
    NewSession,
    /// A chat message: answer in text only, no screen and no computer use.
    Chat(String),
    /// Reopen a past conversation (a transcript file) to continue it.
    OpenSession(std::path::PathBuf),
    /// Start (true) or end (false) a live session with a realtime model:
    /// screen video and microphone audio stream straight to the model.
    Live(bool),
}

/// How a click result says it was a press through Accessibility.
pub(crate) const PRESSED: &str = "(pressed without moving the pointer)";

/// Messages kept in context (older ones are dropped, the task is kept).
const HISTORY_TAIL: usize = 30;
/// Most model calls for one chat reply when it uses skills/MCP tools.
const CHAT_TOOL_ROUNDS: usize = 8;
/// A "Reply" or "Comment" click this soon after the agent typed posts
/// what it typed.
const TYPED_POSTS_WITHIN: Duration = Duration::from_secs(600);

enum Ev {
    Text(String),
    Thinking(String),
    Call(ToolCall),
    Done(Result<Turn>, Box<dyn ChatModel>),
    /// The call failed for a passing reason and is tried again: the note.
    Retry(String),
    /// Still waiting to try again (lets the worker see the turn has ended).
    Waiting,
}

/// What an executed action means for the rest of the turn.
#[derive(PartialEq)]
enum After {
    Continue,
    /// Task finished.
    Finish,
    /// Waiting for the user's answer.
    WaitUser,
    /// The user stopped or took over.
    Interrupt,
}

enum ReviewOutcome {
    Approved,
    Cancelled,
    Stopped,
}

pub struct Agent {
    shared: Arc<Shared>,
    feed: Arc<LiveFeed>,
    usage: Arc<Usage>,
    rx: Receiver<AgentCmd>,
    history: Vec<Message>,
    pending: Vec<String>,
    /// How the last click was done ("press" or "pointer"), for timings.
    last_via: Option<&'static str>,
    /// The element last pressed through Accessibility, and when: a second
    /// click on it soon after means the press didn't take, so it gets a
    /// real pointer click.
    last_press: Option<(ax::Element, Instant)>,
    /// Where the last click landed (screen points).
    last_clicked: Option<(i32, i32)>,
    /// Recent clicks that changed nothing, where they landed.
    dead_spots: Vec<((i32, i32), Instant)>,
    /// The last instant command and when it ran (for "again").
    last_instant: Option<(Instant, crate::instant::Cmd)>,
    transcript: Transcript,
    ctl: Option<Controller>,
    brain: Option<(String, Box<dyn ChatModel>)>,
    eyes: Option<(String, Box<dyn ChatModel>)>,
    /// Coordinate convention + frame size for the turn being executed.
    coord_space: CoordinateSpace,
    frame_size: (u32, u32),
    last_turn_at: Instant,
    last_input_at: Option<Instant>,
    /// Native tool calling failed on this server: use Hermes tags instead.
    force_hermes: bool,
    /// Re-sending a turn after a protocol switch: don't echo the user's
    /// text into the feed/transcript a second time.
    replaying: bool,
    /// A reply was already shown/spoken in this task, so `done` needn't
    /// repeat it.
    replied: bool,
    /// The user hung up the live call while an action was waiting (the
    /// review loop read the `Live(false)`): the call ends after it.
    hangup: bool,
    /// The browser the agent last opened, for web pages opened after it.
    browser: Option<String>,
    /// Recent open/quit actions, to stop the model repeating one in a loop.
    repeats: Repeats,
    /// A click refused because something else was at its point: the
    /// same click again goes through (the model looked and insists).
    refused_click: Option<((i32, i32), String)>,
    /// The user gave an OK for the action now running: don't ask twice.
    confirmed: bool,
    /// When the agent last typed text: a "Reply" or "Comment" click after
    /// it posts that text.
    typed_at: Option<Instant>,
    /// The command line typed into the focused terminal since its last
    /// Enter: what the terminal guard checks when Enter (or a typed
    /// newline) runs it.
    term_line: guard::TermLine,
    /// The terminal `term_line` belongs to: when a different terminal is
    /// focused, the line is reset before it is touched again.
    term_app: Option<String>,
    /// The terminal the agent opened itself (see `track_terminal`), for
    /// desktops the compositor can't be asked: what the terminal guard
    /// falls back to when `focused_class` is None. Kept across clicks;
    /// cleared when the agent opens, quits or emails something else, or a
    /// new task starts.
    opened_terminal: Option<String>,
    /// In a live call: the microphone and the way to the model. While a
    /// review card waits the call's loop stands still, so the wait itself
    /// passes the microphone on, or the model would not hear the answer.
    live_ears: Option<LiveEars>,
    /// What the user said to the review card that just closed ([`Agent::card_note`]).
    card_talk: Vec<String>,
    /// The sentence that approved the last review card by voice, if one did.
    card_answer: Option<String>,
    /// How a server's tool answered the call that just ran, when it got
    /// as far as an answer. The live call takes this (see `Refusal` in
    /// `live.rs`). After an error it refuses the app's own keys, typing
    /// and clicks until the user speaks again.
    ///
    /// Nothing is noted for a call that never reached the server or was
    /// not waited for: the user refused its review card, or stopped. Such
    /// a call did nothing, and must not count as a tool that went well.
    pub(crate) server_answer: Option<ServerAnswer>,
    /// How much later than usual the user's words are written down in the
    /// live call that is on (`realtime::apart::later`). Set when the call
    /// begins, from the settings it began with: a change of the settings in
    /// the middle of a call does not shorten what a review card waits.
    pub(crate) heard_later: Duration,
    /// Until when live calls do not hear the user apart, though the
    /// settings ask for it: the connections that only listen did not open
    /// (see `live::APART_OFF_FOR`).
    pub(crate) apart_off_until: Option<Instant>,
    /// When the microphone last carried a voice while the card that is up
    /// counted down: a "no" may be on its way.
    card_voice: Option<Instant>,
    /// When a tool that acts last ran, or may have run (see
    /// [`may_have_acted`]). It is noted in [`Agent::noting_a_deed`]. What
    /// runs a tool takes a [`Noted`] from there, so the live loop, the
    /// turn-based agent and the chat all go through it. (The continuous
    /// scroll does not: the live loop starts it itself, and it sends
    /// nothing.) And it is kept here and not with a live call. A call
    /// that dropped is made again with a model that knows nothing of the
    /// deed, and a message that is typed while it waits is carried out
    /// by the chat (see `live::Promised`).
    deed_at: Option<Instant>,
    /// Whether the tool call that ran last acted, or may have.
    acted: bool,
    /// Whether the tool call that runs acts by hand: on the screen or on
    /// other programs. Set where the call is parsed.
    by_hand: bool,
    /// Whether the server's tool that runs is marked as one that only
    /// reads. Set where the tool is found, right before it runs. `None`:
    /// no server's tool runs.
    served_reads: Option<bool>,
}

/// The microphone of a live call (samples and their rate) and the way to
/// the model.
type LiveEars = (Receiver<(Vec<f32>, u32)>, crossbeam_channel::Sender<crate::realtime::Input>);

/// Opening or quitting the same thing again and again is a loop: the model
/// didn't see the effect yet. The third identical one within the window is
/// refused with a note to look at the screen instead.
#[derive(Default)]
struct Repeats {
    seen: std::collections::VecDeque<(String, Instant)>,
    /// What each open/compose was for and when, for the quick check.
    intents: Vec<(String, Instant)>,
    /// The user's latest words, to tell whether they named an app.
    said: String,
}

impl Repeats {
    const WINDOW: Duration = Duration::from_secs(30);
    const ALLOWED: usize = 2;

    /// Record `key` at `now`; false if it already ran `ALLOWED` times
    /// within the window (and so shouldn't run again).
    fn allow(&mut self, key: &str, now: Instant) -> bool {
        self.seen.retain(|(_, t)| now.duration_since(*t) < Self::WINDOW);
        let times = self.seen.iter().filter(|(k, _)| k == key).count();
        if times >= Self::ALLOWED {
            return false;
        }
        self.seen.push_back((key.to_string(), now));
        true
    }

    /// The same thing opened again this soon is a duplicate, however the
    /// model worded it: calls queued while the first was still running,
    /// or a draft rewritten for the same person.
    const QUICK: Duration = Duration::from_secs(12);

    /// What an action opens, for the quick check (None: not an opener).
    fn intent(action: &Action) -> Option<String> {
        let norm = |s: &str| s.trim().to_lowercase();
        Some(match action {
            Action::ComposeEmail { to, .. } => format!("compose {}", norm(to).replace(' ', "")),
            Action::OpenUrl { url, .. } => {
                let u = norm(url);
                let u = u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
                format!("url {}", u.trim_end_matches('/'))
            }
            Action::OpenApp { name } => format!("app {}", norm(name)),
            Action::QuitApp { name } => format!("quit {}", norm(name)),
            _ => return None,
        })
    }

    /// Record `action` at `now`; false if the same thing was opened within
    /// the last few seconds and the user hasn't asked since.
    fn quick(&mut self, action: &Action, now: Instant) -> bool {
        let Some(key) = Self::intent(action) else { return true };
        self.intents.retain(|(_, t)| now.duration_since(*t) < Self::QUICK);
        if self.intents.iter().any(|(k, _)| *k == key) {
            return false;
        }
        self.intents.push((key, now));
        true
    }

    /// The user spoke: asking for the same thing again is theirs to do.
    fn user_asked(&mut self, said: &str) {
        self.intents.clear();
        self.said = said.to_string();
    }

    /// It failed: the quick check shouldn't block a retry.
    fn forget_intent(&mut self, action: &Action) {
        if let Some(key) = Self::intent(action) {
            self.intents.retain(|(k, _)| *k != key);
        }
    }

    /// It failed: an attempt that didn't run doesn't count as a repeat.
    fn forget(&mut self, key: &str) {
        if let Some(i) = self.seen.iter().rposition(|(k, _)| k == key) {
            self.seen.remove(i);
        }
    }
}

pub fn spawn(shared: Arc<Shared>, feed: Arc<LiveFeed>, usage: Arc<Usage>) -> Sender<AgentCmd> {
    let (tx, rx) = crossbeam_channel::unbounded();
    std::thread::Builder::new()
        .name("agent".into())
        .spawn(move || {
            let save = shared.config.read().privacy.save_transcripts;
            let mut agent = Agent {
                shared,
                feed,
                usage,
                rx,
                history: Vec::new(),
                pending: Vec::new(),
                last_via: None,
                last_press: None,
                last_clicked: None,
                dead_spots: Vec::new(),
                last_instant: None,
                transcript: Transcript::new(save),
                ctl: None,
                brain: None,
                eyes: None,
                coord_space: CoordinateSpace::Image,
                frame_size: (1, 1),
                last_turn_at: Instant::now(),
                last_input_at: None,
                force_hermes: false,
                replaying: false,
                replied: false,
                hangup: false,
                browser: None,
                repeats: Repeats::default(),
                refused_click: None,
                confirmed: false,
                typed_at: None,
                term_line: guard::TermLine::default(),
                term_app: None,
                opened_terminal: None,
                live_ears: None,
                card_talk: Vec::new(),
                card_answer: None,
                server_answer: None,
                acted: false,
                by_hand: false,
                served_reads: None,
                heard_later: Duration::ZERO,
                apart_off_until: None,
                card_voice: None,
                deed_at: None,
            };
            agent.main_loop();
        })
        .expect("spawn agent thread");
    tx
}

fn model_key(m: &ModelConfig, hermes: bool) -> String {
    // Key fields are included (the inline key only as a hash) so editing a
    // key, key file or URL in Settings rebuilds the client.
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.api_key.hash(&mut h);
    format!(
        "{:?}|{}|{}|{:?}|{}|{}|{}|{:?}|{:x}|{}|{}|{}|{:?}",
        m.provider,
        m.base_url,
        m.name,
        m.tool_protocol,
        m.max_tokens,
        hermes,
        m.api_key_env,
        m.api_key_file,
        h.finish(),
        m.temperature,
        m.timeout_secs,
        m.vision,
        m.coordinate_space
    )
}

impl Agent {
    fn main_loop(&mut self) {
        while let Ok(cmd) = self.rx.recv() {
            match cmd {
                AgentCmd::Message(t) if self.instant(&t) => {}
                AgentCmd::Message(t) | AgentCmd::FromApp(t) => {
                    self.repeats.user_asked(&t);
                    // A new task starts: the terminal note of the last one
                    // is no guide to this one.
                    self.opened_terminal = None;
                    self.pending.push(t);
                    // Let quick follow-up phrases arrive in the same turn.
                    while let Ok(AgentCmd::Message(more)) = self.rx.try_recv() {
                        self.pending.push(more);
                    }
                    *self.shared.request.lock() = self.pending.join(" ");
                    self.run();
                }
                AgentCmd::Chat(t) => self.chat(t),
                AgentCmd::Live(true) => self.live(),
                AgentCmd::NewSession => self.reset(),
                AgentCmd::OpenSession(path) => self.open_session(&path),
                AgentCmd::Stop => self.shared.stop.store(false, Ordering::SeqCst),
                _ => {}
            }
        }
    }

    /// Asked just before text or a key goes out: whether the app in front
    /// is one where nothing is typed by hand (see [`driven`]). The call
    /// was asked before, but a review card can wait for seconds in
    /// between, and the app in front is the one that gets the key.
    ///
    /// When it is refused here, the terminal's line as the app keeps it is
    /// wrong: the text or the key was counted in when the call was judged,
    /// and it did not go. The line is not known from then on, so the next
    /// Enter in a terminal is reviewed with that said.
    fn keyboard_is_open(&mut self, action: &Action) -> Result<()> {
        let Some(driven) = driven(action) else { return Ok(()) };
        log::info!("refused at the keyboard: {}", driven.why());
        self.term_line.reset();
        anyhow::bail!("{}", driven.answer())
    }

    /// Keys and text go to the app the user is working in, never into Open
    /// Skydive's own window: while it is in front (the user just typed to
    /// it), the app before it comes back first. From freefall's act/focus.py.
    fn focus_for_keys(&self) -> Result<()> {
        let Some(front) = crate::apps::front() else { return Ok(()) };
        if !crate::apps::same_app(&front, "Open Skydive") {
            return Ok(());
        }
        let Some(app) = crate::apps::behind_us() else {
            log::warn!("focus: Open Skydive is in front and no other app is open; nothing typed");
            anyhow::bail!("refused: Open Skydive's own window is in front and no other app is open to type into");
        };
        let started = Instant::now();
        let back = crate::apps::activate(&app)
            && crate::apps::wait_front(&app, Duration::from_millis(1500)).is_some_and(|f| crate::apps::same_app(&f, &app));
        if !back {
            log::warn!("focus: could not bring {app} back in front of Open Skydive; nothing typed");
            anyhow::bail!("refused: could not bring {app} to the front, so nothing was typed; click into it first");
        }
        log::info!("focus: brought {app} back in front of Open Skydive before typing ({} ms)", started.elapsed().as_millis());
        Ok(())
    }

    /// Run `text` at once if it is an instant command ("scroll down",
    /// "next tab", "again"): no model call. Only while idle and not live.
    fn instant(&mut self, text: &str) -> bool {
        if self.shared.live.load(Ordering::SeqCst) {
            return false;
        }
        // The user typed this to us, so we are usually in front: page keys
        // are meant for the app behind.
        let front = match crate::apps::front() {
            Some(f) if crate::apps::same_app(&f, "Open Skydive") => crate::apps::behind_us(),
            f => f,
        };
        let last = self.last_instant.as_ref().map(|(at, c)| (*at, c));
        let Some(mut cmd) = crate::instant::parse(text, front.as_deref(), last) else { return false };
        // The pointer is read through it, so it must exist before the check below.
        if self.ctl.is_none() {
            match Controller::new(self.shared.clone()) {
                Ok(c) => self.ctl = Some(c),
                Err(_) => return false,
            }
        }
        // At the pointer: not when it's on our own window (the user just
        // typed there).
        if let crate::instant::Cmd::Click { .. } = &cmd {
            let (x, y) = self.ctl.as_ref().map(|c| c.cursor()).unwrap_or((0, 0));
            let p = egui::pos2(x as f32, y as f32);
            let ui = self.shared.ui.lock();
            if ui.chat_rect.is_some_and(|r| r.contains(p)) || ui.bar_rect.is_some_and(|r| r.expand(4.0).contains(p)) {
                return false;
            }
        }
        if let crate::instant::Cmd::Open(name) = &cmd {
            // Only an app we can name for sure; anything else is for the model.
            match crate::apps::pick_app(&crate::apps::installed(), name) {
                Some(app) => cmd = crate::instant::Cmd::Open(app),
                None => return false,
            }
        }
        let started = Instant::now();
        self.shared.push_feed(FeedKind::User, text.trim().to_string());
        let done = match &cmd {
            crate::instant::Cmd::Scroll(lines) => {
                // At the pointer, unless it is over our own window.
                let (x, y) = self.ctl.as_ref().map(|c| c.cursor()).unwrap_or((0, 0));
                let ours = {
                    let ui = self.shared.ui.lock();
                    let p = egui::pos2(x as f32, y as f32);
                    ui.chat_rect.is_some_and(|r| r.contains(p)) || ui.bar_rect.is_some_and(|r| r.contains(p))
                };
                let (x, y) = if ours {
                    let (w, h) = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
                    (w / 2, h / 2)
                } else {
                    (x, y)
                };
                self.clear_way(x, y);
                self.ctl_mut().and_then(|c| c.scroll(x, y, 0, *lines))
            }
            crate::instant::Cmd::Key(k) => self.focus_for_keys().and_then(|_| self.ctl_mut()?.key_combo(k)),
            crate::instant::Cmd::Press(k) => self.focus_for_keys().and_then(|_| self.ctl_mut()?.key_combo(k)),
            crate::instant::Cmd::Click { button, count } => {
                let (x, y) = self.ctl.as_ref().map(|c| c.cursor()).unwrap_or((0, 0));
                let b = button_from(button);
                self.ctl_mut().and_then(|c| c.click(x, y, b, *count))
            }
            crate::instant::Cmd::Type(text) => self.focus_for_keys().and_then(|_| self.ctl_mut()?.type_text(text)),
            // The app the user was in (not Open Skydive, where they typed this).
            crate::instant::Cmd::Link(url) => match front.as_deref().filter(|f| crate::apps::is_browser(f)) {
                Some(b) => open_url_in(url, b),
                None => open_target(url),
            },
            crate::instant::Cmd::Open(app) => {
                let r = open_app(app);
                if r.is_ok() {
                    crate::apps::wait_front(app, Duration::from_secs(3));
                }
                r
            }
        };
        match done {
            Ok(()) => {
                log::info!("instant: {text:?} -> {cmd:?} in {} ms", started.elapsed().as_millis());
                self.shared.push_feed(FeedKind::Action, cmd.describe());
                self.last_instant = Some((Instant::now(), cmd));
            }
            Err(e) => self.shared.push_feed(FeedKind::Error, format!("{}: {e:#}", cmd.describe())),
        }
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.repaint();
        true
    }

    fn reset(&mut self) {
        self.history.clear();
        self.pending.clear();
        self.force_hermes = false;
        // A new task: the line is not known, not known-empty.
        self.term_line.reset();
        self.term_app = None;
        self.opened_terminal = None;
        let save = self.shared.config.read().privacy.save_transcripts;
        self.transcript = Transcript::new(save);
        let mut ui = self.shared.ui.lock();
        ui.feed.clear();
        ui.annotations.clear();
        ui.captions.clear();
        ui.live_transcript.clear();
        ui.session_path = None;
        drop(ui);
        self.shared.set_status(Status::Idle);
    }

    /// Chat mode: answer in text, without the screen or computer use. Shares
    /// the conversation with the agent, so "now do it" works after a chat.
    fn chat(&mut self, first: String) {
        self.pending.push(first);
        while let Ok(AgentCmd::Chat(more)) = self.rx.try_recv() {
            self.pending.push(more);
        }
        let cfg = self.cfg();
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.chatting.store(true, Ordering::SeqCst);
        self.sync_extensions(&cfg);
        while !self.pending.is_empty() && !self.shared.stop_requested() {
            let said: Vec<String> = std::mem::take(&mut self.pending);
            for p in &said {
                self.shared.push_feed(FeedKind::User, p.clone());
                self.log("user", p);
            }
            self.history.push(Message::User(said.into_iter().map(Part::Text).collect()));
            let mcfg = cfg.active_model().clone();
            let active_skills = skills::active(&cfg.skills);
            let system = chat_system_prompt(&active_skills);
            let mut specs = extension_specs(&active_skills);
            self.shared.set_status(Status::Thinking);
            // Earlier history as plain text; this reply's tool rounds are
            // native calls + results, and only its final text is kept.
            let mut messages = plain_history(&self.history);
            let mut failed = false;
            for round in 0..CHAT_TOOL_ROUNDS {
                // Last round: no tools (and the tool rounds folded into
                // text, which every API accepts), so the model has to answer.
                let last = round + 1 == CHAT_TOOL_ROUNDS;
                let offered: &[ToolSpec] = if last { &[] } else { &specs };
                let sent = if last { plain_history(&messages) } else { messages.clone() };
                match self.stream_turn(&mcfg, &system, offered, Some(sent)) {
                    Ok((turn, executed, after)) => {
                        if executed.is_empty() || after != After::Continue || self.shared.stop_requested() {
                            let text = turn.text.trim().to_string();
                            if !text.is_empty() {
                                self.log("assistant", &text);
                                self.history.push(Message::Assistant { text, calls: vec![] });
                            }
                            break;
                        }
                        let calls: Vec<ToolCall> = executed.iter().map(|(c, _)| c.clone()).collect();
                        messages.push(Message::Assistant { text: turn.text.clone(), calls });
                        for (c, result) in executed {
                            messages.push(Message::ToolResult { call_id: c.id, name: c.name, text: result });
                        }
                        self.shared.set_status(Status::Thinking);
                    }
                    Err(e) => {
                        let msg = format!("{e:#}");
                        // A server without function calling: answer without tools.
                        if !specs.is_empty() && round == 0 && llm::tools_unsupported(&e) {
                            log::warn!("chat with tools failed, retrying without: {msg}");
                            specs.clear();
                            continue;
                        }
                        self.shared.push_feed(FeedKind::Error, msg.clone());
                        self.log("error", &msg);
                        failed = true;
                        break;
                    }
                }
            }
            self.trim_history();
            if failed {
                break;
            }
        }
        if self.shared.stop_requested() {
            self.shared.push_feed(FeedKind::System, "Stopped.");
            crate::speech::stop();
        }
        self.pending.clear();
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.chatting.store(false, Ordering::SeqCst);
        self.shared.set_status(Status::Idle);
    }

    /// Load a past conversation into the feed and the model's context, and
    /// keep appending to its transcript.
    fn open_session(&mut self, path: &std::path::Path) {
        self.reset();
        let save = self.shared.config.read().privacy.save_transcripts;
        self.transcript = Transcript::resume(save, path);
        let lines = crate::transcript::read(path);
        let mut ui = self.shared.ui.lock();
        ui.session_path = Some(path.to_path_buf());
        for l in &lines {
            let kind = match l.role.as_str() {
                "user" => FeedKind::User,
                "assistant" => FeedKind::Assistant,
                "action" => FeedKind::Action,
                "error" => FeedKind::Error,
                "system" | "blocked" | "review" => FeedKind::System,
                _ => continue, // "done" repeats the assistant line; "screen" is model-only
            };
            ui.feed.push_back(crate::shared::FeedItem {
                kind,
                text: l.text.clone(),
                at: Instant::now() - Duration::from_secs(60),
            });
        }
        drop(ui);
        for l in lines {
            match l.role.as_str() {
                "user" => self.history.push(Message::User(vec![Part::Text(l.text)])),
                "assistant" => self.history.push(Message::Assistant { text: l.text, calls: vec![] }),
                "action" => self.history.push(Message::Assistant {
                    text: format!("[Did on the computer: {}]", l.text),
                    calls: vec![],
                }),
                _ => {}
            }
        }
        self.trim_history();
        self.shared.repaint();
    }

    /// Write to the transcript, and tell the UI which file holds this
    /// conversation once it exists.
    fn log(&mut self, role: &str, text: &str) {
        self.transcript.log(role, text);
        let path = self.transcript.path().map(|p| p.to_path_buf());
        let mut ui = self.shared.ui.lock();
        if ui.session_path != path {
            ui.session_path = path;
        }
    }

    fn cfg(&self) -> Config {
        self.shared.config.read().clone()
    }

    // ------------------------------------------------------------------
    // Session run
    // ------------------------------------------------------------------

    fn run(&mut self) {
        let cfg = self.cfg();
        if !crate::capture::LiveFeed::screen_access(true) {
            self.shared.push_feed(
                FeedKind::Error,
                "Open Skydive can't see your screen yet. Turn it on in System Settings → \
                 Privacy & Security → Screen Recording, then quit and reopen Open Skydive.",
            );
            self.pending.clear();
            return;
        }
        if self.usage.over_limit(cfg.usage.weekly_limit_hours) {
            self.shared.push_feed(
                FeedKind::Error,
                format!(
                    "Weekly limit of {:.1} h reached. Change [usage] in the config to continue.",
                    cfg.usage.weekly_limit_hours
                ),
            );
            self.pending.clear();
            return;
        }
        if self.ctl.is_none() {
            match Controller::new(self.shared.clone()) {
                Ok(c) => self.ctl = Some(c),
                Err(e) => {
                    self.shared.push_feed(
                        FeedKind::Error,
                        format!("{e:#}. Grant Accessibility permission and try again."),
                    );
                    self.pending.clear();
                    return;
                }
            }
        }

        self.sync_extensions(&cfg);
        let started = Instant::now();
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.takeover.store(false, Ordering::SeqCst);
        self.shared.agent_acted.store(false, Ordering::SeqCst);
        self.shared.running.store(true, Ordering::SeqCst);
        if let Some(c) = &self.ctl {
            let (x, y) = c.cursor();
            self.shared.set_agent_pos(x, y);
        }
        self.shared.agent_cursor_visible.store(true, Ordering::SeqCst);
        self.feed.set_active(true);
        self.usage.begin();
        self.last_turn_at = started - Duration::from_secs(2);
        self.last_input_at = None;
        self.replied = false;

        let outcome = self.turns(&cfg, started);
        if let Err(e) = outcome {
            self.shared.push_feed(FeedKind::Error, format!("{e:#}"));
            self.log("error", &format!("{e:#}"));
        }

        if self.shared.stop_requested() {
            self.shared.push_feed(FeedKind::System, "Stopped.");
            self.log("system", "stopped by user");
            crate::speech::stop();
        }
        *self.shared.last_task_end.lock() = Some(Instant::now());
        self.shared.running.store(false, Ordering::SeqCst);
        self.shared.stop.store(false, Ordering::SeqCst);
        self.shared.takeover.store(false, Ordering::SeqCst);
        self.shared.voice_paused.store(false, Ordering::SeqCst);
        self.shared.agent_cursor_visible.store(false, Ordering::SeqCst);
        self.feed.set_active(false);
        self.usage.end();
        self.shared.ui.lock().usage_hours_this_week = self.usage.hours_this_week();
        self.shared.set_status(Status::Idle);
    }

    fn turns(&mut self, cfg: &Config, started: Instant) -> Result<()> {
        // First frame: the feed may still be spinning up.
        self.feed.wait_newer_than(started - Duration::from_millis(300), Duration::from_secs(3));
        let mut retried_protocol = false;
        // Empty replies asked again in this task, and the note for the next turn.
        let mut empty_replies = 0u32;
        let mut nudge: Option<&str> = None;

        for _ in 0..cfg.behavior.max_turns.max(1) {
            self.drain_commands();
            if self.shared.stop_requested() {
                return Ok(());
            }
            if self.shared.takeover.load(Ordering::SeqCst) && !self.wait_resume() {
                return Ok(());
            }

            // Fresh frames: after input, wait until the screen has reacted
            // and settled (returns as soon as it has).
            let fastest = cfg.behavior.speed == crate::config::SpeedTier::Fastest;
            if let Some(t) = self.last_input_at {
                let max = if fastest { 700 } else { 1500 };
                self.feed.wait_settled(t, Duration::from_millis(max));
            }
            let n = if fastest { 1 } else { cfg.capture.frames_per_turn.max(1) };
            let frames = self.feed.frames_since(self.last_turn_at, n);
            if frames.is_empty() {
                anyhow::bail!(
                    "No screen frames. Grant Screen Recording permission to Open Skydive (or your terminal) and restart it."
                );
            }
            self.last_turn_at = Instant::now();

            let brain_cfg = cfg.active_model().clone();
            let use_eyes = !brain_cfg.vision;
            self.coord_space = if use_eyes {
                cfg.eyes.as_ref().map(|e| e.coordinate_space).unwrap_or(CoordinateSpace::Image)
            } else {
                brain_cfg.coordinate_space
            };
            let last = frames.last().cloned().expect("non-empty");
            self.frame_size = (last.width, last.height);

            // Compose the turn's user message.
            let mut parts = Vec::new();
            let said: Vec<String> = std::mem::take(&mut self.pending);
            let first = !self.history.iter().any(|m| matches!(m, Message::User(_)));
            for p in said.iter() {
                if !self.replaying {
                    self.shared.push_feed(FeedKind::User, p.clone());
                    self.log("user", p);
                }
                parts.push(Part::Text(if first {
                    format!("Task from the user: {p}")
                } else {
                    format!("The user says (newest instruction, it takes priority): {p}")
                }));
            }
            if let Some(n) = nudge.take() {
                parts.push(Part::Text(n.to_string()));
            }
            if use_eyes {
                let desc = self.describe_screen(cfg, &frames)?;
                self.log("screen", &desc);
                parts.push(Part::Text(format!("Screen description (from the live feed):\n{desc}")));
            } else {
                parts.push(Part::Text(format!(
                    "Live screen feed, {} frame(s), oldest first:",
                    frames.len()
                )));
                let now = Instant::now();
                for f in &frames {
                    let age = now.duration_since(f.at).as_secs_f32();
                    parts.push(Part::Text(if age < 0.15 {
                        "now:".to_string()
                    } else {
                        format!("{age:.1}s ago:")
                    }));
                    parts.push(Part::Image(f.base64()));
                }
            }
            self.replaying = false;
            self.history.push(Message::User(parts));

            let active_skills = skills::active(&cfg.skills);
            let mut system = self.system_prompt(cfg, &brain_cfg, use_eyes);
            system.push_str(&extensions_prompt(&active_skills, false));
            let mut specs = tools::specs();
            specs.extend(extension_specs(&active_skills));
            self.shared.set_status(Status::Thinking);

            let (turn, executed, after) = match self.stream_turn(&brain_cfg, &system, &specs, None) {
                Ok(r) => r,
                Err(e) => {
                    // Servers/models without function calling: retry the
                    // same turn with Hermes tags in plain text.
                    if llm::tools_unsupported(&e)
                        && !retried_protocol
                        && brain_cfg.tool_protocol == ToolProtocol::Native
                        && !self.force_hermes
                    {
                        retried_protocol = true;
                        self.force_hermes = true;
                        self.shared.push_feed(
                            FeedKind::System,
                            "This model has no native tool calling; switching to Hermes-style tool tags.",
                        );
                        self.history.pop();
                        let mut again = said;
                        again.append(&mut self.pending);
                        self.pending = again;
                        self.replaying = true;
                        continue;
                    }
                    return Err(e);
                }
            };

            // Record the turn. Only calls that actually ran are kept, each
            // with its result, so the history is always well-formed.
            let narration = turn.text.trim().to_string();
            if !narration.is_empty() {
                self.log("assistant", &narration);
            }
            let calls: Vec<ToolCall> = executed.iter().map(|(c, _)| c.clone()).collect();
            self.history.push(Message::Assistant { text: turn.text.clone(), calls });
            for (c, result) in executed.iter() {
                self.history.push(Message::ToolResult {
                    call_id: c.id.clone(),
                    name: c.name.clone(),
                    text: result.clone(),
                });
            }
            self.trim_history();

            self.drain_commands();
            if ask_again_after_empty(&Reply {
                text: &narration,
                ran: executed.len(),
                aborted: turn.aborted,
                goes_on: after == After::Continue,
                user_said_more: !self.pending.is_empty(),
                asked_before: empty_replies,
            }) {
                empty_replies += 1;
                log::warn!("the model replied with nothing; asking again ({empty_replies} of {EMPTY_RETRIES})");
                nudge = Some(EMPTY_NUDGE);
                continue;
            }
            let mut more_from_user = !self.pending.is_empty();
            let ending = matches!(after, After::Finish | After::WaitUser)
                || (after == After::Continue && executed.is_empty() && !turn.aborted);
            if ending && !more_from_user {
                // Like a call: don't hang up while the user is mid-sentence.
                more_from_user = self.await_user_tail();
            }
            match after {
                After::Finish | After::WaitUser if !more_from_user => return Ok(()),
                After::Finish | After::WaitUser => continue,
                After::Interrupt => {
                    if self.shared.stop_requested() {
                        return Ok(());
                    }
                    continue; // takeover: loop waits for resume
                }
                After::Continue => {}
            }
            if executed.is_empty() && !turn.aborted {
                // A plain reply with no action: show it and wait for the
                // user, unless they already said more while it was replying.
                if !narration.is_empty() {
                    // Already written to the transcript with the turn above.
                    self.show_reply(&narration, false);
                }
                if !more_from_user {
                    return Ok(());
                }
            }
        }
        self.shared.push_feed(FeedKind::System, "Reached the turn limit for this task.");
        Ok(())
    }

    fn trim_history(&mut self) {
        if self.history.len() <= HISTORY_TAIL + 1 {
            return;
        }
        // Keep the first user message (the task) and a tail starting at a
        // user message so tool calls and results stay paired.
        let mut start = self.history.len() - HISTORY_TAIL;
        while start < self.history.len() && !matches!(self.history[start], Message::User(_)) {
            start += 1;
        }
        if start >= self.history.len() || start <= 1 {
            return;
        }
        let first = self.history[0].without_images();
        let mut tail = self.history.split_off(start);
        let done = done_steps(&self.history[1..]);
        self.history.clear();
        self.history.push(first);
        self.history.push(Message::Assistant { text: done, calls: vec![] });
        self.history.append(&mut tail);
    }

    // ------------------------------------------------------------------
    // Model streaming
    // ------------------------------------------------------------------

    fn brain_model(&mut self, mcfg: &ModelConfig) -> Result<Box<dyn ChatModel>> {
        let mut m = mcfg.clone();
        if self.force_hermes {
            m.tool_protocol = ToolProtocol::Hermes;
        }
        let key = model_key(&m, self.force_hermes);
        if let Some((k, model)) = self.brain.take()
            && k == key {
                return Ok(model);
            }
        llm::build(&m)
    }

    #[allow(clippy::type_complexity)]
    fn stream_turn(
        &mut self,
        mcfg: &ModelConfig,
        system: &str,
        specs: &[ToolSpec],
        chat: Option<Vec<Message>>,
    ) -> Result<(Turn, Vec<(ToolCall, String)>, After)> {
        let chat_mode = chat.is_some();
        let model = self.brain_model(mcfg)?;
        let key = model_key(
            &ModelConfig {
                tool_protocol: if self.force_hermes { ToolProtocol::Hermes } else { mcfg.tool_protocol },
                ..mcfg.clone()
            },
            self.force_hermes,
        );

        // Only the newest user message keeps its images.
        let n = self.history.len();
        let messages: Vec<Message> = chat.unwrap_or_else(|| {
            self.history
                .iter()
                .enumerate()
                .map(|(i, m)| if i + 1 < n && m.has_images() { m.without_images() } else { m.clone() })
                .collect()
        });
        let system = system.to_string();
        let specs = specs.to_vec();
        let (tx, rx) = crossbeam_channel::unbounded::<Ev>();
        std::thread::Builder::new().name("model-stream".into()).spawn(move || {
            let req = Request { system: &system, messages: &messages, tools: &specs };
            let tx2 = tx.clone();
            let tx3 = tx.clone();
            let result = llm::retry::stream(
                model.as_ref(),
                &req,
                &mut |e| {
                    let ev = match e {
                        StreamEvent::Text(t) => Ev::Text(t.to_string()),
                        StreamEvent::Thinking(t) => Ev::Thinking(t.to_string()),
                        StreamEvent::Call(c) => Ev::Call(c),
                    };
                    if tx2.send(ev).is_err() { Flow::Abort } else { Flow::Continue }
                },
                // Wait in short steps: a stop ends the turn, which drops
                // the receiver, and then no further try is made.
                &mut |r| {
                    if tx3.send(Ev::Retry(r.note())).is_err() {
                        return false;
                    }
                    let until = Instant::now() + r.wait;
                    while Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(100));
                        if tx3.send(Ev::Waiting).is_err() {
                            return false;
                        }
                    }
                    true
                },
            );
            let _ = tx.send(Ev::Done(result, model));
        })?;

        let mut text = String::new();
        let mut executed: Vec<(ToolCall, String)> = Vec::new();
        let mut after = After::Continue;
        let mut narrating = false;
        let mut thinking_shown = 0usize;
        // Chat replies are read aloud sentence by sentence as they stream.
        let (speak, voice) = {
            let c = self.shared.config.read();
            (chat_mode && c.voice.speak_replies, crate::speech::Settings::from(&c.voice))
        };
        let mut spoken = 0usize;
        if speak {
            crate::speech::stop();
        }

        loop {
            select! {
                recv(rx) -> ev => match ev {
                    Ok(Ev::Text(t)) => {
                        text.push_str(&t);
                        if chat_mode {
                            self.shared.stream_feed(FeedKind::Assistant, &t);
                            if speak {
                                let sp = crate::speech::speakable(&text);
                                while let Some(e) = crate::speech::sentence_end(&sp, spoken) {
                                    crate::speech::queue(&sp[spoken..e], &voice);
                                    spoken = e;
                                }
                            }
                        } else if after == After::Continue {
                            self.shared.stream_feed(FeedKind::Thought, &t);
                            narrating = true;
                        }
                    }
                    Ok(Ev::Thinking(t)) => {
                        // Show a little of the reasoning so the bar feels
                        // alive on slow reasoning models.
                        if thinking_shown < 160 {
                            thinking_shown += t.len();
                            log::debug!("thinking: {t}");
                        }
                    }
                    Ok(Ev::Call(c)) => {
                        if after != After::Continue {
                            continue; // ignore calls after done/interrupt
                        }
                        if narrating {
                            narrating = false;
                        }
                        // Chat mode has only skills and MCP tools.
                        let (result, a) = if chat_mode {
                            self.noting_a_deed(|agent, noted| agent.execute_extension(&c, noted)).unwrap_or_else(|| {
                                (format!("error: {} is not available in chat mode", c.name), After::Continue)
                            })
                        } else {
                            self.execute(&c)
                        };
                        executed.push((c, result));
                        after = a;
                        if after != After::Continue {
                            // Returning drops the receiver, which aborts the
                            // stream; the worker is not waited for.
                            let turn = Turn { text, calls: vec![], aborted: true };
                            return Ok((turn, executed, after));
                        }
                    }
                    Ok(Ev::Retry(note)) => {
                        self.shared.push_feed(FeedKind::System, note.clone());
                        self.log("system", &note);
                    }
                    Ok(Ev::Waiting) => {}
                    Ok(Ev::Done(result, model)) => {
                        self.brain = Some((key, model));
                        let mut turn = result?;
                        if speak {
                            let sp = crate::speech::speakable(&text);
                            if let Some(rest) = sp.get(spoken..) {
                                crate::speech::queue(rest, &voice);
                            }
                        }
                        turn.text = text;
                        return Ok((turn, executed, after));
                    }
                    Err(_) => anyhow::bail!("model stream ended unexpectedly"),
                },
                recv(self.rx) -> cmd => match cmd {
                    Ok(AgentCmd::Message(t)) | Ok(AgentCmd::Chat(t)) => self.pending.push(t),
                    Ok(AgentCmd::Stop) => self.shared.request_stop(),
                    Ok(AgentCmd::NewSession) | Ok(AgentCmd::OpenSession(_)) => self.shared.request_stop(),
                    Ok(_) => {}
                    Err(_) => anyhow::bail!("agent channel closed"),
                },
                default(Duration::from_millis(40)) => {}
            }
            if self.shared.stop_requested() || self.shared.takeover.load(Ordering::SeqCst) {
                let turn = Turn { text, calls: vec![], aborted: true };
                return Ok((turn, executed, After::Interrupt));
            }
        }
    }

    /// Eyes + brain: a vision model turns frames into text for a text-only
    /// model such as Hermes.
    fn describe_screen(&mut self, cfg: &Config, frames: &[Frame]) -> Result<String> {
        let eyes_cfg = cfg.eyes.clone().ok_or_else(|| {
            anyhow::anyhow!(
                "[model] has vision = false but no [eyes] model is configured to describe the screen"
            )
        })?;
        let key = model_key(&eyes_cfg, false);
        let model = match self.eyes.take() {
            Some((k, m)) if k == key => m,
            _ => llm::build(&eyes_cfg)?,
        };
        let (w, h) = self.frame_size;
        let coords = coordinate_rules(eyes_cfg.coordinate_space, w, h);
        let task: String = self
            .history
            .iter()
            .find_map(|m| match m {
                Message::User(p) => p.iter().find_map(|x| match x {
                    Part::Text(t) => Some(t.clone()),
                    _ => None,
                }),
                _ => None,
            })
            .or_else(|| self.pending.first().cloned())
            .unwrap_or_default();
        let system = format!(
            "You are the eyes of a computer-use agent that cannot see. Describe the screen \
             precisely so it can act. {coords}\n\nOutput, concisely:\n1. Active app and window title.\n\
             2. Every visible interactive element (buttons, fields, links, tabs, menu items, \
             icons) as `label — type — (x, y)` using the element's centre.\n3. Important visible \
             text, selected/focused element, dialogs, errors, loading state.\n4. What changed \
             across the frames, if anything."
        );
        let mut parts = vec![Part::Text(format!("Context, the user's task: {task}"))];
        for f in frames {
            parts.push(Part::Image(f.base64()));
        }
        let messages = vec![Message::User(parts)];
        let text = model.complete_text(&Request { system: &system, messages: &messages, tools: &[] });
        self.eyes = Some((key, model));
        text
    }

    fn system_prompt(&self, cfg: &Config, m: &ModelConfig, text_only: bool) -> String {
        let _ = m;
        let screen = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
        let mut s = instructions(cfg, screen, self.frame_size, self.coord_space, text_only, false);
        s.push_str(&crate::lessons::prompt());
        s
    }
}

/// Which browser a page opens in. The one in front wins unless the user
/// named another: the model otherwise picks one itself (it switched a user
/// from Chrome to Brave mid-task, copying the example in the tool spec).
fn pick_browser(app: Option<&str>, front: Option<&str>, last: Option<&str>, said: &str) -> Option<String> {
    let said = said.to_lowercase();
    let named = app.filter(|a| {
        a.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 3 && !w.eq_ignore_ascii_case("browser"))
            .any(|w| said.contains(&w.to_lowercase()))
    });
    named.or(front).or(app).or(last).map(String::from)
}

/// The base system prompt: how to see the screen, aim, and work.
fn instructions(
    cfg: &Config,
    (sw, sh): (i32, i32),
    (w, h): (u32, u32),
    space: CoordinateSpace,
    text_only: bool,
    live: bool,
) -> String {
    let guide = if guiding(cfg) && !text_only { GUIDE_PROMPT } else { "" };
    {
        let os = std::env::consts::OS;
        let os_name = match os {
            "macos" => "macOS (use cmd for shortcuts)",
            "windows" => "Windows (use ctrl / win for shortcuts)",
            _ => "Linux (use ctrl for shortcuts)",
        };
        let see = if text_only {
            "You cannot see images: each turn includes a precise text description of the live \
             screen with element coordinates. Use those coordinates as given."
                .to_string()
        } else {
            format!(
                "Each turn you receive the newest frames of a live video feed of the screen \
                 ({w}x{h} pixels), oldest first. The last frame is the screen right now; \
                 earlier frames show how it changed (loading, animations, your last actions)."
            )
        };
        let coords = coordinate_rules(space, w, h);
        // In a voice call every word is spoken and the next step waits for
        // it: announcing a step and then confirming it doubles the time and
        // sounds like the request read back. In chat, a line per turn is
        // the live status the user reads.
        let narrate = if live {
            "- Don't narrate. Never announce a step, read the request back, or describe what \
               you just did: the user is watching the screen. Work silently, then speak once.\n"
        } else {
            "- Begin each turn with one short sentence (under 15 words) saying what you see or \
               are doing; it is shown live to the user. Then call tools.\n\
             - Keep spoken replies short and natural, one or two sentences, like a person on \
               a call.\n\
             - Verify results in the next frames before building on them. If something didn't \
               work, try another way.\n"
        };
        // A call says how to finish in its own section (LIVE SESSION): one
        // short spoken line at most. The chat rules would contradict it.
        let finish = if live {
            "- Answer questions out loud; use say only for text the user should read (a link, \
               a number). Use ask_user only if you truly cannot continue without an answer.\n\
             - When the user asks you to remember or note something, save it with remember. \
               Never say you noted it without that.\n\
             - Call done when the task is complete.\n"
        } else {
            "- Use say for answers and things the user should read; keep it short. Use \
               ask_user only if you truly cannot continue without an answer.\n\
             - When the user asks you to remember or note something, save it with remember. \
               Never say you noted it without that.\n\
             - Call done with a one-sentence summary when the task is complete. If the request \
               was a question, answer with say and then call done.\n"
        };
        format!(
            "You are Open Skydive, an assistant that operates this computer for the user in real \
             time. You see the screen and act with the mouse and keyboard while the user watches, \
             and the user can talk to you, correct you or redirect you at any moment.\n\n\
             Computer: {os_name}, main display {sw}x{sh} points.\n{see}\n{coords}\n\n\
             How to work:\n\
             - Be fast. When confident, do several actions in one turn (e.g. click a field, \
               type, press enter) instead of one per turn. Prefer keyboard shortcuts, open_app \
               and open_url over hunting with the mouse.\n\
             {narrate}- When you click, give x and y at the middle of the element and put its \
               label as it appears on screen in target (\"Polish\", \"Compose\", \"e4\"). The result says what was really clicked: believe it \
               over what you expected, and never say something worked that the result or the \
               screen doesn't show.\n\
             - The user's newest message always takes priority over earlier instructions.\n\
             - The user often speaks, and speech arrives in pieces as they pause: a message \
               like \"and then open LinkedIn\" continues the earlier request, so do the whole \
               thing. Only call done when every part of what they asked is finished.\n\
             - When the user wants to learn how to do something or asks where something is, \
               show them: use annotate (circle, arrow, box, spotlight or text, with a short \
               label) to point on screen instead of clicking, and explain with say.\n\
             - Before anything that sends a message/email/post, submits a form or payment, \
               makes a purchase, shares, or permanently deletes, set \"sensitive\": true and a \
               short \"reason\"; the user gets a few seconds to review.\n\
             {finish}- Open Skydive's own control bar and overlay are not visible in the frames.\n\
             - Overlay colours can be changed with set_overlay_style when the user asks.\n\
             - For fast, repetitive visual reactions (games, \"click X whenever it appears\", \
               waiting for a button to appear and then clicking it) use reflex: it watches the \
               screen locally and reacts in milliseconds, far faster than turns. Give the \
               target's hex colour from the frames and a tight region.\n\
             Mouse speed setting: {:?}. Today is {}.{guide}",
            cfg.behavior.mouse_speed,
            chrono::Local::now().format("%A %Y-%m-%d"),
        )
    }
}

impl Agent {
    // ------------------------------------------------------------------
    // Actions
    // ------------------------------------------------------------------

    /// Our chat window is left out of the model's screen capture, so the
    /// model can aim at what's behind it: move it out of the way first, or
    /// the click lands on our own window.
    fn clear_way(&self, x: i32, y: i32) {
        let p = egui::pos2(x as f32, y as f32);
        // The floating bar/orb: let this click pass through it.
        if self.shared.ui.lock().bar_rect.is_some_and(|r| r.expand(4.0).contains(p)) {
            log::info!("letting the click at ({x}, {y}) through the bar");
            self.shared.ui.lock().bar_click_through_until = Some(Instant::now() + Duration::from_millis(1500));
            self.shared.repaint();
            let until = Instant::now() + Duration::from_millis(500);
            while !self.shared.ui.lock().bar_click_through && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            // The window server applies the change after the frame.
            std::thread::sleep(Duration::from_millis(60));
        }
        let covers = self.shared.ui.lock().chat_rect.is_some_and(|r| r.contains(p));
        if !covers {
            return;
        }
        log::info!("moving the chat window behind: the click at ({x}, {y}) is under it");
        self.shared.ui.lock().lower_chat = true;
        self.shared.repaint();
        let until = Instant::now() + Duration::from_millis(400);
        while self.shared.ui.lock().lower_chat && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        // The window server applies the reorder on the next frame.
        std::thread::sleep(Duration::from_millis(40));
    }

    /// Look at what is really at a click's point (Accessibility), and
    /// compare it with what the model says it is clicking.
    fn check_click(&self, p: (i32, i32), target: Option<&str>) -> ax::Check {
        if !ax::trusted() {
            return ax::Check::Unknown;
        }
        let pf = (p.0 as f64, p.1 as f64);
        let t = std::time::Instant::now();
        let under = ax::element_at(pf.0, pf.1);
        let target = target.unwrap_or("");
        // Only search around when the point isn't already on it.
        let on_it = matches!(ax::decide(pf, target, under.clone(), &[]), ax::Check::Hit(_));
        let near = if on_it || ax::target_words(target).is_empty() {
            Vec::new()
        } else {
            let mut near = ax::labelled_near(pf, ax::SNAP, target);
            near.retain(|e| ax::on_display(e, self.display()));
            near
        };
        let check = ax::decide(pf, target, under.clone(), &near);
        log::info!("click check at {p:?} for {target:?} in {:?}: {check:?}", t.elapsed());
        self.settle(pf, target, under, near, check)
    }

    /// When the name rules are unsure where a click goes, ask the decider
    /// model (`[decider]`, TypeSafe's Jev) which element is meant. Keeps
    /// the rules' answer when there's no decider or it isn't sure.
    fn settle(&self, pf: (f64, f64), target: &str, under: Option<ax::Element>, near: Vec<ax::Element>, check: ax::Check) -> ax::Check {
        let Some(cfg) = self.shared.config.read().decider.clone() else { return check };
        if ax::target_words(target).is_empty() || !crate::decider::unsure(&check, pf) {
            return check;
        }
        let mut all = ax::controls_near(pf, 120.0);
        all.extend(near);
        let request = self.shared.request.lock().clone();
        crate::decider::settle(Some(&cfg), &request, target, pf, under, all, check, self.display(), || {
            self.feed.latest().map(|f| f.jpeg)
        })
    }

    /// Where the chess square `target` names is, from the board's file and
    /// rank labels on screen (chess sites, which name no squares). None when
    /// the target names no square or no board is on screen.
    fn board_click(&self, target: Option<&str>) -> Option<(i32, i32)> {
        let square = ax::square_in(target?)?;
        if !ax::trusted() {
            return None;
        }
        let t = std::time::Instant::now();
        let mut labels = ax::board_labels();
        if labels.len() < 16 {
            // Chrome builds a page's tree when first asked: look once more.
            std::thread::sleep(std::time::Duration::from_millis(250));
            labels = ax::board_labels();
        }
        let (x, y) = ax::board_point(&labels, square)?;
        let (w, h) = self.display();
        log::info!("board: {} labels in {:?}", labels.len(), t.elapsed());
        (x >= 0.0 && y >= 0.0 && x < w && y < h).then_some((x.round() as i32, y.round() as i32))
    }

    /// The main display's size in points: all the model sees and acts on.
    /// Whether the last click changed the screen. Clicks that didn't are
    /// kept for a while, so a third click on the same dead spot is held.
    pub(crate) fn note_click(&mut self, changed: bool) {
        if changed {
            self.dead_spots.clear();
        } else if let Some(p) = self.last_clicked {
            self.dead_spots.retain(|(_, at)| at.elapsed() < ax::DEAD_FOR);
            self.dead_spots.push((p, Instant::now()));
        }
    }

    /// A spot found on the screenshot that is a caption under a card or
    /// icon (Chrome's profile picker: "Work" under its card): the card is
    /// what takes the click, so move there.
    fn caption_to_tile(&self, check: ax::Check) -> ax::Check {
        let found = match &check {
            ax::Check::Moved { to, .. } | ax::Check::Hit(to) if to.role == "AXFound" => to.clone(),
            _ => return check,
        };
        let c = found.center();
        if ax::element_at(c.0, c.1).is_some_and(|e| ax::actionable(&e.role)) {
            return check;
        }
        match ax::tile_above(&found, &ax::controls_near(c, 120.0)) {
            Some(tile) => {
                log::info!("click: \u{201c}{}\u{201d} is the caption of {}; clicking that", found.label, tile.describe());
                ax::Check::Moved { to: tile, from: Some(found) }
            }
            None => check,
        }
    }

    /// Click with the pointer at the centre of what was just pressed
    /// through Accessibility, when the press did nothing (pages often
    /// ignore it). The point clicked, or None when nothing was pressed.
    pub(crate) fn click_pressed_with_pointer(&mut self) -> Option<Result<(i32, i32)>> {
        let (e, _) = self.last_press.take()?;
        let (cx, cy) = e.center();
        let (sx, sy) = (cx.round() as i32, cy.round() as i32);
        log::info!("click: pressing {} did nothing; clicking it with the pointer at ({sx}, {sy})", e.describe());
        self.last_via = Some("pointer");
        self.clear_way(sx, sy);
        self.ripple(sx, sy);
        self.last_clicked = Some((sx, sy));
        let r = self.ctl_mut().and_then(|c| c.click(sx, sy, enigo::Button::Left, 1));
        self.shared.agent_acted.store(true, Ordering::SeqCst);
        Some(r.map(|()| (sx, sy)))
    }

    fn display(&self) -> (f64, f64) {
        let (w, h) = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
        (w as f64, h as f64)
    }

    /// The element named `target` in the front window, for a click by name.
    /// `Err(true)` when the only match is on another display.
    /// "second View job", "last Reply": the control at that position among
    /// those with the label, in reading order, with its index and how many
    /// there are; `Err(n)` when there are only n. None when the target names
    /// no position, or a control is labelled with the whole phrase ("First
    /// name").
    pub(crate) fn nth_named_element(&self, target: &str) -> Option<Result<(ax::Element, usize, usize), usize>> {
        let (n, label) = ax::ordinal(target)?;
        if !ax::trusted() {
            return None;
        }
        let display = self.display();
        let middle = (display.0 / 2.0, display.1 / 2.0);
        let on_screen = |t: &str| -> Vec<ax::Element> {
            ax::labelled_near(middle, 0.0, t).into_iter().filter(|e| ax::on_display(e, display)).collect()
        };
        // A label that itself carries the word ("Last name (optional)" for
        // "Last name") is that control, not a position.
        let (_, whole) = ax::best_named(target, &on_screen(target));
        if whole.iter().any(|e| ax::label_says_ordinal(&e.label, target)) {
            return None;
        }
        let (_, named) = ax::best_named(&label, &on_screen(&label));
        let named = ax::uncovered(named, ax::on_top);
        if named.is_empty() {
            return None;
        }
        let i = if n < 0 { named.len() - 1 } else { (n - 1) as usize };
        let count = named.len();
        Some(named.into_iter().nth(i).map(|e| (e, i, count)).ok_or(count))
    }

    fn find_named(&self, target: &str) -> Result<ax::Element, bool> {
        if !ax::trusted() || ax::target_words(target).is_empty() {
            return Err(false);
        }
        match self.nth_named_element(target) {
            Some(Ok((e, i, n))) => {
                log::info!("find: {target:?} is number {} of {n} in reading order", i + 1);
                return Ok(e);
            }
            Some(Err(_)) => return Err(false),
            None => {}
        }
        let (w, h) = self.display();
        // A web page can say exactly where its control is, faster than
        // Accessibility.
        if self.shared.config.read().behavior.read_pages
            && let Some(app) = crate::apps::front()
                .filter(|a| !crate::apps::same_app(a, "Open Skydive"))
                .or_else(crate::apps::behind_us)
            && let Some(e) = crate::page::find(&app, target)
            && ax::on_display(&e, (w, h))
        {
            return Ok(e);
        }
        let middle = (w / 2.0, h / 2.0);
        let (here, away): (Vec<_>, Vec<_>) =
            ax::labelled_near(middle, 0.0, target).into_iter().partition(|e| ax::on_display(e, (w, h)));
        // Same-named controls: the screen's middle says nothing about which
        // one is meant, so don't pick one here.
        let (_, named) = ax::best_named(target, &here);
        if named.len() > 1 {
            let n = named.len();
            let mut top = ax::uncovered(named, ax::on_top);
            if top.len() == 1 {
                log::info!("find: {n} controls named {target:?}; one is on top (the rest are covered)");
                return Ok(top.remove(0));
            }
            log::info!("find: {n} controls named {target:?}; not picking one by name alone");
            return Err(false);
        }
        match ax::decide(middle, target, None, &here) {
            ax::Check::Moved { to, .. } => Ok(to),
            // The only control whose label has every word ("APPLY FOR THIS
            // ROLE" for "Apply"): that one, though it says more.
            _ if named.len() == 1 && ax::names_all(&named[0], target) => {
                log::info!("find: {target:?} is the only control with those words: {}", named[0].describe());
                Ok(named[0].clone())
            }
            _ => Err(matches!(ax::decide(middle, target, None, &away), ax::Check::Moved { .. })),
        }
    }

    /// Screen points back to the model's coordinates.
    fn screen_to_model(&self, sx: i32, sy: i32) -> (f64, f64) {
        let (w, h) = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
        let (fx, fy) = (sx as f64 / w.max(1) as f64, sy as f64 / h.max(1) as f64);
        match self.coord_space {
            CoordinateSpace::Normalized1000 => (fx * 1000.0, fy * 1000.0),
            CoordinateSpace::Image => (fx * self.frame_size.0 as f64, fy * self.frame_size.1 as f64),
        }
    }

    fn to_screen(&self, x: f64, y: f64) -> (i32, i32) {
        let (sw, sh) = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
        let (fx, fy) = match self.coord_space {
            CoordinateSpace::Normalized1000 => (x / 1000.0, y / 1000.0),
            CoordinateSpace::Image => (
                x / self.frame_size.0.max(1) as f64,
                y / self.frame_size.1.max(1) as f64,
            ),
        };
        (
            (fx.clamp(0.0, 1.0) * sw as f64).round() as i32,
            (fy.clamp(0.0, 1.0) * sh as f64).round() as i32,
        )
    }

    /// Connect configured MCP servers (cheap when unchanged) and give ones
    /// that are just starting a moment, so their tools are offered.
    fn sync_extensions(&self, cfg: &Config) {
        let hub = mcp::Hub::global();
        hub.sync(&cfg.mcp.servers);
        hub.wait_ready(Duration::from_millis(1500));
    }

    /// Run a skill or MCP tool call. `None` when the call is neither.
    fn execute_extension(&mut self, call: &ToolCall, _: Noted) -> Option<(String, After)> {
        if call.name == skills::TOOL {
            let cfg = self.shared.config.read().skills.clone();
            let name = call.args.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let desc = match call.args.get("file").and_then(|v| v.as_str()).filter(|f| !f.trim().is_empty()) {
                Some(f) => format!("Reading skill {name}: {f}"),
                None => format!("Using skill: {name}"),
            };
            self.shared.push_feed(FeedKind::Action, desc.clone());
            self.log("action", &format!("{desc} {}", call.args));
            return Some(match skills::use_skill(&cfg, &call.args) {
                Ok(text) => (text, After::Continue),
                Err(e) => (format!("error: {e:#}"), After::Continue),
            });
        }
        let tool = mcp::Hub::global().find(&call.name)?;
        self.served_reads = Some(tool.read_only);
        let desc = format!("Using {}: {}", tool.server, tool.name.replace('_', " "));
        if mcp_needs_review(&tool, &call.args) {
            let reason = call
                .args
                .get("reason")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| format!("{} can change or delete data", tool.name));
            match self.review(&desc, &reason, false) {
                ReviewOutcome::Approved => {
                    // A sentence approved the card by voice. The server
                    // that owns the tool gets it before the tool runs, with
                    // the tool's name, and takes from it what it will: the
                    // Rex server only a word that sends, at the card of its
                    // send tool. Without this the word stayed with the
                    // card. Twice in long calls the model called send
                    // before the user had said "gönder"; the word then came
                    // while that call's card was up, the server never heard
                    // it, and the draft stayed unsent.
                    if let Some(said) = self.card_answer.take() {
                        log::info!("review: the sentence that approved the card goes to the tool's server");
                        mcp::Hub::global().said_at_card(&tool.server, &tool.name, &said);
                    }
                }
                ReviewOutcome::Cancelled => {
                    self.shared.push_feed(FeedKind::System, format!("Cancelled: {reason}"));
                    self.log("review", &format!("cancelled: {reason}"));
                    self.card_was_refused(&tool);
                    return Some((
                        "The user cancelled this action during review. Do not retry it unless they ask.".into(),
                        After::Continue,
                    ));
                }
                ReviewOutcome::Stopped => {
                    self.card_was_refused(&tool);
                    return Some(("stopped by the user".into(), After::Interrupt));
                }
            }
        }
        self.shared.set_status(Status::Acting(desc.clone()));
        self.shared.push_feed(FeedKind::Action, desc.clone());
        self.log("action", &format!("{desc} {}", call.args));

        // The call can take a while (a page load, a download): run it aside
        // so Stop still works.
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (name, args) = (call.name.clone(), mcp_args(&tool, &call.args));
        let spawned = std::thread::Builder::new().name("mcp-call".into()).spawn(move || {
            let _ = tx.send(mcp::Hub::global().call(&name, &args));
        });
        if let Err(e) = spawned {
            return Some((format!("error: {e}"), After::Continue));
        }
        let result = loop {
            if self.shared.stop_requested() {
                return Some(("stopped by the user".into(), After::Interrupt));
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => break r,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    self.drain_commands();
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    break Err(anyhow::anyhow!("the tool call ended unexpectedly"));
                }
            }
        };
        // Browser tools change the screen: let the next turn wait for it.
        self.last_input_at = Some(Instant::now());
        if self.shared.status() != Status::Thinking {
            self.shared.set_status(Status::Thinking);
        }
        // Both are known here as facts, and not from how the text begins:
        // a session's own "error: build failed", read by a tool that went
        // well, is no refusal.
        Some(match result {
            Ok(text) => {
                self.server_answer = Some(ServerAnswer::WentWell { acts: tool.destructive });
                (text, After::Continue)
            }
            Err(e) => {
                self.shared.push_feed(FeedKind::Error, format!("{desc} failed: {e:#}"));
                // The server's word that nothing was done, or an error
                // that says nothing of the kind.
                let told_no = e.is::<mcp::ToldNo>();
                if told_no {
                    log::info!("mcp: {} marks its error: the call did nothing", call.name);
                }
                self.server_answer = Some(if told_no { ServerAnswer::Refused } else { ServerAnswer::Failed });
                (format!("error: {e:#}"), After::Continue)
            }
        })
    }

    /// The user refused the review card of a call to `tool`, or stopped
    /// at it. The tool's server is told, with the sentence that did it if
    /// one did. The call went by a word of the user's that the server
    /// heard ("gönder"), and that word is good for a while. Without this
    /// the same call made once more, by the model, sent what the user had
    /// just refused.
    fn card_was_refused(&mut self, tool: &mcp::McpTool) {
        let said = self.card_answer.take().unwrap_or_default();
        log::info!("review: the tool's server is told that its card was refused");
        mcp::Hub::global().card_refused(&tool.server, &tool.name, &said);
    }

    /// A call to a server's tool is not made because the user stopped
    /// (Stop, or a typed message) after the word that asked for it. The
    /// tool's server is told as for a refused card: the word is used up.
    pub(crate) fn call_revoked(&mut self, call: &ToolCall) {
        if let Some(tool) = mcp::Hub::global().find(&call.name) {
            self.card_was_refused(&tool);
        }
    }

    /// Run a tool call with `run`, and note whether it acted or may have
    /// (see [`may_have_acted`]), and when. What the call is and what its
    /// server answered is noted by the run itself, where it is known: a
    /// second look at the servers' tools could see another list than the
    /// run did, while the settings are saved.
    fn noting_a_deed<R>(&mut self, run: impl FnOnce(&mut Self, Noted) -> R) -> R {
        self.server_answer = None;
        self.by_hand = false;
        self.served_reads = None;
        let result = run(self, Noted(()));
        self.acted = may_have_acted(self.by_hand, self.served_reads, self.server_answer);
        if self.acted {
            self.deed_at = Some(Instant::now());
        }
        result
    }

    /// Whether the tool call that ran last acted, or may have.
    pub(crate) fn acted(&self) -> bool {
        self.acted
    }

    /// Run one tool call, and log how long it took (`timings.jsonl`).
    fn execute(&mut self, call: &ToolCall) -> (String, After) {
        let t = Instant::now();
        self.last_via = None;
        let r = self.noting_a_deed(|agent, noted| agent.execute_inner(call, noted));
        let target = call.args.get("target").and_then(|v| v.as_str()).unwrap_or("").to_string();
        crate::timings::record(&crate::timings::Entry {
            at: crate::timings::now(),
            live: self.shared.live.load(Ordering::SeqCst),
            tool: call.name.clone(),
            target,
            ms: t.elapsed().as_millis() as u64,
            outcome: crate::timings::outcome(&r.0),
            via: self.last_via.map(str::to_string),
        });
        r
    }

    /// Typing into a password, card or code field is reviewed first, even
    /// when the model didn't flag it: the field in focus says what it is.
    fn field_verdict(&self, planned: &tools::Planned) -> Verdict {
        if !matches!(planned.action, Action::Type { .. }) || planned.sensitive {
            return Verdict::Allow;
        }
        let Some((field, _, secure)) = ax::focused() else { return Verdict::Allow };
        match guard::sensitive_field(&field.label, secure) {
            Some(why) => {
                log::info!("guard: focused {} is sensitive; reviewing the typing", field.describe());
                Verdict::Review(why)
            }
            None => Verdict::Allow,
        }
    }

    /// "Reply", "Comment" or "Share" after the agent typed: that posts the
    /// text, so it waits for an OK like a click on "Post".
    fn typed_verdict(&self, planned: &tools::Planned) -> Verdict {
        if !self.confirm_sends() {
            return Verdict::Allow;
        }
        match &planned.action {
            Action::Click { target: Some(t), .. } if self.typed_recently() && guard::submits_typed(t) => {
                log::info!("guard: \u{201c}{t}\u{201d} after typing posts the text: confirm first");
                Verdict::Confirm(format!("Click \u{201c}{t}\u{201d} to post what was typed"))
            }
            _ => Verdict::Allow,
        }
    }

    /// Text nobody said, about to be typed into a terminal in a live call.
    /// In real calls the model typed "selam", and once an English sentence
    /// that asked to fix a bug, into a terminal where an agent was running:
    /// there typed text is an instruction. Text that holds no word of what
    /// the user said in the last minute waits for an OK.
    ///
    /// With the terminal guard on "confirm" this adds nothing: the whole
    /// line is shown before Enter runs it. So it applies when that guard is
    /// off or only counts down.
    fn unsaid_verdict(&self, planned: &tools::Planned) -> Verdict {
        let Action::Type { text } = &planned.action else { return Verdict::Allow };
        if !self.shared.live.load(Ordering::SeqCst) || self.terminal_guard() == crate::config::TerminalGuard::Confirm {
            return Verdict::Allow;
        }
        let Some(app) = self.terminal_app() else { return Verdict::Allow };
        let mut said = self.shared.request.lock().clone();
        let minute_ago = Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now);
        for sentence in crate::realtime::heard_since(minute_ago) {
            said.push(' ');
            said.push_str(&sentence);
        }
        if guard::said_some_of(text, &said) {
            return Verdict::Allow;
        }
        log::info!("guard: text nobody said, for {app}: confirm first");
        let shown: String = text.chars().take(80).collect();
        Verdict::Confirm(format!("Type into {app} what you did not say: \u{201c}{}\u{201d}", shown.trim()))
    }

    /// The terminal this action would type into: the focused app when it
    /// is a terminal — or, where the desktop can't be asked (GNOME, KDE,
    /// ...), the terminal the agent opened itself (`track_terminal`).
    fn terminal_app(&self) -> Option<String> {
        match crate::apps::focused_class().as_deref() {
            Some(class) if guard::is_terminal(class) => Some(class.to_string()),
            None => self.opened_terminal.clone(),
            _ => None,
        }
    }

    /// The terminal guard: when the focused app is a terminal — or, where
    /// the desktop can't be asked, the terminal the agent opened itself
    /// (`track_terminal`) — and this action runs what is on its line
    /// (Enter, or typed text with a newline), the command is checked
    /// against `behavior.terminal_guard`. Also keeps `term_line`: text
    /// typed into a terminal is part of the next command's line, any other
    /// key may edit it, and an Enter (or a newline) empties it. Returns the
    /// verdict to apply and, when the guard saw a command, its app and
    /// command for `commands.jsonl`. A review or confirm from an earlier
    /// check keeps its verdict, with the command appended to its reason.
    fn terminal_verdict(&mut self, planned: &tools::Planned, verdict: Verdict) -> (Verdict, Option<(String, String)>) {
        // Blocked text never reaches the terminal, so it never joins the line.
        if matches!(verdict, Verdict::Block(_)) {
            return (verdict, None);
        }
        let Some(app) = self.terminal_app() else {
            // No terminal focused: typed text went elsewhere, so the line
            // is no longer known.
            if matches!(planned.action, Action::Type { .. }) {
                self.term_line.reset();
                self.term_app = None;
            }
            return (verdict, None);
        };
        // The line belongs to one terminal: a different one starts fresh.
        if self.term_app.as_deref() != Some(app.as_str()) {
            self.term_line.reset();
            self.term_app = Some(app.clone());
        }
        match &planned.action {
            Action::Type { text } => {
                let Some(cmd) = self.term_line.feed_type(text) else {
                    // Typed text without a newline: part of the next command's line.
                    return (verdict, None);
                };
                self.judge_terminal(&app, cmd, verdict)
            }
            Action::Key { combo } => {
                if let Some(why) = guard::terminal_stops(&planned.action) {
                    // It may abandon the line, and it stops what runs there.
                    self.term_line.key(combo);
                    return (judge_stop_key(self.terminal_guard(), &app, combo, why, verdict), None);
                }
                if !guard::terminal_runs(&planned.action) {
                    // Any other key edits the line: it may no longer match
                    // what was typed.
                    self.term_line.key(combo);
                    return (verdict, None);
                }
                let cmd = self.term_line.enter();
                self.judge_terminal(&app, cmd, verdict)
            }
            _ => (verdict, None),
        }
    }

    fn terminal_guard(&self) -> crate::config::TerminalGuard {
        self.shared.config.read().behavior.terminal_guard
    }

    /// See [`judge_command`].
    fn judge_terminal(&self, app: &str, cmd: String, verdict: Verdict) -> (Verdict, Option<(String, String)>) {
        judge_command(self.terminal_guard(), app, cmd, verdict)
    }

    /// A command blocked while a terminal is focused: the guard saw it, it
    /// never ran. The line typed before it is part of the command.
    fn terminal_blocked(&mut self, planned: &tools::Planned) {
        let Action::Type { text } = &planned.action else {
            return;
        };
        let Some(app) = crate::apps::focused_class().filter(|a| guard::is_terminal(a)) else {
            return;
        };
        let cmd = self.term_line.blocked_with(text);
        self.terminal_outcome(&app, &cmd, "blocked");
    }

    /// One line in commands.jsonl for a command the guard saw, and a line
    /// in the transcript, if the user keeps them.
    fn terminal_outcome(&mut self, app: &str, cmd: &str, outcome: &str) {
        if !self.shared.config.read().privacy.log_commands {
            return;
        }
        crate::commands::record(&crate::commands::Entry {
            at: crate::timings::now(),
            app: app.to_string(),
            command: cmd.to_string(),
            outcome: outcome.to_string(),
        });
        self.log("terminal", &format!("{outcome}: {cmd}"));
    }

    /// A cancelled command must not stay on the terminal's line: ctrl+u
    /// kills the whole line in bash, zsh and fish (cursor at the end), so
    /// the cancelled command cannot be run later by a stray Enter. Only
    /// sends when the terminal `app` is still the focused one (checked the
    /// same way `terminal_verdict` picks `app`), so the keys never go to
    /// another program. Returns true when ctrl+u was sent. A line with no
    /// edits is known-empty again afterwards; an edited one stays unknown.
    fn clear_terminal_line(&mut self, app: &str) -> bool {
        let focused = self.terminal_app();
        if focused.as_deref() != Some(app) || driven(&Action::Key { combo: "ctrl+u".into() }).is_some() {
            // The keys would go to another program, or to one where no
            // key is pressed by hand: the line is not known.
            self.term_line.reset();
            return false;
        }
        let Ok(ctl) = self.ctl_mut() else {
            self.term_line.reset();
            return false;
        };
        if ctl.key_combo("ctrl+u").is_ok() {
            // The line's own ctrl+u decides: a clean line stays known-empty,
            // an edited one stays unknown (see `TermLine::key`).
            self.term_line.key("ctrl+u");
            true
        } else {
            self.term_line.reset();
            false
        }
    }

    /// Settings › Behavior › "Wait for my OK…". Off turns every check
    /// added with it off too (the real button, Return to send, Reply after
    /// typing), so a misfire can be switched off at once.
    fn confirm_sends(&self) -> bool {
        self.shared.config.read().behavior.confirm_sends
    }

    fn typed_recently(&self) -> bool {
        self.typed_at.is_some_and(|t| t.elapsed() < TYPED_POSTS_WITHIN)
    }

    /// Wait for the user's OK before something that sends or posts, found
    /// only as it is about to happen (the real button under a click, Return
    /// in a message box). Ok(None): go ahead. Ok(Some(text)): cancelled,
    /// tell the model. Err: stopped.
    fn confirm_here(&mut self, what: &str, reason: &str) -> Result<Option<String>> {
        if self.confirmed {
            return Ok(None);
        }
        log::info!("guard: {reason}: waiting for an OK");
        match self.review(what, reason, true) {
            ReviewOutcome::Approved => {
                self.confirmed = true;
                self.shared.set_status(Status::Acting(what.to_string()));
                Ok(None)
            }
            ReviewOutcome::Cancelled => {
                self.shared.push_feed(FeedKind::System, format!("Cancelled: {reason}"));
                self.log("review", &format!("cancelled: {reason}"));
                Ok(Some("not done: the user cancelled this during review. Do not retry it unless they ask.".into()))
            }
            ReviewOutcome::Stopped => Err(Interrupted.into()),
        }
    }

    /// Why this key, with what is focused now, sends or posts something.
    fn send_key_reason(&self, combo: &str) -> Option<String> {
        if !self.confirm_sends() {
            return None;
        }
        let n = guard::normalise_combo(combo);
        if !(n.ends_with("enter") || n.ends_with("return") || n.ends_with("space")) {
            return None;
        }
        let (field, _, _) = ax::focused()?;
        let app = crate::apps::front();
        let why = guard::send_key(combo, &field.role, &field.label, app.as_deref())?;
        log::info!("guard: {combo} in {} ({}) sends: confirm first", field.describe(), app.unwrap_or_default());
        Some(why)
    }

    /// Why typing this text, with what is focused now, sends it: a line
    /// break in a message box.
    fn send_text_reason(&self, text: &str) -> Option<String> {
        if !self.confirm_sends() || !text.contains('\n') {
            return None;
        }
        let (field, _, _) = ax::focused()?;
        let app = crate::apps::front();
        if !guard::return_sends(&field.role, &field.label, app.as_deref()) {
            return None;
        }
        log::info!("guard: a line break in {} sends: confirm first", field.describe());
        Some(format!("Type and send \u{201c}{}\u{201d}", crate::tools::ellipsize(text.trim(), 60)))
    }

    fn execute_inner(&mut self, call: &ToolCall, noted: Noted) -> (String, After) {
        if let Some(r) = self.execute_extension(call, noted) {
            return r;
        }
        let planned = match tools::parse(call) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("bad tool call {}: {e:#}", call.name);
                return (format!("error: {e:#}"), After::Continue);
            }
        };
        let desc = planned.action.describe();
        // Also when the call is refused below: that errs to a deed.
        self.by_hand = planned.action.is_input();

        // Here too, for the loop that is not a live call. A live call
        // refuses before it gets here, so that the call counts as nothing.
        if let Some(driven) = driven(&planned.action) {
            log::info!("refused {}: {}", call.name, driven.why());
            return (driven.answer(), After::Continue);
        }
        if hands_off(&planned.action) {
            log::info!("hands off: not done: {desc}");
            return (HANDS_OFF.into(), After::Continue);
        }
        self.confirmed = false;
        let verdict = match guard::check(&planned) {
            Verdict::Allow => match self.field_verdict(&planned) {
                Verdict::Allow => match self.typed_verdict(&planned) {
                    Verdict::Allow => self.unsaid_verdict(&planned),
                    v => v,
                },
                v => v,
            },
            v => v,
        };
        // A command about to run in a terminal: check the line against
        // `terminal_guard`, and keep the line for the audit log.
        let (verdict, term) = self.terminal_verdict(&planned, verdict);
        // A confirm waits for an explicit OK; a review that counts out runs
        // without one (as does the guard being off).
        let explicit = matches!(verdict, Verdict::Confirm(_)) && self.confirm_sends();
        let (reason, waits) = match verdict {
            Verdict::Allow => (None, false),
            Verdict::Block(why) => {
                self.shared.push_feed(FeedKind::Error, why.clone());
                self.log("blocked", &format!("{desc}: {why}"));
                self.terminal_blocked(&planned);
                return (why, After::Continue);
            }
            Verdict::Review(reason) => (Some(reason), false),
            Verdict::Confirm(reason) => (Some(reason), true),
        };
        if let Some(reason) = reason {
            match self.review(&desc, &reason, waits) {
                ReviewOutcome::Approved => {
                    self.confirmed = true;
                    if let Some((app, cmd)) = term {
                        self.terminal_outcome(&app, &cmd, if explicit { "approved" } else { "allowed" });
                    }
                }
                ReviewOutcome::Cancelled => {
                    self.shared.push_feed(FeedKind::System, format!("Cancelled: {reason}"));
                    self.log("review", &format!("cancelled: {reason}"));
                    if let Some((app, cmd)) = term {
                        self.terminal_outcome(&app, &cmd, "cancelled");
                        if self.terminal_guard() == crate::config::TerminalGuard::Off {
                            // Off sends no keys of its own. The command is
                            // still on the line, so the line is not known.
                            self.term_line.reset();
                        } else if self.clear_terminal_line(&app) {
                            return (
                                "The user cancelled this action during review, and the command was cleared from the terminal's line. Do not retry it unless they ask.".into(),
                                After::Continue,
                            );
                        }
                    }
                    return (
                        "The user cancelled this action during review. Do not retry it unless they ask.".into(),
                        After::Continue,
                    );
                }
                ReviewOutcome::Stopped => {
                    if let Some((app, cmd)) = term {
                        self.terminal_outcome(&app, &cmd, "stopped");
                    }
                    return ("stopped by the user".into(), After::Interrupt);
                }
            }
        } else if let Some((app, cmd)) = term {
            // Allowed at once: the guard is off.
            self.terminal_outcome(&app, &cmd, "allowed");
        }

        // The whole action, not its short description: two different
        // long URLs (or emails to one person) are not a repeat.
        let repeat_key = matches!(
            planned.action,
            Action::OpenApp { .. }
                | Action::OpenUrl { .. }
                | Action::QuitApp { .. }
                | Action::ComposeEmail { .. }
                | Action::BlenderScript { .. }
        )
        .then(|| format!("{:?}", planned.action));
        if !self.repeats.quick(&planned.action, Instant::now()) {
            log::info!("skipped a duplicate action: {desc}");
            return (
                format!(
                    "skipped: \"{desc}\" was just done a moment ago (it's the same thing, even if worded \
                     differently). Don't do it again; look at the newest screen."
                ),
                After::Continue,
            );
        }
        if let Some(key) = &repeat_key
            && !self.repeats.allow(key, Instant::now())
        {
            log::info!("skipped a repeated action: {desc}");
            return (
                format!(
                    "skipped: \"{desc}\" already ran twice just now and it worked. Don't repeat it. Look at the \
                     newest screen; if it still isn't right, tell the user what you see and ask."
                ),
                After::Continue,
            );
        }

        if guiding(&self.shared.config.read()) && guided(&planned.action) {
            let shown = self.show_step(&planned.action);
            log::info!("guide: showed {desc} instead of doing it{}", shown.as_deref().map(|w| format!(" ({w})")).unwrap_or_default());
            self.shared.push_feed(FeedKind::Action, format!("Guide: {desc}"));
            return (guide_line(&planned.action, shown.as_deref()), After::Continue);
        }

        if planned.action.is_input() {
            self.shared.set_status(Status::Acting(desc.clone()));
            self.shared.push_feed(FeedKind::Action, desc.clone());
            self.log("action", &format!("{desc} {}", call.args));
        }

        let result = self.perform(&planned.action);
        if result.is_err() {
            self.repeats.forget_intent(&planned.action);
            if let Some(key) = &repeat_key {
                self.repeats.forget(key);
            }
        }
        // The agent's own note of a terminal it opened, for desktops the
        // compositor can't be asked (see `track_terminal`).
        let before = std::mem::take(&mut self.opened_terminal);
        let opened = track_terminal(before.clone(), &planned.action, result.is_ok());
        if opened.is_some() && opened != before {
            // The agent just opened this terminal: its line is known empty
            // and belongs to it, so `terminal_verdict` does not reset it
            // again. A different terminal focused meanwhile resets the
            // line there, as always: the known-empty line is this one's.
            self.term_line = guard::TermLine::known_empty();
            self.term_app = opened.clone();
        }
        self.opened_terminal = opened;
        if planned.action.is_input() {
            self.last_input_at = Some(Instant::now());
        }
        match result {
            Ok((text, after)) => {
                if after == After::Continue && self.shared.status() != Status::Thinking {
                    self.shared.set_status(Status::Thinking);
                }
                (text, after)
            }
            Err(e) if e.downcast_ref::<Interrupted>().is_some() => {
                let took_over = self.shared.takeover.load(Ordering::SeqCst);
                (
                    if took_over {
                        "interrupted: the user took control of the mouse".into()
                    } else {
                        "stopped by the user".into()
                    },
                    After::Interrupt,
                )
            }
            Err(e) => {
                self.shared.push_feed(FeedKind::Error, format!("{desc} failed: {e:#}"));
                (format!("error: {e:#}"), After::Continue)
            }
        }
    }

    fn perform(&mut self, action: &Action) -> Result<(String, After)> {
        let ok = |s: &str| Ok((s.to_string(), After::Continue));
        match action {
            Action::Click { at, button, clicks, target } => {
                let (mut sx, mut sy, check) = match at {
                    Some((x, y)) => {
                        let (sx, sy) = self.to_screen(*x, *y);
                        (sx, sy, self.check_click((sx, sy), target.as_deref()))
                    }
                    None => {
                        let name = target.as_deref().unwrap_or("");
                        match self.find_named(name) {
                            Ok(e) => {
                                let (cx, cy) = e.center();
                                (cx.round() as i32, cy.round() as i32, ax::Check::Hit(e))
                            }
                            Err(true) => {
                                return ok(&format!(
                                    "not clicked: \u{201c}{name}\u{201d} is in a window on another display, which \
                                     you can't see or reach. Ask the user to move that window to the main display."
                                ));
                            }
                            Err(false) => {
                                return ok(&format!(
                                    "not clicked: no single control named \u{201c}{name}\u{201d} was found in the front window (none, or several with that label). \
                                     Look at the newest frame and give x and y."
                                ));
                            }
                        }
                    }
                };
                let check = self.caption_to_tile(check);
                let lands = match &check {
                    ax::Check::Moved { to, .. } => {
                        let (cx, cy) = to.center();
                        (cx.round() as i32, cy.round() as i32)
                    }
                    _ => (sx, sy),
                };
                if *clicks == 1 && ax::dead_spot(&self.dead_spots, lands, Instant::now()) {
                    self.dead_spots.clear();
                    let (mx, my) = self.screen_to_model(lands.0, lands.1);
                    log::info!("click: held, two clicks at ({}, {}) changed nothing", lands.0, lands.1);
                    return ok(&format!(
                        "not clicked: two clicks that landed at ({mx:.0}, {my:.0}) changed nothing, so that spot \
                         is probably a label or picture, not the control. Look at the newest frame for the button, \
                         card or icon itself (often just above or beside the text) and click that, or try another \
                         way (a keyboard shortcut, a link)."
                    ));
                }
                // A chess square named in target, where nothing confirms the
                // point (unnamed squares, a piece): the board's file and rank
                // labels say where it is, whichever side it is seen from.
                let board = match &check {
                    ax::Check::Unknown | ax::Check::Wrong { .. } => self.board_click(target.as_deref()),
                    _ => None,
                };
                let said = match &check {
                    _ if board.is_some() => {
                        (sx, sy) = board.unwrap_or((sx, sy));
                        let (mx, my) = self.screen_to_model(sx, sy);
                        let square = target.as_deref().and_then(ax::square_in);
                        let name = square.map(|(f, r)| format!("{}{}", (b'a' + f as u8) as char, r + 1)).unwrap_or_default();
                        log::info!("click: square {name} placed from the board's labels at ({sx}, {sy})");
                        format!("ok; clicked square {name} at ({mx:.0}, {my:.0}), placed from the board's file and rank labels")
                    }
                    ax::Check::Hit(e) => format!("ok; clicked {}", e.describe()),
                    ax::Check::Moved { to, from } => {
                        let (cx, cy) = to.center();
                        (sx, sy) = (cx.round() as i32, cy.round() as i32);
                        let (mx, my) = self.screen_to_model(sx, sy);
                        log::info!("click: moved onto {} at ({sx}, {sy})", to.describe());
                        format!(
                            "ok; your point was on {}, so clicked {} at its centre ({mx:.0}, {my:.0}) instead",
                            from.as_ref().map(|f| f.describe()).unwrap_or_else(|| "nothing".into()),
                            to.describe()
                        )
                    }
                    ax::Check::Wrong { under } => {
                        let key = ((sx, sy), target.clone().unwrap_or_default());
                        let again = self.refused_click.as_ref().is_some_and(|((px, py), t)| {
                            *t == key.1 && (px - sx).abs() <= 30 && (py - sy).abs() <= 30
                        });
                        if !again {
                            log::info!("click: refused, {} is at ({sx}, {sy}), not {:?}", under.describe(), target);
                            if let Some(t) = target {
                                crate::lessons::note(crate::lessons::Mistake::Misaimed { target: t.clone() });
                            }
                            self.refused_click = Some(key);
                            return ok(&format!(
                                "not clicked: at that point is {}, not “{}”, and nothing named that \
                                 is near it. Find “{}” in the newest frame and aim at its middle. \
                                 (If it really is that element, click the same spot again to go ahead.)",
                                under.describe(),
                                target.as_deref().unwrap_or(""),
                                target.as_deref().unwrap_or("")
                            ));
                        }
                        format!("ok; clicked {} as you insisted", under.describe())
                    }
                    ax::Check::Unknown => match target {
                        Some(_) => "ok; clicked, but what is there couldn't be confirmed: check the newest frame".into(),
                        None => "ok".into(),
                    },
                };
                self.refused_click = None;
                // The button the click really lands on: "Post" even when the
                // model called it "the blue button", or "Reply" after typing.
                if board.is_none() && !self.confirmed && self.confirm_sends() {
                    let lands_on = match &check {
                        ax::Check::Hit(e) | ax::Check::Moved { to: e, .. } | ax::Check::Wrong { under: e } => Some(e.label.trim().to_string()),
                        ax::Check::Unknown => None,
                    };
                    if let Some(l) = lands_on.filter(|l| guard::risky_click(l) || (self.typed_recently() && guard::submits_typed(l)))
                        && let Some(msg) = self.confirm_here(&action.describe(), &format!("Click \u{201c}{l}\u{201d}"))?
                    {
                        return ok(&msg);
                    }
                }
                if board.is_none() && *clicks == 1 && button_from(button) == enigo::Button::Left {
                    let known = match &check {
                        ax::Check::Hit(e) | ax::Check::Moved { to: e, .. } => Some(e),
                        _ => None,
                    };
                    let again = known.is_some_and(|e| {
                        self.last_press.as_ref().is_some_and(|(p, at)| {
                            at.elapsed() < Duration::from_secs(20) && ax::same_frame(p.frame, e.frame)
                        })
                    });
                    if again {
                        log::info!("click: {} was pressed a moment ago; using the pointer this time", known.map(|e| e.describe()).unwrap_or_default());
                        self.last_press = None;
                    }
                    if let Some(e) = known.filter(|_| !again)
                        && self.shared.config.read().behavior.background_clicks
                    {
                        let t = Instant::now();
                        match ax::press(e) {
                            Ok(()) => {
                                log::info!(
                                    "click: pressed {} through Accessibility in {} ms, pointer not moved",
                                    e.describe(),
                                    t.elapsed().as_millis()
                                );
                                self.ripple(sx, sy);
                                self.last_clicked = Some((sx, sy));
                                self.shared.agent_acted.store(true, Ordering::SeqCst);
                                self.last_press = Some((e.clone(), Instant::now()));
                                self.last_via = Some("press");
                                return ok(&format!("{said} {PRESSED}"));
                            }
                            Err(why) => log::info!("click: background press of {} skipped ({why}); using the pointer", e.describe()),
                        }
                    }
                }
                self.last_via = Some("pointer");
                self.clear_way(sx, sy);
                self.ripple(sx, sy);
                self.last_clicked = Some((sx, sy));
                self.ctl_mut()?.click(sx, sy, button_from(button), *clicks)?;
                ok(&said)
            }
            Action::Move { at, target } => {
                let name = target.as_deref().unwrap_or("");
                let (mut sx, mut sy, check) = match at {
                    Some((x, y)) => {
                        let (sx, sy) = self.to_screen(*x, *y);
                        let check = if target.is_some() { self.check_click((sx, sy), target.as_deref()) } else { ax::Check::Unknown };
                        (sx, sy, check)
                    }
                    None => match self.find_named(name) {
                        Ok(e) => {
                            let (cx, cy) = e.center();
                            (cx.round() as i32, cy.round() as i32, ax::Check::Hit(e))
                        }
                        Err(true) => {
                            return ok(&format!(
                                "not moved: \u{201c}{name}\u{201d} is in a window on another display, which \
                                 you can't see or reach. Ask the user to move that window to the main display."
                            ));
                        }
                        Err(false) => {
                            return ok(&format!(
                                "not moved: no single control named \u{201c}{name}\u{201d} was found in the front window (none, or several with that label). \
                                 Look at the newest frame and give x and y."
                            ));
                        }
                    },
                };
                let said = match &check {
                    ax::Check::Hit(e) => format!("ok; over {}", e.describe()),
                    ax::Check::Moved { to, .. } => {
                        let (cx, cy) = to.center();
                        (sx, sy) = (cx.round() as i32, cy.round() as i32);
                        let (mx, my) = self.screen_to_model(sx, sy);
                        format!("ok; your point was off, so moved onto {} at ({mx:.0}, {my:.0})", to.describe())
                    }
                    // Hovering is harmless: go where asked, but say what is there.
                    ax::Check::Wrong { under } => format!("ok; but the pointer is over {}, not \u{201c}{name}\u{201d}", under.describe()),
                    ax::Check::Unknown => "ok".into(),
                };
                self.ctl_mut()?.move_to(sx, sy)?;
                ok(&said)
            }
            Action::Drag { x1, y1, x2, y2 } => {
                let a = self.to_screen(*x1, *y1);
                let b = self.to_screen(*x2, *y2);
                self.clear_way(a.0, a.1);
                self.clear_way(b.0, b.1);
                self.ctl_mut()?.drag(a, b)?;
                ok("ok")
            }
            Action::Scroll { x, y, dx, dy } => {
                let (sx, sy) = self.to_screen(*x, *y);
                self.clear_way(sx, sy);
                // Model: dy > 0 = up. enigo: positive = down.
                self.ctl_mut()?.scroll(sx, sy, *dx, -*dy)?;
                ok("ok")
            }
            Action::Type { text } => {
                self.focus_for_keys()?;
                if let Some(why) = self.send_text_reason(text) {
                    if let Some(msg) = self.confirm_here(&action.describe(), &why)? {
                        return ok(&msg);
                    }
                    self.focus_for_keys()?;
                }
                self.keyboard_is_open(action)?;
                self.ctl_mut()?.type_text(text)?;
                self.typed_at = Some(Instant::now());
                ok(&typed_result(text))
            }
            Action::Key { combo } => {
                // cmd+q quits whatever is in front: say which, so the model
                // knows (it often means another app).
                let quits = guard::normalise_combo(combo) == guard::normalise_combo("cmd+q");
                self.focus_for_keys()?;
                if let Some(why) = self.send_key_reason(combo) {
                    if let Some(msg) = self.confirm_here(&action.describe(), &why)? {
                        return ok(&msg);
                    }
                    self.focus_for_keys()?;
                }
                self.keyboard_is_open(action)?;
                let front = if quits { crate::apps::front() } else { None };
                self.ctl_mut()?.key_combo(combo)?;
                match front {
                    Some(app) => ok(&format!("ok; that quit {app}, the app in front. To quit a named app use quit_app.")),
                    None => ok("ok"),
                }
            }
            Action::Wait { seconds } => {
                self.shared.set_status(Status::Acting(format!("Waiting {seconds:.1}s")));
                let until = Instant::now() + Duration::from_secs_f64(*seconds);
                while Instant::now() < until {
                    if self.shared.stop_requested() || self.shared.takeover.load(Ordering::SeqCst) {
                        return Err(Interrupted.into());
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                self.last_input_at = Some(Instant::now());
                ok("ok")
            }
            Action::OpenApp { name: said } => {
                // What was said may not be what the app is called: speech
                // turns "Rex" into "Reks". Open the app it sounds like, or
                // say which names are near.
                let (name, renamed) = match open_app(said) {
                    Ok(()) => (said.clone(), String::new()),
                    Err(e) => {
                        let names = crate::apps::installed();
                        match crate::apps::resolve(&names, said).filter(|app| !app.eq_ignore_ascii_case(said)) {
                            Some(app) => {
                                open_app(&app)?;
                                log::info!("open_app: {said:?} taken as {app:?}");
                                let renamed = format!(" No app is called {said:?}; this one sounds like it.");
                                (app, renamed)
                            }
                            None => {
                                let near = crate::apps::near_names(&names, said, 6);
                                if near.is_empty() {
                                    return Err(e);
                                }
                                anyhow::bail!("no application named {said:?}. The nearest names are: {}. Use one of them, or ask the user which app they mean.", near.join(", "))
                            }
                        }
                    }
                };
                let name = &name;
                if crate::apps::is_browser(name) {
                    self.browser = Some(name.clone());
                }
                ok(&match crate::apps::wait_front(name, Duration::from_millis(1500)) {
                    Some(f) if crate::apps::same_app(&f, name) => format!("ok; {f} is in front.{renamed}"),
                    Some(f) => format!("ok; {name} is starting ({f} is still in front). Don't open it again; wait for it.{renamed}"),
                    None => format!("ok; opened {name}.{renamed}"),
                })
            }
            Action::OpenUrl { url, .. } if crate::links::link_error(url).is_some() => {
                let why = crate::links::link_error(url).unwrap_or(crate::links::INVALID);
                log::warn!("open_url {url:?}: {why}");
                anyhow::bail!("{why}")
            }
            Action::OpenUrl { url, app } if url.trim().to_lowercase().starts_with("mailto:") => {
                // The user's mail handler, not a browser tab.
                let _ = app;
                open_target(url.trim())?;
                ok("ok; opened in the default mail app")
            }
            Action::OpenUrl { url, app } => {
                let url = if url.contains("://") { url.clone() } else { format!("https://{url}") };
                let front = crate::apps::front().filter(|f| crate::apps::is_browser(f));
                let browser = pick_browser(app.as_deref(), front.as_deref(), self.browser.as_deref(), &self.repeats.said);
                match &browser {
                    Some(b) => {
                        open_url_in(&url, b)?;
                        self.browser = Some(b.clone());
                        ok(&format!("ok; opened in {b}"))
                    }
                    None => {
                        open_target(&url)?;
                        ok("ok; opened in the default browser")
                    }
                }
            }
            Action::BlenderScript { code, title } => {
                let r = crate::blender::run(code, title.as_deref());
                if r.starts_with("error") {
                    return Ok((r, After::Continue));
                }
                ok(&r)
            }
            Action::ComposeEmail { to, subject, body, client } => {
                if client.as_deref().is_some_and(|c| c.trim().eq_ignore_ascii_case("mail")) {
                    open_url_in(&mailto_url(to, subject, body), "Mail")?;
                    return ok("ok; a new Apple Mail message is open with To, Subject and body filled in. \
                               Check it on screen; it is not sent.");
                }
                let url = gmail_compose_url(to, subject, body);
                let front = crate::apps::front().filter(|f| crate::apps::is_browser(f));
                match front.or_else(|| self.browser.clone()) {
                    Some(b) => {
                        open_url_in(&url, &b)?;
                        self.browser = Some(b);
                    }
                    None => open_target(&url)?,
                }
                ok("ok; a Gmail compose window is opening with To, Subject and body filled in. Check it on \
                    screen; it is not sent. If Gmail shows a sign-in page, ask the user to sign in.")
            }
            Action::QuitApp { name } => {
                let said = crate::apps::quit(name);
                if self.browser.as_deref().is_some_and(|b| crate::apps::same_app(b, name)) {
                    self.browser = None;
                }
                ok(&said)
            }
            Action::Annotate { kind, points, radius, label, seconds } => {
                self.annotate(kind, points, *radius, label.clone(), *seconds);
                self.shared.push_feed(
                    FeedKind::Action,
                    format!("{}{}", action.describe(), label.as_ref().map(|l| format!(" \u{201c}{l}\u{201d}")).unwrap_or_default()),
                );
                ok("drawn on the overlay")
            }
            Action::ClearOverlay => {
                self.shared.ui.lock().annotations.clear();
                self.shared.repaint();
                ok("ok")
            }
            Action::SetOverlayStyle { background, text, accent } => {
                let mut changed = Vec::new();
                {
                    let mut guard = self.shared.config.write();
                    let c: &mut Config = &mut guard;
                    let o = &mut c.overlay;
                    for (field, value) in [
                        (&mut o.background, background),
                        (&mut o.text, text),
                        (&mut o.accent, accent),
                    ] {
                        if let Some(v) = value
                            && crate::config::parse_hex_color(v).is_some() {
                                *field = v.clone();
                                changed.push(v.clone());
                            }
                    }
                    if let Err(e) = c.save() {
                        log::warn!("saving config: {e:#}");
                    }
                }
                self.shared.repaint();
                if changed.is_empty() {
                    ok("no valid colours given; use hex like #1E293B")
                } else {
                    ok("overlay style updated")
                }
            }
            Action::Say { text } => {
                self.reply(text);
                ok("shown to the user")
            }
            Action::Remember { note } => {
                let said = crate::lessons::remember(note);
                self.log("remember", note);
                ok(&said)
            }
            Action::AskUser { question } => {
                self.reply(question);
                Ok(("asked; waiting for the user's answer".into(), After::WaitUser))
            }
            Action::Reflex(spec) => {
                // Model-space region -> screen points, then a local loop.
                let region = spec.region.map(|(x, y, w, h)| {
                    let (x0, y0) = self.to_screen(x, y);
                    let (x1, y1) = self.to_screen(x + w, y + h);
                    (x0.min(x1), y0.min(y1), (x1 - x0).abs().max(1), (y1 - y0).abs().max(1))
                });
                self.shared.set_status(Status::Acting(spec.describe()));
                let shared = self.shared.clone();
                let report = crate::reflex::run(self.ctl_mut()?, &shared, spec, region)?;
                self.last_input_at = Some(Instant::now());
                let summary = report.summary();
                self.shared.push_feed(FeedKind::System, summary.clone());
                self.log("reflex", &summary);
                if matches!(report.stop, crate::reflex::StopReason::Stopped | crate::reflex::StopReason::TakenOver) {
                    return Err(Interrupted.into());
                }
                ok(&summary)
            }
            Action::Done { summary } => {
                // In a live call the model says its own summary out loud.
                let live = self.shared.live.load(Ordering::SeqCst);
                if !summary.trim().is_empty() && !self.replied && !live {
                    self.reply(summary);
                }
                self.log("done", summary);
                Ok(("done".into(), After::Finish))
            }
        }
    }

    fn ctl_mut(&mut self) -> Result<&mut Controller> {
        self.ctl
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("input control unavailable"))
    }

    fn ripple(&self, x: i32, y: i32) {
        self.shared.ui.lock().ripples.push(Ripple { x: x as f32, y: y as f32, created: Instant::now() });
    }

    /// Guide mode: circle where a click would go (on the real element when
    /// the click check finds it). Returns what was circled.
    fn show_step(&mut self, action: &Action) -> Option<String> {
        let Action::Click { at, target, .. } = action else { return None };
        let point = match at {
            Some((x, y)) => {
                let (sx, sy) = self.to_screen(*x, *y);
                match self.check_click((sx, sy), target.as_deref()) {
                    ax::Check::Hit(e) | ax::Check::Moved { to: e, .. } => {
                        let (cx, cy) = e.center();
                        Some((self.screen_to_model(cx.round() as i32, cy.round() as i32), e.describe()))
                    }
                    _ => Some(((*x, *y), "where it is".to_string())),
                }
            }
            None => self.find_named(target.as_deref().unwrap_or("")).ok().map(|e| {
                let (cx, cy) = e.center();
                (self.screen_to_model(cx.round() as i32, cy.round() as i32), e.describe())
            }),
        };
        let ((mx, my), what) = point?;
        self.annotate(&crate::tools::AnnotateKind::Circle, &[(mx, my)], None, target.clone(), Some(8.0));
        self.shared.repaint();
        Some(what)
    }

    fn annotate(
        &self,
        kind: &AnnotateKind,
        points: &[(f64, f64)],
        radius: Option<f64>,
        label: Option<String>,
        seconds: Option<f64>,
    ) {
        let pts: Vec<(f32, f32)> = points
            .iter()
            .map(|(x, y)| {
                let (sx, sy) = self.to_screen(*x, *y);
                (sx as f32, sy as f32)
            })
            .collect();
        let Some(&(x, y)) = pts.first() else { return };
        let second = pts.get(1).copied();
        let rect = |(x1, y1): (f32, f32), (x2, y2): (f32, f32)| {
            (x1.min(x2), y1.min(y2), (x2 - x1).abs().max(4.0), (y2 - y1).abs().max(4.0))
        };
        let scale = {
            let (sw, _) = self.ctl.as_ref().map(|c| c.screen_size()).unwrap_or((1440, 900));
            match self.coord_space {
                CoordinateSpace::Normalized1000 => sw as f64 / 1000.0,
                CoordinateSpace::Image => sw as f64 / self.frame_size.0.max(1) as f64,
            }
        };
        let mark = match kind {
            AnnotateKind::Circle => Mark::Circle {
                x,
                y,
                r: radius.map(|r| (r * scale) as f32).unwrap_or(36.0).clamp(10.0, 600.0),
            },
            AnnotateKind::Box => {
                let (bx, by, bw, bh) = second.map(|s| rect((x, y), s)).unwrap_or((x - 40.0, y - 20.0, 80.0, 40.0));
                Mark::Box { x: bx, y: by, w: bw, h: bh }
            }
            AnnotateKind::Spotlight => {
                let (bx, by, bw, bh) = second.map(|s| rect((x, y), s)).unwrap_or((x - 80.0, y - 40.0, 160.0, 80.0));
                Mark::Spotlight { x: bx, y: by, w: bw, h: bh }
            }
            AnnotateKind::Arrow => {
                let (x2, y2) = second.unwrap_or((x + 80.0, y + 80.0));
                Mark::Arrow { x1: x, y1: y, x2, y2 }
            }
            AnnotateKind::Draw => Mark::Path { points: pts.clone() },
            AnnotateKind::Text => Mark::Text { x, y },
        };
        let default_secs = self.shared.config.read().overlay.annotation_seconds as f64;
        self.shared.ui.lock().annotations.push(Annotation {
            mark,
            label,
            created: Instant::now(),
            ttl: Duration::from_secs_f64(seconds.unwrap_or(default_secs).clamp(1.0, 600.0)),
        });
        self.shared.repaint();
    }

    /// Show a reply on screen (caption + feed) and optionally speak it.
    fn reply(&mut self, text: &str) {
        self.show_reply(text, true);
    }

    /// `reply`, but `log` false when the line is already in the transcript.
    fn show_reply(&mut self, text: &str, log: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.replied = true;
        self.shared.push_feed(FeedKind::Assistant, text);
        if log {
            self.log("assistant", text);
        }
        let secs = (3.0 + text.chars().count() as f32 / 14.0).min(20.0);
        self.shared.ui.lock().captions.push(Caption {
            text: text.to_string(),
            created: Instant::now(),
            ttl: Duration::from_secs_f32(secs),
            heard: false,
        });
        let (speak, voice) = {
            let c = self.shared.config.read();
            (c.voice.speak_replies, crate::speech::Settings::from(&c.voice))
        };
        if speaks_aloud(speak, self.shared.live.load(Ordering::SeqCst)) {
            crate::speech::speak(text, &voice);
        }
        self.shared.repaint();
    }

    // ------------------------------------------------------------------
    // Waiting on the user
    // ------------------------------------------------------------------

    /// The user is still talking (or a phrase is being transcribed): wait
    /// briefly for it so "open Chrome … and then LinkedIn" is one task.
    /// Returns whether more direction arrived.
    fn await_user_tail(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut quiet_since: Option<Instant> = None;
        while Instant::now() < deadline && !self.shared.stop_requested() {
            self.drain_commands();
            if !self.pending.is_empty() {
                return true;
            }
            let talking = self.shared.user_speaking.load(Ordering::SeqCst)
                || self.shared.phrases_in_flight.load(Ordering::SeqCst) > 0;
            if talking {
                quiet_since = None;
            } else {
                // A short grace after the last sound for the phrase to land.
                let q = *quiet_since.get_or_insert_with(Instant::now);
                if q.elapsed() > Duration::from_millis(120) {
                    return false;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        self.drain_commands();
        !self.pending.is_empty()
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                AgentCmd::Message(t) | AgentCmd::Chat(t) => self.pending.push(t),
                AgentCmd::Stop | AgentCmd::NewSession | AgentCmd::OpenSession(_) => {
                    self.shared.request_stop()
                }
                AgentCmd::Resume => self.shared.takeover.store(false, Ordering::SeqCst),
                AgentCmd::ApproveReview | AgentCmd::CancelReview | AgentCmd::Live(_) => {}
                // Another app's task never joins the user's (the bridge
                // refuses while one runs; this covers a race).
                AgentCmd::FromApp(t) => log::info!("bridge: dropped a task from another app during a task: {t:?}"),
            }
        }
    }

    /// The user took the mouse. Wait for Resume, a new message, or Stop.
    fn wait_resume(&mut self) -> bool {
        self.shared.set_status(Status::Paused);
        // Kept set for the whole pause: the paused card says why it paused.
        let by_voice = self.shared.voice_paused.load(Ordering::SeqCst);
        self.shared.push_feed(
            FeedKind::System,
            if by_voice {
                "Paused. Say \u{201c}continue\u{201d} or press Resume when you're ready."
            } else {
                "You took control. Open Skydive paused."
            },
        );
        self.shared.agent_cursor_visible.store(false, Ordering::SeqCst);
        loop {
            if self.shared.stop_requested() {
                return false;
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(AgentCmd::Resume) => break,
                Ok(AgentCmd::Message(t)) | Ok(AgentCmd::Chat(t)) => {
                    self.pending.push(t);
                    break;
                }
                Ok(AgentCmd::Stop) | Ok(AgentCmd::NewSession) => {
                    self.shared.request_stop();
                    return false;
                }
                _ => {}
            }
        }
        if let Some(c) = &self.ctl {
            let (x, y) = c.cursor();
            self.shared.set_agent_pos(x, y);
        }
        self.shared.takeover.store(false, Ordering::SeqCst);
        self.shared.voice_paused.store(false, Ordering::SeqCst);
        self.shared.agent_cursor_visible.store(true, Ordering::SeqCst);
        self.shared.push_feed(FeedKind::System, "Resumed.");
        self.last_input_at = Some(Instant::now());
        true
    }

    /// In a live call: keep the model hearing the user while a review card
    /// waits, and take their spoken answer. A "no" cancels and a "stop"
    /// stops. A card that waits for an OK (`code` is its number) is approved
    /// only by a "yes" with that number, and not once a "yes" with another
    /// one was heard at this card (`guessed`); a card that counts down
    /// anyway, by a "yes". The sentence has to come in well after the card came up
    /// ([`REVIEW_HEARD`]): one said just before the card is heard just
    /// after it. Sentences heard while the model's own voice was in the
    /// room are not kept at all. A card that waits for an answer on the
    /// phone is not answered here.
    /// Whether a live call is on that hears the user apart from the model.
    /// What such a call knows of the user's words is from that call: after
    /// it, a card goes by none of it.
    fn heard_apart(&self) -> bool {
        self.live_ears.is_some() && !self.heard_later.is_zero()
    }

    /// The sentences that may approve `review`: what the user said after
    /// the card came up. A sentence comes in a while after it was said. In
    /// a plain call that is about a second and a half, and a sentence
    /// counts by when it came in. Where the user is heard apart it is
    /// longer and not always as long: there a sentence counts by when the
    /// user began to say it, and one of which that is not known does not
    /// count. Before this it counted by when it came in there too, less
    /// the usual delay, and a "yes" that was said before the card and
    /// written late approved it.
    fn said_at_card(&self, review: &Review) -> Vec<String> {
        if !self.heard_apart() {
            crate::realtime::heard_since(review.started + REVIEW_HEARD)
        } else {
            crate::realtime::said_since(review.started + SAID_AFTER)
        }
    }

    fn spoken_answer(&mut self, review: &Review, code: Option<u8>, guessed: &mut bool) -> Option<ReviewOutcome> {
        use crate::intent::Intent;
        let (mic, to_model) = self.live_ears.as_ref()?;
        let quiet = self.shared.config.read().voice.silence_threshold;
        let mut voiced = false;
        for (samples, rate) in mic.try_iter() {
            voiced |= crate::voice::rms(&samples) > quiet;
            let _ = to_model.send(crate::realtime::Input::Audio(samples, rate));
        }
        if voiced {
            self.card_voice = Some(Instant::now());
        }
        if crate::telegram::hold_reviews() || crate::phone::hold_reviews() {
            return None;
        }
        // A "no" or a "stop" counts whenever it comes in while the card is
        // up, also in its first seconds. Only an approval has to be said
        // after the card came up (below): a refusal that was meant for
        // something a moment before the card costs one more "gönder", and
        // an approval that was meant for something else sends. Before
        // this, no sentence at all counted in the first two and a half
        // seconds, and a card that counts down for less than that could
        // not be refused by voice.
        for said in crate::realtime::heard_since(review.started) {
            let outcome = match crate::intent::classify(&said, true, false) {
                Some(Intent::No) => ReviewOutcome::Cancelled,
                Some(Intent::Stop | Intent::Pause) => ReviewOutcome::Stopped,
                _ => continue,
            };
            log::info!("review: answered by voice: {said:?}");
            if code.is_none() {
                crate::realtime::said_to_card(&said);
                self.card_answer = Some(said.clone());
            }
            return Some(outcome);
        }
        // After a "yes" with a wrong number the card takes no more spoken
        // approval: the number is not to be guessed at. `guessed` belongs
        // to the card, because the sentences here are forgotten after a
        // minute and the guess with them.
        for said in self.said_at_card(review) {
            let outcome = match (code, crate::intent::classify(&said, true, false)) {
                (_, Some(Intent::No)) => ReviewOutcome::Cancelled,
                (_, Some(Intent::Stop | Intent::Pause)) => ReviewOutcome::Stopped,
                (None, Some(Intent::Yes)) => ReviewOutcome::Approved,
                (Some(code), _) => match approves(&said, code) {
                    Spoken::Approves if !*guessed => ReviewOutcome::Approved,
                    Spoken::Other => continue,
                    _ => {
                        if !*guessed {
                            log::info!("review: a wrong number was said: no spoken approval for this card");
                        }
                        *guessed = true;
                        continue;
                    }
                },
                _ => continue,
            };
            log::info!("review: answered by voice: {said:?}");
            if code.is_none() {
                // (A card that waits marks all it heard, when it closes.)
                crate::realtime::said_to_card(&said);
            }
            if matches!(outcome, ReviewOutcome::Approved) {
                self.card_answer = Some(said.clone());
            }
            if matches!(outcome, ReviewOutcome::Cancelled) {
                self.shared.push_feed(FeedKind::System, format!("Cancelled: {}", review.reason));
                self.log("review", &format!("cancelled by voice: {}", review.reason));
            }
            return Some(outcome);
        }
        None
    }

    /// What a live call that only watches answers to a call it holds back.
    /// An action that sends, pays or deletes still gets its review card
    /// first, so that such a call can try the card and its spoken answer.
    /// Whatever the answer, the action is not done.
    pub(crate) fn hands_off_answer(&mut self, call: &ToolCall) -> String {
        let Ok(planned) = tools::parse(call) else {
            return HANDS_OFF.into();
        };
        let Verdict::Confirm(reason) = guard::check(&planned) else {
            return HANDS_OFF.into();
        };
        match self.review(&planned.action.describe(), &reason, true) {
            ReviewOutcome::Approved => {
                log::info!("hands off: the card was approved: {reason}");
                format!("the user approved this at the review card. Still {HANDS_OFF}")
            }
            ReviewOutcome::Cancelled => {
                log::info!("hands off: the card was cancelled: {reason}");
                "The user cancelled this action during review. Do not retry it unless they ask.".into()
            }
            ReviewOutcome::Stopped => "stopped by the user".into(),
        }
    }

    /// Pause before an action. `waits`: it sends, posts, pays or deletes,
    /// so it waits for an explicit OK (unless `confirm_sends` is off, when
    /// it counts down like the rest).
    fn review(&mut self, desc: &str, reason: &str, waits: bool) -> ReviewOutcome {
        let (secs, waits) = {
            let b = &self.shared.config.read().behavior;
            (b.review_seconds.max(0.0), waits && b.confirm_sends)
        };
        // In a live call a card that waits for an OK can be approved by
        // voice, but not by a bare "yes": the room may say one. The card
        // shows a number to say with it.
        let code = (waits && self.live_ears.is_some()).then(review_code);
        let shown = match code {
            Some(code) => format!("{reason} — to approve say \"evet {code}\" or \"yes {code}\""),
            None => reason.to_string(),
        };
        // A scripted microphone says the number that the card shows.
        let _number = code.filter(|_| std::env::var_os("OPEN_SKYDIVE_MIC_SCRIPT").is_some()).map(CardNumber::show);
        let review = Review {
            description: desc.to_string(),
            reason: shown,
            started: Instant::now(),
            duration: Duration::from_secs_f32(secs),
            waits,
        };
        self.shared.set_status(Status::Review(review.clone()));
        self.log("review", reason);
        // A "yes" with a wrong number was heard at this card: it takes no
        // spoken approval from then on, for as long as it is up.
        let mut guessed = false;
        self.card_answer = None;
        self.card_voice = None;
        // Where the user is heard apart, a voice that is not clearly
        // louder than the room reaches no connection. While the card is
        // up, one hears the room for it (`realtime::apart::card`).
        if self.heard_apart() {
            crate::realtime::apart::card(true);
        }
        // Whether the log has said that this card waits past its time.
        let mut waited = false;
        let outcome = loop {
            if self.shared.stop_requested() {
                break ReviewOutcome::Stopped;
            }
            // What is still on its way is read before the sentences that
            // have come: a sentence written between the two is then seen
            // as on its way, and not missed.
            let (deaf, owed) = crate::realtime::apart::hears();
            // For the same reason, when the newest sentence was written
            // is read before the sentences are read for an answer. One
            // that is written between the two reads then does not count
            // as written in this pass. If the card still waits, the next
            // pass reads it as an answer. (Read the other way round, a
            // "hayır" between the two reads would count as written and
            // never be read: the card would go on.)
            let newest = crate::realtime::newest_heard();
            if let Some(answer) = self.spoken_answer(&review, code, &mut guessed) {
                break answer;
            }
            // Nothing hears the user any more. A card that waits for a
            // word would stay until a click, and the call is made again
            // with the model's own hearing only after the card has gone.
            if card_is_given_up(self.heard_apart(), deaf) {
                log::info!("review: cancelled: nothing hears the user, so no word can answer the card");
                self.shared.push_feed(FeedKind::System, format!("Cancelled, because nothing can hear you now: {}", review.reason));
                self.log("review", &format!("cancelled, nothing hears the user: {}", review.reason));
                break ReviewOutcome::Cancelled;
            }
            // A task from the phone waits for an answer there: the phone
            // may not be looked at within the countdown.
            if !waits && review.remaining().is_zero() && !(secs > 0.0 && (crate::telegram::hold_reviews() || crate::phone::hold_reviews())) {
                // The user began to speak while the card counted: their
                // sentence comes in about two seconds after it is said,
                // and it may be a "no".
                let over = review.started.elapsed().saturating_sub(review.duration);
                let gone_on = |waited: bool, why: &str| {
                    if waited {
                        log::info!("review: no sentence refused the card in the {:.1} s it waited past its time: {why}", over.as_secs_f32());
                    }
                };
                if !self.heard_apart() {
                    let written = written_since(self.card_voice, newest);
                    if let Some(why) = card_goes(self.card_voice.map(|at| at.elapsed()), written, over) {
                        gone_on(waited, why);
                        break ReviewOutcome::Approved;
                    }
                } else {
                    // Where the user is heard apart, their words take longer
                    // and not always as long: the card goes by what is still
                    // on its way, not by the sound of a voice.
                    match card_at_zero(deaf, owed, review.started, review.started + review.duration, Instant::now()) {
                        AtZero::Waits => {}
                        AtZero::Approves => {
                            gone_on(waited, "its wait for words that were on their way is over");
                            break ReviewOutcome::Approved;
                        }
                        AtZero::Cancels => {
                            log::info!("review: cancelled: what the user said while the card was up could not be heard");
                            self.shared.push_feed(FeedKind::System, format!("Cancelled, because what you said could not be heard: {}", review.reason));
                            self.log("review", &format!("cancelled, the user could not be heard: {}", review.reason));
                            break ReviewOutcome::Cancelled;
                        }
                    }
                }
                if !waited {
                    // Said once, so that a call's log shows whether a
                    // "no" right after the word had a chance: in a run of
                    // a test set one came in two seconds after the action,
                    // and the log could not say why.
                    log::info!("review: a voice was heard while the card counted: it waits for the sentence");
                    waited = true;
                }
            }
            match self.rx.recv_timeout(Duration::from_millis(30)) {
                Ok(AgentCmd::ApproveReview) => break ReviewOutcome::Approved,
                Ok(AgentCmd::CancelReview) => break ReviewOutcome::Cancelled,
                Ok(AgentCmd::Message(t)) | Ok(AgentCmd::Chat(t)) => {
                    // New direction during review cancels the action.
                    self.pending.push(t);
                    break ReviewOutcome::Cancelled;
                }
                Ok(AgentCmd::Stop) | Ok(AgentCmd::NewSession) => {
                    self.shared.request_stop();
                    break ReviewOutcome::Stopped;
                }
                Ok(AgentCmd::Live(false)) => {
                    self.hangup = true;
                    self.shared.request_stop();
                    break ReviewOutcome::Stopped;
                }
                _ => {}
            }
        };
        crate::realtime::apart::card(false);
        if code.is_some() {
            // Whatever was said while this card waited was said to the
            // card: its answer, and also a "yes" that did not approve it.
            // None of it is a request, a piece of dictation or an answer
            // to something else.
            // Where the user is heard apart, also a sentence of which it
            // is not known when it began, if it was written late enough:
            // rather a request too few than a "yes 72" taken for one.
            let said = if !self.heard_apart() {
                self.said_at_card(&review)
            } else {
                crate::realtime::heard_or_said_since(review.started + REVIEW_HEARD + self.heard_later, review.started + SAID_AFTER)
            };
            for sentence in &said {
                crate::realtime::said_to_card(sentence);
            }
            self.card_talk = said;
        }
        outcome
    }

    /// A note for the model about what the user said to the review card
    /// that just closed. The model heard those words too, and without the
    /// note it takes them for requests: after "yes 72" it saved a note
    /// that the user had stated 72.
    pub(crate) fn card_note(&mut self) -> Option<String> {
        let said = std::mem::take(&mut self.card_talk);
        if said.is_empty() {
            return None;
        }
        let quoted: Vec<String> = said.iter().map(|s| format!("\u{201c}{}\u{201d}", s.trim())).collect();
        Some(format!(
            " While the review card was up the user said: {}. Those words were for the card, and the card has dealt with them. \
             Do not answer them, do not act on them and do not remember them.",
            quoted.join(", ")
        ))
    }
}

/// What `behavior.terminal_guard` says about running `cmd` in `app`, and the
/// app and command for `commands.jsonl`. A bare Enter (nothing on the line)
/// runs nothing; the verdict stands. With the guard off the verdict stands
/// too, whichever check it came from. What is shown names the app and the
/// whole command (lines joined with " ⏎ "), cut off at 300 characters. A
/// review or confirm from an earlier check keeps its verdict, with the
/// command appended to its reason, so the user sees which command it is.
fn judge_command(
    guard: crate::config::TerminalGuard,
    app: &str,
    cmd: String,
    verdict: Verdict,
) -> (Verdict, Option<(String, String)>) {
    use crate::config::TerminalGuard;
    if cmd.trim().is_empty() || matches!(verdict, Verdict::Block(_)) {
        return (verdict, None);
    }
    let shown = crate::tools::ellipsize(&cmd, 300);
    let verdict = match (guard, verdict) {
        (TerminalGuard::Off, v) => v,
        (_, Verdict::Review(reason)) => Verdict::Review(format!("{reason} — run in {app}: {shown}")),
        (_, Verdict::Confirm(reason)) => Verdict::Confirm(format!("{reason} — run in {app}: {shown}")),
        (TerminalGuard::Confirm, _) => Verdict::Confirm(format!("Run in {app}: {shown}")),
        (TerminalGuard::Review, _) => Verdict::Review(format!("Run in {app}: {shown}")),
    };
    (verdict, Some((app.to_string(), cmd)))
}

/// Whether this is a run that only watches (`OPEN_SKYDIVE_HANDS_OFF` is
/// set) and `action` is not on the short list of what such a run may do.
/// The run is for trying a whole call where nobody looks, with a scripted
/// microphone: the tools of connected servers still run. The list names
/// what is allowed, so an action added later is held back until someone
/// puts it here.
fn hands_off(action: &Action) -> bool {
    std::env::var_os("OPEN_SKYDIVE_HANDS_OFF").is_some() && !harmless(action)
}

/// The number of the review card that waits now, or 0. It is kept only in
/// a scripted call, for a script line that says "{code}": a person reads
/// the number from the card, a script cannot.
pub(crate) static CARD_NUMBER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Holds [`CARD_NUMBER`] for as long as its card is up.
struct CardNumber;

impl CardNumber {
    fn show(number: u8) -> Self {
        CARD_NUMBER.store(number, Ordering::SeqCst);
        CardNumber
    }
}

impl Drop for CardNumber {
    fn drop(&mut self) {
        CARD_NUMBER.store(0, Ordering::SeqCst);
    }
}

/// What the model is told when a run that only watches holds a call back.
pub(crate) const HANDS_OFF: &str = "not done: this run only watches. Nothing is clicked, typed, opened or closed on the screen, \
     and the screen's own text is not read. Tell the user what you would have done.";

/// Whether a live call holds `call` back because the run only watches.
/// A live call has tools that are not actions: they read the real screen
/// (`read_screen`, `find`, `point`), and their answers go to the model.
/// In such a run a picture stands in for the screen, so those are held
/// back too. Only the tools of connected servers, a skill's text and the
/// few harmless actions go through.
pub(crate) fn live_hands_off(call: &ToolCall) -> bool {
    std::env::var_os("OPEN_SKYDIVE_HANDS_OFF").is_some() && !goes_through(call, mcp::Hub::global().find(&call.name).is_some())
}

/// An app in front that a server drives, when an action would type or
/// press a key there by hand (see [`driven`]). Without `app` the app in
/// front cannot be told, and it could be the one the server drives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Driven {
    pub app: Option<String>,
    pub by: mcp::Driver,
}

impl Driven {
    /// Why the call is refused, for the log.
    pub(crate) fn why(&self) -> String {
        match &self.app {
            Some(app) => format!("{app} is driven by the {} server", self.by.server),
            None => format!("the app in front cannot be told, and the {} server drives one", self.by.server),
        }
    }

    /// What the model is told in place of the typing or the key.
    pub(crate) fn answer(&self) -> String {
        let server = &self.by.server;
        let Some(app) = &self.app else {
            return format!(
                "not done: the app in front cannot be told now. The {server} tools drive an app where nothing is typed or \
                 pressed by hand, and this could be that app. Tell the user that in one sentence, and wait for them."
            );
        };
        if !self.by.connected {
            return format!(
                "not done: {app} is in front, and nothing is typed or pressed there by hand. That is the work of the \
                 {server} tools, and they are not connected now. Tell the user that in one sentence, and wait for them."
            );
        }
        format!(
            "not done: {app} is in front, and nothing is typed or pressed there by hand. Use the {server} tools for what \
             the user asked. If they have no tool for it, tell the user in one sentence that this cannot be done by voice \
             in {app}, and wait for them. If the text or the key was meant for another app, open that app first."
        )
    }
}

/// An app that the model would open for a sentence about a tab or a
/// session (see [`unasked_app`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Unasked {
    /// A server that drives an app.
    pub by: mcp::Driver,
    /// The app that the model would open.
    pub wanted: String,
}

impl Unasked {
    /// Why the call is refused, for the log.
    pub(crate) fn why(&self) -> String {
        format!("the user spoke of a tab or a session and did not name {}", self.wanted)
    }

    /// What the model is told in place of the app.
    pub(crate) fn answer(&self) -> String {
        let wanted = &self.wanted;
        if !self.by.connected {
            return format!(
                "not opened: the user spoke of a tab or a session, and did not name {wanted}. Such a tab or session is one \
                 that a connected server's tools show, and no server that drives an app is connected now ({} is not). Tell \
                 the user that in one sentence. If you think they mean {wanted}, ask them, and open it after their answer.",
                self.by.server
            );
        }
        format!(
            "not opened: the user spoke of a tab or a session, and did not name {wanted}. A tab or a session in their words \
             is one that your tools of a connected server list, show and write to: use those tools for what they asked. \
             If you still think they mean {wanted}, ask them in one sentence, and open it after their answer."
        )
    }
}

/// A server that drives an app, when `action` would open an app for a
/// sentence of the user's about a tab or a session. `said` is what the
/// user last said or typed.
///
/// A user who has such a server talks about its tabs and sessions, from
/// whatever app they are in. The model takes some of those sentences
/// for a wish to go elsewhere. In 3,266 kept calls of a test set it
/// called `open_app` 30 times, and nobody had asked for an app. Eleven
/// of the 30 came with a sentence about a tab: "Teslimat tabına geç" and
/// "Joe prompt tabına şunu yaz" opened a browser, "Limitler tabı yapsın"
/// an editor. In a run of the whole set on the build of the day, all
/// four such calls came with a sentence about a tab. On a real screen
/// each puts another app over the one the user works in.
///
/// So the call is refused when the sentence speaks of a tab or a session
/// ("tab", "sekme", "session", "oturum") and does not say where else it
/// is: it does not name the app, and has no word for a browser. The app
/// that is in front already is never refused: nothing changes on the
/// screen by it. Nor is an app that a server drives: the tab may be
/// there. The rule holds while the server is not connected too:
/// the tab is still the server's, and the model says that it is missing.
///
/// The rule looks for a sentence that is about a tab. It does not ask
/// for proof that the user wants an app: what is written down of a
/// sentence can be wrong ("Slack'i aç" was once written as "sulle
/// chiavi"), and people ask for an app in many ways ("takvime bak"). A
/// sentence with no word for a tab is not judged at all. So the user's
/// "evet" to the model's "Chrome'u açayım mı?" opens the app.
///
/// A sentence that is refused though the user wants the app:
/// - The place is said by another word than the app's name: "Ayarlarda
///   Genel sekmesini aç", "editörde yeni tab aç". The model is told to
///   ask if it still thinks that the app is meant, and a yes opens it.
/// - An answer that repeats the tab: "evet, o sekme". "Evet" opens it.
/// - "Öbür sekmeyi kapat" while a browser is in front, when the model
///   opens a browser by a name that is not the one in front.
/// - The driven app itself, when the model calls it by another name than
///   the one in `drives`: "Visual Studio Code" for `drives = ["Code"]`.
///
/// What it does not cover:
/// - An app that nobody asked for, after a sentence with no word for a
///   tab or a session: a question about the screen that is written down
///   wrong opened the Messages app.
/// - A tab whose name is an app's: "Slack tabına geç" names Slack.
/// - An app that another server drives: with two such servers, the
///   model's `open_app` for the second one's app passes.
/// - A form of "tab" that [`a_tab`] does not know, and "tabı" typed
///   without its Turkish letter, which is read as the yes "tabi".
/// - What is written down of the sentence comes after the model's call
///   (2 of 253 lines in a count), or in pieces: the sentence before, or
///   a piece, is judged.
/// - Another way to bring an app to the front, such as a link.
pub(crate) fn unasked_app(action: &Action, said: &str) -> Option<Unasked> {
    unasked_app_in(action, said, |app| mcp::Hub::global().drives(app), crate::apps::front_app)
}

/// See [`unasked_app`]. `drives` gives the server that drives an app,
/// or without a name a server that drives any app, and `front` the app
/// in front. Both are asked only for a call that opens an app after a
/// sentence about a tab: the app in front can take a process to find
/// out.
fn unasked_app_in(
    action: &Action,
    said: &str,
    drives: impl Fn(Option<&str>) -> Option<mcp::Driver>,
    front: impl FnOnce() -> Option<String>,
) -> Option<Unasked> {
    let Action::OpenApp { name } = action else { return None };
    if !speaks_of_a_tab(said, name) {
        return None;
    }
    // The tab may be in an app that a server drives. In a count
    // "Limitler tabı yapsın" brought `open_app` for the terminal app
    // itself, and then the server's tools: that is no going elsewhere.
    if drives(Some(name)).is_some() {
        return None;
    }
    let by = drives(None)?;
    if front().is_some_and(|front| is_in_front(&front, name)) {
        return None;
    }
    Some(Unasked { by, wanted: name.clone() })
}

/// Whether the app that the model calls `wanted` is the one in front,
/// `front`. The model does not always say the name that the app shows:
/// "Chrome" for "Google Chrome", "Visual Studio Code" for "Code". So the
/// last words of the two names may also be the same word, or one the
/// start of the other ("iTerm" and "iTerm2"), if the shorter has three
/// letters at least. A window's class on a Wayland desktop is
/// "com.example.Term": its last part may be the name.
///
/// This joins some apps that are two: "Brave Browser" and "Tor Browser",
/// "Mail" and "Mailspring". Such a call then passes, as every call did
/// before this rule. It never makes a refusal.
fn is_in_front(front: &str, wanted: &str) -> bool {
    let class = front.rsplit('.').next().unwrap_or(front);
    if crate::apps::same_app(front, wanted) || (!front.contains(char::is_whitespace) && crate::apps::same_app(class, wanted)) {
        return true;
    }
    let last = |name: &str| {
        let name = crate::text::lower(name.trim().trim_end_matches(".app"));
        name.split(|c: char| !c.is_alphanumeric()).rfind(|word| !word.is_empty()).map(str::to_string)
    };
    match (last(class), last(wanted)) {
        (Some(front), Some(wanted)) => {
            front.chars().count().min(wanted.chars().count()) >= 3 && (front.starts_with(&wanted) || wanted.starts_with(&front))
        }
        _ => false,
    }
}

/// Whether `word` is "tab" with a Turkish or an English ending. `word` is
/// in small letters, with the Turkish letters as they were written.
///
/// Not every word that begins so: "tablo", "tabak", "table". And not
/// "tabi" with a dot, which people write for "tabii", a yes: the model's
/// "Chrome'u açayım mı?" is answered with it. "Tabı" without the dot is
/// the tab.
fn a_tab(word: &str) -> bool {
    // What may follow "tab", with "ı" read as "i".
    const ENDINGS: &[&str] = &[
        "", "s", "a", "e", "da", "de", "dan", "den", "daki", "deki", "in", "ina", "ine", "ini", "inda", "inde", "indan", "inden",
        "indaki", "indeki", "inin", "iyla", "iyle", "im", "imi", "ima", "ime", "imda", "imde", "imdaki", "imdeki", "imiz", "lar",
        "lari", "lara", "larda", "lardan", "lardaki", "larin", "larini", "larina", "larinda", "larindan", "larindaki", "larinin",
    ];
    if word == "tabı" {
        return true;
    }
    word.strip_prefix("tab").is_some_and(|ending| ENDINGS.contains(&ending.replace('ı', "i").as_str()))
}

/// The words of `text` in small letters, cut at everything that is no
/// letter and no digit: "tab'ına" is "tab" and "ına", "Chrome'u" is
/// "chrome" and "u". The dotless "ı" stays: see [`a_tab`].
fn small_words(text: &str) -> Vec<String> {
    let small: String = text.to_lowercase().chars().filter(|c| *c != '\u{307}').collect();
    small.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_string).collect()
}

/// A word in plain letters, for a word list and for an app's name.
fn plain_letters(word: &str) -> String {
    word.chars()
        .map(|c| match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ı' | 'î' => 'i',
            'ö' => 'o',
            'ş' => 's',
            'ü' | 'û' => 'u',
            'â' => 'a',
            c => c,
        })
        .collect()
}

/// Whether `said` asks or tells something of a tab or a session that the
/// screen need not show: it speaks of one, not of one in a browser, and
/// points at nothing on the screen. `said` is what the user last said or
/// typed.
///
/// With a terminal app on the screen that a server drives, the model
/// answers such a sentence from the picture. The picture shows one tab.
/// "Limitler tabı ne soruyor?" was answered with what another session
/// asked, or with "Ekranda Limitler adında bir tab bulunmuyor". Of 153
/// kept sentences of that kind, the model's first reaction to 30 was an
/// answer with no tool of the server asked in the minute before. A live
/// call holds such an answer back once and tells the model to ask the
/// server (see `Unread` in `agent/live.rs`).
///
/// A sentence that points at the screen is left to the picture: "Bu
/// pencerede kaç tab var? Hangisi açık?" is answered from it, and rightly.
/// So "bu tab", "şu session", "açık sekme" and "ekrandaki sekme" are not
/// judged. Neither is a named tab in a sentence with such a word ("Limitler
/// tabı bu konuda ne diyor?"), nor a question that the server would answer
/// best ("Kaç tab açık?"): those are answered as before.
///
/// What is judged though the server has nothing to say of it: a tab of
/// another app that is no browser, the key ("Tab'a bas"), and "oturum aç"
/// for signing in. The model's answer to those is held once, where the
/// driven app is in front.
pub(crate) fn asks_of_a_tab(said: &str) -> bool {
    speaks_of_a_tab(said, "") && !points_at_the_screen(said) && !names_a_browser(said)
}

/// Whether a word of `said` points at what is on the screen: "bu", "şu",
/// "burada", "açık", "ekranda", "pencerede", "this window".
fn points_at_the_screen(said: &str) -> bool {
    const POINTS: &[&str] = &[
        "bu", "su", "bunu", "sunu", "bunun", "sunun", "buna", "suna", "bunda", "sunda", "bundaki", "sundaki", "burada", "buradaki",
        "burasi", "surada", "suradaki", "surasi", "burda", "burdaki", "surda", "surdaki", "acik", "aktif", "gorunen", "ondeki", "this",
        "here", "current", "active", "visible",
    ];
    const BEGINS: &[&str] = &["ekran", "pencere", "screen", "window"];
    small_words(said).iter().map(|word| plain_letters(word)).any(|word| POINTS.contains(&word.as_str()) || BEGINS.iter().any(|begin| word.starts_with(begin)))
}

/// Whether a word of `said` is the name of a browser: "Chrome'da yeni tab
/// aç" speaks of a tab there. (The words "tarayıcı" and "browser" are
/// taken by [`speaks_of_a_tab`].) A long name also with an ending and no
/// apostrophe ("chromeda"), a short one only as a whole word. A session
/// that is named like a browser is not judged: "Opera tabı ne soruyor?"
/// is answered as before.
fn names_a_browser(said: &str) -> bool {
    const BEGINS: &[&str] = &["chrome", "chromium", "safari", "firefox", "vivaldi"];
    const WHOLE: &[&str] = &["arc", "edge", "brave", "opera"];
    small_words(said).iter().any(|word| WHOLE.contains(&word.as_str()) || BEGINS.iter().any(|begin| word.starts_with(begin)))
}

/// The connected server that drives the app in front, if one does. Where
/// the app in front cannot be told, none: an answer is held back only
/// where the app is known to be on the screen.
pub(crate) fn driver_in_front() -> Option<mcp::Driver> {
    driver_of(crate::apps::front_app(), |app| mcp::Hub::global().drives(app))
}

/// See [`driver_in_front`]. `front` is the app in front, and `drives`
/// gives the server that drives an app.
fn driver_of(front: Option<String>, drives: impl Fn(Option<&str>) -> Option<mcp::Driver>) -> Option<mcp::Driver> {
    let front = front?;
    drives(Some(&front)).filter(|by| by.connected)
}

/// Whether `said` speaks of a tab or a session and does not say that it
/// is in the app `name` or in a browser: see [`unasked_app`].
fn speaks_of_a_tab(said: &str, name: &str) -> bool {
    const BEGINS: &[&str] = &["sekme", "session", "oturum"];
    // The user says where the tab is: in a browser.
    const ELSEWHERE: &[&str] = &["tarayici", "browser"];
    let (words, plain) = (small_words, plain_letters);
    let said = words(said);
    let of_a_tab = said.iter().any(|word| a_tab(word));
    let said: Vec<String> = said.iter().map(|word| plain(word)).collect();
    let begins = |with: &[&str]| said.iter().any(|word| with.iter().any(|begin| word.starts_with(begin)));
    if !(of_a_tab || begins(BEGINS)) || begins(ELSEWHERE) {
        return false;
    }
    // A word of the app's name begins a word of the sentence: "slackte".
    // Not a word of one or two letters: "VS" would begin too much.
    let names: Vec<String> = words(name).iter().map(|word| plain(word)).filter(|word| word.chars().count() >= 3).collect();
    !names.iter().any(|name| said.iter().any(|word| word.starts_with(name.as_str())))
}

/// Whether `action` types text or presses keys.
fn by_keyboard(action: &Action) -> bool {
    matches!(action, Action::Type { .. } | Action::Key { .. })
}

/// The app in front and the server that drives it, when `action` would
/// type or press a key there by hand (`drives` in the server's config).
///
/// A server for a terminal app checks what it passes on: whose words they
/// are, which question they answer, whether a choice may be taken by
/// voice. A key pressed by hand goes around all of it. In calls of a test
/// set the model pressed "1" at the choice that turns on auto mode in 11
/// of 20, and in another app it typed a message of its own making into a
/// channel and pressed Enter. The mouse stays: pointing and scrolling
/// send nothing.
///
/// It is asked twice for one call: before anything is done for the call,
/// and again just before the key goes out. A review card can wait for
/// seconds between the two, and another app may be in front by then.
///
/// When the app in front cannot be told, and some server drives an app,
/// the answer is yes: it could be that app. That is so on a desktop that
/// names no window (GNOME, KDE). With the setting nothing is typed by
/// hand there at all, and the model says why.
///
/// What it does not cover:
/// - The user changes the app in front while a long text is being typed:
///   the rest goes to the new app.
/// - A click: one on a button that sends still gets its review card, as
///   in any app.
/// - The app's own short commands outside a call ("press enter"): those
///   are the user's exact words, with no model between.
pub(crate) fn driven(action: &Action) -> Option<Driven> {
    driven_in(action, crate::apps::front_app(), |app| mcp::Hub::global().drives(app))
}

/// See [`driven`]. `front` is the app in front, and `drives` gives the
/// server that drives an app (without an app: one that drives any).
fn driven_in(action: &Action, front: Option<String>, drives: impl Fn(Option<&str>) -> Option<mcp::Driver>) -> Option<Driven> {
    if !by_keyboard(action) {
        return None;
    }
    let by = drives(front.as_deref())?;
    Some(Driven { app: front, by })
}

/// See [`live_hands_off`]. `served` says a connected server has this tool.
///
/// A skill is a playbook that the app reads from the skill's own folder
/// (`skills::use_skill`): that touches neither the screen nor another
/// program. The loop that is no live call reads one in such a run too.
/// Held back, the model went on without the playbook, and a count took
/// the call for a hand on the screen.
fn goes_through(call: &ToolCall, served: bool) -> bool {
    served || call.name == skills::TOOL || tools::parse(call).is_ok_and(|planned| harmless(&planned.action))
}

/// What does nothing to the screen or to other programs: waiting,
/// drawing on the app's own overlay, speaking, asking, and ending.
fn harmless(action: &Action) -> bool {
    matches!(
        action,
        Action::Wait { .. }
            | Action::Annotate { .. }
            | Action::ClearOverlay
            | Action::SetOverlayStyle { .. }
            | Action::Say { .. }
            | Action::AskUser { .. }
            | Action::Done { .. }
    )
}

/// The number a live call's review card asks for with the "yes": 10 to
/// 99, from the system's random source, new for each card.
fn review_code() -> u8 {
    use std::io::Read;
    let mut byte = [0u8; 1];
    let drawn = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut byte));
    if drawn.is_err() {
        // No random source: the clock is better than a fixed number.
        byte[0] = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos()) as u8;
    }
    // 180 of the 256 values, so each number is as likely as any other.
    while byte[0] >= 180 {
        if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut byte)).is_err() {
            byte[0] %= 180;
        }
    }
    10 + byte[0] % 90
}

/// What a sentence heard at a review card that waits for an OK means for
/// approving it.
#[derive(Debug, PartialEq)]
enum Spoken {
    /// A "yes" with the card's number.
    Approves,
    /// A "yes" with another number: a guess. The card takes no spoken
    /// approval after one.
    Wrong,
    /// Not about approving.
    Other,
}

/// Whether `said` approves a review card that waits for an OK: a "yes"
/// together with the card's number, written in figures, as the live model
/// writes a number it hears ("Evet 47.").
fn approves(said: &str, code: u8) -> Spoken {
    let lower = crate::text::lower(said);
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let numbers: Vec<&str> = words.iter().copied().filter(|w| w.chars().all(|c| c.is_ascii_digit())).collect();
    let rest: Vec<&str> = words.iter().copied().filter(|w| !w.chars().all(|c| c.is_ascii_digit())).collect();
    let yes = matches!(crate::intent::classify(&rest.join(" "), true, false), Some(crate::intent::Intent::Yes));
    match (yes, numbers.as_slice()) {
        (true, [number]) if *number == code.to_string() => Spoken::Approves,
        (true, [_, ..]) => Spoken::Wrong,
        _ => Spoken::Other,
    }
}

/// For how long after the user's voice was last heard a card that has
/// counted down waits, whatever was written down that did not answer it:
/// a sentence of theirs mostly comes in about two seconds after it was
/// said, and a sentence that came in may be one they said before.
const CARD_VOICE_TAIL: Duration = Duration::from_millis(2000);
/// And for how long it waits for a sentence that has not come. Before
/// this it went on at [`CARD_VOICE_TAIL`]. In 1 of 9 calls of a test set
/// in which a card waited, the "hayır" was written down a moment after
/// that: the message had gone. A sound that brings no words at all holds
/// a card for this long, within [`CARD_HOLD_MAX`] past its time.
const CARD_VOICE_LATE: Duration = Duration::from_millis(4000);
/// The longest a card that counts down waits past its time for such a
/// sentence. A room that is never quiet must not hold a card for good.
const CARD_HOLD_MAX: Duration = Duration::from_secs(5);

/// How a server's tool answered a call that reached it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerAnswer {
    /// With an error, and the server's word that the call did nothing
    /// (see [`mcp::ToldNo`]).
    Refused,
    /// With any other error: the tool failed, the call timed out, or the
    /// server went away. It may have done its deed, or a part of it.
    Failed,
    /// Without one. `acts`: it is no tool that only reads.
    WentWell { acts: bool },
}

/// The word that a tool call runs inside [`Agent::noting_a_deed`]. What
/// runs a tool takes one, and only `noting_a_deed` makes one. So a new
/// path that runs a tool cannot leave the deed unnoted by an oversight:
/// it does not compile without this. One word serves one run: it cannot
/// be copied. (The compiler does not hold all of it: code of this module
/// could make a word of its own, and `mcp::Hub::call` takes none. It has
/// one caller, `execute_extension`.)
struct Noted(());

/// Whether a tool call that ran acted, or may have: it acts by hand, or
/// a server has the tool (`only_reads`: whether the server marks it as
/// one that only reads), and the server did not mark its answer as a
/// refusal. Not by a tool's `destructive` mark: a tool with no mark at
/// all may send. And a call that failed, was stopped or whose card was
/// refused counts: only the server's own word says that it did nothing.
pub(crate) fn may_have_acted(by_hand: bool, only_reads: Option<bool>, how: Option<ServerAnswer>) -> bool {
    by_hand || (only_reads == Some(false) && !matches!(how, Some(ServerAnswer::Refused)))
}

/// Why a card that has counted down goes on now, or None while it waits
/// a little longer. The user's voice was heard `voice` ago while it was
/// up, a sentence of theirs was written down since then or not
/// (`written`), and the card is `over` its time by this much. With
/// `review_seconds` at two, a "hayır" said one second after the card came
/// up was written down half a second after the action had gone.
///
/// For [`CARD_VOICE_TAIL`] after the voice the card waits whatever was
/// written: the sentence that came in may be an older one ("Bu yanlış.
/// Hayır."). After that, and until [`CARD_VOICE_LATE`] after the voice, it
/// waits for a sentence that has not come, and goes on once one is
/// written down that was no refusal. It cannot tell which sentence that
/// is. So it never goes on sooner than it did with the one wait of two
/// seconds.
fn card_goes(voice: Option<Duration>, written: bool, over: Duration) -> Option<&'static str> {
    let Some(ago) = voice else {
        return Some("no voice was heard while it was up");
    };
    if over >= CARD_HOLD_MAX {
        return Some("it had waited its longest");
    }
    if ago < CARD_VOICE_TAIL || (ago < CARD_VOICE_LATE && !written) {
        return None;
    }
    Some(if written { "a sentence was written down after the voice" } else { "no sentence came after the voice" })
}

/// Whether a sentence of the user's was written down since their voice
/// was last heard at a card: `newest` is when the newest one was.
fn written_since(voice: Option<Instant>, newest: Option<Instant>) -> bool {
    matches!((voice, newest), (Some(voice), Some(newest)) if newest >= voice)
}

/// What a review card that has counted down does in a call that hears the
/// user apart.
#[derive(Debug, PartialEq)]
enum AtZero {
    Waits,
    Approves,
    Cancels,
}

/// In a call that hears the user apart, a review card that counts down
/// waits past its time for words that are on their way and not written
/// down yet, for this long whatever they are. After that it waits only for
/// words that the user began to say before then, or of which that is not
/// known: those may be a "hayır" that was said in time.
const CARD_OWED: Duration = Duration::from_secs(6);
/// And this long past its time it waits for no words at all. It does not
/// go on then as if nothing had been said: it cancels.
const CARD_OWED_MAX: Duration = Duration::from_secs(25);
/// For a sound that is too low to count as a voice it waits this long past
/// its time, and then goes on (`Owed::Low`).
const CARD_LOW: Duration = Duration::from_secs(3);

/// What a review card that came up at `started` and whose count ran out at
/// `zero` does at `now`, in a call that hears the user apart. `deaf`:
/// nothing can hear the user. `owed`: what they said that is not written
/// down yet.
///
/// Before this the card approved when its longest wait was over, with
/// words still on their way, and also when nothing could hear the user any
/// more. A "hayır" said in time then came in after the action was done.
fn card_at_zero(deaf: bool, owed: crate::realtime::apart::Owed, started: Instant, zero: Instant, now: Instant) -> AtZero {
    use crate::realtime::apart::Owed;
    if deaf {
        return AtZero::Cancels;
    }
    let over = now.saturating_duration_since(zero);
    match owed {
        Owed::Nothing => AtZero::Approves,
        // A sound too low to count as a voice, a moment ago: it may be a
        // "hayır", which the connection that hears the room writes down in
        // a moment. Not for long: a room is seldom still.
        Owed::Low if over < CARD_LOW => AtZero::Waits,
        Owed::Low => AtZero::Approves,
        // A voice while the card was up that brought no words: a noise, or
        // a "hayır" that was not written down. The card cannot tell, and
        // saying "gönder" once more costs less than a message that was to
        // be held back.
        Owed::Unheard { began, last } if last >= started && began.is_none_or(|began| began < zero + CARD_OWED) => AtZero::Cancels,
        Owed::Unheard { .. } => AtZero::Approves,
        Owed::Since(_) if over < CARD_OWED => AtZero::Waits,
        // Words begun after the card's longest wait are no answer to it.
        Owed::Since(Some(began)) if began >= zero + CARD_OWED => AtZero::Approves,
        Owed::Since(_) if over < CARD_OWED_MAX => AtZero::Waits,
        Owed::Since(_) => AtZero::Cancels,
    }
}

/// Whether a review card is given up the moment it is known that nothing
/// can hear the user (`deaf`), in a call that hears them apart (`apart`).
/// A card that counts down did so already when its time was up
/// (`card_at_zero`). One that waits for a "yes" with its number stayed.
fn card_is_given_up(apart: bool, deaf: bool) -> bool {
    apart && deaf
}

/// In a call that hears the user apart, a sentence that the user began to
/// say sooner than this after a review card came up is no answer to the
/// card: nobody reads a card that fast.
const SAID_AFTER: Duration = Duration::from_millis(600);

/// How long after a review card came up a sentence has to come in to count
/// as its answer. A sentence comes in about a second and a half after it
/// was said, so this leaves out one that was said before the card.
pub(crate) const REVIEW_HEARD: Duration = Duration::from_millis(2500);

/// What `behavior.terminal_guard` says about a key that stops the program
/// running in the terminal `app` ([`guard::terminal_stops`]). With the
/// guard off, and for a verdict another check already gave, nothing
/// changes. Otherwise the key waits for the user, with the reason shown.
fn judge_stop_key(guard: crate::config::TerminalGuard, app: &str, combo: &str, why: &str, verdict: Verdict) -> Verdict {
    use crate::config::TerminalGuard;
    match (guard, verdict) {
        (TerminalGuard::Off, v) => v,
        (TerminalGuard::Confirm, Verdict::Allow) => Verdict::Confirm(format!("Press {combo} in {app}: {why}")),
        (TerminalGuard::Review, Verdict::Allow) => Verdict::Review(format!("Press {combo} in {app}: {why}")),
        (_, v) => v,
    }
}

/// The agent's own note of the terminal it opened, for desktops the
/// compositor can't be asked (`apps::focused_class` is None there): what
/// the terminal guard falls back to. Set when an OpenApp of a terminal ran
/// OK, or after a key that commonly opens one — Ctrl+Alt+T, Super+Return,
/// Super+Enter. (`normalise_combo` sorts modifiers and folds super/meta
/// into cmd, so those normalise to "alt+ctrl+t", "cmd+return" and
/// "cmd+enter".) A failed open or key changes nothing. Cleared when the
/// agent opens, quits or emails something else; kept across everything
/// else, since the agent clicks into its terminal to focus it. `ok`:
/// whether the action ran.
fn track_terminal(current: Option<String>, action: &Action, ok: bool) -> Option<String> {
    match action {
        Action::OpenApp { name } => {
            if guard::is_terminal(name) || name.eq_ignore_ascii_case("terminal") || name.eq_ignore_ascii_case("console") {
                if ok {
                    Some(name.clone())
                } else {
                    current
                }
            } else {
                None
            }
        }
        Action::Key { combo } => {
            let n = guard::normalise_combo(combo);
            if ok && matches!(n.as_str(), "alt+ctrl+t" | "cmd+return" | "cmd+enter") {
                Some("terminal".to_string())
            } else {
                current
            }
        }
        Action::OpenUrl { .. } | Action::QuitApp { .. } | Action::ComposeEmail { .. } => None,
        _ => current,
    }
}

/// Added to the instructions in guide mode.
const GUIDE_PROMPT: &str = "\n\nGUIDE MODE is on: the user does every step themselves. Plan the \
next step and call the tool for it as usual (click with x, y and target, type_text, key…): it \
is not done, it is shown to the user (a circle on the element) and you get back what to tell \
them. Tell them in one short line, then wait for the next frame to show they did it before the \
next step. Never tell them you did it.";

/// What guide mode tells the model for an action it showed instead of doing.
fn guide_line(action: &Action, shown_at: Option<&str>) -> String {
    let step = match action {
        Action::Click { target, clicks, button, .. } => {
            let what = target.as_deref().map(|t| format!("\u{201c}{t}\u{201d}")).unwrap_or_else(|| "the circled spot".into());
            let how = match (button.as_str(), clicks) {
                ("right", _) => "right-click",
                (_, 2) => "double-click",
                _ => "click",
            };
            format!("{how} {what}")
        }
        Action::Type { text } => format!("type \u{201c}{}\u{201d}", crate::tools::ellipsize(text, 60)),
        Action::Key { combo } => format!("press {combo}"),
        Action::Scroll { dy, .. } => if *dy > 0 { "scroll up".into() } else { "scroll down".into() },
        other => other.describe().to_lowercase(),
    };
    let at = shown_at.map(|w| format!(" (circled {w})")).unwrap_or_default();
    format!("shown, not done (guide mode): tell the user to {step}{at}, in one short line, then wait for them to do it.")
}

/// Guide mode is on and someone is at the Mac to follow it. From the phone
/// (the Mac may be closed in a bag) there is no one to do the steps, so the
/// agent does them.
fn guiding(cfg: &crate::config::Config) -> bool {
    cfg.behavior.guide_mode && !crate::phone::connected()
}

/// Whether guide mode shows `action` instead of doing it.
fn guided(action: &Action) -> bool {
    matches!(
        action,
        Action::Click { .. }
            | Action::Move { .. }
            | Action::Drag { .. }
            | Action::Scroll { .. }
            | Action::Type { .. }
            | Action::Key { .. }
            | Action::OpenApp { .. }
            | Action::OpenUrl { .. }
            | Action::QuitApp { .. }
            | Action::ComposeEmail { .. }
            | Action::Reflex(_)
    )
}

fn coordinate_rules(space: CoordinateSpace, w: u32, h: u32) -> String {
    match space {
        CoordinateSpace::Image => format!(
            "Coordinates: pixels in the frame image, x from 0 (left) to {w} (right), y from 0 \
             (top) to {h} (bottom)."
        ),
        CoordinateSpace::Normalized1000 => "Coordinates: normalized 0-1000 on both axes, (0,0) \
             is the top-left corner and (1000,1000) the bottom-right, whatever the image size."
            .to_string(),
    }
}

#[cfg(target_os = "macos")]
fn open_app(name: &str) -> Result<()> {
    let st = std::process::Command::new("open").args(["-a", name]).status()?;
    if !st.success() {
        anyhow::bail!("no application named {name:?}");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_app(name: &str) -> Result<()> {
    std::process::Command::new("cmd").args(["/C", "start", "", name]).spawn()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn open_app(name: &str) -> Result<()> {
    linux_apps::open_app(name)
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
fn open_app(name: &str) -> Result<()> {
    let bin = name.to_lowercase().replace(' ', "-");
    std::process::Command::new("gtk-launch")
        .arg(&bin)
        .spawn()
        .or_else(|_| std::process::Command::new(&bin).spawn())?;
    Ok(())
}

/// Characters left as they are in an email link; everything else is
/// percent-encoded (spaces as %20, new lines as %0A).
const MAIL_KEEP: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'@');

fn mail_enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, MAIL_KEEP).to_string()
}

/// Gmail's full-page compose view with the fields filled in.
fn gmail_compose_url(to: &str, subject: &str, body: &str) -> String {
    format!(
        "https://mail.google.com/mail/?view=cm&fs=1&to={}&su={}&body={}",
        mail_enc(to.trim()),
        mail_enc(subject),
        mail_enc(body)
    )
}

fn mailto_url(to: &str, subject: &str, body: &str) -> String {
    let to: Vec<String> = to.split(',').map(|a| mail_enc(a.trim())).filter(|a| !a.is_empty()).collect();
    format!("mailto:{}?subject={}&body={}", to.join(","), mail_enc(subject), mail_enc(body))
}

/// Open a web page in a named browser.
fn open_url_in(url: &str, browser: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        if crate::page::show_open_tab(browser, url) {
            return Ok(());
        }
        let st = std::process::Command::new("open").args(["-a", browser, url]).status()?;
        if !st.success() {
            anyhow::bail!("no browser named {browser:?}");
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        linux_apps::open_url_in(url, browser)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = browser;
        open_target(url)
    }
}

fn open_target(target: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let st = std::process::Command::new("open").arg(target).status()?;
    #[cfg(target_os = "windows")]
    let st = std::process::Command::new("cmd").args(["/C", "start", "", target]).status()?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let st = std::process::Command::new("xdg-open").arg(target).status()?;
    if !st.success() {
        anyhow::bail!("could not open {target}");
    }
    Ok(())
}

/// The conversation as plain text messages, for chat mode: no images, and
/// tool calls/results folded into text so any server accepts it without a
/// tool list.
fn plain_history(history: &[Message]) -> Vec<Message> {
    let mut out = Vec::new();
    for m in history {
        match m {
            Message::User(parts) => {
                let texts: Vec<Part> = parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::Text(t) if !t.trim().is_empty() => Some(Part::Text(t.clone())),
                        _ => None,
                    })
                    .collect();
                if !texts.is_empty() {
                    out.push(Message::User(texts));
                }
            }
            Message::Assistant { text, calls } => {
                let mut t = text.trim().to_string();
                if !calls.is_empty() {
                    let did: Vec<String> = calls.iter().map(|c| format!("{} {}", c.name, c.args)).collect();
                    if !t.is_empty() {
                        t.push('\n');
                    }
                    t.push_str(&format!("[Did on the computer: {}]", did.join("; ")));
                }
                if !t.is_empty() {
                    out.push(Message::Assistant { text: t, calls: vec![] });
                }
            }
            Message::ToolResult { name, text, .. } => {
                out.push(Message::User(vec![Part::Text(format!("[{name} result: {text}]"))]));
            }
        }
    }
    out
}

fn chat_system_prompt(active_skills: &[skills::Skill]) -> String {
    let os = match std::env::consts::OS {
        "macos" => "a Mac",
        "windows" => "a Windows PC",
        _ => "a Linux computer",
    };
    let mut s = format!(
        "You are Open Skydive, a helpful assistant on the user's {os}. Right now you are in chat \
         mode: you cannot see the screen or use the mouse and keyboard. Answer directly, accurately and \
         concisely. Use Markdown (short headings, lists, tables, fenced code blocks with a \
         language) when it makes the answer clearer. If the user asks you to do something on \
         their computer that your tools can't do, say you can do it once they turn on \"Use computer\" \
         below the message box (or use the Open Skydive bar). Today is {}.",
        chrono::Local::now().format("%A %Y-%m-%d"),
    );
    s.push_str(&extensions_prompt(active_skills, true));
    s
}

/// Tool specs for skills and connected MCP servers (not the computer tools).
fn extension_specs(active_skills: &[skills::Skill]) -> Vec<ToolSpec> {
    let mut specs = Vec::new();
    if !active_skills.is_empty() {
        specs.push(skills::tool_spec());
    }
    // MCP tools get the same optional review flag as the computer tools.
    specs.extend(mcp::Hub::global().specs().into_iter().map(|mut s| {
        if let Some(props) = s.parameters.get_mut("properties").and_then(|p| p.as_object_mut())
            && !props.contains_key("sensitive")
        {
            props.insert(
                "sensitive".into(),
                serde_json::json!({"type": "boolean", "description": "true if this sends, posts, submits, pays, buys, shares or permanently deletes something; the user reviews it first"}),
            );
            props.insert("reason".into(), serde_json::json!({"type": "string", "description": "If sensitive: what this does"}));
        }
        s
    }));
    specs
}

/// Whether an MCP call pauses for the user's review: when the model marks
/// it sensitive, or when a tool the server calls destructive has a name
/// that says so. (Some servers, Playwright's for one, flag every non-read
/// tool as destructive, including navigating and clicking.)
fn mcp_needs_review(tool: &mcp::McpTool, args: &serde_json::Value) -> bool {
    const RISKY: &[&str] = &[
        "delete", "remove", "trash", "erase", "drop", "destroy", "purge", "wipe", "overwrite", "write", "send",
        "post", "publish", "pay", "purchase", "buy", "order", "transfer", "share", "merge", "push", "deploy",
    ];
    let flagged = match args.get("sensitive") {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    };
    let name = tool.name.to_ascii_lowercase();
    let risky_name = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| RISKY.iter().any(|r| w == *r || (w.starts_with(r) && w.len() <= r.len() + 2)));
    flagged || (tool.destructive && risky_name)
}

/// The call's arguments without the review fields we added to the schema.
fn mcp_args(tool: &mcp::McpTool, args: &serde_json::Value) -> serde_json::Value {
    let mut a = args.clone();
    if let Some(obj) = a.as_object_mut() {
        let declared = |k: &str| tool.schema.get("properties").and_then(|p| p.get(k)).is_some();
        for k in ["sensitive", "reason"] {
            if !declared(k) {
                obj.remove(k);
            }
        }
    }
    a
}

/// System-prompt lines about skills and connected tools (empty when there
/// are none).
fn extensions_prompt(active_skills: &[skills::Skill], chat: bool) -> String {
    let mut s = String::new();
    let list = skills::prompt_section(active_skills);
    if !list.is_empty() {
        s.push_str("\n\n");
        s.push_str(list.trim_end());
    }
    let servers: Vec<String> = {
        let mut v: Vec<String> = mcp::Hub::global().tools().into_iter().map(|t| t.server).collect();
        v.dedup();
        v
    };
    if !servers.is_empty() {
        s.push_str(&format!(
            "\n\nConnected tools (MCP servers: {}) are also available, named server__tool. ",
            servers.join(", ")
        ));
        s.push_str(if chat {
            "Use them when they help answer or do what the user asks."
        } else {
            "Use them when they do the job more directly than the screen (for example the browser__ \
             tools act on web pages by their structure, which is faster and more reliable than \
             clicking pixels); keep using the screen for everything else."
        });
    }
    // A server may say how its tools are meant to be used.
    for (server, text) in mcp::Hub::global().instructions() {
        s.push_str(&format!("\n\nHow to use the {server}__ tools, in that server's own words:\n{text}"));
    }
    s
}

/// The result of typing, saying where the text really went.
fn typed_result(text: &str) -> String {
    if !ax::trusted() {
        return "ok".into();
    }
    // Fields update a moment after the last key.
    std::thread::sleep(std::time::Duration::from_millis(120));
    let verdict = ax::typed(ax::focused(), text);
    log::info!("typed check: {verdict:?}");
    match verdict {
        ax::Typed::Landed(e) => format!("ok; typed into {}", e.describe()),
        ax::Typed::Missing(e) => format!(
            "typed, but {} has focus and doesn't contain the text. Check the newest frame: the text may \
             have gone somewhere else; click the right field and type again.",
            e.describe()
        ),
        ax::Typed::NoField(e) => format!(
            "typed, but no text box had focus ({} did), so the keys likely went to the page or app, not \
             into a field. Click the field first, then type.",
            e.map(|e| e.describe()).unwrap_or_else(|| "nothing".into())
        ),
        ax::Typed::Unknown => "ok".into(),
    }
}

/// How many empty replies in a task are asked again before it ends.
const EMPTY_RETRIES: u32 = 2;
/// What the model is told after an empty reply.
const EMPTY_NUDGE: &str = "Your last reply was empty: no text and no tool call, so nothing was done. \
    Look at the screen and continue the task with a tool call, or call done if it is finished.";

/// One model reply, as far as deciding whether to ask again goes.
struct Reply<'a> {
    text: &'a str,
    /// Tool calls that ran.
    ran: usize,
    aborted: bool,
    /// The turn neither finished, waits for the user, nor was interrupted.
    goes_on: bool,
    user_said_more: bool,
    asked_before: u32,
}

/// An empty reply (no words, no action) would end the task with nothing
/// done, which reads as a quiet failure: some models sometimes return only
/// their reasoning. Ask again, a couple of times per task. A reply with
/// words and no action is an answer, and still ends the task.
fn ask_again_after_empty(r: &Reply) -> bool {
    r.text.trim().is_empty()
        && r.ran == 0
        && !r.aborted
        && r.goes_on
        && !r.user_said_more
        && r.asked_before < EMPTY_RETRIES
}

#[cfg(test)]
mod empty_reply_tests {
    use super::*;

    fn empty() -> Reply<'static> {
        Reply { text: " \n", ran: 0, aborted: false, goes_on: true, user_said_more: false, asked_before: 0 }
    }

    #[test]
    fn an_empty_reply_is_asked_again_twice_per_task() {
        assert!(ask_again_after_empty(&empty()));
        assert!(ask_again_after_empty(&Reply { asked_before: 1, ..empty() }));
        assert!(!ask_again_after_empty(&Reply { asked_before: EMPTY_RETRIES, ..empty() }));
    }

    #[test]
    fn answers_actions_stops_and_new_words_are_left_alone() {
        assert!(!ask_again_after_empty(&Reply { text: "It is 3 pm.", ..empty() }), "an answer ends the task");
        assert!(!ask_again_after_empty(&Reply { ran: 1, ..empty() }));
        assert!(!ask_again_after_empty(&Reply { aborted: true, ..empty() }));
        assert!(!ask_again_after_empty(&Reply { goes_on: false, ..empty() }), "done or interrupted");
        assert!(!ask_again_after_empty(&Reply { user_said_more: true, ..empty() }), "the user's words go first");
    }
}

/// How the note that stands for trimmed steps begins.
const DONE_HEAD: &str = "Steps already done in this task, oldest first (the details were trimmed):";
/// The most steps the note lists; older ones are only counted.
const DONE_MAX: usize = 60;

/// The note that replaces trimmed messages: each action that ran, with its
/// result, so a long task doesn't repeat or forget what it already did.
/// It carries over the steps of the note an earlier trim left.
fn done_steps(dropped: &[Message]) -> String {
    let mut earlier = 0usize;
    let mut steps: Vec<String> = Vec::new();
    for (i, m) in dropped.iter().enumerate() {
        let Message::Assistant { text, calls } = m else { continue };
        // A reply's results come right after it, in the order of its calls.
        // An id is looked up only among those: ids repeat from one reply to
        // the next (the tag parser numbers each reply's calls from 1, and
        // some servers send no ids), so a lookup over all the dropped
        // messages gave every step the result of the last call with its id.
        let mut results: Vec<(&str, &str)> = dropped[i + 1..]
            .iter()
            .map_while(|m| match m {
                Message::ToolResult { call_id, text, .. } => Some((call_id.as_str(), text.as_str())),
                _ => None,
            })
            .collect();
        if let Some(rest) = text.strip_prefix(DONE_HEAD) {
            for line in rest.lines() {
                if let Some(n) = line.strip_prefix("(and ").and_then(|l| l.split(' ').next()) {
                    earlier += n.parse::<usize>().unwrap_or(0);
                } else if line.starts_with("- ") {
                    steps.push(line.to_string());
                }
            }
            continue;
        }
        for c in calls {
            let args = if c.args.as_object().is_some_and(|o| o.is_empty()) || c.args.is_null() {
                String::new()
            } else {
                format!(" {}", clip_chars(&c.args.to_string(), 100))
            };
            // The first result with the id that no earlier call has taken.
            let result = results
                .iter()
                .position(|(id, _)| *id == c.id)
                .map(|p| results.remove(p).1)
                .map(|r| clip_chars(r.lines().next().unwrap_or("").trim(), 100))
                .unwrap_or_else(|| "(no result)".into());
            steps.push(format!("- {}{args} → {result}", c.name));
        }
    }
    if steps.is_empty() && earlier == 0 {
        return "(earlier steps omitted)".into();
    }
    if steps.len() > DONE_MAX {
        earlier += steps.len() - DONE_MAX;
        steps.drain(..steps.len() - DONE_MAX);
    }
    let mut out = DONE_HEAD.to_string();
    if earlier > 0 {
        out.push_str(&format!("\n(and {earlier} earlier steps)"));
    }
    for s in steps {
        out.push('\n');
        out.push_str(&s);
    }
    out
}

/// At most `max` characters, with "…" if cut.
fn clip_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod done_steps_tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, name: &str, args: serde_json::Value, result: &str) -> [Message; 2] {
        [
            Message::Assistant {
                text: "Doing it.".into(),
                calls: vec![ToolCall { id: id.into(), name: name.into(), args }],
            },
            Message::ToolResult { call_id: id.into(), name: name.into(), text: result.into() },
        ]
    }

    #[test]
    fn lists_each_action_with_its_result() {
        let mut m = vec![Message::user_text("frame")];
        m.extend(call("1", "open_app", json!({"name": "Blender"}), "ok: Blender is in front\nmore detail"));
        m.extend(call("2", "key", json!({}), "ok"));
        let note = done_steps(&m);
        assert_eq!(
            note,
            format!("{DONE_HEAD}\n- open_app {{\"name\":\"Blender\"}} → ok: Blender is in front\n- key → ok")
        );
    }

    /// The tag parser numbers each reply's calls from 1, so two replies
    /// both have a call with the id `call_1`.
    #[test]
    fn replies_that_reuse_an_id_keep_their_own_results() {
        let mut m = vec![Message::user_text("frame")];
        m.extend(call("call_1", "open_app", json!({"name": "Mail"}), "ok: Mail is in front"));
        m.push(Message::user_text("frame"));
        m.extend(call("call_1", "click", json!({"x": 10, "y": 20}), "missed: nothing to click there"));
        let note = done_steps(&m);
        let lines: Vec<&str> = note.lines().collect();
        assert_eq!(
            lines,
            vec![
                DONE_HEAD,
                "- open_app {\"name\":\"Mail\"} → ok: Mail is in front",
                "- click {\"x\":10,\"y\":20} → missed: nothing to click there",
            ]
        );
    }

    #[test]
    fn two_calls_of_one_reply_with_the_same_id_are_paired_in_order() {
        let m = vec![
            Message::Assistant {
                text: String::new(),
                calls: vec![
                    ToolCall { id: String::new(), name: "click".into(), args: json!({"x": 1}) },
                    ToolCall { id: String::new(), name: "key".into(), args: json!({}) },
                ],
            },
            Message::ToolResult { call_id: String::new(), name: "click".into(), text: "ok: clicked Save".into() },
            Message::ToolResult { call_id: String::new(), name: "key".into(), text: "ok: pressed".into() },
        ];
        let note = done_steps(&m);
        let lines: Vec<&str> = note.lines().collect();
        assert_eq!(lines, vec![DONE_HEAD, "- click {\"x\":1} → ok: clicked Save", "- key → ok: pressed"]);
    }

    #[test]
    fn a_second_trim_keeps_the_first_note_s_steps() {
        let mut m = vec![Message::user_text("frame")];
        m.extend(call("1", "click", json!({"x": 1, "y": 2}), "ok"));
        let first = done_steps(&m);
        let mut again = vec![Message::Assistant { text: first, calls: vec![] }, Message::user_text("frame")];
        again.extend(call("2", "scroll", json!({"dy": -3}), "ok"));
        let note = done_steps(&again);
        let lines: Vec<&str> = note.lines().collect();
        assert_eq!(lines, vec![DONE_HEAD, "- click {\"x\":1,\"y\":2} → ok", "- scroll {\"dy\":-3} → ok"]);
    }

    #[test]
    fn long_tasks_keep_the_newest_steps_and_count_the_rest() {
        let mut m = Vec::new();
        for i in 0..(DONE_MAX + 5) {
            m.extend(call(&i.to_string(), "click", json!({"x": i}), "ok"));
        }
        let note = done_steps(&m);
        assert!(note.contains("\n(and 5 earlier steps)\n"));
        assert_eq!(note.lines().filter(|l| l.starts_with("- ")).count(), DONE_MAX);
        assert!(note.ends_with(&format!("- click {{\"x\":{}}} → ok", DONE_MAX + 4)));
        // Trimmed again: the count adds up.
        let mut again = vec![Message::Assistant { text: note, calls: vec![] }];
        again.extend(call("z", "key", json!({"combo": "cmd+s"}), "ok"));
        assert!(done_steps(&again).contains("(and 6 earlier steps)"));
    }

    #[test]
    fn long_arguments_and_results_are_cut() {
        let long = "a".repeat(500);
        let m = call("1", "type_text", json!({"text": long}), &"b".repeat(500));
        let note = done_steps(&m);
        let line = note.lines().nth(1).unwrap();
        assert!(line.chars().count() < 230, "{}", line.len());
        assert_eq!(line.matches('…').count(), 2);
    }

    #[test]
    fn nothing_ran_keeps_the_old_note() {
        assert_eq!(done_steps(&[Message::user_text("frame")]), "(earlier steps omitted)");
    }
}

/// Whether a reply is read out with the Mac's voice. Never during a live
/// call: the model is already speaking, a second voice would say the same
/// thing over it, and the microphone isn't muted for that voice.
fn speaks_aloud(speak_replies: bool, live: bool) -> bool {
    speak_replies && !live
}

#[cfg(test)]
mod mail_tests {
    use super::{gmail_compose_url, mailto_url};

    #[test]
    fn email_links_are_encoded() {
        assert_eq!(
            gmail_compose_url(" a@b.com ", "Hi & bye", "Line one\nLine two?"),
            "https://mail.google.com/mail/?view=cm&fs=1&to=a@b.com&su=Hi%20%26%20bye&body=Line%20one%0ALine%20two%3F"
        );
        assert_eq!(mailto_url("a@b.com, c@d.org", "Hi", "x=1"), "mailto:a@b.com,c@d.org?subject=Hi&body=x%3D1");
    }
}

#[cfg(test)]
mod browser_tests {
    use super::pick_browser;

    /// From a real call: in Chrome, "start a new opponent" opened lichess in Brave.
    #[test]
    fn pages_open_in_the_browser_in_front_unless_another_is_named() {
        let chrome = Some("Google Chrome");
        assert_eq!(pick_browser(Some("Brave Browser"), chrome, None, "Start a new opponent.").as_deref(), Some("Google Chrome"));
        assert_eq!(pick_browser(Some("Brave Browser"), chrome, None, "open it in brave").as_deref(), Some("Brave Browser"));
        assert_eq!(pick_browser(None, chrome, Some("Safari"), "go to lichess").as_deref(), Some("Google Chrome"));
        // No browser in front: the one asked for, else the last one used.
        assert_eq!(pick_browser(Some("Safari"), None, Some("Brave Browser"), "open lichess").as_deref(), Some("Safari"));
        assert_eq!(pick_browser(None, None, Some("Brave Browser"), "open lichess").as_deref(), Some("Brave Browser"));
        assert_eq!(pick_browser(None, None, None, "x"), None);
    }
}

#[cfg(test)]
mod repeat_tests {
    use super::Repeats;
    use std::time::{Duration, Instant};

    /// From the user's log (06:21:40): the same compose_email ran twice
    /// within a second and opened two drafts; then a reworded one to the
    /// same person would open a third.
    #[test]
    fn a_second_open_of_the_same_thing_right_away_is_refused() {
        use crate::tools::Action;
        let compose = |to: &str, body: &str| Action::ComposeEmail {
            to: to.into(),
            subject: "Hello".into(),
            body: body.into(),
            client: Some("gmail".into()),
        };
        let mut r = Repeats::default();
        let t = Instant::now();
        let a = compose("rikin@example.com", "Just sending a quick note");
        assert!(r.quick(&a, t));
        assert!(!r.quick(&a, t + Duration::from_millis(500)), "the same draft again");
        let b = compose("Rikin@Example.com ", "Hi Rikin, a quick note to say hello");
        assert!(!r.quick(&b, t + Duration::from_secs(3)), "reworded, same person");
        // A corrected address is a new draft.
        assert!(r.quick(&compose("riken@example.com", "x"), t + Duration::from_secs(4)));
        // After a while, or once the user asks again, it may run.
        assert!(r.quick(&a, t + Duration::from_secs(20)));
        r.user_asked("");
        assert!(r.quick(&a, t + Duration::from_secs(21)));
        // Pages: the same address (scheme, www, trailing slash aside).
        let url = |u: &str| Action::OpenUrl { url: u.into(), app: None };
        assert!(r.quick(&url("https://www.youtube.com/"), t));
        assert!(!r.quick(&url("youtube.com"), t + Duration::from_secs(1)));
        assert!(r.quick(&url("https://mail.google.com"), t + Duration::from_secs(1)));
        // Typing and clicking are never "the same thing again".
        assert!(r.quick(&Action::Type { text: "a".into() }, t));
        assert!(r.quick(&Action::Type { text: "a".into() }, t));
    }

    #[test]
    fn a_third_identical_open_is_refused() {
        let mut r = Repeats::default();
        let t = Instant::now();
        assert!(r.allow("Opening Brave Browser", t));
        assert!(r.allow("Opening Brave Browser", t + Duration::from_secs(2)));
        assert!(!r.allow("Opening Brave Browser", t + Duration::from_secs(4)));
        // Something else is fine.
        assert!(r.allow("Quitting Safari", t + Duration::from_secs(5)));
        // Once the window has passed, it may run again.
        assert!(r.allow("Opening Brave Browser", t + Duration::from_secs(40)));
        // A failed attempt doesn't count.
        let mut r = Repeats::default();
        assert!(r.allow("Opening Brave Browser", t));
        r.forget("Opening Brave Browser");
        assert!(r.allow("Opening Brave Browser", t));
        assert!(r.allow("Opening Brave Browser", t));
    }
}

#[cfg(test)]
mod reply_tests {
    use super::speaks_aloud;

    #[test]
    fn live_calls_have_one_voice() {
        assert!(speaks_aloud(true, false));
        assert!(!speaks_aloud(true, true));
        assert!(!speaks_aloud(false, false));
    }
}

#[cfg(test)]
mod extension_tests {
    use super::*;
    use serde_json::json;

    fn tool(name: &str, destructive: bool) -> mcp::McpTool {
        mcp::McpTool {
            server: "s".into(),
            name: name.into(),
            exposed: "s__t",
            description: String::new(),
            schema: json!({"type": "object", "properties": {"url": {"type": "string"}}}),
            destructive,
            read_only: false,
        }
    }

    #[test]
    fn mcp_review_policy() {
        // Playwright-style: every action is "destructive"; clicks aren't reviewed.
        assert!(!mcp_needs_review(&tool("browser_click", true), &json!({})));
        assert!(!mcp_needs_review(&tool("browser_navigate", true), &json!({"url": "x"})));
        assert!(!mcp_needs_review(&tool("delete_file", false), &json!({})));
        assert!(mcp_needs_review(&tool("delete_file", true), &json!({})));
        assert!(mcp_needs_review(&tool("send_message", true), &json!({})));
        assert!(mcp_needs_review(&tool("browser_click", true), &json!({"sensitive": true})));
        assert!(mcp_needs_review(&tool("anything", false), &json!({"sensitive": "true"})));
        assert!(!mcp_needs_review(&tool("browser_select_dropdown", true), &json!({})));
    }

    #[test]
    fn mcp_args_drop_review_fields() {
        let a = mcp_args(&tool("x", false), &json!({"url": "u", "sensitive": true, "reason": "r"}));
        assert_eq!(a, json!({"url": "u"}));
        let mut t = tool("x", false);
        t.schema = json!({"properties": {"reason": {"type": "string"}}});
        assert_eq!(mcp_args(&t, &json!({"reason": "keep"})), json!({"reason": "keep"}));
    }
}

#[cfg(test)]
mod guide_tests {
    use super::*;

    #[test]
    fn guide_mode_shows_steps_instead_of_doing_them() {
        let click = Action::Click { at: Some((1.0, 2.0)), button: "left".into(), clicks: 1, target: Some("View job".into()) };
        assert!(guided(&click));
        assert!(guided(&Action::Type { text: "hi".into() }));
        assert!(guided(&Action::OpenUrl { url: "https://example.com".into(), app: None }));
        // Talking, pointing and finishing still happen.
        assert!(!guided(&Action::Say { text: "hi".into() }));
        assert!(!guided(&Action::Done { summary: "ok".into() }));
        assert!(!guided(&Action::Wait { seconds: 1.0 }));
        let line = guide_line(&click, Some("link “View job”"));
        assert!(line.starts_with("shown, not done") && line.contains("click “View job”") && line.contains("circled"), "{line}");
        let dbl = Action::Click { at: None, button: "left".into(), clicks: 2, target: Some("Report.pdf".into()) };
        assert!(guide_line(&dbl, None).contains("double-click"));
        assert!(guide_line(&Action::Key { combo: "cmd+s".into() }, None).contains("press cmd+s"));

        let mut cfg = Config::default();
        let plain = instructions(&cfg, (1470, 956), (1280, 832), CoordinateSpace::Normalized1000, false, true);
        assert!(!plain.contains("GUIDE MODE"));
        cfg.behavior.guide_mode = true;
        let guide = instructions(&cfg, (1470, 956), (1280, 832), CoordinateSpace::Normalized1000, false, true);
        assert!(guide.contains("GUIDE MODE is on"));
    }
}

#[cfg(test)]
mod track_tests {
    use super::{judge_command, judge_stop_key, track_terminal};
    use crate::config::TerminalGuard;
    use crate::guard::Verdict;
    use crate::tools::Action;

    #[test]
    fn the_guard_off_leaves_every_verdict_alone() {
        let judge = |g, v| judge_command(g, "terminal", "sudo ls".into(), v);
        let seen = Some(("terminal".to_string(), "sudo ls".to_string()));
        // Off: other checks' verdicts come back word for word. The command
        // is still returned, for `log_commands`.
        for v in [Verdict::Allow, Verdict::Review("Admin".into()), Verdict::Confirm("Admin".into())] {
            assert_eq!(judge(TerminalGuard::Off, v.clone()), (v, seen.clone()));
        }
        // On: they keep their kind and name the command.
        for g in [TerminalGuard::Review, TerminalGuard::Confirm] {
            assert_eq!(
                judge(g, Verdict::Review("Admin".into())),
                (Verdict::Review("Admin — run in terminal: sudo ls".into()), seen.clone())
            );
            assert_eq!(
                judge(g, Verdict::Confirm("Admin".into())),
                (Verdict::Confirm("Admin — run in terminal: sudo ls".into()), seen.clone())
            );
        }
        assert_eq!(judge(TerminalGuard::Review, Verdict::Allow).0, Verdict::Review("Run in terminal: sudo ls".into()));
        assert_eq!(judge(TerminalGuard::Confirm, Verdict::Allow).0, Verdict::Confirm("Run in terminal: sudo ls".into()));
        // Blocked, or nothing on the line: nothing to guard or log.
        assert_eq!(judge(TerminalGuard::Confirm, Verdict::Block("no".into())), (Verdict::Block("no".into()), None));
        assert_eq!(judge_command(TerminalGuard::Confirm, "terminal", " ".into(), Verdict::Allow), (Verdict::Allow, None));
    }

    #[test]
    fn a_sentence_about_a_tab_that_the_screen_need_not_show() {
        use super::{asks_of_a_tab, driver_of, names_a_browser, points_at_the_screen};
        use crate::mcp::Driver;
        // Sentences of kept calls that the model answered from the picture.
        for said in [
            "Limitler tabı ne soruyor?",
            "Limitler tabını ne soruyor?",
            "Limitler tabı yapsın.",
            "Hangi session benden bir şey bekliyor?",
            "Depo tabında en son ne oldu?",
            "Teslimat session'ına evet.",
            "Limitler tabına dokunma.",
            "O sekme ne diyor?",
            "Oturumlardan hangisi bitti?",
            "What does the Limits tab ask?",
        ] {
            assert!(asks_of_a_tab(said), "{said}");
        }
        // What points at the screen is read from the screen, also where
        // the sentence was written down wrong ("Bu CRD" for "Bu pencerede").
        for said in [
            "Bu pencerede kaç tab var? Hangisi açık?",
            "Bu CRD kaç tab var? Hangisi açık?",
            "Bu PR'da kaç tab var? Hangisi açık?",
            "Şu tabda ne yazıyor?",
            "Ekrandaki session ne soruyor?",
            "Buradaki sekmeyi oku.",
            "Burda kaç tab var?",
            "Açık tab ne soruyor?",
            "Aktif session'da ne var?",
            "Which tab is open in this window?",
            "What does the current tab say?",
            "BU SEKMEDE NE VAR",
        ] {
            assert!(points_at_the_screen(said), "{said}");
            assert!(!asks_of_a_tab(said), "{said}");
        }
        // The cost of that: a named tab in a sentence with such a word is
        // not judged, and is answered as before.
        assert!(points_at_the_screen("Limitler tabı bu konuda ne diyor?"));
        // A tab in a browser, by a browser's name: also with an ending
        // and no apostrophe. The cost is a session named like a browser.
        for said in ["Chrome'da yeni tab aç.", "Safari'deki sekmeyi kapat.", "Arc'ta hangi sekmeler var?", "chromeda yeni tab aç", "Opera tabı ne soruyor?"] {
            assert!(names_a_browser(said) && !points_at_the_screen(said), "{said}");
            assert!(!asks_of_a_tab(said), "{said}");
        }
        // (By the word for a browser it is `speaks_of_a_tab` that says no.)
        assert!(!names_a_browser("Tarayıcıdaki sekme ne diyor?") && !asks_of_a_tab("Tarayıcıdaki sekme ne diyor?"));
        // The cost of "açık": a question that the server would answer best.
        assert!(!asks_of_a_tab("Kaç tab açık?"));
        // No word for a tab, and the yes "tabi".
        for said in ["Limitler ne soruyor?", "Tabi.", "Mesajı gönder.", ""] {
            assert!(!points_at_the_screen(said) && !names_a_browser(said), "{said}");
            assert!(!asks_of_a_tab(said), "{said}");
        }
        // A word that only begins like one that points, or like the
        // short name of a browser, is none.
        for said in ["Bugün hangi session bitti?", "Suyu getiren tab hangisi?", "Thistle tabı ne soruyor?", "Archive tabı ne soruyor?", "Açıklama tabı ne diyor?", "Operasyon tabı ne soruyor?", "How many tabs are open?"] {
            assert!(!points_at_the_screen(said) && !names_a_browser(said), "{said}");
            assert!(asks_of_a_tab(said), "{said}");
        }
        // What is judged though no server knows of it: the key, a tab of
        // another app, signing in.
        for said in ["Tab'a bas.", "Xcode'da yeni tab aç.", "Oturum aç."] {
            assert!(asks_of_a_tab(said), "{said}");
        }

        // The server that drives the app in front: a connected one, and
        // none where the app in front cannot be told.
        let drives = |connected: bool| {
            move |app: Option<&str>| (app == Some("Rex")).then(|| Driver { server: "rex".into(), connected })
        };
        assert_eq!(driver_of(Some("Rex".into()), drives(true)), Some(Driver { server: "rex".into(), connected: true }));
        assert_eq!(driver_of(Some("Rex".into()), drives(false)), None, "not connected: its tools cannot be asked");
        assert_eq!(driver_of(Some("Safari".into()), drives(true)), None);
        assert_eq!(driver_of(None, |_| Some(Driver { server: "rex".into(), connected: true })), None, "the app in front cannot be told");
    }

    /// "Teslimat tabına geç" opened a browser over the terminal.
    #[test]
    fn no_app_is_opened_for_a_sentence_about_a_tab() {
        use super::{a_tab, is_in_front, speaks_of_a_tab, unasked_app_in, Unasked};
        use crate::llm::ToolCall;
        use crate::mcp::Driver;
        let open = |name: &str| {
            let call = ToolCall { id: "1".into(), name: "open_app".into(), args: serde_json::json!({"name": name}) };
            crate::tools::parse(&call).unwrap().action
        };
        let rex = Driver { server: "rex".into(), connected: true };
        // The server "rex" drives the app "Rex".
        let drives = |app: Option<&str>| app.is_none_or(|app| crate::apps::same_app(app, "Rex")).then(|| rex.clone());
        let judged = |said: &str, app: &str, front: &str| unasked_app_in(&open(app), said, drives, || Some(front.to_string()));
        let refused = |wanted: &str| Some(Unasked { by: rex.clone(), wanted: wanted.into() });

        // The sentences of the kept calls that speak of a tab, with the
        // app that the model opened for each. Whatever app is in front.
        for (said, app) in [
            ("Teslimat tabına geç.", "Google Chrome"),
            ("Joe prompt tab'ına şunu yaz. Testleri tekrar çalıştır.", "Google Chrome"),
            ("Limitler tabı yapsın.", "Visual Studio Code"),
            ("Limitler tabını soruyor.", "Google Chrome"),
            ("limitler sekmesine evet de", "Google Chrome"),
            ("Login session'ı ne soruyor?", "Safari"),
            ("ÜÇÜNCÜ OTURUMA GEÇ", "Terminal"),
            ("Yeni bir tab aç.", "Google Chrome"),
            // Without the apostrophe, typed without Turkish letters, and
            // in capitals.
            ("Teslimat tabındaki hatayı oku.", "Google Chrome"),
            ("limitler tabinin ciktisini goster", "Google Chrome"),
            ("TESLİMAT TABINA GEÇ", "Google Chrome"),
            ("Tabları listele.", "Google Chrome"),
        ] {
            for front in ["Rex", "Kod", "Slack"] {
                assert_eq!(judged(said, app, front), refused(app), "{said} with {front} in front");
            }
        }
        // The user says where the tab is: the app's name, or a browser.
        for (said, app) in [
            ("Chrome'da yeni tab aç.", "Google Chrome"),
            ("Slack tabına geç.", "Slack"),
            ("VS Code'daki öbür tabı kapat.", "Visual Studio Code"),
            ("Tarayıcıdaki sekmeyi kapat.", "Google Chrome"),
            ("close the browser tab", "Safari"),
        ] {
            assert_eq!(judged(said, app, "Rex"), None, "{said}");
        }
        // A sentence with no word for a tab is not judged: what is
        // written down of it may be wrong, and a wish for an app has many
        // forms.
        for (said, app) in [
            ("Chrome'u aç.", "Google Chrome"),
            ("Takvime bak.", "Calendar"),
            ("Mesajlara geç.", "Messages"),
            ("sulle chiavi", "Slack"),
            ("Evet.", "Google Chrome"),
            ("", "Google Chrome"),
            // A yes, as people write "tabii". The model asked, and this
            // is the answer.
            ("Tabi.", "Google Chrome"),
            ("Tabi ki.", "Google Chrome"),
            ("tabi, takvimi aç", "Calendar"),
            ("Tabii.", "Google Chrome"),
            // Words that only begin like "tab".
            ("Tabii, tabloyu göster.", "Numbers"),
            ("Son John metin mesajı ne?", "Messages"),
        ] {
            assert_eq!(judged(said, app, "Rex"), None, "{said}");
        }
        // The app in front is never refused, by its name or by the last
        // part of a window's class. (No server drives "Kod" here.)
        assert_eq!(judged("Teslimat tabına geç.", "Kod", "Kod"), None);
        assert_eq!(judged("Teslimat tabına geç.", "Rex", "Rex"), None);
        assert_eq!(judged("Teslimat tabına geç.", "Ghostty", "com.mitchellh.ghostty"), None);
        assert_eq!(judged("Teslimat tabına geç.", "Google Chrome", "com.mitchellh.ghostty"), refused("Google Chrome"));
        // The model's name for the app in front is not always the one
        // that the app shows.
        for (front, wanted, same) in [
            ("Google Chrome", "Chrome", true),
            ("Microsoft Edge", "Edge", true),
            ("Code", "Visual Studio Code", true),
            ("Code", "VS Code", true),
            ("iTerm2", "iTerm", true),
            ("Brave Browser", "Brave", true),
            ("Safari", "Safari.app", true),
            ("Google Chrome", "Safari", false),
            ("Microsoft Edge", "Microsoft Teams", false),
            ("Google Chrome", "Google Drive", false),
            ("Rex", "Google Chrome", false),
            // Two letters name nothing.
            ("Apple TV", "TV", false),
        ] {
            assert_eq!(is_in_front(front, wanted), same, "{front} and {wanted}");
        }
        assert_eq!(judged("Öbür sekmeyi kapat.", "Chrome", "Google Chrome"), None);
        assert_eq!(judged("Öbür sekmeyi kapat.", "Safari", "Google Chrome"), refused("Safari"));
        // The app in front cannot be told: the call is refused.
        assert_eq!(unasked_app_in(&open("Google Chrome"), "Teslimat tabına geç.", drives, || None), refused("Google Chrome"));
        // An app that a server drives is where the tab is: it is opened,
        // whatever is in front, and the app in front is not asked for.
        assert_eq!(judged("Limitler tabı yapsın.", "Rex", "Kod"), None);
        assert_eq!(unasked_app_in(&open("Rex"), "Teslimat tabına geç.", drives, || panic!("asked")), None);
        // Nothing changes where no server drives an app.
        assert_eq!(unasked_app_in(&open("Google Chrome"), "Teslimat tabına geç.", |_| None, || Some("Rex".into())), None);
        // Only a call that opens an app, and neither the server nor the
        // app in front is asked for any other.
        let key = ToolCall { id: "1".into(), name: "key".into(), args: serde_json::json!({"combo": "1"}) };
        let never = |_: Option<&str>| -> Option<Driver> { panic!("asked for a call that opens no app") };
        assert_eq!(unasked_app_in(&crate::tools::parse(&key).unwrap().action, "Teslimat tabına geç.", never, || panic!("asked")), None);
        assert_eq!(unasked_app_in(&open("Google Chrome"), "Chrome'u aç.", never, || panic!("asked")), None);
        // What the model reads names the app, and says when the server
        // is not there.
        let answer = refused("Google Chrome").unwrap().answer();
        assert!(answer.contains("did not name Google Chrome") && answer.contains("use those tools"), "{answer}");
        let away = Unasked { by: Driver { server: "rex".into(), connected: false }, wanted: "Google Chrome".into() }.answer();
        assert!(away.contains("(rex is not)") && away.contains("ask them") && !away.contains("use those tools"), "{away}");

        // The words: a name's short word names nothing.
        assert!(speaks_of_a_tab("vs tabına geç", "VS Code"));
        assert!(!speaks_of_a_tab("code tabına geç", "VS Code"));
        assert!(speaks_of_a_tab("not tabına geç", "Notes"));
        for word in ["tab", "tabs", "tabı", "tabına", "tabina", "tabındaki", "tabının", "tabıyla", "tabım", "tabda", "tabdaki", "tabine", "tabları", "tablarına"] {
            assert!(a_tab(word), "{word}");
        }
        for word in ["tabi", "tabii", "tablo", "tabloyu", "table", "tables", "tabak", "taban", "tabela", "tablet", "sekme", "ta"] {
            assert!(!a_tab(word), "{word}");
        }
    }

    #[test]
    fn nothing_is_typed_by_hand_in_an_app_a_server_drives() {
        use super::{Driven, driven_in};
        let call = |name: &str, args: serde_json::Value| {
            crate::tools::parse(&crate::llm::ToolCall { id: "1".into(), name: name.into(), args }).unwrap().action
        };
        let rex = |connected| crate::mcp::Driver { server: "rex".into(), connected };
        // The user's config says the rex server drives Rex.
        let drives = |app: Option<&str>| app.is_none_or(|app| crate::apps::same_app(app, "Rex")).then(|| rex(true));
        let front = |app: &str| Some(app.to_string());
        let one = call("key", serde_json::json!({"combo": "1"}));
        let typed = call("type_text", serde_json::json!({"text": "1"}));

        // The choice's number, as a key or as text, with Rex in front.
        let refused = Driven { app: Some("Rex".into()), by: rex(true) };
        assert_eq!(driven_in(&one, front("Rex"), drives), Some(refused.clone()));
        assert_eq!(driven_in(&typed, front("Rex"), drives), Some(refused.clone()));
        assert_eq!(driven_in(&call("key", serde_json::json!({"combo": "shift+tab"})), front("Rex"), drives), Some(refused.clone()));
        // The answer names the app and the tools to use in place of the key.
        assert!(refused.answer().starts_with("not done: Rex is in front"));
        assert!(refused.answer().contains("Use the rex tools"));

        // In another app the same calls go.
        assert_eq!(driven_in(&one, front("Notes"), drives), None);
        assert_eq!(driven_in(&typed, front("Google Chrome"), drives), None);
        // The app in front cannot be told: it could be Rex, so the call is
        // refused, and the answer says that and names no app.
        let unknown = driven_in(&typed, None, drives).expect("refused");
        assert_eq!(unknown.app, None);
        assert!(unknown.answer().contains("cannot be told") && !unknown.answer().contains("Use the rex tools"));
        // With no server that drives an app, nothing changes anywhere.
        assert_eq!(driven_in(&typed, front("Rex"), |_| None), None);
        assert_eq!(driven_in(&typed, None, |_| None), None);

        // What is neither typing nor a key goes in Rex too: the mouse sends
        // nothing, and the way to another app has to stay open.
        for (name, args) in [
            ("click", serde_json::json!({"x": 1, "y": 1})),
            ("scroll", serde_json::json!({"x": 1, "y": 1, "dy": -3})),
            ("open_app", serde_json::json!({"name": "Slack"})),
            ("open_url", serde_json::json!({"url": "https://example.com"})),
            ("wait", serde_json::json!({"seconds": 1})),
        ] {
            assert_eq!(driven_in(&call(name, args), front("Rex"), drives), None, "{name}");
        }

        // A server that is not connected still drives its app, and the
        // answer says that its tools are missing, not to use them.
        let down = |app: Option<&str>| app.is_none_or(|app| crate::apps::same_app(app, "Rex")).then(|| rex(false));
        let refused = driven_in(&one, front("Rex"), down).expect("still refused");
        assert!(!refused.answer().contains("Use the rex tools"));
        assert!(refused.answer().contains("not connected"));
    }

    #[test]
    fn a_run_that_only_watches_holds_back_all_but_a_few_actions() {
        use super::harmless;
        let call = |name: &str, args: serde_json::Value| {
            crate::tools::parse(&crate::llm::ToolCall { id: "1".into(), name: name.into(), args }).unwrap().action
        };
        for (name, args) in [("wait", serde_json::json!({"seconds": 1})), ("done", serde_json::json!({"summary": "x"})), ("clear_overlay", serde_json::json!({}))] {
            assert!(harmless(&call(name, args)), "{name}");
        }
        // In a live call: a server's tool goes through, the tools that read
        // the real screen do not, and neither does a name nobody knows.
        let live = |name: &str| crate::llm::ToolCall { id: "1".into(), name: name.into(), args: serde_json::json!({}) };
        assert!(super::goes_through(&live("rex__sessions"), true));
        assert!(super::goes_through(&live("clear_overlay"), false));
        // A skill's text is the app's own, not the screen's.
        assert!(super::goes_through(&live(crate::skills::TOOL), false));
        for name in ["read_screen", "find", "point", "think", "something_new"] {
            assert!(!super::goes_through(&live(name), false), "{name}");
        }
        // Everything that touches the screen, another program, or what the
        // app keeps about the user: also what a later version adds.
        for (name, args) in [
            ("click", serde_json::json!({"x": 1, "y": 1})),
            ("type_text", serde_json::json!({"text": "x"})),
            ("key", serde_json::json!({"combo": "enter"})),
            ("open_app", serde_json::json!({"name": "Notes"})),
            ("open_url", serde_json::json!({"url": "https://example.com"})),
            ("quit_app", serde_json::json!({"name": "Notes"})),
            ("remember", serde_json::json!({"note": "x"})),
            ("scroll", serde_json::json!({"x": 1, "y": 1, "dy": -3})),
        ] {
            assert!(!harmless(&call(name, args)), "{name}");
        }
    }

    /// What counts as a deed for the live call's rule about a promise.
    #[test]
    fn a_call_may_have_acted_unless_its_server_says_that_it_did_nothing() {
        use super::{may_have_acted, ServerAnswer};
        let (by_hand, by_no_hand) = (true, false);
        let (reads, may_act) = (Some(true), Some(false));
        let no_server = None;
        // The app's own tools: only those that act by hand.
        assert!(may_have_acted(by_hand, no_server, None));
        assert!(!may_have_acted(by_no_hand, no_server, None));
        // A server's tool, however the call went, unless the server
        // marks the tool as one that only reads.
        for how in [Some(ServerAnswer::WentWell { acts: true }), Some(ServerAnswer::WentWell { acts: false }), Some(ServerAnswer::Failed), None] {
            assert!(may_have_acted(by_no_hand, may_act, how), "{how:?}");
            assert!(!may_have_acted(by_no_hand, reads, how), "{how:?}");
        }
        // And not when the server says that this call did nothing.
        assert!(!may_have_acted(by_no_hand, may_act, Some(ServerAnswer::Refused)));
    }

    /// With `review_seconds` at two, the user's "hayır" one second after
    /// the card came up was written down after the action had gone.
    #[test]
    fn a_card_waits_for_a_sentence_that_was_begun() {
        use super::{card_goes, written_since, CARD_HOLD_MAX, CARD_VOICE_LATE, CARD_VOICE_TAIL};
        let ms = std::time::Duration::from_millis;
        let (written, on_its_way) = (true, false);
        let holds = |voice, written, over| card_goes(voice, written, over).is_none();
        // No voice while it counted: it goes when its time is up.
        assert!(!holds(None, on_its_way, ms(0)));
        assert!(!holds(None, written, ms(0)));
        // A voice a second ago: the sentence is on its way.
        assert!(holds(Some(ms(1000)), on_its_way, ms(0)));
        assert!(holds(Some(ms(1900)), on_its_way, ms(1500)));
        // In a call of a test set the "hayır" ended half a second before
        // the card's time was up, and was written down two seconds after
        // it had ended. The card had gone on a moment before.
        assert!(holds(Some(ms(2000)), on_its_way, ms(1500)));
        assert!(holds(Some(ms(3500)), on_its_way, ms(3000)));
        assert!(holds(Some(CARD_VOICE_LATE - ms(1)), on_its_way, ms(3000)));
        // A sentence that is written down in the first two seconds after
        // the voice may be an older one. "Bu yanlış. Hayır.": the first
        // is written while the "hayır" is on its way, and the card waits.
        assert!(holds(Some(ms(700)), written, ms(400)));
        assert!(holds(Some(CARD_VOICE_TAIL - ms(1)), written, ms(0)));
        // After those two seconds a sentence that is written down and
        // was no "hayır" lets the action go.
        assert_eq!(card_goes(Some(CARD_VOICE_TAIL), written, ms(500)), Some("a sentence was written down after the voice"));
        assert_eq!(card_goes(Some(ms(3000)), written, ms(500)), Some("a sentence was written down after the voice"));
        // A sound that brought no words holds the card for four seconds.
        assert_eq!(card_goes(Some(CARD_VOICE_LATE), on_its_way, ms(500)), Some("no sentence came after the voice"));
        assert!(!holds(Some(ms(4500)), on_its_way, ms(0)));
        // A room that is never quiet holds no card for good.
        assert!(holds(Some(ms(100)), on_its_way, CARD_HOLD_MAX - ms(1)));
        assert_eq!(card_goes(Some(ms(100)), on_its_way, CARD_HOLD_MAX), Some("it had waited its longest"));
        assert_eq!(card_goes(Some(ms(100)), written, CARD_HOLD_MAX), Some("it had waited its longest"));

        // The card never goes on where it held before this: a voice
        // less than two seconds ago, and less than five seconds past its
        // time, whatever was written. And past the four seconds, or with
        // a sentence written after the two, it goes.
        for voice in (0..=6000).step_by(250) {
            for over in (0..=6000).step_by(250) {
                for was_written in [written, on_its_way] {
                    let held_before = ms(voice) < CARD_VOICE_TAIL && ms(over) < CARD_HOLD_MAX;
                    let holds_now = holds(Some(ms(voice)), was_written, ms(over));
                    assert!(!held_before || holds_now, "{voice} {over} {was_written}");
                    if ms(voice) >= CARD_VOICE_LATE || ms(over) >= CARD_HOLD_MAX || (ms(voice) >= CARD_VOICE_TAIL && was_written) {
                        assert!(!holds_now, "{voice} {over} {was_written}");
                    }
                }
            }
        }

        // A sentence counts as written since the voice only when it was
        // written at the last sound of it or later. One that was written
        // before is an older sentence.
        let voice = std::time::Instant::now();
        assert!(!written_since(Some(voice), None));
        assert!(!written_since(None, Some(voice)));
        assert!(!written_since(Some(voice + ms(1)), Some(voice)));
        assert!(written_since(Some(voice), Some(voice)));
        assert!(written_since(Some(voice), Some(voice + ms(300))));
    }

    /// Where the user is heard apart, a card that had counted down approved
    /// when its longest wait was over, with words still on their way, and
    /// also when nothing could hear the user any more.
    #[test]
    fn a_card_does_not_approve_over_words_that_could_not_be_heard() {
        use super::{card_at_zero, AtZero, CARD_LOW, CARD_OWED, CARD_OWED_MAX};
        use crate::realtime::apart::Owed;
        let ms = std::time::Duration::from_millis;
        let zero = std::time::Instant::now();
        let started = zero - ms(2000);
        let at = |deaf, owed, now| card_at_zero(deaf, owed, started, zero, now);
        // Nothing was said: it goes when its time is up.
        assert_eq!(at(false, Owed::Nothing, zero), AtZero::Approves);
        // A sound too low to count as a voice may be a "hayır" on its way:
        // the card waits a moment for it, and not for long.
        assert_eq!(at(false, Owed::Low, zero), AtZero::Waits);
        assert_eq!(at(false, Owed::Low, zero + CARD_LOW - ms(1)), AtZero::Waits);
        assert_eq!(at(false, Owed::Low, zero + CARD_LOW), AtZero::Approves);
        // Words are on their way: it waits for them, whenever they were begun.
        let before = Owed::Since(Some(zero - ms(300)));
        assert_eq!(at(false, before, zero), AtZero::Waits);
        assert_eq!(at(false, Owed::Since(Some(zero + ms(900))), zero + ms(1000)), AtZero::Waits);
        assert_eq!(at(false, Owed::Since(None), zero + ms(1000)), AtZero::Waits);
        // They have come and were no "hayır": it goes.
        assert_eq!(at(false, Owed::Nothing, zero + ms(1500)), AtZero::Approves);
        // Words that were begun in time take long: it goes on waiting for them, and it does
        // not approve when it has waited as long as it may. Nor for words of which it is not
        // known when they were begun.
        for owed in [before, Owed::Since(Some(zero + CARD_OWED - ms(1))), Owed::Since(None)] {
            assert_eq!(at(false, owed, zero + CARD_OWED), AtZero::Waits, "{owed:?}");
            assert_eq!(at(false, owed, zero + CARD_OWED_MAX - ms(1)), AtZero::Waits, "{owed:?}");
            assert_eq!(at(false, owed, zero + CARD_OWED_MAX), AtZero::Cancels, "{owed:?}");
        }
        // Words begun long after its time are no answer to it: a room that is never quiet
        // holds no card for good.
        assert_eq!(at(false, Owed::Since(Some(zero + CARD_OWED)), zero + CARD_OWED + ms(100)), AtZero::Approves);
        // A voice while the card was up brought no words. That is not the same as nothing
        // said: it may have been a "hayır". Also one that began before the card and went on.
        for began in [Some(started + ms(500)), Some(started - ms(200)), None] {
            let unheard = Owed::Unheard { began, last: started + ms(900) };
            assert_eq!(at(false, unheard, zero), AtZero::Cancels, "{began:?}");
            assert_eq!(at(false, unheard, zero + ms(4000)), AtZero::Cancels, "{began:?}");
        }
        // A voice that was over before the card came up was no word to it. Nor is one that
        // began long after its time.
        assert_eq!(at(false, Owed::Unheard { began: Some(started - ms(900)), last: started - ms(1) }, zero), AtZero::Approves);
        let late = zero + CARD_OWED;
        assert_eq!(at(false, Owed::Unheard { began: Some(late), last: late + ms(300) }, late + ms(5000)), AtZero::Approves);
        // Nothing can hear the user: it does not go on as if they had said nothing.
        assert_eq!(at(true, Owed::Nothing, zero), AtZero::Cancels);
        assert_eq!(at(true, before, zero + ms(100)), AtZero::Cancels);
        // And no card waits for a word then, also one that does not count down. In a call
        // that the model hears itself, what an earlier call left behind gives up no card.
        assert!(super::card_is_given_up(true, true));
        assert!(!super::card_is_given_up(true, false));
        assert!(!super::card_is_given_up(false, true));
    }

    #[test]
    fn a_card_that_waits_is_approved_by_a_yes_with_its_number() {
        use super::{approves, review_code, Spoken};
        // As the live model writes what it hears: "Evet 47.", "Evet, 32."
        for said in ["evet 47", "Evet 47.", "Evet, 47.", "yes 47", "onayla 47"] {
            assert_eq!(approves(said, 47), Spoken::Approves, "{said}");
        }
        // A "yes" with another number is a guess.
        for said in ["evet 46", "Evet, 4.", "evet 47 48", "yes 74"] {
            assert_eq!(approves(said, 47), Spoken::Wrong, "{said}");
        }
        // A bare yes, a bare number, a no, or other words approve nothing.
        for said in ["evet", "yes", "47", "hayır 47", "evet 47 ama önce testleri çalıştır ve sonra bekle", "kırk yedi", ""] {
            assert_eq!(approves(said, 47), Spoken::Other, "{said}");
        }
        // The number is new for each card, and has two digits.
        let codes: std::collections::HashSet<u8> = (0..300).map(|_| review_code()).collect();
        assert!(codes.iter().all(|c| (10..=99).contains(c)));
        assert!(codes.len() > 40, "only {} different numbers in 300 cards", codes.len());
    }

    #[test]
    fn a_key_that_stops_the_terminals_program_waits_for_the_user() {
        let judge = |g, v| judge_stop_key(g, "Rex", "ctrl+c", "it stops the program that is running there", v);
        assert_eq!(judge(TerminalGuard::Off, Verdict::Allow), Verdict::Allow);
        assert_eq!(
            judge(TerminalGuard::Confirm, Verdict::Allow),
            Verdict::Confirm("Press ctrl+c in Rex: it stops the program that is running there".into())
        );
        assert_eq!(
            judge(TerminalGuard::Review, Verdict::Allow),
            Verdict::Review("Press ctrl+c in Rex: it stops the program that is running there".into())
        );
        // A verdict another check gave is kept as it is.
        for v in [Verdict::Block("no".into()), Verdict::Confirm("Sensitive".into()), Verdict::Review("Sensitive".into())] {
            assert_eq!(judge(TerminalGuard::Confirm, v.clone()), v);
        }
    }

    #[test]
    fn the_terminal_the_agent_opened_is_tracked() {
        let open = |name: &str| Action::OpenApp { name: name.into() };
        // Opening a terminal sets the note; a failed open changes nothing.
        assert_eq!(track_terminal(None, &open("kitty"), true).as_deref(), Some("kitty"));
        assert_eq!(track_terminal(Some("foot".into()), &open("gnome-terminal-server"), true).as_deref(), Some("gnome-terminal-server"));
        assert_eq!(track_terminal(Some("foot".into()), &open("Alacritty"), false).as_deref(), Some("foot"));
        // "terminal" and "console" count even where the class differs.
        assert_eq!(track_terminal(None, &open("terminal"), true).as_deref(), Some("terminal"));
        assert_eq!(track_terminal(None, &open("Console"), true).as_deref(), Some("Console"));
        // Opening anything else clears it, failed or not.
        assert_eq!(track_terminal(Some("kitty".into()), &open("Firefox"), true), None);
        assert_eq!(track_terminal(Some("kitty".into()), &open("Files"), false), None);
        // So do these.
        let url = Action::OpenUrl { url: "https://example.com".into(), app: None };
        assert_eq!(track_terminal(Some("kitty".into()), &url, true), None);
        let quit = Action::QuitApp { name: "kitty".into() };
        assert_eq!(track_terminal(Some("kitty".into()), &quit, true), None);
        let mail = Action::ComposeEmail { to: "a@b.c".into(), subject: "x".into(), body: "y".into(), client: None };
        assert_eq!(track_terminal(Some("kitty".into()), &mail, true), None);
        // A terminal-opening key sets it; a failed one changes nothing.
        // (normalise_combo sorts modifiers and folds super into cmd.)
        let key = |c: &str| Action::Key { combo: c.into() };
        assert_eq!(track_terminal(None, &key("ctrl+alt+t"), true).as_deref(), Some("terminal"));
        assert_eq!(track_terminal(None, &key("Super+Return"), true).as_deref(), Some("terminal"));
        assert_eq!(track_terminal(None, &key("super+enter"), true).as_deref(), Some("terminal"));
        assert_eq!(track_terminal(None, &key("ctrl+alt+t"), false).as_deref(), None);
        // A known name gives way to the key's generic one.
        assert_eq!(track_terminal(Some("kitty".into()), &key("ctrl+alt+t"), true).as_deref(), Some("terminal"));
        // Other keys, clicks and typing keep it: the agent clicks into its
        // terminal to focus it.
        assert_eq!(track_terminal(Some("kitty".into()), &key("ctrl+c"), true).as_deref(), Some("kitty"));
        let click = Action::Click { at: None, button: "left".into(), clicks: 1, target: None };
        assert_eq!(track_terminal(Some("kitty".into()), &click, true).as_deref(), Some("kitty"));
        let typed = Action::Type { text: "ls\n".into() };
        assert_eq!(track_terminal(Some("kitty".into()), &typed, true).as_deref(), Some("kitty"));
    }
}
