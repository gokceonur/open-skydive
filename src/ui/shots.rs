//! Pictures of the interface without a window: egui's triangles painted
//! into an image on the CPU. For looking at a change where no screen is to
//! be had (the Mac is locked, or someone works at it), and for comparing
//! with a picture. Only in tests:
//!
//! ```sh
//! OPEN_SKYDIVE_SHOTS=/tmp/shots cargo test --release shots -- --ignored
//! ```

use egui::epaint::{ImageData, Primitive};
use egui::{Color32, Rect, TextureId, Ui, Vec2};
use image::{Rgba, RgbaImage};
use std::collections::HashMap;

pub struct Studio {
    ctx: egui::Context,
    textures: HashMap<TextureId, ([usize; 2], Vec<Color32>)>,
    size: Vec2,
    scale: f32,
    time: f64,
}

impl Studio {
    pub fn new(size: Vec2, scale: f32, dark: bool) -> Self {
        let ctx = egui::Context::default();
        super::theme::install_fonts(&ctx);
        super::theme::apply_visuals(&ctx);
        ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        Self { ctx, textures: HashMap::new(), size, scale, time: 0.0 }
    }

    /// Run `ui` for `frames` frames and paint the last one over `backdrop`.
    pub fn after(&mut self, frames: usize, backdrop: &RgbaImage, mut ui: impl FnMut(&mut Ui)) -> RgbaImage {
        for _ in 1..frames {
            // Fades run on real time in places.
            std::thread::sleep(std::time::Duration::from_millis(4));
            self.run(&mut ui);
        }
        self.shot(backdrop, ui)
    }

    /// Run `ui` once and paint what it drew over `backdrop`.
    pub fn shot(&mut self, backdrop: &RgbaImage, mut ui: impl FnMut(&mut Ui)) -> RgbaImage {
        let out = self.run(&mut ui);
        let mut target = backdrop.clone();
        for prim in self.ctx.tessellate(out.shapes, out.pixels_per_point) {
            if let Primitive::Mesh(mesh) = prim.primitive {
                let Some((size, texture)) = self.textures.get(&mesh.texture_id) else { continue };
                for t in mesh.indices.as_chunks::<3>().0 {
                    let v = [0, 1, 2].map(|i| mesh.vertices[t[i] as usize]);
                    triangle(&mut target, v, out.pixels_per_point, prim.clip_rect, *size, texture);
                }
            }
        }
        target
    }

    fn run(&mut self, ui: &mut impl FnMut(&mut Ui)) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            time: Some(self.time),
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.scale);
        self.time += 1.0 / 60.0;
        let mut out = self.ctx.run_ui(input, |u| ui(u));
        for (id, delta) in out.textures_delta.set.iter().flat_map(|(id, all)| all.iter().map(move |d| (id, d))) {
            let ImageData::Color(img) = &delta.image;
            let [w, h] = img.resolution();
            match delta.pos {
                None => {
                    self.textures.insert(*id, (img.resolution(), img.pixels().to_vec()));
                }
                Some([x0, y0]) => {
                    let (size, pixels) = self.textures.get_mut(id).expect("a patch needs its texture");
                    for y in 0..h {
                        let to = (y0 + y) * size[0] + x0;
                        pixels[to..to + w].copy_from_slice(&img.pixels()[y * w..(y + 1) * w]);
                    }
                }
            }
        }
        out.textures_delta.clear();
        out
    }
}

fn triangle(img: &mut RgbaImage, v: [egui::epaint::Vertex; 3], ppp: f32, clip: Rect, size: [usize; 2], texture: &[Color32]) {
    let p = v.map(|v| (v.pos.x * ppp, v.pos.y * ppp));
    let area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
    if area.abs() < 1e-6 {
        return;
    }
    let (min, max) = (|f: fn(&(f32, f32)) -> f32| p.iter().map(f).fold(f32::MAX, f32::min), |f: fn(&(f32, f32)) -> f32| p.iter().map(f).fold(f32::MIN, f32::max));
    let x0 = min(|p| p.0).max(clip.min.x * ppp).max(0.0).floor() as u32;
    let y0 = min(|p| p.1).max(clip.min.y * ppp).max(0.0).floor() as u32;
    let x1 = max(|p| p.0).min(clip.max.x * ppp).min(img.width() as f32).ceil().max(0.0) as u32;
    let y1 = max(|p| p.1).min(clip.max.y * ppp).min(img.height() as f32).ceil().max(0.0) as u32;
    // A pixel on an edge belongs to one of the two triangles that share it.
    let edge = |a: (f32, f32), b: (f32, f32), q: (f32, f32)| ((b.0 - a.0) * (q.1 - a.1) - (b.1 - a.1) * (q.0 - a.0)) / area;
    let owns = |a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = ((b.0 - a.0) * area.signum(), (b.1 - a.1) * area.signum());
        dy < 0.0 || (dy == 0.0 && dx > 0.0)
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let q = (x as f32 + 0.5, y as f32 + 0.5);
            let w = [edge(p[1], p[2], q), edge(p[2], p[0], q), edge(p[0], p[1], q)];
            let side = [(1, 2), (2, 0), (0, 1)];
            if (0..3).any(|i| w[i] < 0.0 || (w[i] == 0.0 && !owns(p[side[i].0], p[side[i].1]))) {
                continue;
            }
            let of = |f: fn(&egui::epaint::Vertex) -> f32| w[0] * f(&v[0]) + w[1] * f(&v[1]) + w[2] * f(&v[2]);
            let texel = sample(size, texture, of(|v| v.uv.x), of(|v| v.uv.y));
            let c = [of(|v| v.color.r() as f32), of(|v| v.color.g() as f32), of(|v| v.color.b() as f32), of(|v| v.color.a() as f32)];
            let c: [f32; 4] = std::array::from_fn(|i| c[i] * texel[i] / 255.0);
            let Rgba(under) = *img.get_pixel(x, y);
            let keep = 1.0 - c[3] / 255.0;
            let mix = |i: usize| (c[i] + under[i] as f32 * keep).round().clamp(0.0, 255.0) as u8;
            img.put_pixel(x, y, Rgba([mix(0), mix(1), mix(2), mix(3)]));
        }
    }
}

/// Bilinear, as the app's textures are.
fn sample([w, h]: [usize; 2], texture: &[Color32], u: f32, v: f32) -> [f32; 4] {
    let (x, y) = ((u * w as f32 - 0.5).max(0.0), (v * h as f32 - 0.5).max(0.0));
    let (x0, y0) = ((x as usize).min(w - 1), (y as usize).min(h - 1));
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let at = |x: usize, y: usize| texture[y * w + x].to_array().map(|c| c as f32);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy)
}

/// A backdrop of one colour.
pub fn plain(size: Vec2, scale: f32, c: [u8; 3]) -> RgbaImage {
    RgbaImage::from_pixel((size.x * scale) as u32, (size.y * scale) as u32, Rgba([c[0], c[1], c[2], 255]))
}

/// The folder the pictures go to.
fn dir() -> std::path::PathBuf {
    let d = std::env::var_os("OPEN_SKYDIVE_SHOTS").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    std::fs::create_dir_all(&d).expect("the folder for the pictures");
    d
}

/// Save the overlay as it is when all of it is written, over `backdrop`,
/// twice the size of `screen`.
pub fn save_overlay(shared: &std::sync::Arc<crate::shared::Shared>, backdrop: &RgbaImage, screen: Vec2, name: &str) {
    let mut studio = Studio::new(screen, 2.0, false);
    let feed = crate::capture::LiveFeed::start(shared.clone());
    feed.put(crate::capture::encode_frame(backdrop, 1280, 80));
    let mut st = super::overlay::OverlayState::new(feed);
    let frames = if shared.ui.lock().captions.is_empty() { 1 } else { 400 };
    let img = studio.after(frames, backdrop, |ui| super::overlay::paint(ui.painter(), egui::Pos2::ZERO, screen, shared, &mut st));
    img.save(dir().join(name)).expect("save the picture");
}

mod pictures {
    use super::*;
    use crate::shared::{Annotation, Behind, Look, Mark, Shared};
    use crate::ui::{ink, overlay, theme};
    use egui::{pos2, vec2};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn width(text: &str, font: egui::FontId, spacing: f32, weight: f32) -> f32 {
        let mut studio = Studio::new(vec2(800.0, 100.0), 2.0, false);
        let mut w = 0.0;
        studio.shot(&plain(vec2(800.0, 100.0), 1.0, [255; 3]), |ui| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font.clone(), Color32::BLACK);
            job.sections[0].format.extra_letter_spacing = spacing;
            if weight > 0.0 {
                job.sections[0].format.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight)]);
            }
            w = ui.painter().layout_job(job).size().x;
        });
        w
    }

    #[test]
    #[ignore = "prints how wide the system font sets the words of the interface"]
    fn shots_font_widths() {
        for (text, size) in [("Double-click the picture", 20.0), ("10% of $330 = $33; total = $297 before tax", 20.0)] {
            for weight in [400.0, 500.0, 590.0] {
                println!("{text}, {weight}: {:.1}", width(text, theme::body(size), 0.0, weight));
            }
        }
        for (text, size) in [("Listening", 11.0), ("Remove picture background", 11.0), ("Talk or type", 13.0), ("Control computer", 13.0)] {
            println!("{text}: {:.1}", width(text, theme::medium(size), 0.0, 0.0));
        }
    }

    /// The cloud and the cursor large, to be held next to a picture.
    #[test]
    #[ignore = "writes pictures of the cloud"]
    fn shots_cloud() {
        let size = vec2(180.0, 70.0);
        let mut studio = Studio::new(size, 8.8, false);
        let img = studio.shot(&plain(size, 8.8, [236, 238, 242]), |ui| {
            let look = |ink| ink::Cloud { level: 0.0, vivid: 1.0, ink, hover: 0.0, warn: 0.0 };
            ink::cloud(ui.painter(), pos2(36.0, 35.0), 28.0, 0.0, &look(0.18));
            ink::cloud(ui.painter(), pos2(100.0, 35.0), 28.0, 5.0, &look(0.95));
            ink::cursor(ui.painter(), pos2(145.0, 25.0), 0.0);
        });
        img.save(dir().join("cloud.png")).unwrap();
    }

    /// The × of a text under the pointer, and the text gone after a click.
    #[test]
    #[ignore = "writes a picture of the close button"]
    fn shots_close() {
        let size = vec2(420.0, 200.0);
        let shared = Shared::new(Default::default());
        let mut st = overlay::OverlayState::new(crate::capture::LiveFeed::start(shared.clone()));
        let mut a = Annotation::new(Mark::Text { x: 60.0, y: 50.0 }, Some("Layer masks".into()), Look { size: Some(40.0), ..Look::default() }, Duration::from_secs(60));
        a.created = Instant::now() - Duration::from_secs(20);
        shared.ui.lock().draw(vec![a]);
        let mut studio = Studio::new(size, 2.0, false);
        let backdrop = plain(size, 2.0, [246, 247, 248]);
        let mut shot = |pressed: bool| {
            st.pointer = Some(overlay::Pointer { at: pos2(60.0, 37.0), pressed });
            studio.shot(&backdrop, |ui| overlay::paint(ui.painter(), egui::Pos2::ZERO, size, &shared, &mut st))
        };
        shot(false);
        shot(false).save(dir().join("close-before.png")).unwrap();
        shot(true);
        std::thread::sleep(Annotation::WIPE);
        overlay::prune(&shared);
        shot(false).save(dir().join("close-after.png")).unwrap();
        assert!(shared.ui.lock().annotations.is_empty());
    }

    /// One text from its first dot to its last, at 30 frames a second in one
    /// picture, to be held next to a strip cut from a video.
    #[test]
    #[ignore = "writes a picture of a text being written"]
    fn shots_writing() {
        let size = vec2(280.0, 60.0);
        let shared = Shared::new(Default::default());
        let feed = crate::capture::LiveFeed::start(shared.clone());
        let mut st = overlay::OverlayState::new(feed);
        let mut studio = Studio::new(size, 2.0, false);
        let backdrop = plain(size, 2.0, [184, 188, 198]);
        shared.ui.lock().draw(vec![Annotation::new(Mark::Text { x: 20.0, y: 9.0 }, Some("Yes, I can hear you".into()), Look::default(), Duration::from_secs(60))]);
        let mut sheet = plain(vec2(size.x * 4.0, size.y * 8.0), 2.0, [184, 188, 198]);
        for i in 0..32i64 {
            shared.ui.lock().annotations[0].created = Instant::now() - Duration::from_secs_f32((i as f32 + 0.6) / 30.0);
            let img = studio.shot(&backdrop, |ui| overlay::paint(ui.painter(), egui::Pos2::ZERO, size, &shared, &mut st));
            image::imageops::replace(&mut sheet, &img, i % 4 * 560, i / 4 * 120);
        }
        sheet.save(dir().join("writing.png")).unwrap();
    }

    /// Four seconds of the overlay at 20 frames a second, to look at how it
    /// moves: `ffmpeg -framerate 20 -i film-%03d.png film.mp4`.
    #[test]
    #[ignore = "writes 80 pictures"]
    fn shots_film() {
        let size = vec2(900.0, 460.0);
        let shared = Shared::new(Default::default());
        let feed = crate::capture::LiveFeed::start(shared.clone());
        let mut st = overlay::OverlayState::new(feed);
        let mut studio = Studio::new(size, 1.5, false);
        let backdrop = plain(size, 1.5, [246, 247, 248]);
        let line = |d: &str| Mark::Path { lines: crate::sketch::svg_path(d).iter().map(|l| l.iter().map(|p| (p.0 as f32, p.1 as f32)).collect()).collect() };
        let bare = |c| Look { color: Some(c), behind: Behind::Nothing, ..Look::default() };
        let marks = [
            (0.0, Mark::Text { x: 50.0, y: 60.0 }, Some("Yes, I can hear you"), Look::default()),
            (0.3, line("M 520 230 C 520 130, 780 130, 780 230 Q 758 214 736 230 T 693 230 T 650 230 T 607 230 T 563 230 T 520 230"), None, bare([31, 143, 235, 255])),
            (0.9, line("M 520 230 L 635 330 M 607 230 L 642 330 M 693 230 L 658 330 M 780 230 L 665 330"), None, bare([142, 142, 147, 255])),
            (1.3, line("M 650 330 m -11 0 a 11 11 0 1 0 22 0 a 11 11 0 1 0 -22 0 M 650 341 L 650 384 M 650 352 L 632 336 M 650 352 L 668 336 M 650 384 L 638 412 M 650 384 L 662 412"), None, bare([13, 13, 13, 255])),
            (0.5, Mark::Text { x: 50.0, y: 170.0 }, Some("Daha büyük"), Look { size: Some(58.0), ..Look::default() }),
            (1.6, Mark::Arrow { points: vec![(330.0, 372.0), (420.0, 380.0), (490.0, 330.0), (530.0, 262.0)] }, Some("Paraşüt"), Look::default()),
        ];
        let starts: Vec<f32> = marks.iter().map(|m| m.0).collect();
        shared.ui.lock().draw(
            marks.into_iter().map(|(_, mark, label, look)| Annotation::new(mark, label.map(str::to_string), look, Duration::from_secs(60))).collect(),
        );
        for i in 0..80 {
            // Each frame is set to its own time, however long the last one
            // took to paint. At 3.4 s all of it is wiped away.
            let t = i as f32 / 20.0 - 0.1;
            let now = Instant::now();
            let at = |s: f32| if s >= t { now + Duration::from_secs_f32(s - t) } else { now - Duration::from_secs_f32(t - s) };
            {
                let mut ui = shared.ui.lock();
                for (a, start) in ui.annotations.iter_mut().zip(&starts) {
                    a.created = at(*start);
                    a.gone = (t >= 3.4).then(|| at(3.4));
                }
                if t >= 3.4 + Annotation::WIPE.as_secs_f32() {
                    ui.annotations.clear();
                }
            }
            let img = studio.shot(&backdrop, |ui| overlay::paint(ui.painter(), egui::Pos2::ZERO, size, &shared, &mut st));
            img.save(dir().join(format!("film-{i:03}.png"))).unwrap();
        }
    }

    /// The bar folding into the cloud, frame by frame.
    #[test]
    #[ignore = "writes a picture of the bar folding"]
    fn shots_fold() {
        let cell = vec2(300.0, 120.0);
        let shared = Shared::new(Default::default());
        let (tx, _rx) = crossbeam_channel::unbounded();
        let feed = crate::capture::LiveFeed::start(shared.clone());
        let usage = std::sync::Arc::new(crate::usage::Usage::load());
        let mut studio = Studio::new(cell, 2.0, false);
        let mut app = crate::ui::App::new(&studio.ctx, shared.clone(), tx, feed, usage, vec2(1470.0, 956.0), false);
        app.snapshot = Some(PathBuf::new());
        app.fake_listen = true;
        let pal = theme::Palette::for_mode(false);
        let backdrop = plain(cell, 2.0, [150, 178, 208]);
        studio.after(20, &backdrop, |ui| {
            app.presence(ui, &pal);
        });
        app.open = false;
        let mut sheet = plain(vec2(cell.x * 4.0, cell.y * 4.0), 2.0, [150, 178, 208]);
        for i in 0..16 {
            let img = studio.shot(&backdrop, |ui| {
                app.presence(ui, &pal);
            });
            image::imageops::replace(&mut sheet, &img, (i % 4) * 600, (i / 4) * 240);
        }
        sheet.save(dir().join("fold.png")).unwrap();
    }

    /// The bar and the cloud in every state, on a light and a dark desktop.
    #[test]
    #[ignore = "writes pictures of the bar and the cloud"]
    fn shots_presence() {
        use crate::shared::{Caption, Status};
        let cell = vec2(380.0, 230.0);
        for dark in [false, true] {
            let back = if dark { [24, 32, 48] } else { [150, 178, 208] };
            let states = ["idle", "typed", "voice bar", "working bar", "listening", "clicking", "thinking", "review", "paused", "menu"];
            let mut sheet = plain(vec2(cell.x * 5.0, cell.y * 2.0), 2.0, back);
            for (i, state) in states.iter().enumerate() {
                let shared = Shared::new(Default::default());
                let (tx, _rx) = crossbeam_channel::unbounded();
                let feed = crate::capture::LiveFeed::start(shared.clone());
                let usage = std::sync::Arc::new(crate::usage::Usage::load());
                let mut studio = Studio::new(cell, 2.0, dark);
                let mut app = crate::ui::App::new(&studio.ctx, shared.clone(), tx, feed, usage, vec2(1470.0, 956.0), false);
                // Not a snapshot run, but like one: it must not fold.
                app.snapshot = Some(PathBuf::new());
                app.open = i < 4;
                let running = matches!(*state, "working bar" | "clicking" | "thinking" | "review" | "paused");
                shared.running.store(running, std::sync::atomic::Ordering::SeqCst);
                app.fake_listen = matches!(*state, "voice bar" | "listening");
                *shared.request.lock() = match *state {
                    "clicking" => "resmin arka planını kaldır ve sonucu masaüstüne kaydet".into(),
                    "working bar" => "open Safari".into(),
                    _ => String::new(),
                };
                match *state {
                    "typed" => app.input = "Open Safari".into(),
                    "working bar" => shared.set_status(Status::Acting("Opening Safari".into())),
                    "clicking" => shared.set_status(Status::Acting("Clicking \u{201c}Remove Background\u{201d}".into())),
                    "thinking" => {
                        shared.set_status(Status::Thinking);
                        shared.ui.lock().captions.extend(Caption::heard("Arka planı kaldır"));
                    }
                    "review" => shared.set_status(Status::Review(crate::shared::Review {
                        description: "Clicking".into(),
                        reason: "Send the photo to #design".into(),
                        started: Instant::now(),
                        duration: Duration::from_secs(5),
                        waits: true,
                    })),
                    "paused" => shared.set_status(Status::Paused),
                    "menu" => app.menu_open = true,
                    _ => {}
                }
                let backdrop = plain(cell, 2.0, back);
                // Long enough for every fade to end.
                let img = studio.after(70, &backdrop, |ui| {
                    let pal = theme::Palette::for_mode(dark);
                    app.presence(ui, &pal);
                });
                let (x, y) = ((i % 5) as f32 * cell.x * 2.0, (i / 5) as f32 * cell.y * 2.0);
                image::imageops::replace(&mut sheet, &img, x as i64, y as i64);
            }
            sheet.save(dir().join(if dark { "presence-dark.png" } else { "presence-light.png" })).unwrap();
        }
    }

    #[test]
    #[ignore = "writes pictures of the overlay"]
    fn shots_overlay() {
        let size = vec2(1470.0, 900.0);
        let shared = Shared::new(Default::default());
        let feed = crate::capture::LiveFeed::start(shared.clone());
        let mark = |mark, label: Option<&str>, look: Look, age: f32| {
            let mut a = Annotation::new(mark, label.map(str::to_string), look, Duration::from_secs(600));
            a.created = Instant::now() - Duration::from_secs_f32(age);
            a
        };
        for (name, age) in [("early", 0.10), ("typing", 0.45), ("drop", 1.36), ("done", 1.8), ("late", 9.0)] {
            let mut studio = Studio::new(size, 2.0, false);
            let white = Look { behind: Behind::Color([255; 4]), ..Look::default() };
            let bare = |c| Look { color: Some(c), behind: Behind::Nothing, ..Look::default() };
            let picture = crate::sketch::svg_path("M 700 520 C 700 420, 820 380, 900 380 S 1100 420 1100 520 Q 1080 505 1060 520 T 1020 520 T 980 520 T 940 520 T 900 520 T 860 520 T 820 520 T 780 520 T 740 520 T 700 520");
            {
                let mut ui = shared.ui.lock();
                ui.annotations.clear();
                ui.draw(vec![
                    mark(Mark::Text { x: 560.0, y: 560.0 }, Some("# Why it is fast\nLive video, not screenshots\nIt can look and act at once"), Look::default(), age),
                    mark(Mark::Text { x: 60.0, y: 80.0 }, Some("75 × $2 = $150; 75 × $2.40 = $180\n10% of $330 = $33; total = $297 before tax"), Look::default(), age),
                    mark(Mark::Text { x: 60.0, y: 200.0 }, Some("Leah: Suggests an Oregon Coast Trail section and asks if you can join. Most June weekends work for her."), white, age),
                    mark(Mark::Text { x: 60.0, y: 380.0 }, Some("Daha büyük yazı"), Look { size: Some(72.0), ..white }, age),
                    mark(Mark::Text { x: 60.0, y: 520.0 }, Some("What should the email say?"), bare([13, 13, 13, 255]), age),
                    mark(Mark::Arrow { points: vec![(900.0, 140.0), (922.0, 180.0), (934.0, 212.0)] }, Some("Double-click the picture"), Look::default(), age),
                    mark(Mark::Circle { x: 1200.0, y: 200.0, r: 34.0 }, Some("Burada"), Look::default(), age),
                    mark(Mark::Box { x: 1090.0, y: 300.0, w: 300.0, h: 70.0 }, None, bare([31, 143, 235, 255]), age),
                    mark(Mark::Path { lines: picture.iter().map(|l| l.iter().map(|p| (p.0 as f32, p.1 as f32)).collect()).collect() }, Some("YOU ASK"), bare([31, 143, 235, 255]), age),
                ]);
            }
            let mut st = overlay::OverlayState::new(feed.clone());
            let img = studio.shot(&plain(size, 2.0, [246, 247, 248]), |ui| {
                overlay::paint(ui.painter(), egui::Pos2::ZERO, size, &shared, &mut st);
                ink::cursor(ui.painter(), pos2(820.0, 300.0), 0.0);
            });
            img.save(dir().join(format!("overlay-{name}.png"))).unwrap();
        }
    }
}
