//! Voice input with early start.
//!
//! The microphone is recorded continuously while listening. A segmenter cuts
//! the audio at natural pauses and each phrase is transcribed and sent to the
//! agent right away, so Open Skydive starts on the first part of a request while
//! you are still describing the rest, and later phrases arrive as live
//! direction mid-task.

use crate::agent::AgentCmd;
use crate::config::{SpeechEngine, VoiceConfig};
use crate::shared::{Shared, Status};
use anyhow::{anyhow, bail, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TARGET_RATE: u32 = 16_000;
const TICK: Duration = Duration::from_millis(50);
const MAX_PHRASE_SECS: f32 = 12.0;
/// Utterances up to this long, followed by this much silence, are cut early
/// while a task or reply is running (spoken commands).
const QUICK_PHRASE_SECS: f32 = 1.1;
const QUICK_PAUSE_SECS: f32 = 0.4;
/// While the agent speaks its voice keeps the microphone busy; the phrase
/// being collected keeps only this much (older audio is its own voice).
const SPEAKING_KEEP_SECS: f32 = 3.0;
/// In a live call, how long one recognition runs while the model talks.
const LIVE_STREAM_KEEP_SECS: f32 = 15.0;

/// The last `n` words of a growing transcript (where an interruption is).
fn recent_words(text: &str, n: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    words[words.len().saturating_sub(n)..].join(" ")
}

struct Buf {
    samples: Mutex<Vec<f32>>,
    rate: AtomicU32,
    recording: AtomicBool,
}

pub struct Voice {
    shared: Arc<Shared>,
    agent: Sender<AgentCmd>,
    stream: Option<cpal::Stream>,
    buf: Arc<Buf>,
    /// This microphone session opened a live call (it may still be
    /// connecting): turning the microphone off hangs it up.
    live_requested: bool,
    /// The microphone is a script, not a device ([`scripted_mic`]).
    scripted: bool,
}

impl Voice {
    pub fn new(shared: Arc<Shared>, agent: Sender<AgentCmd>) -> Self {
        Self {
            shared,
            agent,
            stream: None,
            live_requested: false,
            scripted: false,
            buf: Arc::new(Buf {
                samples: Mutex::new(Vec::new()),
                rate: AtomicU32::new(TARGET_RATE),
                recording: AtomicBool::new(false),
            }),
        }
    }

    pub fn is_listening(&self) -> bool {
        self.stream.is_some() || self.scripted
    }

    /// A live call is on (or connecting) from this microphone session.
    pub fn in_call(&self) -> bool {
        self.live_requested && self.is_listening()
    }

    pub fn toggle(&mut self) {
        if self.is_listening() {
            self.stop();
        } else if let Err(e) = self.start() {
            self.shared
                .push_feed(crate::shared::FeedKind::Error, format!("Microphone: {e:#}"));
        }
    }

    pub fn start(&mut self) -> Result<()> {
        if self.is_listening() {
            return Ok(());
        }
        let cfg = self.shared.config.read().voice.clone();
        if !cfg.enabled {
            bail!("voice input is turned off in the config");
        }
        if let Some(script) = std::env::var_os("OPEN_SKYDIVE_MIC_SCRIPT") {
            // A whole call without a voice: the microphone reads a script.
            self.buf.rate.store(SCRIPT_RATE, Ordering::SeqCst);
            self.buf.samples.lock().clear();
            self.buf.recording.store(true, Ordering::SeqCst);
            let buf = self.buf.clone();
            std::thread::Builder::new()
                .name("scripted-mic".into())
                .spawn(move || scripted_mic(std::path::Path::new(&script), &buf))?;
            self.scripted = true;
            return self.listen(cfg);
        }
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| anyhow!("no microphone found"))?;
        let supported = device.default_input_config()?;
        let channels = supported.channels() as usize;
        self.buf.rate.store(supported.sample_rate(), Ordering::SeqCst);
        self.buf.samples.lock().clear();
        let config = supported.config();
        let buf = self.buf.clone();

        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config,
                move |data: &[f32], _| push_frames(&buf, data.iter().copied(), channels),
                |e| log::warn!("microphone: {e}"),
                None,
            )?,
            cpal::SampleFormat::I16 => device.build_input_stream(
                config,
                move |data: &[i16], _| {
                    push_frames(&buf, data.iter().map(|s| *s as f32 / 32768.0), channels)
                },
                |e| log::warn!("microphone: {e}"),
                None,
            )?,
            cpal::SampleFormat::U16 => device.build_input_stream(
                config,
                move |data: &[u16], _| {
                    push_frames(
                        &buf,
                        data.iter().map(|s| (*s as f32 - 32768.0) / 32768.0),
                        channels,
                    )
                },
                |e| log::warn!("microphone: {e}"),
                None,
            )?,
            other => bail!("unsupported microphone sample format {other:?}"),
        };
        stream.play()?;
        self.stream = Some(stream);
        self.buf.recording.store(true, Ordering::SeqCst);
        self.listen(cfg)
    }

    /// Start hearing what the microphone gives, and open a live call if
    /// one is set up.
    fn listen(&mut self, cfg: VoiceConfig) -> Result<()> {
        // Segmenter → transcriber pipeline. Phrases are transcribed in order
        // on one thread so they reach the agent in the order spoken.
        let (seg_tx, seg_rx) = crossbeam_channel::unbounded::<Phrase>();
        let shared = self.shared.clone();
        let agent = self.agent.clone();
        let vcfg = cfg.clone();
        std::thread::Builder::new()
            .name("transcriber".into())
            .spawn(move || transcriber(shared, agent, vcfg, seg_rx))?;
        // With a realtime model set up, the microphone opens a live call:
        // audio and screen video stream straight to the model.
        let rt = self.shared.config.read().realtime.clone();
        let call = rt.enabled && rt.api_key().is_some();
        // The call's voice comes back in through the microphone: it is
        // taken out on the way in. A scripted microphone hears no speakers.
        let cancel_echo = call && rt.speak && rt.echo_cancellation && !self.scripted;
        let shared = self.shared.clone();
        let agent = self.agent.clone();
        let buf = self.buf.clone();
        std::thread::Builder::new()
            .name("segmenter".into())
            .spawn(move || segmenter(shared, agent, buf, cfg, seg_tx, cancel_echo))?;

        if !self.shared.running.load(Ordering::SeqCst) {
            self.shared.set_status(Status::Listening);
        }
        log::info!("microphone on (live call: {call}, echo cancellation: {cancel_echo})");
        if call {
            self.live_requested = true;
            let _ = self.agent.send(AgentCmd::Live(true));
        }
        self.shared.ui.lock().live_transcript.clear();
        Ok(())
    }

    pub fn stop(&mut self) {
        log::info!("microphone off");
        // Also while the call is still connecting (`live` not yet set):
        // the agent reads this after `Live(true)` and ends the call.
        if std::mem::take(&mut self.live_requested) || self.shared.live.load(Ordering::SeqCst) {
            let _ = self.agent.send(AgentCmd::Live(false));
        }
        self.buf.recording.store(false, Ordering::SeqCst);
        self.scripted = false;
        if let Some(s) = self.stream.take() {
            let _ = s.pause();
            drop(s);
        }
        if self.shared.status() == Status::Listening {
            self.shared.set_status(Status::Idle);
        }
        self.shared.ui.lock().mic_levels.clear();
    }
}

/// The microphone's sound of one live call, kept as a WAV file
/// (`privacy.keep_call_audio`). It is what the microphone heard, also
/// while the model spoke. The file is whole at any moment, so a call that
/// ends with the app being closed leaves a file that plays.
struct CallAudio {
    writer: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    /// Samples written since the file was last made whole.
    loose: usize,
    rate: u32,
}

impl CallAudio {
    /// A new file in the data folder's `recordings`, named for the time it
    /// starts at and readable only by its owner.
    fn start(rate: u32) -> Option<Self> {
        let dir = crate::config::Config::data_dir().join("recordings");
        Self::start_in(&dir, rate)
    }

    fn start_in(dir: &std::path::Path, rate: u32) -> Option<Self> {
        let path = dir.join(format!("call-{}.wav", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        let spec = hound::WavSpec { channels: 1, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        // The file is the owner's from the moment it exists, and so is the
        // folder: nobody else on the computer gets to read a call.
        let made = owners_folder(dir)
            .and_then(|()| owners_file(&path))
            .map_err(|e| e.to_string())
            .and_then(|file| hound::WavWriter::new(std::io::BufWriter::new(file), spec).map_err(|e| e.to_string()));
        match made {
            Ok(writer) => {
                log::info!("microphone: keeping this call's sound in {}", path.display());
                Some(Self { writer, loose: 0, rate })
            }
            Err(e) => {
                log::warn!("microphone: this call's sound is not kept: {}: {e}", path.display());
                None
            }
        }
    }

    fn add(&mut self, samples: &[f32]) {
        for s in samples {
            let _ = self.writer.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16);
        }
        self.loose += samples.len();
        // Every two seconds the file is made whole.
        if self.loose >= self.rate as usize * 2 {
            let _ = self.writer.flush();
            self.loose = 0;
        }
    }
}

/// Make `dir` and the folders above it, `dir` itself for its owner alone.
fn owners_folder(dir: &std::path::Path) -> std::io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    if let Some(above) = dir.parent() {
        std::fs::create_dir_all(above)?;
    }
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        make.mode(0o700);
    }
    make.create(dir)
}

/// A new file that only its owner can read or write. It fails when a
/// file of that name is there already.
fn owners_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(path)
}

/// The rate a scripted microphone speaks at.
const SCRIPT_RATE: u32 = 24_000;

/// A microphone that reads a script, to run a whole call without a voice
/// (`OPEN_SKYDIVE_MIC_SCRIPT=<file>`). Each line of the file is spoken by
/// the system voice (`OPEN_SKYDIVE_MIC_VOICE`, "Yelda" if unset). A line
/// "wait 8" is eight seconds of silence, and a line that starts with # is
/// skipped. "{code}" in a line becomes the number on the review card that
/// waits when the line is spoken (0 if none does). A line "play file.m4a"
/// plays a recording, so that a person's own voice can be heard again and
/// again: any sound file `afconvert` reads, its path taken from the
/// script's folder. Between the lines, before a line, and after the last
/// one the microphone hears silence. It speaks with the `say` command, so
/// it works on macOS only.
///
/// The sounds of the spoken lines are made ahead, from the start of the
/// call on, by a thread of its own and in the script's order. On a
/// machine under load `say` takes seconds, and each line was late by
/// that. A line that was made ahead begins after as much silence as its
/// sound took to make, in steps of a tenth of a second, and after
/// [`LINE_LEAD`] at most. If its sound is not there by then, it begins
/// as soon as the sound is there. A line with "{code}" and a recording
/// are made when their turn comes, as before: a card's number is known
/// only then, and a recording is read as it is then. Such a line is
/// still late on a machine under load.
fn scripted_mic(script: &std::path::Path, buf: &Arc<Buf>) {
    let voice = std::env::var("OPEN_SKYDIVE_MIC_VOICE").unwrap_or_else(|_| "Yelda".into());
    let lines = match std::fs::read_to_string(script) {
        Ok(text) => text,
        Err(e) => {
            log::warn!("scripted microphone: {}: {e}", script.display());
            String::new()
        }
    };
    // In real time, a tenth of a second at once. False when the microphone was turned off.
    let hear = |samples: &[f32]| -> bool {
        for chunk in samples.chunks(SCRIPT_RATE as usize / 10) {
            if !buf.recording.load(Ordering::SeqCst) {
                return false;
            }
            buf.samples.lock().extend_from_slice(chunk);
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    };
    let silence = |seconds: f32| hear(&vec![0.0; (seconds.max(0.0) * SCRIPT_RATE as f32) as usize]);
    let lines = script_of(&lines);
    let folder = script.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let (to_loop, from_maker) = crossbeam_channel::unbounded();
    let to_make: Vec<(usize, String)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, item)| match item {
            Scripted::Line(line) if made_ahead(line) => Some((at, line.clone())),
            _ => None,
        })
        .collect();
    let maker = {
        let (voice, folder, buf) = (voice.clone(), folder.clone(), buf.clone());
        move || {
            for (at, line) in to_make {
                let began = Instant::now();
                // Ends when the microphone is turned off.
                let sound = sound_of(&line, &voice, &folder, || {
                    std::thread::sleep(Duration::from_millis(100));
                    buf.recording.load(Ordering::SeqCst)
                });
                let Some(sound) = sound else { return };
                if to_loop.send((at, sound, began.elapsed())).is_err() {
                    return;
                }
            }
        }
    };
    // A thread that cannot be started sends nothing, and each line is
    // then made when its turn comes.
    let _ = std::thread::Builder::new().name("scripted-mic-lines".into()).spawn(maker);
    let mut ahead = MadeAhead::new(from_maker);
    // The call needs a moment to connect.
    if !silence(4.0) {
        return;
    }
    for (at, item) in lines.iter().enumerate() {
        let written = match item {
            Scripted::Wait(seconds) => {
                if !silence(*seconds) {
                    return;
                }
                continue;
            }
            Scripted::Line(line) => line,
        };
        // "{code}" is the number on the review card that waits now.
        let line = &written.replace("{code}", &crate::agent::CARD_NUMBER.load(Ordering::SeqCst).to_string());
        log::info!("scripted microphone: {line:?}");
        let turn = Instant::now();
        // A microphone hears the room while a line is made, so this one
        // hears silence: with no sound at all before a line, what listens
        // gets its first word out of nothing, which no real microphone
        // gives it.
        let (samples, lead) = loop {
            match if made_ahead(written) { ahead.sound(at) } else { Sound::NotComing } {
                Sound::Here(sound, took) => break (sound, lead_of(took)),
                Sound::OnItsWay => {
                    if !silence(0.1) {
                        return;
                    }
                }
                // Made now, with silence for as long as that takes.
                Sound::NotComing => match sound_of(line, &voice, &folder, || silence(0.1)) {
                    Some(sound) => break (sound, Duration::ZERO),
                    // The call is over.
                    None => return,
                },
            }
        };
        while turn.elapsed() < lead {
            if !silence(0.1) {
                return;
            }
        }
        if !hear(&samples) || !silence(1.0) {
            return;
        }
    }
    log::info!("scripted microphone: the script is over");
    while silence(1.0) {}
}

/// The longest silence that a scripted microphone hears before a line
/// whose sound was made ahead and is there at the line's turn. A line
/// whose sound `say` makes in a second or less begins after that long,
/// as it did when the sound was made at the line's turn. On a machine
/// under load `say` takes seconds (1.3 to 3.6 were measured for a line).
/// A "hayır" that a script says right after "gönder" then came after a
/// review card of two seconds had gone, in 11 of 16 calls of a count,
/// and the count showed nothing about the card.
const LINE_LEAD: Duration = Duration::from_millis(1000);

/// How long a line whose sound took `took` to make waits from its turn
/// on, before it is heard: that long in whole tenths of a second, and
/// [`LINE_LEAD`] at most. The loop waits in steps of a tenth, as it did
/// while a sound was made at its turn. The few milliseconds that `took`
/// has over a whole step would cost one more step for each line.
fn lead_of(took: Duration) -> Duration {
    Duration::from_millis((took.as_millis() / 100 * 100) as u64).min(LINE_LEAD)
}

/// One line of a microphone's script.
#[derive(Debug, PartialEq)]
enum Scripted {
    /// Seconds of silence.
    Wait(f32),
    /// A line to speak, or "play file" for a recording.
    Line(String),
}

/// The lines of a script. An empty line and one that starts with # are
/// skipped.
fn script_of(text: &str) -> Vec<Scripted> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| match line.strip_prefix("wait ").and_then(|seconds| seconds.trim().parse::<f32>().ok()) {
            Some(seconds) => Scripted::Wait(seconds),
            None => Scripted::Line(line.to_string()),
        })
        .collect()
}

/// Whether the sound of a line can be made before the line's turn comes.
/// Not with "{code}": the number of the review card is known only when
/// the line is spoken. And not a recording: its file may be written
/// during the call.
fn made_ahead(line: &str) -> bool {
    !line.contains("{code}") && !line.starts_with("play ")
}

/// What the scripted microphone knows of a line's sound at its turn.
#[derive(Debug, PartialEq)]
enum Sound {
    /// It was made ahead, in this long.
    Here(Vec<f32>, Duration),
    /// It is being made, or a line before it is.
    OnItsWay,
    /// Nothing makes it ahead: the thread that does has ended, or was
    /// never started.
    NotComing,
}

/// The sounds that were made ahead, each with the place of its line in
/// the script and with how long it took to make.
struct MadeAhead {
    from_maker: Receiver<(usize, Vec<f32>, Duration)>,
    made: std::collections::HashMap<usize, (Vec<f32>, Duration)>,
    /// The maker has ended: nothing more comes.
    over: bool,
}

impl MadeAhead {
    fn new(from_maker: Receiver<(usize, Vec<f32>, Duration)>) -> Self {
        Self { from_maker, made: Default::default(), over: false }
    }

    /// The sound of the line at `at`, once: it is handed over.
    fn sound(&mut self, at: usize) -> Sound {
        loop {
            match self.from_maker.try_recv() {
                Ok((place, sound, took)) => {
                    self.made.insert(place, (sound, took));
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.over = true;
                    break;
                }
            }
        }
        match self.made.remove(&at) {
            Some((sound, took)) => Sound::Here(sound, took),
            None if self.over => Sound::NotComing,
            None => Sound::OnItsWay,
        }
    }
}

/// The sound of one scripted line: spoken by `voice`, or for "play file"
/// a recording from `folder`. `going` is called again and again while
/// the sound is made, and says whether to go on. `None`: it said not to.
/// A sound with nothing in it: the line could not be made.
fn sound_of(line: &str, voice: &str, folder: &std::path::Path, going: impl FnMut() -> bool) -> Option<Vec<f32>> {
    // A file of its own for each sound: two can be made at one time.
    static MADE: AtomicU64 = AtomicU64::new(0);
    let wav = std::env::temp_dir().join(format!("open-skydive-mic-{}-{}.wav", std::process::id(), MADE.fetch_add(1, Ordering::SeqCst)));
    let format = format!("LEI16@{SCRIPT_RATE}");
    let made = made_sound(
        SOUND_WAIT,
        || match line.strip_prefix("play ") {
            // A recording, made into the same kind of sound as a spoken line.
            Some(file) => {
                let mut convert = std::process::Command::new("/usr/bin/afconvert");
                convert.args(["-f", "WAVE", "-c", "1", "-d", &format]);
                convert.arg(folder.join(file.trim())).arg(&wav);
                convert
            }
            None => {
                let mut say = std::process::Command::new("/usr/bin/say");
                say.args(["-v", voice, "-o"]).arg(&wav).arg(format!("--data-format={format}")).arg(line);
                say
            }
        },
        going,
    );
    let samples = made.map(|spoken| match hound::WavReader::open(&wav) {
        Ok(mut reader) if spoken => reader.samples::<i16>().filter_map(|s| s.ok()).map(|s| s as f32 / 32768.0).collect(),
        _ => {
            log::warn!("scripted microphone: could not speak {line:?}");
            Vec::new()
        }
    });
    let _ = std::fs::remove_file(&wav);
    samples
}

/// How long the program that makes the sound of one scripted line may
/// take. A line of a script is a sentence or two, and `say` writes it in
/// well under a second.
const SOUND_WAIT: Duration = Duration::from_secs(20);

/// Run the program that makes the sound of one scripted line, and say
/// whether it ended well. It gets `limit` at most. A program that is
/// still running then is stopped, and tried once more.
///
/// While the program runs, `meanwhile` is called again and again. It
/// takes the time between two looks at the program, and says whether to
/// go on: the scripted microphone hears silence in it. `None`: it said
/// not to go on, and the program was stopped.
///
/// In a run of a test set `say` never ended on the first line of a call.
/// The script waited for it without a limit, so the call heard nothing
/// and could not be scored, and `say` was still there 23 minutes later.
fn made_sound(limit: Duration, mut program: impl FnMut() -> std::process::Command, mut meanwhile: impl FnMut() -> bool) -> Option<bool> {
    for last in [false, true] {
        let Ok(mut child) = program().spawn() else {
            return Some(false);
        };
        let began = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status.success()),
                Ok(None) if began.elapsed() < limit => {
                    if !meanwhile() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
                _ => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let then = if last { "" } else { ": trying once more" };
        log::warn!("scripted microphone: the program that makes a line's sound did not end in {:.0} seconds{then}", limit.as_secs_f32());
    }
    Some(false)
}

fn push_frames(buf: &Buf, data: impl Iterator<Item = f32>, channels: usize) {
    let mut s = buf.samples.lock();
    let mut acc = 0.0;
    for (i, v) in data.enumerate() {
        acc += v;
        if (i + 1) % channels.max(1) == 0 {
            s.push(acc / channels.max(1) as f32);
            acc = 0.0;
        }
    }
}

pub(crate) fn rms(s: &[f32]) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt()
}

/// A phrase on its way to the agent: recorded audio (server engine) or text
/// already recognised live (on-device engine).
/// What the user said, as audio to transcribe or as text, and when they
/// began to say it.
enum Phrase {
    Audio(Vec<f32>, u32, std::time::Instant),
    Text(String, std::time::Instant),
}

/// A live recognition that has been ended and is waiting for its final text.
struct Finishing {
    stream: system::Stream,
    since: std::time::Instant,
    /// When the user began to say the phrase.
    began: std::time::Instant,
}

fn segmenter(
    shared: Arc<Shared>,
    agent: Sender<AgentCmd>,
    buf: Arc<Buf>,
    cfg: VoiceConfig,
    out: Sender<Phrase>,
    cancel_echo: bool,
) {
    let mic_rate = buf.rate.load(Ordering::SeqCst).max(8000) as usize;
    // In a live call that plays on this computer the microphone comes in
    // through the echo canceller, and at its rate from there on.
    let mut echo = cancel_echo.then(|| crate::aec::Intake::new(mic_rate as u32));
    let rate = if echo.is_some() { crate::aec::RATE as usize } else { mic_rate };
    let tick = rate * TICK.as_millis() as usize / 1000;
    let pause = (cfg.pause_seconds.max(0.2) * rate as f32) as usize;
    // While working, a short word followed by a short pause ("stop", "wait")
    // is cut right away so spoken commands act almost instantly.
    let quick_pause = (QUICK_PAUSE_SECS * rate as f32) as usize;
    let quick_len = (QUICK_PHRASE_SECS * rate as f32) as usize;
    let max_len = (MAX_PHRASE_SECS * rate as f32) as usize;
    let speaking_keep = (SPEAKING_KEEP_SECS * rate as f32) as usize;
    let preroll = rate * 3 / 10;

    // On-device: recognise while the user talks (words arrive in ~0.3 s,
    // the agent can be cut off mid-sentence, and a phrase's text is ready
    // the moment they pause). Otherwise phrases go to the server as audio.
    let live = cfg.engine == SpeechEngine::System;
    let recognizer = if live {
        match system::Recognizer::new(cfg.language.as_deref()) {
            Ok(r) => Some(r),
            Err(e) => {
                shared.push_feed(crate::shared::FeedKind::Error, format!("Microphone: {e:#}"));
                None
            }
        }
    } else {
        None
    };
    // The phrase being recognised: stream, how far it has been fed, start.
    let mut stream: Option<(system::Stream, usize, std::time::Instant)> = None;
    let mut finishing: Vec<Finishing> = Vec::new();
    let mut last_partial = String::new();

    // Our own copy of the audio. The microphone callback only appends to
    // `buf.samples`; we take what it wrote each tick, so it never waits on us.
    let mut audio: Vec<f32> = Vec::new();
    let mut seg_start = 0usize;
    let mut scanned = 0usize;
    let mut first_voice: Option<usize> = None;
    let mut last_voice: Option<usize> = None;
    // Live call: microphone audio held back while the model's voice plays
    // (it would hear itself through the speakers and cut itself off).
    let mut held: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
    let hold_max = rate * 3;
    // The sound of the live call that is on, if it is kept.
    let mut kept: Option<CallAudio> = None;

    let send = |p: Phrase| {
        shared.phrases_in_flight.fetch_add(1, Ordering::SeqCst);
        if out.send(p).is_err() {
            shared.phrases_in_flight.fetch_sub(1, Ordering::SeqCst);
        }
    };
    let set_partial = |text: &str| {
        let mut ui = shared.ui.lock();
        if ui.live_partial != text {
            ui.live_partial = text.to_string();
            drop(ui);
            shared.repaint();
        }
    };

    loop {
        std::thread::sleep(TICK);
        let recording = buf.recording.load(Ordering::SeqCst);
        let before = audio.len();
        // What the microphone gave since the last tick, as it heard it.
        let mut fresh: Vec<f32> = Vec::new();
        match &mut echo {
            Some(echo) => {
                {
                    let mut s = buf.samples.lock();
                    fresh.extend_from_slice(&s);
                    s.clear();
                }
                let speaker = shared.speaker_tap.lock().clone();
                audio.extend(echo.take(&fresh, speaker.as_ref()));
            }
            None => {
                let mut s = buf.samples.lock();
                audio.append(&mut s);
            }
        }
        let len = audio.len();
        // A realtime model session takes the audio as it is recorded, except
        // while the model is talking: then it waits here, and goes out only
        // if the user talks over the model (see the barge-in below).
        let tap = shared.mic_tap.lock().clone();
        if tap.is_none() {
            // The call is over: its file is complete.
            kept = None;
        } else if shared.config.read().privacy.keep_call_audio {
            // What the microphone heard, with the model's voice in it:
            // not what the echo canceller made of it.
            let heard = if echo.is_some() { &fresh[..] } else { &audio[before..len] };
            if !heard.is_empty() {
                if kept.is_none() {
                    kept = CallAudio::start(mic_rate as u32);
                }
                if let Some(file) = &mut kept {
                    file.add(heard);
                }
            }
        }
        match &tap {
            Some(tap) if len > before => {
                if crate::speech::live_audible() {
                    held.extend(&audio[before..len]);
                    let extra = held.len().saturating_sub(hold_max);
                    held.drain(..extra);
                } else {
                    held.clear();
                    let _ = tap.try_send((audio[before..len].to_vec(), rate as u32));
                }
            }
            Some(_) => {}
            None => held.clear(),
        }

        // Level meter for the waveform in the bar.
        let mut levels = Vec::new();
        while scanned + tick <= len {
            let level = rms(&audio[scanned..scanned + tick]);
            if level > cfg.silence_threshold {
                if first_voice.is_none_or(|f| f < seg_start) {
                    first_voice = Some(scanned);
                }
                last_voice = Some(scanned + tick);
            }
            levels.push(level);
            scanned += tick;
        }
        if !levels.is_empty() {
            let mut ui = shared.ui.lock();
            ui.mic_levels.extend(levels);
            while ui.mic_levels.len() > 64 {
                ui.mic_levels.pop_front();
            }
            drop(ui);
            shared.repaint();
        }

        let speaking = crate::speech::is_speaking();
        // The agent's voice keeps the microphone busy: don't let it pile up.
        // A live stream is restarted on fresh audio for the same reason.
        if recording && speaking && len - seg_start > speaking_keep {
            seg_start = len - speaking_keep / 2;
            // In a live call a restart would lose the user's first words
            // ("stop") while the recogniser warms up again: keep it longer.
            let keep = if shared.live.load(Ordering::SeqCst) { LIVE_STREAM_KEEP_SECS } else { SPEAKING_KEEP_SECS };
            if let Some((_, _, started)) = &stream
                && started.elapsed().as_secs_f32() > keep
            {
                stream = None; // dropped: cancelled, it was only echo
                last_partial.clear();
            }
        }

        let voiced = last_voice.is_some_and(|v| v > seg_start);

        // Feed the live recogniser and watch what it hears.
        if let Some(rec) = &recognizer
            && recording
            && voiced
        {
            if stream.is_none() {
                let from = first_voice.filter(|f| *f >= seg_start).unwrap_or(seg_start).saturating_sub(preroll).max(seg_start);
                match system::Stream::start(rec, rate as u32) {
                    Ok(st) => stream = Some((st, from, std::time::Instant::now())),
                    Err(e) => log::warn!("live speech: {e:#}"),
                }
            }
            if let Some((st, fed, _)) = stream.as_mut() {
                if *fed < len {
                    st.append(&audio[*fed..len]);
                    *fed = len;
                }
                let partial = st.partial();
                if partial != last_partial {
                    last_partial = partial.clone();
                    set_partial(&partial);
                    // Talking over the agent cuts it off at once.
                    if shared.live.load(Ordering::SeqCst) {
                        if crate::speech::live_audible()
                            && let Some(mine) = crate::speech::interruption_with(&recent_words(&partial, 8), 3)
                            && let Some(tap) = &tap
                        {
                            log::info!("live barge-in: {mine:?}");
                            crate::speech::request_live_barge();
                            // The model gets what the user said since they
                            // started (and a little echo with it).
                            // The interruption is in the last moment; older held
                            // audio is mostly the model's own echo.
                            let since = stream.as_ref().map_or(0, |(_, _, t)| {
                                (t.elapsed().as_secs_f32() * rate as f32) as usize + preroll
                            });
                            let n = since.min(held.len()).min(rate * 3 / 2);
                            let words: Vec<f32> = held.iter().skip(held.len() - n).copied().collect();
                            held.clear();
                            let _ = tap.try_send((words, rate as u32));
                        }
                    } else if crate::speech::is_speaking()
                        && let Some(mine) = crate::speech::interruption(&partial)
                    {
                        barge_in(&shared, &agent, &mine);
                    }
                }
            }
        }

        let silence = last_voice.map(|v| len.saturating_sub(v)).unwrap_or(0);
        let paused = voiced && silence >= pause;
        let too_long = len - seg_start >= max_len;
        let working = shared.running.load(Ordering::SeqCst) || shared.chatting.load(Ordering::SeqCst) || speaking;
        let spoken = match (first_voice, last_voice) {
            (Some(f), Some(l)) if f >= seg_start && l > f => l - f,
            _ => usize::MAX,
        };
        let quick = working && voiced && spoken <= quick_len && silence >= quick_pause;
        // Mid-phrase: the agent waits for this before calling a task done.
        shared.user_speaking.store(recording && voiced && silence < pause, Ordering::SeqCst);
        let cut = if !recording {
            true
        } else if cfg.early_start {
            voiced && (paused || too_long || quick)
        } else {
            false
        };
        if cut {
            if voiced {
                match stream.take() {
                    Some((mut st, _, began)) => {
                        st.end();
                        // Counted as in flight until its text is sent.
                        shared.phrases_in_flight.fetch_add(1, Ordering::SeqCst);
                        finishing.push(Finishing { stream: st, since: std::time::Instant::now(), began });
                    }
                    None if recognizer.is_none() => {
                        let lasted = Duration::from_secs_f32((len - seg_start) as f32 / rate.max(1) as f32);
                        let began = std::time::Instant::now().checked_sub(lasted).unwrap_or_else(std::time::Instant::now);
                        send(Phrase::Audio(audio[seg_start..len].to_vec(), rate as u32, began))
                    }
                    None => {}
                }
            }
            stream = None;
            last_partial.clear();
            set_partial("");
            seg_start = len;
            first_voice = None;
            shared.user_speaking.store(false, Ordering::SeqCst);
        }

        // Ended streams: pass on the final text (or the last words heard,
        // if the final result is slow).
        let mut i = 0;
        while i < finishing.len() {
            let f = &finishing[i];
            let text = match f.stream.try_final() {
                Some(Ok(t)) => Some(t),
                Some(Err(e)) => {
                    log::warn!("live speech: {e}");
                    Some(f.stream.partial())
                }
                None if f.since.elapsed() > Duration::from_millis(900) || !recording => Some(f.stream.partial()),
                None => None,
            };
            match text {
                Some(t) => {
                    let began = finishing.remove(i).began;
                    // Already counted when the stream ended.
                    if out.send(Phrase::Text(t, began)).is_err() {
                        shared.phrases_in_flight.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                None => i += 1,
            }
        }

        if !recording {
            if finishing.is_empty() {
                buf.samples.lock().clear();
                set_partial("");
                return;
            }
            continue;
        }
        // Drop old silence and sent audio so memory stays bounded.
        if !voiced && len - seg_start > rate * 2 {
            seg_start = len - rate / 2;
        }
        if seg_start > rate * 4 {
            audio.drain(..seg_start);
            // `seg_start` can be past `scanned` (a cut jumps it to `len`).
            scanned = scanned.saturating_sub(seg_start);
            if let Some((_, fed, _)) = stream.as_mut() {
                *fed = fed.saturating_sub(seg_start);
            }
            last_voice = last_voice.map(|v| v.saturating_sub(seg_start));
            first_voice = first_voice.and_then(|v| v.checked_sub(seg_start));
            seg_start = 0;
        }
    }
}

/// The user talked over the agent: stop speaking, and stop or pause the
/// task if that is what they said.
fn barge_in(shared: &Shared, agent: &Sender<AgentCmd>, mine: &str) {
    log::info!("barge-in: {mine:?}");
    crate::speech::stop();
    crate::speech::note_barge_in();
    if matches!(
        crate::intent::classify(mine, false, false),
        Some(crate::intent::Intent::Stop | crate::intent::Intent::Pause)
    ) {
        crate::intent::handle(shared, agent, mine);
    }
    shared.repaint();
}


const HALLUCINATIONS: &[&str] = &[
    "you",
    "thank you.",
    "thank you",
    "thanks for watching!",
    "thanks for watching.",
    "bye.",
    ".",
];

fn transcriber(
    shared: Arc<Shared>,
    agent: Sender<AgentCmd>,
    cfg: VoiceConfig,
    rx: Receiver<Phrase>,
) {
    let http = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .tcp_nodelay(true)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            log::error!("http client: {e}");
            return;
        }
    };
    if cfg.engine == SpeechEngine::System
        && let Err(e) = system::authorize()
    {
        shared.push_feed(crate::shared::FeedKind::Error, format!("Microphone: {e:#}"));
        return;
    }
    /// Marks a phrase handled however its transcription ends.
    struct InFlight<'a>(&'a Shared);
    impl Drop for InFlight<'_> {
        fn drop(&mut self) {
            let _ = self.0.phrases_in_flight.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                Some(n.saturating_sub(1))
            });
        }
    }
    for phrase in rx.iter() {
        let _done = InFlight(&shared);
        let (result, began) = match phrase {
            Phrase::Text(t, began) => (Ok(t), began),
            Phrase::Audio(seg, rate, began) => (
                match cfg.engine {
                    SpeechEngine::System => system::transcribe(&seg, rate, cfg.language.as_deref()),
                    SpeechEngine::Api => transcribe(&http, &cfg, &seg, rate),
                },
                began,
            ),
        };
        // In a live session the model hears the audio itself. But while an
        // action waits for the user's OK, the call is not listening: it
        // stands still until the card is answered. So a spoken "yes", "no"
        // or "stop" is taken here, or the user would have to click.
        if shared.live.load(Ordering::SeqCst) {
            // A "yes" is not taken here: a card that waits is approved
            // with the digit it shows, through what the model hears.
            if let Ok(text) = &result
                && live_review_word(&shared.status(), text, began, crate::speech::live_audible())
                && !matches!(crate::intent::classify(text, true, false), Some(crate::intent::Intent::Yes))
                && crate::intent::handle(&shared, &agent, text.trim())
            {
                log::info!("live: the review was answered by voice");
            }
            continue;
        }
        match result {
            Ok(text) => {
                let t = text.trim().to_string();
                if t.is_empty() || HALLUCINATIONS.contains(&t.to_lowercase().as_str()) {
                    continue;
                }
                // Right after the user cut the agent off, the phrase starts
                // with the tail of its voice: keep only the user's part.
                let barged = crate::speech::barged_in_within(Duration::from_secs(6));
                let t = if barged {
                    let rest = crate::speech::strip_echo_prefix(&t);
                    if rest.is_empty() {
                        continue;
                    }
                    rest
                } else if crate::speech::is_echo(&t) {
                    // The microphone hearing the agent's own voice.
                    log::debug!("ignored echo: {t}");
                    continue;
                } else {
                    t
                };
                // The user talked over the agent: stop speaking. A bare
                // "stop"/"wait" only meant "be quiet": don't send it on.
                let was_speaking = crate::speech::is_speaking();
                crate::speech::stop();
                let idle = !shared.running.load(Ordering::SeqCst) && !shared.chatting.load(Ordering::SeqCst);
                if (was_speaking || barged)
                    && idle
                    && matches!(
                        crate::intent::classify(&t, false, false),
                        Some(crate::intent::Intent::Stop | crate::intent::Intent::Pause)
                    )
                {
                    continue;
                }
                {
                    let mut ui = shared.ui.lock();
                    if !ui.live_transcript.is_empty() {
                        ui.live_transcript.push(' ');
                    }
                    ui.live_transcript.push_str(&t);
                }
                // "stop", "wait", "go ahead"… act at once, without the model.
                if crate::intent::handle(&shared, &agent, &t) {
                    continue;
                }
                // A text-only answer only for plain conversation: anything
                // that asks for an action, mentions the screen, or follows a
                // task that just ended goes to the computer agent.
                // Hands-free, the microphone also hears talk that isn't for
                // us (a call, a TV, someone in the room): with a decider,
                // a phrase that isn't clearly a request is checked first.
                let dcfg = shared.config.read().decider.clone();
                if !shared.running.load(Ordering::SeqCst)
                    && !crate::intent::wants_computer(&t)
                    && !t.to_lowercase().contains("skydive")
                    && let Some(dcfg) = dcfg
                    && crate::decider::addressed(&dcfg, &t).is_some_and(|p| p < crate::decider::NOT_ADDRESSED)
                {
                    log::info!("voice: not taken as meant for me: {t:?}");
                    shared.push_feed(crate::shared::FeedKind::System, format!("Heard \u{201c}{t}\u{201d}, not taken as meant for me."));
                    continue;
                }
                let to_chat = shared.voice_to_chat.load(Ordering::SeqCst)
                    && !shared.running.load(Ordering::SeqCst)
                    && !crate::intent::wants_computer(&t)
                    && !shared.task_ended_within(60.0);
                let _ = agent.send(if to_chat { AgentCmd::Chat(t) } else { AgentCmd::Message(t) });
            }
            Err(e) => shared.push_feed(crate::shared::FeedKind::Error, format!("Transcription: {e:#}")),
        }
    }
}

/// Transcribe a recorded clip (a voice note from the phone) with the
/// speech engine set in Settings.
pub fn transcribe_clip(cfg: &VoiceConfig, samples: &[f32], rate: u32) -> Result<String> {
    match cfg.engine {
        SpeechEngine::System => {
            system::authorize()?;
            system::transcribe(samples, rate, cfg.language.as_deref())
        }
        SpeechEngine::Api => {
            let http = reqwest::blocking::Client::builder().timeout(Duration::from_secs(60)).build()?;
            transcribe(&http, cfg, samples, rate)
        }
    }
}

/// How long a review card has to be up before words count as an answer to
/// it: the user has to see it first.
const REVIEW_SEEN: Duration = Duration::from_millis(400);

/// Whether words heard on this Mac during a live call are the user's answer
/// to a review card. An action has to be waiting for their OK, and they
/// have to have begun to speak (`began`) after its card came up: a "yes"
/// said to something else a moment before must not approve it. Nothing
/// counts while the model's own voice is `audible`, which the microphone
/// hears too, nor do the phrases the recogniser makes up from silence.
fn live_review_word(status: &Status, text: &str, began: std::time::Instant, audible: bool) -> bool {
    let text = text.trim();
    let Status::Review(review) = status else { return false };
    !audible
        && began >= review.started + REVIEW_SEEN
        && !text.is_empty()
        && !HALLUCINATIONS.contains(&text.to_lowercase().as_str())
}

/// The form field and value naming the spoken language. `gpt-transcribe`
/// replaced `language` with a `languages` list and rejects regional codes
/// other than Chinese ones, so "en-US" goes out as "en".
fn language_field(model: &str, language: Option<&str>) -> Option<(&'static str, String)> {
    let lang = language.map(str::trim).filter(|l| !l.is_empty())?;
    if !model.trim().starts_with(crate::config::OPENAI_TRANSCRIBE_MODEL) {
        return Some(("language", lang.to_string()));
    }
    let code = lang.replace('_', "-").to_lowercase();
    let code = match code.as_str() {
        "zh-cn" | "zh-tw" | "zh-hk" => code,
        _ => code.split('-').next().unwrap_or_default().to_string(),
    };
    Some(("languages[]", code))
}

/// Linear resample to 16 kHz mono 16-bit WAV and send to an
/// OpenAI-compatible transcription endpoint.
fn transcribe(
    http: &reqwest::blocking::Client,
    cfg: &VoiceConfig,
    samples: &[f32],
    rate: u32,
) -> Result<String> {
    let wav = encode_wav(samples, rate)?;
    let mut form = reqwest::blocking::multipart::Form::new()
        .part(
            "file",
            reqwest::blocking::multipart::Part::bytes(wav)
                .file_name("speech.wav")
                .mime_str("audio/wav")?,
        )
        .text("model", cfg.model.clone())
        .text("response_format", "json");
    if let Some((field, lang)) = language_field(&cfg.model, cfg.language.as_deref()) {
        form = form.text(field, lang);
    }
    let mut rb = http
        .post(crate::llm::endpoint(&cfg.base_url, "audio/transcriptions"))
        .multipart(form);
    if let Some(k) = cfg.api_key() {
        rb = rb.bearer_auth(k);
    }
    let resp = rb.send()?;
    if !resp.status().is_success() {
        return Err(crate::llm::http_error(resp));
    }
    let v: serde_json::Value = resp.json()?;
    Ok(v["text"].as_str().unwrap_or_default().to_string())
}

/// On-device recognition with the macOS Speech framework.
#[cfg(target_os = "macos")]
mod system {
    use anyhow::{anyhow, bail, Result};
    use block2::RcBlock;
    use objc2::AllocAnyThread;
    use objc2_avf_audio::{AVAudioFormat, AVAudioPCMBuffer};
    use objc2_foundation::{NSBundle, NSError, NSLocale, NSOperationQueue, NSString};
    use objc2::rc::Retained;
    use objc2_speech::{
        SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask,
        SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus as Auth,
    };
    use parking_lot::Mutex;
    use std::sync::Arc;
    use std::time::Duration;

    /// A recogniser, made once per thread (they are not thread-safe).
    pub struct Recognizer(Retained<SFSpeechRecognizer>);

    impl Recognizer {
        pub fn new(language: Option<&str>) -> Result<Self> {
            // SAFETY: plain Speech framework constructors.
            unsafe {
                let recognizer = match language {
                    Some(lang) => {
                        let locale = NSLocale::initWithLocaleIdentifier(
                            NSLocale::alloc(),
                            &NSString::from_str(&lang.replace('-', "_")),
                        );
                        SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
                            .ok_or_else(|| anyhow!("no speech recognizer for language {lang}"))?
                    }
                    None => SFSpeechRecognizer::new(),
                };
                recognizer.setQueue(&NSOperationQueue::new());
                Ok(Self(recognizer))
            }
        }
    }

    /// Live recognition of one phrase: audio is appended as it is recorded
    /// and words come back while the user is still talking.
    pub struct Stream {
        request: Retained<SFSpeechAudioBufferRecognitionRequest>,
        task: Retained<SFSpeechRecognitionTask>,
        format: Retained<AVAudioFormat>,
        latest: Arc<Mutex<String>>,
        done: crossbeam_channel::Receiver<Result<String, String>>,
        ended: bool,
    }

    impl Stream {
        pub fn start(rec: &Recognizer, rate: u32) -> Result<Self> {
            // SAFETY: objects we own; the handler only touches Send data.
            unsafe {
                if !rec.0.isAvailable() {
                    bail!("speech recognition is not available right now");
                }
                let request = SFSpeechAudioBufferRecognitionRequest::new();
                request.setShouldReportPartialResults(true);
                request.setAddsPunctuation(true);
                if rec.0.supportsOnDeviceRecognition() {
                    request.setRequiresOnDeviceRecognition(true);
                }
                let format = AVAudioFormat::initStandardFormatWithSampleRate_channels(
                    AVAudioFormat::alloc(),
                    rate as f64,
                    1,
                )
                .ok_or_else(|| anyhow!("audio format"))?;
                let latest = Arc::new(Mutex::new(String::new()));
                let (tx, done) = crossbeam_channel::bounded::<Result<String, String>>(1);
                let l2 = latest.clone();
                let handler = RcBlock::new(
                    move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                        if let Some(r) = result.as_ref() {
                            let text = r.bestTranscription().formattedString().to_string();
                            *l2.lock() = text.clone();
                            if r.isFinal() {
                                let _ = tx.try_send(Ok(text));
                            }
                        } else if let Some(e) = error.as_ref() {
                            let quiet = matches!(e.code(), 1110 | 301 | 203 | 216);
                            let _ = tx.try_send(if quiet {
                                Ok(l2.lock().clone())
                            } else {
                                Err(e.localizedDescription().to_string())
                            });
                        }
                    },
                );
                let task = rec.0.recognitionTaskWithRequest_resultHandler(&request, &handler);
                Ok(Self { request, task, format, latest, done, ended: false })
            }
        }

        pub fn append(&self, samples: &[f32]) {
            if samples.is_empty() || self.ended {
                return;
            }
            // SAFETY: the buffer holds `samples.len()` mono float frames.
            unsafe {
                let frames = samples.len() as u32;
                let Some(buffer) = AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(
                    AVAudioPCMBuffer::alloc(),
                    &self.format,
                    frames,
                ) else {
                    return;
                };
                buffer.setFrameLength(frames);
                let channels = buffer.floatChannelData();
                if channels.is_null() {
                    return;
                }
                std::ptr::copy_nonoverlapping(samples.as_ptr(), (*channels).as_ptr(), samples.len());
                self.request.appendAudioPCMBuffer(&buffer);
            }
        }

        /// The words recognised so far.
        pub fn partial(&self) -> String {
            self.latest.lock().clone()
        }

        /// No more audio: the final text follows shortly.
        pub fn end(&mut self) {
            if !self.ended {
                self.ended = true;
                // SAFETY: ending a request we own.
                unsafe { self.request.endAudio() };
            }
        }

        /// The final text, if it has arrived.
        pub fn try_final(&self) -> Option<Result<String, String>> {
            self.done.try_recv().ok()
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: cancelling a task we own.
            unsafe { self.task.cancel() };
        }
    }

    const TURN_ON: &str = "Speech Recognition is off for Open Skydive. Turn it on in System \
        Settings → Privacy & Security → Speech Recognition.";

    /// Asking for permission without a usage description in Info.plist
    /// makes macOS kill the process, so check first (an unbundled binary
    /// run from a terminal has none).
    fn has_usage_description() -> bool {
        let key = NSString::from_str("NSSpeechRecognitionUsageDescription");
        NSBundle::mainBundle().objectForInfoDictionaryKey(&key).is_some()
    }

    /// Make sure the user allowed speech recognition, asking once if needed.
    pub fn authorize() -> Result<()> {
        // SAFETY: class methods without preconditions; the handler block
        // only sends on a channel and may run on any thread.
        unsafe {
            match SFSpeechRecognizer::authorizationStatus() {
                Auth::Authorized => return Ok(()),
                Auth::NotDetermined => {}
                _ => bail!(TURN_ON),
            }
            if !has_usage_description() {
                bail!(
                    "on-device speech needs the app bundle (run scripts/bundle-macos.sh), \
                     or set [voice] engine = \"api\""
                );
            }
            let (tx, rx) = crossbeam_channel::bounded::<Auth>(1);
            let handler = RcBlock::new(move |status: Auth| {
                let _ = tx.try_send(status);
            });
            SFSpeechRecognizer::requestAuthorization(&handler);
            match rx.recv_timeout(Duration::from_secs(120)) {
                Ok(Auth::Authorized) => Ok(()),
                _ => bail!(TURN_ON),
            }
        }
    }

    /// Transcribe one phrase of mono samples. An empty string means no speech.
    pub fn transcribe(samples: &[f32], rate: u32, language: Option<&str>) -> Result<String> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        // SAFETY: plain Speech/AVFAudio calls on objects we own. The buffer
        // is allocated for `samples.len()` mono float frames before the copy.
        unsafe {
            let recognizer = match language {
                Some(lang) => {
                    let locale = NSLocale::initWithLocaleIdentifier(
                        NSLocale::alloc(),
                        &NSString::from_str(&lang.replace('-', "_")),
                    );
                    SFSpeechRecognizer::initWithLocale(SFSpeechRecognizer::alloc(), &locale)
                        .ok_or_else(|| anyhow!("no speech recognizer for language {lang}"))?
                }
                None => SFSpeechRecognizer::new(),
            };
            if !recognizer.isAvailable() {
                bail!("speech recognition is not available right now");
            }
            // Deliver results on a background queue, not the main thread.
            recognizer.setQueue(&NSOperationQueue::new());

            let request = SFSpeechAudioBufferRecognitionRequest::new();
            request.setShouldReportPartialResults(false);
            request.setAddsPunctuation(true);
            if recognizer.supportsOnDeviceRecognition() {
                request.setRequiresOnDeviceRecognition(true);
            }

            let format = AVAudioFormat::initStandardFormatWithSampleRate_channels(
                AVAudioFormat::alloc(),
                rate as f64,
                1,
            )
            .ok_or_else(|| anyhow!("audio format"))?;
            let frames = samples.len() as u32;
            let buffer =
                AVAudioPCMBuffer::initWithPCMFormat_frameCapacity(AVAudioPCMBuffer::alloc(), &format, frames)
                    .ok_or_else(|| anyhow!("audio buffer"))?;
            buffer.setFrameLength(frames);
            let channels = buffer.floatChannelData();
            if channels.is_null() {
                bail!("audio buffer has no float data");
            }
            std::ptr::copy_nonoverlapping(samples.as_ptr(), (*channels).as_ptr(), samples.len());
            request.appendAudioPCMBuffer(&buffer);
            request.endAudio();

            let (tx, rx) = crossbeam_channel::bounded::<Result<String, String>>(1);
            let handler = RcBlock::new(
                move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
                    if let Some(e) = error.as_ref() {
                        // 1110: no speech detected; 301: cancelled.
                        let quiet = matches!(e.code(), 1110 | 301 | 203);
                        let _ = tx.try_send(if quiet {
                            Ok(String::new())
                        } else {
                            Err(e.localizedDescription().to_string())
                        });
                    } else if let Some(r) = result.as_ref()
                        && r.isFinal()
                    {
                        let _ = tx.try_send(Ok(r.bestTranscription().formattedString().to_string()));
                    }
                },
            );
            let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &handler);
            let out = rx.recv_timeout(Duration::from_secs(20));
            task.cancel();
            match out {
                Ok(Ok(text)) => Ok(text),
                Ok(Err(e)) => bail!("speech recognition: {e}"),
                Err(_) => bail!("speech recognition timed out"),
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use anyhow::{bail, Result};
    pub fn authorize() -> Result<()> {
        bail!("on-device speech is only available on macOS; set [voice] engine = \"api\"")
    }
    pub fn transcribe(_: &[f32], _: u32, _: Option<&str>) -> Result<String> {
        bail!("on-device speech is only available on macOS")
    }
    pub struct Recognizer;
    impl Recognizer {
        pub fn new(_: Option<&str>) -> Result<Self> {
            bail!("on-device speech is only available on macOS")
        }
    }
    pub struct Stream;
    impl Stream {
        pub fn start(_: &Recognizer, _: u32) -> Result<Self> {
            bail!("on-device speech is only available on macOS")
        }
        pub fn append(&self, _: &[f32]) {}
        pub fn partial(&self) -> String {
            String::new()
        }
        pub fn end(&mut self) {}
        pub fn try_final(&self) -> Option<Result<String, String>> {
            None
        }
    }
}

fn encode_wav(samples: &[f32], from_rate: u32) -> Result<Vec<u8>> {
    let resampled = resample(samples, from_rate.max(8000), TARGET_RATE);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: TARGET_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::with_capacity(resampled.len() * 2 + 44));
    {
        let mut w = hound::WavWriter::new(&mut cursor, spec)?;
        for s in resampled {
            w.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16)?;
        }
        w.finalize()?;
    }
    Ok(cursor.into_inner())
}

pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = (input.len() as f64 / ratio).floor() as usize;
    (0..out_len)
        .map(|i| {
            let pos = i as f64 * ratio;
            let idx = pos.floor() as usize;
            let frac = (pos - idx as f64) as f32;
            let a = input[idx.min(input.len() - 1)];
            let b = input[(idx + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// A script's lines, and which of them can be made before its turn.
    #[test]
    fn the_sound_of_a_spoken_line_is_made_ahead_unless_it_takes_a_cards_number() {
        use super::{made_ahead, script_of, Scripted};
        let line = |text: &str| Scripted::Line(text.to_string());
        let script = script_of("# a call\n\n  Claude'a şunu yaz.  \nwait 2.5\ngönder\n{code} evet\nplay kayit.m4a\nwait\nwait soon\n");
        assert_eq!(
            script,
            [line("Claude'a şunu yaz."), Scripted::Wait(2.5), line("gönder"), line("{code} evet"), line("play kayit.m4a"), line("wait"), line("wait soon")]
        );
        assert!(made_ahead("Claude'a şunu yaz."));
        assert!(made_ahead("gönder"));
        // The card's number is known only at the line's turn.
        assert!(!made_ahead("{code} evet"));
        assert!(!made_ahead("evet {code}"));
        // A recording is read when its turn comes.
        assert!(!made_ahead("play kayit.m4a"));
        assert!(made_ahead("playback"));
    }

    /// A line gets its own sound, once, in whatever order the sounds come
    /// and whenever its turn is.
    #[test]
    fn a_line_takes_the_sound_that_was_made_for_it() {
        use super::{lead_of, MadeAhead, Sound, LINE_LEAD};
        use std::time::Duration;
        let ms = Duration::from_millis;
        let (to_loop, from_maker) = crossbeam_channel::unbounded();
        let mut ahead = MadeAhead::new(from_maker);
        // Nothing is made yet: the line waits.
        assert_eq!(ahead.sound(0), Sound::OnItsWay);
        // The sounds of two lines come before the turn of the first.
        to_loop.send((0, vec![0.1], ms(400))).unwrap();
        to_loop.send((2, vec![0.2], ms(2600))).unwrap();
        assert_eq!(ahead.sound(0), Sound::Here(vec![0.1], ms(400)));
        // It is handed over once.
        assert_eq!(ahead.sound(0), Sound::OnItsWay);
        // A line whose sound is not made yet waits, though a later one is there.
        assert_eq!(ahead.sound(1), Sound::OnItsWay);
        assert_eq!(ahead.sound(2), Sound::Here(vec![0.2], ms(2600)));
        // The maker ends: what it sent is still handed over, and a line
        // that it did not make is made at its turn.
        to_loop.send((4, vec![0.4], ms(900))).unwrap();
        drop(to_loop);
        assert_eq!(ahead.sound(3), Sound::NotComing);
        assert_eq!(ahead.sound(4), Sound::Here(vec![0.4], ms(900)));
        assert_eq!(ahead.sound(4), Sound::NotComing);
        // A maker that never started.
        let (to_loop, from_maker) = crossbeam_channel::unbounded::<(usize, Vec<f32>, Duration)>();
        drop(to_loop);
        assert_eq!(MadeAhead::new(from_maker).sound(0), Sound::NotComing);

        // A line begins after as long as its sound took to make, as it
        // did when the sound was made at its turn, and after a second at
        // most.
        assert_eq!(lead_of(ms(400)), ms(400));
        // Four looks at the program, a tenth of a second apart, and a few
        // milliseconds to start it and to read its file: four steps.
        assert_eq!(lead_of(ms(407)), ms(400));
        assert_eq!(lead_of(ms(499)), ms(400));
        assert_eq!(lead_of(ms(99)), ms(0));
        assert_eq!(lead_of(ms(1003)), LINE_LEAD);
        assert_eq!(lead_of(ms(2600)), LINE_LEAD);
        assert_eq!(LINE_LEAD, ms(1000));
    }

    /// `say` once never ended, and the script waited for it for good.
    #[cfg(unix)]
    #[test]
    fn a_program_that_never_ends_does_not_hold_the_script() {
        use std::time::{Duration, Instant};
        let shell = |script: &'static str| {
            move || {
                let mut sh = std::process::Command::new("sh");
                sh.args(["-c", script]);
                sh
            }
        };
        let wait = || {
            std::thread::sleep(Duration::from_millis(20));
            true
        };
        assert_eq!(super::made_sound(Duration::from_secs(5), shell("exit 0"), wait), Some(true));
        assert_eq!(super::made_sound(Duration::from_secs(5), shell("exit 3"), wait), Some(false), "one that fails is not tried again");
        // One that hangs is stopped at the limit, and tried once more.
        let marks = std::env::temp_dir().join(format!("open-skydive-made-sound-{}", std::process::id()));
        let _ = std::fs::remove_file(&marks);
        let began = Instant::now();
        let hangs = || {
            let mut sh = std::process::Command::new("sh");
            sh.args(["-c", "echo tried >> \"$1\"; exec sleep 30", "sh"]).arg(&marks);
            sh
        };
        assert_eq!(super::made_sound(Duration::from_millis(300), hangs, wait), Some(false));
        assert!(began.elapsed() < Duration::from_secs(10), "it waited {:?}", began.elapsed());
        let tried = std::fs::read_to_string(&marks).unwrap_or_default();
        let _ = std::fs::remove_file(&marks);
        assert_eq!(tried.lines().count(), 2);
        // While it runs, the script goes on hearing. When that says the
        // call is over, the program is stopped, and it is not tried again.
        let began = Instant::now();
        let mut looks = 0;
        let over = super::made_sound(Duration::from_secs(5), shell("exec sleep 30"), || {
            looks += 1;
            std::thread::sleep(Duration::from_millis(20));
            looks < 3
        });
        assert_eq!(over, None);
        assert!(looks == 3 && began.elapsed() < Duration::from_secs(4), "{looks} looks in {:?}", began.elapsed());
    }

    #[test]
    fn the_language_goes_in_the_field_the_model_takes() {
        assert_eq!(language_field("whisper-1", Some("en-US")), Some(("language", "en-US".into())));
        assert_eq!(language_field("gpt-transcribe", Some("en-US")), Some(("languages[]", "en".into())));
        assert_eq!(language_field("gpt-transcribe", Some("fr")), Some(("languages[]", "fr".into())));
        assert_eq!(language_field("gpt-transcribe", Some("zh_TW")), Some(("languages[]", "zh-tw".into())));
        assert_eq!(language_field("gpt-transcribe", Some(" ")), None);
        assert_eq!(language_field("gpt-transcribe", None), None);
    }

    #[test]
    fn recent_words_keeps_the_tail() {
        assert_eq!(super::recent_words("a b c d e", 2), "d e");
        assert_eq!(super::recent_words("a b", 8), "a b");
        assert_eq!(super::recent_words("", 3), "");
    }

    use super::*;

    #[test]
    fn a_calls_sound_is_kept_as_a_file_that_plays_at_any_moment() {
        let dir = std::env::temp_dir().join(format!("open-skydive-call-audio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut kept = CallAudio::start_in(&dir, 16_000).expect("a file to keep the sound in");
        // Two and a half seconds of a tone, in pieces as the microphone gives them.
        let tone: Vec<f32> = (0..40_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for piece in tone.chunks(800) {
            kept.add(piece);
        }
        // The call is still on, and the file is whole up to the last two seconds.
        let path = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        assert!(path.file_name().unwrap().to_str().unwrap().starts_with("call-"));
        let reader = hound::WavReader::open(&path).expect("a file that plays");
        assert_eq!((reader.spec().channels, reader.spec().sample_rate), (1, 16_000));
        assert!(reader.len() >= 32_000, "{} samples", reader.len());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // A file of the same name is not written over.
        assert!(owners_file(&path).is_err());
        drop(kept);
        assert_eq!(hound::WavReader::open(&path).unwrap().len(), 40_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_a_live_call_only_a_review_takes_words_heard_on_this_mac() {
        use crate::shared::Review;
        let review = Status::Review(Review {
            description: "Run in Rex".into(),
            reason: "Run in Rex: make test".into(),
            started: std::time::Instant::now() - Duration::from_secs(10),
            duration: Duration::from_secs(3),
            waits: true,
        });
        let Status::Review(card) = &review else { unreachable!() };
        let after = card.started + Duration::from_secs(1);
        assert!(live_review_word(&review, "evet", after, false));
        assert!(live_review_word(&review, " Hayır. ", after, false));
        // Said before the card came up, or as it came up: an answer to
        // something else.
        assert!(!live_review_word(&review, "evet", card.started - Duration::from_secs(2), false));
        assert!(!live_review_word(&review, "evet", card.started + Duration::from_millis(100), false));
        // The model's own voice is in the room: it could be what was heard.
        assert!(!live_review_word(&review, "evet", after, true));
        // Silence that the recogniser turned into words, and nothing at all.
        assert!(!live_review_word(&review, "Thank you.", after, false));
        assert!(!live_review_word(&review, "  ", after, false));
        // No card is waiting: the model hears the user itself.
        assert!(!live_review_word(&Status::Listening, "evet", after, false));
        assert!(!live_review_word(&Status::Acting("Typing".into()), "evet", after, false));
    }

    #[test]
    fn resample_halves_length() {
        let v: Vec<f32> = (0..48000).map(|i| (i as f32 / 10.0).sin()).collect();
        let r = resample(&v, 48000, 16000);
        assert_eq!(r.len(), 16000);
    }

    #[test]
    fn wav_has_header() {
        let w = encode_wav(&[0.0; 1600], 16000).unwrap();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(w.len(), 44 + 1600 * 2);
    }
}
