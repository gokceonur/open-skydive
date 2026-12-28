//! A free place on the screen for an answer: where little is to be seen
//! that it would cover, and near what the user is looking at.

use crate::capture::Frame;
use egui::{pos2, vec2, Pos2, Rect, Vec2};

/// Side of one cell of the map of the screen, in points.
const CELL: f32 = 12.0;
/// The menu bar and the Dock are never written over.
const TOP: f32 = 48.0;
const BOTTOM: f32 = 88.0;
const SIDE: f32 = 20.0;
/// In private mode the other apps' windows are painted black in the frame.
/// What is that dark was not seen: it counts as this busy, so an answer
/// goes there only when the app in front has no room.
const UNSEEN: f32 = 0.6;
const MASKED: f32 = 1.5;
/// A frame older than this may show another screen.
const STALE: std::time::Duration = std::time::Duration::from_secs(20);

/// How much there is to see in each cell of the screen, summed up from the
/// top left corner, so any rectangle costs four lookups.
struct Map {
    cols: usize,
    rows: usize,
    sums: Vec<f32>,
}

impl Map {
    /// `luma` is a grey picture of the whole screen, `w` by `h`. `masked`
    /// says that black in it can be a window that was left out.
    fn new(luma: &[u8], w: usize, h: usize, screen: Vec2, masked: bool) -> Self {
        let cols = ((screen.x / CELL).ceil() as usize).max(1);
        let rows = ((screen.y / CELL).ceil() as usize).max(1);
        let mut cells = vec![0.0f32; cols * rows];
        let mut count = vec![0u32; cols * rows];
        let mut light = vec![0u32; cols * rows];
        for y in 0..h.saturating_sub(1) {
            let row = (y * rows / h).min(rows - 1);
            for x in 0..w.saturating_sub(1) {
                let at = luma[y * w + x] as i32;
                let step = (at - luma[y * w + x + 1] as i32).abs().max((at - luma[(y + 1) * w + x] as i32).abs());
                let cell = row * cols + (x * cols / w).min(cols - 1);
                // The grain of a photo and of JPEG is not something to see.
                if step > 6 {
                    cells[cell] += (step as f32).min(80.0);
                }
                count[cell] += 1;
                light[cell] += at as u32;
            }
        }
        let mut sums = vec![0.0f32; (cols + 1) * (rows + 1)];
        for r in 0..rows {
            let mut line = 0.0;
            for c in 0..cols {
                let i = r * cols + c;
                let n = count[i].max(1) as f32;
                let unseen = masked && light[i] as f32 / n < MASKED;
                line += if unseen { UNSEEN } else { (cells[i] / n / 8.0).min(1.0) };
                sums[(r + 1) * (cols + 1) + c + 1] = sums[r * (cols + 1) + c + 1] + line;
            }
        }
        Self { cols, rows, sums }
    }

    /// 0 where nothing is to be seen, 1 where it is full of detail.
    fn busy(&self, r: Rect) -> f32 {
        let col = |x: f32, up: bool| ((if up { (x / CELL).ceil() } else { (x / CELL).floor() }).max(0.0) as usize).min(self.cols);
        let row = |y: f32, up: bool| ((if up { (y / CELL).ceil() } else { (y / CELL).floor() }).max(0.0) as usize).min(self.rows);
        let (x0, x1, y0, y1) = (col(r.min.x, false), col(r.max.x, true), row(r.min.y, false), row(r.max.y, true));
        let cells = (x1.saturating_sub(x0) * y1.saturating_sub(y0)).max(1) as f32;
        let at = |c: usize, r: usize| self.sums[r * (self.cols + 1) + c];
        (at(x1, y1) - at(x0, y1) - at(x1, y0) + at(x0, y0)) / cells
    }
}

/// Night, but not yet navy: on that a black card can still be seen.
pub const DARK: f32 = 34.0;

/// Whether the screen is dark there.
pub fn is_dark(frame: Option<&Frame>, screen: Vec2, at: Rect, masked: bool) -> bool {
    light(frame, screen, at, masked).is_some_and(|l| l < DARK)
}

/// How light the screen is there, 0 to 255, by the frame's small grey
/// picture. None without a new frame, and for black that can be a mask
/// (`masked`): it says nothing about the screen.
pub fn light(frame: Option<&Frame>, screen: Vec2, at: Rect, masked: bool) -> Option<f32> {
    const W: usize = 48;
    const H: usize = 30;
    let f = frame.filter(|f| f.signature.len() == W * H && f.captured.elapsed() < STALE)?;
    let cell = |v: f32, all: f32, n: usize| ((v / all.max(1.0) * n as f32).max(0.0) as usize).min(n - 1);
    let (x0, x1) = (cell(at.min.x, screen.x, W), cell(at.max.x, screen.x, W));
    let (y0, y1) = (cell(at.min.y, screen.y, H), cell(at.max.y, screen.y, H));
    let all: Vec<f32> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| y * W + x)).map(|i| f.signature[i] as f32).collect();
    let light = all.iter().sum::<f32>() / all.len() as f32;
    (!(masked && light < MASKED)).then_some(light)
}

/// The top left corner for something of `size`. `near` is where the user
/// is likely looking, `taken` what is already on the overlay.
pub fn find(frame: Option<&Frame>, screen: Vec2, size: Vec2, near: Pos2, taken: &[Rect], masked: bool) -> Pos2 {
    let map = frame.filter(|f| f.captured.elapsed() < STALE).and_then(|f| {
        let img = image::load_from_memory_with_format(&f.jpeg, image::ImageFormat::Jpeg).ok()?.to_luma8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        (w > 8 && h > 8).then(|| Map::new(img.as_raw(), w, h, screen, masked))
    });
    choose(map.as_ref(), screen, size, near, taken)
}

fn choose(map: Option<&Map>, screen: Vec2, size: Vec2, near: Pos2, taken: &[Rect]) -> Pos2 {
    let room = Rect::from_min_max(pos2(SIDE, TOP), pos2((screen.x - SIDE).max(SIDE + 1.0), (screen.y - BOTTOM).max(TOP + 1.0)));
    let far = (room.max.x - size.x, room.max.y - size.y);
    let reach = screen.length().max(1.0);
    let mut best = (f32::MAX, pos2(room.min.x.max(near.x - size.x / 2.0).min(far.0.max(room.min.x)), near.y.max(room.min.y).min(far.1.max(room.min.y))));
    let step = 2.0 * CELL;
    let mut y = room.min.y;
    while y <= far.1 {
        let mut x = room.min.x;
        while x <= far.0 {
            let r = Rect::from_min_size(pos2(x, y), size);
            let covered: f32 = taken
                .iter()
                .map(|t| {
                    let both = t.expand(10.0).intersect(r);
                    if both.is_positive() { 1.0 + both.area() / r.area() } else { 0.0 }
                })
                .sum();
            // The place itself, and a little less the air around it.
            let busy = map.map_or(0.0, |m| 0.75 * m.busy(r) + 0.25 * m.busy(r.expand2(vec2(28.0, 20.0))));
            // Right under the pointer it would hide what is worked on.
            let on_it = if r.expand(24.0).contains(near) { 0.12 } else { 0.0 };
            let away = r.distance_to_pos(near) / reach;
            let cost = 4.0 * busy + 0.9 * away + 3.0 * covered + on_it;
            if cost < best.0 {
                best = (cost, r.min);
            }
            x += step;
        }
        y += step;
    }
    best.1
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Vec2 = vec2(1200.0, 800.0);

    /// A screen full of stripes, with one empty rectangle.
    fn map(empty: Rect) -> Map {
        let (w, h) = (600usize, 400usize);
        let luma: Vec<u8> = (0..w * h)
            .map(|i| {
                let p = pos2((i % w) as f32 * 2.0, (i / w) as f32 * 2.0);
                if empty.contains(p) || (i % w / 2) % 2 == 0 { 240 } else { 40 }
            })
            .collect();
        Map::new(&luma, w, h, SCREEN, false)
    }

    #[test]
    fn it_finds_the_empty_part_wherever_it_is() {
        let size = vec2(300.0, 90.0);
        for empty in [
            Rect::from_min_size(pos2(700.0, 500.0), vec2(420.0, 180.0)),
            Rect::from_min_size(pos2(60.0, 420.0), vec2(420.0, 180.0)),
            Rect::from_min_size(pos2(500.0, 80.0), vec2(420.0, 180.0)),
        ] {
            let at = choose(Some(&map(empty)), SCREEN, size, pos2(600.0, 200.0), &[]);
            assert!(empty.expand(CELL).contains_rect(Rect::from_min_size(at, size)), "{at:?} is not in {empty:?}");
        }
    }

    #[test]
    fn a_window_that_was_left_out_is_not_an_empty_place() {
        // The left half is masked; in the right half there is a free part,
        // farther away.
        let (w, h) = (600usize, 400usize);
        let luma: Vec<u8> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < 300 { 0 } else if y > 260 || (x / 2) % 2 == 0 { 240 } else { 40 }
            })
            .collect();
        let size = vec2(300.0, 90.0);
        let at = |masked| choose(Some(&Map::new(&luma, w, h, SCREEN, masked)), SCREEN, size, pos2(300.0, 200.0), &[]);
        assert!(at(false).x < 300.0, "really black, it is a fine place");
        assert!(at(true).x > 580.0 && at(true).y > 500.0, "{:?}", at(true));
        // And it says nothing about how light it is there.
        let img = image::RgbaImage::from_fn(600, 400, |x, _| if x < 300 { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([20, 20, 22, 255]) });
        let frame = crate::capture::encode_frame(&img, 600, 90);
        let (left, right) = (Rect::from_min_size(pos2(50.0, 50.0), size), Rect::from_min_size(pos2(700.0, 50.0), size));
        assert!(is_dark(Some(&frame), SCREEN, left, false) && !is_dark(Some(&frame), SCREEN, left, true));
        assert!(is_dark(Some(&frame), SCREEN, right, true));
    }

    #[test]
    fn on_an_empty_screen_it_is_near_and_covers_nothing() {
        let size = vec2(300.0, 60.0);
        let near = pos2(600.0, 176.0);
        let pill = Rect::from_min_size(pos2(550.0, 40.0), vec2(100.0, 80.0));
        let r = Rect::from_min_size(choose(None, SCREEN, size, near, &[pill]), size);
        assert!(r.distance_to_pos(near) < 60.0, "{r:?}");
        assert!(!r.intersects(pill));
        // What is written there next stands somewhere else.
        let next = Rect::from_min_size(choose(None, SCREEN, size, near, &[pill, r]), size);
        assert!(!next.intersects(r));
    }

    #[test]
    fn a_text_larger_than_the_screen_still_gets_a_place() {
        let at = choose(None, SCREEN, vec2(3000.0, 3000.0), pos2(600.0, 200.0), &[]);
        assert!(at.x >= 0.0 && at.y >= 0.0);
    }
}
