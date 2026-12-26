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
//! So here the microphone does not go to the model. When the user begins to
//! speak, a connection is opened that only listens: no tools, no screen,
//! one line of instructions, the same word list. It is given the sound from
//! a moment before the first word, at the pace it was said. When the user
//! has finished and it is quiet, the connection is closed. The next thing
//! they say gets a new one, so no sentence is heard by a connection that
//! remembers the talk before it, or that has waited through a silence.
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

/// All a listening connection is told. Its answer is thrown away; one word
/// is the least it can be.
const LISTENS: &str = "You only listen. Whatever the user says, answer with the one word: Tamam.";

/// How much of the newest sound is kept. A connection is opened when the
/// user has begun to speak, which takes about 0.4 seconds: it gets what was
/// said meanwhile from here.
const KEPT: Duration = Duration::from_secs(3);
/// And while a connection is on its way that is slow to open, this much.
const KEPT_AT_MOST: Duration = Duration::from_secs(15);
/// The silence a connection is given before the first word.
const LEAD_IN: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_millis(500) };
/// About what it takes to tell that somebody speaks and to open a
/// connection for it. The sound goes to the connection that much later,
/// and by the lead: all of it at the pace it was said, the silence before
/// the first word too. Given faster, also the silence alone, fewer lines
/// were written down right (110 of 127 in place of 114).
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
/// After this many connections in a row that did not open, the call ends
/// with an error. It does not go on with the call's own connection hearing
/// the user: the app gives the model the user's words as text, and a model
/// that also heard them would have each sentence twice.
const MOST_FAILS: u32 = 3;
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
/// After this many sentences on one connection the log says that it was
/// never quiet enough to close it: then the record is no better than
/// without this.
const TOO_MANY: u32 = 6;

/// A call whose microphone goes to connections that only listen. The two
/// ends are the call's own: what the app sends, and what it gets back.
pub fn connect(cfg: &RealtimeConfig, system: &str, tools: &[ToolSpec]) -> Result<(Sender<Input>, Receiver<Output>)> {
    let main = super::connect(cfg, system, tools)?;
    let listening = cfg.clone();
    let open: Open = Arc::new(move || super::connect(&listening, LISTENS, &[]));
    Ok(route(main, open))
}

/// Whether the call that `cfg` describes hears the user apart. Only where
/// the model's voice is not played: a connection that only listens would
/// write the model's own words down as the user's.
pub fn wanted(cfg: &RealtimeConfig) -> bool {
    cfg.hear_apart && !cfg.speak && cfg.provider == crate::config::RealtimeProvider::Gemini
}

/// About how much later the user's words are written down in the call that
/// `cfg` describes than in one where the model hears them: the lead the
/// connection that listens is given, and what it takes to open. What waits
/// for a word of the user's waits this much longer: a review card that
/// counts down must not go before a "hayır" that was said in time has come
/// in.
pub fn later(cfg: &RealtimeConfig) -> Duration {
    if wanted(cfg) { LEAD_IN + OPENS } else { Duration::ZERO }
}

/// Somebody has spoken in a call that hears the user apart, and what they
/// said is not written down yet: a connection is being opened for it, or
/// the one that listens still owes its words.
static WORDS_ON_THEIR_WAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// When the user began to say the sentence that was last written down in a
/// call that hears them apart: the first sound of it that was not quiet.
static LAST_SAID_FROM: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);

/// When the user began to say the sentence that was last written down, if
/// that is known. A sentence is written a while after it was said, and how
/// long is not always the same: what must tell whether a sentence was said
/// after something else happened goes by this, not by when it came in.
pub fn last_said_from() -> Option<Instant> {
    *LAST_SAID_FROM.lock()
}

/// Whether words of the user's are on their way (see
/// [`WORDS_ON_THEIR_WAY`]). How long they take is not always the same: a
/// connection may open slowly, or go and be opened again. What must not go
/// before a "hayır", such as a review card that counts down, asks this and
/// does not only count on the usual time ([`later`]).
pub fn words_on_their_way() -> bool {
    WORDS_ON_THEIR_WAY.load(std::sync::atomic::Ordering::SeqCst)
}

fn route(main: Line, open: Open) -> (Sender<Input>, Receiver<Output>) {
    let (in_tx, in_rx) = unbounded::<Input>();
    let (out_tx, out_rx) = unbounded::<Output>();
    let mut router = Router::new(in_rx, out_tx, main, open);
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
    fails: u32,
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
    /// When the first sound came that was not quiet, since the last
    /// sentence was written down: where the next sentence began.
    said_from: Option<Instant>,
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
            fails: 0,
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
        }
    }

    fn run(&mut self) {
        let looks = tick(LOOK);
        loop {
            let from_ear = self.ear.as_ref().map(|e| e.rx.clone()).unwrap_or_else(never);
            let opened = self.opening.as_ref().map(|(rx, _)| rx.clone()).unwrap_or_else(never);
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
                        if self.out.send(o).is_err() || closed {
                            self.hang_up();
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = self.out.send(Output::Closed);
                        self.hang_up();
                        return;
                    }
                },
                recv(from_ear) -> m => self.ear_said(m.ok()),
                recv(opened) -> m => self.opened(m.ok()),
                recv(looks) -> _ => {}
            }
            self.tend(Instant::now());
            WORDS_ON_THEIR_WAY.store(self.words_owed(Instant::now()), std::sync::atomic::Ordering::SeqCst);
            if self.deaf {
                // The app is told why, and the call's own connection is closed.
                let _ = self.out.send(Output::Error("no connection that hears the user could be opened".into()));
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
            let closed = o == Output::Closed;
            if self.out.send(o).is_err() || closed {
                return;
            }
        }
        let _ = self.out.send(Output::Closed);
    }

    fn hang_up(&mut self) {
        WORDS_ON_THEIR_WAY.store(false, std::sync::atomic::Ordering::SeqCst);
        if let Some(ear) = self.ear.take() {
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
        let lag = self.ear.as_ref().map_or(Duration::ZERO, |e| e.lag);
        let spoke_lately = |since: Option<Instant>| match (self.spoke_at, since) {
            (Some(spoke), Some(wrote)) => spoke > wrote && now.duration_since(spoke) < NO_WORDS + lag,
            (Some(spoke), None) => now.duration_since(spoke) < NO_WORDS + lag,
            (None, _) => false,
        };
        match &self.ear {
            Some(ear) => ear.in_pieces || spoke_lately(ear.wrote_at),
            None => self.opening.is_some() || self.again || (self.begun(now).is_some() && spoke_lately(self.wrote_at)),
        }
    }

    /// A piece of sound from the microphone. It is kept. A connection that
    /// listens gets it a moment later (see `give`).
    fn sound(&mut self, samples: Vec<f32>, rate: u32) {
        let now = Instant::now();
        let loud = level(&samples);
        self.levels.push_back((now, loud));
        while self.levels.front().is_some_and(|(at, _)| now.duration_since(*at) > ROOM) {
            self.levels.pop_front();
        }
        let room = self.levels.iter().map(|(_, l)| *l).fold(f32::INFINITY, f32::min);
        let quiet = loud < FLOOR.max(room * ABOVE_ROOM);
        if !quiet {
            self.spoke_at = Some(now);
            self.said_from.get_or_insert(now);
            if let Some(ear) = &mut self.ear {
                // Somebody talks: the turn that ended is not the last word.
                ear.turn_over = None;
            }
        }
        let lasts = Duration::from_secs_f64(samples.len() as f64 / f64::from(rate.max(1)));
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
    }

    /// Give the connection that listens the kept sound it is due: each
    /// piece as long after the microphone gave it as its lag is, so that it
    /// comes at its own pace with a short silence before the first word.
    fn give(&mut self, now: Instant) {
        let Some(ear) = &mut self.ear else { return };
        let (given, lag) = (ear.given_until, ear.lag);
        for s in self.tail.iter().filter(|s| s.at > given && now.duration_since(s.at) >= lag) {
            let _ = ear.tx.send(Input::Audio(s.samples.clone(), s.rate));
            ear.given_until = s.at;
        }
    }

    /// Something from the connection that listens. `None`: it is gone.
    fn ear_said(&mut self, m: Option<Output>) {
        match m {
            Some(Output::UserTranscript { text, done }) => {
                if let Some(ear) = &mut self.ear {
                    ear.turn_over = None;
                    ear.heard += u32::from(done);
                    ear.in_pieces = !done;
                    if done {
                        ear.wrote_at = Some(Instant::now());
                    }
                    if ear.heard >= TOO_MANY && !ear.told {
                        ear.told = true;
                        log::warn!("live: one connection has heard {TOO_MANY} sentences: it was never quiet enough to close it");
                    }
                }
                if done {
                    self.wrote_at = Some(Instant::now());
                    *LAST_SAID_FROM.lock() = self.said_from.take();
                }
                if done && text.chars().any(char::is_alphanumeric) {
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
                    ear.turn_over = Some(Instant::now());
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
            // Its "Tamam", in sound and in words, and what a connection says about itself.
            Some(_) => {}
        }
    }

    /// The connection that listened is gone. If it went in the middle of a
    /// sentence, the app has pieces of that sentence and no end: it is told
    /// to forget them. If somebody has spoken since the last sentence was
    /// written down, another connection is opened at once and gets the
    /// sound since then, as far back as it is kept. Words that were written
    /// down are not given again: a "gönder" heard twice sends twice.
    fn lost(&mut self) {
        let Some(ear) = self.ear.take() else { return };
        if ear.in_pieces {
            log::warn!("live: the connection that listens went in the middle of a sentence: its start may be lost");
            let _ = self.out.send(Output::UserTranscript { text: String::new(), done: true });
        }
        let now = Instant::now();
        self.again = match (self.spoke_at, self.wrote_at) {
            (Some(spoke), Some(wrote)) => spoke > wrote && now.duration_since(spoke) < NO_WORDS,
            (Some(spoke), None) => now.duration_since(spoke) < NO_WORDS,
            (None, _) => false,
        };
        self.unheard_from = self.wrote_at.map_or(self.unheard_from, |wrote| wrote.max(self.unheard_from));
    }

    /// A connection that was on its way is here, or did not open.
    fn opened(&mut self, m: Option<Result<Line>>) {
        let Some((_, from)) = self.opening.take() else { return };
        match m {
            Some(Ok((tx, rx))) => {
                self.fails = 0;
                let now = Instant::now();
                // All the sound from `from` on comes at the pace it was
                // said, the silence before the first word too: each piece
                // as much later as the first is now. (After a connection
                // was lost the sound is behind already: there the lead is
                // all the wait, and what was kept comes at once.)
                let lag = if self.again { LEAD_IN } else { now.duration_since(from).max(LEAD_IN) };
                self.again = false;
                let given_until = from.checked_sub(Duration::from_nanos(1)).unwrap_or(from);
                self.ear = Some(Ear { tx, rx, heard: 0, wrote_at: None, in_pieces: false, told: false, turn_over: None, given_until, lag });
                self.give(now);
            }
            Some(Err(e)) => self.failed_for(from, &format!("{e:#}")),
            None => self.failed_for(from, "its thread ended"),
        }
    }

    /// The connection that was to hear the sound from `from` did not open.
    /// That sound is still to be written down: the next try is for it,
    /// whether the user still speaks or not.
    fn failed_for(&mut self, from: Instant, why: &str) {
        self.unheard_from = self.unheard_from.max(from);
        self.again = true;
        self.failed(why);
    }

    fn failed(&mut self, why: &str) {
        self.fails += 1;
        self.next_try = Instant::now() + RETRY * self.fails;
        log::warn!("live: a connection that listens did not open: {why}");
        if self.fails >= MOST_FAILS {
            log::warn!("live: nothing hears the user: the call ends");
            self.deaf = true;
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
        // The first of the sound that led up to it, as far back as it is kept.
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
        self.give(now);
        // Words that were said and are not written down yet stay with the
        // connection that heard them: a turn can end in the middle of a
        // sentence, when the user talked over the one before.
        // A connection has the sound later than the microphone gave it, by
        // its lag: the time in which words may still come counts from there.
        let lag = self.ear.as_ref().map_or(Duration::ZERO, |e| e.lag);
        let owed = match (self.spoke_at, self.ear.as_ref().and_then(|e| e.wrote_at)) {
            (Some(spoke), Some(wrote)) => spoke > wrote && now.duration_since(spoke) < NO_WORDS + lag,
            (Some(spoke), None) => now.duration_since(spoke) < NO_WORDS + lag,
            (None, _) => false,
        };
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
                let _ = ear.tx.send(Input::Close);
                self.ear = None;
                self.unheard_from = now.checked_sub(QUIET_FOR).unwrap_or(now);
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
                self.begun(now).map(|first| self.unheard_from.max(kept).max(first.checked_sub(LEAD_IN).unwrap_or(first)))
            };
            if let Some(from) = from {
                let (tx, rx) = bounded(1);
                let open = self.open.clone();
                let spawned = std::thread::Builder::new().name("realtime-apart-open".into()).spawn(move || {
                    let _ = tx.send(open());
                });
                match spawned {
                    Ok(_) => self.opening = Some((rx, from)),
                    Err(e) => self.failed(&format!("no thread: {e}")),
                }
            }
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

    fn call(opens: bool) -> Call {
        let (main_tx, main_in) = unbounded();
        let (main_out, main_rx) = unbounded();
        let ears: Arc<Mutex<Vec<Far>>> = Arc::default();
        let made = ears.clone();
        let open: Open = Arc::new(move || {
            if !opens {
                anyhow::bail!("no line");
            }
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

    #[test]
    fn the_sound_comes_at_the_pace_it_was_said_with_a_short_silence_first() {
        let give = |r: &mut Router| {
            let (tx, far_in) = unbounded();
            let (_far_out, rx) = unbounded::<Output>();
            let from = Instant::now();
            r.ear = Some(Ear { tx, rx, heard: 0, wrote_at: None, in_pieces: false, told: false, turn_over: None, given_until: from, lag: LEAD_IN });
            far_in
        };
        let mut r = still();
        let heard = give(&mut r);
        std::thread::sleep(Duration::from_millis(2));
        r.sound(vec![0.001; 160], 16000);
        r.sound(vec![0.2; 160], 16000);
        // Not at once: each piece goes as long after the microphone gave it as the lag is.
        assert!(sounds(&heard).is_empty(), "the sound came at once");
        std::thread::sleep(LEAD_IN + Duration::from_millis(10));
        r.give(Instant::now());
        assert_eq!(sounds(&heard), [0.001, 0.2]);
        // What follows comes the same way, silence too, and nothing comes twice.
        r.sound(vec![0.001; 160], 16000);
        r.give(Instant::now());
        assert!(sounds(&heard).is_empty());
        std::thread::sleep(LEAD_IN + Duration::from_millis(10));
        r.give(Instant::now());
        assert_eq!(sounds(&heard), [0.001]);
        // A connection that has just been opened: the silence before the first word is not given
        // at once either. The first piece is due now, and each later one as much later.
        let mut r = still();
        let from = Instant::now();
        r.sound(vec![0.0; 160], 16000);
        std::thread::sleep(Duration::from_millis(30));
        r.sound(vec![0.0; 160], 16000);
        std::thread::sleep(Duration::from_millis(30));
        r.sound(vec![0.2; 160], 16000);
        std::thread::sleep(LEAD_IN);
        let (tx, far_in) = unbounded();
        let (_far_out, rx) = unbounded::<Output>();
        let (line, opened) = bounded(1);
        line.send(Ok((tx, rx))).unwrap();
        r.opening = Some((opened.clone(), from));
        r.opened(opened.recv().ok());
        let mut got = sounds(&far_in);
        assert!(got.len() <= 1, "more than the first piece came at once: {got:?}");
        std::thread::sleep(Duration::from_millis(40));
        r.give(Instant::now());
        got.extend(sounds(&far_in));
        assert_eq!(got, [0.0, 0.0], "the word came before its time");
        std::thread::sleep(Duration::from_millis(40));
        r.give(Instant::now());
        got.extend(sounds(&far_in));
        assert_eq!(got, [0.0, 0.0, 0.2]);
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
        let mut r = still();
        r.unheard_from = Instant::now();
        r.sound(vec![0.0; 160], 16000);
        assert!(!r.words_owed(Instant::now()));
        r.sound(vec![0.3; 160], 16000);
        r.sound(vec![0.3; 160], 16000);
        assert!(r.words_owed(Instant::now()));
        r.wrote_at = Some(Instant::now());
        assert!(!r.words_owed(Instant::now()));
        r.sound(vec![0.3; 160], 16000);
        r.sound(vec![0.3; 160], 16000);
        assert!(r.words_owed(Instant::now()));
        assert!(!r.words_owed(Instant::now() + NO_WORDS + Duration::from_millis(400)));
        // One short sound is nobody who begins to speak; sound that goes on is.
        let mut r = still();
        r.unheard_from = Instant::now();
        r.sound(vec![0.0; 160], 16000);
        r.sound(vec![0.3; 160], 16000);
        assert!(r.begun(Instant::now()).is_none());
        r.sound(vec![0.3; 160], 16000);
        assert!(r.begun(Instant::now()).is_some());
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
        // Somebody speaks, and no connection can be opened for it. After a few tries the app is told,
        // and the call's own connection is closed. It never gets the sound: the app gives the model the
        // user's words as text, and a model that heard them too would have each sentence twice.
        let told = wait_for("the error", || {
            c.tx.send(piece(0.6)).unwrap();
            c.rx.try_recv().ok()
        });
        assert!(matches!(told, Output::Error(_)), "{told:?}");
        let got: Vec<Input> = wait_for("the close", || Some(c.main_in.try_iter().collect::<Vec<_>>()).filter(|v| !v.is_empty()));
        assert!(got.iter().all(|i| matches!(i, Input::Close)), "{got:?}");
        c.main_out.send(Output::Closed).unwrap();
        assert_eq!(wait_for("the end", || c.rx.try_recv().ok()), Output::Closed);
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
