//! What the app is painted with: the cloud with the pointer in it, the
//! agent's cursor, pen strokes and cards. Shapes only: what is shown when
//! is decided in `overlay` and `orb`.

use crate::sketch::{self, Pt};
use egui::{pos2, vec2, Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shadow, Shape, Stroke, Vec2};
use std::f32::consts::{PI, TAU};

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 0 below `a`, 1 above `b`, smooth in between. Also downwards (`a` > `b`).
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Starts fast and lands softly.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

type Rgb = [f32; 3];

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

fn rgba(c: Rgb, a: f32) -> Color32 {
    let a = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(c[0].clamp(0.0, 255.0) as u8, c[1].clamp(0.0, 255.0) as u8, c[2].clamp(0.0, 255.0) as u8, a)
}

/// Fill a shape that can be seen whole from `eye` (every line from there to
/// its outline stays inside). `color` gets each point of the outline.
fn fill_star(p: &Painter, eye: Pos2, outline: &[Pos2], color: impl Fn(Pos2) -> Color32) {
    let n = outline.len() as u32;
    let half = 0.5 / p.pixels_per_point();
    let mut m = Mesh::default();
    m.colored_vertex(eye, color(eye));
    for (i, q) in outline.iter().enumerate() {
        let a = outline[(i + outline.len() - 1) % outline.len()];
        let b = outline[(i + 1) % outline.len()];
        let d = (b - a).normalized();
        let out = vec2(d.y, -d.x) * half;
        m.colored_vertex(*q - out, color(*q));
        m.colored_vertex(*q + out, Color32::TRANSPARENT);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let (a, b) = (1 + 2 * i, 1 + 2 * j);
        m.add_triangle(0, a, b);
        m.add_triangle(a, a + 1, b + 1);
        m.add_triangle(a, b + 1, b);
    }
    p.add(Shape::mesh(m));
}

// ----------------------------------------------------------------------
// The pointer
// ----------------------------------------------------------------------

/// Radius of the pointer's three round corners, for a pointer 1 wide.
const TIP_R: f32 = 0.204;
/// Their centres: the tip, the right wing, the foot.
const TIPS: [Pt; 3] = [(0.204, 0.204), (0.796, 0.408), (0.40, 0.842)];

/// The outline of the pointer, clockwise from its tip's left side, for a
/// pointer `w` wide whose box begins at `min`. `grow` makes it that much
/// larger on every side.
fn pointer_outline(min: Pos2, w: f32, grow: f32) -> Vec<Pos2> {
    let at = |p: Pt| min + vec2(p.0, p.1) * w;
    let r = TIP_R * w + grow;
    let [tip, wing, foot] = TIPS.map(at);
    // Outward normals of the four sides, in degrees (y points down).
    let normal = |a: Pos2, b: Pos2| (-(b - a).x).atan2((b - a).y);
    let (top, left) = (normal(tip, wing), normal(foot, tip));
    let under = 68.8f32.to_radians();
    let inner = 16.9f32.to_radians();
    let mut out = Vec::with_capacity(48);
    let arc = |c: Pos2, from: f32, to: f32, out: &mut Vec<Pos2>| {
        let to = if to < from { to + TAU } else { to };
        let n = 12;
        out.extend((0..=n).map(|i| {
            let a = lerp(from, to, i as f32 / n as f32);
            c + vec2(a.cos(), a.sin()) * r
        }));
    };
    arc(tip, left, top, &mut out);
    arc(wing, top, under, &mut out);
    // The notch: a small round bay where the two inner sides meet.
    let (d1, d2) = (vec2(-under.sin(), under.cos()), vec2(-inner.sin(), inner.cos()));
    let a = wing + vec2(under.cos(), under.sin()) * r;
    let b = foot + vec2(inner.cos(), inner.sin()) * r;
    let cross = d1.x * d2.y - d1.y * d2.x;
    let k = ((b - a).x * d2.y - (b - a).y * d2.x) / cross;
    let corner = a + d1 * k;
    let bay = 0.055 * w + grow * 0.4;
    let (s, e) = (corner - d1 * bay, corner + d2 * bay);
    out.extend((0..=6).map(|i| {
        let t = i as f32 / 6.0;
        let u = 1.0 - t;
        pos2(
            u * u * s.x + 2.0 * u * t * corner.x + t * t * e.x,
            u * u * s.y + 2.0 * u * t * corner.y + t * t * e.y,
        )
    }));
    arc(foot, inner, left, &mut out);
    out
}

/// The pointer alone, in one colour, `w` wide with its box beginning at `min`.
pub fn pointer(p: &Painter, min: Pos2, w: f32, color: Color32) {
    fill_star(p, min + vec2(0.42, 0.44) * w, &pointer_outline(min, w, 0.0), |_| color);
}

/// Whether a point lies in the pointer's outline. For pictures made pixel
/// by pixel.
fn inside(outline: &[Pos2], q: Pos2) -> bool {
    let mut odd = false;
    let mut b = outline[outline.len() - 1];
    for &a in outline {
        if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
        b = a;
    }
    odd
}

/// Width of the agent's cursor in points.
pub const CURSOR_W: f32 = 14.7;

/// The agent's cursor: black with a white edge and a soft shadow, its tip
/// at `tip`. `press` (0 to 1) is how far it is pressed down by a click.
pub fn cursor(p: &Painter, tip: Pos2, press: f32) {
    let w = CURSOR_W * (1.0 - 0.16 * press);
    // The round tip begins a little inside the box around the pointer.
    let min = tip - vec2(0.06, 0.06) * w;
    let eye = |min: Pos2| min + vec2(0.42, 0.44) * w;
    // A blurred shadow: the same shape many times, each a little aside and
    // hardly to be seen.
    for (off, a) in [(0.7, 5), (1.7, 4), (2.8, 3)] {
        for i in 0..8 {
            let turn = i as f32 / 8.0 * TAU;
            let m = min + vec2(turn.cos() * off, 1.4 + turn.sin() * off);
            fill_star(p, eye(m), &pointer_outline(m, w, 0.9), |_| Color32::from_black_alpha(a));
        }
    }
    fill_star(p, eye(min), &pointer_outline(min, w, 1.35), |_| Color32::WHITE);
    fill_star(p, eye(min), &pointer_outline(min, w, 0.0), |_| Color32::BLACK);
}

// ----------------------------------------------------------------------
// The cloud
// ----------------------------------------------------------------------

/// How the cloud looks right now. All values go from 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cloud {
    /// The sound it hears or makes.
    pub level: f32,
    /// 1 is blue, 0 is grey and see-through.
    pub vivid: f32,
    /// How dark the pointer in it is.
    pub ink: f32,
    pub hover: f32,
    /// Amber instead of blue: it waits for the user's OK.
    pub warn: f32,
}

const LOBES: usize = 6;

/// How far the cloud reaches at an angle, for a cloud of radius 1: the
/// outer edge of six overlapping circles around the middle.
fn cloud_edge(angle: f32, t: f32, level: f32) -> f32 {
    let mut edge: f32 = 0.0;
    for i in 0..LOBES {
        let k = i as f32;
        // Each lobe breathes at its own pace, more so with sound.
        let own = (t * 1.1 + k * 2.4).sin() * 0.012 + level * 0.07 * (t * 6.5 + k * 1.9).sin();
        let (d, r) = (0.472 + own * 0.5, 0.516 + own);
        let a = angle - k * TAU / LOBES as f32;
        let across = d * a.sin();
        if across.abs() < r && a.cos() > -0.2 {
            edge = edge.max(d * a.cos() + (r * r - across * across).sqrt());
        }
    }
    edge
}

/// The colour of the cloud at (x, y), with the middle at 0 and the edge at
/// about 1. `depth` is how far that is from the edge.
fn cloud_color(x: f32, y: f32, depth: f32, look: &Cloud) -> Color32 {
    const TOP: Rgb = [104.0, 212.0, 249.0];
    const MID: Rgb = [68.0, 163.0, 251.0];
    const LOW: Rgb = [60.0, 140.0, 250.0];
    const DEEP: Rgb = [38.0, 112.0, 250.0];
    const RIM: Rgb = [174.0, 224.0, 250.0];
    let mut c = if y < 0.0 { mix(TOP, MID, smoothstep(-0.7, 0.0, y)) } else { mix(MID, LOW, smoothstep(0.0, 0.5, y)) };
    // Lighter to the left, a deep pool below the middle.
    c = mix(c, [120.0, 206.0, 252.0], 0.35 * smoothstep(-0.25, -0.85, x) * smoothstep(0.7, 0.0, y));
    let pool = ((x - 0.12).powi(2) + (y - 0.46).powi(2)).sqrt();
    c = mix(c, DEEP, 0.5 * smoothstep(0.62, 0.0, pool));
    // Light gathers along the edge, as in glass.
    c = mix(c, RIM, 0.86 * smoothstep(0.30, 0.045, depth));
    c = mix(c, [255.0; 3], 0.75 * smoothstep(0.06, 0.012, depth));
    if look.warn > 0.0 {
        let l = (c[0] * 0.3 + c[1] * 0.5 + c[2] * 0.2) / 255.0;
        c = mix(c, [255.0, 120.0 + 120.0 * l, 20.0 + 190.0 * (l - 0.45).max(0.0)], look.warn);
    }
    let grey = c[0] * 0.25 + c[1] * 0.45 + c[2] * 0.3;
    c = mix(mix([grey, grey, grey], [118.0, 156.0, 198.0], 0.45), c, look.vivid);
    rgba(c, lerp(0.72, 0.985, look.vivid))
}

/// The cloud with the pointer in it, `r` from its middle to its edge.
pub fn cloud(p: &Painter, c: Pos2, r: f32, t: f32, look: &Cloud) {
    const N: u32 = 132;
    // From the middle to the edge, closer together where the light changes.
    const RINGS: [f32; 15] = [0.22, 0.4, 0.54, 0.64, 0.72, 0.78, 0.83, 0.87, 0.9, 0.925, 0.945, 0.96, 0.975, 0.988, 1.0];
    let r = r * (1.0 + 0.012 * (t * 1.5).sin() + 0.05 * look.level + 0.035 * look.hover);
    let turned = -1.75 + t * 0.10;
    let edges: Vec<(Vec2, f32)> = (0..N)
        .map(|i| {
            let a = i as f32 / N as f32 * TAU;
            (vec2(a.cos(), a.sin()), cloud_edge(a - turned, t, look.level))
        })
        .collect();
    // Its shadow, darkest under the edge and gone a little outside.
    {
        const OUT: [(f32, f32); 6] = [(0.86, 1.0), (1.0, 0.78), (1.05, 0.5), (1.10, 0.25), (1.16, 0.08), (1.24, 0.0)];
        let at = c + vec2(0.0, r * 0.06);
        let mut m = Mesh::default();
        for (f, a) in OUT {
            for (d, e) in &edges {
                m.colored_vertex(at + *d * (e * r * f), Color32::from_rgba_unmultiplied(18, 44, 92, (a * 46.0) as u8));
            }
        }
        for ring in 0..OUT.len() as u32 - 1 {
            let (a, b) = (ring * N, (ring + 1) * N);
            for i in 0..N {
                let j = (i + 1) % N;
                m.add_triangle(a + i, b + i, b + j);
                m.add_triangle(a + i, b + j, a + j);
            }
        }
        p.add(Shape::mesh(m));
    }
    let half = 0.5 / p.pixels_per_point();
    let mut m = Mesh::default();
    m.colored_vertex(c, cloud_color(0.0, 0.0, 1.0, look));
    for f in RINGS {
        for (d, e) in &edges {
            let len = if f == 1.0 { e * r - half } else { e * r * f };
            let at = *d * (e * f);
            m.colored_vertex(c + *d * len, cloud_color(at.x, at.y, e * (1.0 - f), look));
        }
    }
    for (d, e) in &edges {
        m.colored_vertex(c + *d * (e * r + half), Color32::TRANSPARENT);
    }
    for i in 0..N {
        m.add_triangle(0, 1 + i, 1 + (i + 1) % N);
    }
    for ring in 0..RINGS.len() as u32 {
        let (a, b) = (1 + ring * N, 1 + (ring + 1) * N);
        for i in 0..N {
            let j = (i + 1) % N;
            m.add_triangle(a + i, b + i, b + j);
            m.add_triangle(a + i, b + j, a + j);
        }
    }
    p.add(Shape::mesh(m));
    // The pointer: deep blue, darker towards its foot.
    let w = r * 0.625;
    let min = c - vec2(0.47, 0.50) * w;
    let ink = lerp(0.36, 0.86, look.ink);
    fill_star(p, min + vec2(0.42, 0.44) * w, &pointer_outline(min, w, 0.0), |q| {
        let k = ((q.y - min.y) / w).clamp(0.0, 1.0);
        let blue = mix([6.0, 66.0, 110.0], [6.0, 22.0, 92.0], k);
        rgba(mix(blue, [84.0, 44.0, 4.0], look.warn), ink)
    });
}

/// The application icon: the cloud on a rounded, pale tile. Rendered pixel
/// by pixel, each from nine samples.
pub fn app_icon(size: u32) -> egui::IconData {
    let n = size as f32;
    let (margin, corner) = (n * 0.06, n * 0.205);
    let tile = Rect::from_min_max(Pos2::ZERO, pos2(n, n)).shrink(margin);
    let c = tile.center();
    let r = n * 0.345;
    let w = r * 0.74;
    let glyph = pointer_outline(c - vec2(0.47, 0.50) * w, w, 0.0);
    let look = Cloud { level: 0.0, vivid: 1.0, ink: 1.0, hover: 0.0, warn: 0.0 };
    // Colour and opacity at one point.
    let at = |q: Pos2| -> [f32; 4] {
        let d = (q - c).abs() - (tile.size() / 2.0 - Vec2::splat(corner));
        let out = vec2(d.x.max(0.0), d.y.max(0.0)).length() + d.x.max(d.y).min(0.0) - corner;
        if out > 0.0 {
            return [0.0; 4];
        }
        let down = (q.y - tile.min.y) / tile.height();
        let mut col = mix([233.0, 243.0, 254.0], [213.0, 224.0, 244.0], down);
        let v = (q - c) / r;
        let edge = cloud_edge(v.angle() + 1.75, 0.0, 0.0);
        let far = v.length();
        // The cloud's shadow on the tile.
        let low = (q - c - vec2(0.0, r * 0.045)) / r;
        let under = low.length() - cloud_edge(low.angle() + 1.75, 0.0, 0.0);
        col = mix(col, [120.0, 150.0, 205.0], 0.45 * smoothstep(0.09, -0.01, under));
        if far < edge {
            let on = cloud_color(v.x, v.y, edge - far, &look).to_srgba_unmultiplied();
            col = mix(col, [on[0] as f32, on[1] as f32, on[2] as f32], on[3] as f32 / 255.0);
        }
        if inside(&glyph, q) {
            let k = ((q.y - (c.y - 0.5 * w)) / w).clamp(0.0, 1.0);
            col = mix([4.0, 78.0, 118.0], [3.0, 8.0, 94.0], k);
        }
        [col[0], col[1], col[2], 255.0]
    };
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for i in 0..9 {
                let s = at(pos2(x as f32 + (i % 3) as f32 / 3.0 + 1.0 / 6.0, y as f32 + (i / 3) as f32 / 3.0 + 1.0 / 6.0));
                let a = s[3] / 255.0;
                (0..3).for_each(|k| sum[k] += s[k] * a);
                sum[3] += s[3];
            }
            let a = (sum[3] / 255.0).max(1e-3);
            rgba.extend([(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / 9.0) as u8]);
        }
    }
    egui::IconData { rgba, width: size, height: size }
}

// ----------------------------------------------------------------------
// Pen strokes
// ----------------------------------------------------------------------

/// A pen line. It begins a little thicker and gets thinner as the hand
/// speeds up. `from` and `to` (0 to 1) are the part that is there now.
pub fn pen(p: &Painter, line: &[Pt], width: f32, color: Color32, from: f32, to: f32) {
    let total = sketch::length(line);
    let pts = sketch::part(line, from, to);
    if pts.len() < 2 || color.a() == 0 {
        return;
    }
    let mut along = from.clamp(0.0, 1.0) * total;
    let press = |s: f32| width * (0.82 + 0.36 * (-s / 80.0).exp());
    // Pieces between sharp corners; a round dot joins them.
    let mut piece: Vec<(Pos2, f32)> = vec![(pos2(pts[0].0, pts[0].1), press(along))];
    for i in 1..pts.len() {
        along += sketch::dist(pts[i - 1], pts[i]);
        let at = pos2(pts[i].0, pts[i].1);
        piece.push((at, press(along)));
        let corner = i + 1 < pts.len() && sketch::turn(pts[i - 1], pts[i], pts[i + 1]) > 0.6;
        if corner {
            ribbon(p, &piece, color);
            piece = vec![(at, press(along))];
        }
    }
    ribbon(p, &piece, color);
}

fn ribbon(p: &Painter, pts: &[(Pos2, f32)], color: Color32) {
    let Some((first, last)) = pts.first().zip(pts.last()) else { return };
    p.circle_filled(first.0, first.1 / 2.0, color);
    p.circle_filled(last.0, last.1 / 2.0, color);
    if pts.len() < 2 {
        return;
    }
    let half = 0.5 / p.pixels_per_point();
    let mut m = Mesh::default();
    for (i, (q, w)) in pts.iter().enumerate() {
        let a = pts[i.saturating_sub(1)].0;
        let b = pts[(i + 1).min(pts.len() - 1)].0;
        let d = (b - a).normalized();
        let n = vec2(d.y, -d.x);
        let r = w / 2.0;
        for (off, c) in [(r + half, Color32::TRANSPARENT), (r - half, color), (half - r, color), (-r - half, Color32::TRANSPARENT)] {
            m.colored_vertex(*q + n * off, c);
        }
    }
    for i in 0..pts.len() as u32 - 1 {
        let (a, b) = (i * 4, i * 4 + 4);
        for k in 0..3 {
            m.add_triangle(a + k, a + k + 1, b + k + 1);
            m.add_triangle(a + k, b + k + 1, b + k);
        }
    }
    p.add(Shape::mesh(m));
}

/// The two strokes of an arrow's head at the end of `line`.
pub fn arrow_head(line: &[Pt], width: f32) -> Option<[Vec<Pt>; 2]> {
    let tip = *line.last()?;
    let len = (12.0 + 2.2 * width).min(sketch::length(line) * 0.45);
    // The direction it arrives in, taken over the length of the head.
    let back = line.iter().rev().find(|q| sketch::dist(**q, tip) >= len * 0.8).or(line.first())?;
    let a = (back.1 - tip.1).atan2(back.0 - tip.0);
    Some([0.58f32, -0.56].map(|off| {
        let b = a + off;
        vec![(tip.0 + len * b.cos(), tip.1 + len * b.sin()), tip]
    }))
}

// ----------------------------------------------------------------------
// Cards
// ----------------------------------------------------------------------

/// The outline of a box whose corners begin early and turn slowly, as the
/// system draws them. Where there is no room for that they are round.
fn soft_box(rect: Rect, radius: f32) -> Vec<Pos2> {
    let half = rect.size() / 2.0;
    let radius = radius.min(half.x).min(half.y);
    let reach = (radius * 1.25).min(half.x).min(half.y);
    // 2 is a circle; more is flatter in the middle of each side.
    let n = lerp(2.0, 2.6, ((reach / radius.max(0.01) - 1.0) / 0.25).clamp(0.0, 1.0));
    let mut out = Vec::with_capacity(4 * 17);
    for (corner, sx, sy) in [(rect.left_top(), 1.0, 1.0), (rect.right_top(), -1.0, 1.0), (rect.right_bottom(), -1.0, -1.0), (rect.left_bottom(), 1.0, -1.0)] {
        let side = (0..=16).map(|i| {
            let a = i as f32 / 16.0 * PI / 2.0;
            let (x, y) = (a.cos().abs().powf(2.0 / n), a.sin().abs().powf(2.0 / n));
            corner + vec2(sx * reach * (1.0 - x), sy * reach * (1.0 - y))
        });
        // All four go clockwise.
        if sx * sy > 0.0 { out.extend(side) } else { out.extend(side.collect::<Vec<_>>().into_iter().rev()) }
    }
    out.dedup_by(|a, b| (*a - *b).length() < 0.01);
    if out.len() > 1 && (out[0] - out[out.len() - 1]).length() < 0.01 {
        out.pop();
    }
    out
}

/// A dot out of focus: full in the middle, nothing at `r`.
pub fn soft_dot(p: &Painter, c: Pos2, r: f32, color: Color32) {
    const N: u32 = 36;
    const RINGS: [(f32, f32); 3] = [(0.45, 0.9), (0.75, 0.42), (1.0, 0.0)];
    let mut m = Mesh::default();
    m.colored_vertex(c, color);
    for (f, a) in RINGS {
        for i in 0..N {
            let turn = i as f32 / N as f32 * TAU;
            m.colored_vertex(c + vec2(turn.cos(), turn.sin()) * r * f, color.gamma_multiply(a));
        }
    }
    for i in 0..N {
        let j = (i + 1) % N;
        m.add_triangle(0, 1 + i, 1 + j);
        for ring in 0..RINGS.len() as u32 - 1 {
            let (a, b) = (1 + ring * N, 1 + (ring + 1) * N);
            m.add_triangle(a + i, b + i, b + j);
            m.add_triangle(a + i, b + j, a + j);
        }
    }
    p.add(Shape::mesh(m));
}

/// A plain card behind a text, with a soft shadow.
pub fn card(p: &Painter, rect: Rect, radius: f32, color: Color32) {
    let r = CornerRadius::same(radius.min(rect.height() / 2.0).min(rect.width() / 2.0).min(255.0) as u8);
    let shadow = Shadow { offset: [0, 3], blur: 16, spread: 0, color: Color32::from_black_alpha((color.a() as f32 * 0.10) as u8) };
    p.add(shadow.as_shape(rect, r));
    fill_star(p, rect.center(), &soft_box(rect, radius), |_| color);
}

/// The bridge between a card and the drop that leaves it on its right
/// side, as between two drops of water: at first the two share their
/// tangents, then it draws in, and then it breaks. `k` goes from 0 (the
/// drop is still at the edge) to 1 (it is out); `r` is the drop's radius.
pub fn drop_neck(p: &Painter, card: Rect, radius: f32, drop: Pos2, r: f32, k: f32, color: Color32) {
    if k >= 0.9 {
        return;
    }
    // The card ends in a circle at the drop's height.
    let r1 = radius.min(card.height() / 2.0);
    let c = pos2(card.max.x - r1, drop.y.clamp(card.min.y + r1, card.max.y - r1));
    let d = (drop - c).length().max(0.1);
    if d <= (r1 - r).abs() + 0.1 {
        return;
    }
    // How much of the common tangent is left.
    let v = lerp(1.0, 0.30, smoothstep(0.0, 0.8, k));
    let (u1, u2) = if d < r1 + r {
        let angle = |a: f32, b: f32| ((a * a + d * d - b * b) / (2.0 * a * d)).clamp(-1.0, 1.0).acos();
        (angle(r1, r), angle(r, r1))
    } else {
        (0.0, 0.0)
    };
    let tangent = ((r1 - r) / d).clamp(-1.0, 1.0).acos();
    let a1 = lerp(u1, tangent, v);
    let a2 = lerp(PI - u2, tangent, v);
    let turn = |a: f32| vec2(a.cos(), a.sin());
    let (from, to) = (turn(a1) * r1, (drop - c) + turn(a2) * r);
    let pull = ((from - to).length() / (r1 + r)).min(0.5 * 2.4) * (d * 2.0 / (r1 + r)).min(1.0);
    let (h1, h2) = (from + turn(a1 - PI / 2.0) * (r1 * pull * 0.6), to + turn(a2 + PI / 2.0) * (r * pull));
    let n = 16;
    let mut m = Mesh::default();
    let mut sides = [Vec::with_capacity(n + 1), Vec::with_capacity(n + 1)];
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let q = from * (u * u * u) + h1 * (3.0 * u * u * t) + h2 * (3.0 * u * t * t) + to * (t * t * t);
        for (side, at) in sides.iter_mut().zip([c + q, c + vec2(q.x, -q.y)]) {
            m.colored_vertex(at, color);
            side.push(at);
        }
    }
    // A thin line along both sides smooths their edges.
    let thin = 1.0 / p.pixels_per_point();
    sides.into_iter().for_each(|side| {
        p.add(Shape::line(side, Stroke::new(thin, color)));
    });
    for i in 0..n as u32 {
        let a = i * 2;
        m.add_triangle(a, a + 1, a + 3);
        m.add_triangle(a, a + 3, a + 2);
    }
    p.add(Shape::mesh(m));
}

/// A stop button: a black disc with a white rounded square.
pub fn stop_button(p: &Painter, c: Pos2, d: f32, disc: Color32, square: Color32) {
    p.circle_filled(c, d / 2.0, disc);
    let s = d * 0.38;
    p.rect_filled(Rect::from_center_size(c, Vec2::splat(s)), s * 0.22, square);
}

/// Four short bars that move with the sound.
pub fn sound_bars(p: &Painter, c: Pos2, level: f32, t: f32, color: Color32) {
    for i in 0..4 {
        let k = i as f32;
        let h = 3.0 + level * 9.0 * (0.55 + 0.45 * (t * 9.0 + k * 1.7).sin());
        let x = c.x + (k - 1.5) * 4.0;
        p.line_segment([pos2(x, c.y - h / 2.0 + 0.8), pos2(x, c.y + h / 2.0 - 0.8)], Stroke::new(1.6, color));
        p.circle_filled(pos2(x, c.y - h / 2.0 + 0.8), 0.8, color);
        p.circle_filled(pos2(x, c.y + h / 2.0 - 0.8), 0.8, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_can_be_filled_from_its_eye() {
        // `fill_star` needs an outline that goes once around the eye.
        for grow in [0.0, 0.9, 1.35] {
            let w = CURSOR_W;
            let o = pointer_outline(Pos2::ZERO, w, grow);
            let eye = pos2(0.42, 0.44) * w;
            let mut total = 0.0;
            for i in 0..o.len() {
                let (a, b) = (o[i] - eye, o[(i + 1) % o.len()] - eye);
                let step = (a.x * b.y - a.y * b.x).atan2(a.x * b.x + a.y * b.y);
                assert!(step > -0.001, "turns back at {i} with grow {grow}");
                total += step;
            }
            assert!((total - TAU).abs() < 0.01);
        }
    }

    #[test]
    fn icon_has_opaque_center_and_clear_corner() {
        let icon = app_icon(64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        let alpha = |x: usize, y: usize| icon.rgba[(y * 64 + x) * 4 + 3];
        assert_eq!(alpha(32, 32), 255);
        assert_eq!(alpha(0, 0), 0);
    }

    #[test]
    fn the_cloud_has_six_lobes() {
        let edge: Vec<f32> = (0..360).map(|d| cloud_edge((d as f32).to_radians(), 0.0, 0.0)).collect();
        let peaks = (0..360).filter(|&i| edge[i] > edge[(i + 359) % 360] && edge[i] >= edge[(i + 1) % 360]).count();
        assert_eq!(peaks, 6);
        assert!(edge.iter().all(|e| (0.82..1.04).contains(e)), "{:?}", edge.iter().cloned().fold(f32::MAX, f32::min));
    }

    #[test]
    fn an_arrow_head_points_where_the_line_goes() {
        let [a, b] = arrow_head(&[(0.0, 0.0), (100.0, 0.0)], 2.5).unwrap();
        assert_eq!((a[1], b[1]), ((100.0, 0.0), (100.0, 0.0)));
        // Both strokes come from behind, one from each side.
        assert!(a[0].0 < 100.0 && b[0].0 < 100.0);
        assert!(a[0].1 * b[0].1 < 0.0);
    }
}
