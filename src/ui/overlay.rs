//! The transparent, click-through layer above the whole screen: what the
//! agent writes and draws, its answers, and its cursor.
//!
//! A text is written, not shown: a dot appears, a card opens from it and
//! grows with the words, the dot runs ahead of them, slips out of the card
//! at the end, waits a moment and is gone. What goes away is wiped from
//! left to right.

use super::{ink, place};
use crate::capture::LiveFeed;
use crate::config::parse_hex_color;
use crate::shared::{Annotation, Behind, Caption, LiveReply, Look, Mark, Shared, Status};
use crate::sketch::{self, Pt};
use egui::epaint::text::VariationCoords;
use egui::text::{LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, Galley, Painter, Pos2, Rect, Vec2};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

/// Characters written per second. A long text is written faster, so none
/// takes longer than `SLOWEST` seconds.
const CPS: f32 = 64.0;
const SLOWEST: f32 = 2.4;
/// Seconds the dot needs to appear before the first letter.
const LEAD: f32 = 0.30;
/// When all is written the dot rests at the card's edge this long, slips
/// out, waits beside the card, and vanishes.
const REST: f32 = 0.08;
const DROP: f32 = REST + 0.12;
const LINGER: f32 = 1.6;
const VANISH: f32 = 0.13;
/// Line speed of the pen in points per second, and the longest one stroke
/// may take.
const PEN_SPEED: f32 = 1500.0;
const PEN_LONGEST: f32 = 0.75;
/// Room between letters, as a part of the text size.
const SPACED: f32 = 0.0085;
const SPACED_LIGHT: f32 = -0.0027;
/// Widest line of an answer at text size 20.
const ANSWER_W: f32 = 440.0;
/// Lines of an answer that are on the screen at once.
const ANSWER_LINES: usize = 8;

pub struct OverlayState {
    /// Smoothed agent cursor position (screen points).
    cursor: Option<Pos2>,
    /// Where it is headed.
    target: Option<Pos2>,
    /// The answer on the screen, and the ones being wiped away.
    answer: Option<Answer>,
    leaving: Vec<Answer>,
    feed: Arc<LiveFeed>,
    /// The user's pointer, where it can be told: a text under it gets a
    /// small × that takes it away.
    pub pointer: Option<Pointer>,
    /// The pointer is on such a ×: the overlay takes the click, which
    /// otherwise goes to the app below.
    pub takes_click: bool,
}

/// The user's pointer, in screen points.
#[derive(Clone, Copy, Debug)]
pub struct Pointer {
    pub at: Pos2,
    /// Its button went down in this frame.
    pub pressed: bool,
}

/// Radius of the × at the corner of a text.
const CLOSE_R: f32 = 10.0;

impl OverlayState {
    pub fn new(feed: Arc<LiveFeed>) -> Self {
        Self { cursor: None, target: None, answer: None, leaving: Vec::new(), feed, pointer: None, takes_click: false }
    }

    /// A model that writes its answer at a place often says it too, and
    /// what it says is shown. One text is enough: the answer stays away for
    /// as long as its words are those of a text that is there.
    fn leave_out_what_is_written(&mut self, written: &[String]) {
        let Some(a) = &mut self.answer else { return };
        let said = letters(&a.text);
        let twice = !said.is_empty() && written.iter().any(|w| w.starts_with(&said));
        if twice && a.written > 0.0 && !a.closed {
            let gone = Answer { text: a.text.clone(), gone: Some(Instant::now()), ..*a };
            a.closed = true;
            self.leaving.push(gone);
        }
        a.twice = twice;
    }

    /// Paint the × of what is at `rect` while the pointer is near. Returns
    /// whether it was pressed.
    fn close_button(&mut self, p: &Painter, rect: Rect, shift: Vec2) -> bool {
        // The agent works with the same pointer: its clicks are for the app.
        let agents = |m: &Pointer| self.target.is_some_and(|t| (t - m.at).length() < 3.0);
        let Some(m) = self.pointer.filter(|m| !agents(m)) else { return false };
        // Above the corner, but on the screen.
        let c = pos2(rect.min.x.max(CLOSE_R + 4.0), (rect.min.y - 13.0).max(CLOSE_R + 4.0));
        let near = rect.expand(6.0).contains(m.at) || (m.at - c).length() < CLOSE_R + 10.0;
        if !near {
            return false;
        }
        let on = (m.at - c).length() <= CLOSE_R + 2.0;
        let at = c + shift;
        p.circle_filled(at, CLOSE_R, Color32::from_rgba_unmultiplied(142, 156, 176, if on { 245 } else { 190 }));
        super::icons::close(p, at, 17.0, Color32::from_rgb(28, 36, 50));
        self.takes_click |= on;
        on && m.pressed
    }

    /// Where the agent's cursor is headed, in screen points, while it is
    /// on the screen.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn cursor_target(&self) -> Option<Pos2> {
        self.target
    }

    /// Something is still moving on its own.
    pub fn is_moving(&self) -> bool {
        self.answer.is_some() || !self.leaving.is_empty()
    }
}

/// An answer: written while it is said, at a place found for it.
struct Answer {
    /// The live reply it shows, by its feed item, and the caption that
    /// took its place when it was complete.
    item: Option<Instant>,
    caption: Option<Instant>,
    text: String,
    at: Pos2,
    began: Instant,
    /// The screen is dark where it stands.
    on_dark: bool,
    /// Letters written so far, at `seen`.
    written: f32,
    seen: Instant,
    /// Where it was painted last, in screen points.
    rect: Rect,
    /// The user closed it: the rest of it is not shown either.
    closed: bool,
    /// The same words stand on the screen already.
    twice: bool,
    /// All of it was written, and no more is to come, since then.
    complete: Option<Instant>,
    gone: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Style {
    card: Color32,
    text: Color32,
    accent: Color32,
    font: f32,
    /// The user has not chosen colours: a card may turn to be seen.
    turns: bool,
}

impl Style {
    /// The same, for a place where the screen is dark or not.
    fn there(self, dark: bool) -> Self {
        if dark && self.turns { Self { card: Color32::WHITE, text: BLACK, ..self } } else { self }
    }
}

/// Black words on a light card, not harder than print.
const BLACK: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x0D);

fn color(hex: &str, fallback: Color32) -> Color32 {
    parse_hex_color(hex).map(rgba).unwrap_or(fallback)
}

fn rgba(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Whether anything is visible (so the caller can repaint quickly).
pub fn is_animating(shared: &Shared) -> bool {
    let ui = shared.ui.lock();
    shared.running.load(Ordering::SeqCst)
        || !ui.annotations.is_empty()
        || !ui.captions.is_empty()
        || ui.live_reply.is_some()
}

pub fn prune(shared: &Shared) {
    let mut ui = shared.ui.lock();
    let now = Instant::now();
    for a in &mut ui.annotations {
        if a.gone.is_none() && now.saturating_duration_since(a.created) >= a.ttl {
            a.gone = Some(now);
        }
    }
    ui.annotations.retain(|a| a.gone.is_none_or(|g| g.elapsed() < Annotation::WIPE));
    let over = |c: &Caption| c.created.elapsed() >= c.ttl;
    if let Some(c) = ui.captions.iter().rev().find(|c| !c.heard).filter(|c| over(c)) {
        ui.last_answer = Some((c.text.clone(), now));
    }
    ui.captions.retain(|c| !over(c));
    while ui.captions.len() > 3 {
        ui.captions.remove(0);
    }
}

/// How high the card of a text is, for a text size and a number of lines.
pub fn card_height(size: f32, lines: f32) -> f32 {
    let look = Ink { card: Some(Color32::BLACK), text: Color32::WHITE, font: size };
    look.line_height() * lines + 2.0 * look.pad().y
}

/// How long a mark takes to be drawn, so the next one of a drawing can
/// begin when it is nearly done.
pub fn drawing_time(mark: &Mark, label: Option<&str>) -> f32 {
    let pen = |len: f32| (len / PEN_SPEED).clamp(0.12, PEN_LONGEST);
    match mark {
        Mark::Text { .. } => LEAD + writing_time(label.unwrap_or("")),
        Mark::Circle { r, .. } => pen(r * std::f32::consts::TAU),
        Mark::Box { w, h, .. } => pen(2.0 * (w + h)),
        Mark::Arrow { points } => pen(sketch::length(points)) + 0.12,
        Mark::Path { lines } => lines.iter().map(|l| pen(sketch::length(l))).sum::<f32>().min(3.0),
        Mark::Spotlight { .. } => 0.2,
    }
}

fn is_white(c: [u8; 4]) -> bool {
    c[..3].iter().all(|v| *v > 225)
}

fn is_black(c: [u8; 4]) -> bool {
    c[..3].iter().all(|v| *v < 56)
}

fn cps(chars: usize) -> f32 {
    CPS.max(chars as f32 / SLOWEST)
}

fn writing_time(text: &str) -> f32 {
    let n = text.chars().count();
    n as f32 / cps(n)
}

/// Paint the overlay. `origin` is the overlay window's top-left in screen
/// points (the OS may keep it below the menu bar).
pub fn paint(p: &Painter, origin: Pos2, screen: Vec2, shared: &Shared, st: &mut OverlayState) {
    let (cfg, masked) = {
        let c = shared.config.read();
        (c.overlay.clone(), c.privacy.private_mode)
    };
    let style = Style {
        card: color(&cfg.background, Color32::BLACK),
        text: color(&cfg.text, Color32::WHITE),
        accent: color(&cfg.accent, super::theme::MARK),
        font: cfg.font_size.clamp(8.0, 200.0),
        turns: cfg.background.eq_ignore_ascii_case("#000000") && cfg.text.eq_ignore_ascii_case("#FFFFFF"),
    };
    let shift = -origin.to_vec2();
    let full = Rect::from_min_size(pos2(0.0, 0.0) + shift, screen);

    // While the user is asked for an OK, nothing of the model's stands on the
    // screen: this window is above the card, and what a page made the model
    // write could cover it, or say something else than it does.
    let asking = matches!(shared.status(), Status::Review(_));
    let mut ui = shared.ui.lock();

    // 1. Spotlights dim everything else.
    for a in ui.annotations.iter().filter(|_| !asking) {
        if let Mark::Spotlight { x, y, w, h } = a.mark {
            spotlight(p, full, Rect::from_min_size(pos2(x, y) + shift, vec2(w, h)).expand(6.0), presence(a));
        }
    }

    // 2. What was drawn and written, oldest first.
    let now = Instant::now();
    for a in ui.annotations.iter_mut().filter(|_| !asking) {
        if now >= a.created {
            let dark = a.on_dark.unwrap_or_else(|| {
                let there = || place::light(st.feed.latest().as_ref(), screen, a.bounds(style.font), masked);
                match a.look.color {
                    // A thin line needs more contrast than a card.
                    Some(c) if is_black(c) && !matches!(a.mark, Mark::Text { .. }) => there().is_some_and(|l| l < 90.0),
                    Some(c) if is_white(c) && !matches!(a.mark, Mark::Text { .. }) => there().is_none_or(|l| l < 165.0),
                    _ => a.label.is_some() && there().is_some_and(|l| l < place::DARK),
                }
            });
            a.on_dark = Some(dark);
            a.rect = Some(paint_mark(p, a, &style.there(dark), shift, full).translate(-shift));
        }
    }

    // A × where the user points at one of them.
    st.takes_click = false;
    let texts: Vec<(u64, Rect)> = ui.annotations.iter().filter(|a| a.gone.is_none() && !asking).filter_map(|a| Some((a.id, a.rect?))).collect();
    for (id, rect) in texts.into_iter().rev() {
        if st.close_button(p, rect, shift) {
            log::info!("overlay: mark {id} closed with its \u{d7}");
            ui.wipe(Some(id));
            break;
        }
    }

    // 3. The answer to the user, in a free place.
    let (_, reply) = crate::shared::captions_to_show(&ui.captions);
    let reply = reply.cloned();
    let live = ui.live_reply.clone();
    let mut taken: Vec<Rect> = ui.annotations.iter().filter(|a| a.gone.is_none()).filter_map(|a| a.rect).collect();
    // Under the bar a review or a notice can open at any moment.
    let cards: Vec<Rect> = ui
        .bar_rect
        .map(|b| b.union(Rect::from_min_size(pos2(b.center().x - 160.0, b.min.y), vec2(320.0, b.height().max(250.0)))))
        .into_iter()
        .chain(ui.chat_rect)
        .collect();
    taken.extend(&cards);
    let clicked = ui.clicked;
    let written: Vec<String> =
        ui.annotations.iter().filter(|a| a.gone.is_none() && matches!(a.mark, Mark::Text { .. })).filter_map(|a| a.label.as_deref().map(letters)).collect();
    drop(ui);
    follow_answer(st, live.as_ref(), reply.as_ref());
    st.leave_out_what_is_written(&written);
    let near = near_place(shared, screen);
    // An answer may stand beside the card, never on it.
    let off: &[Rect] = if asking { &cards } else { &[] };
    paint_answers(p, st, &style, shift, full, (&taken, off), near, masked);
    let shown = st.answer.as_ref().filter(|a| !a.closed && !a.twice).map(|a| a.rect);
    if let Some(rect) = shown.filter(|r| r.is_positive())
        && st.close_button(p, rect, shift)
        && let Some(a) = &mut st.answer
    {
        log::info!("overlay: answer closed with its \u{d7}");
        // What is painted from here on is its going.
        let gone = Answer { text: a.text.clone(), gone: Some(now), ..*a };
        a.closed = true;
        st.leaving.push(gone);
    }

    // 4. The agent's cursor, following the real one with a little lag.
    let working = shared.running.load(Ordering::SeqCst) && !matches!(shared.status(), Status::Paused);
    if working && shared.agent_cursor_visible.load(Ordering::SeqCst) {
        let (ax, ay) = shared.agent_pos();
        st.target = Some(pos2(ax as f32, ay as f32));
        let target = pos2(ax as f32, ay as f32) + shift;
        let cur = st.cursor.get_or_insert(target);
        *cur += (target - *cur) * 0.5;
        // A click presses it down for a moment.
        let press = clicked.map_or(0.0, |c| {
            let t = c.elapsed().as_secs_f32() / 0.22;
            if t < 1.0 { (t * std::f32::consts::PI).sin() } else { 0.0 }
        });
        ink::cursor(p, *cur, press);
    } else {
        st.cursor = None;
        st.target = None;
    }
}

/// The letters and digits of a text: what is left when only its spaces and
/// signs differ.
fn letters(text: &str) -> String {
    crate::text::lower(text).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// 0 to 1: how much of a mark is there, while it appears and goes.
fn presence(a: &Annotation) -> f32 {
    let come = (a.created.elapsed().as_secs_f32() / 0.2).min(1.0);
    let go = a.gone.map_or(0.0, |g| g.elapsed().as_secs_f32() / Annotation::WIPE.as_secs_f32());
    come * (1.0 - go).max(0.0)
}

fn spotlight(p: &Painter, full: Rect, hole: Rect, k: f32) {
    let dim = Color32::from_black_alpha((120.0 * k) as u8);
    for r in [
        Rect::from_min_max(full.min, pos2(full.max.x, hole.min.y)),
        Rect::from_min_max(pos2(full.min.x, hole.max.y), full.max),
        Rect::from_min_max(pos2(full.min.x, hole.min.y), pos2(hole.min.x, hole.max.y)),
        Rect::from_min_max(pos2(hole.max.x, hole.min.y), pos2(full.max.x, hole.max.y)),
    ] {
        p.rect_filled(r, 0.0, dim);
    }
}

// ----------------------------------------------------------------------
// Marks
// ----------------------------------------------------------------------

/// Paint one mark with its label. Returns where it is, in the painter's
/// points.
fn paint_mark(p: &Painter, a: &Annotation, style: &Style, shift: Vec2, full: Rect) -> Rect {
    let age = a.created.elapsed().as_secs_f32();
    let wipe = a.gone.map_or(0.0, |g| (g.elapsed().as_secs_f32() / Annotation::WIPE.as_secs_f32()).min(1.0));
    // The black of a marker is white on a dark screen, and the other way
    // round.
    let chalk = |c: [u8; 4]| match a.on_dark {
        Some(true) if is_black(c) => [245, 245, 247, c[3]],
        Some(false) if is_white(c) => [17, 17, 17, c[3]],
        _ => c,
    };
    let line_color = a.look.color.map(chalk).map(rgba).unwrap_or(style.accent);
    let width = a.look.width.unwrap_or(2.5).clamp(0.5, 60.0);
    let fill = a.look.fill.map(rgba);
    let local = |pts: &[Pt]| pts.iter().map(|q| (q.0 + shift.x, q.1 + shift.y)).collect::<Vec<Pt>>();

    let mut lines: Vec<Vec<Pt>> = Vec::new();
    let mut head = None;
    match &a.mark {
        Mark::Text { x, y } => {
            let text = a.label.as_deref().unwrap_or("");
            let look = written_look(&a.look, style);
            // At the right edge a line has less room, but never so little
            // that it becomes a column of words: then it moves left.
            let x = x + shift.x;
            let widest = (look.font * 26.0).min(full.width() - 24.0);
            let room = (full.max.x - 12.0 - x).max(widest * 0.6).min(widest);
            let layout = Layout::new(p, text, &look, room - 2.0 * look.pad().x);
            return write(p, pos2(x, y + shift.y), &layout, &look, Written::since(age, text), wipe, full);
        }
        // Drawn around something it is a ring by hand; filled it is a disc.
        Mark::Circle { x, y, r } if fill.is_some() => lines.push(sketch::disc(x + shift.x, y + shift.y, *r)),
        Mark::Circle { x, y, r } => lines.push(sketch::ring(x + shift.x, y + shift.y, *r, *r)),
        Mark::Box { x, y, w, h } => lines.push(sketch::rounded_box(x + shift.x, y + shift.y, *w, *h, 10.0)),
        Mark::Arrow { points } => {
            let line = sketch::smooth(&local(points));
            head = ink::arrow_head(&line, width);
            lines.push(line);
        }
        Mark::Path { lines: drawn } => lines.extend(drawn.iter().map(|l| sketch::smooth(&local(l)))),
        Mark::Spotlight { .. } => {}
    }

    // The strokes one after the other, each at the speed of a hand.
    let times: Vec<f32> = lines.iter().map(|l| (sketch::length(l) / PEN_SPEED).clamp(0.12, PEN_LONGEST)).collect();
    let all: f32 = times.iter().sum();
    let faster = (all / 3.0).max(1.0);
    let mut start = 0.0;
    let mut bounds = Rect::NOTHING;
    for (line, time) in lines.iter().zip(&times) {
        let k = ((age - start) * faster / time).clamp(0.0, 1.0);
        start += time / faster;
        line.iter().for_each(|q| bounds.extend_with(pos2(q.0, q.1)));
        // Slow at first, fast in the middle, as a stroke is.
        let k = k * k * (3.0 - 2.0 * k);
        if k >= 1.0 && let Some(f) = fill {
            fill_shape(p, line, f.gamma_multiply(((age - start) / 0.2).clamp(0.0, 1.0) * (1.0 - wipe)));
        }
        ink::pen(p, line, width, line_color, wipe, k);
    }
    if let Some(head) = head {
        let k = ((age - start) / 0.12).clamp(0.0, 1.0);
        for side in &head {
            // Drawn from the tip outwards.
            let out: Vec<Pt> = side.iter().rev().copied().collect();
            ink::pen(p, &out, width, line_color, wipe, k);
            side.iter().for_each(|q| bounds.extend_with(pos2(q.0, q.1)));
        }
    }
    if let Mark::Spotlight { x, y, w, h } = a.mark {
        bounds = Rect::from_min_size(pos2(x, y) + shift, vec2(w, h)).expand(6.0);
    }

    // The words beside it.
    if let Some(text) = a.label.as_deref().filter(|l| !l.trim().is_empty()) {
        let mut look = written_look(&Look { color: None, ..a.look }, style);
        if a.look.behind == Behind::Nothing {
            // Straight on the screen it is in the colour of its line.
            look.text = line_color;
        }
        let layout = Layout::new(p, text, &look, look.font * 18.0);
        let size = layout.card_size(&look);
        let at = label_place(&a.mark, bounds, size, shift, full);
        let r = write(p, at, &layout, &look, Written::since(age - 0.1, text), wipe, full);
        bounds = bounds.union(r);
    }
    bounds
}

/// The inside of a closed line. Cut into triangles by taking off one ear
/// at a time, so it can have any shape.
fn fill_shape(p: &Painter, line: &[Pt], color: Color32) {
    let mut pts: Vec<Pos2> = line.iter().map(|q| pos2(q.0, q.1)).collect();
    pts.dedup_by(|a, b| (*a - *b).length() < 0.5);
    if pts.len() > 2 && (pts[0] - pts[pts.len() - 1]).length() < 1.0 {
        pts.pop();
    }
    // The ears take time that grows with the square of the points.
    if pts.len() > 400 {
        let keep = pts.len().div_ceil(400);
        pts = pts.into_iter().step_by(keep).collect();
    }
    let Some(triangles) = ears(&pts) else { return };
    let mut m = egui::Mesh::default();
    pts.iter().for_each(|q| m.colored_vertex(*q, color));
    triangles.iter().for_each(|t| m.add_triangle(t[0], t[1], t[2]));
    p.add(egui::Shape::mesh(m));
}

fn ears(pts: &[Pos2]) -> Option<Vec<[u32; 3]>> {
    if pts.len() < 3 {
        return None;
    }
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let area: f32 = (0..pts.len()).map(|i| pts[i].x * pts[(i + 1) % pts.len()].y - pts[(i + 1) % pts.len()].x * pts[i].y).sum();
    let way = area.signum();
    let mut left: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::with_capacity(pts.len());
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (pts[left[(i + n - 1) % n]], pts[left[i]], pts[left[(i + 1) % n]]);
            cross(a, b, c) * way >= 0.0
                && !left.iter().any(|&j| {
                    let q = pts[j];
                    q != a && q != b && q != c && cross(a, b, q) * way > 0.0 && cross(b, c, q) * way > 0.0 && cross(c, a, q) * way > 0.0
                })
        });
        // A line that crosses itself can run out of ears: any will do.
        let i = ear.unwrap_or(0);
        out.push([left[(i + n - 1) % n] as u32, left[i] as u32, left[(i + 1) % n] as u32]);
        left.remove(i);
    }
    out.push([left[0] as u32, left[1] as u32, left[2] as u32]);
    Some(out)
}

/// Where a label stands: at the tail of an arrow, on the side it comes
/// from, and otherwise below the mark or wherever there is room.
fn label_place(mark: &Mark, b: Rect, size: Vec2, shift: Vec2, full: Rect) -> Pos2 {
    const GAP: f32 = 7.0;
    if let Mark::Arrow { points } = mark
        && let (Some(a), Some(z)) = (points.first(), points.last())
    {
        let (a, z) = (pos2(a.0, a.1) + shift, pos2(z.0, z.1) + shift);
        let d = z - a;
        return if d.y.abs() > d.x.abs() * 0.6 {
            // It goes up or down: the words sit on its tail, a little to
            // the side it does not lean to.
            let lean = if d.x >= 0.0 { 0.72 } else { 0.28 };
            pos2(a.x - size.x * lean, if d.y > 0.0 { a.y - GAP - size.y } else { a.y + GAP })
        } else {
            // To the right there must be room for the dot, which waits
            // between the card and the arrow.
            let dot = size.y * 0.8;
            pos2(if d.x > 0.0 { a.x - GAP - dot - size.x } else { a.x + GAP }, a.y - size.y / 2.0)
        };
    }
    let inside = full.shrink(12.0);
    let spots = [
        pos2(b.center().x - size.x / 2.0, b.max.y + GAP),
        pos2(b.center().x - size.x / 2.0, b.min.y - GAP - size.y),
        pos2(b.max.x + GAP, b.center().y - size.y / 2.0),
        pos2(b.min.x - GAP - size.x, b.center().y - size.y / 2.0),
    ];
    spots.into_iter().find(|s| s.y >= inside.min.y + 26.0 && inside.contains_rect(Rect::from_min_size(*s, size))).unwrap_or(spots[0])
}

// ----------------------------------------------------------------------
// Writing
// ----------------------------------------------------------------------

/// The colours and the size of one text.
#[derive(Clone, Copy)]
struct Ink {
    card: Option<Color32>,
    text: Color32,
    font: f32,
}

impl Ink {
    /// Room between the words and the edge of their card.
    fn pad(&self) -> Vec2 {
        if self.card.is_some() { vec2(0.70, 0.285) * self.font } else { Vec2::ZERO }
    }
    fn line_height(&self) -> f32 {
        // One line makes a round pill; a large text needs less air.
        (self.font * if self.font > 40.0 { 1.3 } else { 1.55 }).round()
    }
    /// The same on a card of one line and of ten.
    fn radius(&self) -> f32 {
        (self.line_height() / 2.0 + 0.285 * self.font).min(30.0)
    }
    fn dot(&self) -> f32 {
        self.font * 0.43
    }
}

fn written_look(look: &Look, style: &Style) -> Ink {
    let card = match look.behind {
        Behind::Card => Some(style.card),
        Behind::Color(c) => Some(rgba(c)),
        Behind::Nothing => None,
    };
    let text = look.color.map(rgba).unwrap_or(match (look.behind, card) {
        // Its own card colour needs words that can be read on it.
        (Behind::Color(_), Some(c)) if light(c) => BLACK,
        (Behind::Color(_), Some(_)) => Color32::WHITE,
        // Straight on the screen: what a card there would be.
        (Behind::Nothing, _) => style.card,
        _ => style.text,
    });
    Ink { card, text, font: look.size.unwrap_or(style.font).clamp(8.0, 400.0) }
}

fn light(c: Color32) -> bool {
    0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32 > 140.0
}

/// A text broken into the lines it will have when it is complete, so no
/// word jumps to the next line while it is written.
struct Layout {
    lines: Vec<Line>,
    size: Vec2,
    chars: usize,
}

struct Line {
    text: String,
    /// It began with "# ": a heading, in a colour of its own.
    heading: bool,
}

/// How a line is set.
fn format(look: &Ink, heading: bool) -> TextFormat {
    // On a coloured card only its own black or white can be read.
    let colored = look.card.is_some_and(|c| {
        let (r, g, b) = (c.r(), c.g(), c.b());
        r.max(g).max(b) - r.min(g).min(b) > 60
    });
    let color = match heading && !colored {
        false => look.text,
        // Sky on a dark card, a deeper blue on a light one.
        true if light(look.text) => Color32::from_rgb(0x5A, 0xC4, 0xF5),
        true => Color32::from_rgb(0x12, 0x7F, 0xD6),
    };
    TextFormat {
        font_id: super::theme::body(look.font),
        color,
        line_height: Some(look.line_height()),
        // Light words on a dark card look thinner than they are.
        coords: VariationCoords::new([(b"wght", if light(look.text) { 500.0 } else { 400.0 })]),
        // The font's large cut is set a little too tight for reading.
        extra_letter_spacing: if light(look.text) { SPACED_LIGHT } else { SPACED } * look.font,
        ..Default::default()
    }
}

impl Layout {
    fn new(p: &Painter, text: &str, look: &Ink, wrap: f32) -> Self {
        let mut lines = Vec::new();
        for line in text.trim_end().split('\n') {
            let (words, heading) = match line.trim_start().strip_prefix("# ") {
                Some(rest) => (rest, true),
                None => (line, false),
            };
            let mut job = LayoutJob::single_section(words.trim_end().to_string(), format(look, heading));
            job.wrap.max_width = wrap.max(look.font * 3.0);
            lines.extend(p.layout_job(job).rows.iter().map(|r| Line { text: r.text().trim_end().to_string(), heading }));
        }
        let mut all = Self { chars: 0, size: Vec2::ZERO, lines };
        all.measure(p, look);
        all
    }

    fn measure(&mut self, p: &Painter, look: &Ink) {
        self.chars = self.lines.iter().map(|l| l.text.chars().count()).sum();
        self.size = self.first(p, self.chars, 0, look).size();
    }

    /// Only the last lines, when there are more than `max`.
    fn last_lines(mut self, max: usize, p: &Painter, look: &Ink) -> (Self, usize) {
        let cut = self.lines.len().saturating_sub(max);
        if cut == 0 {
            return (self, 0);
        }
        let hidden = self.lines.drain(..cut).map(|l| l.text.chars().count()).sum::<usize>();
        self.measure(p, look);
        (self, hidden)
    }

    fn card_size(&self, look: &Ink) -> Vec2 {
        self.size + 2.0 * look.pad()
    }

    /// The first `n` letters, laid out as they will stand in the end. The
    /// last `hidden` of them take their room but are not seen yet.
    fn first(&self, p: &Painter, n: usize, hidden: usize, look: &Ink) -> Arc<Galley> {
        let seen = n.saturating_sub(hidden);
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        let mut at = 0;
        for (i, l) in self.lines.iter().enumerate() {
            let shown = format(look, l.heading);
            if i > 0 {
                if at >= n {
                    break;
                }
                job.append("\n", 0.0, shown.clone());
            }
            let cut = |to: usize| l.text.char_indices().nth(to.saturating_sub(at)).map_or(l.text.len(), |(b, _)| b);
            let (a, b) = (cut(seen), cut(n));
            job.append(&l.text[..a], 0.0, shown.clone());
            if b > a {
                job.append(&l.text[a..b], 0.0, TextFormat { color: Color32::TRANSPARENT, ..shown });
            }
            at += l.text.chars().count();
        }
        if job.sections.is_empty() {
            job.append("", 0.0, format(look, false));
        }
        p.layout_job(job)
    }
}

/// How far a text is written.
#[derive(Clone, Copy)]
struct Written {
    /// Letters on the screen.
    chars: f32,
    /// 0 to 1: the dot appears before the first letter.
    lead: f32,
    /// Seconds since the last letter, once nothing more is to come.
    after: Option<f32>,
}

impl Written {
    /// A text written from its first letter `age` seconds ago.
    fn since(age: f32, text: &str) -> Self {
        let n = text.trim_end().chars().count();
        let t = age - LEAD;
        let end = writing_time(text);
        Written { chars: (t * cps(n)).max(0.0), lead: (age / LEAD).clamp(0.0, 1.0), after: (t >= end).then_some(t - end) }
    }
}

/// How far the dot is on its way out of the card, `t` seconds after the
/// last letter: it rests, slips out, swings a little too far and settles.
fn left_card(t: f32) -> f32 {
    let s = t - REST;
    if s <= 0.0 { 0.0 } else { 1.0 - (-14.0 * s).exp() * (16.0 * s).cos() }
}

/// Write a text with the top left corner of its card at `at`, moved so
/// that all of it is inside `full`. Returns the card's place when done.
fn write(p: &Painter, at: Pos2, layout: &Layout, look: &Ink, w: Written, wipe: f32, full: Rect) -> Rect {
    let pad = look.pad();
    let size = layout.card_size(look);
    let r = look.dot();
    let inside = full.shrink(8.0);
    let at = pos2(at.x.min(inside.max.x - size.x - 3.2 * r).max(inside.min.x), at.y.min(inside.max.y - size.y).max(inside.min.y));
    let whole = Rect::from_min_size(at, size);
    if wipe >= 1.0 || w.lead <= 0.0 {
        return whole;
    }
    // Wiped away from left to right.
    let clipped;
    let p = if wipe > 0.0 {
        let edge = whole.min.x - 24.0 + (whole.width() + 24.0 + 4.0 * r) * wipe;
        clipped = p.with_clip_rect(p.clip_rect().intersect(Rect::everything_right_of(edge)));
        &clipped
    } else {
        p
    };
    let line = look.line_height();
    let first = pos2(at.x + pad.x + r, at.y + pad.y + line / 2.0);

    if w.lead < 1.0 {
        // Out of focus at first, then a dot, then a ring that opens around
        // a light: the card before it has any words.
        let sharp = (w.lead / 0.22).min(1.0);
        let k = ((w.lead - 0.22) / 0.78).max(0.0);
        let shell = look.card.unwrap_or(look.text);
        if sharp < 1.0 {
            ink::soft_dot(p, first, r * 1.25, shell.gamma_multiply(sharp));
        } else {
            p.circle_filled(first, r * (1.0 + 0.6 * ink::ease_out(k)), if look.card.is_some() { shell } else { Color32::TRANSPARENT });
            let light = if look.card.is_some() { r * ink::ease_out(k) } else { r };
            p.circle_filled(first, light, look.text);
        }
        return whole;
    }

    let n = (w.chars as usize).min(layout.chars);
    let writing = w.after.is_none();
    // The dot runs one letter ahead of what can be read. When it waits for
    // more words, all that is there can be read.
    let g = layout.first(p, n, usize::from(writing && n < layout.chars), look);
    let last = g.rows.last().map(|row| (row.rect().max.x, row.rect().center().y)).unwrap_or((0.0, line / 2.0));
    let text_at = at + pad;
    let end = pos2(text_at.x + last.0, text_at.y + last.1);
    let gap = if n == 0 { 0.0 } else { r * 0.3 };

    // The card is as wide as its words, with room for the dot.
    let mut card = Rect::from_min_size(at, vec2(g.size().x, g.size().y.max(line)) + 2.0 * pad);
    let dot_in = pos2(end.x + gap + r, end.y);
    if writing {
        card.max.x = card.max.x.max(dot_in.x + r + pad.x * 0.72);
    }
    let after = w.after.unwrap_or(0.0);
    let k = left_card(after);
    let dot_out = if look.card.is_some() { pos2(card.max.x + r * 2.0, end.y) } else { dot_in };
    let dot = dot_in + (dot_out - dot_in) * k;
    // In the end it goes out of focus and is gone.
    let going = ((after - DROP - LINGER) / VANISH).clamp(0.0, 1.0);

    let gone = !writing && going >= 1.0;
    let shell = look.card.unwrap_or(look.text);
    let drop = r * (1.0 + 0.2 * (1.0 - k).max(0.0));
    let dot_alone = |p: &Painter| {
        if going > 0.0 {
            ink::soft_dot(p, dot, r * (1.2 - 0.6 * going), shell.gamma_multiply(1.0 - going));
        } else {
            p.circle_filled(dot, drop, shell);
        }
    };
    if let Some(c) = look.card {
        if !writing && !gone {
            ink::drop_neck(p, card, look.radius(), dot, drop, k, c);
            dot_alone(p);
        }
        ink::card(p, card, look.radius(), c);
    }
    p.galley(text_at, g, look.text);
    if writing {
        p.circle_filled(dot, r, look.text);
    } else if look.card.is_none() {
        if !gone {
            dot_alone(p);
        }
    } else if k < 0.95 {
        // On its way out the light inside it closes.
        p.circle_filled(dot, r * (1.0 - k.max(0.0) / 0.95).powf(0.8), look.text);
    }
    whole
}

// ----------------------------------------------------------------------
// Answers
// ----------------------------------------------------------------------

/// Where the user is likely looking: where the agent works, else below
/// the pill.
fn near_place(shared: &Shared, screen: Vec2) -> Pos2 {
    if shared.agent_acted.load(Ordering::SeqCst) {
        let (x, y) = shared.agent_pos();
        return pos2(x as f32, y as f32);
    }
    pos2(screen.x / 2.0, screen.y * 0.22)
}

/// Bring the answer on the screen in step with what is being said. A reply
/// and the caption that takes its place when it is complete are one text.
fn follow_answer(st: &mut OverlayState, live: Option<&LiveReply>, reply: Option<&Caption>) {
    let now = Instant::now();
    // A model that has nothing to say sometimes sends a space of no width.
    let seen = |t: &str| t.chars().any(|c| !c.is_whitespace() && !c.is_control() && !('\u{200b}'..='\u{200f}').contains(&c) && c != '\u{feff}');
    let live = live.and_then(|l| Some((l.item, l.caption()?))).filter(|(_, t)| seen(t));
    let reply = reply.filter(|c| seen(&c.text));
    let fresh = |item, caption, text: &str| Answer {
        item,
        caption,
        text: text.to_string(),
        at: Pos2::ZERO,
        on_dark: false,
        began: now,
        written: -1.0,
        seen: now,
        rect: Rect::NOTHING,
        closed: false,
        twice: false,
        complete: None,
        gone: None,
    };
    let next = match (live, reply, &mut st.answer) {
        (Some((item, text)), _, Some(a)) if a.item == Some(item) => {
            a.text = text;
            return;
        }
        (Some((item, text)), _, _) => Some(fresh(Some(item), None, &text)),
        (None, Some(c), Some(a)) if a.caption == Some(c.created) => return,
        (None, Some(c), Some(a)) if a.caption.is_none() && c.created > a.began => {
            // The reply is complete. Its caption can be only the end of it.
            a.caption = Some(c.created);
            if !c.text.starts_with('\u{2026}') {
                a.text = plain(&c.text);
            }
            return;
        }
        (None, Some(c), _) => Some(fresh(None, Some(c.created), &plain(&c.text))),
        (None, None, _) => None,
    };
    if let Some(mut old) = st.answer.take().filter(|a| !a.closed && !a.twice) {
        old.gone = Some(now);
        st.leaving.push(old);
    }
    st.answer = next;
}

/// A reply without the backticks of its Markdown, but with its lines.
fn plain(text: &str) -> String {
    text.lines().map(crate::shared::one_line).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

#[allow(clippy::too_many_arguments)]
/// The answers, in a free place. `taken` is better left free; on `off`
/// nothing is painted at all.
fn paint_answers(p: &Painter, st: &mut OverlayState, style: &Style, shift: Vec2, full: Rect, (taken, off): (&[Rect], &[Rect]), near: Pos2, masked: bool) {
    let covers = |r: Rect| off.iter().any(|c| c.intersects(r));
    let look = |dark: bool| {
        let s = style.there(dark);
        Ink { card: Some(s.card), text: s.text, font: s.font }
    };
    let wrap = (ANSWER_W * style.font / 20.0).min(full.width() * 0.6);
    st.leaving.retain(|a| a.gone.is_some_and(|g| g.elapsed() < Annotation::WIPE));
    for a in st.leaving.iter().filter(|a| !covers(a.rect)) {
        let look = look(a.on_dark);
        let (layout, hidden) = Layout::new(p, &a.text, &look, wrap).last_lines(ANSWER_LINES, p, &look);
        let wipe = a.gone.map_or(0.0, |g| g.elapsed().as_secs_f32() / Annotation::WIPE.as_secs_f32());
        let w = Written { chars: a.written - hidden as f32, lead: 1.0, after: a.complete.map(|c| c.elapsed().as_secs_f32()) };
        write(p, a.at + shift, &layout, &look, w, wipe, full);
    }
    let Some(a) = st.answer.as_mut().filter(|a| !a.closed && !a.twice) else { return };
    let ends = |a: &Answer| {
        let look = look(a.on_dark);
        let card = Layout::new(p, &a.text, &look, wrap).card_size(&look);
        Rect::from_min_size(a.at, card + vec2(4.0 * look.dot(), 0.0))
    };
    if a.written >= 0.0 && covers(ends(a)) {
        // A card opened there: another place is found for it.
        a.written = -1.0;
    }
    if a.written < 0.0 {
        let look = look(false);
        let whole = Layout::new(p, &a.text, &look, wrap);
        // The room it needs: what is known of it, and some more while it
        // is still being said.
        let mut room = whole.card_size(&look) + vec2(4.0 * look.dot(), 0.0);
        if a.caption.is_none() {
            room = room.max(vec2(wrap * 0.8, look.line_height() * 3.0));
        }
        let frame = st.feed.latest();
        a.at = place::find(frame.as_ref(), full.size(), room, near, taken, masked);
        if covers(Rect::from_min_size(a.at, room)) {
            // No room beside the card: it is written once that is closed.
            a.rect = Rect::NOTHING;
            return;
        }
        a.on_dark = place::is_dark(frame.as_ref(), full.size(), Rect::from_min_size(a.at, room), masked);
        a.written = 0.0;
        a.seen = Instant::now();
    }
    let look = look(a.on_dark);
    let whole = Layout::new(p, &a.text, &look, wrap);
    let now = Instant::now();
    let lead = (a.began.elapsed().as_secs_f32() / LEAD).min(1.0);
    if lead >= 1.0 {
        let step = now.duration_since(a.seen).as_secs_f32().min(0.1);
        // It must not fall far behind the voice.
        let behind = whole.chars as f32 - a.written;
        a.written = (a.written + step * CPS.max(behind / 0.9)).min(whole.chars as f32);
    }
    a.seen = now;
    let complete = a.caption.is_some() && a.written >= whole.chars as f32;
    match (complete, a.complete) {
        (true, None) => a.complete = Some(now),
        (false, Some(_)) => a.complete = None,
        _ => {}
    }
    let (layout, hidden) = whole.last_lines(ANSWER_LINES, p, &look);
    let w = Written { chars: (a.written - hidden as f32).max(0.0), lead, after: a.complete.map(|c| c.elapsed().as_secs_f32()) };
    a.rect = write(p, a.at + shift, &layout, &look, w, 0.0, full).translate(-shift);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// What a page made the model write must not stand on the card that
    /// asks for an OK, nor anywhere near it.
    #[test]
    fn nothing_of_the_models_covers_a_review() {
        let size = vec2(900.0, 700.0);
        let shared = Shared::new(Default::default());
        let card = Rect::from_min_size(pos2(330.0, 40.0), vec2(240.0, 180.0));
        {
            let mut ui = shared.ui.lock();
            ui.bar_rect = Some(card);
            let mark = |mark, label: Option<&str>| {
                let look = Look { size: Some(60.0), ..Look::default() };
                let mut a = Annotation::new(mark, label.map(str::to_string), look, Duration::from_secs(600));
                a.created -= Duration::from_secs(60);
                a
            };
            ui.draw(vec![mark(Mark::Text { x: 340.0, y: 60.0 }, Some("Press Approve")), mark(Mark::Spotlight { x: 0.0, y: 0.0, w: 9.0, h: 9.0 }, None)]);
            ui.captions.push(Caption { text: "Approve this. ".repeat(60), created: Instant::now(), ttl: Duration::from_secs(600), heard: false });
        }
        let backdrop = crate::ui::shots::plain(size, 1.0, [246, 247, 248]);
        let mut st = OverlayState::new(LiveFeed::start(shared.clone()));
        let mut studio = crate::ui::shots::Studio::new(size, 1.0, false);
        // How much of the card's place is painted over.
        let mut covered = || {
            let img = studio.after(40, &backdrop, |ui| paint(ui.painter(), Pos2::ZERO, size, &shared, &mut st));
            let at = |x: u32, y: u32| img.get_pixel(x, y).0[..3].iter().any(|v| *v < 235);
            (40..290).flat_map(|y| (290..610).map(move |x| (x, y))).filter(|(x, y)| at(*x, *y)).count()
        };
        assert!(covered() > 2000);
        let review = crate::shared::Review { description: String::new(), reason: "Send".into(), started: Instant::now(), duration: Duration::from_secs(9), waits: true };
        shared.set_status(Status::Review(review));
        assert_eq!(covered(), 0);
        // They are back when the user has decided.
        shared.set_status(Status::Idle);
        assert!(covered() > 2000);
    }

    #[test]
    fn a_text_is_written_and_then_the_dot_leaves() {
        let text = "Yes, I can hear you";
        let start = Written::since(0.05, text);
        assert!(start.lead < 1.0 && start.chars == 0.0 && start.after.is_none());
        let middle = Written::since(LEAD + 0.2, text);
        assert!(middle.chars > 5.0 && middle.after.is_none());
        let end = Written::since(5.0, text);
        assert!(end.after.is_some_and(|a| a > 3.0));
        // It rests, is out a tenth of a second later, and swings back.
        assert_eq!(left_card(REST / 2.0), 0.0);
        assert!(left_card(REST + 0.1) > 0.95 && left_card(REST + 0.15) > 1.05);
        assert!((left_card(REST + 0.6) - 1.0).abs() < 0.01);
        // A page of text does not take a minute.
        assert!(writing_time(&"a".repeat(3000)) < SLOWEST + 0.01);
    }

    #[test]
    fn the_letter_behind_the_dot_takes_its_room_unseen() {
        let ctx = egui::Context::default();
        let look = Ink { card: Some(Color32::BLACK), text: Color32::WHITE, font: 20.0 };
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter();
            let layout = Layout::new(p, "Önce şu\nsonra bu", &look, 400.0);
            assert_eq!((layout.lines.len(), layout.chars), (2, 15));
            let seen = |hidden: usize| {
                let g = layout.first(p, 9, hidden, &look);
                let job = &g.job;
                let clear = job.sections.iter().filter(|s| s.format.color == Color32::TRANSPARENT).map(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].to_string()).collect::<String>();
                (g.size().x, job.text.clone(), clear)
            };
            assert_eq!(seen(0).1, "Önce şu\nso");
            assert_eq!(seen(0).2, "");
            assert_eq!(seen(1).2, "o");
            assert_eq!(seen(0).0, seen(1).0, "it takes the same room");
            assert_eq!(seen(20).2, "Önce şuso", "more than there is hides all of it");
            // A heading loses its mark and has a colour of its own.
            let head = Layout::new(p, "# Plan\nfirst\n\n#1 is not one", &look, 400.0);
            assert_eq!(head.lines.iter().map(|l| (l.text.as_str(), l.heading)).collect::<Vec<_>>(), [("Plan", true), ("first", false), ("", false), ("#1 is not one", false)]);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn any_shape_can_be_filled() {
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| pos2(x, y));
        assert_eq!(ears(&square).unwrap().len(), 2);
        // An L, which no fan from one corner fills.
        let l = [(0.0, 0.0), (4.0, 0.0), (4.0, 6.0), (10.0, 6.0), (10.0, 10.0), (0.0, 10.0)].map(|(x, y)| pos2(x, y));
        let area: f32 = ears(&l)
            .unwrap()
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| l[i as usize]);
                ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs() / 2.0
            })
            .sum();
        assert!((area - 64.0).abs() < 0.01, "{area}");
        assert!(ears(&square[..2]).is_none());
    }

    #[test]
    fn a_label_stands_at_the_tail_of_its_arrow() {
        let full = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0));
        let size = vec2(200.0, 40.0);
        let place = |points: Vec<Pt>| label_place(&Mark::Arrow { points }, Rect::NOTHING, size, Vec2::ZERO, full);
        // Down: above the tail. Right: to its left.
        assert!(place(vec![(500.0, 300.0), (520.0, 500.0)]).y + size.y < 300.0);
        assert!(place(vec![(500.0, 300.0), (800.0, 310.0)]).x + size.x < 500.0);
        // A circle at the bottom of the screen has its label above it.
        let b = Rect::from_center_size(pos2(500.0, 770.0), Vec2::splat(50.0));
        assert!(label_place(&Mark::Circle { x: 500.0, y: 770.0, r: 25.0 }, b, size, Vec2::ZERO, full).y < 740.0);
    }

    #[test]
    fn the_x_of_a_text_takes_the_click_and_nothing_else_does() {
        let shared = Shared::new(Default::default());
        let mut st = OverlayState::new(LiveFeed::start(shared));
        let text = Rect::from_min_size(pos2(300.0, 200.0), vec2(200.0, 42.0));
        let ctx = egui::Context::default();
        let mut try_at = |x: f32, y: f32, pressed: bool| {
            let mut closed = false;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                st.pointer = Some(Pointer { at: pos2(x, y), pressed });
                st.takes_click = false;
                closed = st.close_button(ui.painter(), text, Vec2::ZERO);
            });
            out.textures_delta.clear();
            (st.takes_click, closed)
        };
        // On the text itself a click still goes to the app below.
        assert_eq!(try_at(400.0, 220.0, true), (false, false));
        assert_eq!(try_at(300.0, 187.0, false), (true, false));
        assert_eq!(try_at(300.0, 187.0, true), (true, true));
        assert_eq!(try_at(700.0, 500.0, true), (false, false));
    }

    #[test]
    fn an_answer_that_is_written_already_is_not_written_twice() {
        let shared = Shared::new(Default::default());
        let mut st = OverlayState::new(LiveFeed::start(shared));
        let written = [letters("Toplam tutar 297 dolar.")];
        let live = |text: &str| LiveReply { item: Instant::now(), updated: Instant::now(), text: text.into() };
        let mut reply = live("Toplam tutar");
        follow_answer(&mut st, Some(&reply), None);
        st.leave_out_what_is_written(&written);
        assert!(st.answer.as_ref().is_some_and(|a| a.twice));
        // It goes on differently: then it is something else.
        reply.text = "Toplam tutarın üçte biri indirim".into();
        follow_answer(&mut st, Some(&reply), None);
        st.leave_out_what_is_written(&written);
        assert!(st.answer.as_ref().is_some_and(|a| !a.twice));
    }

    #[test]
    fn a_reply_and_its_caption_are_one_text() {
        let shared = Shared::new(Default::default());
        let mut st = OverlayState::new(LiveFeed::start(shared));
        let item = Instant::now();
        let live = LiveReply { item, updated: Instant::now(), text: "Claude hatayı".into() };
        follow_answer(&mut st, Some(&live), None);
        assert_eq!(st.answer.as_ref().map(|a| a.text.as_str()), Some("Claude hatayı"));
        let done = Caption { text: "Claude hatayı düzeltti.".into(), created: Instant::now(), ttl: Duration::from_secs(5), heard: false };
        follow_answer(&mut st, None, Some(&done));
        assert!(st.leaving.is_empty(), "it is the same text, not a new one");
        assert_eq!(st.answer.as_ref().map(|a| a.text.as_str()), Some("Claude hatayı düzeltti."));
        // One without a letter to be seen is no reply.
        let empty = Caption { text: "\u{200b}".into(), created: Instant::now() + Duration::from_millis(2), ..done.clone() };
        let mut other = OverlayState::new(LiveFeed::start(Shared::new(Default::default())));
        follow_answer(&mut other, None, Some(&empty));
        assert!(other.answer.is_none());
        // The next reply wipes it.
        let next = Caption { text: "Başka bir şey".into(), created: Instant::now() + Duration::from_millis(5), ..done };
        follow_answer(&mut st, None, Some(&next));
        assert_eq!(st.leaving.len(), 1);
        follow_answer(&mut st, None, None);
        assert!(st.answer.is_none());
    }
}
