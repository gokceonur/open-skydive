//! Google Gemini Live API: `BidiGenerateContent` over a WebSocket.
//!
//! Protocol (https://ai.google.dev/api/live): the first client message is
//! `setup`; the server answers `setupComplete`. Then the client streams
//! `realtimeInput` (16 kHz PCM16 audio, JPEG frames, text) and answers
//! `toolCall`s with `toolResponse`. The server streams `serverContent`
//! (24 kHz PCM16 audio in `modelTurn.parts[].inlineData`, transcriptions,
//! `interrupted`, `turnComplete`), `toolCall`, `goAway` and
//! `sessionResumptionUpdate`.

use super::{Event, Input, Output, Protocol, b64, base64_to_pcm16};
use crate::config::RealtimeConfig;
use crate::llm::{ToolCall, ToolSpec};
use anyhow::Result;
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::handshake::client::Request;

pub const DEFAULT_MODEL: &str = "gemini-4-live";
const URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
pub const INPUT_RATE: u32 = 16_000;
const OUTPUT_RATE: u32 = 24_000;

pub struct Gemini {
    key: String,
    model: String,
    voice: Option<String>,
    language: Option<String>,
    /// `mediaResolution` for the setup message, if the config asks for one.
    media: Option<&'static str>,
    /// `inputAudioTranscription` for the setup message ([`hearing`]).
    hearing: Value,
    system: String,
    tools: Vec<Value>,
    /// Latest session resumption handle.
    handle: Option<String>,
    user_text: String,
    model_text: String,
    call_seq: u64,
    fill: Fill,
    pictures: Pictures,
}

/// Whether the context still holds a picture of the screen, from the
/// server's `usageMetadata`. The app sends a picture only when the screen
/// changed. In a call with the mark for dropping old turns set low, the
/// only picture of a still screen was dropped in the first minute. After
/// that the model answered none of eight questions about the screen right:
/// it said nothing was there, and went to ask a session, open a browser
/// and look into the mail.
#[derive(Debug, Default)]
struct Pictures {
    /// A picture was sent in this session.
    ever: bool,
    /// A picture was sent since the last report.
    sent: bool,
    /// The size of the context when a picture was last sent, by the last
    /// report before it.
    at: u64,
    /// Since when reports show no picture though one was sent.
    unseen: Option<Instant>,
    /// The reports plainly do not count pictures: none is asked for.
    gave_up: bool,
}

impl Pictures {
    /// For this long a picture is asked for again while no report shows
    /// one. A report shows a picture from the user's next turn on.
    const TRIES: Duration = Duration::from_secs(90);

    /// A picture goes to the server, with the context at `tokens`.
    fn goes(&mut self, tokens: u64) {
        self.ever = true;
        self.sent = true;
        self.at = tokens;
    }

    /// A report came at `now`: the context is at `tokens`, and `shown`
    /// says whether it counts a picture. True when one should be sent
    /// again: the context holds none, or its newest is more than `far`
    /// tokens back, where the next drop of old turns would take it.
    fn report(&mut self, shown: bool, tokens: u64, far: u64, now: Instant) -> bool {
        let sent = std::mem::take(&mut self.sent);
        if !self.ever {
            return false;
        }
        if shown {
            self.unseen = None;
            self.gave_up = false;
            // After a drop the context is smaller than it was then.
            self.at = self.at.min(tokens);
            return tokens - self.at >= far;
        }
        if sent && self.unseen.is_none() {
            self.unseen = Some(now);
        }
        if !self.gave_up && self.unseen.is_some_and(|since| now.duration_since(since) >= Self::TRIES) {
            self.gave_up = true;
            log::info!("gemini: the reports count no picture of the screen though one was sent: no more are sent for them");
        }
        !self.gave_up
    }
}

/// How far back, in tokens, the newest picture may be before it is sent
/// again. The server drops old turns at four fifths of a window of 128,000
/// tokens and keeps half of that: what was sent in the last 20,000 stays.
/// With `OPEN_SKYDIVE_CONTEXT_TRIGGER` the distance shrinks with the mark.
fn picture_far(trigger: Option<&str>) -> u64 {
    // Not below 4,000: the two pictures that go again are about 1,100
    // tokens themselves, and a shorter distance would ask for them again
    // with every report.
    trigger.and_then(|t| t.split(':').next()?.trim().parse::<u64>().ok()).filter(|t| *t >= 5_000).map_or(20_000, |mark| (mark / 8).max(4_000))
}

/// Whether a per-modality report counts a picture of the screen.
fn counts_a_picture(u: &Value) -> bool {
    u.get("promptTokensDetails").and_then(Value::as_array).is_some_and(|d| {
        d.iter().any(|m| {
            matches!(m.get("modality").and_then(Value::as_str), Some("IMAGE" | "VIDEO"))
                && m.get("tokenCount").and_then(Value::as_u64).unwrap_or(0) > 0
        })
    })
}

/// How full the session's context is, from the server's `usageMetadata`.
#[derive(Debug, Default)]
struct Fill {
    last: u64,
    /// The last 10k mark logged.
    logged: u64,
    /// Whether `last` came from the per-modality counts. A count of the
    /// other kind is not compared with it.
    detailed: Option<bool>,
}

/// The size of the conversation in the context, and whether it comes from
/// the per-modality counts. Those are used when the server gives them:
/// `promptTokenCount` jumps up for single reports (26689 between 16559 and
/// 17443 in one call, 97148 between 54373 and 60629 in another) while the
/// per-modality counts only grow, so a drop in it does not mean that old
/// turns were dropped.
fn context_tokens(u: &Value) -> (u64, bool) {
    let parts: u64 = u
        .get("promptTokensDetails")
        .and_then(Value::as_array)
        .map(|d| d.iter().filter_map(|m| m.get("tokenCount")?.as_u64()).sum())
        .unwrap_or(0);
    if parts > 0 {
        return (parts, true);
    }
    let whole = ["promptTokenCount", "totalTokenCount"].iter().find_map(|k| u.get(*k).and_then(Value::as_u64)).unwrap_or(0);
    (whole, false)
}

impl Fill {
    const STEP: u64 = 10_000;

    /// The context is now `tokens`. `Some((before, after))` when it shrank
    /// by a quarter or more: the sliding window dropped the oldest turns.
    fn update(&mut self, tokens: u64, detailed: bool) -> Option<(u64, u64)> {
        let before = std::mem::replace(&mut self.last, tokens);
        if self.detailed.replace(detailed) != Some(detailed) {
            return None;
        }
        if before >= 4_000 && tokens * 4 <= before * 3 {
            self.logged = tokens / Self::STEP * Self::STEP;
            return Some((before, tokens));
        }
        None
    }

    /// Whether `tokens` passed a new 10k mark (worth a log line).
    fn passed_mark(&mut self, tokens: u64) -> bool {
        let mark = tokens / Self::STEP * Self::STEP;
        if mark > self.logged {
            self.logged = mark;
            return true;
        }
        false
    }
}

/// The setting that lets the server drop the oldest turns when the context
/// is full. By default it does so at four fifths of the model's window,
/// which a call reaches after a long time. `trigger`, from
/// `OPEN_SKYDIVE_CONTEXT_TRIGGER`, sets that mark in tokens, for trying in
/// minutes what a call does after such a drop. The server takes 5,000 or
/// more. "12000:9000" also sets how many tokens are kept, half the mark if
/// unset: the instructions and tools alone were 6,400 in a call, so a low
/// mark with nothing more kept drops every turn but the newest.
fn context_window(trigger: Option<&str>) -> Value {
    let mut parts = trigger.unwrap_or("").trim().splitn(2, ':').map(|p| p.parse::<u64>().ok());
    let (mark, kept) = (parts.next().flatten(), parts.next().flatten());
    match mark.filter(|t| *t >= 5_000) {
        Some(mark) => match kept.filter(|k| *k < mark) {
            Some(kept) => json!({ "slidingWindow": { "targetTokens": kept }, "triggerTokens": mark }),
            None => json!({ "slidingWindow": {}, "triggerTokens": mark }),
        },
        None => json!({ "slidingWindow": {} }),
    }
}

/// "VIDEO 20480, AUDIO 3100, TEXT 900" from `promptTokensDetails`.
fn by_modality(u: &Value) -> String {
    u.get("promptTokensDetails")
        .and_then(Value::as_array)
        .map(|d| {
            d.iter()
                .filter_map(|m| Some(format!("{} {}", m.get("modality")?.as_str()?, m.get("tokenCount")?.as_u64()?)))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

/// Gemini's name for `realtime.media_resolution`, or None to leave it out.
fn media_resolution(setting: Option<&str>) -> Option<&'static str> {
    match setting.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => Some("MEDIA_RESOLUTION_LOW"),
        Some("medium") => Some("MEDIA_RESOLUTION_MEDIUM"),
        Some("high") => Some("MEDIA_RESOLUTION_HIGH"),
        _ => None,
    }
}

/// The most words the written record is given to get right.
const MAX_VOCABULARY: usize = 1000;
/// App names are added to the user's own words up to this many in all.
const WITH_APP_NAMES: usize = 100;

/// `vocabulary` with the names of the apps on this computer after it, when
/// `realtime.hear_app_names` asks for them, and then `names`, the words
/// of the names the servers gave for this call. The user's own words all stay, and the
/// servers' names take no room from the apps' names.
fn with_names(vocabulary: &[String], app_names: bool, names: &[String]) -> Vec<String> {
    let mut words = vocabulary.to_vec();
    if app_names {
        add_names(&mut words, crate::apps::vocabulary(WITH_APP_NAMES), WITH_APP_NAMES);
    }
    add_names(&mut words, names.to_vec(), MAX_VOCABULARY);
    words
}

/// Add `names` to `words`, each once, while there are fewer than `most`.
fn add_names(words: &mut Vec<String>, names: Vec<String>, most: usize) {
    for name in names {
        if words.len() >= most {
            break;
        }
        if !words.iter().any(|w| w.trim().eq_ignore_ascii_case(name.trim())) {
            words.push(name);
        }
    }
}

/// The user has finished a sentence when it has been quiet for this long
/// (`silenceDurationMs`): then it is written down and the model answers.
pub(crate) const ENDS_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

/// How the user's words are written down (`inputAudioTranscription`): the
/// languages they speak and the words to get right, where the config
/// names any. That record is what the app acts on: a spoken "send", a
/// "yes" to a question, and each sentence of a dictated message. With
/// nothing set, English terms in a Turkish sentence came out as Turkish
/// words that sound alike.
fn hearing(languages: &[String], vocabulary: &[String]) -> Value {
    let named = |list: &[String]| -> Vec<String> { list.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() };
    let mut hearing = json!({});
    let languages = named(languages);
    if !languages.is_empty() {
        hearing["languageCodes"] = json!(languages);
    }
    let mut words = named(vocabulary);
    words.truncate(MAX_VOCABULARY);
    if !words.is_empty() {
        hearing["customVocabulary"] = json!(words);
    }
    hearing
}

impl Gemini {
    pub fn new(cfg: &RealtimeConfig, key: String, system: &str, tools: &[ToolSpec]) -> Self {
        Self {
            key,
            model: cfg.model.clone().filter(|m| !m.trim().is_empty()).unwrap_or_else(|| DEFAULT_MODEL.into()),
            voice: cfg.voice.clone().filter(|v| !v.trim().is_empty()),
            language: cfg.language.clone().filter(|l| !l.trim().is_empty()),
            media: media_resolution(cfg.media_resolution.as_deref()),
            hearing: hearing(&cfg.hear_languages, &with_names(&cfg.vocabulary, cfg.hear_app_names, &cfg.names)),
            system: system.to_string(),
            tools: tools.iter().map(function_declaration).collect(),
            handle: None,
            user_text: String::new(),
            model_text: String::new(),
            call_seq: 0,
            fill: Fill::default(),
            pictures: Pictures::default(),
        }
    }

    pub(crate) fn setup_message(&self) -> Value {
        let model = if self.model.starts_with("models/") {
            self.model.clone()
        } else {
            format!("models/{}", self.model)
        };
        let mut generation = json!({ "responseModalities": ["AUDIO"] });
        if let Some(v) = &self.voice {
            generation["speechConfig"] =
                json!({ "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": v } } });
        }
        if let Some(l) = &self.language {
            generation["speechConfig"]["languageCode"] = json!(l);
        }
        if let Some(m) = self.media {
            generation["mediaResolution"] = json!(m);
        }
        let mut setup = json!({
            "model": model,
            "generationConfig": generation,
            "inputAudioTranscription": self.hearing,
            "outputAudioTranscription": {},
            // Room noise (a fan, typing) must not count as the user talking:
            // it would cancel the model's reply and its actions. Speech has
            // to be clear and last a moment before it interrupts.
            "realtimeInputConfig": { "automaticActivityDetection": {
                "startOfSpeechSensitivity": "START_SENSITIVITY_LOW",
                "prefixPaddingMs": 200,
                "silenceDurationMs": ENDS_AFTER.as_millis() as u64,
            } },
            // Audio+video sessions are cut after ~2 minutes without this.
            "contextWindowCompression": context_window(std::env::var("OPEN_SKYDIVE_CONTEXT_TRIGGER").ok().as_deref()),
            "sessionResumption": match &self.handle {
                Some(h) => json!({ "handle": h }),
                None => json!({}),
            },
        });
        if !self.system.is_empty() {
            setup["systemInstruction"] = json!({ "parts": [{ "text": self.system }] });
        }
        if !self.tools.is_empty() {
            setup["tools"] = json!([{ "functionDeclarations": self.tools }]);
        }
        json!({ "setup": setup })
    }

    fn server_content(&mut self, sc: &Value, out: &mut Vec<Event>) {
        if let Some(t) = sc.pointer("/inputTranscription/text").and_then(Value::as_str)
            && !t.is_empty()
        {
            self.user_text.push_str(t);
            out.push(Event::Out(Output::UserTranscript { text: t.into(), done: false }));
        }
        if sc.pointer("/inputTranscription/finished").and_then(Value::as_bool) == Some(true) {
            self.finish_user(out);
        }
        if let Some(parts) = sc.pointer("/modelTurn/parts").and_then(Value::as_array) {
            self.finish_user(out);
            for p in parts {
                if let Some(data) = p.pointer("/inlineData/data").and_then(Value::as_str) {
                    let mime = p.pointer("/inlineData/mimeType").and_then(Value::as_str).unwrap_or("");
                    if mime.is_empty() || mime.starts_with("audio/pcm") {
                        if let Some(pcm) = base64_to_pcm16(data) {
                            out.push(Event::Out(Output::Audio(pcm, rate_of(mime))));
                        }
                    } else {
                        log::debug!("gemini: ignoring inline data of type {mime}");
                    }
                }
                // Text in the model's turn is nothing it said. The call
                // asks for sound alone, and what the model says comes as
                // the record of that sound (`outputTranscription`). Text
                // here is the model thinking, or a tool call that it wrote
                // out, also where no `thought` mark says so.
                //
                // In a call of a test set the user read as the answer:
                // "__answer` can pass the user's answer ("1") to session
                // 3. I will call `rex__answer` with …". In others it was
                // "done{summary:…}" and a line of "<LMDX>" marks.
                if let Some(t) = p.get("text").and_then(Value::as_str)
                    && !t.trim().is_empty()
                {
                    log::debug!("gemini: text in the model's turn, which is not shown: {} characters", t.chars().count());
                }
            }
        }
        if let Some(t) = sc.pointer("/outputTranscription/text").and_then(Value::as_str)
            && !t.is_empty()
        {
            self.finish_user(out);
            self.model_text.push_str(t);
            out.push(Event::Out(Output::ModelTranscript { text: t.into(), done: false }));
        }
        if sc.get("interrupted").and_then(Value::as_bool) == Some(true) {
            out.push(Event::Out(Output::Interrupted));
            self.finish_model(out);
        }
        if sc.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            self.finish_user(out);
            self.finish_model(out);
            out.push(Event::Out(Output::TurnComplete));
        }
    }

    fn finish_user(&mut self, out: &mut Vec<Event>) {
        if !self.user_text.is_empty() {
            let text = std::mem::take(&mut self.user_text);
            out.push(Event::Out(Output::UserTranscript { text: text.trim().into(), done: true }));
        }
    }

    fn finish_model(&mut self, out: &mut Vec<Event>) {
        if !self.model_text.is_empty() {
            let text = std::mem::take(&mut self.model_text);
            out.push(Event::Out(Output::ModelTranscript { text: text.trim().into(), done: true }));
        }
    }
}

impl Protocol for Gemini {
    fn name(&self) -> &'static str {
        "gemini"
    }

    fn request(&self) -> Result<Request> {
        // The key goes in a header, never in the URL (URLs end up in errors).
        let mut req = URL.into_client_request()?;
        req.headers_mut().insert("x-goog-api-key", self.key.parse()?);
        Ok(req)
    }

    fn cut_off(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        self.finish_model(&mut out);
        out
    }

    fn setup(&mut self) -> Vec<String> {
        self.user_text.clear();
        self.model_text.clear();
        if self.handle.is_none() {
            // A fresh session starts with an empty context.
            self.fill = Fill::default();
        }
        vec![self.setup_message().to_string()]
    }

    fn input_rate(&self) -> u32 {
        INPUT_RATE
    }

    fn max_fps(&self) -> f32 {
        // The Live API takes at most one frame per second.
        1.0
    }

    fn audio(&mut self, pcm: &[i16]) -> String {
        json!({ "realtimeInput": { "audio": {
            "data": super::pcm16_to_base64(pcm),
            "mimeType": format!("audio/pcm;rate={INPUT_RATE}"),
        }}})
        .to_string()
    }

    fn encode(&mut self, input: Input) -> Vec<String> {
        let msg = match input {
            Input::Frame(jpeg) => {
                self.pictures.goes(self.fill.last);
                json!({ "realtimeInput": { "video": {
                    "data": b64(&jpeg),
                    "mimeType": "image/jpeg",
                }}})
            }
            Input::Text(t) => json!({ "realtimeInput": { "text": t } }),
            Input::ToolResult { call_id, name, output } => tool_response(&call_id, &name, &output),
            Input::Audio(..) | Input::Note(_) | Input::Close => return Vec::new(),
        };
        vec![msg.to_string()]
    }

    fn decode(&mut self, text: &str) -> Vec<Event> {
        let v: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("gemini: unparseable server message: {e}");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        if v.get("setupComplete").is_some() {
            out.push(Event::Ready);
        }
        if let Some(sc) = v.get("serverContent") {
            self.server_content(sc, &mut out);
        }
        if let Some(calls) = v.pointer("/toolCall/functionCalls").and_then(Value::as_array) {
            self.finish_user(&mut out);
            for c in calls {
                let Some(name) = c.get("name").and_then(Value::as_str) else { continue };
                let id = match c.get("id").and_then(Value::as_str) {
                    Some(id) if !id.is_empty() => id.to_string(),
                    _ => {
                        self.call_seq += 1;
                        format!("gemini_call_{}", self.call_seq)
                    }
                };
                let args = match c.get("args") {
                    Some(a) if a.is_object() => a.clone(),
                    _ => json!({}),
                };
                out.push(Event::Out(Output::ToolCall(ToolCall { id, name: name.into(), args })));
            }
            out.push(Event::Out(Output::CallsEnd));
        }
        if let Some(ids) = v.pointer("/toolCallCancellation/ids").and_then(Value::as_array) {
            log::info!("gemini: tool calls cancelled: {ids:?}");
            super::note_cancelled(ids.iter().filter_map(Value::as_str).map(String::from));
        }
        if let Some(u) = v.get("usageMetadata") {
            let (tokens, detailed) = context_tokens(u);
            log::debug!("gemini: usage: {tokens} tokens ({})", by_modality(u));
            let shown = counts_a_picture(u);
            let far = picture_far(std::env::var("OPEN_SKYDIVE_CONTEXT_TRIGGER").ok().as_deref());
            if detailed && self.pictures.report(shown, tokens, far, Instant::now()) {
                if shown {
                    log::info!("gemini: the newest picture of the screen is far back in the context");
                } else {
                    log::info!("gemini: the context holds no picture of the screen any more");
                }
                out.push(Event::Out(Output::PictureWanted));
            }
            if let Some((from, to)) = self.fill.update(tokens, detailed) {
                log::info!("gemini: context full, oldest turns dropped ({from} -> {to} tokens)");
                out.push(Event::Out(Output::ContextTrimmed { from, to }));
            } else if self.fill.passed_mark(tokens) {
                log::info!("gemini: context at {tokens} tokens ({})", by_modality(u));
            }
        }
        if let Some(u) = v.get("sessionResumptionUpdate") {
            let resumable = u.get("resumable").and_then(Value::as_bool).unwrap_or(false);
            match u.get("newHandle").and_then(Value::as_str) {
                Some(h) if resumable && !h.is_empty() => self.handle = Some(h.to_string()),
                _ => {}
            }
        }
        if let Some(g) = v.get("goAway") {
            log::info!("gemini: server going away (time left {})", g.get("timeLeft").unwrap_or(&Value::Null));
            if self.handle.is_some() {
                out.push(Event::Reconnect);
            }
        }
        if let Some(e) = v.get("error") {
            let msg = e.get("message").and_then(Value::as_str).map(String::from).unwrap_or_else(|| e.to_string());
            out.push(Event::Out(Output::Error(msg)));
        }
        out
    }

    fn can_resume(&self) -> bool {
        self.handle.is_some()
    }

    fn forget_resumption(&mut self) {
        self.handle = None;
    }
}

/// The provider's model that only writes speech down as it is said. A call
/// that hears the user apart from the model listens through it (see
/// `crate::realtime::apart`).
pub const TRANSCRIBER: &str = "gemini-transcribe-live-1";

/// The model a session that writes speech down asks for: [`TRANSCRIBER`],
/// or the one that `OPEN_SKYDIVE_HEAR_MODEL` names. That is for trying
/// another model, and for seeing what a call does when the provider has
/// none by that name.
fn transcriber_model(named: Option<&str>) -> String {
    let named = named.map(str::trim).filter(|name| !name.is_empty());
    format!("models/{}", named.unwrap_or(TRANSCRIBER))
}

/// A session of [`TRANSCRIBER`]. It takes sound and gives the record of it:
/// no model answers, and it has no instructions, no tools and no screen.
/// The languages and the word list are the same as the call's.
pub struct Transcriber {
    key: String,
    hearing: Value,
    /// The record of the sentence that is being said, as far as the app
    /// has been given it.
    so_far: String,
}

impl Transcriber {
    pub fn new(cfg: &RealtimeConfig, key: String) -> Self {
        Self {
            key,
            hearing: hearing(&cfg.hear_languages, &with_names(&cfg.vocabulary, cfg.hear_app_names, &cfg.names)),
            so_far: String::new(),
        }
    }

    pub(crate) fn setup_message(&self) -> Value {
        json!({ "setup": {
            "model": transcriber_model(std::env::var("OPEN_SKYDIVE_HEAR_MODEL").ok().as_deref()),
            // The record is all that comes back. The model has no voice.
            "generationConfig": { "responseModalities": ["TEXT"] },
            "inputAudioTranscription": self.hearing,
        }})
    }
}

impl Protocol for Transcriber {
    fn name(&self) -> &'static str {
        "gemini-transcriber"
    }

    fn request(&self) -> Result<Request> {
        // The key goes in a header, never in the URL (URLs end up in errors).
        let mut req = URL.into_client_request()?;
        req.headers_mut().insert("x-goog-api-key", self.key.parse()?);
        Ok(req)
    }

    fn setup(&mut self) -> Vec<String> {
        self.so_far.clear();
        vec![self.setup_message().to_string()]
    }

    fn input_rate(&self) -> u32 {
        INPUT_RATE
    }

    fn max_fps(&self) -> f32 {
        1.0
    }

    fn audio(&mut self, pcm: &[i16]) -> String {
        json!({ "realtimeInput": { "audio": {
            "data": super::pcm16_to_base64(pcm),
            "mimeType": format!("audio/pcm;rate={INPUT_RATE}"),
        }}})
        .to_string()
    }

    /// It takes sound and nothing else.
    fn encode(&mut self, _input: Input) -> Vec<String> {
        Vec::new()
    }

    fn listens_only(&self) -> bool {
        true
    }

    fn decode(&mut self, text: &str) -> Vec<Event> {
        let v: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("gemini: unparseable server message: {e}");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        if v.get("setupComplete").is_some() {
            out.push(Event::Ready);
        }
        // While somebody speaks, the record of the sentence so far comes
        // again and again, each time whole and each time a guess ("login",
        // "Login hatası", "login hatası session'ı"). The app takes pieces
        // that it adds up, so it gets what is new of a guess that goes on
        // from the last one. A guess that takes words back is not passed
        // on: the sentence itself puts that right when it comes.
        if let Some(guess) = v.pointer("/serverContent/interimInputTranscription/text").and_then(Value::as_str)
            && let Some(more) = more_of(&self.so_far, guess)
        {
            out.push(Event::Out(Output::UserTranscript { text: more, done: false }));
            self.so_far = guess.to_string();
        }
        // The sentence as it stands: it has been quiet for a moment. The
        // turn is over with it, as nothing answers.
        if let Some(said) = v.pointer("/serverContent/inputTranscription/text").and_then(Value::as_str) {
            // Pieces that were given are over with it, also where nothing
            // came of them: the app waits for the end of what it was given.
            let pieces = !std::mem::take(&mut self.so_far).is_empty();
            if !said.trim().is_empty() || pieces {
                out.push(Event::Out(Output::UserTranscript { text: said.trim().into(), done: true }));
                out.push(Event::Out(Output::TurnComplete));
            }
        }
        if let Some(g) = v.get("goAway") {
            log::info!("gemini: the session that writes speech down ends soon (time left {})", g.get("timeLeft").unwrap_or(&Value::Null));
        }
        if let Some(e) = v.get("error") {
            let msg = e.get("message").and_then(Value::as_str).map(String::from).unwrap_or_else(|| e.to_string());
            out.push(Event::Out(Output::Error(msg)));
        }
        out
    }
}

/// What `guess` has more than `so_far`, if it goes on from it. Letters that
/// differ only in being capital or small are the same here.
fn more_of(so_far: &str, guess: &str) -> Option<String> {
    let (old, new): (Vec<char>, Vec<char>) = (so_far.chars().collect(), guess.chars().collect());
    let goes_on = new.len() > old.len() && old.iter().zip(&new).all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
    goes_on.then(|| new[old.len()..].iter().collect())
}

/// `audio/pcm;rate=24000` → 24000.
fn rate_of(mime: &str) -> u32 {
    mime.split(';')
        .filter_map(|p| p.trim().strip_prefix("rate="))
        .find_map(|r| r.parse().ok())
        .unwrap_or(OUTPUT_RATE)
}

pub(crate) fn tool_response(call_id: &str, name: &str, output: &str) -> Value {
    // `response` must be an object: pass JSON objects through, wrap the rest.
    let response = match serde_json::from_str::<Value>(output) {
        Ok(v @ Value::Object(_)) => v,
        _ => json!({ "result": output }),
    };
    let mut response = response;
    if super::SILENT_TOOLS.contains(&name) {
        response["scheduling"] = json!("SILENT");
    }
    json!({ "toolResponse": { "functionResponses": [{
        "id": call_id,
        "name": name,
        "response": response,
    }]}})
}

pub(crate) fn function_declaration(t: &ToolSpec) -> Value {
    let mut d = json!({ "name": t.name, "description": t.description });
    let params = clean_schema(&t.parameters);
    // An OBJECT without properties is rejected; a tool without arguments
    // simply has no `parameters`.
    let empty = params.get("type").and_then(Value::as_str) == Some("OBJECT")
        && params.get("properties").and_then(Value::as_object).is_none_or(|p| p.is_empty());
    if !params.as_object().is_none_or(|p| p.is_empty()) && !empty {
        d["parameters"] = params;
    }
    if super::SILENT_TOOLS.contains(&t.name) {
        d["behavior"] = json!("NON_BLOCKING");
    }
    d
}

/// Turn a JSON Schema into the OpenAPI subset Gemini function declarations
/// accept: known keys only, upper-case types, string enums, nullable
/// instead of `["x", "null"]`, `anyOf` instead of `oneOf`.
pub(crate) fn clean_schema(schema: &Value) -> Value {
    let Some(obj) = schema.as_object() else {
        return Value::Object(Map::new());
    };
    let mut out = Map::new();
    let mut description = obj.get("description").and_then(Value::as_str).map(String::from);
    for (k, v) in obj {
        match k.as_str() {
            "type" => match v {
                Value::String(t) => {
                    out.insert("type".into(), json!(t.to_uppercase()));
                }
                Value::Array(ts) => {
                    let names: Vec<&str> = ts.iter().filter_map(Value::as_str).collect();
                    if names.contains(&"null") {
                        out.insert("nullable".into(), json!(true));
                    }
                    if let Some(t) = names.iter().find(|t| **t != "null") {
                        out.insert("type".into(), json!(t.to_uppercase()));
                    }
                }
                _ => {}
            },
            "properties" => {
                if let Some(props) = v.as_object() {
                    let cleaned: Map<String, Value> =
                        props.iter().map(|(name, s)| (name.clone(), clean_schema(s))).collect();
                    out.insert("properties".into(), Value::Object(cleaned));
                }
            }
            "items" => {
                out.insert("items".into(), clean_schema(v));
            }
            "anyOf" | "oneOf" => {
                if let Some(list) = v.as_array() {
                    out.insert("anyOf".into(), Value::Array(list.iter().map(clean_schema).collect()));
                }
            }
            "enum" => {
                if let Some(list) = v.as_array() {
                    if list.iter().all(Value::is_string) {
                        out.insert("enum".into(), v.clone());
                    } else {
                        // Gemini enums are strings only; keep the hint in words.
                        let vals: Vec<String> = list.iter().map(|x| x.to_string()).collect();
                        let hint = format!("One of: {}.", vals.join(", "));
                        description = Some(match description {
                            Some(d) => format!("{d} {hint}"),
                            None => hint,
                        });
                    }
                }
            }
            "const" => {
                if let Some(s) = v.as_str() {
                    out.insert("enum".into(), json!([s]));
                }
            }
            "required" => {
                if let Some(list) = v.as_array() {
                    let names: Vec<Value> = list.iter().filter(|x| x.is_string()).cloned().collect();
                    out.insert("required".into(), Value::Array(names));
                }
            }
            "format" | "title" | "nullable" | "minItems" | "maxItems" | "minimum" | "maximum"
            | "minLength" | "maxLength" | "pattern" | "minProperties" | "maxProperties"
            | "propertyOrdering" => {
                out.insert(k.clone(), v.clone());
            }
            // "description" is handled below; everything else ($schema,
            // additionalProperties, default, $ref, examples, ...) is dropped.
            _ => {}
        }
    }
    if let Some(d) = description {
        out.insert("description".into(), json!(d));
    }
    // `required` may only name declared properties.
    let declared: Option<Vec<String>> =
        out.get("properties").and_then(Value::as_object).map(|p| p.keys().cloned().collect());
    if let Some(Value::Array(req)) = out.get_mut("required") {
        req.retain(|r| declared.as_ref().is_some_and(|d| r.as_str().is_some_and(|r| d.iter().any(|k| k == r))));
        if req.is_empty() {
            out.remove("required");
        }
    }
    if out.get("type").and_then(Value::as_str) == Some("STRING")
        && let Some(f) = out.get("format").and_then(Value::as_str)
        && !matches!(f, "enum" | "date-time")
    {
        // Only "enum" and "date-time" formats are accepted for strings.
        out.remove("format");
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RealtimeProvider;

    fn gemini(tools: &[ToolSpec]) -> Gemini {
        let cfg = RealtimeConfig {
            provider: RealtimeProvider::Gemini,
            voice: Some("Kore".into()),
            ..RealtimeConfig::default()
        };
        Gemini::new(&cfg, "test-key".into(), "Be brief.", tools)
    }

    fn click_tool() -> ToolSpec {
        ToolSpec {
            name: "click",
            description: "Click somewhere.",
            parameters: json!({
                "$schema": "http://json-schema.org/draft-07/schema#",
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "x": {"type": "number", "description": "X"},
                    "button": {"type": "string", "enum": ["left", "right"], "default": "left"},
                    "count": {"type": ["integer", "null"], "enum": [1, 2]},
                    "keys": {"type": "array", "items": {"type": "string", "additionalProperties": false}},
                },
                "required": ["x", "missing"],
            }),
        }
    }

    #[test]
    fn setup_message_shape() {
        let g = gemini(&[click_tool(), ToolSpec { name: "done", description: "Finish.", parameters: json!({"type": "object", "properties": {}}) }]);
        let v = g.setup_message();
        let s = &v["setup"];
        assert_eq!(s["model"], "models/gemini-4-live");
        assert_eq!(s["generationConfig"]["responseModalities"], json!(["AUDIO"]));
        assert_eq!(s["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Kore");
        assert_eq!(s["systemInstruction"]["parts"][0]["text"], "Be brief.");
        assert_eq!(s["inputAudioTranscription"], json!({}));
        // The languages the user speaks and the words to get right, when the config names them.
        let cfg = RealtimeConfig {
            hear_languages: vec!["tr-TR".into(), " en-US ".into(), "".into()],
            vocabulary: vec!["commit".into(), "rebase".into(), " ".into()],
            ..RealtimeConfig::default()
        };
        let heard = Gemini::new(&cfg, "k".into(), "", &[]).setup_message();
        assert_eq!(
            heard["setup"]["inputAudioTranscription"],
            json!({ "languageCodes": ["tr-TR", "en-US"], "customVocabulary": ["commit", "rebase"] })
        );
        assert_eq!(heard["setup"]["outputAudioTranscription"], json!({}));
        // App names come after the user's own words, each once, up to a limit in all.
        let mut words = vec!["commit".to_string(), "figma".to_string()];
        add_names(&mut words, vec!["Figma".into(), "Notion".into(), "Postman".into()], 160);
        assert_eq!(words, ["commit", "figma", "Notion", "Postman"]);
        let mut full: Vec<String> = (0..9).map(|n| format!("w{n}")).collect();
        add_names(&mut full, vec!["Figma".into(), "Notion".into()], 10);
        assert_eq!((full.len(), full.last().map(String::as_str)), (10, Some("Figma")));
        assert_eq!(with_names(&["commit".to_string()], false, &[]), ["commit"]);
        assert_eq!(s["outputAudioTranscription"], json!({}));
        assert_eq!(s["sessionResumption"], json!({}));
        assert!(s["contextWindowCompression"]["slidingWindow"].is_object());
        // The mark for dropping old turns is the server's own, unless a probe sets one it accepts.
        assert_eq!(context_window(None), json!({ "slidingWindow": {} }));
        assert_eq!(context_window(Some("12000")), json!({ "slidingWindow": {}, "triggerTokens": 12000 }));
        assert_eq!(context_window(Some("12000:9000")), json!({ "slidingWindow": { "targetTokens": 9000 }, "triggerTokens": 12000 }));
        assert_eq!(context_window(Some("12000:20000")), json!({ "slidingWindow": {}, "triggerTokens": 12000 }));
        assert_eq!(context_window(Some("300")), json!({ "slidingWindow": {} }));
        assert_eq!(context_window(Some("many")), json!({ "slidingWindow": {} }));
        let decls = s["tools"][0]["functionDeclarations"].as_array().unwrap();
        assert_eq!(decls[0]["name"], "click");
        assert_eq!(decls[0]["parameters"]["type"], "OBJECT");
        assert!(decls[1].get("parameters").is_none(), "no-arg tool has no parameters");
        // Only one top-level field per client message.
        assert_eq!(v.as_object().unwrap().len(), 1);
    }

    #[test]
    fn a_shrinking_context_means_old_turns_were_dropped() {
        let mut g = gemini(&[]);
        let usage = |n: u64| format!(r#"{{"serverContent":{{"turnComplete":true}},"usageMetadata":{{"promptTokenCount":{n},"promptTokensDetails":[{{"modality":"VIDEO","tokenCount":{n}}}]}}}}"#);
        let trimmed = |ev: &[Event]| {
            ev.iter().find_map(|e| match e {
                Event::Out(Output::ContextTrimmed { from, to }) => Some((*from, *to)),
                _ => None,
            })
        };
        assert_eq!(trimmed(&g.decode(&usage(20_000))), None);
        assert_eq!(trimmed(&g.decode(&usage(31_000))), None, "growing is normal");
        assert_eq!(trimmed(&g.decode(&usage(29_000))), None, "a small dip is not a trim");
        assert_eq!(trimmed(&g.decode(&usage(14_000))), Some((29_000, 14_000)));
        // A fresh session starts counting again.
        g.forget_resumption();
        g.setup();
        assert_eq!(trimmed(&g.decode(&usage(2_000))), None);
    }

    #[test]
    fn text_in_the_models_turn_is_not_what_it_said() {
        let mut g = gemini(&[]);
        // A thought that came without its mark, and a tool call written out.
        for text in ["__answer` can pass the user's answer (\"1\") to session 3.", "done{summary: \"sent\"}"] {
            let turn = json!({"serverContent": {"modelTurn": {"parts": [{"text": text}]}}}).to_string();
            let shown: Vec<Event> = g.decode(&turn).into_iter().filter(|e| matches!(e, Event::Out(Output::ModelTranscript { .. }))).collect();
            assert!(shown.is_empty(), "{shown:?}");
        }
        // What it said comes as the record of its voice, and the turn ends with that alone.
        g.decode(r#"{"serverContent":{"outputTranscription":{"text":"Gönderildi."}}}"#);
        let events = g.decode(r#"{"serverContent":{"turnComplete":true}}"#);
        assert!(events.contains(&Event::Out(Output::ModelTranscript { text: "Gönderildi.".into(), done: true })), "{events:?}");
    }

    #[test]
    fn a_reply_cut_off_by_a_reconnect_is_closed() {
        let mut g = gemini(&[]);
        let said = r#"{"serverContent":{"outputTranscription":{"text":"Bakıyorum, bir"}}}"#;
        g.decode(said);
        // The connection drops in the middle of the reply. What was said
        // of it is given as complete, once.
        assert_eq!(g.cut_off(), vec![Event::Out(Output::ModelTranscript { text: "Bakıyorum, bir".into(), done: true })]);
        assert!(g.cut_off().is_empty());
        g.setup();
        // The next reply begins anew.
        let next = r#"{"serverContent":{"outputTranscription":{"text":"Slack'te açıldı."},"turnComplete":true}}"#;
        let events = g.decode(next);
        assert!(events.contains(&Event::Out(Output::ModelTranscript { text: "Slack'te açıldı.".into(), done: true })));
    }

    #[test]
    fn a_context_without_a_picture_asks_for_one() {
        let mut g = gemini(&[]);
        let usage = |text: u64, image: u64| {
            let picture = if image > 0 { format!(r#",{{"modality":"IMAGE","tokenCount":{image}}}"#) } else { String::new() };
            format!(
                r#"{{"serverContent":{{"turnComplete":true}},"usageMetadata":{{"promptTokenCount":{},"promptTokensDetails":[{{"modality":"TEXT","tokenCount":{text}}}{picture}]}}}}"#,
                text + image
            )
        };
        let wanted = |ev: &[Event]| ev.iter().any(|e| matches!(e, Event::Out(Output::PictureWanted)));
        // No picture was sent yet: none is missed.
        assert!(!wanted(&g.decode(&usage(6_000, 0))));
        g.encode(Input::Frame(vec![0xff, 0xd8]));
        assert!(!wanted(&g.decode(&usage(6_500, 551))));
        assert!(!wanted(&g.decode(&usage(7_800, 551))));
        // From a call: the oldest turns were dropped, and the picture with them.
        assert!(wanted(&g.decode(&usage(6_700, 0))));
        // It is asked for again with each report, until one shows.
        assert!(wanted(&g.decode(&usage(7_100, 0))));
        g.encode(Input::Frame(vec![0xff, 0xd8]));
        assert!(!wanted(&g.decode(&usage(7_600, 551))));
        // A report that only gives a total says nothing about pictures.
        let total = r#"{"serverContent":{"turnComplete":true},"usageMetadata":{"promptTokenCount":7000}}"#;
        assert!(!wanted(&g.decode(total)));
    }

    #[test]
    fn a_picture_far_back_in_the_context_is_sent_again() {
        let (now, far) = (Instant::now(), 20_000);
        let mut p = Pictures::default();
        p.goes(7_000);
        assert!(!p.report(true, 8_000, far, now));
        assert!(!p.report(true, 26_000, far, now));
        // The screen did not change for 20,000 tokens of talk: the next
        // drop of old turns would take the only picture.
        assert!(p.report(true, 27_500, far, now));
        p.goes(27_500);
        assert!(!p.report(true, 30_000, far, now));
        // After a drop the context is smaller: the distance counts from there.
        assert!(!p.report(true, 15_000, far, now));
        assert!(!p.report(true, 34_000, far, now));
        assert!(p.report(true, 35_500, far, now));
        // A probe that sets the mark for dropping low gets a short distance.
        assert_eq!(picture_far(None), 20_000);
        assert_eq!(picture_far(Some("12000")), 4_000);
        assert_eq!(picture_far(Some("64000:40000")), 8_000);
        assert_eq!(picture_far(Some("300")), 20_000);
    }

    #[test]
    fn pictures_that_no_report_counts_are_not_sent_for_ever() {
        let start = Instant::now();
        let after = |secs: u64| start + Duration::from_secs(secs);
        let mut p = Pictures::default();
        p.goes(7_000);
        // Reports show no picture though one was sent. It is asked for
        // again for a minute and a half: one shows from the user's next
        // turn on, and several reports can come before that.
        assert!(p.report(false, 7_000, 20_000, after(0)));
        assert!(p.report(false, 7_100, 20_000, after(2)));
        assert!(p.report(false, 7_200, 20_000, after(60)));
        // Then the reports plainly do not count pictures.
        assert!(!p.report(false, 7_300, 20_000, after(95)));
        assert!(!p.report(false, 7_400, 20_000, after(200)));
        // A report that shows one starts it again.
        assert!(!p.report(true, 7_900, 20_000, after(210)));
        assert!(p.report(false, 7_000, 20_000, after(220)));
    }

    #[test]
    fn a_jump_in_the_prompt_count_is_not_a_dropped_context() {
        let mut g = gemini(&[]);
        let usage = |prompt: u64, text: u64, audio: u64| {
            format!(
                r#"{{"serverContent":{{"turnComplete":true}},"usageMetadata":{{"promptTokenCount":{prompt},"promptTokensDetails":[{{"modality":"TEXT","tokenCount":{text}}},{{"modality":"AUDIO","tokenCount":{audio}}},{{"modality":"IMAGE","tokenCount":260}}]}}}}"#
            )
        };
        let trimmed = |ev: &[Event]| ev.iter().any(|e| matches!(e, Event::Out(Output::ContextTrimmed { .. })));
        // From a real call: the prompt count jumped for one report and came
        // back, while the conversation only grew. In that call the model
        // was told four times in a minute that its memory had been cut.
        assert!(!trimmed(&g.decode(&usage(16_559, 5_343, 323))));
        assert!(!trimmed(&g.decode(&usage(26_689, 5_549, 446))));
        assert!(!trimmed(&g.decode(&usage(17_443, 5_615, 446))));
        assert!(!trimmed(&g.decode(&usage(97_148, 11_391, 3_291))));
        assert!(!trimmed(&g.decode(&usage(60_629, 12_018, 3_619))));
        // The conversation itself shrinking is a dropped context.
        assert!(trimmed(&g.decode(&usage(40_000, 6_000, 1_000))));
        // A report without the per-modality counts is not compared with one that has them.
        assert!(!trimmed(&g.decode(r#"{"usageMetadata":{"promptTokenCount":3000}}"#)));
        assert!(!trimmed(&g.decode(&usage(40_000, 6_100, 1_000))));
    }

    #[test]
    fn context_size_is_logged_at_each_10k() {
        let mut f = Fill::default();
        assert!(!f.passed_mark(9_000));
        assert!(f.passed_mark(10_500));
        assert!(!f.passed_mark(12_000));
        assert!(f.passed_mark(31_000));
    }

    #[test]
    fn setup_resumes_with_handle() {
        let mut g = gemini(&[]);
        g.decode(r#"{"sessionResumptionUpdate":{"newHandle":"h-123","resumable":true}}"#);
        assert!(g.can_resume());
        assert_eq!(g.setup_message()["setup"]["sessionResumption"]["handle"], "h-123");
        assert!(g.setup_message()["setup"].get("tools").is_none());
        let ev = g.decode(r#"{"goAway":{"timeLeft":"50s"}}"#);
        assert_eq!(ev, vec![Event::Reconnect]);
    }

    #[test]
    fn schema_cleaning() {
        let c = clean_schema(&click_tool().parameters);
        assert!(c.get("$schema").is_none());
        assert!(c.get("additionalProperties").is_none());
        assert_eq!(c["required"], json!(["x"]));
        let p = &c["properties"];
        assert_eq!(p["x"], json!({"type": "NUMBER", "description": "X"}));
        assert_eq!(p["button"], json!({"type": "STRING", "enum": ["left", "right"]}));
        assert_eq!(p["count"]["type"], "INTEGER");
        assert_eq!(p["count"]["nullable"], true);
        assert!(p["count"].get("enum").is_none());
        assert_eq!(p["count"]["description"], "One of: 1, 2.");
        assert_eq!(p["keys"], json!({"type": "ARRAY", "items": {"type": "STRING"}}));
    }

    #[test]
    fn parses_audio_and_transcripts() {
        let mut g = gemini(&[]);
        assert_eq!(g.decode(r#"{"setupComplete":{}}"#), vec![Event::Ready]);
        let ev = g.decode(r#"{"serverContent":{"inputTranscription":{"text":"open "}}}"#);
        assert_eq!(ev, vec![Event::Out(Output::UserTranscript { text: "open ".into(), done: false })]);
        g.decode(r#"{"serverContent":{"inputTranscription":{"text":"safari"}}}"#);
        // PCM16 LE [1, -2] = 01 00 FE FF = "AQD+/w=="
        let ev = g.decode(
            r#"{"serverContent":{"modelTurn":{"parts":[{"inlineData":{"mimeType":"audio/pcm;rate=24000","data":"AQD+/w=="}}]}}}"#,
        );
        assert_eq!(
            ev,
            vec![
                Event::Out(Output::UserTranscript { text: "open safari".into(), done: true }),
                Event::Out(Output::Audio(vec![1, -2], 24_000)),
            ]
        );
        g.decode(r#"{"serverContent":{"outputTranscription":{"text":"Opening"}}}"#);
        g.decode(r#"{"serverContent":{"outputTranscription":{"text":" Safari."}}}"#);
        let ev = g.decode(r#"{"serverContent":{"turnComplete":true},"usageMetadata":{"totalTokenCount":9}}"#);
        assert_eq!(
            ev,
            vec![
                Event::Out(Output::ModelTranscript { text: "Opening Safari.".into(), done: true }),
                Event::Out(Output::TurnComplete),
            ]
        );
    }

    #[test]
    fn parses_interruption() {
        let mut g = gemini(&[]);
        g.decode(r#"{"serverContent":{"outputTranscription":{"text":"Sure, I"}}}"#);
        let ev = g.decode(r#"{"serverContent":{"interrupted":true}}"#);
        assert_eq!(ev[0], Event::Out(Output::Interrupted));
        assert_eq!(ev[1], Event::Out(Output::ModelTranscript { text: "Sure, I".into(), done: true }));
    }

    #[test]
    fn done_needs_no_reply() {
        let spec = ToolSpec { name: "done", description: "d", parameters: json!({"type": "object", "properties": {}}) };
        assert_eq!(function_declaration(&spec)["behavior"], "NON_BLOCKING");
        let v = tool_response("fc-9", "done", "done");
        assert_eq!(v["toolResponse"]["functionResponses"][0]["response"]["scheduling"], "SILENT");
        let v = tool_response("fc-1", "click", "ok");
        assert!(v["toolResponse"]["functionResponses"][0]["response"].get("scheduling").is_none());
    }

    #[test]
    fn parses_tool_call_and_encodes_response() {
        let mut g = gemini(&[]);
        let ev = g.decode(
            r#"{"toolCall":{"functionCalls":[{"id":"fc-1","name":"click","args":{"x":10,"y":20}},{"name":"done"}]}}"#,
        );
        assert_eq!(
            ev,
            vec![
                Event::Out(Output::ToolCall(ToolCall { id: "fc-1".into(), name: "click".into(), args: json!({"x": 10, "y": 20}) })),
                Event::Out(Output::ToolCall(ToolCall { id: "gemini_call_1".into(), name: "done".into(), args: json!({}) })),
                Event::Out(Output::CallsEnd),
            ]
        );
        // A cancellation is known at once, even with the calls still queued.
        g.decode(r#"{"toolCallCancellation":{"ids":["fc-1"]}}"#);
        assert!(crate::realtime::take_cancelled("fc-1"));
        assert!(!crate::realtime::take_cancelled("fc-1"), "asked once, then forgotten");
        let msg = g.encode(Input::ToolResult { call_id: "fc-1".into(), name: "click".into(), output: "clicked".into() });
        let v: Value = serde_json::from_str(&msg[0]).unwrap();
        assert_eq!(
            v,
            json!({"toolResponse": {"functionResponses": [{"id": "fc-1", "name": "click", "response": {"result": "clicked"}}]}})
        );
        let v = tool_response("a", "b", r#"{"ok":true}"#);
        assert_eq!(v["toolResponse"]["functionResponses"][0]["response"], json!({"ok": true}));
    }

    #[test]
    fn the_servers_names_follow_the_users_words() {
        let own = vec!["commit".to_string(), "rebase".to_string()];
        let names = vec!["rate".to_string(), "limit".to_string(), "Rebase".to_string(), "shop-app".to_string()];
        // Each once, the user's words first; a word that is one of theirs is not said twice.
        assert_eq!(with_names(&own, false, &names), ["commit", "rebase", "rate", "limit", "shop-app"]);
        assert_eq!(with_names(&own, false, &[]), own);
        // They reach the setup message with the user's words.
        let cfg = RealtimeConfig { vocabulary: own, names, ..Default::default() };
        let g = Gemini::new(&cfg, "k".into(), "", &[]);
        assert_eq!(
            g.setup_message()["setup"]["inputAudioTranscription"]["customVocabulary"],
            json!(["commit", "rebase", "rate", "limit", "shop-app"])
        );
    }

    #[test]
    fn encodes_realtime_input() {
        let mut g = gemini(&[]);
        let v: Value = serde_json::from_str(&g.audio(&[1, -2])).unwrap();
        assert_eq!(v, json!({"realtimeInput": {"audio": {"data": "AQD+/w==", "mimeType": "audio/pcm;rate=16000"}}}));
        let v: Value = serde_json::from_str(&g.encode(Input::Frame(vec![0xff, 0xd8]))[0]).unwrap();
        assert_eq!(v, json!({"realtimeInput": {"video": {"data": "/9g=", "mimeType": "image/jpeg"}}}));
        let v: Value = serde_json::from_str(&g.encode(Input::Text("hi".into()))[0]).unwrap();
        assert_eq!(v, json!({"realtimeInput": {"text": "hi"}}));
    }

    #[test]
    fn request_carries_key_in_header_not_url() {
        let g = gemini(&[]);
        let r = g.request().unwrap();
        assert_eq!(r.uri().host(), Some("generativelanguage.googleapis.com"));
        assert!(r.uri().query().is_none(), "the key must not be in the URL");
        assert!(r.headers().contains_key("x-goog-api-key"));
    }
    #[test]
    fn a_session_that_writes_speech_down_asks_for_the_record_only() {
        let cfg = RealtimeConfig { hear_languages: vec!["tr-TR".into(), "en-US".into()], vocabulary: vec!["commit".into()], ..Default::default() };
        let t = Transcriber::new(&cfg, "k".into());
        let s = t.setup_message();
        assert_eq!(s["setup"]["model"], json!("models/gemini-transcribe-live-1"));
        assert_eq!(transcriber_model(None), "models/gemini-transcribe-live-1");
        assert_eq!(transcriber_model(Some("  ")), "models/gemini-transcribe-live-1");
        assert_eq!(transcriber_model(Some(" another-model ")), "models/another-model");
        assert_eq!(s["setup"]["generationConfig"]["responseModalities"], json!(["TEXT"]));
        assert_eq!(s["setup"]["inputAudioTranscription"], json!({ "languageCodes": ["tr-TR", "en-US"], "customVocabulary": ["commit"] }));
        // No instructions, no tools: it answers nothing.
        assert!(s["setup"].get("systemInstruction").is_none() && s["setup"].get("tools").is_none());
        // What it writes is not kept as the user's by itself, and it is not opened again when it drops.
        assert!(t.listens_only());
        // It takes sound, and nothing else that a call sends.
        let mut t = t;
        assert_eq!(serde_json::from_str::<Value>(&t.audio(&[1, -2])).unwrap(), json!({"realtimeInput": {"audio": {"data": "AQD+/w==", "mimeType": "audio/pcm;rate=16000"}}}));
        assert!(t.encode(Input::Text("hi".into())).is_empty());
    }

    #[test]
    fn a_session_that_writes_speech_down_gives_pieces_and_then_the_sentence() {
        let mut t = Transcriber::new(&RealtimeConfig::default(), "k".into());
        assert_eq!(t.decode(r#"{"setupComplete":{}}"#), vec![Event::Ready]);
        assert_eq!(t.decode(r#"{"serverContent":{},"voiceActivity":{"type":"ACTIVITY_START","audioOffset":"0.640s"}}"#), vec![]);
        let piece = |text: &str| vec![Event::Out(Output::UserTranscript { text: text.into(), done: false })];
        let guess = |t: &mut Transcriber, text: &str| t.decode(&json!({"serverContent": {"interimInputTranscription": {"text": text}}}).to_string());
        // Each guess is the sentence so far: the app gets what is new.
        assert_eq!(guess(&mut t, "login"), piece("login"));
        assert_eq!(guess(&mut t, "login"), vec![]);
        assert_eq!(guess(&mut t, "Login hatası"), piece(" hatası"));
        assert_eq!(guess(&mut t, "login hatası session'ı"), piece(" session'ı"));
        // A guess that takes a word back is not passed on.
        assert_eq!(guess(&mut t, "login hatası sesi"), vec![]);
        assert_eq!(guess(&mut t, "login hatası session'ına şunu"), piece("na şunu"));
        // The sentence as it stands ends the turn: nothing answers it.
        assert_eq!(
            t.decode(r#"{"serverContent":{"inputTranscription":{"text":" Login hatası session'ına şunu yaz: PR'ı aç."}}}"#),
            vec![Event::Out(Output::UserTranscript { text: "Login hatası session'ına şunu yaz: PR'ı aç.".into(), done: true }), Event::Out(Output::TurnComplete)]
        );
        assert_eq!(t.decode(r#"{"serverContent":{"generationComplete":true}}"#), vec![]);
        // The next sentence starts from nothing.
        assert_eq!(guess(&mut t, " rate"), piece(" rate"));
        // A record with nothing in it ends the pieces that were given: the app waits for that.
        let nothing = r#"{"serverContent":{"inputTranscription":{"text":" "}}}"#;
        assert_eq!(t.decode(nothing), vec![Event::Out(Output::UserTranscript { text: String::new(), done: true }), Event::Out(Output::TurnComplete)]);
        // With no pieces before it, it is no sentence at all.
        assert_eq!(t.decode(nothing), vec![]);
        assert_eq!(t.decode(r#"{"error":{"message":"model not found"}}"#), vec![Event::Out(Output::Error("model not found".into()))]);
    }

}
