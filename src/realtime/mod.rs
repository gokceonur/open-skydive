//! Live, full-duplex streaming sessions with speech-to-speech models.
//!
//! Microphone audio goes straight into the model as audio, screen frames
//! stream continuously, the model calls tools while it streams, and it
//! answers with spoken audio. Voice activity detection runs on the server,
//! so the user can talk over the model ([`Output::Interrupted`]).
//!
//! Two providers speak this kind of protocol over a WebSocket:
//! * [`gemini`]: Google Gemini Live API (`BidiGenerateContent`).
//! * [`openai`]: OpenAI Realtime API.
//!
//! Audio and images only pass through memory on their way to the socket;
//! nothing is written to disk.

pub mod apart;
pub mod gemini;
pub mod openai;
pub mod player;

use crate::config::{RealtimeConfig, RealtimeProvider};
use crate::llm::{ToolCall, ToolSpec};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use crossbeam_channel::{Receiver, Sender, TryRecvError};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use tungstenite::handshake::client::Request;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, Message, WebSocket};

/// Tools whose result needs no reply. `done` ends a task: answered the
/// usual way, the model says its summary again ("I've opened it." twice).
/// Gemini gets it non-blocking with a SILENT result; OpenAI gets no
/// `response.create` for it.
pub(crate) const SILENT_TOOLS: &[&str] = &["done"];

/// What the app sends into a live session.
#[derive(Debug, Clone)]
pub enum Input {
    /// Mono f32 samples at the given rate; resampled to what the provider needs.
    Audio(Vec<f32>, u32),
    /// A JPEG of the screen.
    Frame(Vec<u8>),
    /// Typed user text.
    Text(String),
    /// The result of a [`Output::ToolCall`].
    ToolResult { call_id: String, name: String, output: String },
    /// Context for the model that wants no reply of its own (a reminder of
    /// the request after old turns were dropped). It rides on the next tool
    /// result.
    Note(String),
    /// End the session.
    Close,
}

/// What comes back from a live session.
///
/// Transcripts arrive as deltas with `done: false` (append them), then once
/// with `done: true` carrying the complete text of that utterance (replace
/// the accumulated deltas with it).
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Ready,
    /// Model speech: PCM16 mono samples and their rate.
    Audio(Vec<i16>, u32),
    UserTranscript { text: String, done: bool },
    ModelTranscript { text: String, done: bool },
    ToolCall(ToolCall),
    /// The end of one message of tool calls: the calls before this were
    /// planned together, before the model saw any of their results.
    CallsEnd,
    /// The user started talking over the model: flush playback now.
    Interrupted,
    /// The connection was replaced by a fresh session: the model no longer
    /// remembers the conversation so far.
    Restarted,
    /// The session's context filled up and the server dropped its oldest
    /// turns (tokens before and after): the request may be gone with them.
    ContextTrimmed { from: u64, to: u64 },
    /// The context holds no picture of the screen any more, though one was
    /// sent, or its newest is so far back that the next drop of old turns
    /// would take it. On a screen that does not change no new one follows
    /// by itself.
    PictureWanted,
    TurnComplete,
    /// The provider answered a ping that was sent at this moment: the
    /// connection was alive then, and the provider has all that was sent
    /// before. Not the moment the answer came: an answer can be late, and
    /// it says nothing about what was sent after its ping. Only from a
    /// session that only writes speech down (`Protocol::listens_only`).
    Alive(Instant),
    Error(String),
    Closed,
}

/// Why a session did not open, where the provider was reached and did not
/// take it: a status in place of the upgrade, or a close or an error in
/// answer to the setup. It refuses what was asked (a model it does not
/// have, a key it does not take, too many sessions), and will refuse it
/// again. Any other reason is on the way there: see [`was_refused`].
#[derive(Debug)]
pub(crate) struct Refused(pub(crate) String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// Whether a session did not open because the provider refused it, and
/// not because the provider was not reached.
pub(crate) fn was_refused(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Refused>().is_some()
}

/// Tool calls the server cancelled (the user talked over the model). They
/// can already be queued for the agent behind other calls, so the set is
/// filled when the cancellation arrives, not when it is read.
static CANCELLED: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());

pub(crate) fn note_cancelled(ids: impl IntoIterator<Item = String>) {
    let mut c = CANCELLED.lock();
    c.extend(ids);
    let n = c.len();
    if n > 64 {
        c.drain(..n - 64);
    }
}

/// Whether the server cancelled this call (forgetting it once asked).
pub fn take_cancelled(id: &str) -> bool {
    let mut c = CANCELLED.lock();
    match c.iter().position(|x| x == id) {
        Some(i) => {
            c.remove(i);
            true
        }
        None => false,
    }
}

/// The model a provider uses when none is configured.
pub fn default_model(provider: RealtimeProvider) -> &'static str {
    match provider {
        RealtimeProvider::Gemini => gemini::DEFAULT_MODEL,
        RealtimeProvider::OpenAi => openai::DEFAULT_MODEL,
    }
}

/// Open a live session. Blocks until the provider has accepted the session
/// setup, then streams on a background thread. Send [`Input::Close`] (or
/// drop the sender) to end it; [`Output::Closed`] is the last output.
/// The user's last finished sentences in a live call, with when each
/// came in. The call's loop reads them from its channel. This copy is for
/// the wait at a review card, when that loop stands still: Gemini goes on
/// hearing the user while one of its tool calls waits, and a spoken "yes"
/// arrives here about a second and a half after it was said.
static HEARD: std::sync::Mutex<Vec<Heard>> = std::sync::Mutex::new(Vec::new());

/// A sentence of the user's that was written down.
struct Heard {
    /// When it was written down.
    at: Instant,
    text: String,
    /// When they began to say it, where something has told ([`heard_began`]).
    began: Option<Instant>,
}
/// A sentence comes in about a second and a half after it was said. If the
/// model's own voice played within this long before it came in, the
/// microphone may have heard that voice, and the sentence is not kept.
const VOICE_BEFORE: Duration = Duration::from_secs(5);
/// What the user said to a review card: the sentence that answered it, and
/// for a card that waits for an OK everything said while it was up. The
/// call's loop finds these sentences in its channel afterwards and must
/// not take them for requests.
static TO_CARD: std::sync::Mutex<Vec<(Instant, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn note_heard(text: &str) {
    note_heard_if(text, !crate::speech::live_voice_within(VOICE_BEFORE));
}

/// Keep `text` as said by the user, if it is `theirs` for certain.
fn note_heard_if(text: &str, theirs: bool) {
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    heard.retain(|h| h.at.elapsed() < Duration::from_secs(60));
    if theirs {
        heard.push(Heard { at: Instant::now(), text: text.trim().to_string(), began: None });
    }
}

/// The newest sentence `text` that was written down began to be said at
/// `began`. A call that hears the user apart tells this: there a sentence
/// is written a while after it was said, and not always as long after.
pub(crate) fn heard_began(text: &str, began: Instant) {
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = heard.iter_mut().rev().find(|h| h.began.is_none() && h.text == text.trim()) {
        h.began = Some(began);
    }
}

/// What the user began to say at `since` or later, oldest first. Only the
/// sentences of which it is known when they began: one of which it is not
/// known is never among them.
pub fn said_since(since: Instant) -> Vec<String> {
    let heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    heard.iter().filter(|h| h.began.is_some_and(|began| began >= since)).map(|h| h.text.clone()).collect()
}

/// What the user said that was written down at `written` or later, or that
/// they began to say at `began` or later: oldest first.
pub fn heard_or_said_since(written: Instant, began: Instant) -> Vec<String> {
    let heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    heard.iter().filter(|h| h.at >= written || h.began.is_some_and(|b| b >= began)).map(|h| h.text.clone()).collect()
}

/// When the newest sentence of the user's that is kept was written down.
/// Sentences that may be the model's own voice are not kept. A record
/// with no words is no sentence: a sound that the provider wrote down as
/// nothing.
pub fn newest_heard() -> Option<Instant> {
    newest_of(&HEARD.lock().unwrap_or_else(|e| e.into_inner()))
}

fn newest_of(heard: &[Heard]) -> Option<Instant> {
    heard.iter().filter(|h| !h.text.is_empty()).map(|h| h.at).max()
}

/// What the user was heard to say since `since`, oldest first.
pub fn heard_since(since: Instant) -> Vec<String> {
    let heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    heard.iter().filter(|h| h.at >= since).map(|h| h.text.clone()).collect()
}

/// `text` was said to a review card.
pub fn said_to_card(text: &str) {
    let mut said = TO_CARD.lock().unwrap_or_else(|e| e.into_inner());
    said.retain(|(at, _)| at.elapsed() < Duration::from_secs(60));
    said.push((Instant::now(), text.trim().to_string()));
}

/// Whether `text` is a sentence that was said to a review card a moment
/// ago. Each such sentence is that once.
pub fn was_said_to_card(text: &str) -> bool {
    let mut said = TO_CARD.lock().unwrap_or_else(|e| e.into_inner());
    said.retain(|(at, _)| at.elapsed() < Duration::from_secs(60));
    match said.iter().position(|(_, s)| s == text.trim()) {
        Some(i) => {
            said.remove(i);
            true
        }
        None => false,
    }
}

pub fn connect(
    cfg: &RealtimeConfig,
    system: &str,
    tools: &[ToolSpec],
) -> Result<(Sender<Input>, Receiver<Output>)> {
    let key = cfg.api_key().ok_or_else(|| {
        anyhow!(
            "no API key for the realtime provider (set {} or realtime.api_key_file)",
            cfg.api_key_env.as_deref().unwrap_or(match cfg.provider {
                RealtimeProvider::Gemini => "GEMINI_API_KEY",
                RealtimeProvider::OpenAi => "OPENAI_API_KEY",
            })
        )
    })?;
    let proto: Box<dyn Protocol> = match cfg.provider {
        RealtimeProvider::Gemini => Box::new(gemini::Gemini::new(cfg, key, system, tools)),
        RealtimeProvider::OpenAi => Box::new(openai::OpenAi::new(cfg, key, system, tools)),
    };
    start(proto, cfg.frames_per_second)
}

/// A connection that only writes down what it hears (see
/// [`gemini::Transcriber`]). Gemini only: the key is the one of the
/// provider that `cfg` names, and it goes to no other.
pub fn transcriber(cfg: &RealtimeConfig) -> Result<(Sender<Input>, Receiver<Output>)> {
    if cfg.provider != RealtimeProvider::Gemini {
        return Err(anyhow!("speech is written down apart from the call only with the Gemini provider"));
    }
    let key = cfg.api_key().ok_or_else(|| anyhow!("no API key for the realtime provider (set {} or realtime.api_key_file)", cfg.api_key_env.as_deref().unwrap_or("GEMINI_API_KEY")))?;
    start(Box::new(gemini::Transcriber::new(cfg, key)), cfg.frames_per_second)
}

fn start(mut proto: Box<dyn Protocol>, fps: f32) -> Result<(Sender<Input>, Receiver<Output>)> {
    let (in_tx, in_rx) = crossbeam_channel::unbounded::<Input>();
    let (out_tx, out_rx) = crossbeam_channel::unbounded::<Output>();
    let (ws, early) = open(proto.as_mut())?;
    let _ = out_tx.send(Output::Ready);
    for o in early {
        let _ = out_tx.send(o);
    }
    let max = proto.max_fps();
    let fps = if fps > 0.0 { fps.min(max) } else { max };
    let frame_interval = Duration::from_secs_f32(1.0 / fps.max(0.01));
    std::thread::Builder::new()
        .name(format!("realtime-{}", proto.name()))
        .spawn(move || {
            let mut session = Session {
                proto,
                ws,
                out: out_tx,
                resampler: None,
                frame_interval,
                last_frame: None,
                pending_frame: None,
                gate: FrameGate::default(),
                note: None,
                last_heard: Instant::now(),
                last_ping: Instant::now(),
                ping_number: 0,
                pings: std::collections::VecDeque::new(),
            };
            session.run(&in_rx);
            log::info!(
                "realtime: sent {} screen frames, held back {} unchanged ones",
                session.gate.sent,
                session.gate.same
            );
            let _ = session.out.send(Output::Closed);
        })?;
    Ok((in_tx, out_rx))
}

// ---------------------------------------------------------------------------
// Provider protocol

/// What a provider's decoder produced from one server message.
#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Out(Output),
    /// A message the protocol wants sent back right away.
    Reply(String),
    /// The session setup was accepted; input may flow.
    Ready,
    /// The server is about to drop the connection; resume on a new one.
    Reconnect,
}

pub(crate) trait Protocol: Send {
    fn name(&self) -> &'static str;
    /// The WebSocket handshake request (URL and headers).
    fn request(&self) -> Result<Request>;
    /// Messages sent right after the socket opens.
    fn setup(&mut self) -> Vec<String>;
    /// Sample rate of the input audio the provider expects.
    fn input_rate(&self) -> u32;
    /// Most screen frames per second worth sending.
    fn max_fps(&self) -> f32;
    /// Encode a chunk of input audio (already at [`Self::input_rate`]).
    fn audio(&mut self, pcm: &[i16]) -> String;
    /// Encode any other input (never `Audio` or `Close`).
    fn encode(&mut self, input: Input) -> Vec<String>;
    /// Decode one server message.
    fn decode(&mut self, text: &str) -> Vec<Event>;
    /// The connection is about to be opened again: what the model was
    /// saying ends here. Gives the events that close it, so the app does
    /// not join the next reply to a reply that was cut off.
    fn cut_off(&mut self) -> Vec<Event> {
        Vec::new()
    }
    /// Whether a dropped connection can be resumed.
    fn can_resume(&self) -> bool {
        false
    }
    /// Give up on resuming: the next connection starts a fresh session.
    fn forget_resumption(&mut self) {}
    /// A session that only writes speech down, for a call that hears the
    /// user apart (see `apart`). Three things differ for it:
    /// - What it writes is not kept as said by the user (`heard_since`) by
    ///   its thread. It may be given the room, and the router that gives it
    ///   the sound tells which of it the user said.
    /// - When it drops, it is not opened again here: it ends at once and
    ///   says so. A new session has heard nothing, and the router has to
    ///   know that at once, not after the tries to open one.
    /// - It asks the provider for a sign of life twice a second, and tells
    ///   each answer ([`Output::Alive`]).
    fn listens_only(&self) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// Socket

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const SETUP_TIMEOUT: Duration = Duration::from_secs(20);
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a read waits before the loop checks for input to send.
const POLL: Duration = Duration::from_millis(5);
/// Waits before each try at a fresh session after a drop: a busy server
/// closes calls (Gemini: 1011 "high demand") and refuses new ones briefly.
const RETRY_WAITS: [Duration; 3] = if cfg!(test) {
    [Duration::from_millis(10); 3]
} else {
    [Duration::from_millis(300), Duration::from_secs(1), Duration::from_secs(3)]
};
/// Drops within a minute of each other before the call gives up.
const MAX_DROPS: u32 = 3;

fn tcp_of(ws: &Ws) -> &TcpStream {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_ref(),
        _ => unreachable!("only plain and rustls streams are built"),
    }
}

/// Connect, send the setup and wait until the provider accepts it.
/// Returns outputs decoded while waiting.
fn open(proto: &mut dyn Protocol) -> Result<(Ws, Vec<Output>)> {
    let req = proto.request()?;
    let uri = req.uri().clone();
    let host = uri.host().ok_or_else(|| anyhow!("realtime URL has no host"))?.to_string();
    let port = uri.port_u16().unwrap_or(443);
    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .with_context(|| format!("resolving {host}"))?
        .collect();
    let mut last_err = None;
    let mut tcp = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, CONNECT_TIMEOUT) {
            Ok(s) => {
                tcp = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let tcp = match (tcp, last_err) {
        (Some(t), _) => t,
        (None, Some(e)) => return Err(e).with_context(|| format!("connecting to {host}")),
        (None, None) => bail!("{host} has no addresses"),
    };
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(SETUP_TIMEOUT))?;
    tcp.set_write_timeout(Some(WRITE_TIMEOUT))?;

    // Never put the request (it can hold the key) into an error message.
    let (mut ws, _resp) = tungstenite::client_tls_with_config(req, tcp, None, None)
        .map_err(|e| match e {
            HandshakeError::Failure(tungstenite::Error::Http(resp)) => {
                let body = resp
                    .body()
                    .as_deref()
                    .map(|b| crate::redact::redact(&String::from_utf8_lossy(b)).chars().take(400).collect::<String>())
                    .unwrap_or_default();
                anyhow::Error::new(Refused(format!("{host} refused the realtime session: {} {body}", resp.status())))
            }
            HandshakeError::Failure(e) => anyhow!("realtime handshake with {host}: {e}"),
            HandshakeError::Interrupted(_) => anyhow!("realtime handshake with {host} timed out"),
        })?;

    for m in proto.setup() {
        ws.send(Message::text(m)).context("sending session setup")?;
    }
    let deadline = Instant::now() + SETUP_TIMEOUT;
    let mut early = Vec::new();
    loop {
        if Instant::now() > deadline {
            bail!("{} did not accept the session setup in time", proto.name());
        }
        let text = match ws.read() {
            Ok(Message::Text(t)) => t.to_string(),
            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(Message::Close(frame)) => {
                let why = frame
                    .map(|f| format!("{} {}", u16::from(f.code), f.reason))
                    .unwrap_or_default();
                return Err(Refused(format!("{} closed the session during setup: {why}", proto.name())).into());
            }
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                bail!("{} did not accept the session setup in time", proto.name());
            }
            Err(e) => bail!("{} session setup: {e}", proto.name()),
        };
        let mut ready = false;
        for ev in proto.decode(&text) {
            match ev {
                Event::Ready => ready = true,
                Event::Out(Output::Error(e)) => return Err(Refused(format!("{} rejected the session: {e}", proto.name())).into()),
                Event::Out(o) => early.push(o),
                Event::Reply(r) => ws.send(Message::text(r))?,
                Event::Reconnect => {}
            }
        }
        if ready {
            break;
        }
    }
    tcp_of(&ws).set_read_timeout(Some(POLL))?;
    Ok((ws, early))
}

// ---------------------------------------------------------------------------
// Session loop

struct Session {
    proto: Box<dyn Protocol>,
    ws: Ws,
    out: Sender<Output>,
    resampler: Option<Resampler>,
    frame_interval: Duration,
    last_frame: Option<Instant>,
    /// The newest frame waiting for its slot (older ones are dropped).
    pending_frame: Option<Vec<u8>>,
    gate: FrameGate,
    /// A note waiting for the next tool result.
    note: Option<String>,
    /// When the provider was last heard from, and when it was last pinged.
    last_heard: Instant,
    last_ping: Instant,
    /// The pings of a session that only writes speech down that are not
    /// answered yet: the number each carried, and when it was sent.
    ping_number: u64,
    pings: std::collections::VecDeque<(u64, Instant)>,
}

/// A ping goes to the provider this often, so that a line that carries
/// nothing any more is noticed. Without it a network that went away showed
/// only when the outgoing sound had filled the system's buffer: more than
/// a minute in which the user spoke to nobody.
const PING_EVERY: Duration = if cfg!(test) { Duration::from_millis(100) } else { Duration::from_secs(5) };
/// A session that only writes speech down is asked this often: who uses it
/// counts it as gone when no answer came for two seconds (see `apart`).
const LISTENER_PING: Duration = Duration::from_millis(500);
/// No more of its pings than this are kept while they wait for an answer.
const PINGS_KEPT: usize = 64;

/// When the ping that `payload` answers was sent, if it is one of `pings`.
/// That ping and the older ones are not waited for any more.
fn ping_sent(pings: &mut std::collections::VecDeque<(u64, Instant)>, payload: &[u8]) -> Option<Instant> {
    let number = u64::from_be_bytes(payload.try_into().ok()?);
    let at = pings.iter().position(|(n, _)| *n == number)?;
    pings.drain(..=at).next_back().map(|(_, sent)| sent)
}

/// With no word from the provider for this long, not even an answer to a
/// ping, the connection counts as dropped and is opened again.
const QUIET_LIMIT: Duration = if cfg!(test) { Duration::from_millis(700) } else { Duration::from_secs(15) };

/// Unchanged screens aren't sent again. Each frame costs the model a few
/// hundred tokens of context, so an idle screen sent every second fills the
/// window within minutes and pushes the user's request out of it. One still
/// goes out every [`FrameGate::KEEPALIVE`], so the newest view stays in.
#[derive(Default)]
struct FrameGate {
    last: Option<(u64, Instant)>,
    /// The first picture of this connection and when it went, until it
    /// went a second time or another picture went.
    first: Option<(Vec<u8>, Instant)>,
    /// The pictures this connection got.
    here: u32,
    sent: u32,
    same: u32,
}

impl FrameGate {
    const KEEPALIVE: Duration = Duration::from_secs(10);
    /// The first picture of a connection goes a second time this long
    /// after the first, when no other picture went in between. On a screen
    /// that does not change it is the only picture for ten seconds, and
    /// the user's first question is asked within those. In two of 54
    /// calls the server did not have that picture when the question came:
    /// the model said it could not read the screen. A server that has the
    /// first one takes no second one that looks like it: in 14 calls the
    /// first report counted the same picture tokens with it as without.
    const FIRST_AGAIN: Duration = if cfg!(test) { Duration::from_millis(600) } else { Duration::from_millis(1500) };

    fn hash(jpeg: &[u8]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        jpeg.hash(&mut h);
        h.finish()
    }

    /// Whether to send this frame now.
    fn admit(&mut self, jpeg: &[u8], now: Instant) -> bool {
        let h = Self::hash(jpeg);
        if let Some((last, at)) = self.last
            && last == h
            && now.duration_since(at) < Self::KEEPALIVE
        {
            self.same += 1;
            return false;
        }
        self.sent(jpeg, now);
        true
    }

    /// A frame went out regardless (the screen after an action).
    fn sent(&mut self, jpeg: &[u8], now: Instant) {
        self.last = Some((Self::hash(jpeg), now));
        self.sent += 1;
        self.here += 1;
        self.first = (self.here == 1).then(|| (jpeg.to_vec(), now));
    }

    /// The first picture of this connection, when it is time for it to go
    /// a second time (see [`FrameGate::FIRST_AGAIN`]). Once.
    fn due(&mut self, now: Instant) -> Option<Vec<u8>> {
        if !self.first.as_ref().is_some_and(|(_, at)| now.duration_since(*at) >= Self::FIRST_AGAIN) {
            return None;
        }
        let (jpeg, _) = self.first.take()?;
        self.sent(&jpeg, now);
        Some(jpeg)
    }

    /// A new connection: it has seen nothing yet.
    fn reset(&mut self) {
        self.last = None;
        self.first = None;
        self.here = 0;
    }
}

/// `output` with `note` added: as a field of a JSON object, else as a
/// paragraph after the text.
pub(crate) fn with_note(output: &str, note: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(output) {
        Ok(serde_json::Value::Object(mut m)) => {
            m.insert("reminder".into(), serde_json::Value::String(note.into()));
            serde_json::Value::Object(m).to_string()
        }
        _ => format!("{output}\n\n{note}"),
    }
}

enum Flow {
    Continue,
    Stop,
}

impl Session {
    fn run(&mut self, input: &Receiver<Input>) {
        let mut drops = 0;
        let mut last_drop: Option<Instant> = None;
        loop {
            let flow = match self.step(input) {
                Ok(flow) => flow,
                Err(StepError::Closed(why)) | Err(StepError::Failed(why)) if self.proto.listens_only() => {
                    // Not opened again: who uses it has to know now that
                    // it is gone (see `Protocol::listens_only`).
                    let why = if why.is_empty() { "the connection closed".to_string() } else { why };
                    let _ = self.out.send(Output::Error(why));
                    Flow::Stop
                }
                Err(StepError::Closed(why)) | Err(StepError::Failed(why)) => {
                    // A call that ran a while since its last drop starts a
                    // fresh count; quick repeated drops end it.
                    if last_drop.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
                        drops = 0;
                    }
                    last_drop = Some(Instant::now());
                    drops += 1;
                    if drops > MAX_DROPS {
                        let why = if why.is_empty() { "the connection closed".to_string() } else { why };
                        let _ = self.out.send(Output::Error(why));
                        Flow::Stop
                    } else {
                        log::info!("realtime: connection dropped ({why}); reconnecting");
                        self.reconnect(&why)
                    }
                }
                // The server asked us to move: not a drop.
                Err(StepError::Resume) => self.reconnect(""),
            };
            if let Flow::Stop = flow {
                return;
            }
        }
    }

    /// Resume the session when the provider can; otherwise (or when the
    /// server refuses: "session not found or expired") start a fresh one,
    /// a few times, so a drop doesn't end the call.
    fn reconnect(&mut self, why: &str) -> Flow {
        for event in self.proto.cut_off() {
            if let Event::Out(out) = event {
                let _ = self.out.send(out);
            }
        }
        let _ = self.ws.close(None);
        let _ = self.ws.flush();
        let mut last_err = None;
        if self.proto.can_resume() {
            match open(self.proto.as_mut()) {
                Ok(opened) => return self.adopt(opened),
                Err(e) => {
                    log::warn!("realtime: could not resume ({e:#}); starting a new session");
                    self.proto.forget_resumption();
                    last_err = Some(e);
                }
            }
        }
        for wait in RETRY_WAITS {
            std::thread::sleep(wait);
            match open(self.proto.as_mut()) {
                Ok(opened) => {
                    let _ = self.out.send(Output::Restarted);
                    return self.adopt(opened);
                }
                Err(e) => {
                    log::warn!("realtime: new session failed ({e:#})");
                    last_err = Some(e);
                }
            }
        }
        let detail = last_err.map(|e| format!("{e:#}")).unwrap_or_default();
        let msg = if why.is_empty() { detail } else { format!("{why} (reconnecting failed: {detail})") };
        let _ = self.out.send(Output::Error(msg));
        Flow::Stop
    }

    /// Switch to a newly opened connection.
    fn adopt(&mut self, (ws, early): (Ws, Vec<Output>)) -> Flow {
        self.ws = ws;
        self.gate.reset();
        self.last_heard = Instant::now();
        self.last_ping = Instant::now();
        for o in early {
            if self.out.send(o).is_err() {
                return Flow::Stop;
            }
        }
        Flow::Continue
    }

    fn send(&mut self, text: String) -> Result<(), StepError> {
        self.ws
            .send(Message::text(text))
            .map_err(|e| StepError::Failed(format!("realtime send: {e}")))
    }

    fn flush_audio(&mut self, pcm: &mut Vec<i16>) -> Result<(), StepError> {
        if !pcm.is_empty() {
            let msg = self.proto.audio(pcm);
            pcm.clear();
            self.send(msg)?;
        }
        Ok(())
    }

    /// Send what is queued, then read for a moment.
    fn step(&mut self, input: &Receiver<Input>) -> Result<Flow, StepError> {
        // Coalesce consecutive audio chunks into one message.
        let mut pcm: Vec<i16> = Vec::new();
        loop {
            match input.try_recv() {
                Ok(Input::Audio(samples, rate)) => {
                    let to = self.proto.input_rate();
                    let r = match &mut self.resampler {
                        Some(r) if r.from == rate && r.to == to => r,
                        slot => slot.insert(Resampler::new(rate, to)),
                    };
                    pcm.extend(r.process(&samples).into_iter().map(f32_to_i16));
                }
                Ok(Input::Frame(jpeg)) => self.pending_frame = Some(jpeg),
                Ok(Input::Note(t)) => self.note = Some(t),
                Ok(Input::Close) | Err(TryRecvError::Disconnected) => {
                    self.flush_audio(&mut pcm)?;
                    let _ = self.ws.close(None);
                    // Give the server a moment to answer the close.
                    let until = Instant::now() + Duration::from_millis(500);
                    while Instant::now() < until {
                        match self.ws.read() {
                            Ok(_) => {}
                            Err(tungstenite::Error::Io(e))
                                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                            Err(_) => break,
                        }
                    }
                    return Ok(Flow::Stop);
                }
                Ok(other) => {
                    self.flush_audio(&mut pcm)?;
                    let other = match other {
                        Input::ToolResult { call_id, name, output } if self.note.is_some() => {
                            let note = self.note.take().unwrap_or_default();
                            log::info!("realtime: reminder sent with the {name} result");
                            Input::ToolResult { call_id, name, output: with_note(&output, &note) }
                        }
                        o => o,
                    };
                    // The screen after an action goes ahead of its result,
                    // so the model judges the step by what it did.
                    if matches!(other, Input::ToolResult { .. })
                        && let Some(jpeg) = self.pending_frame.take()
                    {
                        self.last_frame = Some(Instant::now());
                        self.gate.sent(&jpeg, Instant::now());
                        for m in self.proto.encode(Input::Frame(jpeg)) {
                            self.send(m)?;
                        }
                    }
                    for m in self.proto.encode(other) {
                        self.send(m)?;
                    }
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        self.flush_audio(&mut pcm)?;

        if self.pending_frame.is_some()
            && self.last_frame.is_none_or(|t| t.elapsed() >= self.frame_interval)
            && let Some(jpeg) = self.pending_frame.take()
            && self.gate.admit(&jpeg, Instant::now())
        {
            self.last_frame = Some(Instant::now());
            for m in self.proto.encode(Input::Frame(jpeg)) {
                self.send(m)?;
            }
        }
        if let Some(jpeg) = self.gate.due(Instant::now()) {
            log::debug!("realtime: the first picture of this connection goes a second time");
            self.last_frame = Some(Instant::now());
            for m in self.proto.encode(Input::Frame(jpeg)) {
                self.send(m)?;
            }
        }

        let ping_every = if self.proto.listens_only() { PING_EVERY.min(LISTENER_PING) } else { PING_EVERY };
        if self.last_ping.elapsed() >= ping_every {
            self.last_ping = Instant::now();
            // A session that only writes speech down numbers its pings, so
            // that each answer tells which ping it is for.
            let payload = if self.proto.listens_only() {
                self.ping_number += 1;
                if self.pings.len() >= PINGS_KEPT {
                    self.pings.pop_front();
                }
                self.pings.push_back((self.ping_number, self.last_ping));
                self.ping_number.to_be_bytes().to_vec()
            } else {
                Vec::new()
            };
            self.ws
                .send(Message::Ping(payload.into()))
                .map_err(|e| StepError::Failed(format!("realtime send: {e}")))?;
        }

        let read = self.ws.read();
        if read.is_ok() {
            // Anything counts: a message, or the answer to a ping.
            self.last_heard = Instant::now();
        }
        let text = match read {
            Ok(Message::Text(t)) => t.to_string(),
            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).into_owned(),
            Ok(Message::Close(frame)) => {
                let why = match frame {
                    Some(f) if f.code != tungstenite::protocol::frame::coding::CloseCode::Normal => {
                        format!("{} closed the session: {} {}", self.proto.name(), u16::from(f.code), f.reason)
                    }
                    _ => String::new(),
                };
                return Err(StepError::Closed(why));
            }
            Ok(Message::Pong(payload)) if self.proto.listens_only() => {
                // The provider has all that was sent before that ping. An
                // answer to no ping of this session's says nothing.
                if let Some(sent) = ping_sent(&mut self.pings, &payload) {
                    let _ = self.out.send(Output::Alive(sent));
                }
                return Ok(Flow::Continue);
            }
            Ok(_) => return Ok(Flow::Continue),
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                if self.last_heard.elapsed() > QUIET_LIMIT {
                    return Err(StepError::Failed(format!(
                        "no word from {} for {} seconds",
                        self.proto.name(),
                        QUIET_LIMIT.as_secs_f32().round()
                    )));
                }
                return Ok(Flow::Continue);
            }
            Err(tungstenite::Error::ConnectionClosed) | Err(tungstenite::Error::AlreadyClosed) => {
                return Err(StepError::Closed(String::new()));
            }
            Err(e) => return Err(StepError::Failed(format!("{}: {e}", self.proto.name()))),
        };
        let mut resume = false;
        for ev in self.proto.decode(&text) {
            match ev {
                Event::Out(o) => {
                    if let Output::UserTranscript { text, done: true } = &o
                        && !self.proto.listens_only()
                    {
                        note_heard(text);
                    }
                    if self.out.send(o).is_err() {
                        // Nobody is listening any more.
                        let _ = self.ws.close(None);
                        let _ = self.ws.flush();
                        return Ok(Flow::Stop);
                    }
                }
                Event::Reply(r) => self.send(r)?,
                Event::Ready => {}
                Event::Reconnect => resume = true,
            }
        }
        if resume && self.proto.can_resume() {
            return Err(StepError::Resume);
        }
        Ok(Flow::Continue)
    }
}

enum StepError {
    /// The server closed the socket (with a reason when it was not normal).
    Closed(String),
    Failed(String),
    /// The server asked us to move to a new connection.
    Resume,
}

// ---------------------------------------------------------------------------
// Audio helpers

pub(crate) fn f32_to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

pub(crate) fn pcm16_to_base64(pcm: &[i16]) -> String {
    let mut bytes = Vec::with_capacity(pcm.len() * 2);
    for s in pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn base64_to_pcm16(b64: &str) -> Option<Vec<i16>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect())
}

pub(crate) fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Streaming sample-rate converter: linear interpolation that keeps its
/// phase across chunks, with a low-pass in front when downsampling.
#[derive(Debug, Clone)]
pub(crate) struct Resampler {
    pub from: u32,
    pub to: u32,
    /// Position of the next output sample, relative to `last`.
    pos: f64,
    last: Option<f32>,
    lowpass: Option<Biquad>,
    /// Upsampling: two low-pass stages at the output rate smooth away the
    /// images linear interpolation leaves above the source's band (a faint
    /// metallic hiss on speech).
    smooth: Option<[Biquad; 2]>,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let lowpass = (to < from && from > 0).then(|| Biquad::lowpass(from as f32, to as f32 * 0.45));
        let smooth = (to > from && from > 0).then(|| {
            let f = Biquad::lowpass(to as f32, from as f32 * 0.45);
            [f.clone(), f]
        });
        Self { from, to, pos: 0.0, last: None, lowpass, smooth }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.from == self.to || self.from == 0 || self.to == 0 {
            return input.to_vec();
        }
        let filtered: Vec<f32> = match &mut self.lowpass {
            Some(f) => input.iter().map(|&x| f.run(x)).collect(),
            None => input.to_vec(),
        };
        let mut buf = Vec::with_capacity(filtered.len() + 1);
        buf.extend(self.last);
        buf.extend_from_slice(&filtered);
        if buf.len() < 2 {
            self.last = buf.last().copied().or(self.last);
            return Vec::new();
        }
        let step = self.from as f64 / self.to as f64;
        let mut out = Vec::with_capacity((filtered.len() as f64 / step) as usize + 2);
        while self.pos + 1.0 < buf.len() as f64 {
            let i = self.pos.floor() as usize;
            let frac = (self.pos - i as f64) as f32;
            let (a, b) = (buf[i], buf[i + 1]);
            out.push(a + (b - a) * frac);
            self.pos += step;
        }
        self.pos -= (buf.len() - 1) as f64;
        self.last = buf.last().copied();
        if let Some([a, b]) = &mut self.smooth {
            for x in &mut out {
                *x = b.run(a.run(*x));
            }
        }
        out
    }
}

/// Second-order Butterworth low-pass (RBJ cookbook).
#[derive(Debug, Clone)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    fn lowpass(rate: f32, cutoff: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * (cutoff / rate).min(0.49);
        let alpha = w0.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let cos = w0.cos();
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - cos) / 2.0 / a0,
            b1: (1.0 - cos) / a0,
            b2: (1.0 - cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

#[cfg(test)]
mod tests {


    /// The key is the one of the provider that the config names. A session
    /// that writes speech down is the Gemini provider's: with another
    /// provider's key it is refused before anything is sent.
    #[test]
    fn speech_is_written_down_apart_only_with_the_provider_whose_key_it_is() {
        let other = RealtimeConfig { provider: RealtimeProvider::OpenAi, ..Default::default() };
        let why = transcriber(&other).expect_err("a key of another provider would have gone to this one").to_string();
        assert!(why.contains("Gemini"), "refused for another reason: {why}");
    }
    #[test]
    fn the_newest_sentence_is_one_with_words() {
        let t0 = Instant::now();
        let at = |ms: u64, text: &str| Heard { at: t0 + Duration::from_millis(ms), text: text.to_string(), began: None };
        assert_eq!(newest_of(&[]), None);
        assert_eq!(newest_of(&[at(0, "Gönder."), at(900, "Hayır.")]), Some(t0 + Duration::from_millis(900)));
        // A cough that was written down as nothing is no sentence.
        assert_eq!(newest_of(&[at(0, "Gönder."), at(900, "")]), Some(t0));
        assert_eq!(newest_of(&[at(900, "")]), None);
        // And what is kept is what the card reads.
        let before = Instant::now();
        note_heard_if("Tamam.", true);
        assert!(newest_heard().is_some_and(|at| at >= before));
    }

    #[test]
    fn a_sentence_that_answered_a_review_card_is_known_once() {
        let before = Instant::now();
        // Heard while the model's own voice was in the room: not kept.
        note_heard_if("Evet, onaylıyorum.", false);
        assert!(heard_since(before).is_empty());
        note_heard_if(" Evet. ", true);
        assert_eq!(heard_since(before), vec!["Evet.".to_string()]);
        assert!(heard_since(Instant::now() + Duration::from_secs(1)).is_empty(), "only what came in since");
        assert!(!was_said_to_card("Evet."));
        // A card that waits heard two sentences, one of them twice.
        said_to_card("Evet.");
        said_to_card("Evet, 72.");
        said_to_card("Evet.");
        assert!(!was_said_to_card("Hayır."));
        assert!(was_said_to_card(" Evet. "));
        assert!(was_said_to_card("Evet, 72."));
        assert!(was_said_to_card("Evet."), "it was said twice");
        assert!(!was_said_to_card("Evet."), "the next time it is a new sentence");
    }

    /// A "yes" that was said before a review card and written late must
    /// not approve the card: where the user is heard apart, a sentence
    /// counts by when they began to say it.
    #[test]
    fn a_sentence_counts_by_when_it_began_to_be_said_where_that_is_known() {
        let ms = Duration::from_millis;
        let card = Instant::now();
        // Said before the card came up, written after it.
        note_heard_if("Evet, apart bir.", true);
        heard_began("Evet, apart bir.", card - ms(400));
        // Written with no beginning that is known.
        note_heard_if("Evet, apart iki.", true);
        // Said after the card came up.
        note_heard_if(" Evet, apart üç. ", true);
        heard_began("Evet, apart üç.", card + ms(700));
        let mine = |all: Vec<String>| all.into_iter().filter(|s| s.contains("apart")).collect::<Vec<_>>();
        assert_eq!(mine(heard_since(card)).len(), 3);
        assert_eq!(mine(said_since(card + ms(600))), ["Evet, apart üç."]);
        assert_eq!(mine(said_since(card + ms(701))), Vec::<String>::new());
        // A beginning is told once for each sentence: the same words said again have their own.
        note_heard_if("Evet, apart üç.", true);
        assert_eq!(mine(said_since(card + ms(600))).len(), 1);
        heard_began("Evet, apart üç.", card + ms(1500));
        assert_eq!(mine(said_since(card + ms(600))).len(), 2);
        // What a card that waits marks as said to it: also what was written late enough.
        let late = Instant::now() + Duration::from_secs(5);
        assert_eq!(mine(heard_or_said_since(late, card + ms(600))).len(), 2);
        assert_eq!(mine(heard_or_said_since(card, late)).len(), 4);
    }
    use super::*;

    #[test]
    fn resampler_ratio_and_continuity() {
        // 48 kHz -> 16 kHz in uneven chunks gives one third of the samples.
        let mut r = Resampler::new(48_000, 16_000);
        let tone: Vec<f32> = (0..48_000)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.5)
            .collect();
        let mut out = Vec::new();
        for chunk in tone.chunks(441) {
            out.extend(r.process(chunk));
        }
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
        // No clicks at chunk boundaries: neighbours stay close for a 440 Hz tone.
        let max_jump = out.windows(2).skip(100).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(max_jump < 0.12, "jump {max_jump}");
    }

    #[test]
    fn resampler_upsamples_24k_to_48k() {
        let mut r = Resampler::new(24_000, 48_000);
        let mut n = 0;
        for _ in 0..10 {
            n += r.process(&[0.1; 240]).len();
        }
        assert!((n as i64 - 4_800).abs() <= 2, "{n}");
        assert_eq!(Resampler::new(16_000, 16_000).process(&[0.5, 0.25]), vec![0.5, 0.25]);
    }

    #[test]
    fn realtime_config_parses() {
        let cfg: crate::config::Config =
            toml::from_str("[realtime]\nenabled = true\nprovider = \"openai\"\nvoice = \"cedar\"\n").unwrap();
        assert!(cfg.realtime.enabled);
        assert_eq!(cfg.realtime.provider, RealtimeProvider::OpenAi);
        assert_eq!(cfg.realtime.frames_per_second, 1.0);
        let d = crate::config::Config::default();
        assert!(!d.realtime.enabled);
        assert_eq!(d.realtime.provider, RealtimeProvider::Gemini);
        let text = toml::to_string_pretty(&d).unwrap();
        assert!(text.contains("provider = \"gemini\""));
    }

    /// A stand-in provider for driving the session loop over a local socket.
    struct Echo {
        url: String,
    }

    impl Protocol for Echo {
        fn name(&self) -> &'static str {
            "echo"
        }
        fn request(&self) -> Result<Request> {
            use tungstenite::client::IntoClientRequest;
            Ok(self.url.as_str().into_client_request()?)
        }
        fn setup(&mut self) -> Vec<String> {
            vec!["setup".into()]
        }
        fn input_rate(&self) -> u32 {
            16_000
        }
        fn max_fps(&self) -> f32 {
            1.0
        }
        fn audio(&mut self, pcm: &[i16]) -> String {
            format!("audio {}", pcm.len())
        }
        fn encode(&mut self, input: Input) -> Vec<String> {
            match input {
                Input::Text(t) => vec![format!("text {t}")],
                Input::Frame(f) => vec![format!("frame {}", f.len())],
                _ => Vec::new(),
            }
        }
        fn decode(&mut self, text: &str) -> Vec<Event> {
            match text {
                "ready" => vec![Event::Ready],
                t => vec![Event::Out(Output::ModelTranscript { text: t.into(), done: false })],
            }
        }
    }

    #[test]
    fn an_unchanged_screen_is_not_sent_again_until_the_keepalive() {
        let mut g = FrameGate::default();
        let t = Instant::now();
        assert!(g.admit(&[1, 2, 3], t));
        assert!(!g.admit(&[1, 2, 3], t + Duration::from_secs(1)));
        assert!(!g.admit(&[1, 2, 3], t + Duration::from_secs(9)));
        assert!(g.admit(&[1, 2, 4], t + Duration::from_secs(9)), "a changed screen goes at once");
        assert!(!g.admit(&[1, 2, 4], t + Duration::from_secs(12)));
        assert!(g.admit(&[1, 2, 4], t + Duration::from_secs(20)), "keepalive");
        g.reset();
        assert!(g.admit(&[1, 2, 4], t + Duration::from_secs(21)), "a new connection gets a frame");
        assert_eq!((g.sent, g.same), (4, 3));
    }

    /// In two of 54 calls with a picture that did not change, the model
    /// had no picture of the screen when the first question came. The
    /// picture had gone once, right after the connection was set up, and
    /// would not have gone again for ten seconds.
    #[test]
    fn the_first_picture_of_a_connection_goes_a_second_time() {
        let mut g = FrameGate::default();
        let t = Instant::now();
        assert_eq!(g.due(t), None, "nothing went yet");
        assert!(g.admit(&[1, 2, 3], t));
        assert_eq!(g.due(t + FrameGate::FIRST_AGAIN - Duration::from_millis(1)), None);
        // The live loop offers the same screen meanwhile: held back as ever.
        assert!(!g.admit(&[1, 2, 3], t + Duration::from_millis(100)));
        assert_eq!(g.due(t + FrameGate::FIRST_AGAIN), Some(vec![1, 2, 3]));
        assert_eq!(g.due(t + Duration::from_secs(5)), None, "once");
        // The ten seconds count from the second time.
        assert!(!g.admit(&[1, 2, 3], t + Duration::from_secs(10)));
        assert!(g.admit(&[1, 2, 3], t + FrameGate::FIRST_AGAIN + Duration::from_secs(10)));
        assert_eq!((g.sent, g.same), (3, 2));

        // Another picture went in between: the newest one is what counts.
        let mut g = FrameGate::default();
        assert!(g.admit(&[1], t));
        assert!(g.admit(&[2], t + Duration::from_millis(200)));
        assert_eq!(g.due(t + Duration::from_secs(5)), None);
        // A new connection has seen nothing: its first picture goes twice too.
        g.reset();
        assert_eq!(g.due(t + Duration::from_secs(6)), None);
        assert!(g.admit(&[2], t + Duration::from_secs(6)));
        assert_eq!(g.due(t + Duration::from_secs(6) + FrameGate::FIRST_AGAIN), Some(vec![2]));
    }

    #[test]
    fn a_still_screen_reaches_the_server_twice() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            assert_eq!(ws.read().unwrap().into_text().unwrap().as_str(), "setup");
            ws.send(Message::text("ready")).unwrap();
            let mut got = Vec::new();
            loop {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        got.push((t.to_string(), Instant::now()));
                        ws.send(Message::text(format!("echo {t}"))).unwrap();
                    }
                    Ok(Message::Close(_)) => {
                        let _ = ws.flush();
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            got
        });
        let (tx, rx) = start(Box::new(Echo { url: format!("ws://127.0.0.1:{port}/") }), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        // One picture, and no other after it: a screen that does not change.
        tx.send(Input::Frame(vec![7, 7, 7])).unwrap();
        for _ in 0..2 {
            loop {
                match rx.recv_timeout(Duration::from_secs(5)).expect("the picture") {
                    Output::ModelTranscript { text, .. } if text == "echo frame 3" => break,
                    _ => {}
                }
            }
        }
        tx.send(Input::Close).unwrap();
        loop {
            if rx.recv_timeout(Duration::from_secs(5)).expect("closed") == Output::Closed {
                break;
            }
        }
        let got = server.join().unwrap();
        assert_eq!(got.iter().map(|(m, _)| m.as_str()).collect::<Vec<_>>(), ["frame 3", "frame 3"]);
        assert!(got[1].1.duration_since(got[0].1) >= FrameGate::FIRST_AGAIN - Duration::from_millis(50));
    }

    #[test]
    fn a_note_rides_on_a_tool_result() {
        let j: serde_json::Value = serde_json::from_str(&with_note(r#"{"ok":true}"#, "remember")).unwrap();
        assert_eq!(j["ok"], true);
        assert_eq!(j["reminder"], "remember");
        assert_eq!(with_note("clicked", "remember"), "clicked\n\nremember");
    }

    #[test]
    fn session_loop_over_local_socket() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(tcp).unwrap();
            assert_eq!(ws.read().unwrap().into_text().unwrap().as_str(), "setup");
            ws.send(Message::text("ready")).unwrap();
            // Echo everything back until the client closes.
            let mut got = Vec::new();
            loop {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        got.push(t.to_string());
                        ws.send(Message::text(format!("echo {t}"))).unwrap();
                    }
                    Ok(Message::Close(_)) => {
                        let _ = ws.flush();
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            got
        });
        let (tx, rx) = start(Box::new(Echo { url: format!("ws://127.0.0.1:{port}/") }), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        // 48 kHz audio is resampled to 16 kHz.
        tx.send(Input::Audio(vec![0.0; 4800], 48_000)).unwrap();
        tx.send(Input::Text("hi".into())).unwrap();
        // Two frames at once: only the newest goes out within the 1 fps slot.
        tx.send(Input::Frame(vec![1])).unwrap();
        tx.send(Input::Frame(vec![1, 2])).unwrap();
        let wait = |want: &str| loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("output") {
                Output::ModelTranscript { text, .. } if text == want => break,
                _ => {}
            }
        };
        wait("echo text hi");
        wait("echo frame 2");
        tx.send(Input::Close).unwrap();
        loop {
            if rx.recv_timeout(Duration::from_secs(5)).expect("closed") == Output::Closed {
                break;
            }
        }
        let got = server.join().unwrap();
        assert_eq!(got[0], "audio 1600");
        assert_eq!(got[1], "text hi");
        assert_eq!(got[2], "frame 2");
        assert_eq!(got.len(), 3);
    }

    /// Accept one connection, answer the setup, then run `then`.
    fn serve_one(listener: &std::net::TcpListener, then: impl FnOnce(&mut WebSocket<TcpStream>)) {
        let (tcp, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(tcp).unwrap();
        assert_eq!(ws.read().unwrap().into_text().unwrap().as_str(), "setup");
        ws.send(Message::text("ready")).unwrap();
        then(&mut ws);
    }

    fn busy_close(ws: &mut WebSocket<TcpStream>) {
        use tungstenite::protocol::frame::{coding::CloseCode, CloseFrame};
        let _ = ws.close(Some(CloseFrame { code: CloseCode::Error, reason: "high demand".into() }));
        let _ = ws.flush();
        // Let the client read the close before the socket goes.
        std::thread::sleep(Duration::from_millis(100));
    }

    #[test]
    fn a_line_that_goes_quiet_is_opened_again() {
        // The first server takes the call and then answers nothing, not
        // even a ping: a network that went away. The second one works.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let mut quiet = tungstenite::accept(tcp).unwrap();
            assert_eq!(quiet.read().unwrap().into_text().unwrap().as_str(), "setup");
            quiet.send(Message::text("ready")).unwrap();
            // The line stays open and silent while the next call is taken.
            let held = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                drop(quiet);
            });
            serve_one(&listener, |ws| {
                let t = ws.read().unwrap().into_text().unwrap().to_string();
                ws.send(Message::text(format!("echo {t}"))).unwrap();
                let _ = ws.read();
            });
            held.join().unwrap();
        });
        let (tx, rx) = start(Box::new(Echo { url: format!("ws://127.0.0.1:{port}/") }), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        let began = Instant::now();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Output::Restarted);
        assert!(began.elapsed() < Duration::from_secs(3), "noticed by the quiet, not by the server going away");
        tx.send(Input::Text("again".into())).unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("echo after reconnecting") {
                Output::ModelTranscript { text, .. } if text == "echo text again" => break,
                Output::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        tx.send(Input::Close).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn dropped_call_reconnects_on_a_fresh_session() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            serve_one(&listener, busy_close);
            serve_one(&listener, |ws| {
                let t = ws.read().unwrap().into_text().unwrap().to_string();
                ws.send(Message::text(format!("echo {t}"))).unwrap();
                let _ = ws.read();
            });
        });
        let (tx, rx) = start(Box::new(Echo { url: format!("ws://127.0.0.1:{port}/") }), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Output::Restarted);
        tx.send(Input::Text("again".into())).unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)).expect("echo after reconnecting") {
                Output::ModelTranscript { text, .. } if text == "echo text again" => break,
                Output::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        tx.send(Input::Close).unwrap();
        server.join().unwrap();
    }

    /// The stand-in provider as a session that only writes speech down.
    struct Hears(Echo);

    impl Protocol for Hears {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn request(&self) -> Result<Request> {
            self.0.request()
        }
        fn setup(&mut self) -> Vec<String> {
            self.0.setup()
        }
        fn input_rate(&self) -> u32 {
            self.0.input_rate()
        }
        fn max_fps(&self) -> f32 {
            self.0.max_fps()
        }
        fn audio(&mut self, pcm: &[i16]) -> String {
            self.0.audio(pcm)
        }
        fn encode(&mut self, input: Input) -> Vec<String> {
            self.0.encode(input)
        }
        fn decode(&mut self, text: &str) -> Vec<Event> {
            self.0.decode(text)
        }
        fn listens_only(&self) -> bool {
            true
        }
    }

    /// A session that only writes speech down was opened again by its
    /// thread when it dropped, like a call. The new session had heard
    /// nothing, and who used it took it for the one that had listened.
    #[test]
    fn a_session_that_only_writes_speech_down_shows_that_it_is_alive_and_ends_when_it_drops() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            serve_one(&listener, |ws| {
                // It answers three pings (reading does that), and then it goes.
                ws.get_ref().set_read_timeout(Some(Duration::from_millis(20))).unwrap();
                let until = Instant::now() + Duration::from_secs(5);
                let mut pings = 0;
                while pings < 3 && Instant::now() < until {
                    if let Ok(Message::Ping(_)) = ws.read() {
                        pings += 1;
                    }
                    let _ = ws.flush();
                }
                busy_close(ws);
            });
            // Nobody may come a second time.
            listener.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(listener.accept().is_err(), "the session was opened again");
        });
        let began = Instant::now();
        let (_tx, rx) = start(Box::new(Hears(Echo { url: format!("ws://127.0.0.1:{port}/") })), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        let mut answered: Vec<Instant> = Vec::new();
        let err = loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("an error") {
                Output::Alive(sent) => answered.push(sent),
                Output::Error(e) => break e,
                Output::Restarted => panic!("a new session has heard nothing"),
                _ => {}
            }
        };
        assert!(err.contains("high demand"), "{err}");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Output::Closed);
        // Each answer tells when its ping was sent: one after the other, and none before the session began.
        assert!(answered.len() >= 2, "{answered:?}");
        assert!(answered.windows(2).all(|w| w[0] < w[1]) && answered[0] > began);
        server.join().unwrap();
    }

    #[test]
    fn an_answer_tells_which_ping_it_is_for() {
        let t0 = Instant::now();
        let at = |n: u64| t0 + Duration::from_millis(n * 500);
        let mut pings: std::collections::VecDeque<(u64, Instant)> = (1..=3).map(|n| (n, at(n))).collect();
        // An answer to no ping of this session's says nothing.
        assert_eq!(ping_sent(&mut pings, &[]), None);
        assert_eq!(ping_sent(&mut pings, &9u64.to_be_bytes()), None);
        assert_eq!(pings.len(), 3);
        // The answer to the second one: the first is not waited for any more.
        assert_eq!(ping_sent(&mut pings, &2u64.to_be_bytes()), Some(at(2)));
        assert_eq!(pings.len(), 1);
        // An answer that comes late to the first one says nothing new.
        assert_eq!(ping_sent(&mut pings, &1u64.to_be_bytes()), None);
        assert_eq!(ping_sent(&mut pings, &3u64.to_be_bytes()), Some(at(3)));
        assert!(pings.is_empty());
    }

    #[test]
    fn dropped_call_gives_up_with_the_reason() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            serve_one(&listener, busy_close);
            // Then the server is gone: every reconnect is refused.
            drop(listener);
        });
        let (_tx, rx) = start(Box::new(Echo { url: format!("ws://127.0.0.1:{port}/") }), 1.0).unwrap();
        assert_eq!(rx.recv().unwrap(), Output::Ready);
        let err = loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("an error") {
                Output::Error(e) => break e,
                Output::Restarted => panic!("nothing to reconnect to"),
                _ => {}
            }
        };
        assert!(err.contains("high demand"), "{err}");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Output::Closed);
        server.join().unwrap();
    }

    #[test]
    fn pcm_base64_round_trip() {
        let pcm = vec![0i16, 1, -1, i16::MAX, i16::MIN, 1234];
        assert_eq!(base64_to_pcm16(&pcm16_to_base64(&pcm)).unwrap(), pcm);
        assert_eq!(f32_to_i16(2.0), i16::MAX);
        assert_eq!(f32_to_i16(-2.0), -i16::MAX);
    }

    /// Talks to the real Gemini Live API with the key in
    /// `~/.config/open-skydive/gemini.key` and the app's full tool list.
    /// Run with `cargo test --release live_gemini -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_gemini_round_trip() {
        let cfg = RealtimeConfig {
            enabled: true,
            provider: RealtimeProvider::Gemini,
            api_key_file: Some("~/.config/open-skydive/gemini.key".into()),
            ..Default::default()
        };
        let cfg = RealtimeConfig { language: Some("en-US".into()), ..cfg };
        let started = Instant::now();
        let (tx, rx) = connect(&cfg, "You are a terse test assistant.", &crate::tools::specs())
            .expect("connect");
        println!("session accepted in {} ms", started.elapsed().as_millis());
        let asked = Instant::now();
        tx.send(Input::Text("Reply with exactly: live link ok".into())).unwrap();
        let (mut first_audio, mut samples, mut text) = (None, 0usize, String::new());
        loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("no reply within 30 s") {
                Output::Audio(pcm, rate) => {
                    first_audio.get_or_insert_with(|| asked.elapsed());
                    samples += pcm.len();
                    assert!(rate > 0);
                }
                Output::ModelTranscript { text: t, done } => {
                    if done { text = t } else { text.push_str(&t) }
                }
                Output::TurnComplete => break,
                Output::Error(e) => panic!("provider error: {e}"),
                Output::Closed => panic!("closed early"),
                _ => {}
            }
        }
        let _ = tx.send(Input::Close);
        let first = first_audio.expect("no audio came back");
        println!("first audio after {} ms, {samples} samples, transcript: {text:?}", first.as_millis());
        assert!(samples > 0);
    }

    /// Echo check: the model's voice plays through the speakers while the
    /// microphone streams to the model, as in a real live call. Reports
    /// whether the model cut itself off. Makes sound.
    /// `cargo test --release live_gemini_echo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_gemini_echo() {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let cfg = RealtimeConfig {
            enabled: true,
            provider: RealtimeProvider::Gemini,
            api_key_file: Some("~/.config/open-skydive/gemini.key".into()),
            ..Default::default()
        };
        let (tx, rx) = connect(&cfg, "You are a test assistant.", &[]).expect("connect");
        let player = player::Player::new().expect("speaker");
        let dev = cpal::default_host().default_input_device().expect("mic");
        let conf = dev.default_input_config().expect("mic config");
        let (rate, ch) = (conf.sample_rate(), conf.channels() as usize);
        let mic_tx = tx.clone();
        let stream = dev
            .build_input_stream(
                conf.into(),
                move |d: &[f32], _: &cpal::InputCallbackInfo| {
                    let mono: Vec<f32> = d.chunks(ch).map(|c| c.iter().sum::<f32>() / ch as f32).collect();
                    let _ = mic_tx.send(Input::Audio(mono, rate));
                },
                |e| eprintln!("mic: {e}"),
                None,
            )
            .expect("mic stream");
        stream.play().unwrap();
        // The "user" speaks out loud, so the microphone hears a real voice.
        std::thread::sleep(Duration::from_millis(800));
        let said = std::process::Command::new("say")
            .arg("Please count slowly from one to twenty, one number per sentence.")
            .status();
        assert!(said.is_ok_and(|s| s.success()), "say failed");
        let started = Instant::now();
        let (mut secs, mut interrupted, mut text) = (0f32, 0, String::new());
        while started.elapsed() < Duration::from_secs(40) {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Output::Audio(pcm, r)) => {
                    secs += pcm.len() as f32 / r as f32;
                    player.play(&pcm, r);
                }
                Ok(Output::Interrupted) => {
                    interrupted += 1;
                    println!("INTERRUPTED after {secs:.1} s of model audio");
                    player.flush();
                }
                Ok(Output::ModelTranscript { text: t, done }) => if done { text = t } else { text.push_str(&t) },
                Ok(Output::UserTranscript { text: t, done: true }) => println!("model heard as user: {t:?}"),
                Ok(Output::TurnComplete) => {
                    while player.is_playing() { std::thread::sleep(Duration::from_millis(50)); }
                    break;
                }
                Ok(Output::Error(e)) => panic!("{e}"),
                Ok(Output::Closed) | Err(_) => break,
                _ => {}
            }
        }
        drop(stream);
        let _ = tx.send(Input::Close);
        println!("model audio {secs:.1} s, interruptions {interrupted}, said: {text:?}");
    }

    /// Does the live model call tools for a spoken-style task? Runs nothing:
    /// each call gets a fake success.
    /// `cargo test --release live_gemini_tools -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_gemini_tools() {
        let cfg = RealtimeConfig {
            enabled: true,
            provider: RealtimeProvider::Gemini,
            api_key_file: Some("~/.config/open-skydive/gemini.key".into()),
            ..Default::default()
        };
        let (tx, rx) = connect(&cfg, "You control the user's Mac with the tools.", &crate::tools::specs()).expect("connect");
        tx.send(Input::Text("open chrome and go to my linkedin messages".into())).unwrap();
        let started = Instant::now();
        let mut calls = Vec::new();
        while started.elapsed() < Duration::from_secs(40) {
            match rx.recv_timeout(Duration::from_secs(15)) {
                Ok(Output::ToolCall(c)) => {
                    println!("{:>5} ms  call {} {}", started.elapsed().as_millis(), c.name, c.args);
                    calls.push(c.name.clone());
                    let _ = tx.send(Input::ToolResult { call_id: c.id, name: c.name, output: "ok".into() });
                }
                Ok(Output::ModelTranscript { text, done: true }) => println!("said: {text:?}"),
                Ok(Output::TurnComplete) => {
                    println!("{:>5} ms  turn complete", started.elapsed().as_millis());
                    if !calls.is_empty() { break; }
                }
                Ok(Output::Error(e)) => panic!("{e}"),
                Ok(Output::Closed) | Err(_) => break,
                _ => {}
            }
        }
        let _ = tx.send(Input::Close);
        assert!(!calls.is_empty(), "the model called no tools");
    }
}
