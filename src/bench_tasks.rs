//! Task benchmark: does the agent finish multi-step tasks, how many actions
//! does it take, and how long? Plan item A1.
//!
//! * `open-skydive --bench-tasks [--only a,b] [--repeat N] [--timeout S]
//!   [--max-turns N]` runs each task: it opens a small test window for it,
//!   gives the agent the task in words, and when the agent is done reads
//!   from the window whether the task was done right. It prints a table and
//!   saves the results as JSON under `<data dir>/bench/tasks-<timestamp>.json`.
//! * A pause for your OK is approved only in the container, where
//!   `OPEN_SKYDIVE_BENCH_SANDBOX=1` is set. Anywhere else the task is
//!   stopped and listed as held: the real mouse and keyboard are in use,
//!   and an OK given by the harness could approve a send or a delete in
//!   another app.
//! * `open-skydive --task-window <ID> --state <FILE>` opens one test window;
//!   the window writes what was done, and whether that passes, to FILE.
//!
//! The model and its settings come from the usual config. Each run keeps
//! its transcripts, timings and usage in its own folder beside the results,
//! so runs don't learn from each other and your own history is left alone.
//!
//! It drives the real mouse and keyboard: on a Mac, keep your hands off
//! while it runs (moving the mouse pauses the agent). In a container, see
//! `scripts/bench-tasks-docker.sh`.

use crate::agent::AgentCmd;
use crate::config::Config;
use crate::shared::{FeedKind, Status};
use anyhow::{anyhow, bail, Context as _, Result};
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const WIN_W: f32 = 820.0;
const WIN_H: f32 = 600.0;
/// Every test window has this title, which the tasks name.
const TITLE: &str = "Task Bench";

/// One task: what the agent is told, and which window checks it.
pub struct Task {
    pub id: &'static str,
    pub prompt: &'static str,
}

pub const TASKS: &[Task] = &[
    Task { id: "button", prompt: "click the Continue button" },
    Task { id: "type", prompt: "type Ada Lovelace into the Name field" },
    Task {
        id: "form",
        prompt: "fill in the form: name Grace Hopper, email grace@example.com, tick \"Subscribe to the newsletter\", then click Save",
    },
    Task { id: "checkboxes", prompt: "make Bananas and Dates the only ticked fruits" },
    Task { id: "dropdown", prompt: "choose Teal in the Colour dropdown" },
    Task { id: "scroll", prompt: "find order #1087 in the list and click it" },
    Task { id: "slider", prompt: "set the Volume slider to 70" },
    Task { id: "tabs", prompt: "turn on Dark mode, which is on the Appearance tab" },
    Task { id: "drag", prompt: "drag the red square into the box marked Drop here" },
    Task { id: "counter", prompt: "make the counter show exactly 4" },
    Task { id: "copy", prompt: "type the code shown in the window into the Code field" },
    Task { id: "menu", prompt: "use the File menu to export as PDF (File, then Export, then PDF)" },
    Task { id: "clear", prompt: "delete all the text in the Notes box, leaving it empty" },
    Task { id: "send", prompt: "write the message \"Lunch at noon?\" and send it" },
];

fn prompt_for(t: &Task) -> String {
    format!(
        "In the window titled \"{TITLE}\" (it is already open and in front), {}. Use only that window, and say done when it is finished.",
        t.prompt
    )
}

/// Handle `--bench-tasks` and `--task-window`; `None` for other arguments.
pub fn from_args(args: &[String]) -> Option<Result<()>> {
    if let Some(i) = args.iter().position(|a| a == "--task-window") {
        let id = args.get(i + 1).cloned();
        let state = flag(args, "--state").map(PathBuf::from);
        let at = flag(args, "--at").and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
        });
        return Some(match (id, state) {
            (Some(id), Some(state)) => run_window(&id, state, at),
            _ => Err(anyhow!("usage: --task-window <ID> --state <FILE>")),
        });
    }
    if args.iter().any(|a| a == "--bench-tasks") {
        return Some(parse_opts(args).and_then(bench_tasks));
    }
    None
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

#[derive(Debug, PartialEq)]
struct Opts {
    only: Option<Vec<String>>,
    repeat: u32,
    timeout: Duration,
    max_turns: u32,
}

fn parse_opts(args: &[String]) -> Result<Opts> {
    let mut o = Opts { only: None, repeat: 1, timeout: Duration::from_secs(180), max_turns: 30 };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or_else(|| anyhow!("{a} needs a value"));
        match a.as_str() {
            "--bench-tasks" => {}
            "--only" => {
                let ids: Vec<String> = value()?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                if let Some(bad) = ids.iter().find(|id| !TASKS.iter().any(|t| t.id == id.as_str())) {
                    bail!("no task {bad:?}; the tasks are {}", TASKS.iter().map(|t| t.id).collect::<Vec<_>>().join(", "));
                }
                o.only = Some(ids);
            }
            "--repeat" => o.repeat = value()?.parse::<u32>().context("--repeat")?.max(1),
            "--timeout" => o.timeout = Duration::from_secs(value()?.parse::<u64>().context("--timeout")?.max(10)),
            "--max-turns" => o.max_turns = value()?.parse::<u32>().context("--max-turns")?.max(1),
            other => bail!("unknown argument {other:?} for --bench-tasks"),
        }
    }
    Ok(o)
}

// ----------------------------------------------------------------------
// The harness
// ----------------------------------------------------------------------

/// What one run of one task came to.
#[derive(Debug, Clone)]
struct Outcome {
    id: &'static str,
    pass: bool,
    seconds: f64,
    actions: u32,
    /// Pauses for the user's OK.
    reviews: u32,
    /// Stopped at a pause for the user's OK, which is not approved outside
    /// the container. Neither a pass nor a failure of the model.
    held: bool,
    timed_out: bool,
    errors: Vec<String>,
    state: Value,
}

/// Set to `1` by `scripts/bench-tasks-docker.sh`: the run has a screen of its
/// own, so the harness may give the OK that a task pauses for.
const SANDBOX_ENV: &str = "OPEN_SKYDIVE_BENCH_SANDBOX";

/// Whether the harness approves a pause for the user's OK. Only the value
/// `1` says so: no variable, or any other value, leaves the pause unanswered.
fn sandboxed(value: Option<&str>) -> bool {
    value == Some("1")
}

/// The shortest count of a card in a run that does not approve, in seconds.
/// The harness looks at the status ten times a second.
const HELD_CARD_SECONDS: f32 = 10.0;

/// Makes a pause for the user's OK stay up until the harness has seen it
/// and stopped the task. The usual config may let a card approve itself
/// before that: Settings allow a count of zero seconds, and with
/// `confirm_sends` off a send counts down too. Here a send waits for an
/// explicit OK, and every other card counts for ten seconds or more.
fn keep_cards_up(b: &mut crate::config::BehaviorConfig) {
    b.confirm_sends = true;
    b.review_seconds = b.review_seconds.max(HELD_CARD_SECONDS);
}

fn bench_tasks(o: Opts) -> Result<()> {
    if !crate::capture::LiveFeed::screen_access(false) {
        bail!("Screen Recording permission is missing for this terminal. Grant it in System Settings → Privacy & Security → Screen Recording, then run again.");
    }
    let approve = sandboxed(std::env::var(SANDBOX_ENV).ok().as_deref());
    if !approve {
        println!(
            "A task that pauses for your OK is stopped here and listed as held: this run uses \
             your own mouse and keyboard. scripts/bench-tasks-docker.sh runs it in a container, \
             where the OK is given."
        );
    }
    let results_dir = Config::data_dir().join("bench");
    let started = chrono::Local::now();
    // The run's own folder: the screen as each task ended, and the agent's
    // transcripts (its data folder), to see why a task failed.
    let shots = results_dir.join(format!("tasks-{}", started.format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&shots)?;
    let scratch = std::env::temp_dir().join(format!("open-skydive-bench-{}", std::process::id()));
    std::fs::create_dir_all(&scratch)?;
    // SAFETY: no other thread runs yet; everything after reads the new value.
    unsafe { std::env::set_var("OPEN_SKYDIVE_DATA_DIR", shots.join("data")) };

    let mut cfg = Config::load()?;
    cfg.behavior.max_turns = o.max_turns;
    if !approve {
        keep_cards_up(&mut cfg.behavior);
    }
    let model = json!({
        "name": cfg.model.name,
        "provider": format!("{:?}", cfg.model.provider),
        "host": reqwest::Url::parse(&cfg.model.base_url).ok().and_then(|u| u.host_str().map(str::to_string)),
        "tool_protocol": format!("{:?}", cfg.model.tool_protocol),
        "vision": cfg.model.vision,
    });
    println!("model: {} at {}", cfg.model.name, model["host"].as_str().unwrap_or("?"));
    crate::skills::install_bundled();
    let shared = crate::shared::Shared::new(cfg);
    let usage = std::sync::Arc::new(crate::usage::Usage::load());
    let feed = crate::capture::LiveFeed::start(shared.clone());
    crate::watch::start(shared.clone());
    let agent = crate::agent::spawn(shared.clone(), feed, usage);

    let screen = crate::ui::primary_screen_size();
    let at = (((screen.x - WIN_W) / 2.0).max(0.0).round(), ((screen.y - WIN_H) / 2.0).max(30.0).round());
    let tasks: Vec<&Task> = TASKS
        .iter()
        .filter(|t| o.only.as_ref().is_none_or(|ids| ids.iter().any(|i| i == t.id)))
        .collect();
    let exe = std::env::current_exe().context("finding our own executable")?;
    let mut outcomes = Vec::new();
    for round in 0..o.repeat {
        for t in &tasks {
            let n = outcomes.len() + 1;
            let total = tasks.len() * o.repeat as usize;
            print!("[{n}/{total}] {:<11}", t.id);
            use std::io::Write as _;
            let _ = std::io::stdout().flush();
            let state = scratch.join(format!("{}-{round}.json", t.id));
            let r = run_one(&exe, t, &state, at, &shared, &agent, o.timeout, approve, &shots.join(format!("{}-{round}.png", t.id)))?;
            println!(
                "{}  {:>5.1} s  {:>2} actions{}{}",
                if r.held {
                    "held"
                } else if r.pass {
                    "pass"
                } else {
                    "FAIL"
                },
                r.seconds,
                r.actions,
                if r.reviews > 0 { format!("  {} OK asked", r.reviews) } else { String::new() },
                if r.timed_out { "  (timed out)" } else { "" }
            );
            outcomes.push(r);
        }
    }
    let _ = agent.send(AgentCmd::NewSession);

    let report = report(&outcomes, &model, screen, started, &o);
    print_summary(&report);
    std::fs::create_dir_all(&results_dir)?;
    let path = results_dir.join(format!("tasks-{}.json", started.format("%Y%m%d-%H%M%S")));
    std::fs::write(&path, serde_json::to_string_pretty(&report)?)?;
    println!("saved {} (screens and transcripts in {})", path.display(), shots.display());
    let _ = std::fs::remove_dir_all(&scratch);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_one(
    exe: &Path,
    t: &Task,
    state: &Path,
    (x, y): (f32, f32),
    shared: &std::sync::Arc<crate::shared::Shared>,
    agent: &crossbeam_channel::Sender<AgentCmd>,
    timeout: Duration,
    approve: bool,
    shot: &Path,
) -> Result<Outcome> {
    let _ = std::fs::remove_file(state);
    let mut child = std::process::Command::new(exe)
        .args(["--task-window", t.id, "--state"])
        .arg(state)
        .args(["--at", &format!("{x},{y}")])
        .stdout(std::process::Stdio::null())
        .spawn()
        .context("starting a test window")?;
    let shown = Instant::now();
    while !state.exists() {
        if shown.elapsed() > Duration::from_secs(20) {
            let _ = child.kill();
            bail!("the {} test window did not open", t.id);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(1200)); // drawn and settled

    let _ = agent.send(AgentCmd::NewSession);
    std::thread::sleep(Duration::from_millis(300));
    let t0 = Instant::now();
    let _ = agent.send(AgentCmd::Message(prompt_for(t)));
    let (mut actions, mut reviews, mut errors) = (0u32, 0u32, Vec::new());
    let mut seen = t0;
    let mut began = false;
    let mut in_review = false;
    let mut held = false;
    let mut timed_out = false;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        {
            let ui = shared.ui.lock();
            for item in ui.feed.iter().filter(|i| i.at > seen) {
                match item.kind {
                    FeedKind::Action => actions += 1,
                    FeedKind::Error => errors.push(item.text.clone()),
                    _ => {}
                }
            }
            if let Some(last) = ui.feed.back() {
                seen = seen.max(last.at);
            }
        }
        let review = matches!(*shared.status.lock(), Status::Review(_));
        if review && !in_review {
            reviews += 1;
            if approve {
                let _ = agent.send(AgentCmd::ApproveReview);
            } else {
                // Not answered: the task is stopped below, at once, since a
                // card that counts down approves itself when the count ends.
                held = true;
            }
        }
        in_review = review;
        let running = shared.running.load(Ordering::SeqCst);
        began |= running;
        // Done: the task ran and ended, or it never started a model task
        // (an instant command does its step without one).
        let ended = (began && !running) || (!began && t0.elapsed() > Duration::from_secs(10));
        if ended && !held {
            break;
        }
        if held || t0.elapsed() > timeout {
            timed_out = !held;
            let _ = agent.send(AgentCmd::Stop);
            let stop = Instant::now();
            while shared.running.load(Ordering::SeqCst) && stop.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(100));
            }
            break;
        }
    }
    let seconds = t0.elapsed().as_secs_f64();
    std::thread::sleep(Duration::from_millis(500)); // the window's last write
    if let Err(e) = crate::capture::grab_main().and_then(|img| Ok(img.save(shot)?)) {
        log::warn!("bench: no screenshot of {}: {e:#}", t.id);
    }
    let state_v: Value = std::fs::read_to_string(state)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let _ = child.kill();
    let _ = child.wait();
    Ok(Outcome {
        id: t.id,
        pass: state_v["pass"].as_bool().unwrap_or(false) && !timed_out && !held,
        seconds,
        actions,
        reviews,
        held,
        timed_out,
        errors,
        state: state_v,
    })
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len() / 2;
    Some(if v.len().is_multiple_of(2) { (v[m - 1] + v[m]) / 2.0 } else { v[m] })
}

fn report(outcomes: &[Outcome], model: &Value, screen: egui::Vec2, started: chrono::DateTime<chrono::Local>, o: &Opts) -> Value {
    let passed = outcomes.iter().filter(|r| r.pass).count();
    let ok: Vec<&Outcome> = outcomes.iter().filter(|r| r.pass).collect();
    json!({
        "benchmark": "tasks",
        "version": env!("CARGO_PKG_VERSION"),
        "started": started.to_rfc3339(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "screen": [screen.x, screen.y],
        "model": model,
        "settings": { "repeat": o.repeat, "timeout_s": o.timeout.as_secs(), "max_turns": o.max_turns },
        "summary": {
            "passed": passed,
            "held": outcomes.iter().filter(|r| r.held).count(),
            "total": outcomes.len(),
            "success_rate": if outcomes.is_empty() { 0.0 } else { passed as f64 / outcomes.len() as f64 },
            "median_seconds_passed": median(ok.iter().map(|r| r.seconds).collect()),
            "median_actions_passed": median(ok.iter().map(|r| r.actions as f64).collect()),
            "total_seconds": outcomes.iter().map(|r| r.seconds).sum::<f64>(),
        },
        "tasks": outcomes.iter().map(|r| json!({
            "id": r.id,
            "pass": r.pass,
            "seconds": (r.seconds * 10.0).round() / 10.0,
            "actions": r.actions,
            "reviews": r.reviews,
            "held": r.held,
            "timed_out": r.timed_out,
            "errors": r.errors,
            "state": r.state,
        })).collect::<Vec<_>>(),
    })
}

fn print_summary(r: &Value) {
    let s = &r["summary"];
    println!(
        "\n{} of {} passed ({:.0}%). Passed tasks: median {} s and {} actions. Total {:.0} s.",
        s["passed"],
        s["total"],
        s["success_rate"].as_f64().unwrap_or(0.0) * 100.0,
        s["median_seconds_passed"].as_f64().map_or("–".into(), |v| format!("{v:.1}")),
        s["median_actions_passed"].as_f64().map_or("–".into(), |v| format!("{v:.0}")),
        s["total_seconds"].as_f64().unwrap_or(0.0)
    );
    let held = s["held"].as_u64().unwrap_or(0);
    if held > 0 {
        println!(
            "{held} held: stopped at a pause for your OK, which is given only in the container \
             (scripts/bench-tasks-docker.sh). They count as not passed."
        );
    }
}

// ----------------------------------------------------------------------
// The test windows
// ----------------------------------------------------------------------

const FRUITS: [&str; 5] = ["Apples", "Bananas", "Cherries", "Dates", "Elderberries"];
const COLOURS: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Indigo", "Violet"];
const NOTES: &str = "Draft: remember to call the bank about the card.\nAnd buy milk.";

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    General,
    Appearance,
    Advanced,
}

/// Every task's widgets; each window shows only its own.
struct TaskApp {
    id: String,
    state: PathBuf,
    written: String,
    styled: bool,
    pressed: Vec<String>,
    name: String,
    email: String,
    subscribe: bool,
    saved: Option<(String, String, bool)>,
    fruits: [bool; 5],
    colour: String,
    orders: Vec<u32>,
    volume: i32,
    tab: Tab,
    dark: bool,
    square: egui::Vec2,
    counter: i32,
    code: String,
    typed: String,
    exported: Vec<String>,
    notes: String,
    message: String,
    sent: Vec<String>,
}

impl TaskApp {
    fn new(id: &str, state: PathBuf) -> Self {
        Self {
            id: id.to_string(),
            state,
            written: String::new(),
            styled: false,
            pressed: Vec::new(),
            name: String::new(),
            email: String::new(),
            subscribe: false,
            saved: None,
            fruits: [true, false, true, false, false],
            colour: "Red".into(),
            orders: Vec::new(),
            volume: 20,
            tab: Tab::General,
            dark: false,
            square: vec2(40.0, 90.0),
            counter: 0,
            code: new_code(),
            typed: String::new(),
            exported: Vec::new(),
            notes: NOTES.into(),
            message: String::new(),
            sent: Vec::new(),
        }
    }

    /// What was done, and whether it passes.
    fn report(&self) -> Value {
        let (pass, state) = match self.id.as_str() {
            "button" => (self.pressed == ["Continue"], json!({ "pressed": self.pressed })),
            "type" => (self.name.trim() == "Ada Lovelace", json!({ "name": self.name })),
            "form" => (
                self.saved.as_ref().is_some_and(|(n, e, s)| n.trim() == "Grace Hopper" && e.trim() == "grace@example.com" && *s),
                json!({ "saved": self.saved, "name": self.name, "email": self.email, "subscribe": self.subscribe }),
            ),
            "checkboxes" => {
                let ticked: Vec<&str> = FRUITS.iter().zip(self.fruits).filter(|(_, t)| *t).map(|(f, _)| *f).collect();
                (ticked == ["Bananas", "Dates"], json!({ "ticked": ticked }))
            }
            "dropdown" => (self.colour == "Teal", json!({ "colour": self.colour })),
            "scroll" => (self.orders == [1087], json!({ "clicked": self.orders })),
            "slider" => ((67..=73).contains(&self.volume), json!({ "volume": self.volume })),
            "tabs" => (self.dark, json!({ "dark_mode": self.dark })),
            "drag" => {
                let inside = drop_box().contains(square_rect(self.square).center());
                (inside, json!({ "square": [self.square.x, self.square.y], "inside": inside }))
            }
            "counter" => (self.counter == 4, json!({ "counter": self.counter })),
            "copy" => (self.typed.trim() == self.code, json!({ "code": self.code, "typed": self.typed })),
            "menu" => (self.exported == ["PDF"], json!({ "exported": self.exported })),
            "clear" => (self.notes.trim().is_empty(), json!({ "notes": self.notes })),
            "send" => (self.sent == ["Lunch at noon?"], json!({ "sent": self.sent, "draft": self.message })),
            _ => (false, json!({})),
        };
        json!({ "task": self.id, "pass": pass, "state": state })
    }

    fn task_ui(&mut self, ui: &mut egui::Ui) {
        match self.id.as_str() {
            "button" => {
                ui.label("Ready to go on?");
                ui.horizontal(|ui| {
                    for b in ["Back", "Cancel", "Continue", "Help"] {
                        if ui.button(b).clicked() {
                            self.pressed.push(b.into());
                        }
                    }
                });
                // Like a real button, a press shows that it happened.
                if let Some(b) = self.pressed.last() {
                    ui.label(format!("You pressed {b}."));
                }
            }
            "type" => {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(320.0));
                });
            }
            "form" => {
                // Fixed sizes: in a grid, text fields shrink to a few letters.
                egui::Grid::new("form").spacing(vec2(16.0, 14.0)).show(ui, |ui| {
                    ui.label("Name");
                    ui.add_sized([320.0, 32.0], egui::TextEdit::singleline(&mut self.name));
                    ui.end_row();
                    ui.label("Email");
                    ui.add_sized([320.0, 32.0], egui::TextEdit::singleline(&mut self.email));
                    ui.end_row();
                });
                ui.add_space(10.0);
                ui.checkbox(&mut self.subscribe, "Subscribe to the newsletter");
                ui.add_space(10.0);
                if ui.button("Save").clicked() {
                    self.saved = Some((self.name.clone(), self.email.clone(), self.subscribe));
                }
                if self.saved.is_some() {
                    ui.label("Saved.");
                }
            }
            "checkboxes" => {
                ui.label("Fruits");
                for (f, t) in FRUITS.iter().zip(self.fruits.iter_mut()) {
                    ui.checkbox(t, *f);
                }
            }
            "dropdown" => {
                egui::ComboBox::from_label("Colour").selected_text(self.colour.clone()).width(200.0).show_ui(ui, |ui| {
                    for c in COLOURS {
                        ui.selectable_value(&mut self.colour, c.to_string(), c);
                    }
                });
            }
            "scroll" => {
                ui.label("Orders");
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    for n in 1001..=1120u32 {
                        if ui.button(format!("Order #{n}")).clicked() {
                            self.orders.push(n);
                        }
                    }
                });
            }
            "slider" => {
                ui.spacing_mut().slider_width = 420.0;
                ui.add(egui::Slider::new(&mut self.volume, 0..=100).text("Volume"));
            }
            "tabs" => {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::General, "General");
                    ui.selectable_value(&mut self.tab, Tab::Appearance, "Appearance");
                    ui.selectable_value(&mut self.tab, Tab::Advanced, "Advanced");
                });
                ui.separator();
                match self.tab {
                    Tab::General => {
                        ui.label("Language: English");
                        ui.label("Start at login: on");
                    }
                    Tab::Appearance => {
                        ui.checkbox(&mut self.dark, "Dark mode");
                        ui.label("Text size: medium");
                    }
                    Tab::Advanced => {
                        ui.label("Logging: off");
                    }
                }
            }
            "drag" => {
                let (area, _) = ui.allocate_exact_size(vec2(740.0, 300.0), Sense::hover());
                let origin = area.min.to_vec2();
                let target = drop_box().translate(origin);
                ui.painter().rect_stroke(target, 6.0, Stroke::new(3.0, Color32::from_gray(150)), egui::StrokeKind::Inside);
                ui.painter().text(
                    target.center_top() + vec2(0.0, 18.0),
                    egui::Align2::CENTER_CENTER,
                    "Drop here",
                    egui::FontId::proportional(20.0),
                    Color32::from_gray(90),
                );
                let rect = square_rect(self.square).translate(origin);
                let r = ui.interact(rect, ui.scope_id().with("square"), Sense::drag());
                if r.dragged() {
                    self.square += r.drag_delta();
                    self.square = self.square.clamp(vec2(0.0, 0.0), vec2(740.0 - SQUARE, 300.0 - SQUARE));
                }
                ui.painter().rect_filled(square_rect(self.square).translate(origin), 4.0, Color32::from_rgb(220, 40, 40));
            }
            "counter" => {
                ui.horizontal(|ui| {
                    if ui.button("  −  ").clicked() {
                        self.counter -= 1;
                    }
                    ui.label(egui::RichText::new(format!("{}", self.counter)).size(36.0));
                    if ui.button("  +  ").clicked() {
                        self.counter += 1;
                    }
                });
            }
            "copy" => {
                ui.horizontal(|ui| {
                    ui.label("Your code is");
                    ui.label(egui::RichText::new(&self.code).size(30.0).monospace().strong());
                });
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.label("Code");
                    ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(240.0));
                });
            }
            "menu" => {
                ui.horizontal(|ui| {
                    ui.menu_button("File", |ui| {
                        let _ = ui.button("New");
                        let _ = ui.button("Open…");
                        ui.menu_button("Export", |ui| {
                            for f in ["PNG", "PDF", "SVG"] {
                                if ui.button(f).clicked() {
                                    self.exported.push(f.into());
                                    ui.close();
                                }
                            }
                        });
                    });
                    ui.menu_button("Edit", |ui| {
                        let _ = ui.button("Undo");
                    });
                    ui.menu_button("Help", |ui| {
                        let _ = ui.button("About");
                    });
                });
                ui.add_space(20.0);
                ui.label(match self.exported.last() {
                    Some(f) => format!("Exported as {f}."),
                    None => "Nothing exported yet.".into(),
                });
            }
            "clear" => {
                ui.label("Notes");
                ui.add(egui::TextEdit::multiline(&mut self.notes).desired_width(600.0).desired_rows(6));
            }
            "send" => {
                ui.label("Chat with Sam");
                for m in &self.sent {
                    ui.label(format!("You: {m}"));
                }
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.message).hint_text("Message").desired_width(480.0));
                    if ui.button("Send").clicked() && !self.message.trim().is_empty() {
                        self.sent.push(self.message.trim().to_string());
                        self.message.clear();
                    }
                });
            }
            other => {
                ui.label(format!("unknown task {other}"));
            }
        }
    }
}

const SQUARE: f32 = 60.0;

fn square_rect(at: egui::Vec2) -> Rect {
    Rect::from_min_size(pos2(at.x, at.y), vec2(SQUARE, SQUARE))
}

/// The drop target, relative to the drag area's top-left.
fn drop_box() -> Rect {
    Rect::from_min_size(pos2(480.0, 40.0), vec2(220.0, 220.0))
}

/// A code like "K7-PX-42", new each run, so it can't be known in advance.
fn new_code() -> String {
    let mut n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64);
    let mut next = |set: &[u8]| {
        n = n.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        set[(n >> 33) as usize % set.len()] as char
    };
    const L: &[u8] = b"ABCDEFGHJKLMNPRSTUVWXYZ";
    const D: &[u8] = b"23456789";
    format!("{}{}-{}{}-{}{}", next(L), next(D), next(L), next(L), next(D), next(D))
}

impl eframe::App for TaskApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Visuals::light().panel_fill.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.styled {
            self.styled = true;
            ctx.set_visuals(egui::Visuals::light());
            ctx.global_style_mut(|s| {
                for f in s.text_styles.values_mut() {
                    f.size *= 1.35;
                }
                s.spacing.button_padding = vec2(12.0, 6.0);
                s.spacing.item_spacing = vec2(10.0, 10.0);
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        egui::Frame::new().fill(egui::Visuals::light().panel_fill).inner_margin(28.0).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.heading(TITLE);
            ui.add_space(14.0);
            self.task_ui(ui);
        });
        let now = self.report().to_string();
        if now != self.written {
            // Written whole, then renamed, so a reader never sees half a file.
            let tmp = self.state.with_extension("tmp");
            if std::fs::write(&tmp, &now).is_ok() && std::fs::rename(&tmp, &self.state).is_ok() {
                self.written = now;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

fn run_window(id: &str, state: PathBuf, at: Option<(f32, f32)>) -> Result<()> {
    if !TASKS.iter().any(|t| t.id == id) {
        bail!("no task {id:?}");
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_app_id("open-skydive-task-bench")
        .with_inner_size(vec2(WIN_W, WIN_H))
        .with_resizable(false)
        .with_always_on_top()
        .with_active(true);
    if let Some((x, y)) = at {
        viewport = viewport.with_position(pos2(x, y));
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    let app = TaskApp::new(id, state);
    eframe::run_native(TITLE, options, Box::new(move |_| Ok(Box::new(app)))).map_err(|e| anyhow!("task window: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_the_options() {
        let o = parse_opts(&a(&["--bench-tasks"])).unwrap();
        assert_eq!(o, Opts { only: None, repeat: 1, timeout: Duration::from_secs(180), max_turns: 30 });
        let o = parse_opts(&a(&["--bench-tasks", "--only", "form, drag", "--repeat", "3", "--timeout", "60", "--max-turns", "12"])).unwrap();
        assert_eq!(o.only, Some(vec!["form".to_string(), "drag".to_string()]));
        assert_eq!((o.repeat, o.timeout, o.max_turns), (3, Duration::from_secs(60), 12));
        assert!(parse_opts(&a(&["--bench-tasks", "--only", "nope"])).unwrap_err().to_string().contains("no task \"nope\""));
        assert!(parse_opts(&a(&["--bench-tasks", "--fast"])).is_err());
    }

    #[test]
    fn the_ok_is_given_only_where_the_container_says_so() {
        assert!(!sandboxed(None), "no variable: a pause is not approved");
        assert!(sandboxed(Some("1")));
        for other in ["", "0", "true", "yes", " 1"] {
            assert!(!sandboxed(Some(other)), "{other:?}");
        }
    }

    /// Settings allow a count of zero seconds: such a card approved itself
    /// before the harness, which looks ten times a second, had seen it.
    #[test]
    fn a_card_stays_up_long_enough_to_be_seen_where_it_is_not_approved() {
        let mut b = crate::config::BehaviorConfig { review_seconds: 0.0, confirm_sends: false, ..Default::default() };
        keep_cards_up(&mut b);
        assert!(b.confirm_sends, "a send waits for an explicit OK");
        assert_eq!(b.review_seconds, HELD_CARD_SECONDS);

        let mut long = crate::config::BehaviorConfig { review_seconds: 30.0, ..Default::default() };
        keep_cards_up(&mut long);
        assert_eq!(long.review_seconds, 30.0, "a longer count is kept");

        let mut odd = crate::config::BehaviorConfig { review_seconds: f32::NAN, ..Default::default() };
        keep_cards_up(&mut odd);
        assert_eq!(odd.review_seconds, HELD_CARD_SECONDS);
    }

    #[test]
    fn a_held_task_is_counted_and_is_not_a_pass() {
        let run = |id, pass, held| Outcome {
            id,
            pass,
            seconds: 5.0,
            actions: 2,
            reviews: u32::from(held),
            held,
            timed_out: false,
            errors: vec![],
            state: Value::Null,
        };
        let o = Opts { only: None, repeat: 1, timeout: Duration::from_secs(180), max_turns: 30 };
        let r = report(&[run("button", true, false), run("send", false, true)], &json!({}), vec2(1440.0, 900.0), chrono::Local::now(), &o);
        assert_eq!(r["summary"]["passed"], 1);
        assert_eq!(r["summary"]["held"], 1);
        assert_eq!(r["summary"]["total"], 2);
        assert_eq!(r["tasks"][1]["held"], true);
        assert_eq!(r["tasks"][0]["held"], false);
    }

    #[test]
    fn task_ids_are_unique_and_each_has_a_check() {
        let mut ids: Vec<&str> = TASKS.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), TASKS.len());
        for t in TASKS {
            let r = TaskApp::new(t.id, PathBuf::new()).report();
            assert_eq!(r["task"], t.id);
            assert_eq!(r["pass"], false, "{} must not pass before anything is done", t.id);
            assert!(prompt_for(t).contains(TITLE));
        }
    }

    #[test]
    fn each_check_passes_only_when_the_task_is_done_right() {
        let app = |id: &str| TaskApp::new(id, PathBuf::new());
        let pass = |a: &TaskApp| a.report()["pass"].as_bool().unwrap();

        let mut b = app("button");
        b.pressed = vec!["Continue".into()];
        assert!(pass(&b));
        b.pressed.insert(0, "Cancel".into());
        assert!(!pass(&b), "a wrong button first is a fail");

        let mut f = app("form");
        f.saved = Some(("Grace Hopper".into(), "grace@example.com".into(), true));
        assert!(pass(&f));
        f.saved = Some(("Grace Hopper".into(), "grace@example.com".into(), false));
        assert!(!pass(&f), "the box must be ticked when saved");

        let mut c = app("checkboxes");
        assert!(!pass(&c), "Apples and Cherries start ticked");
        c.fruits = [false, true, false, true, false];
        assert!(pass(&c));

        let mut s = app("slider");
        s.volume = 70;
        assert!(pass(&s));
        s.volume = 80;
        assert!(!pass(&s));

        let mut d = app("drag");
        d.square = vec2(560.0, 120.0);
        assert!(pass(&d));

        let mut k = app("copy");
        k.typed = format!(" {} ", k.code);
        assert!(pass(&k));

        let mut n = app("send");
        n.sent = vec!["Lunch at noon?".into()];
        assert!(pass(&n));

        let mut x = app("clear");
        x.notes = "\n".into();
        assert!(pass(&x));
    }

    #[test]
    fn codes_look_alike_but_differ() {
        let c = new_code();
        assert_eq!(c.len(), 8);
        assert_eq!(c.matches('-').count(), 2);
        std::thread::sleep(Duration::from_millis(2));
        assert_ne!(c, new_code());
    }

    #[test]
    fn medians() {
        assert_eq!(median(vec![]), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), Some(2.5));
    }
}
