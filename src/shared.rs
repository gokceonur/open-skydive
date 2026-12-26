//! State shared between the UI thread, the agent thread, the input watcher
//! and the voice pipeline.

use crate::config::Config;
use parking_lot::{Mutex, RwLock};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Receives microphone audio (samples, rate) as it is recorded.
pub type MicTap = crossbeam_channel::Sender<(Vec<f32>, u32)>;

/// What the agent is doing right now. Drives the status orb, the bar text
/// and the overlay.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Idle,
    /// Recording the microphone.
    Listening,
    /// Waiting for the model.
    Thinking,
    /// Executing an action; the text describes it ("Clicking Save").
    Acting(String),
    /// Waiting for the user to review a sensitive action.
    Review(Review),
    /// The user moved the mouse; the agent yields until resumed.
    Paused,
}

impl Status {
    pub fn is_active(&self) -> bool {
        !matches!(self, Status::Idle | Status::Listening)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Review {
    pub description: String,
    pub reason: String,
    pub started: Instant,
    pub duration: Duration,
    /// It sends, posts, pays or deletes: no countdown, it waits for an OK.
    pub waits: bool,
}

impl Review {
    /// "3s" while counting down; "OK?" when it waits for the user.
    pub fn short(&self) -> String {
        if self.waits { "OK?".into() } else { format!("{:.0}s", self.remaining().as_secs_f32().ceil()) }
    }
    /// The line under the card.
    pub fn hint(&self) -> String {
        if self.waits {
            "Waiting for your OK".into()
        } else {
            format!("Continuing in {:.0}s", self.remaining().as_secs_f32().ceil())
        }
    }
    /// The approve button's word.
    pub fn go(&self) -> &'static str {
        if self.waits { "Approve" } else { "Continue" }
    }
    pub fn remaining(&self) -> Duration {
        self.duration.saturating_sub(self.started.elapsed())
    }
    pub fn progress(&self) -> f32 {
        if self.waits {
            return 0.0;
        }
        if self.duration.is_zero() {
            return 1.0;
        }
        (self.started.elapsed().as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedKind {
    User,
    Assistant,
    /// The model's short note about what it sees / is about to do.
    Thought,
    Action,
    System,
    Error,
}

#[derive(Debug, Clone)]
pub struct FeedItem {
    pub kind: FeedKind,
    pub text: String,
    pub at: Instant,
}

/// Things drawn on the transparent overlay above the screen.
/// Coordinates are screen points (top-left origin of the main display).
#[derive(Debug, Clone)]
pub enum Mark {
    Circle { x: f32, y: f32, r: f32 },
    Box { x: f32, y: f32, w: f32, h: f32 },
    Arrow { x1: f32, y1: f32, x2: f32, y2: f32 },
    /// Freehand drawing.
    Path { points: Vec<(f32, f32)> },
    /// Dims the screen except for this rectangle.
    Spotlight { x: f32, y: f32, w: f32, h: f32 },
    Text { x: f32, y: f32 },
}

#[derive(Debug, Clone)]
pub struct Annotation {
    pub mark: Mark,
    pub label: Option<String>,
    pub created: Instant,
    pub ttl: Duration,
}

#[derive(Debug, Clone)]
pub struct Caption {
    pub text: String,
    pub created: Instant,
    pub ttl: Duration,
    /// What the model heard the user say, not something it said itself.
    pub heard: bool,
}

impl Caption {
    /// The caption that shows what the model heard the user say, so a
    /// mishearing is seen at once and not only in the chat feed. None
    /// when nothing was heard.
    pub fn heard(text: &str) -> Option<Caption> {
        const MAX: usize = 90;
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            return None;
        }
        let shown = if words.chars().count() > MAX {
            let cut: String = words.chars().take(MAX).collect();
            format!("{}\u{2026}", cut.trim_end())
        } else {
            words
        };
        let secs = (3.0 + shown.chars().count() as f32 / 20.0).min(7.0);
        Some(Caption {
            text: format!("Heard: \u{201c}{shown}\u{201d}"),
            created: Instant::now(),
            ttl: Duration::from_secs_f32(secs),
            heard: true,
        })
    }
}

/// The reply the live model is giving right now. In a silent call what the
/// model says shows only as text, and the words come at the pace of speech:
/// a reply of three sentences took eighteen seconds to appear when it was
/// shown only once it was complete. So it is shown while it is said.
#[derive(Debug, Clone)]
pub struct LiveReply {
    /// The time stamp of the feed item that holds it.
    pub item: Instant,
    /// When its newest words came.
    pub updated: Instant,
    pub text: String,
}

impl LiveReply {
    /// For this long after its newest words the overlay shows it. A reply
    /// that never ends, as when the connection drops, then goes away.
    pub const FRESH: Duration = Duration::from_secs(6);

    /// What the overlay shows of it: its end, where the newest words are.
    pub fn caption(&self) -> Option<String> {
        (self.updated.elapsed() < Self::FRESH).then(|| tail(&self.text, CAPTION_CHARS))
    }
}

/// How much of a reply the overlay shows. All of it is in the feed.
pub const CAPTION_CHARS: usize = 150;

/// A reply as one line of plain text, for the overlay. The feed draws a
/// reply's Markdown, and there `refreshToken()` between backticks is
/// code. The overlay draws the text as it is, so the backticks go.
pub fn one_line(text: &str) -> String {
    text.replace('`', "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The end of `text` in at most `max` characters, from a word's start, with
/// an ellipsis in front when something was left out. The ellipsis counts:
/// the overlay cuts a caption that is longer, and would cut the newest word.
pub fn tail(text: &str, max: usize) -> String {
    let one_line = one_line(text);
    let count = one_line.chars().count();
    if count <= max {
        return one_line;
    }
    let cut: String = one_line.chars().skip(count + 1 - max).collect();
    let cut = cut.split_once(' ').map_or(cut.as_str(), |(_, rest)| rest);
    format!("\u{2026}{cut}")
}

/// Which captions to draw: what was heard last, and the newest reply that
/// came after it. A reply to the request before is left out, so it never
/// stands under words it did not answer.
pub fn captions_to_show(captions: &[Caption]) -> (Option<&Caption>, Option<&Caption>) {
    let heard = captions.iter().rev().find(|c| c.heard);
    let reply = captions.iter().rev().find(|c| !c.heard).filter(|r| heard.is_none_or(|h| r.created >= h.created));
    (heard, reply)
}

/// A click ripple at a point, for visual feedback.
#[derive(Debug, Clone, Copy)]
pub struct Ripple {
    pub x: f32,
    pub y: f32,
    pub created: Instant,
}

#[derive(Debug, Default)]
pub struct UiState {
    pub feed: VecDeque<FeedItem>,
    pub annotations: Vec<Annotation>,
    pub captions: Vec<Caption>,
    pub ripples: Vec<Ripple>,
    /// Partial transcript while listening.
    pub live_transcript: String,
    /// Words being recognised right now (live, before the phrase ends).
    pub live_partial: String,
    /// The reply the live model is giving right now, if it is shown.
    pub live_reply: Option<LiveReply>,
    /// Microphone levels for the waveform, newest last.
    pub mic_levels: VecDeque<f32>,
    /// Last weekly usage figure, for the settings panel.
    pub usage_hours_this_week: f32,
    /// Set by the watcher when the hotkey fires; consumed by the UI.
    pub hotkey_fired: bool,
    /// Missing permissions etc. shown once in the bar.
    pub notices: Vec<String>,
    /// The transcript file of the open conversation (once it has one).
    pub session_path: Option<std::path::PathBuf>,
    /// The chat window asks the bar (which owns the microphone) to toggle it.
    pub mic_toggle: bool,
    /// The microphone is on (mirrored by the bar for the chat window).
    pub listening: bool,
    /// A live call ended without the user hanging up: turn the microphone
    /// off rather than let phrases go quietly to the turn-based agent.
    pub mic_off: bool,
    /// Where the chat window is on screen (points), when it's open. It is
    /// hidden from the model's screen capture, so the agent must not click
    /// into it by mistake.
    pub chat_rect: Option<egui::Rect>,
    /// The agent is about to click where the chat window is: the UI sends
    /// the window behind the others and clears this.
    pub lower_chat: bool,
    /// Where the floating bar/orb window is on screen (points). It is also
    /// hidden from the model's capture.
    pub bar_rect: Option<egui::Rect>,
    /// Until then the bar lets clicks through to the app below it.
    pub bar_click_through_until: Option<std::time::Instant>,
    /// The bar currently lets clicks through (set by the UI once applied).
    pub bar_click_through: bool,
}

pub struct Shared {
    pub status: Mutex<Status>,
    pub ui: Mutex<UiState>,
    pub config: RwLock<Config>,
    /// The agent has a task it is working on (even while paused).
    pub running: AtomicBool,
    /// Stop requested (stop button, double Escape, hotkey).
    pub stop: AtomicBool,
    /// The user took the mouse.
    pub takeover: AtomicBool,
    /// A chat-only reply (no computer use) is streaming.
    pub chatting: AtomicBool,
    /// Voice phrases go to chat mode (started from the chat window with
    /// "Use computer" off) instead of the agent.
    pub voice_to_chat: AtomicBool,
    /// The pause came from a spoken/typed "wait", not from the mouse.
    pub voice_paused: AtomicBool,
    /// The agent is driving the mouse/keyboard right now; the watcher
    /// ignores input during this window.
    pub agent_busy: AtomicBool,
    /// The agent has used the mouse/keyboard in this task (reset by the
    /// watcher when the task ends).
    pub agent_acted: AtomicBool,
    /// Counts the agent's inputs, so a watcher polling slower than a fast
    /// click still notices that one happened.
    pub agent_input_seq: std::sync::atomic::AtomicU64,
    /// The microphone hears the user mid-phrase right now.
    pub user_speaking: AtomicBool,
    /// Phrases cut from the microphone and not yet transcribed and sent.
    pub phrases_in_flight: std::sync::atomic::AtomicU32,
    /// When the last computer-use task ended: follow-up speech right after
    /// it ("and then open LinkedIn") continues it.
    pub last_task_end: Mutex<Option<std::time::Instant>>,
    /// What the user last asked for, in their words (for the click decider).
    pub request: Mutex<String>,
    /// Raw microphone audio for a realtime model session (audio goes
    /// straight to the model). Never stored.
    pub mic_tap: Mutex<Option<MicTap>>,
    /// What a live call's voice hands this computer's speakers, for the
    /// microphone's side to take out of what it hears. Never stored.
    pub speaker_tap: Mutex<Option<crate::aec::Speaker>>,
    /// A live realtime-model session is running.
    pub live: AtomicBool,
    /// Where the agent last put the cursor (screen points).
    pub agent_x: AtomicI32,
    pub agent_y: AtomicI32,
    /// Whether the agent cursor glyph should be drawn.
    pub agent_cursor_visible: AtomicBool,
    pub egui_ctx: Mutex<Option<egui::Context>>,
    /// `--demo`: scripted UI, the watcher must not treat it as a session.
    pub demo: AtomicBool,
}

const FEED_LIMIT: usize = 200;

impl Shared {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            status: Mutex::new(Status::Idle),
            ui: Mutex::new(UiState::default()),
            config: RwLock::new(config),
            running: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            takeover: AtomicBool::new(false),
            chatting: AtomicBool::new(false),
            voice_to_chat: AtomicBool::new(false),
            voice_paused: AtomicBool::new(false),
            agent_busy: AtomicBool::new(false),
            agent_acted: AtomicBool::new(false),
            agent_input_seq: std::sync::atomic::AtomicU64::new(0),
            user_speaking: AtomicBool::new(false),
            phrases_in_flight: std::sync::atomic::AtomicU32::new(0),
            last_task_end: Mutex::new(None),
            request: Mutex::new(String::new()),
            mic_tap: Mutex::new(None),
            speaker_tap: Mutex::new(None),
            live: AtomicBool::new(false),
            agent_x: AtomicI32::new(0),
            agent_y: AtomicI32::new(0),
            agent_cursor_visible: AtomicBool::new(false),
            egui_ctx: Mutex::new(None),
            demo: AtomicBool::new(false),
        })
    }

    pub fn repaint(&self) {
        if let Some(ctx) = self.egui_ctx.lock().as_ref() {
            ctx.request_repaint();
            ctx.request_repaint_of(egui::ViewportId::from_hash_of(crate::ui::chat::VIEWPORT));
        }
    }

    pub fn set_status(&self, s: Status) {
        *self.status.lock() = s;
        self.repaint();
    }

    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }

    pub fn push_feed(&self, kind: FeedKind, text: impl Into<String>) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        let mut ui = self.ui.lock();
        ui.feed.push_back(FeedItem {
            kind,
            text,
            at: Instant::now(),
        });
        while ui.feed.len() > FEED_LIMIT {
            ui.feed.pop_front();
        }
        drop(ui);
        self.repaint();
    }

    /// Show `text`, what the live model has said of its reply so far: as a
    /// line of the feed that grows, and as the overlay's caption. `fresh`
    /// says that a new reply begins: a line still open from a reply that
    /// never ended is then left as it is.
    pub fn live_reply(&self, text: &str, fresh: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let mut ui = self.ui.lock();
        let now = Instant::now();
        let open = if fresh { None } else { ui.live_reply.as_ref().map(|r| r.item) };
        let item = match open.and_then(|at| ui.feed.iter_mut().rev().find(|i| i.at == at && i.kind == FeedKind::Assistant)) {
            Some(found) => {
                found.text = text.to_string();
                found.at
            }
            None => {
                ui.feed.push_back(FeedItem { kind: FeedKind::Assistant, text: text.to_string(), at: now });
                while ui.feed.len() > FEED_LIMIT {
                    ui.feed.pop_front();
                }
                now
            }
        };
        ui.live_reply = Some(LiveReply { item, updated: now, text: text.to_string() });
        drop(ui);
        self.repaint();
    }

    /// The live model's reply is complete. `text` is all of it, and it
    /// takes the place of what was shown while it was said. None when the
    /// reply is not for the user after all: what was shown of it goes away.
    /// Returns whether a part of it had been shown.
    pub fn end_live_reply(&self, text: Option<&str>) -> bool {
        let mut ui = self.ui.lock();
        let live = ui.live_reply.take();
        let item = live.as_ref().map(|r| r.item);
        match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => match item.and_then(|at| ui.feed.iter_mut().rev().find(|i| i.at == at && i.kind == FeedKind::Assistant)) {
                Some(found) => found.text = text.to_string(),
                None => {
                    ui.feed.push_back(FeedItem { kind: FeedKind::Assistant, text: text.to_string(), at: Instant::now() });
                    while ui.feed.len() > FEED_LIMIT {
                        ui.feed.pop_front();
                    }
                }
            },
            None => {
                if let Some(at) = item {
                    ui.feed.retain(|i| !(i.at == at && i.kind == FeedKind::Assistant));
                }
            }
        }
        drop(ui);
        self.repaint();
        live.is_some()
    }

    /// Append streamed text to the last item if it has the same kind and is
    /// recent, otherwise start a new item.
    pub fn stream_feed(&self, kind: FeedKind, delta: &str) {
        let mut ui = self.ui.lock();
        match ui.feed.back_mut() {
            Some(last) if last.kind == kind && last.at.elapsed() < Duration::from_secs(30) => {
                last.text.push_str(delta);
            }
            _ => ui.feed.push_back(FeedItem {
                kind,
                text: delta.trim_start().to_string(),
                at: Instant::now(),
            }),
        }
        drop(ui);
        self.repaint();
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.repaint();
    }

    pub fn stop_requested(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// A computer-use task ended within `secs` seconds.
    pub fn task_ended_within(&self, secs: f32) -> bool {
        self.last_task_end.lock().is_some_and(|t| t.elapsed().as_secs_f32() < secs)
    }

    pub fn set_agent_pos(&self, x: i32, y: i32) {
        self.agent_x.store(x, Ordering::SeqCst);
        self.agent_y.store(y, Ordering::SeqCst);
    }

    pub fn agent_pos(&self) -> (i32, i32) {
        (
            self.agent_x.load(Ordering::SeqCst),
            self.agent_y.load(Ordering::SeqCst),
        )
    }

    pub fn notice(&self, text: impl Into<String>) {
        let text = text.into();
        log::warn!("{text}");
        let mut ui = self.ui.lock();
        if !ui.notices.contains(&text) {
            ui.notices.push(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str, age_ms: u64) -> Caption {
        Caption { text: text.into(), created: Instant::now() - Duration::from_millis(age_ms), ttl: Duration::from_secs(60), heard: false }
    }

    fn heard(text: &str, age_ms: u64) -> Caption {
        Caption { created: Instant::now() - Duration::from_millis(age_ms), ..Caption::heard(text).expect("words") }
    }

    fn feed(shared: &Shared) -> Vec<(FeedKind, String)> {
        shared.ui.lock().feed.iter().map(|i| (i.kind, i.text.clone())).collect()
    }

    #[test]
    fn a_reply_is_shown_while_it_is_said() {
        let shared = Shared::new(Config::default());
        shared.push_feed(FeedKind::User, "Login session'ında ne oldu?");
        // The words come in pieces. One line of the feed grows with them.
        shared.live_reply("Claude hatayı", true);
        shared.live_reply("Claude hatayı düzeltti.", false);
        shared.push_feed(FeedKind::System, "a note that came in between");
        shared.live_reply("Claude hatayı düzeltti. Onay bekliyor", false);
        assert_eq!(
            feed(&shared),
            vec![
                (FeedKind::User, "Login session'ında ne oldu?".to_string()),
                (FeedKind::Assistant, "Claude hatayı düzeltti. Onay bekliyor".to_string()),
                (FeedKind::System, "a note that came in between".to_string()),
            ]
        );
        assert_eq!(shared.ui.lock().live_reply.as_ref().and_then(|r| r.caption()).as_deref(), Some("Claude hatayı düzeltti. Onay bekliyor"));
        // The whole reply takes that line's place, and nothing is doubled.
        assert!(shared.end_live_reply(Some("Claude hatayı düzeltti. Onay bekliyor.")));
        assert_eq!(feed(&shared)[1], (FeedKind::Assistant, "Claude hatayı düzeltti. Onay bekliyor.".to_string()));
        assert_eq!(feed(&shared).len(), 3);
        assert!(shared.ui.lock().live_reply.is_none());
        // A reply of which nothing was shown is added whole.
        assert!(!shared.end_live_reply(Some("Gönderildi.")));
        assert_eq!(feed(&shared).last(), Some(&(FeedKind::Assistant, "Gönderildi.".to_string())));
    }

    #[test]
    fn a_reply_that_is_not_for_the_user_goes_away() {
        let shared = Shared::new(Config::default());
        shared.live_reply("Mesaja ekledim", true);
        // It turns out that the user was dictating: the line is taken back.
        assert!(shared.end_live_reply(None));
        assert!(feed(&shared).is_empty());
        // Nothing was shown, and nothing is to take back.
        assert!(!shared.end_live_reply(None));
        assert!(feed(&shared).is_empty());
    }

    #[test]
    fn a_reply_that_never_ended_is_left_as_it_is() {
        let shared = Shared::new(Config::default());
        shared.live_reply("Bakıyorum, bir", true);
        // No end came, as when the connection drops. The next reply begins
        // a line of its own and does not write over the old one.
        shared.live_reply("Slack'te açıldı.", true);
        assert_eq!(
            feed(&shared),
            vec![(FeedKind::Assistant, "Bakıyorum, bir".to_string()), (FeedKind::Assistant, "Slack'te açıldı.".to_string())]
        );
        // After some seconds without new words the overlay lets go of it.
        let mut ui = shared.ui.lock();
        let live = ui.live_reply.as_mut().expect("a reply is shown");
        live.updated = Instant::now() - LiveReply::FRESH - Duration::from_millis(1);
        assert_eq!(live.caption(), None);
    }

    #[test]
    fn the_end_of_a_long_reply_is_what_the_caption_shows() {
        assert_eq!(tail("  kısa   bir cevap ", 150), "kısa bir cevap");
        // The overlay draws no Markdown: the backticks around code go.
        assert_eq!(tail("Claude `refreshToken()` fonksiyonunu düzeltti.", 150), "Claude refreshToken() fonksiyonunu düzeltti.");
        assert_eq!(one_line("`src/auth/session.ts`\n dosyası"), "src/auth/session.ts dosyası");
        let long = "Claude testleri tekrar çalıştırdı ve hepsi geçti. Kod kapsamı yüzde seksen yedi. Değişiklikleri commit etmek için onayınızı bekliyor.";
        let shown = tail(long, 60);
        // The cut fell inside "seksen": the caption begins at the next word.
        assert_eq!(shown, "\u{2026}yedi. Değişiklikleri commit etmek için onayınızı bekliyor.");
        assert!(shown.chars().count() <= 60);
        // A reply of exactly the caption's length is shown whole.
        let exact = "a".repeat(75) + " " + &"b".repeat(74);
        assert_eq!(tail(&exact, 150), exact);
        assert_eq!(tail(&format!("c {exact}"), 150), format!("\u{2026}{}", "b".repeat(74)));
        // Cut by characters, not bytes: Turkish letters take two.
        assert_eq!(tail("ğüşiöç ğüşiöç ğüşiöç", 8), "\u{2026}ğüşiöç");
        assert!(tail("ğüşiöç ğüşiöç ğüşiöç", 8).chars().count() <= 8);
    }

    #[test]
    fn what_was_heard_is_quoted_and_kept_short() {
        let c = Caption::heard("  Rex uygulamasını aç.  ").expect("words");
        assert!(c.heard);
        assert_eq!(c.text, "Heard: \u{201c}Rex uygulamasını aç.\u{201d}");
        // Long enough to read, short enough not to linger.
        assert!(c.ttl >= Duration::from_secs(3) && c.ttl <= Duration::from_secs(7), "{:?}", c.ttl);
        let long = Caption::heard(&"çok uzun bir cümle ".repeat(20)).expect("words");
        assert!(long.text.chars().count() < 120, "{}", long.text);
        assert!(long.text.ends_with("\u{2026}\u{201d}"), "{}", long.text);
        // Nothing heard: nothing to show.
        assert!(Caption::heard("   ").is_none());
    }

    #[test]
    fn the_reply_is_shown_under_what_it_answers() {
        // Only a reply.
        let only = [said("Done.", 100)];
        let (h, r) = captions_to_show(&only);
        assert!(h.is_none());
        assert_eq!(r.map(|c| c.text.as_str()), Some("Done."));
        // Heard, then the reply to it: both.
        let both = [heard("dur", 900), said("Stopped.", 100)];
        let (h, r) = captions_to_show(&both);
        assert!(h.is_some_and(|c| c.text.contains("dur")));
        assert_eq!(r.map(|c| c.text.as_str()), Some("Stopped."));
        // A reply to the request before: not shown under the new one.
        let stale = [said("Done.", 2000), heard("Safari'yi aç", 100)];
        let (h, r) = captions_to_show(&stale);
        assert!(h.is_some_and(|c| c.text.contains("Safari")));
        assert!(r.is_none());
        // The newest of each.
        let many = [heard("bir", 3000), said("eski", 2500), heard("iki", 900), said("yeni", 100)];
        let (h, r) = captions_to_show(&many);
        assert!(h.is_some_and(|c| c.text.contains("iki")));
        assert_eq!(r.map(|c| c.text.as_str()), Some("yeni"));
        assert_eq!(captions_to_show(&[]).0.map(|c| c.text.clone()), None);
    }
}
