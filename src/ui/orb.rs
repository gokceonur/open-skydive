//! The app's presence on the screen, at the top in the middle: a bar to
//! talk or type into, which folds into a small cloud with a pill under it
//! while the user looks elsewhere. A little card appears below for reviews,
//! the paused banner, notices, settings and the menu (right-click). The
//! window only ever covers what is drawn.

use super::theme::{medium, Palette};
use super::{icons, ink, notice, pretty_hotkey, App};
use crate::agent::AgentCmd;
use crate::shared::Status;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Margin, Painter, Pos2, Rect,
    Response, RichText, Sense, Shadow, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportCommand,
};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// Transparent room around the content, for the shadows.
pub(super) const MARGIN: f32 = 20.0;
/// The bar.
const BAR: Vec2 = vec2(241.0, 36.0);
/// The bar begins a little lower than the cloud.
const BAR_DROP: f32 = 5.0;
/// Diameter of the round button in the bar.
const BTN: f32 = 24.0;
/// The cloud, and the pill that tucks a little under it.
const CLOUD: f32 = 56.0;
const OVERLAP: f32 = 6.0;
const PILL_H: f32 = 28.0;
const PILL_BTN: f32 = 16.0;
const PILL_LABEL: f32 = 11.0;
/// The widest title of a task; a longer one fades out.
const LABEL_W: f32 = 180.0;
/// The small line below, for what was heard and what is going on.
const NOTE_H: f32 = 28.0;
const NOTE_W: f32 = 320.0;
const GAP: f32 = 6.0;
const CARD_W: f32 = 272.0;
/// While the microphone is on, a bar that nobody uses folds after this.
const FOLD_AFTER: Duration = Duration::from_millis(2500);

pub(super) fn bar_width() -> f32 {
    BAR.x
}

/// The window's size before its first frame.
pub(super) fn initial_size() -> Vec2 {
    vec2(BAR.x, BAR.y + BAR_DROP) + Vec2::splat(2.0 * MARGIN)
}

/// What the cloud is expressing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mood {
    Idle,
    Listening,
    Speaking,
    Thinking,
    Acting,
    Review,
    Paused,
}

impl Mood {
    pub(super) fn of(status: &Status, listening: bool, speaking: bool) -> Self {
        match status {
            Status::Thinking => Mood::Thinking,
            Status::Acting(_) => Mood::Acting,
            Status::Review(_) => Mood::Review,
            Status::Paused => Mood::Paused,
            _ if speaking => Mood::Speaking,
            Status::Listening => Mood::Listening,
            _ if listening => Mood::Listening,
            _ => Mood::Idle,
        }
    }
}

/// How the cloud looks for a mood. `t` is the time, `level` the sound.
fn cloud_look(mood: Mood, t: f32, level: f32) -> ink::Cloud {
    let (vivid, dark, level, warn) = match mood {
        Mood::Idle => (1.0, 0.75, 0.0, 0.0),
        Mood::Listening => (1.0, 0.95, level, 0.0),
        Mood::Speaking => (1.0, 0.7, 0.35 + 0.3 * (t * 6.0).sin().abs(), 0.0),
        Mood::Thinking => (0.45 + 0.35 * (t * 2.6).sin(), 0.55, 0.0, 0.0),
        Mood::Acting => (1.0, 0.18, 0.12, 0.0),
        Mood::Review => (1.0, 0.9, 0.1 + 0.1 * (t * 4.0).sin(), 1.0),
        Mood::Paused => (0.12, 0.6, 0.0, 0.0),
    };
    ink::Cloud { level, vivid, ink: dark, hover: 0.0, warn }
}

/// One step from `a` towards `b`, so a change of mood is not a jump.
fn towards(a: ink::Cloud, b: ink::Cloud, k: f32) -> ink::Cloud {
    let go = |a: f32, b: f32| a + (b - a) * k;
    ink::Cloud {
        level: go(a.level, b.level),
        vivid: go(a.vivid, b.vivid),
        ink: go(a.ink, b.ink),
        hover: b.hover,
        warn: go(a.warn, b.warn),
    }
}

/// The pill's round button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Button {
    /// Stop the task (and any speech).
    Stop,
    /// Turn the microphone off.
    MicOff,
    /// Start listening.
    Mic,
}

/// The pill's words and button for the current state. While something is
/// done that is its `title`. In a live call the button hangs up.
fn pill_state(status: &Status, listening: bool, speaking: bool, running: bool, chatting: bool, live: bool, title: Option<String>) -> (String, Button) {
    let task = || title.unwrap_or_else(|| "Working".into());
    match status {
        Status::Review(r) if r.waits => ("Waiting for your OK".into(), Button::Stop),
        Status::Review(r) => (format!("Continuing in {}", r.short()), Button::Stop),
        Status::Paused => ("Paused".into(), Button::Stop),
        Status::Thinking if live => ("Connecting".into(), Button::Stop),
        Status::Acting(_) => (task(), Button::Stop),
        _ if live && speaking => ("Speaking".into(), Button::Stop),
        _ if live => ("Listening".into(), Button::Stop),
        Status::Thinking => (task(), Button::Stop),
        _ if running => (task(), Button::Stop),
        _ if chatting => ("Replying".into(), Button::Stop),
        _ if speaking => ("Speaking".into(), Button::Stop),
        _ if listening || *status == Status::Listening => ("Listening".into(), Button::MicOff),
        _ => ("Ready".into(), Button::Mic),
    }
}

/// The beginning of `text` that fits in `max_w`, and whether some was cut.
fn head_fit(p: &Painter, text: &str, size: f32, max_w: f32) -> (String, bool) {
    let wide = |s: &str| p.layout_no_wrap(s.to_string(), medium(size), Color32::WHITE).size().x;
    if wide(text) <= max_w {
        return (text.to_string(), false);
    }
    let mut s = text.to_string();
    while !s.is_empty() && wide(&s) > max_w {
        s.pop();
    }
    (s, true)
}

/// The end of `text` that fits in `max_w`, with a leading ellipsis when cut.
fn tail_fit(p: &Painter, text: &str, size: f32, max_w: f32) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut start = chars.len().saturating_sub(90);
    loop {
        let s: String = if start > 0 {
            std::iter::once('…').chain(chars[start..].iter().copied()).collect()
        } else {
            chars.iter().collect()
        };
        if start + 1 >= chars.len() || p.layout_no_wrap(s.clone(), medium(size), Color32::WHITE).size().x <= max_w {
            return s;
        }
        // Cut whole words when there is a word break ahead.
        start = match chars[start + 1..].iter().position(|c| c.is_whitespace()) {
            Some(i) if start + 1 + i + 4 < chars.len() => start + 2 + i,
            _ => start + 1,
        };
    }
}

/// One piece of glass, in the window's points.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) struct Pane {
    pub rect: Rect,
    pub radius: f32,
    /// 0 is clear, 1 the blue of the bar while it listens.
    pub blue: f32,
    pub dark: bool,
    pub alpha: f32,
}

/// The glass of this frame. Where the system has glass of its own it is
/// laid under the window (`macos::lay_glass`), and only the rim is painted.
#[derive(Default)]
pub(super) struct Glass {
    pub real: bool,
    pub panes: Vec<Pane>,
}

/// Words on glass.
fn on_glass(pal: &Palette) -> Color32 {
    if pal.dark { Color32::from_white_alpha(235) } else { Color32::from_rgb(0x12, 0x12, 0x14) }
}

fn faint_on_glass(pal: &Palette) -> Color32 {
    // Light glass is a mid grey over a dark window: a solid grey-blue would
    // vanish on it.
    if pal.dark { Color32::from_white_alpha(150) } else { Color32::from_rgba_unmultiplied(0x0E, 0x14, 0x20, 188) }
}

impl Glass {
    /// A piece of glass: light that gathers at its rim, a thin dark edge
    /// and a soft shadow.
    fn pane(&mut self, p: &Painter, rect: Rect, pal: &Palette, blue: f32, alpha: f32) {
        let radius = (rect.height() / 2.0).min(18.0);
        let r = CornerRadius::same(radius as u8);
        if self.real {
            self.panes.push(Pane { rect, radius, blue, dark: pal.dark, alpha });
            return;
        }
        let shade = |c: Color32, a: f32| c.gamma_multiply(a * alpha);
        for (dy, blur, a) in [(1, 4, 22), (6, 22, 34)] {
            let color = shade(Color32::from_black_alpha(if pal.dark { 2 * a } else { a }), 1.0);
            p.add(Shadow { offset: [0, dy], blur, spread: 0, color }.as_shape(rect, r));
        }
        let (clear, listens, rim, edge) = if pal.dark {
            (Color32::from_rgb(74, 77, 84), Color32::from_rgb(66, 88, 122), 0.28, Color32::from_black_alpha(120))
        } else {
            (Color32::from_rgb(244, 246, 249), Color32::from_rgb(203, 217, 236), 0.95 - 0.2 * blue, Color32::from_black_alpha(38))
        };
        let fill = clear.lerp_to_gamma(listens, blue);
        p.rect_filled(rect, r, shade(fill, if pal.dark { 0.86 } else { 0.84 }));
        p.rect_stroke(rect, r, Stroke::new(0.5, shade(edge, 1.0)), StrokeKind::Outside);
        p.rect_stroke(rect, r, Stroke::new(1.0, shade(Color32::WHITE, rim)), StrokeKind::Inside);
    }
}

/// Words with a band of light that runs through them while work goes on.
/// Words that were `cut` fade out at their end.
fn shimmer(text: &str, size: f32, color: Color32, t: Option<f32>, cut: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |color| TextFormat { font_id: medium(size), color, ..Default::default() };
    let n = text.chars().count().max(1) as f32;
    // The band is off the words for a moment between two runs.
    let at = t.map(|t| (t * 0.55).fract() * 1.6 - 0.3);
    if at.is_none() && !cut {
        job.append(text, 0.0, format(color));
        return job;
    }
    for (i, c) in text.chars().enumerate() {
        let i = i as f32;
        let band = at.map_or(0.0, |at| {
            let d = (i / n - at) / 0.16;
            0.62 * (-d * d).exp()
        });
        let end = if cut { ((n - i) / 7.0).min(1.0) } else { 1.0 };
        job.append(c.encode_utf8(&mut [0; 4]), 0.0, format(color.gamma_multiply((1.0 - band) * end)));
    }
    job
}

/// Everything about the presence that lasts from frame to frame.
pub(super) struct Presence {
    look: ink::Cloud,
    /// Someone used the bar last at this moment.
    used: Instant,
    /// The microphone was on in the last frame.
    was_listening: bool,
    /// The bar opens again once nothing runs.
    comes_back: bool,
    /// Closed with its ×: nothing is shown until it is called or has
    /// something to say.
    pub(super) hidden: bool,
}

impl Default for Presence {
    fn default() -> Self {
        Self { look: cloud_look(Mood::Idle, 0.0, 0.0), used: Instant::now(), was_listening: false, comes_back: false, hidden: false }
    }
}

impl App {
    /// The bar or the cloud, the line below and a card, stacked down from
    /// the top centre of the window. Returns the content size (without the
    /// margin).
    pub(super) fn presence(&mut self, ui: &mut Ui, pal: &Palette) -> Vec2 {
        let ctx = ui.ctx().clone();
        let t = self.time();
        self.glass.panes.clear();
        let status = self.shared.status();
        let listening = self.voice.is_listening() || self.fake_listen;
        let live = self.voice.in_call();
        let speaking = crate::speech::is_speaking() || (live && crate::speech::live_audible());
        let running = self.shared.running.load(Ordering::SeqCst);
        let chatting = self.shared.chatting.load(Ordering::SeqCst);
        let mood = Mood::of(&status, listening, speaking);

        // Microphone level, rising fast and falling slowly.
        let (raw, note, notices) = {
            let u = self.shared.ui.lock();
            let raw = if self.fake_listen {
                0.035 * (0.5 + 0.5 * (t * 7.0).sin()) * (0.6 + 0.4 * (t * 2.3).sin())
            } else {
                u.mic_levels.back().copied().unwrap_or(0.0)
            };
            // For those who asked for it: what is being said right now, else
            // what was heard last, so a mishearing shows at once.
            let show = self.shared.config.read().overlay.show_heard;
            let words = if !show {
                String::new()
            } else if self.fake_listen && t > 1.0 {
                "Open the photo editor and add a layer mask to the top layer".to_string()
            } else if listening {
                format!("{} {}", u.live_transcript, u.live_partial).trim().to_string()
            } else {
                String::new()
            };
            let heard = crate::shared::captions_to_show(&u.captions).0.filter(|_| show).map(|c| c.text.trim_start_matches("Heard: ").to_string());
            (raw, if words.is_empty() { heard.unwrap_or_default() } else { words }, u.notices.clone())
        };
        let target = if listening { (raw * 16.0).clamp(0.0, 1.0) } else { 0.0 };
        self.level += (target - self.level) * if target > self.level { 0.5 } else { 0.12 };

        // Fold and unfold with the microphone.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(false);
        if self.is_compact() && self.snapshot.is_none() {
            let started = listening && !self.presence.was_listening;
            let ended = !listening && self.presence.was_listening;
            if started {
                self.presence.used = Instant::now();
            }
            // A call lets go of the microphone a moment before its task
            // ends: the bar comes back when both are over.
            self.presence.comes_back = (self.presence.comes_back || ended) && !listening;
            if self.presence.comes_back && !running {
                self.presence.comes_back = false;
                self.open = true;
            }
            let idle_bar = self.input.is_empty() && !self.settings_open;
            if self.open && listening && idle_bar && (!focused || self.presence.used.elapsed() > FOLD_AFTER) {
                self.open = false;
            }
        }
        self.presence.was_listening = listening;
        if running || listening || !notices.is_empty() || self.menu_open || self.settings_open {
            self.presence.hidden = false;
        }
        if self.presence.hidden {
            return vec2(1.0, 1.0);
        }

        // 1 is the cloud with its pill, 0 is the bar.
        let fold = ctx.animate_bool_with_time(Id::unique("presence-fold"), !self.open, 0.24);
        let fold = fold * fold * (3.0 - 2.0 * fold);

        // The pill's words. Its button and the bar's do the same.
        let title = crate::intent::title(&self.shared.request.lock());
        let (label, button) = pill_state(&status, listening, speaking, running, chatting, live, title);
        let working = matches!(status, Status::Acting(_) | Status::Thinking);
        let (label, cut) = head_fit(ui.painter(), &label, PILL_LABEL, LABEL_W);
        let words = ui.painter().layout_job(shimmer(&label, PILL_LABEL, on_glass(pal), working.then_some(t), cut));
        let pill_w = (11.0 + words.size().x + 7.0 + PILL_BTN + 6.0).ceil();

        // Lay out from the top centre of the window as it is now.
        let vr = ui.max_rect();
        let top = pos2(vr.center().x.round(), vr.min.y + MARGIN);
        let bar = Rect::from_min_size(pos2(top.x - BAR.x / 2.0, top.y + BAR_DROP), BAR);
        let pill_rect = Rect::from_min_size(pos2(top.x - pill_w / 2.0, top.y + CLOUD - OVERLAP), vec2(pill_w, PILL_H));
        let body = Rect::from_min_max(bar.min + (pill_rect.min - bar.min) * fold, bar.max + (pill_rect.max - bar.max) * fold);

        // The glass moves the window, opens the menu, and unfolds the bar.
        let cloud_at = pos2(top.x, top.y + CLOUD / 2.0);
        let mut resp = ui.interact(body, Id::unique("presence-body"), Sense::click_and_drag());
        if fold > 0.5 {
            resp = resp.union(ui.interact(Rect::from_center_size(cloud_at, Vec2::splat(CLOUD - 8.0)), Id::unique("presence-cloud"), Sense::click_and_drag()));
        }
        let p = ui.painter().clone();
        let blue = ctx.animate_bool_with_time(Id::unique("presence-blue"), listening && self.open, 0.24);
        self.glass.pane(&p, body, pal, blue, 1.0);

        if fold < 0.98 {
            // What is in the bar moves and shrinks with its glass.
            let mut inner = ui.new_child(UiBuilder::new().max_rect(body).layout(Layout::top_down(Align::Min)));
            inner.set_opacity((1.0 - fold * 2.8).max(0.0));
            self.bar(&mut inner, pal, body, button, listening, running || chatting, focused, fold < 0.3);
        }
        if fold > 0.02 {
            let a = (fold * 2.2 - 1.2).clamp(0.0, 1.0);
            let c = body.center();
            let at = pos2(c.x - pill_w / 2.0 + 11.0, c.y - words.size().y / 2.0);
            let btn = pos2(c.x + pill_w / 2.0 - 6.0 - PILL_BTN / 2.0, c.y);
            let mut faded = p.clone();
            faded.set_opacity(a);
            faded.galley(at, words, on_glass(pal));
            self.disc(&faded, btn, PILL_BTN, button, pal);
            if fold > 0.9 {
                let hit = ui.interact(Rect::from_center_size(btn, Vec2::splat(PILL_BTN + 8.0)), Id::unique("presence-button"), Sense::click());
                let hit = if live { hit.on_hover_text("End the live call") } else { hit };
                if hit.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    self.pill_button(button, running || chatting);
                }
            }
            let hover = ctx.animate_bool_with_time(Id::unique("presence-hover"), resp.hovered(), 0.15);
            let look = ink::Cloud { hover, ..cloud_look(mood, t, self.level) };
            self.presence.look = towards(self.presence.look, look, 0.16);
            // It grows out of the bar.
            let grown = ink::ease_out(((fold - 0.15) / 0.85).max(0.0));
            let from = bar.center();
            ink::cloud(&p, from + (cloud_at - from) * grown, CLOUD / 2.0 * grown, t, &self.presence.look);
        }
        self.presence_input(&ctx, &resp);

        let mut width = BAR.x + (pill_w - BAR.x) * fold;
        width = width.max(CLOUD);
        let mut bottom = body.max.y;

        // The line below: the words that are heard, or in the bar what the
        // agent does.
        let doing_now = if self.open && (running || chatting) { label } else { String::new() };
        let (line, busy) = if note.is_empty() { (doing_now, true) } else { (note, false) };
        if !line.is_empty() {
            self.caption = line.clone();
        }
        let shown = ctx.animate_bool_with_time(Id::unique("presence-note"), !line.is_empty(), 0.2);
        if shown > 0.01 && !self.caption.is_empty() {
            let spinner = if busy { 15.0 } else { 0.0 };
            let text = tail_fit(&p, &self.caption, PILL_LABEL, NOTE_W - 24.0 - spinner);
            let g = p.layout_job(shimmer(&text, PILL_LABEL, on_glass(pal), busy.then_some(t), busy && cut));
            let w = g.size().x + 24.0 + spinner;
            let r = Rect::from_min_size(pos2(top.x - w / 2.0, bottom + GAP - 4.0 * (1.0 - shown)), vec2(w, NOTE_H));
            self.glass.pane(&p, r, pal, 0.0, shown);
            if busy {
                let c = pos2(r.left() + 17.0, r.center().y);
                let arc: Vec<Pos2> = (0..=14)
                    .map(|i| {
                        let a = t * 5.0 + i as f32 / 14.0 * 4.4;
                        c + vec2(a.cos(), a.sin()) * 4.2
                    })
                    .collect();
                p.add(egui::Shape::line(arc, Stroke::new(1.3, faint_on_glass(pal).gamma_multiply(shown))));
            }
            let mut faded = p.clone();
            faded.set_opacity(shown);
            faded.galley(pos2(r.left() + 12.0 + spinner, r.center().y - g.size().y / 2.0), g, on_glass(pal));
            width = width.max(w);
            bottom = r.max.y;
        } else if line.is_empty() {
            self.caption.clear();
        }

        // The card: the wide one for settings and where the app is not
        // compact, else a small one.
        let wide = self.settings_open || !self.is_compact();
        let small = self.menu_open || !notices.is_empty() || matches!(status, Status::Review(_) | Status::Paused);
        let show = if wide { self.has_card() } else { small };
        let card_a = ctx.animate_bool_with_time(Id::unique("presence-card"), show, 0.16);
        if show {
            let w = if wide { super::BAR_W } else { CARD_W };
            let room = Rect::from_min_size(pos2(top.x - w / 2.0, bottom + 8.0), vec2(w, 4000.0));
            let mut child = ui.new_child(UiBuilder::new().max_rect(room).layout(Layout::top_down(Align::Min)));
            // Measured one frame late: stay invisible until then.
            child.set_opacity(if self.compact_card_h > 0.0 { card_a } else { 0.0 });
            if !wide && self.compact_card_h > 0.0 {
                self.glass.pane(&p, Rect::from_min_size(room.min, vec2(w, self.compact_card_h)), pal, 0.0, card_a);
            }
            if wide {
                self.card(&mut child, pal);
            } else {
                self.compact_card(&mut child, pal, &status, &notices);
            }
            let h = child.min_rect().height().ceil();
            if (h - self.compact_card_h).abs() > 0.5 {
                self.compact_card_h = h;
                ctx.request_repaint();
            }
            width = width.max(w);
            bottom += 8.0 + self.compact_card_h;
        }

        vec2(width.ceil(), (bottom - top.y).ceil())
    }

    /// The inside of the bar: the field, the sound and the button.
    #[allow(clippy::too_many_arguments)]
    fn bar(&mut self, ui: &mut Ui, pal: &Palette, bar: Rect, button: Button, listening: bool, busy: bool, focused: bool, active: bool) {
        let ctx = ui.ctx().clone();
        let t = self.time();
        let has_text = !self.input.trim().is_empty();
        let right = pos2(bar.right() - 6.5 - BTN / 2.0, bar.center().y);
        let second = pos2(bar.right() - 47.5, bar.center().y);
        let two = listening || busy;
        let field = Rect::from_min_max(bar.min + vec2(14.5, 0.0), pos2(if two { second.x - 14.0 } else { right.x - 16.0 }, bar.max.y));

        // The focus of the keyboard, as the system shows it.
        if focused && active {
            let ring = if pal.dark { Color32::from_rgb(90, 150, 240) } else { Color32::from_rgb(38, 98, 200) };
            ui.painter().rect_stroke(bar, bar.height() / 2.0, Stroke::new(1.5, ring.gamma_multiply(0.9 * ui.opacity())), StrokeKind::Outside);
        }

        let hint = if two { "Talk or type" } else { "Control computer" };
        // One line, in the middle of the bar.
        let row = ui.fonts_mut(|f| f.row_height(&medium(13.0)));
        let line = Rect::from_center_size(field.center() - vec2(0.0, 0.2), vec2(field.width(), row));
        let mut slot = ui.new_child(UiBuilder::new().max_rect(line).layout(Layout::left_to_right(Align::Min)));
        slot.set_clip_rect(field.expand2(vec2(2.0, 0.0)));
        if !active {
            slot.disable();
        }
        let r = self.input_field(&mut slot, pal, field.width(), hint, on_glass(pal), faint_on_glass(pal));
        if r.changed() || r.clicked() {
            self.presence.used = Instant::now();
        }
        // An empty field has nothing to select: dragging it moves the bar.
        if r.drag_started() && self.input.is_empty() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if r.secondary_clicked() {
            self.menu_open = !self.menu_open;
        }

        let p = ui.painter().clone();
        let hit = |ui: &Ui, at: Pos2, name: &str| {
            let r = ui.interact(Rect::from_center_size(at, Vec2::splat(BTN + 4.0)), Id::unique(name), if active { Sense::click() } else { Sense::hover() });
            r.on_hover_cursor(CursorIcon::PointingHand)
        };
        let well = |r: &Response, at: Pos2| {
            if r.hovered() {
                p.circle_filled(at, BTN / 2.0, if pal.dark { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(150) });
            }
        };
        if two {
            let r = hit(ui, second, "bar-sound");
            if listening {
                let r = r.on_hover_text(format!("Type instead  ({}D)", super::command_key()));
                well(&r, second);
                ink::sound_bars(&p, second, self.level, t, on_glass(pal));
                if r.clicked() {
                    self.pill_button(Button::MicOff, busy);
                }
            } else {
                let r = r.on_hover_text(format!("Talk  ({}D)", super::command_key()));
                well(&r, second);
                icons::mic(&p, second, 17.0, on_glass(pal));
                if r.clicked() {
                    self.pill_button(Button::Mic, busy);
                }
            }
        }
        let r = hit(ui, right, "bar-button");
        if has_text {
            let r = r.on_hover_text(if busy { "Send direction" } else { "Start" });
            let (disc, sign) = disc_colors(pal);
            p.circle_filled(right, BTN / 2.0, disc);
            icons::arrow_up(&p, right, 14.0, sign);
            if r.clicked() {
                self.submit();
            }
        } else if two {
            let r = r.on_hover_text(if self.voice.in_call() { "End the live call" } else { "Stop  (Esc Esc)" });
            self.disc(&p, right, BTN, Button::Stop, pal);
            if r.clicked() {
                self.pill_button(if busy { Button::Stop } else { button }, busy);
            }
        } else {
            let r = r.on_hover_text(format!("Talk to Open Skydive  ({}D)", super::command_key()));
            well(&r, right);
            icons::mic(&p, right, 17.0, on_glass(pal));
            if r.clicked() {
                self.pill_button(Button::Mic, busy);
            }
        }

        // A small × at the corner while the pointer is over the bar.
        let over = active && self.is_compact() && ctx.pointer_hover_pos().is_some_and(|q| bar.expand(14.0).contains(q));
        let k = ctx.animate_bool_with_time(Id::unique("bar-close"), over, 0.14);
        if k > 0.01 {
            let at = bar.min + vec2(5.3, 5.3);
            let r = hit(ui, at, "bar-hide").on_hover_text(format!("Hide  ({} brings it back)", pretty_hotkey(&self.shared.config.read().behavior.hotkey)));
            self.glass.pane(&p, Rect::from_center_size(at, Vec2::splat(20.6 * k)), pal, 0.0, k);
            icons::close(&p, at, 18.0 * k, on_glass(pal).gamma_multiply(k));
            if r.clicked() {
                self.hide_bar();
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Tab)) {
            self.presence.used = Instant::now();
        }
    }

    /// The black disc with what a click does.
    fn disc(&self, p: &Painter, at: Pos2, d: f32, button: Button, pal: &Palette) {
        let (disc, sign) = disc_colors(pal);
        match button {
            Button::Stop | Button::MicOff => ink::stop_button(p, at, d, disc, sign),
            Button::Mic => {
                p.circle_filled(at, d / 2.0, disc);
                icons::mic(p, at, d * 0.72, sign);
            }
        }
    }

    /// Clicks, drags and right-clicks on the glass and the cloud.
    fn presence_input(&mut self, ctx: &egui::Context, resp: &Response) {
        if resp.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if resp.secondary_clicked() {
            self.menu_open = !self.menu_open;
            self.had_focus = false;
        } else if resp.clicked() && !self.open {
            self.open_bar();
        }
        if resp.hovered() && !self.open {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
    }

    fn pill_button(&mut self, button: Button, busy: bool) {
        match button {
            Button::Stop if self.voice.in_call() => {
                // Hang up: the call, its voice and the microphone stop.
                log::info!("live: hung up from the pill");
                self.voice.stop();
                crate::speech::stop();
            }
            Button::Stop => {
                if busy {
                    self.stop();
                }
                crate::speech::stop();
            }
            Button::MicOff => {
                if self.fake_listen {
                    self.fake_listen = false;
                } else {
                    self.voice.toggle();
                }
            }
            Button::Mic => {
                self.shared.voice_to_chat.store(false, Ordering::SeqCst);
                self.voice.toggle();
                if self.voice.is_listening() {
                    self.warm_feed();
                }
            }
        }
    }

    /// The small card below: notices, the review countdown, the
    /// paused banner and the menu.
    fn compact_card(&mut self, ui: &mut Ui, pal: &Palette, status: &Status, notices: &[String]) {
        // Its glass is painted by the caller.
        let edge = if self.menu_open { Margin::symmetric(6, 6) } else { Margin::symmetric(14, 11) };
        Frame::NONE
            .inner_margin(edge)
            .show(ui, |ui| {
                ui.set_width(CARD_W - edge.sum().x);
                ui.spacing_mut().item_spacing = vec2(6.0, 7.0);
                for n in notices {
                    if notice(ui, pal, n) {
                        self.shared.ui.lock().notices.retain(|x| x != n);
                    }
                }
                match status {
                    Status::Review(r) => self.compact_review(ui, pal, r),
                    Status::Paused => self.compact_paused(ui, pal),
                    _ => {}
                }
                if self.menu_open {
                    self.compact_menu(ui, pal);
                }
            });
    }

    fn compact_review(&mut self, ui: &mut Ui, pal: &Palette, r: &crate::shared::Review) {
        ui.add(egui::Label::new(RichText::new(&r.reason).font(medium(12.0)).color(on_glass(pal))).wrap());
        // In a row: a bare right-to-left layout fills all the height it is
        // given, and the card is measured in a 4000 pt tall space, so the
        // window grew to the height of the screen.
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glass_button(ui, pal, r.go(), true).clicked() {
                    self.send(AgentCmd::ApproveReview);
                }
                if glass_button(ui, pal, "Cancel", false).clicked() {
                    self.send(AgentCmd::CancelReview);
                }
            });
        });
    }

    fn compact_paused(&mut self, ui: &mut Ui, pal: &Palette) {
        let info = super::PauseInfo::read(&self.shared);
        let hint = if info.by_voice { "You asked to wait" } else { "You moved the mouse" };
        ui.horizontal(|ui| {
            let words = ui.label(RichText::new(hint).font(medium(12.0)).color(on_glass(pal)));
            if let Some(task) = &info.task {
                words.on_hover_text(task);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if glass_button(ui, pal, "Resume", true).clicked() {
                    self.send(AgentCmd::Resume);
                }
            });
        });
    }

    fn compact_menu(&mut self, ui: &mut Ui, pal: &Palette) {
        let hotkey = pretty_hotkey(&self.shared.config.read().behavior.hotkey);
        if menu_row(ui, pal, "Type a message", &hotkey) {
            self.open_bar();
        }
        if menu_row(ui, pal, "Open chat", "") {
            self.menu_open = false;
            self.open_chat();
        }
        if menu_row(ui, pal, "Settings", "") {
            self.open_bar();
            self.settings_open = true;
        }
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, pal.surface_stroke);
        if menu_row(ui, pal, "Quit Open Skydive", "") {
            ui.ctx().send_viewport_cmd_to(egui::ViewportId::ROOT, ViewportCommand::Close);
        }
    }
}

/// A small capsule on glass: black for what goes on, clear for the rest.
fn glass_button(ui: &mut Ui, pal: &Palette, text: &str, primary: bool) -> Response {
    let (disc, sign) = disc_colors(pal);
    let clear = if pal.dark { Color32::from_white_alpha(38) } else { Color32::from_black_alpha(18) };
    let g = ui.painter().layout_no_wrap(text.to_string(), medium(11.5), if primary { sign } else { on_glass(pal) });
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 24.0, 24.0), Sense::click());
    let fill = if primary { disc } else { clear };
    let fill = if resp.hovered() { fill.gamma_multiply(if primary { 0.85 } else { 1.6 }) } else { fill };
    ui.painter().rect_filled(rect, 12.0, fill);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, sign);
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// The disc of a button and the sign on it.
fn disc_colors(pal: &Palette) -> (Color32, Color32) {
    if pal.dark { (Color32::from_rgb(0xF2, 0xF2, 0xF4), Color32::from_rgb(0x3A, 0x3C, 0x42)) } else { (Color32::BLACK, Color32::WHITE) }
}

/// One row of the menu. Returns true when clicked.
fn menu_row(ui: &mut Ui, pal: &Palette, label: &str, hint: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 8.0, pal.hover);
    }
    p.text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, label, medium(13.0), pal.text);
    if !hint.is_empty() {
        p.text(pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER, hint, medium(12.0), pal.faint);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::Review;
    use std::time::{Duration, Instant};

    #[test]
    fn pill_words_follow_the_state() {
        let state = |s: &Status, listening, speaking, running| {
            let (l, b) = pill_state(s, listening, speaking, running, false, false, Some("Remove the background".into()));
            (l, b)
        };
        assert_eq!(state(&Status::Idle, false, false, false), ("Ready".into(), Button::Mic));
        assert_eq!(state(&Status::Idle, true, false, false), ("Listening".into(), Button::MicOff));
        // The task, and not each step of it.
        let click = Status::Acting("Clicking \u{201c}Export\u{201d}".into());
        assert_eq!(state(&click, true, false, true), ("Remove the background".into(), Button::Stop));
        assert_eq!(state(&Status::Thinking, false, false, true), ("Remove the background".into(), Button::Stop));
        assert_eq!(pill_state(&click, true, false, true, false, false, None).0, "Working");
        assert_eq!(state(&Status::Idle, false, true, false).0, "Speaking");
        let review = |waits| {
            Status::Review(Review { description: "Clicking".into(), reason: "Send".into(), started: Instant::now(), duration: Duration::from_secs(3), waits })
        };
        assert_eq!(state(&review(false), false, false, true).0, "Continuing in 3s");
        assert_eq!(state(&review(true), false, false, true).0, "Waiting for your OK");
        assert_eq!(Mood::of(&Status::Thinking, true, true), Mood::Thinking);
        assert_eq!(Mood::of(&Status::Idle, true, false), Mood::Listening);
    }

    #[test]
    fn live_call_pill_hangs_up() {
        // In a call the button is always the hang-up, even while listening.
        let state = |s: &Status, speaking, running| pill_state(s, true, speaking, running, false, true, Some("Send the mail".into()));
        assert_eq!(state(&Status::Listening, false, true), ("Listening".into(), Button::Stop));
        assert_eq!(state(&Status::Listening, true, true).0, "Speaking");
        assert_eq!(state(&Status::Acting("Clicking".into()), false, true).0, "Send the mail");
        assert_eq!(state(&Status::Thinking, false, false), ("Connecting".into(), Button::Stop));
    }
}
