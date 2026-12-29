//! `open-skydive --demo`: shows the whole interface without a model, by driving
//! the shared state through a scripted session (activity feed, thinking,
//! acting, a review countdown, overlay drawings and captions). Useful for
//! trying the look and feel and for screenshots.

use crate::shared::{Annotation, Behind, Caption, FeedKind, Look, Mark, Review, Shared, Status};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn start(shared: Arc<Shared>, screen: (f32, f32)) {
    std::thread::Builder::new()
        .name("demo".into())
        .spawn(move || run(shared, screen))
        .expect("spawn demo");
}

fn run(shared: Arc<Shared>, (w, h): (f32, f32)) {
    shared.demo.store(true, Ordering::SeqCst);
    let feed = [
        (FeedKind::User, "Teach me how to add a layer mask in my photo editor"),
        (FeedKind::Thought, "The photo editor is open; the Layers panel is on the right."),
        (FeedKind::Action, "Opening Layers panel"),
        (FeedKind::Action, "Circling \u{201c}Add layer mask\u{201d}"),
        (
            FeedKind::Assistant,
            "Select your layer, then click Add layer mask at the bottom of the Layers panel. I've circled it for you.",
        ),
        (FeedKind::User, "Got it. Now send the edited photo to the design channel"),
        (FeedKind::Thought, "Exporting, then attaching it in the chat app."),
        (FeedKind::Action, "Pressing cmd+shift+e"),
    ];
    for (k, t) in feed {
        shared.push_feed(k, t);
    }
    shared.running.store(true, Ordering::SeqCst);
    shared.agent_cursor_visible.store(true, Ordering::SeqCst);

    let target = (w * 0.72, h * 0.64);
    let stay = Duration::from_secs(3600);
    {
        let mut ui = shared.ui.lock();
        let mark = |mark, label: Option<&str>, look| Annotation::new(mark, label.map(str::to_string), look, stay);
        let white = Look { behind: Behind::Color([255, 255, 255, 255]), ..Look::default() };
        let plain = |color| Look { color: Some(color), behind: Behind::Nothing, ..Look::default() };
        let mut marks = vec![
            mark(Mark::Circle { x: target.0, y: target.1, r: 30.0 }, None, Look::default()),
            mark(
                Mark::Arrow { points: vec![(target.0 - 130.0, target.1 - 150.0), (target.0 - 70.0, target.1 - 80.0), (target.0 - 26.0, target.1 - 30.0)] },
                Some("Click Add layer mask"),
                Look::default(),
            ),
            // Text anywhere, in any size.
            mark(Mark::Text { x: w * 0.06, y: h * 0.16 }, Some("Layer masks"), Look { size: Some(56.0), ..white }),
            mark(
                Mark::Text { x: w * 0.06, y: h * 0.27 },
                Some("1. Select the layer\n2. Add the mask\n3. Paint with black to hide"),
                Look { size: Some(28.0), ..white },
            ),
            // A drawing: a sun behind two hills, straight on the screen.
            mark(Mark::Circle { x: w * 0.17, y: h * 0.60, r: 26.0 }, None, Look { fill: Some([250, 204, 21, 90]), ..plain([245, 158, 11, 255]) }),
            mark(
                Mark::Path {
                    lines: [
                        vec![(w * 0.06, h * 0.72), (w * 0.10, h * 0.63), (w * 0.14, h * 0.67), (w * 0.17, h * 0.72)],
                        vec![(w * 0.13, h * 0.72), (w * 0.18, h * 0.655), (w * 0.23, h * 0.66), (w * 0.27, h * 0.72)],
                    ]
                    .iter()
                    .map(|l| crate::sketch::smooth(l))
                    .collect(),
                },
                None,
                plain([31, 143, 235, 255]),
            ),
            mark(Mark::Text { x: w * 0.10, y: h * 0.735 }, Some("your picture"), plain([31, 143, 235, 255])),
        ];
        let mut start = 0.0;
        for m in &mut marks {
            m.created += Duration::from_secs_f32(start);
            start += 0.7 * crate::ui::overlay::drawing_time(&m.mark, m.label.as_deref());
        }
        ui.draw(marks);
        // What was heard, and the reply to it, as in a live call.
        ui.captions.extend(Caption::heard("Teach me how to add a layer mask in my photo editor").map(|c| Caption { ttl: stay, ..c }));
        ui.captions.push(Caption {
            text: "Click Add layer mask at the bottom of the Layers panel.".into(),
            created: Instant::now(),
            ttl: stay,
            heard: false,
        });
    }

    let steps: Vec<(Status, (f32, f32))> = vec![
        (Status::Thinking, (w * 0.5, h * 0.42)),
        (Status::Acting("Clicking \u{201c}Export\u{201d}".into()), (w * 0.36, h * 0.18)),
        (Status::Acting("Typing \u{201c}Here's the edited photo\u{201d}".into()), (w * 0.45, h * 0.7)),
        (
            Status::Review(Review {
                description: "Clicking".into(),
                reason: "Send the photo to #design".into(),
                started: Instant::now(),
                duration: Duration::from_secs(4),
                waits: false,
            }),
            (w * 0.66, h * 0.74),
        ),
    ];
    loop {
        for (status, (x, y)) in steps.iter().cloned() {
            if !shared.running.load(Ordering::SeqCst) {
                shared.running.store(true, Ordering::SeqCst);
            }
            shared.takeover.store(false, Ordering::SeqCst);
            let status = match status {
                Status::Review(mut r) => {
                    r.started = Instant::now();
                    Status::Review(r)
                }
                s => s,
            };
            let dur = if matches!(status, Status::Review(_)) { 4.2 } else { 2.2 };
            shared.set_status(status);
            // Glide the agent cursor to the target.
            let (sx, sy) = shared.agent_pos();
            let t0 = Instant::now();
            while t0.elapsed().as_secs_f32() < 0.5 {
                let k = t0.elapsed().as_secs_f32() / 0.5;
                let e = k * k * (3.0 - 2.0 * k);
                shared.set_agent_pos(
                    (sx as f32 + (x - sx as f32) * e) as i32,
                    (sy as f32 + (y - sy as f32) * e) as i32,
                );
                std::thread::sleep(Duration::from_millis(16));
            }
            shared.ui.lock().clicked = Some(Instant::now());
            std::thread::sleep(Duration::from_secs_f32(dur - 0.5));
            if shared.stop_requested() {
                shared.stop.store(false, Ordering::SeqCst);
                shared.running.store(false, Ordering::SeqCst);
                shared.set_status(Status::Idle);
                shared.push_feed(FeedKind::System, "Stopped.");
                return;
            }
        }
    }
}
