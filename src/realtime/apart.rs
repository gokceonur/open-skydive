//! A live call that hears the user apart from the model
//! (`realtime.hear_apart`).
//!
//! The provider writes down what the user says, and the app acts on that
//! record: a spoken "send", a "yes" to a question, each sentence of a
//! dictated message. The record is not made from the sound alone. It leans
//! on everything the session holds: the instructions, what was said before,
//! what the model read. And it leans on how the sound comes. The same 127
//! spoken Turkish lines with the same word list, each heard once:
//!
//! | How the line was heard | Written down right |
//! |---|---|
//! | on a connection opened for it, half a second of silence first | 114 |
//! | the same with 1.5 seconds of silence first | 113 |
//! | the same with 0.2 seconds of silence first | 109 |
//! | the same with 4 seconds of silence first | 106 |
//! | the silence and the start of the line given all at once | 110 |
//! | most of the silence given at once, the line at its own pace | 110 |
//! | on a connection that had been open for 8 seconds with no sound | 110 |
//! | inside a call of the app | 109 |
//! | on one connection that had heard the lines before it | 101 |
//!
//! Inside a call "iki numara" came out as "İlkin numara." in seven calls of
//! eight, and "Ekranda Claude ne için izin istiyor?" as "Ekranda Claude Code
//! için izin istiyor.": a question turned into a statement, which the model
//! then took for a permission. With four seconds of silence "Sağdaki
//! panelde" came out as "Soldaki panelde". Dropping old turns from the
//! context did not help (98 and 103 right).
//!
//! So here the microphone does not go to the model. It goes to the
//! provider's model that only writes speech down
//! ([`super::gemini::TRANSCRIBER`]): no instructions, no tools, no screen,
//! the same languages and word list, and nothing that answers. The same
//! lines through it:
//!
//! | How the line was heard | Written down right |
//! |---|---|
//! | on a connection opened for it, half a second of silence first | 114 |
//! | the same once more | 114, the same lines |
//! | on one connection that had heard up to 44 lines before it | 115 |
//! | after eight seconds of silence, 64 of the lines | 57 (58 with half a second) |
//! | the silence and the start of the line given all at once | 114, the same lines |
//! | the same on a connection that got nothing for eight seconds first | 114, the same lines |
//! | the same after two seconds of silence at its own pace | 111, twice |
//! | with no word list | 105 |
//! | with the languages left to the model | 111 |
//!
//! The rows of the first table are of a connection of the call's own model
//! that only listened, which is how this was first built. It had to be
//! opened at the first word, as it wrote worse after a wait, and it had to
//! get the silence before the word at its own pace. So it had the sound a
//! second late for as long as it listened. Every sentence was written a
//! second later than in a call where the model hears the user (5.7 seconds
//! after the line began in place of 4.8, the middle of 89 lines).
//!
//! The model that writes speech down takes the start of a sentence at once.
//! So one connection to it is kept open, also while another one listens.
//! It gets nothing while it waits: not the room, and not silence (see
//! `Spare`). When somebody begins to speak, it is the connection for that
//! voice. It gets the sound from half a second before the first word at
//! once, and what comes after it as the microphone gives it. When they have
//! finished and it is quiet, it is closed, and the next one is there. The
//! record of a sentence comes about 0.75 seconds after its last word, as in
//! a call where the model hears the user.
//!
//! Where no connection is open when somebody speaks, one is opened for
//! that voice as before: it gets the sound at the pace it was said, a
//! second late.
//!
//! A voice has to be clearly louder than the room to count as one. While a
//! review card is up that is not enough: one more connection then gets all
//! the sound, and a refusal that it writes down counts (see `CardEar`).
//!
//! What was written down goes to the app, and the app gives the model the
//! words it is to answer, as text. The model and the servers then go by the
//! same words, where before the model heard the sound its own way and the
//! servers read the record.
//!
//! The call's own connection hears no sound, so a voice does not end a turn
//! of the model's at its first word: the written words do, when they come.
//! The app therefore may hear the user while that turn is still open, which
//! it never did before. What it counted on there is kept in `live.rs` (see
//! `Overtaken`).

use super::{Input, Output};
use crate::config::RealtimeConfig;
use crate::llm::ToolSpec;
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, bounded, never, select, tick, unbounded};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One connection: what goes in and what comes out.
type Line = (Sender<Input>, Receiver<Output>);
/// Opens a connection that only listens. It blocks until the connection is
/// set up, so it runs on a thread of its own.
type Open = Arc<dyn Fn() -> Result<Line> + Send + Sync>;

/// How much of the newest sound is kept. Where no connection is open when
/// the user begins to speak, one is opened, which takes about 0.4 seconds:
/// it gets what was said meanwhile from here.
const KEPT: Duration = Duration::from_secs(3);
/// And while a connection is on its way that is slow to open, this much.
const KEPT_AT_MOST: Duration = Duration::from_secs(15);
/// The silence a connection is given before the first word.
const LEAD_IN: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_millis(500) };
/// About what it takes to tell that somebody speaks and to open a
/// connection for it, where none was open. The sound goes to that
/// connection that much later, and by the lead: all of it at the pace it
/// was said, the silence before the first word too. Given faster, also the
/// silence alone, fewer lines were written down right by a connection of
/// the call's own model (110 of 127 in place of 114).
const OPENS: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_millis(500) };
/// Sound that is not quiet for this long, within `ONSET_IN`, is somebody
/// who begins to speak. A key that is struck is shorter.
const ONSET: Duration = if cfg!(test) { Duration::from_millis(15) } else { Duration::from_millis(120) };
const ONSET_IN: Duration = Duration::from_millis(300);
/// The connection is closed only when it has been quiet for this long: a
/// sentence that has begun stays with the connection that heard its start.
const QUIET_FOR: Duration = if cfg!(test) { Duration::from_millis(60) } else { Duration::from_millis(400) };
/// And not sooner than this after its turn ended.
const SETTLE: Duration = if cfg!(test) { Duration::from_millis(20) } else { Duration::from_millis(150) };
/// Sound that was not quiet, and of which no words came for this long, was
/// no speech: a door, a fan, a keyboard.
const NO_WORDS: Duration = if cfg!(test) { Duration::from_millis(300) } else { Duration::from_secs(4) };
/// What a call says when it ends because nothing hears the user. The app
/// then makes the call again at once, and in that call the model hears the
/// user itself (see `Agent::live`).
pub const DEAF: &str = "no connection that hears the user could be opened";
/// After this many connections in a row that did not open, the call ends
/// with an error. It does not go on with the call's own connection hearing
/// the user: the app gives the model the user's words as text, and a model
/// that also heard them would have each sentence twice.
const MOST_FAILS: u32 = 3;
/// Where the provider was not reached at all, the network is away, and
/// that is often over in a few seconds. A call that the model hears itself
/// lives through a quarter of a minute of it. So the tries go on for this
/// long before the call ends, and the user's words are kept meanwhile.
const UNREACHED_FOR: Duration = if cfg!(test) { Duration::from_millis(400) } else { Duration::from_secs(12) };
/// The longest wait between two tries.
const RETRY_AT_MOST: Duration = if cfg!(test) { Duration::from_millis(30) } else { Duration::from_secs(1) };
/// The wait before another try, once for each one that failed.
const RETRY: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_millis(300) };
/// How often the connection is looked after. Finer than the pieces of
/// sound, which go on at their own pace.
const LOOK: Duration = if cfg!(test) { Duration::from_millis(5) } else { Duration::from_millis(20) };
/// Sound below this is quiet whatever the room is like.
const FLOOR: f32 = 0.004;
/// Sound is speech when it is this many times as loud as the room at its
/// quietest in the last while. Measured against the room and not against
/// the loudest sound: after a door that slams, speech is still speech, and
/// a fan that never stops is still quiet.
const ABOVE_ROOM: f32 = 3.0;
/// How far back the room's quietest moment is looked for.
const ROOM: Duration = Duration::from_secs(10);
/// The provider writes a sentence down when it has been quiet for this long
/// after it. So sound that went to a connection later than this much before
/// a sentence was written is not in that sentence: those words are still to
/// be written.
const ENDS: Duration = if cfg!(test) { Duration::from_millis(20) } else { super::gemini::ENDS_AFTER };
/// Where the microphone gave no sound at all for this long before the first
/// word, the connection that listens is given silence in its place.
const HOLE: Duration = Duration::from_millis(30);
/// After this many sentences on one connection the log says that it was
/// never quiet enough to close it: then the record is no better than
/// without this.
const TOO_MANY: u32 = 6;

/// A call whose microphone goes to connections that only listen. The two
/// ends are the call's own: what the app sends, and what it gets back.
pub fn connect(cfg: &RealtimeConfig, system: &str, tools: &[ToolSpec]) -> Result<(Sender<Input>, Receiver<Output>)> {
    let main = super::connect(cfg, system, tools)?;
    let listening = cfg.clone();
    let open: Open = Arc::new(move || super::transcriber(&listening));
    Ok(route(main, open))
}

/// Whether the call that `cfg` describes hears the user apart. Only where
/// the model's voice is not played: a connection that only listens would
/// write the model's own words down as the user's.
pub fn wanted(cfg: &RealtimeConfig) -> bool {
    cfg.hear_apart && !cfg.speak && cfg.provider == crate::config::RealtimeProvider::Gemini
}

/// About how much later the user's words are written down at the most in
/// the call that `cfg` describes than in one where the model hears them:
/// the lead a connection is given that is opened at the first word, and
/// what it takes to open. (The connection that is kept open has no such
/// wait, but it is not always there.) What waits
/// for a word of the user's waits this much longer: a review card that
/// counts down must not go before a "hayır" that was said in time has come
/// in.
pub fn later(cfg: &RealtimeConfig) -> Duration {
    if wanted(cfg) { LEAD_IN + OPENS } else { Duration::ZERO }
}

/// What the user has said in a call that hears them apart and that is not
/// written down yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Owed {
    /// All that was said is written down.
    Nothing,
    /// Words that they began to say then. `None`: when is not known. A
    /// connection is being opened for them, or the one that listens still
    /// owes them.
    Since(Option<Instant>),
    /// Nothing is on its way, but a voice that a connection had brought no
    /// words in the time that words take. It may have been a noise. It may
    /// also have been a "hayır" that was not written down: this is not the
    /// same as nothing said. `began`: its first sound, where that is
    /// known. `last`: its last sound.
    Unheard { began: Option<Instant>, last: Instant },
    /// A review card is up, and a sound came a moment ago that is too low
    /// to count as a voice. It may be a "hayır" that was said low: the
    /// connection that hears the room for the card begins to write it down
    /// in a moment, if it is one.
    Low,
}

/// What a call that hears the user apart tells the rest of the app about
/// the user's words. Each call has its own, so that nothing of the call
/// before it is left over.
struct Told {
    /// Whether nothing can hear the user, and what they have said that is
    /// not written down yet. The two are told and read as one: a reader
    /// must not see what is owed cleared and miss why. Nothing can hear
    /// the user when they spoke and no connection could be opened for it,
    /// or when the call's own connection went. The call is then ending.
    hears: parking_lot::Mutex<(bool, Owed)>,
    /// When the user began to say each sentence that was written down, in
    /// the order they were written, until the app asks ([`began`]). The
    /// first sound of it that was not quiet. `None`: not known.
    began: parking_lot::Mutex<VecDeque<(String, Option<Instant>)>>,
    /// Since when a review card is up, if one is ([`card`]).
    card: parking_lot::Mutex<Option<Instant>>,
}

impl Told {
    fn new() -> Arc<Self> {
        Arc::new(Self { hears: parking_lot::Mutex::new((false, Owed::Nothing)), began: parking_lot::Mutex::new(VecDeque::new()), card: parking_lot::Mutex::new(None) })
    }
}

/// What the call that is on, or the last one, tells (see [`Told`]).
static TOLD: parking_lot::Mutex<Option<Arc<Told>>> = parking_lot::Mutex::new(None);

fn told() -> Option<Arc<Told>> {
    TOLD.lock().clone()
}

/// Whether nothing can hear the user in the call that hears them apart,
/// and what they have said that is not written down yet (see [`Owed`]):
/// both as they were at one moment.
///
/// How long words take is not always the same: a connection may open
/// slowly, or go and be opened again. What must not go before a "hayır",
/// such as a review card that counts down, asks this and does not only
/// count on the usual time ([`later`]). And where nothing can hear the
/// user, it must not go on as if they had said nothing.
pub fn hears() -> (bool, Owed) {
    told().map_or((false, Owed::Nothing), |told| *told.hears.lock())
}

/// A review card came up in the call that is on, or went (see `CardEar`).
pub fn card(up: bool) {
    if let Some(told) = told() {
        *told.card.lock() = up.then(Instant::now);
    }
}

/// A connection that is kept open for what is said next is replaced after
/// this long: the provider closes one that was given nothing for a minute
/// (code 1008, 60 seconds after the last sound, in two tries).
const SPARE_FOR: Duration = Duration::from_secs(40);
/// While a review card is up, sound this much above the room's quietest
/// moment, or this loud, is not still, though it is too low to count as a
/// voice (`ABOVE_ROOM`, `FLOOR`).
const LOW_ABOVE_ROOM: f32 = 1.5;
const LOW_FLOOR: f32 = 0.001;
/// The connection that hears the room has begun to write a sentence this
/// long after such a sound, if it was a word. In 635 recorded lines its
/// first piece came 0.26 seconds after the end of the line at the latest,
/// and before the end of most.
const LOW_TAIL: Duration = if cfg!(test) { Duration::from_millis(40) } else { Duration::from_millis(800) };
/// A connection that listens is asked for a sign of life twice a second
/// (`Protocol::listens_only`). One that gave none for this long counts as
/// gone: it may have gone with nothing to show it, and then it hears
/// nothing more.
const ALIVE_WITHIN: Duration = Duration::from_secs(2);
/// And a review card does not go on over a low sound while the newest ping
/// that the connection that hears the room has answered is older than this.
const FRESH: Duration = Duration::from_millis(1200);
/// The same refusal from the connection of a voice and from the one that
/// hears the room for a card, this close together, was said once.
const SAME_WORDS: Duration = Duration::from_secs(3);
/// And one that did not open, or went, is tried again after this long, and
/// after each further failure in a row twice as long, up to sixteen times.
const SPARE_RETRY: Duration = if cfg!(test) { Duration::from_millis(10) } else { Duration::from_secs(2) };

/// A pause this long may have ended a sentence. The provider ends one after
/// `ENDS` of silence, and it measures the silence its own way: a pause that
/// is a little shorter here may have been long enough there.
fn pause() -> Duration {
    ENDS * 5 / 6
}

/// No more voices than this are kept that are in no written sentence yet.
const VOICES_KEPT: usize = 32;

/// No more beginnings of sentences than this are kept for the app.
const BEGAN_KEPT: usize = 64;

/// When the user began to say `text`, the oldest sentence that was written
/// down and that the app has not asked about yet, if that is known. A
/// sentence is written a while after it was said, and how long is not
/// always the same: what must tell whether a sentence was said after
/// something else happened goes by this, not by when it came in. The app
/// asks once for each sentence, in the order it gets them.
pub fn began(text: &str) -> Option<Instant> {
    told().and_then(|told| began_in(&mut told.began.lock(), text))
}

/// The beginning of the oldest sentence `text` in `all`. It is taken out,
/// and so is every sentence before it: the app did not ask about those. A
/// sentence that is not there has no beginning that is known.
fn began_in(all: &mut VecDeque<(String, Option<Instant>)>, text: &str) -> Option<Instant> {
    let at = all.iter().position(|(said, _)| said.trim() == text.trim())?;
    all.drain(..=at).next_back().and_then(|(_, began)| began)
}

/// Test aid (`--hear-probe FILE...`): what is written down for sound files,
/// with no screen, no model and no app around it. Each file is one sentence
/// of the microphone: a tenth of a second at once, at the pace it was said,
/// as the scripted microphone gives it, with silence before and after.
/// Prints a line for each file, with tabs between its parts: its name, the
/// seconds from its last word to the record, the record, and when the first
/// and the last piece of that record came (seconds after the last word,
/// below zero before it).
///
/// `HEAR_PROBE_MODE`: `apart` (the default) hears as a call does that hears
/// the user apart. `fresh` opens a connection for each file and gives it
/// half a second of silence first. `one` gives every file to one connection,
/// as a call does that does not hear apart.
/// `HEAR_PROBE_GAP`: the seconds of silence after a record (3).
/// `HEAR_PROBE_HOLD_MS` and `HEAR_PROBE_EVERY_MS`: the sound is held back
/// for that long, that often, and then comes all at once, as it does when
/// the app is busy with something else.
/// `HEAR_PROBE_HOLE_MS`: the microphone gives nothing for that long before
/// each file.
/// `HEAR_PROBE_STALL_MS`: after the first tenth of a second with a voice in
/// it, no sound comes for that long, and then all of it in one piece.
/// `HEAR_PROBE_NOISE`: a hiss this loud (its level, as `level` measures it)
/// is in all the sound, the silence too, as a room is never still.
pub fn probe(cfg: &RealtimeConfig, files: &[String]) -> Result<()> {
    let mode = std::env::var("HEAR_PROBE_MODE").unwrap_or_else(|_| "apart".into());
    let number = |name: &str, or: f32| std::env::var(name).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(or);
    let gap = Duration::from_secs_f32(number("HEAR_PROBE_GAP", 3.0));
    let hold = Duration::from_secs_f32(number("HEAR_PROBE_HOLD_MS", 0.0) / 1000.0);
    let every = Duration::from_secs_f32(number("HEAR_PROBE_EVERY_MS", 1000.0) / 1000.0);
    let listening = cfg.clone();
    let open: Open = Arc::new(move || super::transcriber(&listening));
    // The far ends of a call's own connection that says nothing.
    let (main_tx, _main_in) = unbounded::<Input>();
    let (_main_out, main_rx) = unbounded::<Output>();
    let mut line: Option<Line> = match mode.as_str() {
        "apart" => Some(route((main_tx, main_rx), open.clone())),
        "one" => Some(open()?),
        _ => None,
    };
    const RATE: u32 = 24_000;
    let tenth = RATE as usize / 10;
    let mut held: Vec<Input> = Vec::new();
    let mut held_until: Option<Instant> = None;
    let mut next_hold = Instant::now() + every;
    // The room's hiss: the same numbers each time, so that two runs hear the same sound.
    let hiss = number("HEAR_PROBE_NOISE", 0.0) * 3f32.sqrt();
    let noisy = move |seed: &mut u32, mut samples: Vec<f32>| {
        if hiss > 0.0 {
            for v in &mut samples {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 17;
                *seed ^= *seed << 5;
                *v += (*seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * hiss;
            }
        }
        samples
    };
    let (mut seed, mut late_seed) = (0x9E37_79B9u32, 0x7F4A_7C15u32);
    // A tenth of a second of sound goes in, and what has come out is read.
    let mut step = |line: &Line, samples: Vec<f32>, heard: &mut Vec<(Instant, String)>, pieces: &mut Vec<Instant>| {
        let now = Instant::now();
        if !hold.is_zero() && now >= next_hold {
            held_until = Some(now + hold);
            next_hold = now + every;
        }
        held.push(Input::Audio(noisy(&mut seed, samples), RATE));
        if held_until.is_none_or(|until| now >= until) {
            held_until = None;
            for piece in held.drain(..) {
                let _ = line.0.send(piece);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        for o in line.1.try_iter() {
            match o {
                Output::UserTranscript { text, done: true } => heard.push((Instant::now(), text)),
                Output::UserTranscript { done: false, .. } => pieces.push(Instant::now()),
                Output::Error(why) => heard.push((Instant::now(), format!("ERROR {why}"))),
                _ => {}
            }
        }
    };
    if let Some(line) = &line {
        // The call needs a moment to connect, and the room is heard.
        for _ in 0..40 {
            step(line, vec![0.0; tenth], &mut Vec::new(), &mut Vec::new());
        }
    }
    for file in files {
        let mut reader = hound::WavReader::open(file)?;
        anyhow::ensure!(reader.spec().sample_rate == RATE && reader.spec().channels == 1, "{file}: not 24 kHz mono");
        let samples: Vec<f32> = reader.samples::<i16>().filter_map(|s| s.ok()).map(|s| f32::from(s) / 32768.0).collect();
        if mode == "fresh" {
            let fresh = open()?;
            for _ in 0..5 {
                step(&fresh, vec![0.0; tenth], &mut Vec::new(), &mut Vec::new());
            }
            line = Some(fresh);
        }
        let Some(to) = &line else { anyhow::bail!("no connection") };
        let mut heard: Vec<(Instant, String)> = Vec::new();
        let mut pieces: Vec<Instant> = Vec::new();
        // HEAR_PROBE_HOLE_MS: the microphone gives nothing for that long before the file.
        std::thread::sleep(Duration::from_secs_f32(number("HEAR_PROBE_HOLE_MS", 0.0) / 1000.0));
        // HEAR_PROBE_STALL_MS: after the first tenth of a second that has a
        // voice in it, no sound comes for that long, and then the sound of
        // that time comes as one piece: what a microphone thread does that
        // is busy with something else when somebody begins to speak.
        let stall = (number("HEAR_PROBE_STALL_MS", 0.0) / 100.0).round() as usize;
        let mut chunks = samples.chunks(tenth).peekable();
        let mut stalled = stall == 0;
        while let Some(chunk) = chunks.next() {
            step(to, chunk.to_vec(), &mut heard, &mut pieces);
            if !stalled && level(chunk) > 0.01 {
                stalled = true;
                let mut late: Vec<f32> = Vec::new();
                for _ in 0..stall {
                    if let Some(c) = chunks.next() {
                        late.extend_from_slice(c);
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                if !late.is_empty() {
                    let _ = to.0.send(Input::Audio(noisy(&mut late_seed, late), RATE));
                }
            }
        }
        let ended = Instant::now();
        // Silence until the record has come and it has been quiet for a while.
        loop {
            step(to, vec![0.0; tenth], &mut heard, &mut pieces);
            let last = heard.last().map(|(at, _)| *at);
            if last.is_some_and(|at| at.elapsed() >= gap) || (last.is_none() && ended.elapsed() > Duration::from_secs(10)) {
                break;
            }
        }
        let took = heard.first().map_or(0.0, |(at, _)| at.saturating_duration_since(ended).as_secs_f32());
        let text = heard.iter().map(|(_, t)| t.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        let name = std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        // When the first and the last piece of the record came, in seconds
        // after the sound ended (before it: below zero). Only the pieces
        // that came before the sentence was finished count.
        let done = heard.first().map(|(at, _)| *at);
        let after = |at: &Instant| at.saturating_duration_since(ended).as_secs_f32() - ended.saturating_duration_since(*at).as_secs_f32();
        let before: Vec<&Instant> = pieces.iter().filter(|at| done.is_none_or(|done| **at <= done)).collect();
        let (first, last) = match (before.first(), before.last()) {
            (Some(first), Some(last)) => (format!("{:.2}", after(first)), format!("{:.2}", after(last))),
            _ => (String::new(), String::new()),
        };
        println!("{name}\t{took:.2}\t{text}\t{first}\t{last}");
        if mode == "fresh"
            && let Some(old) = line.take()
        {
            let _ = old.0.send(Input::Close);
        }
    }
    if let Some(line) = line {
        let _ = line.0.send(Input::Close);
        std::thread::sleep(Duration::from_millis(600));
    }
    Ok(())
}

fn route(main: Line, open: Open) -> (Sender<Input>, Receiver<Output>) {
    let (in_tx, in_rx) = unbounded::<Input>();
    let (out_tx, out_rx) = unbounded::<Output>();
    let mut router = Router::new(in_rx, out_tx, main, open);
    // A new call: the app asks this one from here on.
    *TOLD.lock() = Some(router.told.clone());
    let spawned = std::thread::Builder::new().name("realtime-apart".into()).spawn(move || router.run());
    if let Err(e) = spawned {
        log::warn!("live: no thread to hear the user apart: {e}");
    }
    (in_tx, out_rx)
}

/// A connection that listens.
struct Ear {
    tx: Sender<Input>,
    rx: Receiver<Output>,
    /// Sentences it has written down, and when the last one was.
    heard: u32,
    wrote_at: Option<Instant>,
    /// It has given pieces of a sentence that is not finished.
    in_pieces: bool,
    /// The log has said that it was never quiet enough to close it.
    told: bool,
    /// When its last turn ended, if nothing was said since.
    turn_over: Option<Instant>,
    /// The moment of the newest piece of sound it has been given.
    given_until: Instant,
    /// How long after the microphone a piece of sound goes to it.
    lag: Duration,
    /// The moment up to which it has sound, the microphone's or silence in
    /// its place.
    has_until: Instant,
    /// It has been given sound that was not quiet: the lead is over.
    voiced: bool,
    /// When it last gave a sign of life.
    alive: Instant,
}

/// A connection that listens and was opened before anybody spoke. It gets
/// nothing while it waits. Not the room: what is said low or far off while
/// the user says nothing must not end up in their next sentence. And not
/// silence in its place: after two seconds of silence, 111 of 127 lines
/// were written down right in place of 114. When somebody begins to speak,
/// it is the connection for that voice at once, and gets the sound from a
/// moment before the first word (see `Router::tend`).
struct Spare {
    tx: Sender<Input>,
    rx: Receiver<Output>,
    /// When it was opened.
    since: Instant,
    /// When it last gave a sign of life.
    alive: Instant,
    /// When the newest ping that it has answered was sent, or when it was
    /// opened.
    answered: Instant,
}

/// Whether the tries to open a connection that listens are over, after
/// `fails` of them in a row over the time `failing_for`. `refused`: the
/// provider was reached at the last one and did not take the session
/// (`super::Refused`).
///
/// A provider that refuses will do so again: a few tries are enough.
/// Where it was not reached, the network is away for a moment, and the
/// tries go on for as long as the call's own connection lives through
/// that. Before this a loss of four seconds ended a call that the model's
/// own hearing would not even have noticed.
///
/// What the user says meanwhile is kept and written down when a
/// connection opens, as a call that the model hears itself gets the sound
/// of such a moment late. The model's calls that wait are cancelled then,
/// or when the tries are over.
fn gives_up(fails: u32, refused: bool, failing_for: Duration) -> bool {
    fails >= MOST_FAILS && (refused || failing_for >= UNREACHED_FOR)
}

/// Whether `text` is a sentence that refuses a review card or stops the app.
fn refuses(text: &str) -> bool {
    use crate::intent::Intent;
    matches!(crate::intent::classify(text, true, false), Some(Intent::No | Intent::Stop | Intent::Pause))
}

/// The words of `text` alone, in small letters: two connections do not
/// always write the same marks around the same words.
fn words_of(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect::<Vec<_>>().join(" ")
}

/// The connection that hears the room while a review card is up.
///
/// A voice has to be clearly louder than the room to get a connection. A
/// card that counts down approves when nothing was said. So a "hayır" that
/// was said low reached no connection, and the card took that for nothing
/// said. In a call where the model hears the user, the provider gets all
/// the sound and writes a low "hayır" down.
///
/// While a card is up, this connection gets all the sound too, from a
/// moment before the card on. A "hayır" or a "dur" that it writes down is
/// kept as said by the user and passed on to the app, and so refuses the
/// card. It cannot approve one: an approval counts by when the sentence
/// began, and that is not known here. Nothing else it writes is kept or
/// passed on: it hears the room, and the room is not the user. A refusal
/// is taken from it also while a connection of a voice listens: that one
/// has the sound from its own voice on, and a "hayır" said low a moment
/// before is not in it. Where both write the same refusal, it is taken
/// once (`SAME_WORDS`).
///
/// Where a low sound came while the card was up and this connection has
/// not had it, the card is told of a voice that was not heard
/// (`Owed::Unheard`), and cancels: no connection could be had, or it went.
/// It counts as gone when it gives no sign of life (`ALIVE_WITHIN`). And a
/// low sound counts as nothing said only when the connection has answered
/// a ping that was sent after it had the time to begin to write
/// (`LOW_TAIL`). When the answer came does not count: an answer can be
/// late, and it says nothing about the sound that was sent after its ping.
struct CardEar {
    tx: Sender<Input>,
    rx: Receiver<Output>,
    /// The moment of the newest piece of sound it has been given.
    given_until: Instant,
    /// It has all the sound from this moment on.
    covers_from: Instant,
    /// When it was given the first of it: the sound before that moment
    /// came all at once then.
    taken: Instant,
    /// When it last gave a sign of life.
    alive: Instant,
    /// When the newest ping that it has answered was sent: it was there
    /// then, and it has all the sound that it was given before that
    /// moment. Not when the answer came: an answer can be late.
    answered: Instant,
    /// It has written pieces of a sentence that it has not ended.
    in_pieces: bool,
}

/// A refusal that was kept as said.
struct Refused {
    /// Its words alone (`words_of`).
    words: String,
    /// When it was written down.
    at: Instant,
    /// The connection that hears the room for a card wrote it, and not
    /// the one of a voice.
    by_card: bool,
    /// The card that was up then: when it came up.
    card: Option<Instant>,
}

/// A piece of sound from the microphone.
struct Sound {
    at: Instant,
    samples: Vec<f32>,
    rate: u32,
    quiet: bool,
    lasts: Duration,
}

struct Router {
    input: Receiver<Input>,
    out: Sender<Output>,
    main_tx: Sender<Input>,
    main_rx: Receiver<Output>,
    open: Open,
    /// The connection that hears the user now, if they speak.
    ear: Option<Ear>,
    /// A connection on its way, and the moment from which it is to be given the sound.
    opening: Option<(Receiver<Result<Line>>, Instant)>,
    /// Whether a connection is kept open for what is said next.
    ahead: bool,
    /// That connection, while nobody speaks.
    spare: Option<Spare>,
    /// And one on its way to be it.
    sparing: Option<Receiver<Result<Line>>>,
    /// When the next one may be opened, and how many did not open in a row.
    spare_try: Instant,
    spare_fails: u32,
    /// The connection that hears the room while a review card is up.
    card_ear: Option<CardEar>,
    /// When the card went, while that connection is still open: what it
    /// was about to write is read before it is closed.
    card_gone: Option<Instant>,
    /// When the microphone first and last gave a sound that was not still
    /// and too low to count as a voice, while the card was up.
    low_first: Option<Instant>,
    low_at: Option<Instant>,
    /// The last refusal that was passed on to the app.
    refused: Option<Refused>,
    fails: u32,
    /// When the first of the tries that failed in a row did.
    failing_since: Option<Instant>,
    next_try: Instant,
    /// Nothing can hear the user: the call is ending.
    deaf: bool,
    /// When a connection last wrote a sentence down.
    wrote_at: Option<Instant>,
    /// No connection has been given the sound from this moment on.
    unheard_from: Instant,
    /// A connection went while the user spoke: the next is opened at once.
    again: bool,
    tail: VecDeque<Sound>,
    /// How loud each piece of the last while was, for the room's quietest moment.
    levels: VecDeque<(Instant, f32)>,
    /// The ids of the tool calls of the model's that the app has not
    /// answered yet: one it is carrying out, and those that wait in line.
    calls: Vec<String>,
    /// When the microphone last gave sound that was not quiet.
    spoke_at: Option<Instant>,
    /// When the first sound came that was not quiet and that is in no
    /// written sentence: where the next sentence began.
    said_from: Option<Instant>,
    /// Where the next sentence began is not known: the sound of that
    /// moment is not kept any more, or it may belong to either of two
    /// sentences.
    said_unknown: bool,
    /// How much sound with a voice in it a connection has been given, or
    /// is to be given, that is in no written sentence.
    voiced_for: Duration,
    /// The last voice that a connection had and that brought no words: its
    /// first sound, where that is known, and its last.
    unheard: Option<(Option<Instant>, Instant)>,
    /// A voice that may be in the sentence that was written last, or may
    /// be a sentence still on its way: its first sound and its last (see
    /// `next_begins`).
    doubt: Option<(Instant, Instant)>,
    /// The voices that a connection has been given, or is to be given, and
    /// that are in no written sentence yet: the first and the last sound
    /// of each, oldest first. A pause that may end a sentence parts two of
    /// them (`pause`). These are kept for as long as they are unwritten,
    /// also when the sound itself is not kept any more.
    voices: VecDeque<(Instant, Instant)>,
    /// How many voices on the connection that listens were given up: no
    /// words came for them in the time that words take. They may still
    /// come late. As many of the sentences that are written next may be
    /// those voices', and not the oldest of `voices`.
    given_up: usize,
    /// What this call tells the rest of the app.
    told: Arc<Told>,
}

fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

impl Router {
    fn new(input: Receiver<Input>, out: Sender<Output>, main: Line, open: Open) -> Self {
        let now = Instant::now();
        Self {
            input,
            out,
            main_tx: main.0,
            main_rx: main.1,
            open,
            ear: None,
            opening: None,
            // The tests of what happens with no such connection stand as they are.
            ahead: !cfg!(test),
            spare: None,
            sparing: None,
            spare_try: now,
            spare_fails: 0,
            card_ear: None,
            card_gone: None,
            low_first: None,
            low_at: None,
            refused: None,
            fails: 0,
            failing_since: None,
            next_try: now,
            deaf: false,
            wrote_at: None,
            unheard_from: now,
            again: false,
            tail: VecDeque::new(),
            // Until the room has been heard for a while, it counts as a
            // still one: sound is then speech rather than quiet.
            levels: VecDeque::from([(now, 0.0)]),
            calls: Vec::new(),
            spoke_at: None,
            said_from: None,
            said_unknown: false,
            voiced_for: Duration::ZERO,
            unheard: None,
            doubt: None,
            voices: VecDeque::new(),
            given_up: 0,
            told: Told::new(),
        }
    }

    fn run(&mut self) {
        let looks = tick(LOOK);
        loop {
            let from_ear = self.ear.as_ref().map(|e| e.rx.clone()).unwrap_or_else(never);
            let opened = self.opening.as_ref().map(|(rx, _)| rx.clone()).unwrap_or_else(never);
            let from_spare = self.spare.as_ref().map(|s| s.rx.clone()).unwrap_or_else(never);
            let spared = self.sparing.clone().unwrap_or_else(never);
            let from_card_ear = self.card_ear.as_ref().map(|e| e.rx.clone()).unwrap_or_else(never);
            select! {
                recv(self.input) -> m => match m {
                    Ok(Input::Audio(samples, rate)) => self.sound(samples, rate),
                    Ok(Input::Close) | Err(_) => {
                        let _ = self.main_tx.send(Input::Close);
                        self.hang_up();
                        self.last_words();
                        return;
                    }
                    Ok(other) => {
                        if let Input::ToolResult { call_id, .. } = &other {
                            // Answered: nothing of it waits any more. If it was
                            // cancelled while the app carried it out, that mark
                            // has done nothing and must not meet a later call.
                            self.calls.retain(|id| id != call_id);
                            super::take_cancelled(call_id);
                        }
                        let _ = self.main_tx.send(other);
                    }
                },
                recv(self.main_rx) -> m => match m {
                    // It hears no sound, so it has written nothing down.
                    Ok(Output::UserTranscript { .. }) => {}
                    Ok(o) => {
                        let closed = o == Output::Closed;
                        match &o {
                            Output::ToolCall(call) => self.calls.push(call.id.clone()),
                            // The turn was cut: what it had called and the app
                            // has not come to yet is not carried out. (Not at a
                            // turn that is complete: the provider says so after
                            // each call, while the call still waits in line.)
                            Output::Interrupted => super::note_cancelled(std::mem::take(&mut self.calls)),
                            Output::Restarted => self.calls.clear(),
                            _ => {}
                        }
                        if closed {
                            self.gone();
                        }
                        if self.out.send(o).is_err() || closed {
                            self.hang_up();
                            return;
                        }
                    }
                    Err(_) => {
                        self.gone();
                        let _ = self.out.send(Output::Closed);
                        self.hang_up();
                        return;
                    }
                },
                recv(from_ear) -> m => self.ear_said(m.ok()),
                recv(opened) -> m => self.opened(m.ok()),
                recv(from_spare) -> m => self.spare_said(Instant::now(), m.ok()),
                recv(spared) -> m => self.spared(Instant::now(), m.ok()),
                recv(from_card_ear) -> m => self.card_ear_said_at(Instant::now(), m.ok()),
                recv(looks) -> _ => {}
            }
            self.tend(Instant::now());
            self.told.hears.lock().1 = self.owed(Instant::now());
            if self.deaf {
                // What the user said could not be heard, and it may have
                // been a "dur": the calls of the model that still wait are
                // not carried out, as after a sentence that was heard.
                super::note_cancelled(std::mem::take(&mut self.calls));
                // The app is told why, and the call's own connection is closed.
                let _ = self.out.send(Output::Error(DEAF.into()));
                let _ = self.main_tx.send(Input::Close);
                self.hang_up();
                self.last_words();
                return;
            }
        }
    }

    /// What the call still says on its way out is the app's to read.
    fn last_words(&mut self) {
        while let Ok(o) = self.main_rx.recv_timeout(Duration::from_secs(2)) {
            // Where nothing hears the user, a call that the model still
            // makes on its way out is not carried out either: it is marked
            // before the app gets it, like those that waited.
            if self.deaf
                && let Output::ToolCall(call) = &o
            {
                super::note_cancelled([call.id.clone()]);
            }
            let closed = o == Output::Closed;
            if self.out.send(o).is_err() || closed {
                return;
            }
        }
        let _ = self.out.send(Output::Closed);
    }

    /// The call's own connection went, and the app did not ask for that.
    /// From here on nothing hears the user in this call. What still waits
    /// for a word of theirs, such as a review card that is up, must not
    /// take that for silence.
    fn gone(&mut self) {
        self.told.hears.lock().0 = true;
    }

    fn hang_up(&mut self) {
        // (Where nothing can hear the user, what was owed stays owed.)
        let mut hears = self.told.hears.lock();
        if !hears.0 {
            hears.1 = Owed::Nothing;
        }
        drop(hears);
        if let Some(ear) = self.ear.take() {
            let _ = ear.tx.send(Input::Close);
        }
        self.sparing = None;
        if let Some(spare) = self.spare.take() {
            let _ = spare.tx.send(Input::Close);
        }
        if let Some(ear) = self.card_ear.take() {
            let _ = ear.tx.send(Input::Close);
        }
    }

    /// Whether somebody has spoken and their words are not written down
    /// yet: a connection is on its way for them, or is to be opened again,
    /// or the one that listens has not written since they spoke. Sound that
    /// brings no words in a good while was no speech.
    fn words_owed(&self, now: Instant) -> bool {
        if self.deaf {
            return false;
        }
        match &self.ear {
            Some(ear) => ear.in_pieces || self.unwritten(ear.wrote_at, ear.lag, now),
            // Sound with a voice in it of which no connection has had
            // anything. Also a voice that is too short yet to tell a word
            // from a key that was struck: it counts from its first sound,
            // so that a "hayır" does not find its review card gone because
            // it had only just begun.
            None => {
                let just_now = self.spoke_at.is_some_and(|spoke| spoke >= self.unheard_from && now.saturating_duration_since(spoke) < ONSET_IN);
                self.opening.is_some() || self.again || just_now || self.begun(now).is_some()
            }
        }
    }

    /// What was said and is not written down yet, and since when (see
    /// [`Owed`]).
    fn owed(&self, now: Instant) -> Owed {
        if !self.words_owed(now) {
            let unheard = self.unheard.map(|(began, last)| Owed::Unheard { began, last });
            let Some(since) = *self.told.card.lock() else { return unheard.unwrap_or(Owed::Nothing) };
            // A review card is up. A voice that brought no words while it
            // was up stands, whatever else there is.
            if self.unheard.is_some_and(|(_, last)| last >= since) {
                return unheard.unwrap_or(Owed::Nothing);
            }
            // The connection that hears the room for the card is writing a
            // sentence: words are on their way, and it is not known when
            // they began.
            if self.card_ear.as_ref().is_some_and(|ear| ear.in_pieces) {
                return Owed::Since(None);
            }
            if let Some(first) = self.low_first {
                let last = self.low_at.unwrap_or(first);
                // A low sound that no such connection has had: none could
                // be had, or it went. That is a voice that was not heard.
                let Some(ear) = self.card_ear.as_ref().filter(|ear| first >= ear.covers_from) else {
                    return Owed::Unheard { began: None, last: last.max(since) };
                };
                // The newest ping that the connection has answered is
                // from a while ago. It may be gone, or far behind: it
                // answers in a moment, or it counts as gone then.
                if now.saturating_duration_since(ear.answered) > FRESH {
                    return Owed::Since(None);
                }
                // It shows that it wrote nothing for that sound by its
                // answer to a ping that was sent when it had had the time
                // to begin to write.
                let by = last.max(ear.taken) + LOW_TAIL;
                if ear.answered < by {
                    // The room goes on making low sounds, and the
                    // connection is there: the card waits a little for
                    // that, and then goes on.
                    if now.saturating_duration_since(last) < LOW_TAIL {
                        return Owed::Low;
                    }
                    // It is still again, and that answer has not come: the
                    // card waits for it, and does not go on without it.
                    return Owed::Since(None);
                }
            }
            return unheard.unwrap_or(Owed::Nothing);
        }
        if self.said_unknown {
            return Owed::Since(None);
        }
        // A voice for which no connection has been asked yet began at its
        // first sound.
        Owed::Since(self.said_from.or_else(|| self.voice_from()))
    }

    /// Whether somebody has spoken, and a connection that has the sound
    /// `lag` late and wrote its last sentence at `wrote` has not written
    /// those words down. The connection gets a word `lag` after it was
    /// said, and a sentence is written `ENDS` or more after its last sound.
    /// So a word said shortly before a sentence was written is not in that
    /// sentence, though it was said first: it is still on its way. Sound
    /// that brings no words in a good while was no speech.
    fn unwritten(&self, wrote: Option<Instant>, lag: Duration, now: Instant) -> bool {
        let Some(spoke) = self.spoke_at else { return false };
        now.saturating_duration_since(spoke) < NO_WORDS + lag && !self.holds(wrote, lag, spoke)
    }

    /// Whether a sentence written at `wrote`, by a connection that has the
    /// sound `lag` late, holds a voice that was last heard at `spoke`. Not
    /// where a voice is in doubt: it may be a sentence of its own.
    fn holds(&self, wrote: Option<Instant>, lag: Duration, spoke: Instant) -> bool {
        self.doubt.is_none() && wrote.is_some_and(|wrote| spoke + lag + ENDS <= wrote)
    }

    /// A piece of sound from the microphone. It is kept. A connection that
    /// listens gets it a moment later (see `give`).
    fn sound(&mut self, samples: Vec<f32>, rate: u32) {
        self.sound_at(Instant::now(), samples, rate);
    }

    /// A piece of sound that the microphone gave at `now`.
    fn sound_at(&mut self, now: Instant, samples: Vec<f32>, rate: u32) {
        let loud = level(&samples);
        self.levels.push_back((now, loud));
        while self.levels.front().is_some_and(|(at, _)| now.duration_since(*at) > ROOM) {
            self.levels.pop_front();
        }
        let room = self.levels.iter().map(|(_, l)| *l).fold(f32::INFINITY, f32::min);
        let quiet = loud < FLOOR.max(room * ABOVE_ROOM);
        if quiet && loud >= LOW_FLOOR.max(room * LOW_ABOVE_ROOM) && self.told.card.lock().is_some() {
            self.low_first.get_or_insert(now);
            self.low_at = Some(now);
        }
        let lasts = Duration::from_secs_f64(samples.len() as f64 / f64::from(rate.max(1)));
        if !quiet {
            self.spoke_at = Some(now);
            // Where a connection listens or is on its way, this may be the
            // first sound of the next sentence. Where none does, it may be
            // a key that was struck: the sentence gets its beginning when a
            // connection is opened for it (`tend`).
            if self.ear.is_some() || self.opening.is_some() || self.again {
                self.voiced_for += lasts;
                self.voice(now, lasts);
                if !self.said_unknown {
                    self.said_from.get_or_insert(now);
                }
            }
            if let Some(ear) = &mut self.ear {
                // Somebody talks: the turn that ended is not the last word.
                ear.turn_over = None;
            }
        }
        if let Some(last) = self.tail.back() {
            let gap = now.duration_since(last.at);
            if gap > lasts + Duration::from_millis(300) {
                log::debug!("live: the microphone gave no sound for {} ms{}", gap.as_millis(), if quiet { "" } else { ", and then a voice" });
            }
        }
        self.tail.push_back(Sound { at: now, samples, rate, quiet, lasts });
        // While a connection is on its way, or is to be opened again, the
        // sound it is for is kept, also past the usual time.
        let waited_for = self.opening.as_ref().map(|(_, from)| *from).or(self.again.then_some(self.unheard_from));
        while self.tail.front().is_some_and(|s| {
            let age = now.duration_since(s.at);
            age > KEPT && (age > KEPT_AT_MOST || waited_for.is_none_or(|from| s.at < from))
        }) {
            self.tail.pop_front();
        }
        self.give(now);
        self.give_card_ear();
    }

    /// Give the connection that listens the kept sound it is due: each
    /// piece as long after the microphone gave it as its lag is, so that it
    /// comes at its own pace with a short silence before the first word.
    ///
    /// The microphone does not always give that silence. It gives nothing
    /// while it is held back or was only just turned on, and a scripted one
    /// gave nothing while it made its next line. A connection that got the
    /// first word with nothing before it lost that word: "Kaç test başarısız
    /// olmuş?" was written as "Test başarısız olmuş.", and a lone "evet" was
    /// not written at all. So where no sound came before the first word,
    /// silence goes in its place, at the same pace.
    fn give(&mut self, now: Instant) {
        let Some(ear) = &mut self.ear else { return };
        // The moment of the microphone's that is due now.
        let Some(due) = now.checked_sub(ear.lag) else { return };
        let given = ear.given_until;
        for s in self.tail.iter().filter(|s| s.at > given) {
            if !ear.voiced {
                let begins = s.at.checked_sub(s.lasts).unwrap_or(s.at);
                let until = begins.min(due);
                if let Some(hole) = until.checked_duration_since(ear.has_until).filter(|hole| *hole >= HOLE) {
                    let silence = vec![0.0; (hole.min(LEAD_IN).as_secs_f64() * f64::from(s.rate)) as usize];
                    let _ = ear.tx.send(Input::Audio(silence, s.rate));
                    ear.has_until = until;
                }
            }
            if s.at > due {
                break;
            }
            let _ = ear.tx.send(Input::Audio(s.samples.clone(), s.rate));
            ear.given_until = s.at;
            ear.has_until = s.at;
            ear.voiced |= !s.quiet;
        }
    }

    /// Something from the connection that listens. `None`: it is gone.
    fn ear_said(&mut self, m: Option<Output>) {
        self.ear_said_at(Instant::now(), m);
    }

    /// Something that the connection that listens said at `now`.
    fn ear_said_at(&mut self, now: Instant, m: Option<Output>) {
        if m.is_some()
            && let Some(ear) = &mut self.ear
        {
            ear.alive = now;
        }
        match m {
            Some(Output::UserTranscript { text, done }) => {
                if let Some(ear) = &mut self.ear {
                    ear.turn_over = None;
                    ear.heard += u32::from(done);
                    ear.in_pieces = !done;
                    if done {
                        ear.wrote_at = Some(now);
                    }
                    if ear.heard >= TOO_MANY && !ear.told {
                        ear.told = true;
                        log::warn!("live: one connection has heard {TOO_MANY} sentences: it was never quiet enough to close it");
                    }
                }
                if done {
                    self.wrote_at = Some(now);
                    if !text.chars().any(char::is_alphanumeric) {
                        // The provider had the sound and wrote no word for
                        // it. That sound is not owed any more. If it was a
                        // voice, it is told as unheard: a noise, or a word
                        // that was not written down.
                        let lag = self.ear.as_ref().map_or(LEAD_IN, |ear| ear.lag);
                        let until = now.checked_sub(lag + ENDS);
                        let after = until.map_or(Duration::ZERO, |until| self.voiced_after(until));
                        if self.voiced_for.saturating_sub(after) >= ONSET {
                            let last = until.and_then(|until| self.tail.iter().rev().find(|s| !s.quiet && s.at <= until).map(|s| s.at));
                            if let Some(last) = last.or(self.spoke_at) {
                                self.unheard = Some((self.said_from.filter(|_| !self.said_unknown), last));
                            }
                        }
                        self.voiced_for = after;
                    }
                }
                if done && text.chars().any(char::is_alphanumeric) {
                    // When they began to say it goes with the sentence, for
                    // what has to tell whether it was said after something
                    // else. (A record with no word in it is a noise: it
                    // takes no beginning with it.)
                    // It is kept as said by the user here, and not by the
                    // connection's own thread: that one writes down
                    // whatever it is given.
                    let began = self.sentence_written(now);
                    let again = self.refused_already(&text, now, false, began);
                    super::note_heard(&text);
                    if let Some(began) = began {
                        super::heard_began(&text, began);
                    }
                    if again {
                        // The connection that hears the room for a card
                        // wrote the same refusal a moment ago, and the app
                        // has it. It is kept as said all the same, and it
                        // cancels what waits: only the app does not get the
                        // same sentence a second time. The pieces that it
                        // got of this one get their end.
                        log::debug!("live: a refusal was written by two connections: the app gets it once");
                        super::note_cancelled(std::mem::take(&mut self.calls));
                        let _ = self.out.send(Output::UserTranscript { text: String::new(), done: true });
                        return;
                    }
                    let mut all = self.told.began.lock();
                    if all.len() >= BEGAN_KEPT {
                        all.pop_front();
                    }
                    all.push_back((text.clone(), began));
                    drop(all);
                    // A voice that the model hears makes the provider cancel
                    // the calls that are still to be carried out, and the app
                    // skips them though they wait in line before the user's
                    // words. Here the provider hears no voice: the calls that
                    // the app has not answered yet are cancelled from here, so
                    // a "dur" is not carried out after them.
                    super::note_cancelled(std::mem::take(&mut self.calls));
                }
                // To the app, at once, whatever the model is doing: a spoken
                // "dur" stops it, a word to a review card answers it, and a
                // server that takes dictation takes the sentence. The app
                // then gives the model the words it is to answer, as text
                // (`live.rs`): not a word to a card, which the card has
                // used. Nothing goes to the model from here.
                let _ = self.out.send(Output::UserTranscript { text, done });
            }
            Some(Output::TurnComplete) => {
                if let Some(ear) = &mut self.ear
                    && ear.heard > 0
                {
                    ear.turn_over = Some(now);
                }
            }
            Some(Output::Interrupted) => {
                if let Some(ear) = &mut self.ear {
                    ear.turn_over = None;
                }
            }
            Some(Output::Error(why)) => {
                log::warn!("live: the connection that listens failed: {why}");
                self.lost();
            }
            Some(Output::Closed) | None => self.lost(),
            // The connection went and its thread opened a new session in
            // its place. That one has heard nothing of what was said: it
            // counts as gone, and the sound that is not written down yet
            // goes to the next one.
            Some(Output::Restarted) => {
                log::info!("live: the connection that listens was opened anew by the provider: it has not heard what was said");
                if let Some(ear) = &self.ear {
                    let _ = ear.tx.send(Input::Close);
                }
                self.lost();
            }
            // What a connection says about itself.
            Some(_) => {}
        }
    }

    /// A connection that gave no sign of life counts as gone. One can go
    /// with nothing to show it, where the network went: its thread sees
    /// that after a quarter of a minute only, and a sentence is over by
    /// then.
    fn watch(&mut self, now: Instant) {
        // What a connection has said and nobody has read yet is a sign of life too.
        let quiet = |alive: Instant, rx: &Receiver<Output>| now.saturating_duration_since(alive) > ALIVE_WITHIN && rx.is_empty();
        if self.spare.as_ref().is_some_and(|spare| quiet(spare.alive, &spare.rx)) {
            log::info!("live: the connection that is kept open gave no sign of life: another one is opened");
            if let Some(spare) = self.spare.take() {
                let _ = spare.tx.send(Input::Close);
            }
            self.spare_try = now;
        }
        if self.card_ear.as_ref().is_some_and(|ear| quiet(ear.alive, &ear.rx)) {
            log::info!("live: the connection that hears the room for a review card gave no sign of life");
            self.card_ear_said_at(now, None);
        }
        if self.ear.as_ref().is_some_and(|ear| quiet(ear.alive, &ear.rx)) {
            log::warn!("live: the connection that listens gave no sign of life");
            if let Some(ear) = &self.ear {
                let _ = ear.tx.send(Input::Close);
            }
            self.lost();
        }
    }

    /// A sentence with words in it was written at `now`. When the user
    /// began to say it, if that is known. And the next one gets its
    /// beginning.
    fn sentence_written(&mut self, now: Instant) -> Option<Instant> {
        let began = self.said_from.take().filter(|_| !self.said_unknown);
        let lag = self.ear.as_ref().map_or(LEAD_IN, |ear| ear.lag);
        self.next_begins(now, lag);
        began
    }

    /// A piece of sound with a voice in it, `lasts` long, came at `at` and
    /// is for a connection: it goes on the voice before it, or begins one
    /// if a pause that may end a sentence lies between.
    fn voice(&mut self, at: Instant, lasts: Duration) {
        let begins = at.checked_sub(lasts).unwrap_or(at);
        match self.voices.back_mut() {
            Some((_, last)) if begins.saturating_duration_since(*last) < pause() => *last = at,
            _ => {
                if self.voices.len() >= VOICES_KEPT {
                    // More than can be kept: which sentence began where is
                    // not known any more.
                    self.voices.pop_front();
                    self.said_from = None;
                    self.said_unknown = true;
                }
                self.voices.push_back((at, at));
            }
        }
    }

    /// How much sound with a voice in it the microphone gave after `after`,
    /// of what is kept.
    fn voiced_after(&self, after: Instant) -> Duration {
        self.tail.iter().filter(|s| s.at > after && !s.quiet).map(|s| s.lasts).sum()
    }

    /// A sentence was written at `wrote` by a connection that has the sound
    /// `lag` late. Where the next one begins: at the first sound with a
    /// voice in it that this sentence cannot hold (see `ENDS`). The user
    /// may have gone on talking while it was being written, so that sound
    /// can be older than the writing. Counted from the writing, a sentence
    /// said before a review card came up looked as if said after it.
    ///
    /// The written sentence is the oldest voice that was in none yet, and
    /// it ended at its first pause that was long enough to end one.
    /// Usually no other voice began before the last moment that this
    /// sentence can hold. If one did, the sentence took long to be
    /// written, and that voice may be part of it or a sentence of its own
    /// that is still on its way. Then the next beginning is not known: a
    /// time that may be too late would let a sentence count as said after
    /// something that it was said before. And that voice is in doubt: it
    /// counts as on its way until a sentence is written or the time that
    /// words take is over.
    fn next_begins(&mut self, wrote: Instant, lag: Duration) {
        let behind = lag + ENDS;
        self.said_from = None;
        self.said_unknown = false;
        self.doubt = None;
        let Some(until) = wrote.checked_sub(behind) else {
            self.voices.clear();
            self.said_unknown = true;
            self.voiced_for = Duration::ZERO;
            return;
        };
        self.voiced_for = self.voiced_after(until);
        // The sentence holds the oldest voice, as far as `until` at the most.
        // Unless a voice was given up before: then the sentence may be
        // that one's, come late, and every voice here is still in doubt.
        let late = self.given_up > 0;
        self.given_up = self.given_up.saturating_sub(1);
        match self.voices.front_mut() {
            Some(_) if late => {}
            Some((_, last)) if *last <= until => {
                self.voices.pop_front();
            }
            Some((first, _)) => {
                // That voice goes on: the rest of it is in no sentence yet.
                // Where the sound of that moment is not kept any more, the
                // rest began at `until` at the earliest.
                let rest = if behind < KEPT { self.tail.iter().find(|s| s.at > until && !s.quiet).map(|s| s.at) } else { None };
                *first = rest.unwrap_or(until).max(*first);
            }
            None => {}
        }
        match self.voices.front().copied() {
            None => {}
            Some((first, _)) if first >= until => self.said_from = Some(first),
            Some((first, _)) => {
                let last = self.voices.iter().take_while(|(first, _)| *first < until).map(|(_, last)| (*last).min(until)).last().unwrap_or(first);
                self.said_unknown = true;
                self.doubt = Some((first, last));
                // It counts as a voice, however little of its sound is kept.
                self.voiced_for = self.voiced_for.max(ONSET);
            }
        }
        if self.given_up > 0 {
            // Words may still come late for a voice that was given up: the
            // sentence that is written next has no beginning that is known.
            self.said_from = None;
            self.said_unknown = true;
        }
    }

    /// The connection that listened is gone. If it went in the middle of a
    /// sentence, the app has pieces of that sentence and no end: it is told
    /// to forget them. If somebody has said something that it had not
    /// written down, another connection is opened at once and gets the
    /// sound from the end of its last written sentence on, as far back as
    /// it is kept. Words that were written down are not given again: a
    /// "gönder" heard twice sends twice.
    fn lost(&mut self) {
        let Some(ear) = self.ear.take() else { return };
        if ear.in_pieces {
            log::warn!("live: the connection that listens went in the middle of a sentence: its start may be lost");
            let _ = self.out.send(Output::UserTranscript { text: String::new(), done: true });
        }
        let now = Instant::now();
        self.again = self.unwritten(ear.wrote_at, ear.lag, now);
        // What it wrote last ended `ENDS` or more before it was written,
        // and it had the sound `lag` late: the sound from there on is in no
        // sentence yet.
        let written_until = ear.wrote_at.and_then(|wrote| wrote.checked_sub(ear.lag + ENDS));
        self.unheard_from = written_until.map_or(self.unheard_from, |until| until.max(self.unheard_from));
    }

    /// A connection that was on its way is here, or did not open.
    fn opened(&mut self, m: Option<Result<Line>>) {
        self.opened_at(Instant::now(), m);
    }

    /// A connection that was on its way is here at `now`, or did not open.
    fn opened_at(&mut self, now: Instant, m: Option<Result<Line>>) {
        let Some((_, from)) = self.opening.take() else { return };
        match m {
            Some(Ok((tx, rx))) => {
                self.fails = 0;
                self.failing_since = None;
                // All the sound from `from` on comes at the pace it was
                // said, the silence before the first word too: each piece
                // as much later as the first is now. (After a connection
                // was lost the sound is behind already: there the lead is
                // all the wait, and what was kept comes at once.)
                let lag = if self.again { LEAD_IN } else { now.duration_since(from).max(LEAD_IN) };
                self.again = false;
                let given_until = from.checked_sub(Duration::from_nanos(1)).unwrap_or(from);
                log::debug!("live: the connection that listens is open: it has the sound {} ms late", lag.as_millis());
                self.ear = Some(Ear { tx, rx, heard: 0, wrote_at: None, in_pieces: false, told: false, turn_over: None, given_until, lag, has_until: from, voiced: false, alive: now });
                self.give(now);
            }
            Some(Err(e)) => self.failed_for(from, &format!("{e:#}"), super::was_refused(&e)),
            None => self.failed_for(from, "its thread ended", false),
        }
    }

    /// The connection that was to hear the sound from `from` did not open.
    /// That sound is still to be written down: the next try is for it,
    /// whether the user still speaks or not.
    fn failed_for(&mut self, from: Instant, why: &str, refused: bool) {
        self.unheard_from = self.unheard_from.max(from);
        self.again = true;
        self.failed(why, refused);
    }

    fn failed(&mut self, why: &str, refused: bool) {
        let now = Instant::now();
        self.fails += 1;
        let since = *self.failing_since.get_or_insert(now);
        self.next_try = now + (RETRY * self.fails).min(RETRY_AT_MOST);
        log::warn!("live: a connection that listens did not open: {why}");
        if gives_up(self.fails, refused, now.saturating_duration_since(since)) {
            log::warn!("live: nothing hears the user: the call ends");
            self.deaf = true;
            self.told.hears.lock().0 = true;
        }
    }

    /// Whether it was quiet since `since`: sound came, and every piece of
    /// it was quiet. No sound at all says nothing: the app passes none on
    /// while it carries out a call, and the user may be talking.
    fn quiet_since(&self, since: Instant) -> bool {
        let mut pieces = self.tail.iter().filter(|s| s.at >= since).peekable();
        pieces.peek().is_some() && pieces.all(|s| s.quiet)
    }

    /// When somebody began to speak, if they have: sound that was not quiet
    /// for long enough in the last moment, of which no connection has had
    /// anything.
    fn begun(&self, now: Instant) -> Option<Instant> {
        let since = self.unheard_from.max(now.checked_sub(ONSET_IN).unwrap_or(now));
        let said: Duration = self.tail.iter().filter(|s| s.at >= since && !s.quiet).map(|s| s.lasts).sum();
        if said < ONSET {
            return None;
        }
        self.voice_from()
    }

    /// The first sound of the voice that was heard last, of which no
    /// connection has had anything: the first of the sound that led up to
    /// it, as far back as it is kept. A sound from longer before it is not
    /// part of it.
    fn voice_from(&self) -> Option<Instant> {
        let mut first = None;
        for s in self.tail.iter().rev().take_while(|s| s.at >= self.unheard_from) {
            if !s.quiet {
                first = Some(s.at);
            } else if first.is_some_and(|f| f.duration_since(s.at) > ONSET_IN) {
                break;
            }
        }
        first
    }

    fn tend(&mut self, now: Instant) {
        if self.deaf {
            return;
        }
        self.watch(now);
        self.give(now);
        // Words that were said and are not written down yet stay with the
        // connection that heard them: a turn can end in the middle of a
        // sentence, when the user talked over the one before.
        // A connection has the sound later than the microphone gave it, by
        // its lag: the time in which words may still come counts from there.
        let owed = self.ear.as_ref().is_some_and(|ear| self.unwritten(ear.wrote_at, ear.lag, now));
        // A voice that the connection had, and no words came for it in the
        // time that words take. It is not owed any more, and it is not
        // forgotten either (see `Owed::Unheard`).
        if let Some((wrote, lag, pieces)) = self.ear.as_ref().map(|ear| (ear.wrote_at, ear.lag, ear.in_pieces))
            && self.voiced_for >= ONSET
            && let Some(spoke) = self.spoke_at
            && now.saturating_duration_since(spoke) >= NO_WORDS + lag
            && !self.holds(wrote, lag, spoke)
        {
            // Said at the usual level: a sentence of the user's may be lost
            // here, and the log is all that tells afterwards why.
            log::info!(
                "live: a voice brought no words in {} ms: the connection that listens had the sound {} ms late{}",
                now.saturating_duration_since(spoke).as_millis(),
                lag.as_millis(),
                if pieces { ", and it wrote pieces of a sentence that it did not end" } else { "" }
            );
            self.unheard = Some((self.said_from.filter(|_| !self.said_unknown), spoke));
            // It is given up. But words for it may still come late, and
            // they must not get the beginning of what is said next: on
            // this connection the next beginning is not known, until a
            // sentence has been written.
            self.voiced_for = Duration::ZERO;
            self.given_up += self.voices.len().max(1);
            self.voices.clear();
            self.said_from = None;
            self.said_unknown = true;
            self.doubt = None;
        }
        let quiet = self.quiet_since(now.checked_sub(QUIET_FOR).unwrap_or(now));
        if let Some(ear) = &mut self.ear {
            if ear.turn_over.is_none() && !owed && ear.heard > 0 && ear.wrote_at.is_some_and(|wrote| now.duration_since(wrote) > NO_WORDS) {
                // Words came and the end of their turn did not: it counts as ended.
                ear.turn_over = Some(now);
            }
            // The user has finished, and it is quiet: what they say next is
            // for a connection that has heard nothing. And sound that
            // brought no words in a good while was a noise.
            let done = ear.turn_over.is_some_and(|over| now.duration_since(over) >= SETTLE);
            let noise = ear.heard == 0 && self.spoke_at.is_none_or(|spoke| now.duration_since(spoke) > NO_WORDS + ear.lag);
            if (done || noise) && !owed && quiet {
                log::debug!("live: the connection that listens is closed after {} sentences{}", ear.heard, if done { "" } else { ": the sound brought no words" });
                if ear.in_pieces {
                    // The app has pieces of a sentence that will not be
                    // ended any more. It waits for the end of what it was
                    // given, and holds back what it has to tell the model
                    // until then: it gets an end with no words.
                    let _ = self.out.send(Output::UserTranscript { text: String::new(), done: true });
                }
                let _ = ear.tx.send(Input::Close);
                self.ear = None;
                self.unheard_from = now.checked_sub(QUIET_FOR).unwrap_or(now);
                // Nothing that was said is unwritten: what is said next begins then.
                self.said_from = None;
                self.said_unknown = false;
                self.voiced_for = Duration::ZERO;
                self.doubt = None;
                self.voices.clear();
                self.given_up = 0;
            }
        }
        // Somebody begins to speak and nothing listens: a connection is
        // opened for what they say. Not sooner: one that waits through a
        // silence writes worse, and is a connection held for nothing.
        if self.ear.is_none() && self.opening.is_none() && self.next_try <= now {
            let kept = now.checked_sub(KEPT).unwrap_or(now);
            let from = if self.again {
                Some(self.unheard_from.max(kept))
            } else {
                let first = self.begun(now);
                if let Some(first) = first {
                    // The sentence that this connection writes first began there.
                    self.said_from = Some(first);
                    self.said_unknown = false;
                    self.voiced_for = self.tail.iter().filter(|s| s.at >= first && !s.quiet).map(|s| s.lasts).sum();
                    self.voices.clear();
                    self.given_up = 0;
                    let voiced: Vec<(Instant, Duration)> = self.tail.iter().filter(|s| s.at >= first && !s.quiet).map(|s| (s.at, s.lasts)).collect();
                    for (at, lasts) in voiced {
                        self.voice(at, lasts);
                    }
                }
                first.map(|first| self.unheard_from.max(kept).max(first.checked_sub(LEAD_IN).unwrap_or(first)))
            };
            if let Some(from) = from {
                if let Some(spare) = self.spare.take() {
                    // The connection that was kept open listens from here
                    // on. It gets the sound from `from` on at once, and
                    // what comes after it as the microphone gives it: it is
                    // not behind. It has heard nothing before `from`, as a
                    // connection that is opened for this voice has not.
                    log::debug!("live: somebody speaks: the connection that was kept open listens, from the sound of the last {} ms on", now.saturating_duration_since(from).as_millis());
                    self.again = false;
                    // A connection listens: the tries that failed before it are over.
                    self.fails = 0;
                    self.failing_since = None;
                    let given_until = from.checked_sub(Duration::from_nanos(1)).unwrap_or(from);
                    self.ear = Some(Ear { tx: spare.tx, rx: spare.rx, heard: 0, wrote_at: None, in_pieces: false, told: false, turn_over: None, given_until, lag: Duration::ZERO, has_until: from, voiced: false, alive: spare.alive });
                    self.give(now);
                } else if let Some(on_its_way) = self.sparing.take() {
                    // One that is on its way is for this voice: it gets the
                    // sound from `from` on when it is here.
                    log::debug!("live: somebody speaks: the connection on its way is for the sound of the last {} ms", now.saturating_duration_since(from).as_millis());
                    self.opening = Some((on_its_way, from));
                } else {
                    match self.dial() {
                        Ok(rx) => {
                            log::debug!("live: somebody speaks: a connection that listens is opened, for the sound of the last {} ms", now.saturating_duration_since(from).as_millis());
                            self.opening = Some((rx, from));
                        }
                        // The sound from `from` on is still to be
                        // written: the next try is for it.
                        Err(e) => self.failed_for(from, &format!("no thread: {e}"), false),
                    }
                }
            }
        }
        self.tend_card(now);
        self.keep_spare(now);
    }

    /// While a review card is up, a connection hears the room for it (see
    /// `CardEar`): the one that was kept open, which has heard nothing. A
    /// voice that began at the same moment has taken that one already, and
    /// the next one that is opened is the card's.
    fn tend_card(&mut self, now: Instant) {
        let Some(since) = *self.told.card.lock() else {
            (self.low_first, self.low_at) = (None, None);
            // The card is gone. What its connection had just written is
            // read before it is closed: the card may have gone for that
            // very sentence, and the app still gets it.
            if self.card_ear.is_some() && now.saturating_duration_since(*self.card_gone.get_or_insert(now)) >= SETTLE {
                self.card_gone = None;
                let said: Vec<Output> = self.card_ear.as_ref().map(|ear| ear.rx.try_iter().collect()).unwrap_or_default();
                for said in said {
                    self.card_ear_said_at(now, Some(said));
                }
                if let Some(ear) = self.card_ear.take() {
                    let _ = ear.tx.send(Input::Close);
                }
            }
            return;
        };
        self.card_gone = None;
        if self.card_ear.is_none()
            && let Some(spare) = self.spare.take()
        {
            log::debug!("live: a review card is up: a connection hears the room for it");
            // From a moment before the card on, as far as that sound is kept.
            let from = since.checked_sub(LEAD_IN).unwrap_or(since);
            let covers_from = self.tail.front().map_or(now, |s| s.at).max(from);
            self.card_ear = Some(CardEar {
                tx: spare.tx,
                rx: spare.rx,
                given_until: from.checked_sub(Duration::from_nanos(1)).unwrap_or(from),
                covers_from,
                taken: now,
                alive: spare.alive,
                answered: spare.answered,
                in_pieces: false,
            });
        }
        self.give_card_ear();
    }

    /// The connection that hears the room for a card gets all the sound it
    /// has not had, as the microphone gave it.
    fn give_card_ear(&mut self) {
        let Some(ear) = &mut self.card_ear else { return };
        for s in self.tail.iter().filter(|s| s.at > ear.given_until) {
            let _ = ear.tx.send(Input::Audio(s.samples.clone(), s.rate));
        }
        if let Some(last) = self.tail.back() {
            ear.given_until = ear.given_until.max(last.at);
        }
    }

    /// Something from the connection that hears the room for a card.
    /// `None`: it is gone, and the next one that is kept open takes its
    /// place if the card is still up.
    fn card_ear_said_at(&mut self, now: Instant, m: Option<Output>) {
        if m.is_some()
            && let Some(ear) = &mut self.card_ear
        {
            ear.alive = now;
            if let Some(Output::Alive(sent)) = &m {
                ear.answered = ear.answered.max(*sent);
                // A low sound that it had, and for which it wrote nothing
                // when it had had the time to begin, was no word. It is
                // forgotten: if this connection goes later, that sound is
                // not one that nobody heard.
                if let Some(first) = self.low_first
                    && first >= ear.covers_from
                    && !ear.in_pieces
                    && *sent >= self.low_at.unwrap_or(first).max(ear.taken) + LOW_TAIL
                {
                    (self.low_first, self.low_at) = (None, None);
                }
            }
        }
        match m {
            Some(Output::UserTranscript { text, done }) => {
                if let Some(ear) = &mut self.card_ear {
                    ear.in_pieces = !done;
                }
                // A refusal is taken from here also while a connection of
                // a voice listens. That one has the sound from its voice
                // on: a "hayır" said low a moment before is not in it.
                if done && refuses(&text) {
                    log::info!("live: a refusal was written down by the connection that hears the room for a review card");
                    // Kept as said and cancelling what waits, whatever the
                    // other connection wrote: only the app does not get
                    // the same sentence a second time.
                    let again = self.refused_already(&text, now, true, None);
                    super::note_heard(&text);
                    super::note_cancelled(std::mem::take(&mut self.calls));
                    if !again {
                        let mut all = self.told.began.lock();
                        if all.len() >= BEGAN_KEPT {
                            all.pop_front();
                        }
                        all.push_back((text.clone(), None));
                        drop(all);
                        let _ = self.out.send(Output::UserTranscript { text, done });
                    }
                }
            }
            // It is gone, or its thread opened a new session in its place,
            // which has heard nothing. What it had heard and not written
            // down is lost: the next one has to hear it again, as far as
            // that sound is kept, and the card is told if it cannot.
            Some(Output::Error(_)) | Some(Output::Closed) | Some(Output::Restarted) | None => {
                if let Some(ear) = self.card_ear.take() {
                    let _ = ear.tx.send(Input::Close);
                    if ear.in_pieces {
                        // It was writing a sentence: somebody spoke.
                        let at = self.told.card.lock().unwrap_or(ear.covers_from);
                        self.low_first = Some(self.low_first.map_or(at, |first| first.min(at)));
                    }
                }
            }
            Some(_) => {}
        }
    }

    /// Whether the app has the refusal `text`, written at `now`, already:
    /// the other connection wrote the same words a moment ago. `by_card`:
    /// the connection that hears the room for a card wrote this one, and
    /// not the one of a voice. `began`: when it began to be said, if that
    /// is known. If the app does not have it, it is remembered as passed
    /// on now.
    ///
    /// Only within one card: a "hayır" to the next card is a new one. And
    /// not where this one began after the other was written.
    fn refused_already(&mut self, text: &str, now: Instant, by_card: bool, began: Option<Instant>) -> bool {
        if !refuses(text) {
            return false;
        }
        let words = words_of(text);
        let card = *self.told.card.lock();
        let same = self.refused.as_ref().is_some_and(|before| {
            before.by_card != by_card
                && before.words == words
                && now.saturating_duration_since(before.at) < SAME_WORDS
                && (card.is_none() || card == before.card)
                && began.is_none_or(|began| began <= before.at)
        });
        if same {
            self.refused = None;
            return true;
        }
        self.refused = Some(Refused { words, at: now, by_card, card });
        false
    }

    /// Open a connection that listens, on a thread of its own: the
    /// connection comes on what is returned.
    fn dial(&self) -> std::io::Result<Receiver<Result<Line>>> {
        let (tx, rx) = bounded(1);
        let open = self.open.clone();
        std::thread::Builder::new().name("realtime-apart-open".into()).spawn(move || {
            let _ = tx.send(open());
        })?;
        Ok(rx)
    }

    /// A connection is kept open for what is said next, also while one
    /// listens: that one is closed when its sentence is over, and the user
    /// often goes on a second later. Opening one takes about a third of a
    /// second, and a connection opened at the first word has the sound a
    /// second late (see `opened_at`).
    fn keep_spare(&mut self, now: Instant) {
        if !self.ahead || self.deaf || self.opening.is_some() || self.again {
            return;
        }
        // One that has waited for long is replaced: the old one stays until
        // the new one is here, so that a voice in that moment has one.
        let old = self.spare.as_ref().is_none_or(|spare| now.saturating_duration_since(spare.since) > SPARE_FOR);
        if old && self.sparing.is_none() && self.spare_try <= now {
            match self.dial() {
                Ok(rx) => self.sparing = Some(rx),
                Err(e) => {
                    log::warn!("live: no thread to open a connection that listens: {e}");
                    self.spare_try = now + SPARE_RETRY;
                }
            }
        }
    }

    /// The connection that was to be kept open is here at `now`, or did not open.
    fn spared(&mut self, now: Instant, m: Option<Result<Line>>) {
        self.sparing = None;
        match m {
            Some(Ok((tx, rx))) => {
                log::debug!("live: a connection that listens is open for what is said next");
                self.spare_fails = 0;
                if let Some(old) = self.spare.replace(Spare { tx, rx, since: now, alive: now, answered: now }) {
                    let _ = old.tx.send(Input::Close);
                }
            }
            // Not a failure of the call yet: the next voice opens one of
            // its own, and the call ends if that cannot be opened either.
            // Each try waits twice as long as the one before: a provider
            // that refuses connections because there were too many is not
            // asked every two seconds.
            Some(Err(e)) => {
                log::info!("live: no connection could be kept open for what is said next: {e:#}");
                self.spare_failed(now);
            }
            None => self.spare_failed(now),
        }
    }

    fn spare_failed(&mut self, now: Instant) {
        self.spare_try = now + SPARE_RETRY * 2u32.pow(self.spare_fails.min(4));
        self.spare_fails += 1;
    }

    /// Something from the connection that is kept open. `None`: it is gone.
    fn spare_said(&mut self, now: Instant, m: Option<Output>) {
        if m.is_some()
            && let Some(spare) = &mut self.spare
        {
            spare.alive = now;
            if let Some(Output::Alive(sent)) = &m {
                spare.answered = spare.answered.max(*sent);
            }
        }
        match m {
            // It has been given no sound, so nobody said what it wrote
            // down: that is not passed on.
            Some(Output::UserTranscript { text, done: true }) if text.chars().any(char::is_alphanumeric) => {
                log::warn!("live: the connection that is kept open wrote something down though it was given no sound: it is not passed on");
            }
            Some(Output::Error(_)) | Some(Output::Closed) | None => {
                self.spare = None;
                self.spare_try = now + SPARE_RETRY;
            }
            // Its thread opened a new session in its place: that one waits from now.
            Some(Output::Restarted) => {
                if let Some(spare) = &mut self.spare {
                    spare.since = now;
                }
            }
            Some(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    /// The far ends of a connection: what was sent into it, and what it says.
    type Far = (Receiver<Input>, Sender<Output>);

    /// The app's ends of a call, the far ends of its own connection, and
    /// the far ends of every listening connection opened so far.
    struct Call {
        tx: Sender<Input>,
        rx: Receiver<Output>,
        main_in: Receiver<Input>,
        main_out: Sender<Output>,
        ears: Arc<Mutex<Vec<Far>>>,
    }

    /// A call whose listening connections open, or are refused by the provider.
    fn call(opens: bool) -> Call {
        call_that(move |_| if opens { Ok(()) } else { Err(crate::realtime::Refused("test closed the session during setup: 1008 no".into()).into()) })
    }

    /// The provider is not reached: what a network that is away gives.
    fn away() -> anyhow::Error {
        anyhow::anyhow!("connecting to the provider: no route to host")
    }

    /// A call whose try number `n` to open a listening connection goes as `opens(n)` says.
    fn call_that(opens: impl Fn(usize) -> Result<(), anyhow::Error> + Send + Sync + 'static) -> Call {
        let (main_tx, main_in) = unbounded();
        let (main_out, main_rx) = unbounded();
        let ears: Arc<Mutex<Vec<Far>>> = Arc::default();
        let made = ears.clone();
        let tries = std::sync::atomic::AtomicUsize::new(0);
        let open: Open = Arc::new(move || {
            opens(tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst))?;
            let (tx, far_in) = unbounded();
            let (far_out, rx) = unbounded();
            made.lock().push((far_in, far_out));
            Ok((tx, rx))
        });
        let (tx, rx) = route((main_tx, main_rx), open);
        Call { tx, rx, main_in, main_out, ears }
    }

    fn wait_for<T>(what: &str, mut got: impl FnMut() -> Option<T>) -> T {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(t) = got() {
                return t;
            }
            assert!(Instant::now() < until, "waited in vain for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A piece of sound of ten milliseconds, as loud as `level`.
    fn piece(level: f32) -> Input {
        Input::Audio(vec![level; 160], 16000)
    }

    /// Somebody speaks for a while at `level`, piece after piece.
    fn speak(c: &Call, level: f32, lasts: Duration) {
        let until = Instant::now() + lasts;
        while Instant::now() < until {
            c.tx.send(piece(level)).unwrap();
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    /// Silence for a while, piece after piece, as a microphone gives it.
    fn hush(c: &Call, lasts: Duration) {
        speak(c, 0.0, lasts);
    }

    /// The levels of the sound a connection was given since this was last asked.
    fn sounds(rx: &Receiver<Input>) -> Vec<f32> {
        rx.try_iter().filter_map(|i| if let Input::Audio(s, _) = i { Some(s[0]) } else { None }).collect()
    }

    /// The far ends of the `n`th listening connection, once it has been
    /// opened and given sound: the user speaks at `level` until then.
    fn listening(c: &Call, n: usize, level: f32) -> Far {
        let far = wait_for("a connection that listens", || {
            c.tx.send(piece(level)).unwrap();
            c.ears.lock().get(n).cloned()
        });
        wait_for("its first sound", || (far.0.try_iter().count() > 0 || { c.tx.send(piece(level)).unwrap(); false }).then_some(()));
        far
    }

    fn closed(far: &Far) {
        wait_for("the connection to be closed", || far.0.try_iter().any(|i| matches!(i, Input::Close)).then_some(()));
    }

    /// A router that no thread runs, to put sound into and ask.
    fn still() -> Router {
        let (_, input) = unbounded();
        let (out, _) = unbounded();
        let (main_tx, _) = unbounded();
        let (_, main_rx) = unbounded();
        let mut r = Router::new(input, out, (main_tx, main_rx), Arc::new(|| anyhow::bail!("none")));
        r.levels.clear();
        r
    }

    #[test]
    fn no_connection_listens_until_somebody_speaks_and_then_one_does() {
        let c = call(true);
        // Silence, and a key that is struck: nothing is opened.
        hush(&c, Duration::from_millis(60));
        c.tx.send(piece(0.3)).unwrap();
        hush(&c, Duration::from_millis(60));
        assert_eq!(c.ears.lock().len(), 0, "a connection was held with nobody speaking");
        // Somebody speaks: a connection is opened and gets the moment before the first word, then the words.
        let (heard, says) = listening(&c, 0, 0.2);
        speak(&c, 0.2, LEAD_IN * 2);
        let mut got: Vec<f32> = Vec::new();
        wait_for("the words", || {
            got.extend(sounds(&heard));
            got.contains(&0.2).then_some(())
        });
        // The picture goes to the model; the sound does not.
        c.tx.send(Input::Frame(vec![1, 2, 3])).unwrap();
        assert!(matches!(c.main_in.recv_timeout(Duration::from_secs(1)).unwrap(), Input::Frame(_)));
        assert!(c.main_in.try_recv().is_err());
        // What the connection writes down is what the app hears, piece by piece.
        // Nothing of it goes to the model from here: the app decides what the model is to answer.
        says.send(Output::UserTranscript { text: "iki ".into(), done: false }).unwrap();
        says.send(Output::UserTranscript { text: "iki numara".into(), done: true }).unwrap();
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::UserTranscript { text: "iki ".into(), done: false });
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::UserTranscript { text: "iki numara".into(), done: true });
        assert!(c.main_in.recv_timeout(Duration::from_millis(60)).is_err());
        // The text the app then sends goes to the model like anything but sound.
        c.tx.send(Input::Text("iki numara".into())).unwrap();
        assert!(matches!(c.main_in.recv_timeout(Duration::from_secs(1)).unwrap(), Input::Text(t) if t == "iki numara"));
        // Its own answer is nobody's business. What the model says comes through, and a record of its own would not.
        says.send(Output::ModelTranscript { text: "Tamam".into(), done: true }).unwrap();
        says.send(Output::Audio(vec![1, 2], 24000)).unwrap();
        c.main_out.send(Output::UserTranscript { text: "x".into(), done: true }).unwrap();
        c.main_out.send(Output::ModelTranscript { text: "İkinciyi seçtim.".into(), done: true }).unwrap();
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::ModelTranscript { text: "İkinciyi seçtim.".into(), done: true });
    }

    #[test]
    fn after_a_sentence_and_a_quiet_moment_the_connection_is_closed_and_the_next_words_get_a_new_one() {
        let c = call(true);
        let first = listening(&c, 0, 0.2);
        first.1.send(Output::UserTranscript { text: "Rate limit session'ı ne soruyor?".into(), done: true }).unwrap();
        wait_for("the sentence", || c.rx.try_recv().ok());
        // A turn that ends while somebody talks closes nothing.
        first.1.send(Output::TurnComplete).unwrap();
        speak(&c, 0.3, QUIET_FOR + SETTLE + Duration::from_millis(40));
        assert_eq!(c.ears.lock().len(), 1);
        assert!(!first.0.try_iter().any(|i| matches!(i, Input::Close)));
        // It ends again, and now it is quiet: the connection is closed, and no other is opened for the silence.
        // (A sentence is written a while after its last sound: the connection has the sound late,
        // and the provider waits for the quiet after it.)
        hush(&c, LEAD_IN * 2 + ENDS);
        first.1.send(Output::UserTranscript { text: "iki numara".into(), done: true }).unwrap();
        first.1.send(Output::TurnComplete).unwrap();
        hush(&c, QUIET_FOR + SETTLE + Duration::from_millis(60));
        closed(&first);
        hush(&c, LEAD_IN * 2);
        assert_eq!(c.ears.lock().len(), 1, "a connection was opened for silence");
        // The user speaks again: a new connection, which gets the moment before the words and the
        // words, and nothing of what was said to the first.
        let second = listening(&c, 1, 0.4);
        speak(&c, 0.4, LEAD_IN * 2);
        let mut got: Vec<f32> = Vec::new();
        wait_for("the new words at the second", || {
            got.extend(sounds(&second.0));
            got.contains(&0.4).then_some(())
        });
        assert!(got.iter().all(|s| *s == 0.0 || *s == 0.4), "{got:?}");
    }

    #[test]
    fn words_not_written_down_yet_stay_with_the_connection_that_heard_them() {
        let c = call(true);
        let first = listening(&c, 0, 0.2);
        first.1.send(Output::UserTranscript { text: "Login hatası session'ına şunu yaz".into(), done: true }).unwrap();
        wait_for("the sentence", || c.rx.try_recv().ok());
        // The user goes on while the turn of the first sentence is still ending,
        // and then stops for a moment in the middle of the next one.
        speak(&c, 0.3, Duration::from_millis(30));
        first.1.send(Output::TurnComplete).unwrap();
        hush(&c, QUIET_FOR + SETTLE + Duration::from_millis(40));
        assert!(!first.0.try_iter().any(|i| matches!(i, Input::Close)), "the connection was closed in the middle of a sentence");
        // Its words come, the turn ends, it is quiet: now it is closed.
        first.1.send(Output::UserTranscript { text: "önce testleri çalıştır".into(), done: true }).unwrap();
        first.1.send(Output::TurnComplete).unwrap();
        hush(&c, QUIET_FOR + SETTLE + Duration::from_millis(60));
        closed(&first);
    }

    #[test]
    fn a_connection_opened_for_a_noise_is_closed_when_no_words_come() {
        let c = call(true);
        let first = listening(&c, 0, 0.5);
        hush(&c, NO_WORDS + QUIET_FOR + Duration::from_millis(80));
        closed(&first);
        assert_eq!(c.ears.lock().len(), 1);
    }

    #[test]
    fn a_connection_that_goes_while_the_user_speaks_is_replaced_at_once() {
        let c = call(true);
        let first = listening(&c, 0, 0.5);
        first.1.send(Output::UserTranscript { text: "Login hatası ".into(), done: false }).unwrap();
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::UserTranscript { text: "Login hatası ".into(), done: false });
        first.1.send(Output::Error("gone".into())).unwrap();
        // The app is told to forget the pieces: a sentence of no words, finished.
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::UserTranscript { text: String::new(), done: true });
        // Another connection is opened without waiting for a new word, and gets what was said meanwhile.
        let second = wait_for("the second connection", || c.ears.lock().get(1).cloned());
        let mut got: Vec<f32> = Vec::new();
        wait_for("the kept words at the second", || {
            got.extend(sounds(&second.0));
            got.contains(&0.5).then_some(())
        });
        // Words that were written down are not given a second time: a "gönder" twice would send twice.
        speak(&c, 0.7, Duration::from_millis(30));
        wait_for("the words at the second", || sounds(&second.0).contains(&0.7).then_some(()));
        hush(&c, LEAD_IN * 2 + ENDS);
        second.1.send(Output::UserTranscript { text: "gönder".into(), done: true }).unwrap();
        wait_for("the sentence", || c.rx.try_recv().ok());
        std::thread::sleep(Duration::from_millis(5));
        second.1.send(Output::Error("gone".into())).unwrap();
        // One that goes between two sentences takes nothing back, and nothing is opened until somebody speaks.
        assert!(c.rx.recv_timeout(Duration::from_millis(60)).is_err());
        hush(&c, Duration::from_millis(40));
        assert_eq!(c.ears.lock().len(), 2);
        let third = listening(&c, 2, 0.8);
        speak(&c, 0.8, LEAD_IN * 2);
        let mut got: Vec<f32> = Vec::new();
        wait_for("the new words at the third", || {
            got.extend(sounds(&third.0));
            got.contains(&0.8).then_some(())
        });
        assert!(!got.contains(&0.7), "the third heard words the second had written down: {got:?}");
    }

    /// What a connection was given since this was last asked: how loud
    /// each piece was, and how many milliseconds of sound it is.
    fn pieces(rx: &Receiver<Input>) -> Vec<(f32, u64)> {
        rx.try_iter()
            .filter_map(|i| if let Input::Audio(s, rate) = i { Some((s.first().copied().unwrap_or(0.0), s.len() as u64 * 1000 / u64::from(rate))) } else { None })
            .collect()
    }

    /// A connection that opens at `now` for the sound from `from` on, on a
    /// router that no thread runs. What it is given.
    fn open_for(r: &mut Router, from: Instant, now: Instant) -> Receiver<Input> {
        let (tx, far_in) = unbounded();
        let (_far_out, rx) = unbounded::<Output>();
        let (line, opened) = bounded(1);
        line.send(Ok((tx, rx))).unwrap();
        r.opening = Some((opened.clone(), from));
        r.opened_at(now, opened.recv().ok());
        far_in
    }

    #[test]
    fn the_sound_comes_at_the_pace_it_was_said_with_a_short_silence_first() {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        // The microphone gives a piece every ten milliseconds: silence, and then a word.
        for n in 0..8 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        let word = t0 + ms(80);
        r.sound_at(word, vec![0.2; 160], 16000);
        r.sound_at(word + ms(10), vec![0.3; 160], 16000);
        // A connection is open 20 ms after the word began. It is for the sound from a moment before
        // the word, so it has that sound 70 ms late.
        let opened = word + ms(20);
        let heard = open_for(&mut r, word - LEAD_IN, opened);
        // Not all at once: only the piece that is due.
        let mut got = pieces(&heard);
        assert!(got.len() <= 1, "more than the first piece came at once: {got:?}");
        // Then each piece as long after the microphone gave it as the first was: the silence first.
        r.give(opened + ms(45));
        got.extend(pieces(&heard));
        assert_eq!(got, [(0.0, 10); 5], "the word came before its time, or the silence did not come");
        r.give(opened + ms(50));
        assert_eq!(pieces(&heard), [(0.2, 10)]);
        r.give(opened + ms(55));
        assert!(pieces(&heard).is_empty(), "a piece came twice, or before its time");
        r.give(opened + ms(60));
        assert_eq!(pieces(&heard), [(0.3, 10)]);
        // What follows comes the same way, silence too.
        r.sound_at(word + ms(20), vec![0.0; 160], 16000);
        r.give(opened + ms(65));
        assert!(pieces(&heard).is_empty());
        r.give(opened + ms(70));
        assert_eq!(pieces(&heard), [(0.0, 10)]);
    }

    #[test]
    fn words_are_on_their_way_from_the_first_sound_of_a_voice() {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        r.sound_at(t0, vec![0.0; 160], 16000);
        assert!(!r.words_owed(t0 + ms(1)), "silence counted as words");
        // The first piece of a voice: too short to open a connection for, and a review card that
        // counts down must already wait for what it may become.
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        assert!(r.begun(t0 + ms(11)).is_none(), "one piece counted as somebody who speaks");
        assert!(r.words_owed(t0 + ms(11)));
        // It was a key that was struck: nothing follows, and nothing is owed.
        assert!(!r.words_owed(t0 + ms(10) + ONSET_IN));
    }

    #[test]
    fn a_word_said_while_the_sentence_before_it_was_written_is_still_owed() {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        // A connection that has the sound 100 ms late.
        r.sound_at(t0 - ms(10), vec![0.0; 160], 16000);
        r.sound_at(t0, vec![0.2; 160], 16000);
        let _heard = open_for(&mut r, t0 - ms(50), t0 + ms(50));
        let lag = r.ear.as_ref().unwrap().lag;
        assert_eq!(lag, ms(100));
        // The user says a word, and 30 ms later the sentence before it is written down. The word
        // was said first, but the connection does not have it yet: it is in no sentence.
        let word = t0 + ms(400);
        r.sound_at(word, vec![0.2; 160], 16000);
        let wrote = word + ms(30);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        assert!(r.unwritten(Some(wrote), lag, wrote + ms(1)), "a word on its way did not count");
        assert!(r.words_owed(wrote + ms(1)));
        // So the connection is not closed under it, however quiet it is now.
        r.ear.as_mut().unwrap().heard = 1;
        r.ear.as_mut().unwrap().turn_over = Some(wrote);
        for n in 1..8 {
            r.sound_at(word + ms(10 * n), vec![0.0; 160], 16000);
        }
        r.tend(wrote + SETTLE + QUIET_FOR);
        assert!(r.ear.is_some(), "the connection was closed with a word on its way");
        // A sentence written long enough after its last sound has that sound in it.
        let wrote = word + lag + ENDS + ms(1);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        assert!(!r.unwritten(Some(wrote), lag, wrote + ms(1)));
    }

    /// A router on which a connection listens that has the sound 100 ms
    /// late. The user began to speak at the moment that is returned.
    fn heard_late() -> (Router, Instant) {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        r.sound_at(t0 - ms(10), vec![0.0; 160], 16000);
        r.sound_at(t0, vec![0.2; 160], 16000);
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        // Somebody speaks: a connection is asked for, and the sentence has its beginning.
        r.tend(t0 + ms(10));
        assert!(r.opening.is_some());
        let _heard = open_for(&mut r, t0 - ms(50), t0 + ms(50));
        assert_eq!(r.ear.as_ref().unwrap().lag, ms(100));
        (r, t0)
    }

    #[test]
    fn a_sentence_begins_at_the_first_sound_of_its_voice() {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        // A key is struck, and a second later the user speaks.
        r.sound_at(t0 - ms(10), vec![0.0; 160], 16000);
        r.sound_at(t0, vec![0.5; 160], 16000);
        for n in 1..100 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        r.tend(t0 + ms(990));
        assert!(r.opening.is_none(), "a key opened a connection");
        assert_eq!(r.said_from, None, "a key began a sentence");
        assert_eq!(r.owed(t0 + ms(990)), Owed::Nothing);
        let word = t0 + ms(1000);
        r.sound_at(word, vec![0.2; 160], 16000);
        // One piece is too short to tell a word from a key. It is owed from its first sound.
        assert_eq!(r.owed(word + ms(1)), Owed::Since(Some(word)));
        r.sound_at(word + ms(10), vec![0.2; 160], 16000);
        r.sound_at(word + ms(20), vec![0.2; 160], 16000);
        r.tend(word + ms(20));
        assert!(r.opening.is_some());
        // The sentence began with the voice, not with the key and not when the connection was asked for.
        assert_eq!(r.said_from, Some(word));
        assert_eq!(r.owed(word + ms(21)), Owed::Since(Some(word)));
    }

    /// The beginning of a sentence was kept in one place, for the last
    /// sentence only, and it counted from when the one before was written.
    /// The user said "gönder" while the sentence before it was being
    /// written: it then looked as if it was said after what came between.
    #[test]
    fn the_next_sentence_begins_where_the_one_before_it_cannot_reach() {
        let ms = Duration::from_millis;
        let (mut r, t0) = heard_late();
        // The user goes on: a second sentence begins while the first is being written.
        for n in 2..40 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        let second = t0 + ms(400);
        r.sound_at(second, vec![0.2; 160], 16000);
        r.sound_at(second + ms(10), vec![0.2; 160], 16000);
        // The first is written 30 ms later. It has the sound 100 ms late and ends after a
        // silence, so it cannot hold the second.
        assert_eq!(r.sentence_written(second + ms(30)), Some(t0));
        assert_eq!(r.said_from, Some(second), "the second sentence did not begin where it was said");
        // The second is written. Nothing was said after it: the next begins with the next voice.
        assert_eq!(r.sentence_written(second + ms(10) + ms(100) + ENDS + ms(50)), Some(second));
        assert_eq!(r.said_from, None);
        let third = second + ms(600);
        r.sound_at(third, vec![0.2; 160], 16000);
        assert_eq!(r.said_from, Some(third));
        assert_eq!(r.owed(third + ms(1)), Owed::Since(Some(third)));
        assert_eq!(r.sentence_written(third + ms(100) + ENDS + ms(50)), Some(third));
    }

    /// The pauses were looked for in the sound that is kept, which is a
    /// few seconds. A sentence longer than that, or a connection far
    /// behind, left the beginning of the next to a guess.
    #[test]
    fn a_beginning_does_not_need_the_sound_of_it_to_be_kept() {
        let ms = Duration::from_millis;
        let (mut r, t0) = heard_late();
        // The connection is so far behind that the sound it still owes is older than what is kept.
        r.ear.as_mut().unwrap().lag = KEPT;
        assert_eq!(r.sentence_written(t0 + KEPT + ms(100)), Some(t0));
        let word = t0 + KEPT + ms(200);
        r.sound_at(word, vec![0.2; 160], 16000);
        assert_eq!(r.said_from, Some(word));
        assert_eq!(r.sentence_written(word + KEPT + ENDS + ms(50)), Some(word));
        // A voice that goes on past what the written sentence can hold: the rest of it began
        // at that moment at the earliest, and no later time is told.
        let (mut r, t0) = heard_late();
        r.ear.as_mut().unwrap().lag = KEPT;
        let mut at = t0 + ms(10);
        while at < t0 + KEPT + ms(500) {
            at += ms(10);
            r.sound_at(at, vec![0.2; 160], 16000);
        }
        let wrote = t0 + KEPT + ms(400);
        assert_eq!(r.sentence_written(wrote), Some(t0));
        assert_eq!(r.said_from, Some(wrote - KEPT - ENDS));
        // Where the sound is kept, the rest begins with its first sound after that moment.
        let (mut r, t0) = heard_late();
        let mut at = t0 + ms(10);
        while at < t0 + ms(500) {
            at += ms(10);
            r.sound_at(at, vec![0.2; 160], 16000);
        }
        assert_eq!(r.sentence_written(t0 + ms(400)), Some(t0));
        assert_eq!(r.said_from, Some(t0 + ms(290)));
    }

    /// A voice was given up when no words came for it, and what was said
    /// next on the same connection was a beginning of its own. Words that
    /// came late for the first voice then got the beginning of the second.
    #[test]
    fn words_that_come_late_for_a_voice_do_not_get_the_beginning_of_the_next() {
        let ms = Duration::from_millis;
        let (mut r, t0) = heard_late();
        let lag = ms(100);
        // A sentence was written, so the connection stays open while somebody speaks.
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        r.sound_at(wrote - ms(1), vec![0.0; 160], 16000);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        // A voice, and no words for it in the time that words take.
        let first = wrote + ms(50);
        r.sound_at(first, vec![0.2; 160], 16000);
        r.sound_at(first + ms(10), vec![0.2; 160], 16000);
        assert_eq!(r.voices.len(), 1);
        let over = first + ms(10) + NO_WORDS + lag;
        r.tend(over);
        assert_eq!(r.unheard, Some((Some(first), first + ms(10))));
        // The user speaks again just then, before the connection is closed.
        assert!(r.ear.is_some());
        r.sound_at(over + ms(5), vec![0.2; 160], 16000);
        assert_eq!(r.said_from, None, "the next voice got a beginning while words for the last may still come");
        // Words come, long enough after the second voice to hold it. They may be the first
        // voice's, come late: they have no beginning that is known, and the second voice is
        // not taken for written.
        let mut at = over + ms(5);
        while at < over + ms(200) {
            at += ms(10);
            r.sound_at(at, vec![0.0; 160], 16000);
        }
        let wrote = over + ms(5) + lag + ENDS + ms(40);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        assert_eq!(r.sentence_written(wrote), None);
        assert_eq!(r.owed(wrote + ms(1)), Owed::Since(None), "a voice counted as written by words that may be another's");
        // The next sentence is then that voice's, and nothing is in doubt after it.
        r.ear.as_mut().unwrap().wrote_at = Some(wrote + ms(60));
        assert_eq!(r.sentence_written(wrote + ms(60)), None);
        assert_eq!(r.owed(wrote + ms(61)), Owed::Unheard { began: Some(first), last: first + ms(10) });
        assert!(!r.said_unknown);

        // Two voices were given up, with a pause between them. Words may come late for each:
        // a third voice is not taken for written by either.
        let (mut r, t0) = heard_late();
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        r.sound_at(wrote - ms(1), vec![0.0; 160], 16000);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        let first = wrote + ms(50);
        r.sound_at(first, vec![0.2; 160], 16000);
        r.sound_at(first + ms(10), vec![0.2; 160], 16000);
        let second = first + ms(100);
        r.sound_at(second, vec![0.2; 160], 16000);
        assert_eq!(r.voices.len(), 2);
        let over = second + NO_WORDS + lag;
        r.tend(over);
        assert_eq!(r.given_up, 2);
        assert!(r.ear.is_some());
        r.sound_at(over + ms(5), vec![0.2; 160], 16000);
        let mut at = over + ms(5);
        while at < over + ms(300) {
            at += ms(10);
            r.sound_at(at, vec![0.0; 160], 16000);
        }
        let mut wrote = over + ms(5) + lag + ENDS + ms(40);
        for _ in 0..2 {
            r.ear.as_mut().unwrap().wrote_at = Some(wrote);
            assert_eq!(r.sentence_written(wrote), None);
            assert_eq!(r.owed(wrote + ms(1)), Owed::Since(None), "the third voice counted as written by words that came late");
            wrote += ms(30);
        }
        // Its own sentence settles it.
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        assert_eq!(r.sentence_written(wrote), None);
        assert!(r.voices.is_empty());
        assert!(!r.said_unknown);

        // Two voices were given up. The words of the first come late, and only then does the
        // user speak again. The words of the second may still come: they must not get the
        // beginning of that new voice.
        let (mut r, t0) = heard_late();
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        r.sound_at(wrote - ms(1), vec![0.0; 160], 16000);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        let first = wrote + ms(50);
        r.sound_at(first, vec![0.2; 160], 16000);
        r.sound_at(first + ms(10), vec![0.2; 160], 16000);
        let second = first + ms(100);
        r.sound_at(second, vec![0.2; 160], 16000);
        let over = second + NO_WORDS + lag;
        r.tend(over);
        assert_eq!(r.given_up, 2);
        assert!(r.ear.is_some());
        r.ear.as_mut().unwrap().wrote_at = Some(over + ms(5));
        assert_eq!(r.sentence_written(over + ms(5)), None);
        let third = over + ms(20);
        r.sound_at(third, vec![0.2; 160], 16000);
        assert_eq!(r.said_from, None, "a voice got a beginning while words for a voice before it may still come");
        r.ear.as_mut().unwrap().wrote_at = Some(third + ms(15));
        assert_eq!(r.sentence_written(third + ms(15)), None);
    }

    /// A sentence can take long to be written. A word said in that time,
    /// after a pause that may have ended the sentence, got a beginning
    /// that was too late: the first sound after what the sentence could
    /// hold at the latest. A "yes" said before a review card then counted
    /// as said after it.
    #[test]
    fn a_voice_that_may_belong_to_either_sentence_leaves_the_next_beginning_unknown() {
        let ms = Duration::from_millis;
        let (mut r, t0) = heard_late();
        // A pause that is long enough to end the sentence, and the user goes on.
        for n in 2..20 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        let second = t0 + ms(200);
        r.sound_at(second, vec![0.2; 160], 16000);
        r.sound_at(second + ms(10), vec![0.2; 160], 16000);
        for n in 22..45 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        // The sentence is written late: by then it could hold the second voice too.
        let wrote = t0 + ms(450);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        assert_eq!(r.said_from, None);
        assert!(r.said_unknown, "a beginning that may be too late was taken for known");
        // That voice may be a sentence of its own that is still on its way: it is owed, and
        // its connection is not closed under it.
        assert_eq!(r.owed(wrote + ms(1)), Owed::Since(None), "a voice in doubt counted as written");
        r.ear.as_mut().unwrap().turn_over = Some(wrote);
        r.tend(wrote + SETTLE + QUIET_FOR);
        assert!(r.ear.is_some(), "the connection was closed with a voice in doubt");
        // What is written next has no beginning that is known.
        assert_eq!(r.sentence_written(t0 + ms(700)), None);
        // And that settles it: the sentence began with the voice in doubt at the earliest,
        // so the pause before that voice puts nothing else in doubt.
        assert!(!r.said_unknown);
        assert_eq!(r.doubt, None);

        // If no sentence comes for the voice in doubt, it is told as unheard.
        let (mut r, t0) = heard_late();
        for n in 2..20 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        let second = t0 + ms(200);
        r.sound_at(second, vec![0.2; 160], 16000);
        r.sound_at(second + ms(10), vec![0.2; 160], 16000);
        let wrote = t0 + ms(450);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        let over = second + ms(10) + NO_WORDS + ms(100) + ms(10);
        r.sound_at(over - ms(5), vec![0.0; 160], 16000);
        r.tend(over);
        assert_eq!(r.owed(over), Owed::Unheard { began: None, last: second + ms(10) });
        // A pause too short to end a sentence is part of it: nothing is in doubt.
        let (mut r, t0) = heard_late();
        r.sound_at(t0 + ms(20), vec![0.0; 160], 16000);
        r.sound_at(t0 + ms(30), vec![0.2; 160], 16000);
        for n in 4..30 {
            r.sound_at(t0 + ms(10 * n), vec![0.0; 160], 16000);
        }
        assert_eq!(r.sentence_written(t0 + ms(300)), Some(t0));
        assert!(!r.said_unknown);
        let next = t0 + ms(310);
        r.sound_at(next, vec![0.2; 160], 16000);
        assert_eq!(r.said_from, Some(next));
    }

    /// The card took "no words came in a good while" for "nothing was
    /// said". A voice that a connection had and that was not written down
    /// may have been a "hayır".
    #[test]
    fn a_voice_that_brought_no_words_is_not_taken_for_silence() {
        let ms = Duration::from_millis;
        let (mut r, t0) = heard_late();
        let lag = ms(100);
        let last = t0 + ms(10);
        let mut at = last;
        let mut hush = |r: &mut Router, until: Instant| {
            while at < until {
                at += ms(10);
                r.sound_at(at, vec![0.0; 160], 16000);
            }
        };
        // While words may still come, they are owed.
        hush(&mut r, t0 + ms(200));
        r.tend(t0 + ms(200));
        assert_eq!(r.owed(t0 + ms(200)), Owed::Since(Some(t0)));
        // None came in the time they take: the connection is closed, and the voice is told.
        let over = last + NO_WORDS + lag + ms(10);
        hush(&mut r, over);
        r.tend(over);
        assert!(r.ear.is_none());
        assert_eq!(r.owed(over), Owed::Unheard { began: Some(t0), last });
        // It stays told while nothing else is owed, and words that are owed come first.
        hush(&mut r, over + ms(500));
        assert_eq!(r.owed(over + ms(500)), Owed::Unheard { began: Some(t0), last });

        // A voice that was written down is not told as unheard.
        let (mut r, t0) = heard_late();
        let mut at = t0 + ms(10);
        let mut hush = |r: &mut Router, until: Instant| {
            while at < until {
                at += ms(10);
                r.sound_at(at, vec![0.0; 160], 16000);
            }
        };
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        hush(&mut r, wrote);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        let over = t0 + NO_WORDS + lag + ms(50);
        hush(&mut r, over);
        r.tend(over);
        assert_eq!(r.owed(over), Owed::Nothing);
        // A voice for which the provider wrote a record with no word in it is unheard too.
        let (mut r, t0) = heard_late();
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        r.sound_at(wrote - ms(1), vec![0.0; 160], 16000);
        r.ear_said_at(wrote, Some(Output::UserTranscript { text: " . ".into(), done: true }));
        assert_eq!(r.unheard, Some((Some(t0), t0 + ms(10))));
        // Nor is a sound too short to be a word, in a connection that stays open.
        let (mut r, t0) = heard_late();
        let wrote = t0 + ms(10) + lag + ENDS + ms(30);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        r.ear.as_mut().unwrap().heard = 1;
        assert_eq!(r.sentence_written(wrote), Some(t0));
        let key = wrote + ms(20);
        r.sound_at(key, vec![0.2; 80], 16000);
        assert!(r.voiced_for < ONSET);
        let over = key + NO_WORDS + lag + ms(10);
        r.sound_at(over - ms(5), vec![0.0; 160], 16000);
        r.tend(over);
        assert_eq!(r.owed(over), Owed::Nothing);
    }

    /// A router that no thread runs and that keeps a connection open ahead,
    /// and the far ends of every connection it has opened.
    fn ahead() -> (Router, Arc<Mutex<Vec<Far>>>, Receiver<Output>) {
        let (_, input) = unbounded();
        let (out, from_call) = unbounded();
        let (main_tx, _) = unbounded();
        let (_, main_rx) = unbounded();
        let ears: Arc<Mutex<Vec<Far>>> = Arc::default();
        let made = ears.clone();
        let open: Open = Arc::new(move || {
            let (tx, far_in) = unbounded();
            let (far_out, rx) = unbounded();
            made.lock().push((far_in, far_out));
            Ok((tx, rx))
        });
        let mut r = Router::new(input, out, (main_tx, main_rx), open);
        r.levels.clear();
        r.ahead = true;
        (r, ears, from_call)
    }

    /// The connection that is on its way to be kept open is here at `now`.
    fn spare_at(r: &mut Router, now: Instant) {
        let m = r.sparing.as_ref().expect("no connection is on its way").recv_timeout(Duration::from_secs(1)).ok();
        r.spared(now, m);
        assert!(r.spare.is_some());
    }

    /// A connection opened at the first word had the sound a second late,
    /// and so every sentence was written a second later than in a call
    /// where the model hears the user.
    #[test]
    fn a_connection_kept_open_hears_a_voice_with_no_wait() {
        let ms = Duration::from_millis;
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        // Nobody speaks: one connection is opened, and gets nothing while it waits.
        r.tend(t0);
        spare_at(&mut r, t0);
        let far = ears.lock()[0].clone();
        let mut at = t0;
        for _ in 0..8 {
            at += ms(10);
            r.sound_at(at, vec![0.001; 160], 16000);
            r.tend(at);
        }
        assert_eq!(far.0.try_iter().count(), 0);
        // A key is struck: nothing listens for it, and nothing is owed for long.
        at += ms(10);
        r.sound_at(at, vec![0.3; 160], 16000);
        r.tend(at);
        assert!(r.ear.is_none() && r.voices.is_empty());
        for _ in 0..(ONSET_IN.as_millis() / 10 + 1) {
            at += ms(10);
            r.sound_at(at, vec![0.001; 160], 16000);
            r.tend(at);
        }
        assert_eq!(r.owed(at), Owed::Nothing);
        assert_eq!(far.0.try_iter().count(), 0, "the sound of the room went to the connection that waits");
        // Somebody speaks: that connection listens. It gets the sound from
        // a moment before the first word at once, and is not behind.
        let first = at + ms(10);
        r.sound_at(first, vec![0.2; 160], 16000);
        r.sound_at(first + ms(10), vec![0.2; 160], 16000);
        r.tend(first + ms(10));
        let ear = r.ear.as_ref().expect("the connection that was kept open does not listen");
        assert_eq!(ear.lag, Duration::ZERO);
        assert!(r.spare.is_none() && r.opening.is_none());
        assert_eq!(r.owed(first + ms(10)), Owed::Since(Some(first)));
        // The next one is on its way already, for what is said after this sentence.
        spare_at(&mut r, first + ms(10));
        let lead = (LEAD_IN.as_millis() / 10) as usize;
        assert_eq!(sounds(&far.0), [vec![0.001; lead], vec![0.2, 0.2]].concat(), "it did not get the first word with the moment before it");
        // What is said next reaches it at once, and once.
        r.sound_at(first + ms(20), vec![0.2; 160], 16000);
        assert_eq!(sounds(&far.0), vec![0.2]);
        // Its sentence is the app's, with the beginning of that voice.
        let wrote = first + ms(20) + ENDS + ms(5);
        r.sound_at(wrote - ms(1), vec![0.0; 160], 16000);
        let before = Instant::now();
        r.ear_said_at(wrote, Some(Output::UserTranscript { text: "iki numara, açık tutulan".into(), done: true }));
        assert_eq!(began_in(&mut r.told.began.lock(), "iki numara, açık tutulan"), Some(first));
        // It is kept as said by the user, with its beginning.
        assert!(crate::realtime::heard_since(before).contains(&"iki numara, açık tutulan".to_string()));
        // When it is closed, the next one is there for what is said after it.
        r.ear_said_at(wrote, Some(Output::TurnComplete));
        let mut over = wrote;
        while r.ear.is_some() {
            over += ms(10);
            r.sound_at(over, vec![0.0; 160], 16000);
            r.tend(over);
            assert!(over < wrote + Duration::from_secs(2), "the connection was not closed");
        }
        assert!(far.0.try_iter().any(|i| matches!(i, Input::Close)));
        assert!(r.spare.is_some() && r.sparing.is_none());
        assert_eq!(ears.lock().len(), 2);
        let next = ears.lock()[1].clone();
        assert_eq!(next.0.try_iter().count(), 0, "the one that waited heard the sentence of the one before it");
        // The user goes on a moment later: it listens, with no wait.
        let again = over + ms(10);
        r.sound_at(again, vec![0.2; 160], 16000);
        r.sound_at(again + ms(10), vec![0.2; 160], 16000);
        r.tend(again + ms(10));
        assert!(r.ear.as_ref().is_some_and(|ear| ear.lag.is_zero()) && r.opening.is_none());
        assert_eq!(r.owed(again + ms(10)), Owed::Since(Some(again)));
        assert!(sounds(&next.0).ends_with(&[0.2, 0.2]));
    }

    /// The connection that is kept open heard the room all the time, and
    /// its first sentence took what was said low or far off before the
    /// user spoke. That sentence then counted as begun at the user's first
    /// word: a "gönder" from a television before a review card came up
    /// could approve the card. Now that connection has heard nothing before
    /// the moment that leads up to the first word.
    #[test]
    fn a_connection_kept_open_hears_nothing_that_was_said_before_the_voice() {
        let ms = Duration::from_millis;
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        let far = ears.lock()[0].clone();
        let mut at = t0;
        // The room is still, and then somebody far off talks: too low to count as a voice.
        for _ in 0..40 {
            at += ms(10);
            r.sound_at(at, vec![0.0005; 160], 16000);
            r.tend(at);
        }
        for _ in 0..20 {
            at += ms(10);
            r.sound_at(at, vec![0.0012; 160], 16000);
            r.tend(at);
        }
        assert!(r.ear.is_none(), "a sound that is not clearly louder than the room counted as a voice");
        // It is still again for longer than the moment that leads up to a word, and the user speaks.
        for _ in 0..(LEAD_IN.as_millis() / 10 + 3) {
            at += ms(10);
            r.sound_at(at, vec![0.0005; 160], 16000);
            r.tend(at);
        }
        let first = at + ms(10);
        r.sound_at(first, vec![0.2; 160], 16000);
        r.sound_at(first + ms(10), vec![0.2; 160], 16000);
        r.tend(first + ms(10));
        assert!(r.ear.is_some());
        let got = sounds(&far.0);
        assert!(got.contains(&0.2));
        assert!(!got.contains(&0.0012), "the connection that was kept open heard what was said before the voice");
        // So the sentence it writes is the user's alone, and began at their first word.
        let wrote = first + ms(10) + ENDS + ms(5);
        r.sound_at(wrote - ms(1), vec![0.0005; 160], 16000);
        r.ear_said_at(wrote, Some(Output::UserTranscript { text: "bekle".into(), done: true }));
        assert_eq!(began_in(&mut r.told.began.lock(), "bekle"), Some(first));
    }

    /// A connection that has only just been opened to be kept is used all
    /// the same, and one that is still on its way is for the voice that
    /// begins meanwhile.
    #[test]
    fn a_connection_kept_open_is_used_as_soon_as_it_is_there() {
        let ms = Duration::from_millis;
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        // Somebody begins to speak right after it is open.
        r.sound_at(t0, vec![0.0; 160], 16000);
        r.tend(t0);
        spare_at(&mut r, t0);
        let far = ears.lock()[0].clone();
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        r.sound_at(t0 + ms(20), vec![0.2; 160], 16000);
        r.tend(t0 + ms(20));
        assert!(r.ear.as_ref().is_some_and(|ear| ear.lag.is_zero()) && r.spare.is_none() && r.opening.is_none());
        assert_eq!(sounds(&far.0), vec![0.0, 0.2, 0.2]);
        // A voice that begins while the connection is on its way: that one is for it.
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.sound_at(t0, vec![0.0; 160], 16000);
        r.tend(t0);
        assert!(r.sparing.is_some());
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        r.sound_at(t0 + ms(20), vec![0.2; 160], 16000);
        r.tend(t0 + ms(20));
        assert!(r.sparing.is_none());
        let (opened, from) = r.opening.clone().expect("the connection on its way is not for the voice");
        r.opened_at(t0 + ms(40), opened.recv_timeout(Duration::from_secs(1)).ok());
        assert!(r.ear.is_some());
        assert_eq!(ears.lock().len(), 1, "a second connection was opened");
        // It has the sound from before the first word.
        assert!(from <= t0 + ms(10));
    }

    /// The connection that is kept open is looked after: it is opened again
    /// when it is gone, and replaced before the provider closes it for
    /// having been given nothing. It has heard nobody, so what it writes
    /// down is not the user's.
    #[test]
    fn a_connection_kept_open_is_looked_after() {
        let ms = Duration::from_millis;
        let (mut r, ears, from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        let far = ears.lock()[0].clone();
        // It writes something down all the same: nobody said that, and it stays open.
        far.1.send(Output::UserTranscript { text: "haberler ".into(), done: false }).unwrap();
        far.1.send(Output::UserTranscript { text: "haberler başlıyor".into(), done: true }).unwrap();
        for _ in 0..2 {
            let said = r.spare.as_ref().unwrap().rx.recv_timeout(Duration::from_secs(1)).ok();
            r.spare_said(t0 + ms(10), said);
        }
        assert!(r.ear.is_none() && r.spare.is_some());
        assert!(from_call.try_recv().is_err());
        assert_eq!(r.owed(t0 + ms(10)), Owed::Nothing);
        // One that has waited for long is replaced. It stays until the new one is here.
        r.spare_said(t0 + SPARE_FOR - ms(100), Some(Output::Alive(t0 + SPARE_FOR - ms(150))));
        r.tend(t0 + SPARE_FOR);
        assert!(r.sparing.is_none());
        let later = t0 + SPARE_FOR + ms(10);
        r.tend(later);
        assert!(r.spare.is_some() && r.sparing.is_some());
        assert_eq!(far.0.try_iter().count(), 0);
        spare_at(&mut r, later + ms(5));
        assert!(far.0.try_iter().any(|i| matches!(i, Input::Close)));
        assert_eq!(ears.lock().len(), 2);
        r.tend(later + ms(10));
        assert!(r.sparing.is_none(), "a third connection was opened");
        // One that gives no sign of life is gone, though nothing says so:
        // it is closed, and the next one is opened at once.
        let far = ears.lock()[1].clone();
        r.tend(later + ALIVE_WITHIN);
        assert!(r.spare.is_some());
        r.tend(later + ALIVE_WITHIN + ms(10));
        assert!(r.spare.is_none() && r.sparing.is_some());
        assert!(far.0.try_iter().any(|i| matches!(i, Input::Close)));
        // One that is gone is opened again after a moment, not at once.
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        r.spare_said(t0 + ms(1), Some(Output::Closed));
        assert!(r.spare.is_none());
        r.tend(t0 + ms(2));
        assert!(r.sparing.is_none());
        r.tend(t0 + ms(2) + SPARE_RETRY);
        spare_at(&mut r, t0 + ms(2) + SPARE_RETRY);
        assert_eq!(ears.lock().len(), 2);
        // One that does not open is tried again after a moment, and then
        // after longer and longer: the provider may have refused it because
        // there were too many.
        let (mut r, _ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.spared(t0, Some(Err(anyhow::anyhow!("too many"))));
        assert_eq!(r.spare_try, t0 + SPARE_RETRY);
        r.spared(t0, Some(Err(anyhow::anyhow!("too many"))));
        assert_eq!(r.spare_try, t0 + SPARE_RETRY * 2);
        for _ in 0..10 {
            r.spared(t0, None);
        }
        assert_eq!(r.spare_try, t0 + SPARE_RETRY * 16);
        assert!(r.spare.is_none() && !r.deaf, "a connection that could not be kept open ended the call");
        // And one that opens ends that.
        r.tend(t0 + SPARE_RETRY * 16);
        spare_at(&mut r, t0 + SPARE_RETRY * 16);
        assert_eq!(r.spare_fails, 0);
    }

    /// A review card that counts down approves when nothing was said. A
    /// "hayır" that was said low is not clearly louder than the room, so it
    /// reached no connection, and the card took that for nothing said.
    #[test]
    fn a_no_that_is_said_low_is_heard_while_a_review_card_is_up() {
        let ms = Duration::from_millis;
        let (mut r, ears, from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        let mut at = t0;
        let room = |r: &mut Router, at: &mut Instant, level: f32, pieces: u32| {
            for _ in 0..pieces {
                *at += ms(10);
                r.sound_at(*at, vec![level; 160], 16000);
                r.tend(*at);
            }
        };
        // The room is still, and no card is up: nothing hears it.
        room(&mut r, &mut at, 0.0005, 10);
        assert!(r.card_ear.is_none());
        // A card comes up: the connection that was kept open hears the
        // room for it, from a moment before the card on, and the next one
        // is opened for what is said.
        let card = at;
        *r.told.card.lock() = Some(card);
        room(&mut r, &mut at, 0.0005, 3);
        assert!(r.card_ear.is_some() && r.spare.is_none() && r.sparing.is_some());
        spare_at(&mut r, at);
        let far = ears.lock()[0].clone();
        assert_eq!(sounds(&far.0).len(), (LEAD_IN.as_millis() / 10) as usize + 1 + 3);
        assert_eq!(r.owed(at), Owed::Nothing);
        // Somebody says something low: too low to count as a voice.
        room(&mut r, &mut at, 0.0015, 4);
        assert!(r.ear.is_none() && r.opening.is_none(), "a low sound counted as a voice");
        assert_eq!(sounds(&far.0), vec![0.0015; 4], "the connection for the card did not hear the low sound");
        // It may be a word on its way: the card is told, for a moment.
        assert_eq!(r.owed(at), Owed::Low);
        let low = at;
        room(&mut r, &mut at, 0.0005, (LOW_TAIL.as_millis() / 10) as u32 + 1);
        // That it wrote nothing in that time does not show that nothing
        // was said: it has to show that it was there. The card waits for
        // that, and does not go on without it.
        assert_eq!(r.owed(at), Owed::Since(None));
        // An answer that comes now to a ping from before the sound shows
        // nothing: the connection may have gone since.
        r.card_ear_said_at(at, Some(Output::Alive(low - ms(1))));
        assert_eq!(r.owed(at), Owed::Since(None));
        r.card_ear_said_at(at, Some(Output::Alive(low + LOW_TAIL - ms(1))));
        assert_eq!(r.owed(at), Owed::Since(None));
        r.card_ear_said_at(at, Some(Output::Alive(low + LOW_TAIL)));
        assert_eq!(r.owed(at), Owed::Nothing);
        // The connection writes pieces: words are on their way, for as
        // long as they take, and the card does not go on over them.
        r.card_ear_said_at(at, Some(Output::UserTranscript { text: "ha".into(), done: false }));
        assert_eq!(r.owed(at), Owed::Since(None));
        assert!(from_call.try_recv().is_err(), "a piece of what the room said went to the app");
        // What it writes that is no refusal is the room's: not the app's,
        // and not kept as said by the user.
        let before = Instant::now();
        r.card_ear_said_at(at, Some(Output::UserTranscript { text: "Evet, haberler başlıyor.".into(), done: true }));
        assert_eq!(r.owed(at), Owed::Nothing);
        assert!(from_call.try_recv().is_err());
        assert!(!crate::realtime::heard_since(before).contains(&"Evet, haberler başlıyor.".to_string()), "what the room said was kept as said by the user");
        // A refusal is, with no beginning: it can refuse a card and cannot approve one.
        r.card_ear_said_at(at, Some(Output::UserTranscript { text: "Hayır.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Hayır.".into(), done: true }));
        assert_eq!(began_in(&mut r.told.began.lock(), "Hayır."), None);
        assert!(crate::realtime::heard_since(before).contains(&"Hayır.".to_string()));
        assert!(!crate::realtime::said_since(before).contains(&"Hayır.".to_string()));
        // A voice that counts as one has a connection of its own, with the
        // sound from that voice on. A refusal that was said low before it
        // is not in there: it is taken from the card's connection all the same.
        at += SAME_WORDS;
        r.card_ear_said_at(at, Some(Output::Alive(at)));
        r.spare_said(at, Some(Output::Alive(at)));
        room(&mut r, &mut at, 0.2, 3);
        assert!(r.ear.is_some());
        // (What is kept as said is kept for the whole program, so for
        // every test that runs beside this one: each sentence here is
        // looked for as it was written.)
        let heard = |text: &str| crate::realtime::heard_since(before).contains(&text.to_string());
        r.card_ear_said_at(at, Some(Output::UserTranscript { text: "Dur.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Dur.".into(), done: true }));
        assert!(heard("Dur."));
        // Where the voice's connection writes the same refusal a moment
        // later, the app has it: it gets the end of the pieces it had,
        // and no second "dur". It is kept as said all the same, for
        // whatever card is up by then.
        r.ear_said_at(at + ms(300), Some(Output::UserTranscript { text: "dur".into(), done: false }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "dur".into(), done: false }));
        r.ear_said_at(at + ms(400), Some(Output::UserTranscript { text: "dur!".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: String::new(), done: true }));
        assert!(heard("dur!"), "a refusal that two connections wrote was kept once only");
        // And the other way round.
        r.ear_said_at(at + ms(500), Some(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        r.card_ear_said_at(at + ms(600), Some(Output::UserTranscript { text: "Hayır gönderme".into(), done: true }));
        assert!(from_call.try_recv().is_err(), "the same refusal came twice");
        assert!(heard("Hayır gönderme"), "a refusal that two connections wrote was kept once only");
        // The same words long after are said again.
        let long_after = at + ms(700) + SAME_WORDS;
        r.card_ear_said_at(long_after, Some(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        // And the same words to the next card are a new refusal, however soon they come.
        *r.told.card.lock() = Some(long_after + ms(10));
        r.ear_said_at(long_after + ms(20), Some(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Hayır, gönderme.".into(), done: true }));
        // So is one that began to be said after the other was written.
        r.card_ear_said_at(long_after + ms(30), Some(Output::UserTranscript { text: "Dur.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Dur.".into(), done: true }));
        r.said_from = Some(long_after + ms(40));
        r.said_unknown = false;
        r.ear_said_at(long_after + ms(90), Some(Output::UserTranscript { text: "Dur.".into(), done: true }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Dur.".into(), done: true }));
        // The card goes. What its connection had just written is still read, and then it is closed.
        let (mut r, ears, from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        *r.told.card.lock() = Some(t0);
        r.tend(t0 + ms(1));
        let far = ears.lock()[0].clone();
        *r.told.card.lock() = None;
        r.tend(t0 + ms(2));
        assert!(r.card_ear.is_some());
        far.1.send(Output::UserTranscript { text: "Dur.".into(), done: true }).unwrap();
        r.tend(t0 + ms(2) + SETTLE);
        assert!(r.card_ear.is_none());
        assert!(far.0.try_iter().any(|i| matches!(i, Input::Close)));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "Dur.".into(), done: true }));
        // With no card up, a low sound is nobody's.
        r.sound_at(t0 + ms(300), vec![0.0015; 160], 16000);
        assert_eq!(r.owed(t0 + ms(300)), Owed::Nothing);
    }

    /// The connection that hears the room for a card may not be there: none
    /// could be opened, or it went. A low sound was then taken for nothing
    /// said, and the card approved.
    #[test]
    fn a_low_sound_that_no_connection_had_is_a_voice_that_was_not_heard() {
        let ms = Duration::from_millis;
        let (mut r, ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.sound_at(t0, vec![0.0005; 160], 16000);
        r.tend(t0);
        // A card comes up while the connection that is to be kept open is still on its way.
        *r.told.card.lock() = Some(t0);
        r.sound_at(t0 + ms(10), vec![0.0015; 160], 16000);
        r.tend(t0 + ms(10));
        assert!(r.card_ear.is_none());
        assert!(matches!(r.owed(t0 + ms(10)), Owed::Unheard { began: None, last } if last >= t0), "{:?}", r.owed(t0 + ms(10)));
        // It comes, and that sound is still kept: it is heard after all.
        spare_at(&mut r, t0 + ms(20));
        r.tend(t0 + ms(20));
        assert!(r.card_ear.is_some());
        assert!(sounds(&ears.lock()[0].0).contains(&0.0015));
        assert_eq!(r.owed(t0 + ms(20)), Owed::Low);
        // It goes while it writes a sentence: somebody spoke, and nothing has those words.
        r.card_ear_said_at(t0 + ms(25), Some(Output::UserTranscript { text: "ha".into(), done: false }));
        assert_eq!(r.owed(t0 + ms(25)), Owed::Since(None));
        r.card_ear_said_at(t0 + ms(25), Some(Output::Closed));
        assert!(r.card_ear.is_none());
        assert!(matches!(r.owed(t0 + ms(30)), Owed::Unheard { began: None, .. }));
        // The next one hears it again, as the sound is still kept.
        spare_at(&mut r, t0 + ms(40));
        r.tend(t0 + ms(40));
        assert!(r.card_ear.is_some());
        assert!(sounds(&ears.lock()[1].0).contains(&0.0015));
        // It got that sound a moment ago, all at once: it has to show that
        // it was there after it had the time to write, counted from then.
        r.card_ear_said_at(t0 + ms(40) + LOW_TAIL, Some(Output::Alive(t0 + ms(40) + LOW_TAIL - ms(1))));
        assert_eq!(r.owed(t0 + ms(40) + LOW_TAIL), Owed::Since(None));
        r.card_ear_said_at(t0 + ms(40) + LOW_TAIL, Some(Output::Alive(t0 + ms(40) + LOW_TAIL)));
        assert_eq!(r.owed(t0 + ms(40) + LOW_TAIL), Owed::Nothing);
        // The room goes on making low sounds, and the connection is
        // there: the card waits a little for that, and goes on then.
        let quiet = t0 + ms(40) + LOW_TAIL;
        r.sound_at(quiet + ms(10), vec![0.0015; 160], 16000);
        r.tend(quiet + ms(10));
        assert_eq!(r.owed(quiet + ms(20)), Owed::Low);
        // It gives no sign of life any more. It may be gone, and then that
        // sound reached nobody: the card waits, and does not go on.
        assert_eq!(r.owed(quiet + ms(10) + LOW_TAIL), Owed::Since(None));
        r.sound_at(quiet + FRESH, vec![0.0015; 160], 16000);
        assert_eq!(r.owed(quiet + FRESH), Owed::Low);
        assert_eq!(r.owed(quiet + FRESH + ms(1)), Owed::Since(None));
        // And then it counts as gone: a voice that was not heard.
        r.tend(quiet + ALIVE_WITHIN + ms(1));
        assert!(r.card_ear.is_none());
        assert!(ears.lock()[1].0.try_iter().any(|i| matches!(i, Input::Close)));
        assert!(matches!(r.owed(quiet + ALIVE_WITHIN + ms(1)), Owed::Unheard { began: None, .. }));
        // One that comes when that sound is not kept any more has not heard it: it stays unheard.
        let late = t0 + KEPT + ms(500);
        r.sound_at(late, vec![0.0005; 160], 16000);
        r.tend(late);
        spare_at(&mut r, late);
        r.tend(late);
        assert!(r.card_ear.is_some());
        assert!(matches!(r.owed(late), Owed::Unheard { began: None, .. }), "{:?}", r.owed(late));
        // When the card has gone, nothing of it is left.
        *r.told.card.lock() = None;
        r.tend(late + ms(10));
        assert_eq!(r.owed(late + ms(10)), Owed::Nothing);
    }

    /// A connection's thread opens a new session when the provider drops
    /// the old one. The new one has heard nothing. It was taken for the old
    /// one, and what the user had said to that one was never written down.
    #[test]
    fn a_session_that_the_provider_replaced_has_not_heard_what_was_said() {
        let ms = Duration::from_millis;
        let (mut r, ears, from_call) = ahead();
        let t0 = Instant::now();
        r.sound_at(t0, vec![0.0; 160], 16000);
        r.tend(t0);
        spare_at(&mut r, t0);
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        r.sound_at(t0 + ms(20), vec![0.2; 160], 16000);
        r.tend(t0 + ms(20));
        assert!(r.ear.is_some());
        let far = ears.lock()[0].clone();
        r.ear_said_at(t0 + ms(30), Some(Output::UserTranscript { text: "rap".into(), done: false }));
        r.ear_said_at(t0 + ms(40), Some(Output::Restarted));
        assert!(r.ear.is_none() && r.again, "the new session was taken for the one that heard the user");
        assert!(far.0.try_iter().any(|i| matches!(i, Input::Close)));
        // The pieces that the app has are over.
        assert_eq!(from_call.try_iter().last(), Some(Output::UserTranscript { text: String::new(), done: true }));
        // The next connection is for the same voice: it gets the sound from before the first word.
        r.tend(t0 + ms(40));
        let (_, from) = r.opening.as_ref().expect("no connection was opened for what was said");
        assert!(*from <= t0 + ms(10));
        // One that waits and is opened anew waits from then on.
        let (mut r, _ears, _from_call) = ahead();
        let t0 = Instant::now();
        r.tend(t0);
        spare_at(&mut r, t0);
        r.spare_said(t0 + SPARE_FOR, Some(Output::Restarted));
        r.tend(t0 + SPARE_FOR + ms(10));
        assert!(r.sparing.is_none(), "a connection that was just opened anew was replaced");
    }

    /// The app holds back what it has to tell the model while it has pieces
    /// of a sentence that is not ended. A connection that gave pieces and
    /// was closed with no sentence left the app waiting for the rest of the
    /// call.
    #[test]
    fn pieces_of_a_sentence_that_is_never_ended_get_an_end_with_no_words() {
        let ms = Duration::from_millis;
        let (mut r, _ears, from_call) = ahead();
        let t0 = Instant::now();
        r.sound_at(t0, vec![0.0; 160], 16000);
        r.tend(t0);
        spare_at(&mut r, t0);
        r.sound_at(t0 + ms(10), vec![0.2; 160], 16000);
        r.sound_at(t0 + ms(20), vec![0.2; 160], 16000);
        r.tend(t0 + ms(20));
        r.ear_said_at(t0 + ms(30), Some(Output::UserTranscript { text: "rap".into(), done: false }));
        assert_eq!(from_call.try_recv(), Ok(Output::UserTranscript { text: "rap".into(), done: false }));
        // Nothing more comes, and it is quiet: the connection is given up and closed.
        let mut at = t0 + ms(20);
        while r.ear.is_some() {
            at += ms(10);
            r.sound_at(at, vec![0.0; 160], 16000);
            r.tend(at);
            assert!(at < t0 + NO_WORDS * 4, "the connection was not closed");
        }
        assert_eq!(from_call.try_iter().last(), Some(Output::UserTranscript { text: String::new(), done: true }));
    }

    /// When the call's own connection went, what was owed was cleared and
    /// nothing else was told: a review card that was up took that for
    /// silence and approved.
    #[test]
    fn a_call_whose_own_connection_went_can_hear_nobody() {
        let router = |closes: bool| {
            let (app, input) = unbounded();
            let (out, from_call) = unbounded();
            let (main_tx, _to_main) = unbounded();
            let (main, main_rx) = unbounded();
            let mut r = Router::new(input, out, (main_tx, main_rx), Arc::new(|| anyhow::bail!("none")));
            let told = r.told.clone();
            if closes {
                // The provider ends the call.
                main.send(Output::Closed).unwrap();
            } else {
                // The app ends it. (The call's own connection is still
                // there: with both at once, which is seen first is chance.)
                app.send(Input::Close).unwrap();
            }
            r.run();
            drop(main);
            assert_eq!(from_call.try_iter().last(), Some(Output::Closed));
            let hears = *told.hears.lock();
            hears.0
        };
        assert!(router(true), "a call that was lost did not say that nothing hears the user");
        assert!(!router(false), "a call that the app ended counted as lost");
    }

    #[test]
    fn each_sentence_has_its_own_beginning_for_the_app() {
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let mut all: VecDeque<(String, Option<Instant>)> =
            [("bir".to_string(), Some(t0)), (" iki ".to_string(), None), ("bir".to_string(), Some(t0 + ms(900)))].into();
        // In the order they were written, whatever came between.
        assert_eq!(began_in(&mut all, "bir"), Some(t0));
        // A sentence that was not written here has no beginning, and takes none away.
        assert_eq!(began_in(&mut all, "yok"), None);
        assert_eq!(all.len(), 2);
        // One of which it is not known has none.
        assert_eq!(began_in(&mut all, "iki"), None);
        assert_eq!(began_in(&mut all, " bir"), Some(t0 + ms(900)));
        // Each is told once. And the app did not ask about a sentence before the one it asks about.
        assert_eq!(began_in(&mut all, "bir"), None);
        let mut all: VecDeque<(String, Option<Instant>)> = [("evet".to_string(), Some(t0)), ("gönder".to_string(), Some(t0 + ms(500)))].into();
        assert_eq!(began_in(&mut all, "gönder"), Some(t0 + ms(500)));
        assert!(all.is_empty());
    }

    #[test]
    fn where_the_microphone_gave_no_sound_before_the_first_word_silence_goes_in_its_place() {
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        // The microphone gave nothing for half a second, and then a voice: it was held back, or
        // had only just been turned on.
        r.sound_at(t0, vec![0.0; 160], 16000);
        let word = t0 + ms(500);
        r.sound_at(word, vec![0.2; 160], 16000);
        r.sound_at(word + ms(10), vec![0.3; 160], 16000);
        let opened = word + ms(20);
        let heard = open_for(&mut r, word - LEAD_IN, opened);
        assert!(pieces(&heard).is_empty(), "something came at once");
        // Silence stands in for the sound that did not come, at the pace of the time it stands for.
        r.give(opened + ms(30));
        assert_eq!(pieces(&heard), [(0.0, 30)]);
        // And the word comes when it is due, as if the microphone had given that silence.
        r.give(opened + ms(45));
        assert!(pieces(&heard).is_empty(), "the word came before its time");
        r.give(opened + ms(50));
        assert_eq!(pieces(&heard), [(0.2, 10)]);
        r.give(opened + ms(60));
        assert_eq!(pieces(&heard), [(0.3, 10)]);
        // Once the words have begun, nothing is put between them: where the microphone gives
        // nothing for a moment in the middle of a sentence, what it gives next follows as it is.
        r.sound_at(word + ms(200), vec![0.4; 160], 16000);
        r.give(opened + ms(249));
        assert!(pieces(&heard).is_empty());
        r.give(opened + ms(250));
        assert_eq!(pieces(&heard), [(0.4, 10)]);
    }

    #[test]
    fn quiet_is_measured_against_the_room_not_against_the_loudest_sound() {
        let quiet = |r: &mut Router, l: f32| {
            r.sound(vec![l; 160], 16000);
            r.tail.back().unwrap().quiet
        };
        // A still room: speech is speech, also soft speech, also after a door has slammed.
        let mut r = still();
        assert!(quiet(&mut r, 0.001));
        assert!(!quiet(&mut r, 0.2));
        assert!(!quiet(&mut r, 0.9), "the door");
        assert!(!quiet(&mut r, 0.2), "speech after a loud sound counted as quiet");
        assert!(!quiet(&mut r, 0.05));
        assert!(quiet(&mut r, 0.002));
        // A fan that never stops is the room: it is quiet, and what is well above it is speech.
        let mut r = still();
        assert!(quiet(&mut r, 0.03));
        assert!(quiet(&mut r, 0.035));
        assert!(!quiet(&mut r, 0.2));
        assert!(quiet(&mut r, 0.03));
        // No sound at all says nothing about the room: the app passes none on while it carries out a call.
        let mut r = still();
        let now = Instant::now();
        assert!(!r.quiet_since(now - Duration::from_secs(1)));
        r.sound(vec![0.0; 160], 16000);
        assert!(r.quiet_since(now - Duration::from_secs(1)));
        r.sound(vec![0.2; 160], 16000);
        assert!(!r.quiet_since(now - Duration::from_secs(1)));
        // Words are on their way from the moment somebody has begun to speak until they are written,
        // or until the sound has brought none for a good while.
        let ms = Duration::from_millis;
        let mut r = still();
        let t0 = Instant::now();
        r.unheard_from = t0;
        r.sound_at(t0, vec![0.0; 160], 16000);
        assert!(!r.words_owed(t0 + ms(1)));
        r.sound_at(t0 + ms(10), vec![0.3; 160], 16000);
        r.sound_at(t0 + ms(20), vec![0.3; 160], 16000);
        assert!(r.words_owed(t0 + ms(21)));
        let _heard = open_for(&mut r, t0, t0 + ms(30));
        let lag = r.ear.as_ref().unwrap().lag;
        assert!(r.words_owed(t0 + ms(31)));
        let wrote = t0 + ms(20) + lag + ENDS + ms(1);
        r.ear.as_mut().unwrap().wrote_at = Some(wrote);
        assert!(!r.words_owed(wrote + ms(1)));
        r.sound_at(wrote + ms(5), vec![0.3; 160], 16000);
        assert!(r.words_owed(wrote + ms(6)));
        assert!(!r.words_owed(wrote + ms(5) + NO_WORDS + lag + ms(1)));
    }

    #[test]
    fn new_words_cancel_the_calls_of_the_open_turn_that_wait_in_line() {
        let c = call(true);
        let (_, says) = listening(&c, 0, 0.2);
        let call = |id: &str| Output::ToolCall(crate::llm::ToolCall { id: id.into(), name: "key".into(), args: serde_json::json!({}) });
        let answered = |id: &str| Input::ToolResult { call_id: id.into(), name: "key".into(), output: "ok".into() };
        let pass = |n: usize| (0..n).for_each(|_| drop(c.rx.recv_timeout(Duration::from_secs(1)).unwrap()));
        // Two calls of the model's are on their way to the app. The provider says the turn is complete
        // after each call, while the call still waits in line. Then the user says stop.
        c.main_out.send(call("apart-test-1")).unwrap();
        c.main_out.send(Output::TurnComplete).unwrap();
        c.main_out.send(call("apart-test-2")).unwrap();
        c.main_out.send(Output::TurnComplete).unwrap();
        pass(4);
        says.send(Output::UserTranscript { text: "dur".into(), done: true }).unwrap();
        pass(1);
        // The app skips them when it comes to them, as it does for calls the provider cancelled.
        assert!(crate::realtime::take_cancelled("apart-test-1"));
        assert!(crate::realtime::take_cancelled("apart-test-2"));
        // A call that the app has answered is not cancelled by later words, and none is by a noise.
        c.main_out.send(call("apart-test-3")).unwrap();
        c.main_out.send(call("apart-test-4")).unwrap();
        pass(2);
        c.tx.send(answered("apart-test-3")).unwrap();
        wait_for("the answer at the model", || c.main_in.try_iter().any(|i| matches!(i, Input::ToolResult { .. })).then_some(()));
        says.send(Output::UserTranscript { text: " . ".into(), done: true }).unwrap();
        pass(1);
        assert!(!crate::realtime::take_cancelled("apart-test-4"));
        says.send(Output::UserTranscript { text: "devam".into(), done: true }).unwrap();
        pass(1);
        assert!(!crate::realtime::take_cancelled("apart-test-3"));
        assert!(crate::realtime::take_cancelled("apart-test-4"));
        // A turn that is cut takes the calls that wait with it.
        c.main_out.send(call("apart-test-5")).unwrap();
        c.main_out.send(Output::Interrupted).unwrap();
        pass(2);
        assert!(crate::realtime::take_cancelled("apart-test-5"));
        // A call that was cancelled while the app carried it out, and is then answered, leaves no mark behind.
        c.main_out.send(call("apart-test-6")).unwrap();
        pass(1);
        says.send(Output::UserTranscript { text: "dur".into(), done: true }).unwrap();
        pass(1);
        c.tx.send(answered("apart-test-6")).unwrap();
        wait_for("the answer at the model", || c.main_in.try_iter().any(|i| matches!(i, Input::ToolResult { .. })).then_some(()));
        assert!(!crate::realtime::take_cancelled("apart-test-6"));
    }

    #[test]
    fn the_app_hears_the_user_at_once_whatever_the_model_is_doing() {
        let c = call(true);
        let (_, says) = listening(&c, 0, 0.2);
        // The model is at work: it speaks and calls a tool, and its turn has not ended.
        c.main_out.send(Output::ModelTranscript { text: "Bir session bitti.".into(), done: false }).unwrap();
        c.main_out.send(Output::ToolCall(crate::llm::ToolCall { id: "1".into(), name: "key".into(), args: serde_json::json!({}) })).unwrap();
        assert!(matches!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::ModelTranscript { .. }));
        assert!(matches!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::ToolCall(_)));
        // A spoken stop reaches the app before that turn ends.
        says.send(Output::UserTranscript { text: "dur".into(), done: true }).unwrap();
        assert_eq!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::UserTranscript { text: "dur".into(), done: true });
    }

    #[test]
    fn only_a_silent_gemini_call_that_asks_for_it_hears_apart() {
        use crate::config::RealtimeProvider;
        let asked = RealtimeConfig { hear_apart: true, speak: false, ..Default::default() };
        assert!(wanted(&asked));
        // Not asked for; a voice that is played, which a listening connection would take for the user's; another provider.
        assert!(!wanted(&RealtimeConfig { hear_apart: false, ..asked.clone() }));
        assert!(!wanted(&RealtimeConfig { speak: true, ..asked.clone() }));
        assert!(!wanted(&RealtimeConfig { provider: RealtimeProvider::OpenAi, ..asked.clone() }));
        // Only such a call writes the words down later: by the lead and by what a connection takes to open.
        assert_eq!(later(&asked), LEAD_IN + OPENS);
        assert_eq!(later(&RealtimeConfig { hear_apart: false, ..asked }), Duration::ZERO);
    }

    #[test]
    fn with_no_connection_to_listen_the_call_ends_and_says_why() {
        let c = call(false);
        // A call of the model's waits to be carried out.
        c.main_out.send(Output::ToolCall(crate::llm::ToolCall { id: "apart-test-deaf".into(), name: "key".into(), args: serde_json::json!({}) })).unwrap();
        assert!(matches!(c.rx.recv_timeout(Duration::from_secs(1)).unwrap(), Output::ToolCall(_)));
        // Somebody speaks, and the provider refuses each connection for it. After a few tries the app is
        // told, and the call's own connection is closed. It never gets the sound: the app gives the model
        // the user's words as text, and a model that heard them too would have each sentence twice.
        let told = wait_for("the error", || {
            c.tx.send(piece(0.6)).unwrap();
            c.rx.try_recv().ok()
        });
        assert_eq!(told, Output::Error(DEAF.into()));
        let got: Vec<Input> = wait_for("the close", || Some(c.main_in.try_iter().collect::<Vec<_>>()).filter(|v| !v.is_empty()));
        assert!(got.iter().all(|i| matches!(i, Input::Close)), "{got:?}");
        // What was said may have been a "dur": the call that waited is not carried out.
        assert!(crate::realtime::take_cancelled("apart-test-deaf"));
        // Nor is one that the model still makes while its connection closes.
        c.main_out.send(Output::ToolCall(crate::llm::ToolCall { id: "apart-test-deaf-late".into(), name: "key".into(), args: serde_json::json!({}) })).unwrap();
        assert!(matches!(wait_for("the late call", || c.rx.try_recv().ok()), Output::ToolCall(_)));
        assert!(crate::realtime::take_cancelled("apart-test-deaf-late"));
        c.main_out.send(Output::Closed).unwrap();
        assert_eq!(wait_for("the end", || c.rx.try_recv().ok()), Output::Closed);
    }

    #[test]
    fn a_network_that_is_away_for_a_moment_does_not_end_the_call() {
        // The provider is not reached four times, more often than a refusal is tried, and then it is.
        let c = call_that(|n| if n < 4 { Err(away()) } else { Ok(()) });
        // The call goes on: the connection that opens at last is given the user's sound, and what it
        // writes reaches the app.
        let (_, says) = listening(&c, 0, 0.6);
        says.send(Output::UserTranscript { text: "devam et".into(), done: true }).unwrap();
        let told: Vec<Output> = wait_for("the sentence", || Some(c.rx.try_iter().collect::<Vec<_>>()).filter(|v| !v.is_empty()));
        assert!(!told.iter().any(|o| matches!(o, Output::Error(_))), "{told:?}");
        assert!(told.contains(&Output::UserTranscript { text: "devam et".into(), done: true }), "{told:?}");
        assert!(c.main_in.try_iter().all(|i| !matches!(i, Input::Close)));
    }

    #[test]
    fn a_network_that_stays_away_ends_the_call() {
        let c = call_that(|_| Err(away()));
        let began = Instant::now();
        let told = wait_for("the error", || {
            c.tx.send(piece(0.6)).unwrap();
            c.rx.try_recv().ok()
        });
        assert_eq!(told, Output::Error(DEAF.into()));
        // Not after the few tries that a refusal gets: for as long as a network may be away.
        assert!(began.elapsed() >= UNREACHED_FOR, "{:?}", began.elapsed());
    }

    #[test]
    fn a_refusal_ends_the_tries_sooner_than_a_provider_that_is_not_reached() {
        let ms = Duration::from_millis;
        // A provider that answers with a refusal is asked a few times.
        assert!(!gives_up(MOST_FAILS - 1, true, ms(0)));
        assert!(gives_up(MOST_FAILS, true, ms(0)));
        // One that is not reached is tried for as long as a network may be away, however many tries that is.
        assert!(!gives_up(MOST_FAILS, false, ms(0)));
        assert!(!gives_up(MOST_FAILS + 9, false, UNREACHED_FOR - ms(1)));
        assert!(gives_up(MOST_FAILS + 9, false, UNREACHED_FOR));
        // Not after one long try alone.
        assert!(!gives_up(1, false, UNREACHED_FOR * 2));
        // A refusal is known by what the error is, not by its words, and also under a note of where it happened.
        use anyhow::Context;
        let refused: anyhow::Error = crate::realtime::Refused("the provider refused the realtime session: 429".into()).into();
        assert!(crate::realtime::was_refused(&refused));
        assert!(crate::realtime::was_refused(&Err::<(), _>(refused).context("opening a connection that listens").unwrap_err()));
        assert!(!crate::realtime::was_refused(&away()));
        assert!(!crate::realtime::was_refused(&anyhow::anyhow!("it closed the session during setup, says a text")));
    }

    #[test]
    fn hanging_up_closes_every_connection() {
        let c = call(true);
        let first = listening(&c, 0, 0.2);
        c.tx.send(Input::Close).unwrap();
        wait_for("the model's connection to be closed", || c.main_in.try_iter().any(|i| matches!(i, Input::Close)).then_some(()));
        closed(&first);
        c.main_out.send(Output::Closed).unwrap();
        assert_eq!(wait_for("the end", || c.rx.try_recv().ok()), Output::Closed);
    }
}
