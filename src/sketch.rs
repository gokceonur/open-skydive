//! The lines the overlay draws, as plain geometry: SVG path data read into
//! points, points joined into a smooth hand-drawn line, and the part of a
//! line that is drawn so far. No colours and no painting here (see
//! `ui::overlay`).

pub type Pt = (f32, f32);

/// How many points one curve of a path becomes.
const CURVE_STEPS: usize = 56;
/// A drawing longer than this is cut: a model that repeats itself must not
/// stall the overlay.
pub const MAX_POINTS: usize = 6000;

/// Read SVG path data ("M 10 10 C 20 20, 40 20, 50 10 Z") into lines. Knows
/// every command (M L H V C S Q T A Z), in both cases. What follows a
/// mistake is left out, as browsers do.
pub fn svg_path(d: &str) -> Vec<Vec<(f64, f64)>> {
    let mut out: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut line: Vec<(f64, f64)> = Vec::new();
    let mut r = Reader { s: d.as_bytes(), i: 0 };
    let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
    // The last control point, for the short curves S and T.
    let mut ctrl: Option<((f64, f64), u8)> = None;
    let mut cmd = b' ';
    let mut total = 0;
    while total < MAX_POINTS {
        match r.command() {
            Some(c) => cmd = c,
            None if r.at_end() => break,
            // More numbers after a complete command repeat it; after a
            // move they are lines.
            None => match cmd {
                b'M' => cmd = b'L',
                b'm' => cmd = b'l',
                b'Z' | b'z' | b' ' => break,
                _ => {}
            },
        }
        let rel = cmd.is_ascii_lowercase();
        let off = |p: (f64, f64)| if rel { (p.0 + at.0, p.1 + at.1) } else { p };
        let kind = cmd.to_ascii_uppercase();
        let before = line.len();
        if kind != b'M' && kind != b'Z' && line.is_empty() {
            line.push(at);
        }
        let mut next_ctrl = None;
        match kind {
            b'M' => {
                let Some(p) = r.pair() else { break };
                if line.len() > 1 {
                    out.push(std::mem::take(&mut line));
                }
                line.clear();
                at = off(p);
                start = at;
                line.push(at);
            }
            b'L' => {
                let Some(p) = r.pair() else { break };
                at = off(p);
                line.push(at);
            }
            b'H' => {
                let Some(x) = r.number() else { break };
                at.0 = if rel { at.0 + x } else { x };
                line.push(at);
            }
            b'V' => {
                let Some(y) = r.number() else { break };
                at.1 = if rel { at.1 + y } else { y };
                line.push(at);
            }
            b'C' | b'S' => {
                let c1 = if kind == b'C' {
                    let Some(p) = r.pair() else { break };
                    off(p)
                } else {
                    mirrored(at, ctrl, b'C')
                };
                let (Some(c2), Some(p)) = (r.pair(), r.pair()) else { break };
                let (c2, p) = (off(c2), off(p));
                let a = at;
                curve(&mut line, |t| cubic(a, c1, c2, p, t));
                next_ctrl = Some((c2, b'C'));
                at = p;
            }
            b'Q' | b'T' => {
                let c = if kind == b'Q' {
                    let Some(p) = r.pair() else { break };
                    off(p)
                } else {
                    mirrored(at, ctrl, b'Q')
                };
                let Some(p) = r.pair() else { break };
                let p = off(p);
                let a = at;
                // A quadratic curve is a cubic one with these controls.
                let c1 = (a.0 + (c.0 - a.0) * 2.0 / 3.0, a.1 + (c.1 - a.1) * 2.0 / 3.0);
                let c2 = (p.0 + (c.0 - p.0) * 2.0 / 3.0, p.1 + (c.1 - p.1) * 2.0 / 3.0);
                curve(&mut line, |t| cubic(a, c1, c2, p, t));
                next_ctrl = Some((c, b'Q'));
                at = p;
            }
            b'A' => {
                let (Some(radii), Some(turn), Some(large), Some(sweep), Some(p)) =
                    (r.pair(), r.number(), r.flag(), r.flag(), r.pair())
                else {
                    break;
                };
                let p = off(p);
                arc(&mut line, at, radii, turn, large, sweep, p);
                at = p;
            }
            b'Z' => {
                if line.last().is_some_and(|l| *l != start) {
                    line.push(start);
                }
                at = start;
                if line.len() > 1 {
                    out.push(std::mem::take(&mut line));
                }
                line.clear();
            }
            _ => break,
        }
        ctrl = next_ctrl;
        total += line.len().saturating_sub(before);
    }
    if line.len() > 1 {
        out.push(line);
    }
    out
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.i += 1;
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        // "e" belongs to a number, never to a command.
        if c.is_ascii_alphabetic() {
            self.i += 1;
            return Some(c);
        }
        None
    }

    /// One number. "1.5.5" is two of them and "-1-2" too, as in SVG.
    fn number(&mut self) -> Option<f64> {
        self.skip();
        let from = self.i;
        let (mut dot, mut exp) = (false, false);
        while let Some(&c) = self.s.get(self.i) {
            let after_exp = self.i > from && matches!(self.s[self.i - 1], b'e' | b'E');
            match c {
                b'0'..=b'9' => {}
                b'+' | b'-' if self.i == from || after_exp => {}
                b'.' if !dot && !exp => dot = true,
                b'e' | b'E' if !exp && self.i > from => exp = true,
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.s[from..self.i]).ok()?.parse::<f64>().ok().filter(|n| n.is_finite())
    }

    fn pair(&mut self) -> Option<(f64, f64)> {
        Some((self.number()?, self.number()?))
    }

    /// The flags of an arc may be written without a space: "0 01 10 10".
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

fn mirrored(at: (f64, f64), ctrl: Option<((f64, f64), u8)>, kind: u8) -> (f64, f64) {
    match ctrl {
        Some((c, k)) if k == kind => (2.0 * at.0 - c.0, 2.0 * at.1 - c.1),
        _ => at,
    }
}

fn cubic(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64), t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (w0 * a.0 + w1 * b.0 + w2 * c.0 + w3 * d.0, w0 * a.1 + w1 * b.1 + w2 * c.1 + w3 * d.1)
}

fn curve(line: &mut Vec<(f64, f64)>, f: impl Fn(f64) -> (f64, f64)) {
    line.extend((1..=CURVE_STEPS).map(|i| f(i as f64 / CURVE_STEPS as f64)));
}

/// An elliptical arc, from its end points (SVG 1.1, appendix F.6.5).
fn arc(
    line: &mut Vec<(f64, f64)>,
    from: (f64, f64),
    (rx, ry): (f64, f64),
    turn: f64,
    large: bool,
    sweep: bool,
    to: (f64, f64),
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx < 1e-9 || ry < 1e-9 || from == to {
        line.push(to);
        return;
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    // Radii too small to reach are made just large enough.
    let need = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if need > 1.0 {
        rx *= need.sqrt();
        ry *= need.sqrt();
    }
    let den = (rx * y1).powi(2) + (ry * x1).powi(2);
    let mut k = (((rx * ry).powi(2) - den) / den).max(0.0).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (cos * cx1 - sin * cy1 + (from.0 + to.0) / 2.0, sin * cx1 + cos * cy1 + (from.1 + to.1) / 2.0);
    let a0 = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let a1 = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let mut da = a1 - a0;
    if sweep && da < 0.0 {
        da += std::f64::consts::TAU;
    } else if !sweep && da > 0.0 {
        da -= std::f64::consts::TAU;
    }
    let n = ((da.abs() / std::f64::consts::TAU * 48.0).ceil() as usize).max(2);
    for i in 1..=n {
        let (s, c) = (a0 + da * i as f64 / n as f64).sin_cos();
        line.push((cos * rx * c - sin * ry * s + cx, sin * rx * c + cos * ry * s + cy));
    }
}

/// The same lines with points so close together that `smooth` leaves them
/// as they are. All of them together get no more than about `MAX_POINTS`:
/// a line that goes across the screen a thousand times gets larger steps.
pub fn dense(lines: &[Vec<Pt>]) -> Vec<Vec<Pt>> {
    let total: f32 = lines.iter().map(|l| length(l)).sum();
    // Before `max`, which makes a number of what is none.
    if !total.is_finite() {
        return Vec::new();
    }
    let step = (total / MAX_POINTS as f32).max(4.0);
    let one = |points: &Vec<Pt>| {
        let mut out: Vec<Pt> = points.first().copied().into_iter().collect();
        for s in points.windows(2) {
            let n = (dist(s[0], s[1]) / step).ceil().clamp(1.0, MAX_POINTS as f32);
            out.extend((1..=n as usize).map(|i| {
                let t = i as f32 / n;
                (s[0].0 + (s[1].0 - s[0].0) * t, s[0].1 + (s[1].1 - s[0].1) * t)
            }));
        }
        out
    };
    lines.iter().map(one).collect()
}

/// A smooth line through the given points, as a hand would join them. A
/// sharp turn (more than `CORNER`) stays a corner: the points of a square
/// or a tick mark must not be rounded into loops.
pub fn smooth(points: &[Pt]) -> Vec<Pt> {
    const CORNER: f32 = 1.0; // radians, about 57°
    let mut pts: Vec<Pt> = Vec::with_capacity(points.len());
    for p in points {
        if pts.last().is_none_or(|l| dist(*l, *p) > 0.3) {
            pts.push(*p);
        }
    }
    // Already fine enough (a flattened curve): nothing to add.
    if pts.len() < 3 || length(&pts) / (pts.len() as f32) < 5.0 {
        return pts;
    }
    let closed = dist(pts[0], pts[pts.len() - 1]) < 0.5;
    let n = pts.len();
    let corner = |i: usize| -> bool {
        let (a, b, c) = if i == 0 || i == n - 1 {
            if !closed {
                return true;
            }
            (pts[n - 2], pts[0], pts[1])
        } else {
            (pts[i - 1], pts[i], pts[i + 1])
        };
        turn(a, b, c) > CORNER
    };
    // The direction of the line at each point, zero at a corner's own side.
    let tangent = |i: usize| -> Pt {
        let (a, c) = if i == 0 || i == n - 1 { (pts[n - 2], pts[1]) } else { (pts[i - 1], pts[i + 1]) };
        ((c.0 - a.0) / 2.0, (c.1 - a.1) / 2.0)
    };
    let mut out = vec![pts[0]];
    for i in 0..n - 1 {
        let (a, b) = (pts[i], pts[i + 1]);
        let seg = dist(a, b);
        let chord = (b.0 - a.0, b.1 - a.1);
        let limit = |t: Pt| {
            // Never longer than the segment, or the curve swings past it.
            let l = (t.0 * t.0 + t.1 * t.1).sqrt().max(1e-3);
            let k = (seg / l).min(1.0);
            (t.0 * k, t.1 * k)
        };
        let (ca, cb) = (corner(i), corner(i + 1));
        let ta = if ca { chord } else { limit(tangent(i)) };
        let tb = if cb { chord } else { limit(tangent(i + 1)) };
        if ca && cb {
            out.push(b);
            continue;
        }
        let steps = ((seg / 6.0).ceil() as usize).clamp(2, 24);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            let (h0, h1, h2, h3) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
            out.push((
                h0 * a.0 + h1 * ta.0 + h2 * b.0 + h3 * tb.0,
                h0 * a.1 + h1 * ta.1 + h2 * b.1 + h3 * tb.1,
            ));
        }
    }
    out
}

pub fn dist(a: Pt, b: Pt) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// The angle by which the line a→b→c turns at b, 0 when it goes straight on.
pub fn turn(a: Pt, b: Pt, c: Pt) -> f32 {
    let (ux, uy) = (b.0 - a.0, b.1 - a.1);
    let (vx, vy) = (c.0 - b.0, c.1 - b.1);
    (ux * vy - uy * vx).atan2(ux * vx + uy * vy).abs()
}

pub fn length(pts: &[Pt]) -> f32 {
    pts.windows(2).map(|w| dist(w[0], w[1])).sum()
}

/// The part of the line between two fractions of its length (0 to 1).
pub fn part(pts: &[Pt], from: f32, to: f32) -> Vec<Pt> {
    let total = length(pts);
    let (a, b) = (from.clamp(0.0, 1.0) * total, to.clamp(0.0, 1.0) * total);
    if pts.len() < 2 || b <= a {
        return Vec::new();
    }
    if a <= 0.0 && b >= total {
        return pts.to_vec();
    }
    let mut out = Vec::new();
    let mut at = 0.0;
    for w in pts.windows(2) {
        let l = dist(w[0], w[1]);
        let point = |d: f32| {
            let k = if l > 0.0 { ((d - at) / l).clamp(0.0, 1.0) } else { 0.0 };
            (w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k)
        };
        if at + l >= a && at <= b {
            if out.is_empty() {
                out.push(point(a));
            }
            out.push(point(b));
        }
        at += l;
        if at >= b {
            break;
        }
    }
    out
}

/// The outline of a rounded box, begun a little below its top left corner
/// and drawn clockwise, as a hand would.
pub fn rounded_box(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Pt> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pts = vec![(x, y + r)];
    let corners = [(x + r, y + r, 180.0f32), (x + w - r, y + r, 270.0), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, 90.0)];
    for (cx, cy, from) in corners {
        for i in 0..=8 {
            let a = (from + 90.0 * i as f32 / 8.0).to_radians();
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    pts.push((x, y + r));
    pts
}

/// One part of a body: the points along its middle, each with how thick it
/// is there. A single point is a ball.
pub type Limb = Vec<(f64, f64, f64)>;

/// Limbs that hang in the air are joined to the body. With a `trunk` (the
/// first of them) they begin on it. Without one they get one, between the
/// places where they begin: a model gives the arms and the legs and
/// forgets what they are on.
pub fn join(limbs: &mut Vec<Limb>, trunk: bool) {
    let near = |a: &Limb, b: &Limb| {
        let reach = |p: &(f64, f64, f64), l: &Limb| {
            l.windows(2)
                .map(|s| {
                    let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
                    let t = (((p.0 - s[0].0) * dx + (p.1 - s[0].1) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
                    (p.0 - s[0].0 - dx * t).hypot(p.1 - s[0].1 - dy * t) - (s[0].2 + (s[1].2 - s[0].2) * t) / 2.0
                })
                .fold(l.first().map_or(f64::MAX, |q| (p.0 - q.0).hypot(p.1 - q.1) - q.2 / 2.0), f64::min)
        };
        a.iter().any(|p| reach(p, b) <= p.2 / 2.0) || b.iter().any(|p| reach(p, a) <= p.2 / 2.0)
    };
    // Which limbs hold together, beginning with the first.
    let mut held = vec![false; limbs.len()];
    let Some(first) = held.first_mut() else { return };
    *first = true;
    while let Some(i) = (0..limbs.len()).find(|i| !held[*i] && (0..limbs.len()).any(|j| held[j] && near(&limbs[*i], &limbs[j]))) {
        held[i] = true;
    }
    if held.iter().all(|h| *h) {
        return;
    }
    if trunk {
        let spine = limbs[0].clone();
        for (l, _) in limbs.iter_mut().zip(&held).filter(|(_, held)| !**held) {
            let p = l[0];
            let on = |s: &[(f64, f64, f64)]| {
                let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
                let t = (((p.0 - s[0].0) * dx + (p.1 - s[0].1) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
                (s[0].0 + dx * t, s[0].1 + dy * t)
            };
            let far = |q: &(f64, f64)| (q.0 - p.0).hypot(q.1 - p.1);
            let ends = spine.first().map(|q| (q.0, q.1));
            if let Some((x, y)) = spine.windows(2).map(on).chain(ends).min_by(|a, b| far(a).total_cmp(&far(b))) {
                l.insert(0, (x, y, p.2));
            }
        }
        return;
    }
    let starts: Vec<(f64, f64, f64)> = limbs.iter().filter_map(|l| l.first().copied()).collect();
    let span = |v: fn(&(f64, f64, f64)) -> f64| starts.iter().map(v).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    let ((x0, x1), (y0, y1)) = (span(|p| p.0), span(|p| p.1));
    let upright = y1 - y0 >= (x1 - x0) * 0.5;
    // As wide at each end as the limbs that begin there.
    let end = |first: bool| -> (f64, f64, f64) {
        let along = |p: &(f64, f64, f64)| if upright { (p.1 - y0) / (y1 - y0).max(1e-9) } else { (p.0 - x0) / (x1 - x0).max(1e-9) };
        let here: Vec<_> = starts.iter().filter(|p| (along(p) <= 0.5) == first).collect();
        let across = |p: &(f64, f64, f64)| if upright { p.0 } else { p.1 };
        let (a, b) = here.iter().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(across(p) - p.2 / 2.0), b.max(across(p) + p.2 / 2.0)));
        let long = if upright { y1 - y0 } else { x1 - x0 };
        let thick = if a > b { long * 0.4 } else { (b - a).clamp(long * 0.3, long * 1.2) };
        let mid = if a > b { (if upright { x0 + x1 } else { y0 + y1 }) / 2.0 } else { (a + b) / 2.0 };
        match (upright, first) {
            (true, true) => (mid, y0, thick),
            (true, false) => (mid, y1, thick),
            (false, true) => (x0, mid, thick),
            (false, false) => (x1, mid, thick),
        }
    };
    limbs.push(vec![end(true), end(false)]);
}

/// The outline of a body given by its limbs, as one clean line around all
/// of them. Where two limbs meet they flow into each other, as an arm does
/// into a shoulder. A model knows where the joints of a person or a cat
/// are, but not how the line around them goes: this is that line. A gap
/// inside (an arm on the hip) is a line of its own.
pub fn outline(limbs: &[Limb]) -> Vec<Vec<(f64, f64)>> {
    /// The finer the grid the closer the line; this is below a point.
    const CELLS: f64 = 150.0;
    let all = || limbs.iter().flatten();
    let thin = all().map(|p| p.2).fold(f64::MAX, f64::min);
    if thin == f64::MAX || all().any(|p| !(p.0.is_finite() && p.1.is_finite() && p.2 > 0.0)) {
        return Vec::new();
    }
    let blend = (thin * 0.7).clamp(4.0, 40.0);
    let side = |v: fn(&(f64, f64, f64)) -> f64| {
        all().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(v(p) - p.2 / 2.0), b.max(v(p) + p.2 / 2.0)))
    };
    let ((x0, x1), (y0, y1)) = (side(|p| p.0), side(|p| p.1));
    let step = ((x1 - x0).max(y1 - y0) / CELLS).max(0.5);
    let (left, top) = (x0 - blend - 2.0 * step, y0 - blend - 2.0 * step);
    let w = ((x1 - x0 + 2.0 * blend) / step) as usize + 6;
    let h = ((y1 - y0 + 2.0 * blend) / step) as usize + 6;

    // How far a place is from the skin: below zero is inside.
    let from_limb = |l: &Limb, x: f64, y: f64| -> f64 {
        let ball = |p: &(f64, f64, f64)| (x - p.0).hypot(y - p.1) - p.2 / 2.0;
        l.windows(2)
            .map(|s| {
                let (dx, dy) = (s[1].0 - s[0].0, s[1].1 - s[0].1);
                let t = (((x - s[0].0) * dx + (y - s[0].1) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
                ball(&(s[0].0 + dx * t, s[0].1 + dy * t, s[0].2 + (s[1].2 - s[0].2) * t))
            })
            .fold(l.first().map_or(f64::MAX, ball), f64::min)
    };
    let skin = |x: f64, y: f64| {
        limbs.iter().map(|l| from_limb(l, x, y)).fold(1e6, |a, b| {
            let k = (blend - (a - b).abs()).max(0.0) / blend;
            a.min(b) - k * k * blend / 4.0
        })
    };
    let at = |i: usize, j: usize| (left + i as f64 * step, top + j as f64 * step);
    let v: Vec<f64> = (0..h).flat_map(|j| (0..w).map(move |i| (i, j))).map(|(i, j)| at(i, j)).map(|(x, y)| skin(x, y)).collect();
    let val = |i: usize, j: usize| v[j * w + i];

    // The skin crosses an edge of the grid here. An edge is known by its
    // first corner and its direction.
    let cross = |edge: usize| -> (f64, f64) {
        let (i, j, down) = (edge / 2 % w, edge / 2 / w, edge % 2);
        let (a, b) = (val(i, j), if down == 1 { val(i, j + 1) } else { val(i + 1, j) });
        let t = if (a - b).abs() < 1e-12 { 0.5 } else { a / (a - b) };
        let (x, y) = at(i, j);
        if down == 1 { (x, y + t * step) } else { (x + t * step, y) }
    };
    let mut next: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for j in 0..h - 1 {
        for i in 0..w - 1 {
            let inside = [val(i, j), val(i + 1, j), val(i + 1, j + 1), val(i, j + 1)].map(|v| v < 0.0);
            // Its four edges: above, right, below, left.
            let edges = [2 * (j * w + i), 2 * (j * w + i + 1) + 1, 2 * ((j + 1) * w + i), 2 * (j * w + i) + 1];
            let cut: Vec<usize> = (0..4).filter(|k| inside[*k] != inside[(*k + 1) % 4]).map(|k| edges[k]).collect();
            // Four cuts: two corners that touch. Either way of joining is right.
            for pair in cut.as_chunks::<2>().0 {
                next.entry(pair[0]).or_default().push(pair[1]);
                next.entry(pair[1]).or_default().push(pair[0]);
            }
        }
    }
    let mut starts: Vec<usize> = next.keys().copied().collect();
    starts.sort_unstable();
    let mut seen = std::collections::HashSet::new();
    let mut lines = Vec::new();
    for start in starts {
        if !seen.insert(start) {
            continue;
        }
        let mut line = vec![cross(start)];
        let mut here = start;
        while let Some(n) = next[&here].iter().copied().find(|n| !seen.contains(n)) {
            seen.insert(n);
            line.push(cross(n));
            here = n;
        }
        if line.len() < 10 {
            continue;
        }
        // The grid's own small steps are not part of the skin.
        for _ in 0..2 {
            let n = line.len();
            line = (0..n)
                .map(|i| {
                    let (a, b, c) = (line[(i + n - 1) % n], line[i], line[(i + 1) % n]);
                    ((a.0 + 2.0 * b.0 + c.0) / 4.0, (a.1 + 2.0 * b.1 + c.1) / 4.0)
                })
                .collect();
        }
        let mut line: Vec<(f64, f64)> = line.into_iter().step_by(2).collect();
        line.push(line[0]);
        lines.push(line);
    }
    lines
}

/// A circle that ends exactly where it began.
pub fn disc(x: f32, y: f32, r: f32) -> Vec<Pt> {
    const N: usize = 72;
    (0..=N)
        .map(|i| {
            let a = (i % N) as f32 / N as f32 * std::f32::consts::TAU;
            (x + r * a.cos(), y + r * a.sin())
        })
        .collect()
}

/// A circle begun at its top. It goes on a little past its start, as a
/// ring drawn by hand does.
pub fn ring(x: f32, y: f32, rx: f32, ry: f32) -> Vec<Pt> {
    const N: usize = 72;
    (0..=N + 4)
        .map(|i| {
            let k = i as f32 / N as f32;
            let a = -1.75 + std::f32::consts::TAU * k;
            // The end lies a little outside the start, by the same bit for
            // a small ring and a large one.
            let aside = 1.6 * (k - 0.5);
            (x + (rx + aside) * a.cos(), y + (ry + aside) * a.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walls_of_a_house_stay_straight() {
        // The eaves turn by 45 degrees, less than what `smooth` keeps.
        let house = [(200.0, 600.0), (500.0, 600.0), (500.0, 450.0), (350.0, 300.0), (200.0, 450.0), (200.0, 600.0)];
        let wide = |l: &[Pt]| l.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        assert!(wide(&smooth(&house)) > 501.0, "points alone are joined by a curve");
        assert_eq!(wide(&smooth(&dense(&[house.to_vec()])[0])), 500.0);
        assert!(dense(&[]).is_empty());
        for bad in [f32::NAN, f32::INFINITY] {
            assert!(dense(&[vec![(0.0, 0.0), (bad, 1.0), (5.0, 5.0)]]).is_empty());
        }
        // Across the screen and back, five thousand times.
        let wild: Vec<Pt> = (0..5000).map(|i| (if i % 2 == 0 { 0.0 } else { 3000.0 }, i as f32)).collect();
        assert!(dense(&[wild.clone(), wild]).iter().map(Vec::len).sum::<usize>() < 3 * MAX_POINTS);
    }

    /// What a live model sent for a person: arms and legs, and no trunk.
    #[test]
    fn limbs_without_a_trunk_get_one() {
        let mut limbs: Vec<Limb> = vec![
            vec![(480.0, 520.0, 20.0), (440.0, 620.0, 12.0)],
            vec![(520.0, 520.0, 20.0), (560.0, 620.0, 12.0)],
            vec![(495.0, 650.0, 22.0), (470.0, 800.0, 14.0)],
            vec![(505.0, 650.0, 22.0), (530.0, 800.0, 14.0)],
        ];
        join(&mut limbs, false);
        assert_eq!(limbs.len(), 5);
        assert_eq!(limbs[4][0], (500.0, 520.0, 60.0));
        assert_eq!(outline(&limbs).len(), 1, "one body");
        // A whole one is left as it is.
        join(&mut limbs, false);
        assert_eq!(limbs.len(), 5);
        // A cat from the side: the legs begin along its back.
        let mut cat: Vec<Limb> = vec![vec![(300.0, 500.0, 30.0), (290.0, 640.0, 20.0)], vec![(600.0, 510.0, 40.0), (610.0, 640.0, 20.0)]];
        join(&mut cat, false);
        assert!(cat[2][0].0 == 300.0 && cat[2][1].0 == 600.0);
        assert_eq!(outline(&cat).len(), 1);
        join(&mut Vec::new(), true);
        // With a trunk the legs that miss it are led to it.
        let mut dog: Vec<Limb> = vec![vec![(350.0, 500.0, 60.0), (650.0, 500.0, 60.0)], vec![(360.0, 580.0, 24.0), (350.0, 700.0, 16.0)], vec![(640.0, 520.0, 24.0), (650.0, 700.0, 16.0)]];
        join(&mut dog, true);
        assert_eq!((dog.len(), dog[1][0], dog[2].len()), (3, (360.0, 500.0, 24.0), 2));
        assert_eq!(outline(&dog).len(), 1);
    }

    #[test]
    fn a_body_gets_one_line_around_all_of_it() {
        // A trunk with two arms and two legs.
        let limbs: Vec<Limb> = vec![
            vec![(500.0, 400.0, 70.0), (500.0, 560.0, 60.0)],
            vec![(480.0, 400.0, 24.0), (400.0, 330.0, 18.0)],
            vec![(520.0, 400.0, 24.0), (600.0, 330.0, 18.0)],
            vec![(485.0, 560.0, 30.0), (470.0, 720.0, 20.0)],
            vec![(515.0, 560.0, 30.0), (530.0, 720.0, 20.0)],
        ];
        let lines = outline(&limbs);
        assert_eq!(lines.len(), 1, "no line goes through the inside");
        let line = &lines[0];
        assert_eq!(line.first(), line.last());
        let (x, y) = (|f: fn(f64, f64) -> f64| line.iter().map(|p| p.0).reduce(f).unwrap(), |f: fn(f64, f64) -> f64| line.iter().map(|p| p.1).reduce(f).unwrap());
        assert!((x(f64::min) - 391.0).abs() < 3.0 && (x(f64::max) - 609.0).abs() < 3.0, "as wide as its hands");
        assert!((y(f64::max) - 730.0).abs() < 3.0, "down to its feet");
        assert!(line.windows(2).all(|p| (p[0].0 - p[1].0).hypot(p[0].1 - p[1].1) < 9.0), "without a jump");
        // A ring of limbs has an inside of its own.
        let ring: Limb = (0..=12).map(|i| (i as f64 / 12.0 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| (100.0 * c, 100.0 * s, 20.0)).collect();
        assert_eq!(outline(&[ring]).len(), 2);
        assert_eq!(outline(&[vec![(0.0, 0.0, 50.0)]]).len(), 1);
        assert!(outline(&[]).is_empty() && outline(&[vec![(f64::NAN, 0.0, 5.0)]]).is_empty());
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn path_lines_and_repeats() {
        let p = svg_path("M10 10 L20 10 20 20 h-10 v-5 Z");
        assert_eq!(p, vec![vec![(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0), (10.0, 15.0), (10.0, 10.0)]]);
        // Numbers after a move are lines, relative ones too.
        assert_eq!(svg_path("m5,5 10,0 0,10"), vec![vec![(5.0, 5.0), (15.0, 5.0), (15.0, 15.0)]]);
        // Two parts, and numbers written without spaces.
        let two = svg_path("M0 0L1.5.5M-1-2l-1-1");
        assert_eq!(two, vec![vec![(0.0, 0.0), (1.5, 0.5)], vec![(-1.0, -2.0), (-2.0, -3.0)]]);
    }

    #[test]
    fn path_curves_end_where_they_say() {
        for d in ["M0 0 C0 10 10 10 10 0", "M0 0 Q5 10 10 0", "M0 0 A5 5 0 0 1 10 0", "M0 0 a5 5 0 0110 0"] {
            let p = svg_path(d);
            assert_eq!(p.len(), 1, "{d}");
            assert!(near(*p[0].last().unwrap(), (10.0, 0.0)), "{d}: {:?}", p[0].last());
        }
        // The half circle is a half circle: its middle is one radius away.
        let p = &svg_path("M0 0 A5 5 0 0 1 10 0")[0];
        assert!(p.iter().all(|q| ((q.0 - 5.0).powi(2) + q.1.powi(2)).sqrt() - 5.0 < 0.01));
        assert!(p.iter().any(|q| q.1 < -4.9), "sweep 1 goes over the top");
        // S goes on from the curve before it.
        let s = &svg_path("M0 0 C0 5 5 5 5 0 S10 -5 10 0")[0];
        assert!(s.iter().any(|q| q.1 < -2.0));
    }

    #[test]
    fn a_broken_path_keeps_what_was_right() {
        assert_eq!(svg_path("M0 0 L10 10 L20 oops"), vec![vec![(0.0, 0.0), (10.0, 10.0)]]);
        assert!(svg_path("").is_empty());
        assert!(svg_path("hello").is_empty());
        assert!(svg_path("M 5 5").is_empty());
        assert!(svg_path("M0 0 Z 4 4 4").is_empty());
    }

    #[test]
    fn smoothing_keeps_points_and_corners() {
        // A square keeps its four corners and gets no points outside it.
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (0.0, 0.0)];
        assert_eq!(smooth(&square), square.to_vec());
        // Eight points of a circle become a round line near the circle.
        let ring: Vec<Pt> = (0..=8)
            .map(|i| {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                (100.0 * a.cos(), 100.0 * a.sin())
            })
            .collect();
        let line = smooth(&ring);
        assert!(line.len() > 60);
        assert!(line.iter().all(|p| (dist(*p, (0.0, 0.0)) - 100.0).abs() < 4.0));
        // Two points are a straight line.
        assert_eq!(smooth(&[(0.0, 0.0), (50.0, 0.0)]).len(), 2);
    }

    #[test]
    fn part_of_a_line() {
        let l = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        assert_eq!(part(&l, 0.0, 1.0), l.to_vec());
        assert_eq!(part(&l, 0.0, 0.25), vec![(0.0, 0.0), (5.0, 0.0)]);
        assert_eq!(part(&l, 0.75, 1.0), vec![(10.0, 5.0), (10.0, 10.0)]);
        assert!(part(&l, 0.5, 0.5).is_empty());
        assert_eq!(part(&l, 0.25, 0.75), vec![(5.0, 0.0), (10.0, 0.0), (10.0, 5.0)]);
    }
}
