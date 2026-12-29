//! What the model writes and draws on the overlay: its tool calls, in its
//! own coordinates, turned into marks on the screen.

use crate::config::parse_hex_color;
use crate::shared::{reading_time, Annotation, Behind, FeedKind, Look, Mark, Picture, Shared};
use crate::tools::{ellipsize, Action, AnnotateKind, MarkSpec, TextSize};
use crate::ui::overlay::drawing_time;
use std::time::{Duration, Instant};

/// An answer that left the screen this long ago is still what "bigger" is
/// about.
const REMEMBERED: Duration = Duration::from_secs(60);
/// The model hears the user too and calls for the same change a moment
/// after the app made it.
const SAME_WISH: Duration = Duration::from_secs(12);

/// A picture is drawn in up to this many parts, outlines first, as long as
/// it has fewer strokes than `RICH`. A live model gives a dozen strokes in
/// one call and leaves it at that; asked for the details, it adds them.
const PARTS: u32 = 3;
const RICH: usize = 36;
/// A part that comes later than this belongs to another picture.
const SAME_PICTURE: Duration = Duration::from_secs(15);

/// How long a text or a drawing stays when the model doesn't say: until it
/// is cleared, by the user, by the model or by the next task.
const STAYS: Duration = Duration::from_secs(3600);

pub(super) struct Canvas<'a> {
    pub shared: &'a Shared,
    /// The main display, in points.
    pub screen: (f32, f32),
    /// What the model's coordinates run up to, across and down.
    pub units: (f64, f64),
}

impl Canvas<'_> {
    /// Carry out one of the overlay's actions. Returns what to tell the
    /// model.
    pub fn run(&self, action: &Action) -> String {
        match action {
            Action::Annotate { marks, seconds, left_out } => {
                if let Some(id) = self.written_again(marks) {
                    return format!("this text is on the screen already, id {id}, and bigger since the user asked. Nothing more to do");
                }
                let marks = &self.with_words_inside(&self.as_lines(marks));
                let mut picture = self.picture(marks);
                let anew = picture.is_some_and(|p| self.drawn_anew(p, marks));
                let first = self.put(marks, *seconds, picture.map(|p| p.middle));
                if let Some(p) = &mut picture {
                    p.first = if anew { Some(first) } else { p.first.or(Some(first)) };
                    p.body |= marks.iter().any(|m| m.body);
                    self.shared.ui.lock().picture = Some(*p);
                }
                let words = marks.iter().filter_map(|m| m.label.as_deref()).collect::<Vec<_>>().join(" \u{b7} ");
                let words = if words.is_empty() { words } else { format!(" \u{201c}{}\u{201d}", ellipsize(&words, 120)) };
                self.shared.push_feed(FeedKind::Action, format!("{}{words}", action.describe()));
                let there = match marks.len() {
                    1 => format!("on the screen, id {first}"),
                    n => format!("on the screen, ids {first} to {}", first + n as u64 - 1),
                };
                let there = if left_out.is_empty() { there } else { format!("{there}. Not drawn, send them again: {}", left_out.join("; ")) };
                // A model that begins again has no details to add: asked once
                // more it would draw a third one.
                match picture.filter(|_| !anew).and_then(next_part) {
                    Some(more) => format!("{there}. {more}"),
                    None => there,
                }
            }
            Action::ChangeOverlay { id, scale, to, color, text } => self.change(*id, *scale, *to, color.as_deref(), text.as_deref()),
            Action::ClearOverlay { id } => self.clear(*id),
            Action::SetOverlayStyle { background, text, accent, size } => self.restyle(background, text, accent, *size),
            _ => String::new(),
        }
    }

    /// A model that is asked for "bigger" writes the same text once more, on
    /// top of the one that is there. When the app has made that one bigger
    /// itself, its number comes back and nothing is to be written.
    /// Otherwise (another place, another colour) the old one makes room.
    fn written_again(&self, marks: &[MarkSpec]) -> Option<u64> {
        let resized = self.already_resized();
        let mut ui = self.shared.ui.lock();
        let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
        let there = |m: &MarkSpec| {
            let label = m.label.as_deref().map(plain).filter(|l| !l.is_empty() && m.kind == AnnotateKind::Text)?;
            ui.annotations
                .iter()
                .find(|a| a.gone.is_none() && matches!(a.mark, Mark::Text { .. }) && a.label.as_deref().map(plain).as_ref() == Some(&label))
                .map(|a| a.id)
        };
        let ids: Vec<u64> = marks.iter().map(there).collect::<Option<_>>()?;
        if resized {
            return ids.first().copied();
        }
        for id in ids {
            ui.wipe(Some(id));
        }
        None
    }

    /// A model colours in whatever it may, and says itself that this was
    /// asked for. A drawing is lines, unless the user's own words are about
    /// colouring in; the dots of eyes and buttons stay full.
    fn as_lines(&self, marks: &[MarkSpec]) -> Vec<MarkSpec> {
        let asked = marks.len() < 2 || crate::intent::colours_in(&self.shared.request.lock());
        let mut marks = marks.to_vec();
        for m in marks.iter_mut().filter(|m| !asked && !is_dot(m)) {
            // A pale area is a background, and no colour for a line.
            let fill = m.fill.take().filter(|f| paint(f).is_some_and(|c| c[..3].iter().any(|v| *v <= 200)));
            m.color = m.color.take().or(fill);
        }
        marks
    }

    /// The boxes of a diagram: their words stand inside, without a card and
    /// in the colour of the box, and each box has its own colour. A box
    /// around something that is on the screen (`annotate`, or a small one)
    /// keeps its words beside it.
    fn with_words_inside(&self, marks: &[MarkSpec]) -> Vec<MarkSpec> {
        const MARKERS: [&str; 4] = ["#1F8FEB", "#34C759", "#AF52DE", "#FF9500"];
        if marks.len() < 2 {
            return marks.to_vec();
        }
        let usual = self.shared.config.read().overlay.font_size;
        let plain = |l: &str| l.lines().map(|l| l.trim_start_matches("# ")).collect::<Vec<_>>().join("\n");
        let area = |words: &str, size: f32| {
            let wide = words.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
            (wide * size * 0.56, words.lines().count() as f32 * size * 1.55)
        };
        let size = |m: &MarkSpec| m.size.map_or(usual, |s| s as f32);
        // A line of this colour can be told from another box's.
        let line = |c: &Option<String>| c.clone().filter(|c| paint(c).is_some_and(|c| c[..3].iter().any(|v| *v < 200)));

        // Words broken into lines that fit into a box.
        let broken = |words: &str, size: f32, wide: f32| {
            let most = ((wide - 32.0) / (size * 0.56)).max(6.0) as usize;
            let mut lines: Vec<String> = Vec::new();
            for l in words.lines() {
                lines.push(String::new());
                for w in l.split_whitespace() {
                    let last = lines.last_mut().expect("pushed above");
                    if !last.is_empty() && last.chars().count() + 1 + w.chars().count() > most {
                        lines.push(w.to_string());
                    } else {
                        if !last.is_empty() {
                            last.push(' ');
                        }
                        last.push_str(w);
                    }
                }
            }
            lines.join("\n")
        };

        // Every box that is large enough for words: its corners, made longer
        // where its words need it, and its colour.
        let mut boxes: Vec<(usize, egui::Rect, Option<String>)> = Vec::new();
        for (i, m) in marks.iter().enumerate().filter(|(_, m)| m.kind == AnnotateKind::Box) {
            let Some([a, b, ..]) = m.lines.first().map(Vec::as_slice) else { continue };
            let (a, b) = (self.place(*a), self.place(*b));
            let mut rect = egui::Rect::from_two_pos(egui::pos2(a.0, a.1), egui::pos2(b.0, b.1));
            if rect.width() >= 120.0 && rect.height() >= 60.0 {
                let words = broken(&plain(m.label.as_deref().unwrap_or("")), size(m), rect.width());
                rect.max.y = rect.max.y.max(rect.min.y + area(&words, size(m)).1 + 24.0);
                boxes.push((i, rect, line(&m.color).or(line(&m.background))));
            }
        }
        let said = |m: &MarkSpec| m.kind == AnnotateKind::Text && m.background.is_none();
        let first = |m: &MarkSpec| m.lines.first().and_then(|l| l.first()).map(|p| self.place(*p)).map(|p| egui::pos2(p.0, p.1));
        let labelled = |r: &egui::Rect| marks.iter().any(|m| said(m) && first(m).is_some_and(|p| r.contains(p)));
        boxes.retain(|(i, r, _)| marks[*i].label.is_some() || labelled(r));
        for (n, b) in boxes.iter_mut().enumerate() {
            b.2.get_or_insert_with(|| MARKERS[n % MARKERS.len()].into());
        }

        let back = |at: egui::Pos2| ((at.x / self.screen.0) as f64 * self.units.0, (at.y / self.screen.1) as f64 * self.units.1);
        let inside = |at: egui::Pos2, words: String, size: Option<f64>, color: Option<String>| MarkSpec {
            kind: AnnotateKind::Text,
            lines: vec![vec![back(at)]],
            label: Some(words),
            size,
            color,
            background: Some("none".into()),
            ..Default::default()
        };
        let mut out = Vec::with_capacity(marks.len());
        for (i, m) in marks.iter().enumerate() {
            if let Some((_, r, color)) = boxes.iter().find(|b| b.0 == i) {
                out.push(MarkSpec { lines: vec![vec![back(r.min), back(r.max)]], label: None, background: None, color: color.clone(), ..m.clone() });
                if let Some(l) = &m.label {
                    // Its name in its colour, and what it says below that.
                    let words = plain(l);
                    let (name, rest) = words.split_once('\n').unwrap_or((&words, ""));
                    let name = broken(name, size(m), r.width());
                    let at = r.min + egui::vec2(16.0, 8.0);
                    let below = at + egui::vec2(0.0, area(&name, size(m)).1);
                    out.push(inside(at, name, m.size, color.clone()));
                    if !rest.trim().is_empty() {
                        out.push(inside(below, broken(rest, size(m), r.width()), m.size, None));
                    }
                }
                continue;
            }
            let home = first(m).filter(|_| said(m)).and_then(|p| Some((p, boxes.iter().find(|b| b.1.contains(p))?)));
            match (home, &m.label) {
                (Some((p, (_, r, color))), Some(l)) => {
                    // Moved in, as far as it would stand out.
                    let words = plain(l);
                    let (w, h) = area(&words, size(m));
                    let at = egui::pos2(p.x.min(r.max.x - 12.0 - w).max(r.min.x + 12.0), p.y.min(r.max.y - 6.0 - h).max(r.min.y + 6.0));
                    out.push(inside(at, words, m.size, line(&m.color).or(color.clone())));
                }
                _ => out.push(m.clone()),
            }
        }
        out
    }

    /// Whether these marks are a picture, or a further part of one: strokes
    /// for their own sake. Arrows and many texts make a diagram, or point at
    /// things on the screen.
    fn picture(&self, marks: &[MarkSpec]) -> Option<Picture> {
        let of = |k: AnnotateKind| marks.iter().filter(move |m| m.kind == k);
        // The line around a body stands for the strokes of all its limbs.
        let drawn: usize = of(AnnotateKind::Draw).map(|m| if m.body { 4 } else { m.lines.len() }).sum();
        let strokes = drawn + of(AnnotateKind::Circle).count() + of(AnnotateKind::Box).count();
        let points = of(AnnotateKind::Arrow).chain(of(AnnotateKind::Spotlight)).next().is_some();
        let area = marks.iter().flat_map(|m| m.lines.iter().flatten()).fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| {
            [a[0].min(p.0), a[1].min(p.1), a[2].max(p.0), a[3].max(p.1)]
        });
        let middle = (area[0] + area[2]) / 2.0;
        // What lies beside the picture is about something else.
        let on = |a: [f64; 4]| {
            let (dx, dy) = ((a[2] - a[0]) * 0.15, (a[3] - a[1]) * 0.15);
            let y = (area[1] + area[3]) / 2.0;
            (a[0] - dx..=a[2] + dx).contains(&middle) && (a[1] - dy..=a[3] + dy).contains(&y)
        };
        let mut ui = self.shared.ui.lock();
        let before = ui.picture.filter(|p| p.at.elapsed() < SAME_PICTURE && on(p.area));
        let own = drawn >= 1 && strokes >= 4 && !points && of(AnnotateKind::Text).count() * 3 <= marks.len();
        ui.picture = match before {
            _ if points || strokes == 0 => None,
            Some(p) => Some(Picture {
                at: Instant::now(),
                parts: p.parts + 1,
                strokes: p.strokes + strokes,
                area: [p.area[0].min(area[0]), p.area[1].min(area[1]), p.area[2].max(area[2]), p.area[3].max(area[3])],
                ..p
            }),
            None => own.then(|| Picture { at: Instant::now(), parts: 1, strokes, middle, area, first: None, body: false }),
        };
        ui.picture
    }

    /// Asked for the details, a model sometimes draws the whole picture
    /// again: the same person, or the same outlines at the same places. The
    /// new one is meant, so the old one goes. Returns whether it was so.
    fn drawn_anew(&self, picture: Picture, marks: &[MarkSpec]) -> bool {
        let Some(first) = picture.first else { return false };
        let mut ui = self.shared.ui.lock();
        let old = |a: &&Annotation| a.id >= first && a.gone.is_none();
        let same = |a: egui::Rect, b: egui::Rect| {
            let far = [a.min.x - b.min.x, a.min.y - b.min.y, a.max.x - b.max.x, a.max.y - b.max.y].into_iter().fold(0.0f32, |m, d| m.max(d.abs()));
            let size = a.size().max_elem();
            far < 0.08 * size
        };
        let new: Vec<egui::Rect> = marks
            .iter()
            .filter(|m| m.kind != AnnotateKind::Text)
            .map(|m| Annotation::new(self.mark(m, Some(picture.middle)), None, Look::default(), STAYS).bounds(20.0))
            .collect();
        // Half of its large lines, or more. A seam beside a seam is not the
        // same line drawn again.
        let large: Vec<egui::Rect> =
            ui.annotations.iter().filter(old).filter(|a| !matches!(a.mark, Mark::Text { .. })).map(|a| a.bounds(20.0)).filter(|r| r.size().max_elem() > 60.0).collect();
        let twice = large.iter().filter(|r| new.iter().any(|n| same(**r, *n))).count();
        let anew = (twice > 1 && twice * 2 >= large.len()) || (picture.body && marks.iter().any(|m| m.body));
        if anew {
            let ids: Vec<u64> = ui.annotations.iter().filter(old).map(|a| a.id).collect();
            ids.into_iter().for_each(|id| {
                ui.wipe(Some(id));
            });
        }
        anew
    }

    /// The user said something. When it is only that they want what is on
    /// the screen bigger or smaller, that happens at once, without the
    /// model. Returns whether it did.
    pub fn heard(&self, text: &str) -> bool {
        let Some(k) = crate::intent::size_wish(text) else {
            // A new sentence: a size in it is a wish of its own.
            if text.split_whitespace().count() > 1 {
                self.shared.ui.lock().resized = None;
            }
            return false;
        };
        let usual = self.shared.config.read().overlay.font_size;
        let mut ui = self.shared.ui.lock();
        let here = |a: &&Annotation| a.gone.is_none();
        let picture = ui.annotations.iter().filter(here).any(|a| !matches!(a.mark, Mark::Text { .. }));
        let written = ui.annotations.iter().filter(here).any(|a| a.label.is_some());
        let answered = ui.live_reply.is_some() || ui.captions.iter().any(|c| !c.heard);
        let gone = ui.last_answer.take_if(|(_, at)| at.elapsed() < REMEMBERED).filter(|_| !answered && !written && !picture);
        if !(picture || written || answered || gone.is_some()) {
            return false;
        }
        ui.resized = Some(Instant::now());
        // Whoever asks for it larger wants to go on looking at it.
        for a in ui.annotations.iter_mut().filter(|a| a.gone.is_none()) {
            a.ttl = a.ttl.max(a.created.elapsed() + Duration::from_secs(12));
        }
        if let Some(c) = ui.captions.iter_mut().rev().find(|c| !c.heard) {
            c.ttl = c.ttl.max(c.created.elapsed() + reading_time(&c.text));
        }
        if picture {
            ui.transform(None, k, None, usual, self.screen);
            drop(ui);
            self.shared.repaint();
            return true;
        }
        if let Some((text, _)) = gone {
            let ttl = reading_time(&text);
            ui.captions.push(crate::shared::Caption { text, created: Instant::now(), ttl, heard: false });
        }
        drop(ui);
        self.resize(TextSize::Times(k as f64));
        self.shared.repaint();
        true
    }

    /// The model asks for a size the app has just set by itself.
    fn already_resized(&self) -> bool {
        self.shared.ui.lock().resized.is_some_and(|t| t.elapsed() < SAME_WISH)
    }

    /// The text size from now on, also of what is on the screen. Returns
    /// the new one.
    fn resize(&self, size: TextSize) -> f32 {
        let (was, now) = {
            let mut cfg = self.shared.config.write();
            let was = cfg.overlay.font_size;
            let now = match size {
                TextSize::Points(p) => p as f32,
                TextSize::Times(k) => was * k as f32,
            };
            cfg.overlay.font_size = now.clamp(10.0, 160.0).round();
            if let Err(e) = cfg.save() {
                log::warn!("saving config: {e:#}");
            }
            (was, cfg.overlay.font_size)
        };
        // Texts with a size of their own grow with the others.
        for a in &mut self.shared.ui.lock().annotations {
            a.look.size = a.look.size.map(|s| s * now / was);
            a.rect = None;
        }
        now
    }

    /// A place in points. Unlike a click's it is not rounded to whole
    /// points, or a curve gets steps.
    fn place(&self, (x, y): (f64, f64)) -> (f32, f32) {
        // Far off the screen is off the screen: a model may send any number.
        let on = |v: f64, all: f32| if v.is_finite() { (v as f32 * all).clamp(-4.0 * all, 5.0 * all) } else { 0.0 };
        (on(x / self.units.0, self.screen.0), on(y / self.units.1, self.screen.1))
    }

    /// The same for a point of a picture whose middle is at `middle`. The
    /// model draws it as on square paper, but the screen is wider than it
    /// is high: a unit across is made as long as a unit down, or every
    /// wheel is an egg.
    fn place_in(&self, middle: Option<f64>, (x, y): (f64, f64)) -> (f32, f32) {
        let (wide, high) = (self.screen.0 as f64 / self.units.0, self.screen.1 as f64 / self.units.1);
        let x = middle.map_or(x, |m| m + (x - m) * high / wide);
        self.place((x, y))
    }

    /// Put marks on the overlay, one drawn after the other. Returns the
    /// number of the first.
    pub fn annotate(&self, marks: &[MarkSpec], seconds: Option<f64>) -> u64 {
        self.put(marks, seconds, None)
    }

    /// `annotate`, for a picture with its `middle` too.
    fn put(&self, marks: &[MarkSpec], seconds: Option<f64>, middle: Option<f64>) -> u64 {
        let several = marks.len() > 1;
        // A model gives a drawing ten seconds, and it is gone while the user
        // looks at it. How long is the user's to say.
        let timed = crate::intent::names_a_time(&self.shared.request.lock());
        let usual = Duration::from_secs_f32(self.shared.config.read().overlay.annotation_seconds.max(1.0));
        let now = Instant::now();
        // The next one begins when this is nearly done. A picture of many
        // strokes is drawn faster: nobody waits a minute for it.
        let hurry = (marks.len() as f32 / 14.0).max(1.0);
        let mut start = 0.0f32;
        let size = self.shared.config.read().overlay.font_size;
        let mut drawn: Vec<Annotation> = marks
            .iter()
            .map(|m| {
                let kept = several || matches!(m.kind, AnnotateKind::Text | AnnotateKind::Draw);
                let stay = match seconds.filter(|_| timed || !kept) {
                    Some(s) => Duration::from_secs_f64(s.clamp(1.0, 3600.0)),
                    None if kept => STAYS,
                    None => usual.max(reading_time(m.label.as_deref().unwrap_or(""))),
                };
                let mut look = look(m);
                if middle.is_some() && look.color.is_none() && m.kind != AnnotateKind::Text {
                    look.color = Some(marker(m));
                }
                let mut a = Annotation::new(self.mark(m, middle), m.label.clone(), look, stay);
                a.created = now + Duration::from_secs_f32(start);
                start += 0.7 * drawing_time(&a.mark, a.label.as_deref()) / hurry;
                a
            })
            .collect();
        stack(&mut drawn, size);
        let first = self.shared.ui.lock().draw(drawn);
        self.shared.repaint();
        first
    }

    /// Where on the screen a mark goes, and its shape.
    fn mark(&self, m: &MarkSpec, middle: Option<f64>) -> Mark {
        let lines: Vec<Vec<(f32, f32)>> = m.lines.iter().map(|l| l.iter().map(|p| self.place_in(middle, *p)).collect()).collect();
        let first = lines.first().cloned().unwrap_or_default();
        let (x, y) = first.first().copied().unwrap_or_default();
        let rect = |w: f32, h: f32| match first.get(1) {
            Some((x2, y2)) => (x.min(*x2), y.min(*y2), (x2 - x).abs().max(4.0), (y2 - y).abs().max(4.0)),
            None => (x - w / 2.0, y - h / 2.0, w, h),
        };
        match m.kind {
            AnnotateKind::Circle => {
                // A circle given by its box, or by its middle.
                if let Some((x2, y2)) = first.get(1).filter(|_| m.radius.is_none()) {
                    return Mark::Circle { x: (x + x2) / 2.0, y: (y + y2) / 2.0, r: ((x2 - x).hypot(y2 - y) / 2.0).max(4.0) };
                }
                let one = if middle.is_some() { self.place((0.0, 1.0)).1 } else { self.place((1.0, 0.0)).0 };
                Mark::Circle { x, y, r: m.radius.map_or(36.0, |r| r as f32 * one).clamp(4.0, 3000.0) }
            }
            AnnotateKind::Box => {
                let (x, y, w, h) = rect(80.0, 40.0);
                Mark::Box { x, y, w, h }
            }
            AnnotateKind::Spotlight => {
                let (x, y, w, h) = rect(160.0, 80.0);
                Mark::Spotlight { x, y, w, h }
            }
            AnnotateKind::Arrow if first.len() < 2 => Mark::Arrow { points: vec![(x - 70.0, y - 70.0), (x, y)] },
            AnnotateKind::Arrow => Mark::Arrow { points: first },
            AnnotateKind::Draw if m.exact => Mark::Path { lines: crate::sketch::dense(&lines) },
            AnnotateKind::Draw => Mark::Path { lines: crate::sketch::dense(&lines.iter().map(|l| crate::sketch::smooth(l)).collect::<Vec<_>>()) },
            AnnotateKind::Text => Mark::Text { x, y },
        }
    }

    /// Make what is there bigger or smaller, move it, or change its colour
    /// or its words.
    fn change(&self, id: Option<u64>, scale: Option<f64>, to: Option<(f64, f64)>, color: Option<&str>, text: Option<&str>) -> String {
        // Only the size: a move or a colour is a wish of its own.
        let scale = scale.filter(|_| !self.already_resized());
        if scale.is_none() && to.is_none() && color.is_none() && text.is_none() {
            return "done: the app has changed the size already, when the user asked".into();
        }
        let usual = self.shared.config.read().overlay.font_size;
        let color = color.and_then(paint);
        let mut ui = self.shared.ui.lock();
        let mut n = 0;
        if scale.is_some() || to.is_some() {
            let k = scale.unwrap_or(1.0).clamp(0.1, 10.0) as f32;
            n = ui.transform(id, k, to.map(|p| self.place(p)), usual, self.screen);
        }
        for a in ui.annotations.iter_mut().filter(|a| a.gone.is_none() && id.is_none_or(|id| a.id == id)) {
            if color.is_some() {
                a.look.color = color;
            }
            if let Some(t) = text.filter(|_| a.label.is_some()) {
                a.label = Some(t.to_string());
                a.rect = None;
            }
            // Whoever changes a mark is still using it.
            a.ttl = a.ttl.max(a.created.elapsed() + Duration::from_secs(12));
            if scale.is_none() && to.is_none() && (color.is_some() || text.is_some()) {
                n += 1;
            }
        }
        drop(ui);
        self.shared.repaint();
        match n {
            0 => "nothing you wrote or drew with annotate or draw is on the screen now: write or draw it again, as it should be".into(),
            1 => "changed".into(),
            n => format!("changed {n} marks"),
        }
    }

    fn clear(&self, id: Option<u64>) -> String {
        let n = {
            let mut ui = self.shared.ui.lock();
            if id.is_none() {
                // The answer goes too; what was heard is not the model's.
                ui.captions.retain(|c| c.heard);
            }
            ui.picture = None;
            ui.wipe(id)
        };
        self.shared.repaint();
        if n == 0 && id.is_some() { "there is no mark with this id on the screen".into() } else { "ok".into() }
    }

    /// The colours and the size of everything written from now on.
    fn restyle(&self, background: &Option<String>, text: &Option<String>, accent: &Option<String>, size: Option<TextSize>) -> String {
        let mut colors = 0;
        let grown = match size {
            Some(_) if self.already_resized() => Some(self.shared.config.read().overlay.font_size),
            Some(size) => Some(self.resize(size)),
            None => None,
        };
        {
            let mut cfg = self.shared.config.write();
            let o = &mut cfg.overlay;
            for (field, value) in [(&mut o.background, background), (&mut o.text, text), (&mut o.accent, accent)] {
                if let Some(c) = value.as_deref().and_then(paint) {
                    *field = crate::config::to_hex_color(c);
                    colors += 1;
                }
            }
            if colors > 0
                && let Err(e) = cfg.save()
            {
                log::warn!("saving config: {e:#}");
            }
        }
        self.shared.repaint();
        match grown {
            Some(size) if self.already_resized() => {
                format!("done: the app made the text on the screen bigger or smaller when the user asked, it is {size} points now. Don't write it again")
            }
            Some(size) => format!(
                "text is {size} points high from now on, also what is on the screen. What the user can no longer see has to be written again"
            ),
            None if colors > 0 => "overlay style updated".into(),
            None => "nothing changed: give text_size, or colours in hex like #1E293B".into(),
        }
    }
}

/// The lines of a list, each a text of its own: a model sets them closer
/// than their cards are high. Cards that would cover the one above move
/// down until they stand below it.
fn stack(marks: &mut [Annotation], usual: f32) {
    const GAP: f32 = 4.0;
    let mut above: Option<(f32, f32, f32)> = None;
    for a in marks {
        let Mark::Text { x, y } = &mut a.mark else { continue };
        if a.look.behind == Behind::Nothing {
            continue;
        }
        let lines = a.label.as_deref().map_or(1, |l| l.lines().count().max(1)) as f32;
        if let Some((left, top, bottom)) = above
            && (*x - left).abs() < 24.0
            && *y >= top
            && *y < bottom + GAP
        {
            *y = bottom + GAP;
        }
        above = Some((*x, *y, *y + crate::ui::overlay::card_height(a.look.size.unwrap_or(usual), lines)));
    }
}

/// What is still to be drawn of a picture, said to the model. None when it
/// is rich enough.
fn next_part(p: Picture) -> Option<String> {
    match p.parts {
        _ if p.strokes >= RICH => None,
        1 => Some(
            "These are the outlines, the picture is not finished. Call draw again now with only what is missing, in the same \
             coordinates and joined to what is there: inner lines, seams, spokes, straps, a face, clothes, whatever the real \
             thing has, 12 to 20 thinner strokes, with mirror where both sides are alike. No body or outline a second time. Then say done"
                .into(),
        ),
        p if p < PARTS => Some("Add the last details with one more draw, 8 to 15 thin strokes, if anything of the real thing is still missing. Then say done".into()),
        _ => None,
    }
}

/// Small enough to be a dot, and not an area.
fn is_dot(m: &MarkSpec) -> bool {
    const DOT: f64 = 26.0;
    let size = |v: fn(&(f64, f64)) -> f64| {
        let (a, b) = m.lines.iter().flatten().map(v).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
        b - a
    };
    match m.kind {
        AnnotateKind::Circle => m.radius.is_some_and(|r| 2.0 * r <= DOT),
        _ => size(|p| p.0) <= DOT && size(|p| p.1) <= DOT,
    }
}

/// The marker for a line of a picture that came without a colour: black for
/// the figure, grey for what is thin, blue for the rest.
fn marker(m: &MarkSpec) -> [u8; 4] {
    match m.width {
        _ if m.body => [0x11, 0x11, 0x11, 255],
        Some(w) if w >= 4.0 => [0x11, 0x11, 0x11, 255],
        Some(w) if w <= 2.0 => [0x8E, 0x8E, 0x93, 255],
        _ => [0x1F, 0x8F, 0xEB, 255],
    }
}

/// How a mark is to look, from what the model said.
fn look(m: &MarkSpec) -> Look {
    let behind = match m.background.as_deref().map(str::trim) {
        None | Some("") => Behind::Card,
        Some(b) if ["none", "transparent", "clear"].iter().any(|n| b.eq_ignore_ascii_case(n)) => Behind::Nothing,
        Some(b) => paint(b).map_or(Behind::Card, Behind::Color),
    };
    Look {
        color: m.color.as_deref().and_then(paint),
        fill: m.fill.as_deref().and_then(paint),
        behind,
        size: m.size.map(|s| (s as f32).clamp(8.0, 400.0)),
        // More than a marker makes is the width of the box, said in the
        // wrong place.
        width: m.width.filter(|w| *w <= 16.0 || matches!(m.kind, AnnotateKind::Draw)).map(|w| (w as f32).clamp(0.5, 60.0)),
    }
}

/// `#RRGGBB`, or the name of a colour: a model says "red" as often as
/// "#FF3B30".
fn paint(s: &str) -> Option<[u8; 4]> {
    let named = match s.trim().to_lowercase().as_str() {
        "black" => "#000000",
        "white" => "#FFFFFF",
        "gray" | "grey" => "#8E8E93",
        "red" => "#FF3B30",
        "orange" => "#FF9500",
        "yellow" => "#FACC15",
        "green" => "#34C759",
        "teal" | "cyan" | "turquoise" => "#30B0C7",
        "blue" => "#1F8FEB",
        "navy" => "#14365C",
        "purple" | "violet" | "magenta" => "#BF40D0",
        "pink" => "#FF4F9A",
        "brown" => "#A2714A",
        _ => return parse_hex_color(s),
    };
    parse_hex_color(named)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::ToolCall;
    use serde_json::json;

    fn run(shared: &Shared, name: &str, args: serde_json::Value) -> String {
        let canvas = Canvas { shared, screen: (2000.0, 1000.0), units: (1000.0, 1000.0) };
        let call = ToolCall { id: "1".into(), name: name.into(), args };
        canvas.run(&crate::tools::parse(&call).expect("a call that can be read").action)
    }

    #[test]
    fn text_goes_where_the_model_says_in_any_size() {
        let shared = Shared::new(Default::default());
        let said = run(&shared, "annotate", json!({"kind": "text", "x": 700, "y": 800, "label": "Merhaba", "size": 90}));
        assert_eq!(said, "on the screen, id 1");
        let ui = shared.ui.lock();
        assert_eq!(ui.annotations[0].mark, Mark::Text { x: 1400.0, y: 800.0 });
        assert_eq!(ui.annotations[0].look.size, Some(90.0));
        // Short words still stay long enough to be read.
        assert!(ui.annotations[0].ttl >= Duration::from_secs(8));
    }

    #[test]
    fn bigger_grows_what_is_there_and_keeps_it_on_the_screen() {
        let shared = Shared::new(Default::default());
        run(&shared, "annotate", json!({"kind": "text", "x": 900, "y": 900, "label": "Merhaba", "size": 40}));
        run(&shared, "annotate", json!({"kind": "circle", "x": 500, "y": 500, "radius": 50}));
        assert_eq!(run(&shared, "change_overlay", json!({"id": 1, "scale": 2})), "changed");
        {
            let ui = shared.ui.lock();
            assert_eq!(ui.annotations[0].look.size, Some(80.0));
            let b = ui.annotations[0].bounds(20.0);
            assert!(b.max.x <= 2000.0 && b.max.y <= 1000.0, "{b:?} is not on the screen");
            assert_eq!(ui.annotations[1].mark, Mark::Circle { x: 1000.0, y: 500.0, r: 100.0 }, "only the one with the id");
        }
        // All of it, as one drawing.
        assert_eq!(run(&shared, "change_overlay", json!({"scale": 0.5})), "changed 2 marks");
        assert!(matches!(shared.ui.lock().annotations[1].mark, Mark::Circle { r, .. } if r == 50.0));
        // Nothing there: the model is told to write it again.
        run(&shared, "clear_overlay", json!({}));
        assert!(run(&shared, "change_overlay", json!({"scale": 2})).contains("write or draw it again"));
    }

    fn wish(shared: &Shared, said: &str) -> bool {
        Canvas { shared, screen: (2000.0, 1000.0), units: (1000.0, 1000.0) }.heard(said)
    }

    #[test]
    fn bigger_is_heard_without_the_model() {
        let shared = Shared::new(Default::default());
        assert!(!wish(&shared, "Daha büyük"), "nothing of ours is there: it is about something else");
        shared.ui.lock().captions.push(crate::shared::Caption { text: "Toplam 297 dolar.".into(), created: Instant::now(), ttl: Duration::from_secs(5), heard: false });
        assert!(!wish(&shared, "Daha büyük bir ev bul"));
        assert!(wish(&shared, "Daha büyük"));
        assert_eq!(shared.config.read().overlay.font_size, 30.0);
        // The model heard it too: its call changes nothing more.
        assert!(run(&shared, "set_overlay_style", json!({"text_size": "bigger"})).contains("it is 30 points now"));
        assert!(run(&shared, "change_overlay", json!({"scale": 1.5})).starts_with("done"));
        assert_eq!(shared.config.read().overlay.font_size, 30.0);
        // An answer that is gone already comes back larger.
        {
            let mut ui = shared.ui.lock();
            ui.captions.clear();
            ui.last_answer = Some(("Toplam 297 dolar.".into(), Instant::now()));
        }
        assert!(wish(&shared, "Okuyamıyorum"));
        assert_eq!(shared.ui.lock().captions[0].text, "Toplam 297 dolar.");
        assert_eq!(shared.config.read().overlay.font_size, 45.0);
    }

    #[test]
    fn bigger_about_a_drawing_leaves_the_text_size() {
        let shared = Shared::new(Default::default());
        run(&shared, "annotate", json!({"kind": "circle", "x": 500, "y": 500, "radius": 50}));
        assert!(wish(&shared, "Daha büyük çiz"));
        assert!(matches!(shared.ui.lock().annotations[0].mark, Mark::Circle { r, .. } if (r - 150.0).abs() < 0.1));
        assert_eq!(shared.config.read().overlay.font_size, 20.0);
    }

    #[test]
    fn a_drawing_grows_up_to_the_edge_of_the_screen() {
        let shared = Shared::new(Default::default());
        run(&shared, "annotate", json!({"kind": "box", "x": 400, "x2": 600, "y": 200, "y2": 900}));
        for _ in 0..3 {
            assert!(wish(&shared, "Daha b\u{fc}y\u{fc}k \u{e7}iz"));
        }
        let Mark::Box { y, w, h, .. } = shared.ui.lock().annotations[0].mark else { panic!() };
        assert!((h - 976.0).abs() < 0.5 && (y - 12.0).abs() < 0.5, "{y} {h}");
        assert!((w / h - 400.0 / 700.0).abs() < 0.001, "and keeps its shape");
    }

    #[test]
    fn a_drawing_is_drawn_stroke_by_stroke() {
        let shared = Shared::new(Default::default());
        let said = run(
            &shared,
            "draw",
            json!({"items": [
                {"kind": "draw", "path": "M100 100 C 150 50, 250 50, 300 100", "color": "blue"},
                {"kind": "draw", "points": [[100, 100], [200, 300], [300, 100]], "color": "#8E8E93", "width": 1.5},
                {"kind": "text", "x": 180, "y": 320, "label": "Paraşüt", "background": "none"}
            ]}),
        );
        assert_eq!(said, "on the screen, ids 1 to 3");
        let ui = shared.ui.lock();
        assert!(ui.annotations.windows(2).all(|w| w[0].created < w[1].created));
        assert_eq!(ui.annotations[0].look.color, Some([0x1F, 0x8F, 0xEB, 255]));
        assert_eq!(ui.annotations[2].look.behind, Behind::Nothing);
        assert_eq!(ui.annotations[2].ttl, STAYS);
    }

    #[test]
    fn a_plain_picture_is_asked_for_its_details_and_a_diagram_is_not() {
        let shared = Shared::new(Default::default());
        let stroke = |n: usize| json!({"kind": "draw", "points": [[n, 1], [n, 50], [n + 9, 90]]});
        let picture = |n: usize| json!({"items": (0..n).map(stroke).collect::<Vec<_>>()});
        let details = |n: usize, y: usize| json!({"items": (0..n).map(|n| json!({"kind": "draw", "points": [[n, y], [n + 5, y + 20]]})).collect::<Vec<_>>()});
        assert!(run(&shared, "draw", picture(8)).contains("Call draw again"));
        assert!(run(&shared, "draw", details(9, 10)).contains("last details"));
        assert_eq!(run(&shared, "draw", details(9, 60)), "on the screen, ids 18 to 26", "three parts are enough");
        run(&shared, "clear_overlay", json!({}));
        assert!(!run(&shared, "draw", picture(40)).contains("draw again"), "rich from the start");
        run(&shared, "clear_overlay", json!({}));
        // Boxes with words and arrows between them are complete as they are.
        let text = json!({"kind": "text", "x": 1, "y": 1, "label": "Buhar"});
        let diagram = json!({"items": [text, text, stroke(1), stroke(2), stroke(3)]});
        assert!(!run(&shared, "draw", diagram).contains("draw again"));
        assert_eq!(run(&shared, "annotate", json!({"kind": "circle", "x": 5, "y": 5})), "on the screen, id 72");
    }

    #[test]
    fn a_wheel_in_a_picture_is_round_and_later_parts_fit_it() {
        let shared = Shared::new(Default::default());
        // The screen of these tests is twice as wide as it is high.
        let wheel = json!({"kind": "draw", "path": "M 200 500 A 100 100 0 1 1 400 500 A 100 100 0 1 1 200 500"});
        let bar = |x: f64| json!({"kind": "draw", "points": [[x, 500], [x, 300]]});
        run(&shared, "draw", json!({"items": [wheel, bar(300.0), bar(500.0), bar(600.0)]}));
        assert_eq!(shared.ui.lock().annotations[0].look.color, Some([0x1F, 0x8F, 0xEB, 255]), "a marker, not the yellow of a hint");
        // Its middle, at 400, stays where it was asked for.
        let size = |i: usize| shared.ui.lock().annotations[i].bounds(20.0);
        let r = size(0);
        assert!((r.width() - r.height()).abs() < 2.0 && (r.height() - 200.0).abs() < 2.0, "{r:?}");
        assert!((r.max.x - 800.0).abs() < 2.0, "{r:?}");
        // The hub comes in the second part and sits in the wheel.
        run(&shared, "draw", json!({"items": [{"kind": "circle", "x": 300, "y": 500, "radius": 10}]}));
        let hub = size(4);
        assert!((hub.center().x - r.center().x).abs() < 1.0 && (hub.width() - 20.0).abs() < 0.5, "{hub:?} in {r:?}");
        // A ring around a button beside the picture is no part of it.
        run(&shared, "annotate", json!({"kind": "circle", "x": 900, "y": 900}));
        assert!(matches!(shared.ui.lock().annotations[5].mark, Mark::Circle { x, .. } if x == 1800.0));
        // Arrows and words at things on the screen stay where they point.
        run(&shared, "clear_overlay", json!({}));
        let at = json!({"kind": "arrow", "points": [[100, 100], [900, 100]]});
        run(&shared, "draw", json!({"items": [at, bar(10.0), bar(20.0), bar(30.0), bar(40.0)]}));
        let ui = shared.ui.lock();
        assert_eq!(ui.annotations[6].mark, Mark::Arrow { points: vec![(200.0, 100.0), (1800.0, 100.0)] });
    }

    #[test]
    fn the_lines_of_a_list_do_not_cover_each_other() {
        let shared = Shared::new(Default::default());
        let line = |y: i32, label: &str| json!({"kind": "text", "label": label, "size": 28, "x": 650, "y": y});
        run(&shared, "draw", json!({"items": [line(280, "spor"), line(320, "market"), line(360, "kitap"), line(900, "uzakta")]}));
        let ui = shared.ui.lock();
        let y: Vec<f32> = ui.annotations.iter().map(|a| if let Mark::Text { y, .. } = a.mark { y } else { 0.0 }).collect();
        let high = crate::ui::overlay::card_height(28.0, 1.0);
        assert_eq!(y[0], 280.0);
        assert!(y[1] >= y[0] + high && y[2] >= y[1] + high, "{y:?}");
        assert_eq!(y[3], 900.0, "what has room stays");
    }

    /// What a live model did in a real call: asked for "bigger" it wrote the
    /// same text three times more, each in another size and place.
    #[test]
    fn bigger_leaves_one_text_and_not_four() {
        let shared = Shared::new(Default::default());
        let here = |shared: &Shared| -> Vec<(String, Option<f32>)> {
            shared.ui.lock().annotations.iter().filter(|a| a.gone.is_none()).map(|a| (a.label.clone().unwrap(), a.look.size)).collect()
        };
        let text = |size: i32, x: i32| json!({"kind": "text", "label": "\u{130}yi pazarlar", "size": size, "x": x, "y": 900});
        run(&shared, "annotate", text(36, 700));
        assert!(wish(&shared, "Daha b\u{fc}y\u{fc}k."));
        for call in [json!({"text_size": "bigger"}), json!({"text_size": "64"})] {
            assert!(run(&shared, "set_overlay_style", call).starts_with("done"));
        }
        assert!(run(&shared, "annotate", text(120, 550)).contains("already"));
        assert_eq!(here(&shared), vec![("\u{130}yi pazarlar".into(), Some(54.0))]);
        assert_eq!(shared.config.read().overlay.font_size, 30.0);
        // A size in the user's next sentence is done as it is said.
        assert!(!wish(&shared, "Alt\u{131}\u{15f} d\u{f6}rt punto olsun."));
        assert!(run(&shared, "set_overlay_style", json!({"text_size": "64"})).starts_with("text is 64"));
        // And the same text elsewhere is that text, moved.
        run(&shared, "annotate", text(40, 100));
        assert_eq!(here(&shared), vec![("\u{130}yi pazarlar".into(), Some(40.0))]);
        run(&shared, "annotate", json!({"kind": "text", "label": "G\u{fc}nayd\u{131}n", "x": 1, "y": 1}));
        assert_eq!(here(&shared).len(), 2);
    }

    /// Three calls of a live model for one skydiver, as they came: each has
    /// the whole picture, "for 10 seconds", and lines with x1 and y1.
    #[test]
    fn a_picture_that_is_drawn_again_replaces_the_first() {
        let calls: Vec<serde_json::Value> = serde_json::from_str(include_str!("testdata/skydiver-calls.json")).unwrap();
        let shared = Shared::new(Default::default());
        let here = |shared: &Shared| shared.ui.lock().annotations.iter().filter(|a| a.gone.is_none()).count();
        let said = run(&shared, "draw", calls[0].clone());
        assert!(!said.contains("Not drawn") && said.contains("not finished"), "{said}");
        assert_eq!(here(&shared), 5);
        assert!(!run(&shared, "draw", calls[1].clone()).contains("draw"), "it is not asked for a third one");
        assert_eq!(here(&shared), 6, "one person, and one canopy");
        run(&shared, "draw", calls[2].clone());
        assert_eq!(here(&shared), 10, "with the cords of both sides");
        assert!(shared.ui.lock().annotations.iter().all(|a| a.ttl == STAYS));
        if std::env::var_os("OPEN_SKYDIVE_SHOTS").is_some() {
            let backdrop = image::RgbaImage::from_pixel(4000, 2000, image::Rgba([244, 245, 247, 255]));
            shared.ui.lock().annotations.iter_mut().for_each(|a| a.created -= Duration::from_secs(30));
            crate::ui::shots::save_overlay(&shared, &backdrop, egui::vec2(2000.0, 1000.0), "skydiver-replayed.png");
            return;
        }
        // What is added to it leaves it there.
        let face = json!({"kind": "draw", "points": [[490, 535], [500, 540], [510, 535]]});
        run(&shared, "draw", json!({"items": [face, {"kind": "circle", "x": 490, "y": 525, "radius": 3}]}));
        assert_eq!(here(&shared), 12);
        // The user's own words about the time count.
        *shared.request.lock() = "On saniyeli\u{11f}ine bir not yaz".into();
        run(&shared, "annotate", json!({"kind": "text", "label": "Not", "x": 1, "y": 1, "seconds": 10}));
        assert_eq!(shared.ui.lock().annotations.last().unwrap().ttl, Duration::from_secs(10));
    }

    #[test]
    fn areas_are_filled_only_when_the_user_asks_for_it() {
        let items = || json!({"items": [
            {"kind": "circle", "x": 500, "y": 300, "radius": 40, "fill": "#FF9500"},
            {"kind": "circle", "x": 490, "y": 295, "radius": 4, "fill": "#111111"},
        ]});
        let looks = |said: &str| {
            let shared = Shared::new(Default::default());
            *shared.request.lock() = said.to_string();
            run(&shared, "draw", items());
            let ui = shared.ui.lock();
            (ui.annotations[0].look.fill, ui.annotations[0].look.color, ui.annotations[1].look.fill)
        };
        let (orange, black) = (Some([0xFF, 0x95, 0, 255]), Some([0x11, 0x11, 0x11, 255]));
        assert_eq!(looks("Bana bir y\u{fc}z \u{e7}iz"), (None, orange, black));
        assert_eq!(looks("Renkli bir y\u{fc}z \u{e7}iz").0, orange);
    }

    /// As a live model draws "explain it in three boxes".
    #[test]
    fn the_boxes_of_a_diagram_have_their_words_inside() {
        let shared = Shared::new(Default::default());
        let one = |x: i32, color: &str, label: &str| json!({"kind": "box", "x": x, "x2": x + 250, "y": 400, "y2": 600, "color": "#FFFFFF", "background": color, "size": 32, "label": label});
        let small = json!({"kind": "box", "x": 10, "x2": 30, "y": 10, "y2": 20, "label": "Save"});
        let said = run(&shared, "draw", json!({"items": [one(100, "#1F8FEB", "# Sor"), one(400, "#34C759", "# \u{c7}al\u{131}\u{15f}\u{131}r"), small]}));
        assert_eq!(said, "on the screen, ids 1 to 5");
        let ui = shared.ui.lock();
        let a = &ui.annotations;
        assert_eq!((a[0].label.as_deref(), a[0].look.color), (None, Some([0x1F, 0x8F, 0xEB, 255])));
        assert!(matches!(a[1].mark, Mark::Text { x, y } if (x - 216.0).abs() < 0.1 && (y - 408.0).abs() < 0.1));
        assert_eq!((a[1].label.as_deref(), a[1].look.color, a[1].look.behind), (Some("Sor"), Some([0x1F, 0x8F, 0xEB, 255]), Behind::Nothing));
        assert_eq!(a[4].label.as_deref(), Some("Save"), "around a button they stay beside it");
        drop(ui);
        // More words than fit: they are broken, and the box gets longer. A
        // width of 250 is not the marker's.
        let shared = Shared::new(Default::default());
        let long = json!({"kind": "box", "x": 150, "x2": 270, "y": 350, "y2": 420, "width": 250, "label": "# Sor\nKullan\u{131}c\u{131} ne istedi\u{11f}ini s\u{f6}yler ve bekler."});
        run(&shared, "draw", json!({"items": [long, small]}));
        let ui = shared.ui.lock();
        let a = &ui.annotations;
        assert_eq!((a[1].label.as_deref(), a[0].look.width, a[2].look.color), (Some("Sor"), None, None));
        assert!(a[2].label.as_deref().unwrap().lines().count() >= 2, "{:?}", a[2].label);
        assert!(matches!(a[0].mark, Mark::Box { h, w, .. } if h > 100.0 && (w - 240.0).abs() < 0.1), "{:?}", a[0].mark);
        drop(ui);
        // Words given on their own, too far to the right, and no colours.
        let shared = Shared::new(Default::default());
        let bare = |x: i32| json!({"kind": "box", "x": x, "x2": x + 200, "y": 350, "y2": 550, "fill": "#F0F4F8"});
        let word = json!({"kind": "text", "label": "\u{c7}al\u{131}\u{15f}\u{131}r", "size": 32, "x": 590, "y": 540});
        run(&shared, "draw", json!({"items": [bare(150), json!({"kind": "text", "label": "Sor", "x": 170, "y": 400}), bare(400), word]}));
        let ui = shared.ui.lock();
        let a = &ui.annotations;
        assert_eq!((a[0].look.color, a[2].look.color), (Some([0x1F, 0x8F, 0xEB, 255]), Some([0x34, 0xC7, 0x59, 255])));
        assert_eq!((a[3].look.color, a[3].look.behind), (a[2].look.color, Behind::Nothing));
        assert!(matches!(a[3].mark, Mark::Text { x, y } if x > 800.0 && x < 1090.0 && y < 500.0), "{:?}", a[3].mark);
    }

    #[test]
    fn only_the_named_mark_is_cleared() {
        let shared = Shared::new(Default::default());
        for x in [100, 200] {
            run(&shared, "annotate", json!({"kind": "circle", "x": x, "y": 100}));
        }
        assert_eq!(run(&shared, "clear_overlay", json!({"id": 1})), "ok");
        assert!(run(&shared, "clear_overlay", json!({"id": 9})).starts_with("there is no mark"));
        let ui = shared.ui.lock();
        assert!(ui.annotations[0].gone.is_some() && ui.annotations[1].gone.is_none());
    }
}

/// Asks the real live model to write and draw, carries out what it calls
/// on an overlay without a window, and saves what a user would see. Nothing
/// is clicked or typed.
///
/// ```sh
/// OPEN_SKYDIVE_SHOTS=/tmp/shots PROBE_REQUESTS="write hello on the right|bigger" \
///   cargo test --release draw_probe -- --ignored --nocapture
/// ```
#[cfg(test)]
mod draw_probe {
    use super::*;
    use crate::realtime::{self, Input, Output};
    use egui::vec2;

    #[test]
    #[ignore = "talks to the live model; needs the realtime key"]
    fn draw_probe() {
        let cfg = crate::config::Config::load().expect("config");
        let (w, h) = (1470, 956);
        let space = crate::config::CoordinateSpace::Normalized1000;
        let (system, specs) = super::super::live::setup(&cfg, (w, h), (1280, 832), space);
        let backdrop = match std::env::var("PROBE_FRAME") {
            Ok(path) => image::open(path).expect("PROBE_FRAME").to_rgba8(),
            Err(_) => crate::ui::shots::plain(vec2(w as f32, h as f32), 2.0, [247, 247, 248]),
        };
        let backdrop = image::imageops::resize(&backdrop, w as u32 * 2, h as u32 * 2, image::imageops::FilterType::Triangle);
        let frame = crate::capture::encode_frame(&backdrop, 1280, 80);
        let requests = std::env::var("PROBE_REQUESTS").unwrap_or_else(|_| "Ekranın sağ altına büyük harflerle MERHABA yaz|Daha büyük".into());
        let name = std::env::var("PROBE_NAME").unwrap_or_else(|_| "probe".into());

        let shared = Shared::new(cfg.clone());
        let canvas = Canvas { shared: &shared, screen: (w as f32, h as f32), units: (1000.0, 1000.0) };
        let (tx, rx) = realtime::connect(&cfg.realtime, &system, &specs).expect("connect");
        for (i, request) in requests.split('|').enumerate() {
            println!("\n> {request}");
            if canvas.heard(request) {
                println!("  (the app did it at once)");
            }
            let _ = tx.send(Input::Frame(frame.jpeg.to_vec()));
            let _ = tx.send(Input::Text(request.into()));
            let asked = Instant::now();
            let mut quiet = Instant::now();
            let mut said = String::new();
            while asked.elapsed() < Duration::from_secs(45) && quiet.elapsed() < Duration::from_secs(5) {
                let Ok(out) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
                quiet = Instant::now();
                match out {
                    Output::ToolCall(call) => {
                        let shown: String = call.args.to_string().chars().take(600).collect();
                        println!("  {:.1}s {} {shown}", asked.elapsed().as_secs_f32(), call.name);
                        let output = match crate::tools::parse(&call).map(|p| p.action) {
                            Err(e) => format!("error: {e:#}"),
                            Ok(Action::Say { text, at: Some(at), size }) => {
                                let m = MarkSpec { kind: AnnotateKind::Text, lines: vec![vec![at]], label: Some(text), size, ..Default::default() };
                                canvas.annotate(&[m], None);
                                "shown to the user".into()
                            }
                            Ok(action) => Some(canvas.run(&action)).filter(|s| !s.is_empty()).unwrap_or_else(|| "ok".into()),
                        };
                        println!("       -> {output}");
                        let _ = tx.send(Input::ToolResult { call_id: call.id, name: call.name, output });
                    }
                    Output::ModelTranscript { text, done: true } => said = text,
                    Output::ModelTranscript { text, done: false } => said.push_str(&text),
                    Output::Error(e) => panic!("realtime error: {e}"),
                    Output::Closed => break,
                    _ => {}
                }
            }
            println!("  said: {said:?}");
            // In a silent call the answer is written on the screen.
            shared.ui.lock().captions = vec![crate::shared::Caption {
                text: said.trim().to_string(),
                created: Instant::now(),
                ttl: Duration::from_secs(60),
                heard: false,
            }];
            // As it is when all of it is drawn.
            {
                let mut ui = shared.ui.lock();
                ui.annotations.retain(|a| a.gone.is_none());
                for a in &mut ui.annotations {
                    a.created = Instant::now() - Duration::from_secs(20);
                }
            }
            crate::ui::shots::save_overlay(&shared, &backdrop, vec2(w as f32, h as f32), &format!("{name}-{}.png", i + 1));
        }
        let _ = tx.send(Input::Close);
    }
}
