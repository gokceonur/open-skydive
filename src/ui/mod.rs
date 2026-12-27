//! The Open Skydive window: a floating, always-on-top bar at the top of the
//! screen (see `orb.rs`) with a card below it for the live activity feed,
//! reviews, takeover and settings, plus the full-screen overlay. In compact
//! mode (`behavior.compact`, the default) the bar folds into a small cloud
//! with a status pill, and the feed is left to the chat window.

pub mod chat;
#[cfg(target_os = "linux")]
pub(crate) mod hypr_place;
pub mod icons;
pub mod ink;
#[cfg(target_os = "macos")]
mod macos;
pub mod markdown;
mod orb;
pub mod overlay;
mod place;
pub mod settings;
#[cfg(test)]
pub(crate) mod shots;
pub mod theme;

use crate::agent::AgentCmd;
use crate::capture::LiveFeed;
use crate::config::{parse_hex_color, to_hex_color, Config, MouseSpeed, SpeedTier};
use crate::shared::{FeedKind, Shared, Status};
use crate::usage::Usage;
use crate::voice::Voice;
use crossbeam_channel::Sender;
use egui::{
    pos2, vec2, Align, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin,
    Modifiers, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2, ViewportBuilder, ViewportCommand,
    ViewportId,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::{body, Palette};

/// Width of the card with the feed and the settings.
const BAR_W: f32 = 500.0;
/// Window title of the bar (borderless, so never shown); the macOS tweaks
/// find the window by it.
const BAR_TITLE: &str = "Open Skydive Bar";
/// Window title of the full-screen overlay; screen capture skips it (see
/// `crate::capture::linux`), the macOS tweaks find it by it.
pub(crate) const OVERLAY_TITLE: &str = "Open Skydive Overlay";
/// Space between the menu bar and what the app shows below it.
const TOP_GAP: f32 = 6.0;
/// Below this the bar or the cloud, with its pill, does not reach.
pub(crate) const PRESENCE_H: f32 = 92.0;
/// A run of this many thoughts/actions (or more) folds into "N steps" once
/// the conversation has moved past it.
const FOLD_STEPS: usize = 4;
const NEW_CHAT_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SIDEBAR_SHORTCUT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const SETTINGS_SHORTCUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);

fn shortcut_hint(ctx: &egui::Context, label: &str, shortcut: &KeyboardShortcut) -> String {
    format!("{label}  {}", ctx.format_shortcut(shortcut))
}

/// Starter prompts shown on an empty session.
const SUGGESTIONS: &[&str] = &[
    "What am I looking at?",
    "Show me where the settings are in this app",
    "Summarize this page",
    "Teach me a shortcut for what I'm doing",
];

pub fn run(
    shared: Arc<Shared>,
    agent: Sender<AgentCmd>,
    feed: Arc<LiveFeed>,
    usage: Arc<Usage>,
    open_chat: bool,
) -> eframe::Result {
    let screen = primary_screen_size();
    // Placed by its top centre; `App::place_window` refines it on the
    // first frame.
    let size = orb::initial_size();
    let anchor = default_anchor(screen);
    let pos = pos2(anchor.x - size.x / 2.0, anchor.y - orb::MARGIN);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title(BAR_TITLE)
            .with_app_id("open-skydive")
            .with_inner_size(size)
            .with_position(pos)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_has_shadow(false)
            .with_icon(Arc::new(ink::app_icon(256))),
        ..Default::default()
    };
    eframe::run_native(
        "Open Skydive",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, shared, agent, feed, usage, screen, open_chat)))),
    )
}

pub fn primary_screen_size() -> Vec2 {
    // xcap's monitor size is wrong on Hyprland; use the monitor input and
    // capture aim at, in logical points.
    #[cfg(target_os = "linux")]
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty())
        && let Some((w, h)) = crate::control::linux::target_size()
    {
        return vec2(w as f32, h as f32);
    }
    if let Ok(ms) = xcap::Monitor::all() {
        let m = ms
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or(ms.first());
        if let Some(m) = m
            && let (Ok(w), Ok(h)) = (m.width(), m.height()) {
                return vec2(w as f32, h as f32);
            }
    }
    vec2(1440.0, 900.0)
}

/// Height of the menu bar, which is taller beside a camera.
pub(crate) fn menu_bar() -> f32 {
    #[cfg(target_os = "macos")]
    if let Some(h) = macos::menu_bar_height() {
        return h;
    }
    if cfg!(target_os = "macos") { 33.0 } else { 8.0 }
}

/// Where the top centre of the bar or the cloud sits at first: under the
/// menu bar, in the middle.
fn default_anchor(screen: Vec2) -> Pos2 {
    pos2(screen.x / 2.0, menu_bar() + TOP_GAP)
}

/// Whether the user holds a mouse button, also over other windows.
fn button_down() -> bool {
    #[cfg(target_os = "macos")]
    return macos::button_down();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Where the bar settles when it is let go of at `at`: near the top in the
/// middle or in a corner of it, anywhere else where it is.
fn settled(at: Pos2, screen: Vec2, top: f32, width: f32) -> Pos2 {
    const PULL: f32 = 110.0;
    let in_corner = 12.0 + width / 2.0;
    if (at.y - top).abs() > PULL || !(0.0..=screen.x).contains(&at.x) {
        return at;
    }
    let near = [in_corner, screen.x / 2.0, screen.x - in_corner].into_iter().find(|x| (at.x - x).abs() < PULL);
    near.map_or(at, |x| pos2(x, top))
}

/// Where the window was last put, in screen points.
#[derive(Clone, Copy)]
struct Placed {
    rect: Rect,
    at: Instant,
}

pub struct App {
    shared: Arc<Shared>,
    agent: Sender<AgentCmd>,
    feed: Arc<LiveFeed>,
    usage: Arc<Usage>,
    voice: Voice,
    input: String,
    expanded: bool,
    settings_open: bool,
    focus_input: bool,
    screen: Vec2,
    /// Top centre of the visible content in screen points: the window grows
    /// down and out from here, and dragging moves it (for the session).
    anchor: Pos2,
    /// The user moved the window at this moment, and may still hold it.
    dragged: Option<Instant>,
    placed: Option<Placed>,
    /// The bar is open (rather than folded into the cloud).
    open: bool,
    presence: orb::Presence,
    glass: orb::Glass,
    /// The window has had focus since the menu opened; losing it (a click
    /// elsewhere) closes the menu.
    had_focus: bool,
    /// The right-click menu is showing.
    menu_open: bool,
    /// Smoothed microphone level for the cloud and the sound bars.
    level: f32,
    /// The line shown below the bar or the cloud (kept while fading out).
    caption: String,
    /// Height of the card below, measured on the last frame.
    compact_card_h: f32,
    /// Snapshot view `listening`: pretend the microphone is on.
    fake_listen: bool,
    last_warm: Option<Instant>,
    overlay: Arc<parking_lot::Mutex<overlay::OverlayState>>,
    started: Instant,
    /// `OPEN_SKYDIVE_SNAPSHOT=<dir>`: save PNGs of the bar and overlay after a
    /// moment, then quit (for docs and visual checks).
    snapshot: Option<std::path::PathBuf>,
    /// `OPEN_SKYDIVE_SNAPSHOT_POINTER=400,300`: the overlay takes this for
    /// the user's pointer, so its × can be looked at with nobody at the mouse.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pretended_pointer: Option<Pos2>,
    /// `OPEN_SKYDIVE_SNAPSHOT_FRAMES=60,200`: take `bar-<frame>.png` at
    /// these frames instead of one `bar.png` at frame 150.
    snapshot_frames: Option<Vec<u64>>,
    frames: u64,
    /// Mouse passthrough currently applied to the bar window.
    click_through: bool,
    /// Sent messages, oldest first, for Up/Down recall in the input.
    history: Vec<String>,
    history_idx: Option<usize>,
    /// When the current task started (for the elapsed timer).
    task_started: Option<Instant>,
    /// The chat window (its own OS window, drawn as a deferred viewport).
    chat: Arc<parking_lot::Mutex<chat::ChatWindow>>,
}

impl App {
    fn new(
        ctx: &egui::Context,
        shared: Arc<Shared>,
        agent: Sender<AgentCmd>,
        feed: Arc<LiveFeed>,
        usage: Arc<Usage>,
        screen: Vec2,
        open_chat: bool,
    ) -> Self {
        theme::install_fonts(ctx);
        theme::apply_visuals(ctx);
        *shared.egui_ctx.lock() = Some(ctx.clone());
        shared.ui.lock().usage_hours_this_week = usage.hours_this_week();
        let voice = Voice::new(shared.clone(), agent.clone());
        // `OPEN_SKYDIVE_SNAPSHOT_VIEW`: settings | bar | menu | listening |
        // paused | paused-voice.
        let view = std::env::var("OPEN_SKYDIVE_SNAPSHOT_VIEW").unwrap_or_default();
        if view.starts_with("paused") {
            shared.running.store(true, Ordering::SeqCst);
            shared.voice_paused.store(view == "paused-voice", Ordering::SeqCst);
            shared.push_feed(FeedKind::User, "Book a table for two at a quiet place near the office on Friday at 7");
            shared.set_status(Status::Paused);
        }
        let overlay = Arc::new(parking_lot::Mutex::new(overlay::OverlayState::new(feed.clone())));
        let chat = Arc::new(parking_lot::Mutex::new(chat::ChatWindow::new(
            shared.clone(),
            agent.clone(),
            feed.clone(),
            open_chat,
        )));
        Self {
            shared,
            agent,
            feed,
            usage,
            voice,
            input: String::new(),
            // The "bar" snapshot view opens like a click on the cloud: just the bar.
            expanded: view != "bar",
            settings_open: view == "settings",
            focus_input: true,
            screen,
            anchor: default_anchor(screen),
            dragged: None,
            placed: None,
            open: !matches!(view.as_str(), "menu" | "listening" | "paused" | "paused-voice" | "cloud"),
            presence: orb::Presence::default(),
            glass: orb::Glass::default(),
            had_focus: false,
            menu_open: view == "menu",
            level: 0.0,
            caption: String::new(),
            compact_card_h: 0.0,
            fake_listen: view == "listening",
            last_warm: None,
            overlay,
            started: Instant::now(),
            snapshot: std::env::var_os("OPEN_SKYDIVE_SNAPSHOT").map(std::path::PathBuf::from),
            pretended_pointer: std::env::var("OPEN_SKYDIVE_SNAPSHOT_POINTER").ok().and_then(|s| {
                let (x, y) = s.split_once(',')?;
                Some(pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
            }),
            snapshot_frames: std::env::var("OPEN_SKYDIVE_SNAPSHOT_FRAMES")
                .ok()
                .map(|s| s.split(',').filter_map(|f| f.trim().parse().ok()).collect()),
            frames: 0,
            click_through: false,
            history: Vec::new(),
            history_idx: None,
            task_started: None,
            chat,
        }
    }

    fn is_compact(&self) -> bool {
        self.shared.config.read().behavior.compact
    }

    /// Compact mode: open the bar with the input focused (just the bar:
    /// the conversation lives in the chat window; reviews and notices
    /// still show above it).
    fn open_bar(&mut self) {
        self.open = true;
        self.presence.hidden = false;
        self.expanded = false;
        self.menu_open = false;
        self.had_focus = false;
        self.focus_input = true;
        let ctx = self.shared.egui_ctx.lock().clone();
        if let Some(ctx) = ctx {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
    }

    /// Compact mode: nothing is shown until the shortcut, or until there is
    /// something to say.
    fn hide_bar(&mut self) {
        self.collapse();
        self.presence.hidden = true;
    }

    /// Keys of the bar while it has the keyboard: Cmd+D talks or types,
    /// Return in an empty field goes on after a pause.
    fn bar_keys(&mut self, ctx: &egui::Context) {
        let paused = matches!(self.shared.status(), Status::Paused);
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::D)) {
            if paused {
                self.send(AgentCmd::Resume);
            }
            if !(paused && self.voice.is_listening()) {
                self.shared.voice_to_chat.store(false, Ordering::SeqCst);
                self.voice.toggle();
                if self.voice.is_listening() {
                    self.warm_feed();
                } else {
                    self.open_bar();
                }
            }
        } else if paused && self.input.trim().is_empty() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            self.send(AgentCmd::Resume);
        }
    }

    /// Compact mode: back to just the cloud.
    fn collapse(&mut self) {
        self.open = false;
        self.menu_open = false;
        self.settings_open = false;
        self.had_focus = false;
    }

    fn open_chat(&mut self) {
        if self.is_compact() {
            self.collapse();
        }
        let mut c = self.chat.lock();
        c.open = true;
        c.focus_input();
        drop(c);
        let ctx = self.shared.egui_ctx.lock().clone();
        if let Some(ctx) = ctx {
            ctx.send_viewport_cmd_to(chat::viewport_id(), ViewportCommand::Focus);
        }
    }

    fn show_chat(&mut self, ctx: &egui::Context) {
        if !self.chat.lock().open {
            return;
        }
        let state = self.chat.clone();
        ctx.show_viewport_deferred(chat::viewport_id(), chat::ChatWindow::builder(self.screen), move |ui, _class| {
            state.lock().ui(ui);
        });
    }

    fn send(&self, cmd: AgentCmd) {
        #[cfg(target_os = "linux")]
        if matches!(cmd, AgentCmd::ApproveReview | AgentCmd::CancelReview) {
            // The bar took keyboard focus when the user clicked it (Hyprland
            // focuses the window under the mouse); hand it back first and send
            // the command only once focus is back, so the agent's first keys
            // reach the app it is working in instead of our bar.
            let agent = self.agent.clone();
            hypr_place::give_focus_back(move || {
                let _ = agent.send(cmd);
            });
            return;
        }
        let _ = self.agent.send(cmd);
    }

    fn submit(&mut self) {
        let text = self.input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.input.clear();
        self.history_idx = None;
        if self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        self.expanded = true;
        self.settings_open = false;
        // "stop", "wait", "go ahead"… act instantly while working.
        if crate::intent::handle(&self.shared, &self.agent, &text) {
            return;
        }
        self.feed.warm(Duration::from_secs(15));
        self.send(AgentCmd::Message(text));
    }

    fn stop(&self) {
        self.shared.request_stop();
        self.send(AgentCmd::Stop);
    }

    fn warm_feed(&mut self) {
        if self.last_warm.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.feed.warm(Duration::from_secs(20));
            self.last_warm = Some(Instant::now());
        }
    }

    fn time(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        overlay::prune(&self.shared);
        if let Some(m) = ctx.input(|i| i.viewport().monitor_size)
            && m.x > 100.0 {
                self.screen = m;
            }

        if let Some(why) = crate::speech::take_notice() {
            self.shared.push_feed(FeedKind::Error, why);
        }

        let compact = self.is_compact();
        if !compact {
            self.open = true;
            self.menu_open = false;
        }

        // Hotkey: bring the bar forward and focus the input.
        let fired = std::mem::take(&mut self.shared.ui.lock().hotkey_fired);
        let in_front = ctx.input(|i| i.viewport().focused) == Some(true);
        if fired && compact && self.open && in_front && self.input.is_empty() && !self.menu_open && !self.settings_open && !self.voice.is_listening() {
            // Pressed again it puts the bar away.
            self.hide_bar();
        } else if fired {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            self.focus_input = true;
            if compact {
                self.open_bar();
            }
        }

        let running = self.shared.running.load(Ordering::SeqCst);
        match (running, self.task_started) {
            (true, None) => self.task_started = Some(Instant::now()),
            (false, Some(_)) => self.task_started = None,
            _ => {}
        }
        // Esc with nothing running tucks the card away (Esc Esc while
        // running is the global stop, handled by the watcher). In compact
        // mode it closes the menu, or folds the bar into the cloud.
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if compact {
            if esc && self.menu_open {
                self.menu_open = false;
            } else if esc && self.open && self.input.is_empty() {
                self.collapse();
            }
            // A click elsewhere (focus lost) closes the menu (not in
            // snapshot runs, which must not depend on focus). The bar stays.
            if self.menu_open && self.snapshot.is_none() {
                match ctx.input(|i| i.viewport().focused) {
                    Some(true) => self.had_focus = true,
                    Some(false) if self.had_focus => self.menu_open = false,
                    _ => {}
                }
            }
        } else if !running && self.input.is_empty() && esc {
            self.expanded = false;
            self.settings_open = false;
        }

        if compact {
            self.bar_keys(&ctx);
        }

        // The chat window borrows the bar's microphone.
        let toggle = std::mem::take(&mut self.shared.ui.lock().mic_toggle);
        if toggle {
            self.voice.toggle();
            if self.voice.is_listening() && !self.shared.voice_to_chat.load(Ordering::SeqCst) {
                self.warm_feed();
            }
        }
        let mic_off = std::mem::take(&mut self.shared.ui.lock().mic_off);
        if mic_off && self.voice.is_listening() {
            self.voice.stop();
        }
        self.shared.ui.lock().listening = self.voice.is_listening();

        let pal = Palette::for_mode(ui.visuals().dark_mode);
        #[cfg(target_os = "macos")]
        {
            // A snapshot shows only what the app paints itself.
            self.glass.real = self.snapshot.is_none() && macos::has_glass();
        }
        let size = self.presence(ui, &pal);
        #[cfg(target_os = "macos")]
        macos::lay_glass(BAR_TITLE, &self.glass.panes);
        self.place_window(&ctx, size);
        self.show_overlay(&ctx);
        self.show_chat(&ctx);

        // The bar/orb is left out of the model's screen capture: when the
        // agent clicks where it is, let the click through to the app below.
        let bar_rect = ctx.input(|i| i.viewport().outer_rect);
        let through = {
            let mut u = self.shared.ui.lock();
            u.bar_rect = bar_rect;
            let on = u.bar_click_through_until.is_some_and(|t| Instant::now() < t);
            if !on {
                u.bar_click_through_until = None;
            }
            on
        };
        if through != self.click_through {
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(through));
            self.click_through = through;
            self.shared.ui.lock().bar_click_through = through;
        }
        if through {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // The agent is about to click where the chat window is.
        let lower = std::mem::take(&mut self.shared.ui.lock().lower_chat);
        #[cfg(target_os = "macos")]
        if lower {
            macos::send_to_back(chat::TITLE);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = lower;

        self.frames += 1;
        // `OPEN_SKYDIVE_SNAPSHOT_LOOK=light` or `dark`: only this app, so
        // both can be looked at without changing the system's setting.
        #[cfg(target_os = "macos")]
        if self.frames == 1
            && let Ok(look) = std::env::var("OPEN_SKYDIVE_SNAPSHOT_LOOK")
        {
            macos::set_appearance(look == "dark");
        }
        #[cfg(target_os = "macos")]
        if self.frames % 30 == 2 {
            macos::pin_windows(BAR_TITLE, OVERLAY_TITLE);
        }
        if let Some(dir) = self.snapshot.clone() {
            let shots = self.snapshot_frames.clone().unwrap_or_else(|| vec![150]);
            if shots.contains(&self.frames) {
                let name = match self.snapshot_frames {
                    Some(_) => format!("bar-{}.png", self.frames),
                    None => "bar.png".to_string(),
                };
                let path = dir.join(name);
                ctx.request_screenshot(move |img| save_png(&img, &path));
                // A frame sequence (for an animation) also takes the overlay
                // each time, and records where every window sits on screen so
                // the frames can be composited.
                if self.snapshot_frames.is_some() {
                    let path = dir.join(format!("overlay-{}.png", self.frames));
                    ctx.send_viewport_cmd_to(
                        ViewportId::from_hash_of("open-skydive-overlay"),
                        ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                            save_png(&img, &path)
                        })),
                    );
                    let rect = |r: Option<egui::Rect>| r.map(|r| [r.min.x, r.min.y, r.width(), r.height()]);
                    let line = serde_json::json!({
                        "frame": self.frames,
                        "t": self.started.elapsed().as_secs_f32(),
                        "pixels_per_point": ctx.pixels_per_point(),
                        "bar": rect(ctx.input(|i| i.viewport().inner_rect)),
                        "overlay": rect(ctx.input_for(ViewportId::from_hash_of("open-skydive-overlay"), |i| i.viewport().inner_rect)),
                    });
                    let log = dir.join("frames.jsonl");
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&log) {
                        let _ = std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes());
                    }
                }
            }
            if shots.first() == Some(&self.frames) {
                let path = dir.join("overlay.png");
                ctx.send_viewport_cmd_to(
                    ViewportId::from_hash_of("open-skydive-overlay"),
                    ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                        save_png(&img, &path)
                    })),
                );
                if self.chat.lock().open {
                    let path = dir.join("chat.png");
                    ctx.send_viewport_cmd_to(
                        chat::viewport_id(),
                        ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                            save_png(&img, &path)
                        })),
                    );
                }
            }
            if self.frames == shots.iter().max().copied().unwrap_or(150) + 90 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }

        let busy = overlay::is_animating(&self.shared)
            || self.voice.is_listening()
            || self.fake_listen
            || self.shared.status().is_active();
        ctx.request_repaint_after(if busy {
            Duration::from_millis(16)
        } else if !self.open {
            // The cloud breathes.
            Duration::from_millis(40)
        } else if running {
            // Keep the elapsed timer ticking.
            Duration::from_millis(250)
        } else {
            Duration::from_millis(500)
        });
    }
}

// ----------------------------------------------------------------------
// Window management
// ----------------------------------------------------------------------

impl App {
    /// Size the window to `content` plus a margin on every side, with the
    /// content's top centre on the anchor (kept on screen). A window the
    /// user dragged somewhere else moves the anchor there.
    fn place_window(&mut self, ctx: &egui::Context, content: Vec2) {
        let margin = orb::MARGIN;
        let size = (content + Vec2::splat(2.0 * margin)).ceil();
        let outer = ctx.input(|i| i.viewport().outer_rect);
        if let (Some(outer), Some(pl)) = (outer, self.placed)
            && pl.at.elapsed() > Duration::from_millis(400)
            && (outer.min - pl.rect.min).length() > 3.0
        {
            self.anchor = pos2(outer.center().x, outer.min.y + margin);
            self.placed = Some(Placed { rect: outer, ..pl });
            self.dragged = Some(Instant::now());
        }
        // Let go of near the menu bar it settles in the middle or a corner.
        if self.dragged.is_some_and(|t| t.elapsed() > Duration::from_millis(250)) && !button_down() {
            self.dragged = None;
            self.anchor = settled(self.anchor, self.screen, default_anchor(self.screen).y, orb::bar_width());
        }
        let a = self.anchor;
        let mut min = pos2(a.x - size.x / 2.0, a.y - margin);
        // Clamp to the screen, unless the anchor is on another display.
        let scr = self.screen;
        if (0.0..=scr.x).contains(&a.x) {
            // The margin is only air: it may hang over the edge.
            min.x = min.x.clamp(-margin, (scr.x - size.x + margin).max(-margin));
        }
        if (0.0..=scr.y).contains(&a.y) {
            min.y = min.y.clamp(0.0, (scr.y - size.y + margin).max(0.0));
        }
        let want = Rect::from_min_size(min.round(), size);
        let same = |r: Rect| (r.min - want.min).length() < 0.5 && (r.size() - want.size()).length() < 0.5;
        if self.placed.is_some_and(|p| same(p.rect)) {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(want.min));
        #[cfg(target_os = "linux")]
        {
            // Wayland ignores OuterPosition; Hyprland moves the window by IPC instead.
            if self.placed.is_none_or(|p| (p.rect.min - want.min).length() > 0.5) {
                hypr_place::move_bar(want.min.x, want.min.y);
            }
        }
        if cfg!(target_os = "linux") {
            // winit on Wayland pins a non-resizable window's min and max size to
            // its first size and the compositor holds the window to them, so move
            // both with every resize (keeping min = max also keeps the window floating on Hyprland).
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(want.size()));
            ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(want.size()));
        }
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(want.size()));
        self.placed = Some(Placed { rect: want, at: Instant::now() });
        ctx.request_repaint();
    }

    fn show_overlay(&mut self, ctx: &egui::Context) {
        let screen = self.screen;
        let builder = ViewportBuilder::default()
            .with_title(OVERLAY_TITLE)
            .with_position(pos2(0.0, 0.0))
            .with_inner_size(screen)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_has_shadow(false)
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(false);
        let shared = self.shared.clone();
        let state = self.overlay.clone();
        #[cfg(target_os = "macos")]
        let pretended = self.pretended_pointer;
        // Deferred: the overlay repaints on its own schedule, independent
        // of the bar, and only animates while something is on screen.
        ctx.show_viewport_deferred(
            ViewportId::from_hash_of("open-skydive-overlay"),
            builder,
            move |ui, _class| {
                let origin = ui
                    .ctx()
                    .input(|i| i.viewport().outer_rect)
                    .map(|r| r.min)
                    .unwrap_or(Pos2::ZERO);
                let rect = ui.max_rect();
                let painter = ui.painter_at(rect.expand(4000.0));
                let mut state = state.lock();
                #[cfg(target_os = "macos")]
                {
                    let pressed = ui.input(|i| i.pointer.primary_pressed());
                    state.pointer = pretended.or_else(macos::pointer).map(|at| overlay::Pointer { at, pressed });
                }
                overlay::paint(&painter, origin, screen, &shared, &mut state);
                #[cfg(target_os = "macos")]
                {
                    macos::cover_pointer(state.cursor_target());
                    macos::take_clicks(OVERLAY_TITLE, state.takes_click);
                }
                ui.ctx().request_repaint_after(if overlay::is_animating(&shared) || state.is_moving() {
                    Duration::from_millis(16)
                } else {
                    Duration::from_millis(250)
                });
            },
        );
    }
}

// ----------------------------------------------------------------------
// The bar
// ----------------------------------------------------------------------

impl App {
    /// The text field of the bar. Returns its response.
    fn input_field(&mut self, ui: &mut Ui, pal: &Palette, width: f32, hint: &str, ink: Color32, faint: Color32) -> Response {
        // The theme gives a hint its own colour: this one is painted here.
        if self.input.is_empty() {
            let at = ui.max_rect().left_center();
            ui.painter().text(at, egui::Align2::LEFT_CENTER, hint, theme::medium(13.0), faint);
        }
        let edit = egui::TextEdit::singleline(&mut self.input)
            .text_color(ink)
            .frame(Frame::NONE)
            .margin(Margin::ZERO)
            .min_size(Vec2::ZERO)
            .desired_width(width)
            .font(theme::medium(13.0));
        ui.visuals_mut().text_cursor.stroke = Stroke::new(1.5, pal.accent);
        let r = ui.add(edit);
        if self.focus_input {
            r.request_focus();
            self.focus_input = false;
        }
        if r.changed() {
            self.history_idx = None;
        }
        if r.has_focus() && !self.input.is_empty() {
            self.warm_feed();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.submit();
            r.request_focus();
        }
        // Up/Down recall earlier messages (only from an empty field, or
        // while already browsing, so normal editing is never hijacked).
        if r.has_focus() && !self.history.is_empty() {
            let (up, down) = ui.input(|i| (i.key_pressed(Key::ArrowUp), i.key_pressed(Key::ArrowDown)));
            let browsing = self.history_idx.is_some();
            let next = if up && (self.input.is_empty() || browsing) {
                Some(Some(self.history_idx.map_or(self.history.len() - 1, |i| i.saturating_sub(1))))
            } else if down && browsing {
                let i = self.history_idx.unwrap_or(0) + 1;
                Some((i < self.history.len()).then_some(i))
            } else {
                None
            };
            if let Some(idx) = next {
                self.history_idx = idx;
                self.input = idx.map(|i| self.history[i].clone()).unwrap_or_default();
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                    let end = egui::text::CCursor::new(self.input.chars().count());
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                    st.store(ui.ctx(), r.id);
                }
            }
        }
        r
    }
}

// ----------------------------------------------------------------------
// The card below the bar
// ----------------------------------------------------------------------

impl App {
    /// Starting points for a fresh session with nothing typed.
    fn suggests(&self) -> bool {
        self.expanded
            && !self.is_compact()
            && !self.chat.lock().open
            && self.shared.ui.lock().feed.is_empty()
            && self.shared.status() == Status::Idle
            && self.input.is_empty()
            && !self.voice.is_listening()
    }

    /// The conversation. The chat window shows it when it is open.
    fn shows_feed(&self) -> bool {
        self.expanded && !self.is_compact() && !self.chat.lock().open && !self.shared.ui.lock().feed.is_empty()
    }

    /// Whether the wide card has something to show.
    fn has_card(&self) -> bool {
        self.settings_open
            || matches!(self.shared.status(), Status::Review(_) | Status::Paused)
            || !self.shared.ui.lock().notices.is_empty()
            || self.suggests()
            || self.shows_feed()
    }

    fn card(&mut self, ui: &mut Ui, pal: &Palette) {
        let status = self.shared.status();
        let notices = self.shared.ui.lock().notices.clone();
        let (suggest, feed) = (self.suggests(), self.shows_feed());
        ui.scope(|ui| {
            Frame::NONE
                .fill(pal.surface)
                .stroke(Stroke::new(1.0, pal.surface_stroke))
                .corner_radius(CornerRadius::same(22))
                .shadow(pal.shadow())
                .inner_margin(Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(BAR_W - 32.0);
                    self.card_header(ui, pal, &status);
                    for n in &notices {
                        if notice(ui, pal, n) {
                            self.shared.ui.lock().notices.retain(|x| x != n);
                        }
                    }
                    match &status {
                        Status::Review(r) => self.review_banner(ui, pal, r),
                        Status::Paused => self.paused_banner(ui, pal),
                        _ => {}
                    }
                    if self.settings_open {
                        self.settings(ui, pal);
                    } else if feed {
                        self.activity(ui, pal);
                    } else if suggest {
                        self.suggestions(ui, pal);
                    }
                });
        });
    }

    fn suggestions(&mut self, ui: &mut Ui, pal: &Palette) {
        let hotkey = pretty_hotkey(&self.shared.config.read().behavior.hotkey);
        ui.label(
            RichText::new(format!(
                "I can see your screen and use the mouse and keyboard. Move the mouse any time to take over. {hotkey} brings me back."
            ))
            .size(13.0)
            .color(pal.muted),
        );
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for s in SUGGESTIONS {
                if pill(ui, pal, s, false).clicked() {
                    self.input = s.to_string();
                    self.focus_input = true;
                }
            }
        });
    }

    fn card_header(&mut self, ui: &mut Ui, pal: &Palette, status: &Status) {
        ui.horizontal(|ui| {
            let title = if self.settings_open { "Settings" } else { "Open Skydive" };
            let r = ui.add(
                egui::Label::new(RichText::new(title).strong().size(13.5).color(pal.text))
                    .selectable(false)
                    .sense(Sense::click_and_drag()),
            );
            if r.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            let tier = self.shared.config.read().behavior.speed;
            if tier == SpeedTier::Fastest {
                chip(ui, pal, "Fastest");
            }
            let t = self.time();
            let (state, dot) = match status {
                Status::Idle => ("", pal.faint),
                Status::Listening => ("Listening", pal.accent),
                Status::Thinking => ("Thinking", pal.accent.gamma_multiply(0.55 + 0.45 * (t * 4.0).sin().abs())),
                Status::Acting(_) => ("Working", pal.accent),
                Status::Review(_) => ("Needs review", pal.warn),
                Status::Paused => ("Paused", pal.warn),
            };
            if !state.is_empty() {
                let (d, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
                ui.painter().circle_filled(d.center(), 3.5, dot);
                let mut s = state.to_string();
                if let Some(t0) = self.task_started {
                    s.push_str(" · ");
                    s.push_str(&fmt_elapsed(t0.elapsed()));
                }
                ui.label(RichText::new(s).size(12.5).color(pal.muted));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = round_button(ui, 26.0, Color32::TRANSPARENT, pal.hover, |p, c| {
                    icons::chevron(p, c, 16.0, pal.muted, false)
                })
                .on_hover_text("Hide  (Esc)");
                if r.clicked() {
                    self.expanded = false;
                    self.settings_open = false;
                    self.shared.ui.lock().notices.clear();
                    if self.is_compact() {
                        self.collapse();
                    }
                }
                if !self.settings_open {
                    let r = round_button(ui, 26.0, Color32::TRANSPARENT, pal.hover, |p, c| {
                        icons::plus(p, c, 16.0, pal.muted)
                    })
                    .on_hover_text("New session");
                    if r.clicked() {
                        if self.shared.running.load(Ordering::SeqCst) {
                            self.stop();
                        }
                        self.send(AgentCmd::NewSession);
                    }
                }
            });
        });
        ui.add_space(2.0);
    }

    fn review_banner(&mut self, ui: &mut Ui, pal: &Palette, r: &crate::shared::Review) {
        Frame::NONE
            .fill(pal.warn_soft)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Review before Open Skydive continues").strong().size(13.5));
                ui.add(egui::Label::new(RichText::new(&r.reason).size(13.0).color(pal.text)).wrap());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} · Esc Esc to stop", r.hint()))
                            .size(12.0)
                            .color(pal.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, pal, r.go(), true).clicked() {
                            self.send(AgentCmd::ApproveReview);
                        }
                        if pill(ui, pal, "Cancel", false).clicked() {
                            self.send(AgentCmd::CancelReview);
                        }
                    });
                });
                let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                ui.painter().rect_filled(bar, 2.0, pal.warn.gamma_multiply(0.25));
                let mut done = bar;
                done.set_width(bar.width() * (1.0 - r.progress()));
                ui.painter().rect_filled(done, 2.0, pal.warn);
            });
    }

    fn paused_banner(&mut self, ui: &mut Ui, pal: &Palette) {
        let info = PauseInfo::read(&self.shared);
        let hint = if info.by_voice {
            "You asked to wait. Say \u{201c}continue\u{201d}, type to change the task, or resume."
        } else {
            "You moved the mouse. Type to change the task, or resume."
        };
        Frame::NONE
            .fill(pal.accent_soft)
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    pause_badge(ui, pal);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Paused").strong().size(13.5));
                        ui.label(RichText::new(hint).size(12.5).color(pal.muted));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill(ui, pal, "Resume", true).clicked() {
                            self.send(AgentCmd::Resume);
                        }
                        if pill(ui, pal, "Stop", false).clicked() {
                            self.stop();
                        }
                    });
                });
            });
    }

    fn activity(&mut self, ui: &mut Ui, pal: &Palette) {
        let items: Vec<crate::shared::FeedItem> = {
            let u = self.shared.ui.lock();
            u.feed.iter().rev().take(80).rev().cloned().collect()
        };
        let running = self.shared.running.load(Ordering::SeqCst);
        let kinds: Vec<FeedKind> = items.iter().map(|i| i.kind).collect();
        let groups = group_feed(&kinds);
        let last_user = items
            .iter()
            .rev()
            .find(|i| i.kind == FeedKind::User)
            .map(|i| i.text.clone());
        let mut retry: Option<String> = None;
        let t = self.time();
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .stick_to_bottom(true)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let n = groups.len();
                for (gi, g) in groups.iter().enumerate() {
                    let is_last = gi + 1 == n;
                    let slice = &items[g.clone()];
                    if is_steps(slice[0].kind) {
                        let live = is_last && running;
                        let foldable = !is_last && slice.len() >= FOLD_STEPS;
                        steps(ui, pal, slice, live, foldable, t);
                    } else {
                        let it = &slice[0];
                        let can_retry =
                            is_last && !running && it.kind == FeedKind::Error && last_user.is_some();
                        if feed_item(ui, pal, it, can_retry) {
                            retry = last_user.clone();
                        }
                    }
                }
            });
        if let Some(text) = retry {
            self.feed.warm(Duration::from_secs(15));
            self.send(AgentCmd::Message(text));
        }
    }

    fn settings(&mut self, ui: &mut Ui, pal: &Palette) {
        let mut cfg: Config = self.shared.config.read().clone();
        let before = format!("{cfg:?}");
        let label_w = 120.0;
        let row = |ui: &mut Ui, label: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(label_w, 24.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_size(vec2(label_w, 24.0));
                    ui.label(RichText::new(label).size(13.0).color(pal.muted));
                });
                add(ui);
            });
        };

        section(ui, pal, "Behavior");
        row(ui, "Mouse speed", &mut |ui| {
            let opts: Vec<(MouseSpeed, &str, &str)> = MouseSpeed::ALL.iter().map(|s| (*s, s.label(), "")).collect();
            segmented(ui, pal, &mut cfg.behavior.mouse_speed, &opts);
        });
        row(ui, "Speed", &mut |ui| {
            segmented(
                ui,
                pal,
                &mut cfg.behavior.speed,
                &[
                    (SpeedTier::Default, "Default", "Full-detail frames and the main model"),
                    (
                        SpeedTier::Fastest,
                        "Fastest",
                        "Smaller frames, one frame per turn, quicker settling, and the [fastest_model] if set",
                    ),
                ],
            );
        });
        row(ui, "Review pause", &mut |ui| {
            ui.add(egui::Slider::new(&mut cfg.behavior.review_seconds, 0.0..=10.0).suffix(" s"))
                .on_hover_text("How long to wait before a sensitive action (sending, deleting, paying). 0 turns it off.");
        });

        section(ui, pal, "Voice");
        row(ui, "", &mut |ui| {
            ui.checkbox(&mut cfg.voice.early_start, "Start while I'm still talking");
            ui.checkbox(&mut cfg.voice.speak_replies, "Read replies aloud");
        });

        section(ui, pal, "Overlay");
        row(ui, "Colors", &mut |ui| {
            for (name, field) in [
                ("Background", &mut cfg.overlay.background),
                ("Text", &mut cfg.overlay.text),
                ("Accent", &mut cfg.overlay.accent),
            ] {
                let c = parse_hex_color(field).unwrap_or([0, 0, 0, 255]);
                let mut col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
                if egui::color_picker::color_edit_button_srgba(ui, &mut col, egui::color_picker::Alpha::OnlyBlend)
                    .changed()
                {
                    *field = to_hex_color(col.to_srgba_unmultiplied());
                }
                ui.label(RichText::new(name).size(12.5).color(pal.muted));
                ui.add_space(4.0);
            }
        });

        section(ui, pal, "Model & usage");
        let m = cfg.active_model().clone();
        let eyes = cfg.eyes.as_ref().filter(|_| !m.vision).map(|e| e.name.clone());
        row(ui, "Model", &mut |ui| {
            let mut s = format!("{} · {}", m.name, host_of(&m.base_url));
            if let Some(e) = &eyes {
                s.push_str(&format!(" · eyes: {e}"));
            }
            ui.add(egui::Label::new(RichText::new(s).size(12.5).color(pal.text)).truncate());
        });
        let hours = self.usage.hours_this_week();
        let limit = cfg.usage.weekly_limit_hours;
        row(ui, "This week", &mut |ui| {
            if limit > 0.0 {
                let frac = (hours / limit).clamp(0.0, 1.0);
                let (bar, _) = ui.allocate_exact_size(vec2(120.0, 6.0), Sense::hover());
                ui.painter().rect_filled(bar, 3.0, pal.raised);
                let mut done = bar;
                done.set_width(bar.width() * frac);
                ui.painter().rect_filled(done, 3.0, if frac > 0.9 { pal.warn } else { pal.accent });
                ui.label(RichText::new(format!("{hours:.1} of {limit:.0} h")).size(12.5));
            } else {
                ui.label(RichText::new(format!("{hours:.1} h active")).size(12.5));
            }
        });
        let hotkey = pretty_hotkey(&cfg.behavior.hotkey);
        row(ui, "Shortcuts", &mut |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (k, what) in [(hotkey.as_str(), "open / stop"), ("Esc Esc", "stop"), ("↑", "last message")] {
                    keycap(ui, pal, k);
                    ui.label(RichText::new(what).size(12.0).color(pal.muted));
                    ui.add_space(6.0);
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(label_w + 8.0);
            if pill(ui, pal, "Edit config file", false).clicked() {
                open_path(&Config::path());
            }
            if pill(ui, pal, "Transcripts", false).clicked() {
                open_path(&Config::data_dir().join("transcripts"));
            }
        });

        if format!("{cfg:?}") != before {
            if let Err(e) = cfg.save() {
                log::warn!("saving config: {e:#}");
            }
            *self.shared.config.write() = cfg;
        }
    }
}

// ----------------------------------------------------------------------
// Small widgets
// ----------------------------------------------------------------------

fn round_button(
    ui: &mut Ui,
    size: f32,
    fill: Color32,
    hover_fill: Color32,
    paint: impl FnOnce(&Painter, Pos2),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let p = ui.painter();
    let f = if resp.hovered() && hover_fill != fill {
        if fill == Color32::TRANSPARENT {
            hover_fill
        } else {
            fill.gamma_multiply(0.85)
        }
    } else {
        fill
    };
    if f != Color32::TRANSPARENT {
        p.circle_filled(rect.center(), size / 2.0, f);
    }
    paint(p, rect.center());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Why the agent is paused and the request it was working on, for the
/// paused cards in the orb, the bar and the chat window.
pub(crate) struct PauseInfo {
    /// A spoken or typed "wait", not the mouse.
    pub by_voice: bool,
    /// The user's latest request, on one line.
    pub task: Option<String>,
}

impl PauseInfo {
    /// Locks `shared.ui`: don't call it while holding that lock.
    pub fn read(shared: &Shared) -> Self {
        let by_voice = shared.voice_paused.load(Ordering::SeqCst);
        let task = shared
            .ui
            .lock()
            .feed
            .iter()
            .rev()
            .find(|f| f.kind == FeedKind::User)
            .map(|f| f.text.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty());
        Self { by_voice, task }
    }

    /// The reason, for a "Paused · …" line.
    pub fn why(&self) -> &'static str {
        if self.by_voice {
            "you asked to wait"
        } else {
            "you moved the mouse"
        }
    }
}

/// A round tinted badge with the pause icon, before a "Paused" title.
fn pause_badge(ui: &mut Ui, pal: &Palette) {
    let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 11.0, pal.warn_soft);
    icons::pause(ui.painter(), r.center(), 18.0, pal.warn);
}

fn pill(ui: &mut Ui, pal: &Palette, text: &str, primary: bool) -> Response {
    let (fill, color) = if primary {
        (pal.primary, pal.on_primary)
    } else {
        (pal.raised, pal.text)
    };
    let b = egui::Button::new(RichText::new(text).size(13.0).color(color))
        .fill(fill)
        .corner_radius(CornerRadius::same(16))
        .stroke(if primary { Stroke::NONE } else { Stroke::new(1.0, pal.surface_stroke) });
    ui.add(b).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn chip(ui: &mut Ui, pal: &Palette, text: &str) {
    Frame::NONE
        .fill(pal.accent_soft)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).color(pal.accent_text));
        });
}

/// A dismissible warning (missing permission etc.). Returns true when closed.
fn notice(ui: &mut Ui, pal: &Palette, text: &str) -> bool {
    let mut closed = false;
    Frame::NONE
        .fill(pal.warn_soft)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                closed = round_button(ui, 20.0, Color32::TRANSPARENT, pal.hover, |p, c| {
                    icons::close(p, c, 16.0, pal.muted)
                })
                .on_hover_text("Dismiss")
                .clicked();
                ui.with_layout(Layout::left_to_right(Align::TOP), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.text)).wrap());
                });
            });
        });
    closed
}

/// A segmented control: one rounded track, the chosen option raised.
/// Returns true when the value changed.
fn segmented<T: PartialEq + Copy>(ui: &mut Ui, pal: &Palette, value: &mut T, options: &[(T, &str, &str)]) -> bool {
    let mut changed = false;
    Frame::NONE
        .fill(pal.raised)
        .stroke(Stroke::new(1.0, pal.surface_stroke))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (v, label, tip) in options {
                let selected = *value == *v;
                let galley = ui.painter().layout_no_wrap(label.to_string(), body(12.5), pal.text);
                let size = vec2(galley.size().x + 20.0, 24.0);
                let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
                let p = ui.painter();
                if selected {
                    p.rect_filled(rect.translate(vec2(0.0, 1.0)), 8.0, Color32::from_black_alpha(14));
                    p.rect_filled(rect, 8.0, pal.surface);
                } else if resp.hovered() {
                    p.rect_filled(rect, 8.0, pal.hover);
                }
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    *label,
                    body(12.5),
                    if selected { pal.text } else { pal.muted },
                );
                if !tip.is_empty() {
                    resp = resp.on_hover_text(*tip);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !selected {
                    *value = *v;
                    changed = true;
                }
            }
        });
    changed
}

fn keycap(ui: &mut Ui, pal: &Palette, key: &str) {
    Frame::NONE
        .fill(pal.raised)
        .stroke(Stroke::new(1.0, pal.surface_stroke))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(5, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(key).size(11.5).color(pal.text));
        });
}

fn section(ui: &mut Ui, pal: &Palette, title: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title.to_uppercase()).size(10.5).strong().color(pal.faint));
}

fn is_steps(k: FeedKind) -> bool {
    matches!(k, FeedKind::Thought | FeedKind::Action)
}

/// Split the feed into blocks: each run of thoughts/actions becomes one
/// "steps" block; every other item stands alone.
fn group_feed(kinds: &[FeedKind]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, k) in kinds.iter().enumerate() {
        match out.last_mut() {
            Some(r) if is_steps(*k) && is_steps(kinds[r.start]) => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// A run of the agent's thoughts and actions as a compact timeline: a thin
/// rail with a dot per thought and a pointer per action. Older long runs
/// fold into a one-line summary; the live step pulses.
fn steps(ui: &mut Ui, pal: &Palette, items: &[crate::shared::FeedItem], live: bool, foldable: bool, t: f32) {
    let id = ui.scope_id().with(("steps", items[0].text.as_str(), items.len()));
    let mut open = !foldable || ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    if foldable {
        let actions = items.iter().filter(|i| i.kind == FeedKind::Action).count();
        let summary = format!(
            "{} step{} · {}",
            actions.max(1),
            if actions == 1 { "" } else { "s" },
            items.last().map(|i| i.text.trim()).unwrap_or_default()
        );
        let r = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (g, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
                let c = g.center();
                let st = Stroke::new(1.6, pal.muted);
                let pts = if open {
                    vec![c + vec2(-3.5, -1.8), c + vec2(0.0, 1.8), c + vec2(3.5, -1.8)]
                } else {
                    vec![c + vec2(-1.8, -3.5), c + vec2(1.8, 0.0), c + vec2(-1.8, 3.5)]
                };
                ui.painter().add(Shape::line(pts, st));
                ui.add(
                    egui::Label::new(RichText::new(summary).size(12.5).color(pal.muted))
                        .truncate()
                        .selectable(false),
                );
            })
            .response
            .interact(Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if open { "Hide steps" } else { "Show steps" });
        if r.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        if !open {
            return;
        }
    }

    // Reserve a slot before the rows so the rail is painted beneath the marks.
    let rail = ui.painter().add(Shape::Noop);
    let mut marks: Vec<Pos2> = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let current = live && i + 1 == items.len();
        ui.with_layout(Layout::left_to_right(Align::TOP), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (g, _) = ui.allocate_exact_size(vec2(14.0, 17.0), Sense::hover());
            let c = g.center();
            marks.push(c);
            let p = ui.painter();
            if current {
                let k = 0.5 + 0.5 * (t * 4.0).sin();
                p.circle_filled(c, 6.5 + 2.0 * k, pal.accent.gamma_multiply(0.16 + 0.12 * k));
            }
            let color = if it.kind == FeedKind::Action {
                p.circle_filled(c, 7.0, pal.surface);
                ink::pointer(p, c - vec2(4.5, 4.5), 9.5, pal.accent);
                pal.accent_text
            } else {
                p.circle_filled(c, 4.5, pal.surface);
                p.circle_filled(c, 3.0, if current { pal.accent } else { pal.faint });
                pal.muted
            };
            ui.add(egui::Label::new(RichText::new(it.text.trim()).size(13.0).color(color)).wrap());
        });
    }
    if marks.len() > 1 {
        let (a, b) = (marks[0], marks[marks.len() - 1]);
        ui.painter().set(rail, Shape::line_segment([a, b], Stroke::new(1.5, pal.surface_stroke.gamma_multiply(1.6))));
    }
}

/// One stand-alone feed entry. Returns true when its "Try again" button
/// was pressed (only offered on a trailing error).
fn feed_item(ui: &mut Ui, pal: &Palette, it: &crate::shared::FeedItem, can_retry: bool) -> bool {
    let mut retry = false;
    match it.kind {
        FeedKind::User => {
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                Frame::NONE
                    .fill(pal.user_bubble)
                    .corner_radius(CornerRadius::same(18))
                    .inner_margin(Margin::symmetric(13, 8))
                    .show(ui, |ui| {
                        ui.set_max_width(BAR_W * 0.68);
                        ui.label(RichText::new(&it.text).size(14.0).color(pal.text));
                    });
            });
        }
        FeedKind::Assistant => {
            ui.label(RichText::new(it.text.trim()).size(14.0).color(pal.text));
        }
        FeedKind::System => {
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(it.text.trim()).size(12.0).color(pal.faint));
            });
        }
        FeedKind::Error => {
            Frame::NONE
                .fill(pal.danger_soft)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    // Size to the text: a right-to-left layout here would
                    // take the whole available height.
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        let (g, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(g.center(), 7.5, pal.danger);
                        ui.painter().text(g.center(), egui::Align2::CENTER_CENTER, "!", body(11.0), Color32::WHITE);
                        let text_w = ui.available_width() - if can_retry { 96.0 } else { 0.0 };
                        ui.allocate_ui(vec2(text_w.max(80.0), 0.0), |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(it.text.trim()).size(12.5).color(pal.text)).wrap(),
                            );
                        });
                        if can_retry {
                            retry = pill(ui, pal, "Try again", false).clicked();
                        }
                    });
                });
        }
        FeedKind::Thought | FeedKind::Action => {
            // Normally drawn by `steps`.
            ui.label(RichText::new(it.text.trim()).size(13.0).color(pal.muted));
        }
    }
    retry
}

fn fmt_elapsed(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn save_png(img: &egui::ColorImage, path: &std::path::Path) {
    let [w, h] = img.resolution();
    let mut rgba = Vec::with_capacity(w * h * 4);
    for c in img.pixels() {
        rgba.extend_from_slice(&c.to_srgba_unmultiplied());
    }
    match image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
        Some(im) => match im.save(path) {
            Ok(()) => log::info!("saved {}", path.display()),
            Err(e) => log::warn!("saving {}: {e}", path.display()),
        },
        None => log::warn!("bad screenshot size"),
    }
}

fn host_of(url: &str) -> String {
    url.split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
        .to_string()
}

/// How the main modifier key is written here.
fn command_key() -> &'static str {
    if cfg!(target_os = "macos") { "\u{2318}" } else { "Ctrl+" }
}

fn pretty_hotkey(s: &str) -> String {
    let mac = cfg!(target_os = "macos");
    s.split('+')
        .map(|p| match p.trim().to_lowercase().as_str() {
            "cmd" | "command" | "meta" | "super" if mac => "⌘".to_string(),
            "shift" if mac => "⇧".to_string(),
            "alt" | "option" | "opt" if mac => "⌥".to_string(),
            "ctrl" | "control" if mac => "⌃".to_string(),
            "space" => "Space".to_string(),
            other => {
                let mut c = other.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(if mac { "" } else { "+" })
}

fn open_path(path: &std::path::Path) {
    if path.extension().is_none() {
        let _ = std::fs::create_dir_all(path);
    }
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(path).spawn();
    if let Err(e) = r {
        log::warn!("could not open {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_chat_shortcut_hints() {
        let ctx = egui::Context::default();
        ctx.set_os(egui::os::OperatingSystem::Windows);
        assert_eq!(shortcut_hint(&ctx, "Settings", &SETTINGS_SHORTCUT), "Settings  Ctrl+Comma");
        assert_eq!(shortcut_hint(&ctx, "New chat", &NEW_CHAT_SHORTCUT), "New chat  Ctrl+N");
        assert_eq!(shortcut_hint(&ctx, "Open sidebar", &SIDEBAR_SHORTCUT), "Open sidebar  Ctrl+Shift+S");
    }

    #[test]
    fn the_bar_settles_at_the_top_in_the_middle_or_a_corner() {
        let screen = vec2(2000.0, 1300.0);
        let go = |x, y| settled(pos2(x, y), screen, 40.0, 240.0);
        assert_eq!(go(1040.0, 70.0), pos2(1000.0, 40.0));
        assert_eq!(go(60.0, 20.0), pos2(132.0, 40.0));
        assert_eq!(go(1950.0, 100.0), pos2(1868.0, 40.0));
        assert_eq!(go(600.0, 60.0), pos2(600.0, 60.0), "between them it stays");
        assert_eq!(go(1000.0, 700.0), pos2(1000.0, 700.0));
        assert_eq!(go(2400.0, 40.0), pos2(2400.0, 40.0), "another display");
    }

    #[test]
    fn hotkey_labels() {
        if cfg!(target_os = "macos") {
            assert_eq!(pretty_hotkey("cmd+shift+space"), "⌘⇧Space");
        } else {
            assert_eq!(pretty_hotkey("ctrl+shift+space"), "Ctrl+Shift+Space");
        }
        assert_eq!(host_of("http://localhost:11434/v1"), "localhost:11434");
    }

    #[test]
    fn feed_groups_runs_of_steps() {
        use FeedKind::*;
        let kinds = [User, Thought, Action, Action, Assistant, User, Thought, Error, Action];
        let g = group_feed(&kinds);
        assert_eq!(g, vec![0..1, 1..4, 4..5, 5..6, 6..7, 7..8, 8..9]);
        assert!(group_feed(&[]).is_empty());
    }

    #[test]
    fn elapsed_labels() {
        assert_eq!(fmt_elapsed(Duration::from_secs(7)), "0:07");
        assert_eq!(fmt_elapsed(Duration::from_secs(125)), "2:05");
        assert_eq!(fmt_elapsed(Duration::from_secs(3725)), "1:02:05");
    }
}
