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
