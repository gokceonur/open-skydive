//! Vector icons painted with egui shapes, plus the generated app icon.

use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

/// A small cloud with the pointer in it, as an avatar. `glow` (0 to 1)
/// makes it breathe.
pub fn orb(p: &Painter, center: Pos2, radius: f32, glow: f32) {
    let look = super::ink::Cloud { level: 0.0, vivid: 1.0, ink: 0.8, hover: glow, warn: 0.0 };
    super::ink::cloud(p, center, radius, 0.0, &look);
}

pub fn mic(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let w = size * 0.36;
    let h = size * 0.56;
    let body = Rect::from_center_size(c - vec2(0.0, size * 0.12), vec2(w, h));
    p.rect_filled(body, w / 2.0, color);
    let st = Stroke::new(size * 0.09, color);
    let r = size * 0.32;
    let cy = c.y - size * 0.05;
    let arc: Vec<Pos2> = (0..=16)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / 16.0);
            pos2(c.x + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    p.add(Shape::line(arc, st));
    p.line_segment([pos2(c.x, cy + r), pos2(c.x, c.y + size * 0.42)], st);
}

pub fn arrow_up(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.12, color);
    let top = c - vec2(0.0, size * 0.34);
    p.line_segment([c + vec2(0.0, size * 0.34), top], st);
    p.add(Shape::line(
        vec![top + vec2(-size * 0.28, size * 0.28), top, top + vec2(size * 0.28, size * 0.28)],
        st,
    ));
}

pub fn stop_square(p: &Painter, c: Pos2, size: f32, color: Color32) {
    p.rect_filled(Rect::from_center_size(c, vec2(size * 0.36, size * 0.36)), size * 0.06, color);
}

/// Two rounded bars.
pub fn pause(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let bar = vec2(size * 0.15, size * 0.46);
    for dx in [-size * 0.13, size * 0.13] {
        p.rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), bar), bar.x * 0.45, color);
    }
}

pub fn chevron(p: &Painter, c: Pos2, size: f32, color: Color32, up: bool) {
    let st = Stroke::new(size * 0.1, color);
    let d = if up { -1.0 } else { 1.0 };
    p.add(Shape::line(
        vec![
            c + vec2(-size * 0.25, -d * size * 0.12),
            c + vec2(0.0, d * size * 0.13),
            c + vec2(size * 0.25, -d * size * 0.12),
        ],
        st,
    ));
}

pub fn plus(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.09, color);
    p.line_segment([c - vec2(size * 0.3, 0.0), c + vec2(size * 0.3, 0.0)], st);
    p.line_segment([c - vec2(0.0, size * 0.3), c + vec2(0.0, size * 0.3)], st);
}

pub fn close(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.09, color);
    let d = size * 0.22;
    p.line_segment([c + vec2(-d, -d), c + vec2(d, d)], st);
    p.line_segment([c + vec2(-d, d), c + vec2(d, -d)], st);
}

/// Sidebar toggle: a rounded window with a left pane.
pub fn sidebar(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.08, color);
    let r = Rect::from_center_size(c, vec2(size * 0.72, size * 0.6));
    p.rect_stroke(r, size * 0.12, st, egui::StrokeKind::Middle);
    let x = r.left() + size * 0.25;
    p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], st);
}

/// New chat: a square with a pencil.
pub fn compose(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.08, color);
    let r = Rect::from_center_size(c + vec2(-size * 0.04, size * 0.04), vec2(size * 0.6, size * 0.6));
    p.add(Shape::line(
        vec![
            pos2(r.center().x, r.top()),
            pos2(r.left(), r.top()),
            pos2(r.left(), r.bottom()),
            pos2(r.right(), r.bottom()),
            pos2(r.right(), r.center().y),
        ],
        st,
    ));
    let a = c + vec2(size * 0.32, -size * 0.32);
    let b = c + vec2(-size * 0.02, size * 0.02);
    p.line_segment([a, b], Stroke::new(size * 0.11, color));
}

/// A small monitor with a pointer: "use the computer".
pub fn computer(p: &Painter, c: Pos2, size: f32, color: Color32) {
    let st = Stroke::new(size * 0.08, color);
    let r = Rect::from_center_size(c - vec2(0.0, size * 0.08), vec2(size * 0.72, size * 0.48));
    p.rect_stroke(r, size * 0.07, st, egui::StrokeKind::Middle);
    p.line_segment([pos2(c.x, r.bottom()), pos2(c.x, r.bottom() + size * 0.14)], st);
    p.line_segment(
        [pos2(c.x - size * 0.18, r.bottom() + size * 0.16), pos2(c.x + size * 0.18, r.bottom() + size * 0.16)],
        st,
    );
    super::ink::pointer(p, r.center() - vec2(size * 0.12, size * 0.13), size * 0.25, color);
}

/// A gear (settings).
pub fn gear(p: &Painter, c: Pos2, size: f32, color: Color32, bg: Color32) {
    let teeth = 8;
    let (ro, ri) = (size * 0.4, size * 0.29);
    let n = teeth * 4;
    let pts: Vec<Pos2> = (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * (i as f32 + 0.5) / n as f32;
            let r = if (i / 2) % 2 == 0 { ro } else { ri };
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(Shape::closed_line(pts, Stroke::new(size * 0.075, color)));
    p.circle_filled(c, size * 0.13, bg);
    p.circle_stroke(c, size * 0.13, Stroke::new(size * 0.075, color));
}
