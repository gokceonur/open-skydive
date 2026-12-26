//! Instant spoken (or typed) control while Open Skydive is working: "stop",
//! "wait", "go ahead", "yes, send it", and the same in Turkish ("dur",
//! "bekle", "devam et", "evet, gönder"). These are recognised on the device and
//! acted on immediately, without a round trip to the model, so they feel as
//! natural as talking to a person. Anything longer ("stop the timer",
//! "wait, use the other file") is not a command and goes to the model as
//! new direction.

use crate::agent::AgentCmd;
use crate::shared::{FeedKind, Shared, Status};
use crossbeam_channel::Sender;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    Stop,
    Pause,
    Resume,
    Yes,
    No,
}

const STOP: &[&str] = &[
    "stop", "stop it", "stop that", "stop now", "cancel", "cancel that", "cancel it",
    "never mind", "nevermind", "forget it", "abort", "quit", "quit it", "enough", "that's enough",
    "thats enough", "halt", "stop working", "stop everything", "kill it", "shut it down",
    // Turkish
    "dur", "durdur", "dursun", "durdur şunu", "her şeyi durdur", "yeter", "bu kadar yeter", "iptal", "iptal et",
    "vazgeç", "vazgeçtim", "boş ver", "boşver",
];
const PAUSE: &[&str] = &[
    "wait", "pause", "hold on", "hold up", "hang on", "one sec", "one second", "one moment",
    "just a sec", "just a second", "wait a sec", "wait a second", "wait a minute", "wait a moment",
    "hold on a sec", "hold on a second", "hang on a sec", "hang on a second", "hold it",
    "give me a sec", "give me a second", "freeze",
    // Turkish
    "bekle", "bekle biraz", "biraz bekle", "bir saniye", "bi saniye", "bir dakika", "bi dakika",
    "bekle bir saniye", "bekle bir dakika", "bir saniye bekle", "bir dakika bekle", "dur bir saniye",
    "dur bir dakika", "duraklat",
    // Speech recognisers write "bir" (one) as a digit.
    "1 saniye", "1 dakika", "bekle 1 saniye", "bekle 1 dakika", "1 saniye bekle", "1 dakika bekle",
    "dur 1 saniye", "dur 1 dakika",
];
const RESUME: &[&str] = &[
    "continue", "go on", "go ahead", "keep going", "carry on", "resume", "proceed", "go",
    "you can continue", "keep at it", "back to it", "all good",
    // Turkish
    "devam", "devam et", "devam edebilirsin", "devam edelim", "sürdür", "kaldığın yerden devam et",
];
const YES: &[&str] = &[
    "yes", "yeah", "yep", "yup", "sure", "do it", "send it", "send", "confirm", "go ahead",
    "yes send it", "yes do it", "approve", "looks good", "that's fine", "thats fine", "correct",
    // Turkish. Not "tamam": like "okay", it is said too easily to approve
    // something that can't be undone.
    "evet", "olur", "onayla", "onaylıyorum", "gönder", "evet gönder", "yap", "evet yap", "aynen", "doğru",
    "tabii", "tabi", "uygun", "devam et",
];
const NO: &[&str] = &[
    "no", "nope", "don't", "dont", "don't send", "dont send", "don't do it", "dont do it",
    "no don't", "no dont", "not yet", "cancel", "stop", "no stop",
    // Turkish
    "hayır", "yok", "yapma", "gönderme", "hayır yapma", "hayır gönderme", "henüz değil", "daha değil", "olmaz",
    "istemiyorum", "iptal", "dur", "hayır dur",
];

/// Words people put around a command that don't change it.
const FILLER: &[&str] = &[
    "ok", "okay", "hey", "um", "uh", "oh", "so", "please", "now", "right", "skydive",
    "open", "actually", "just", "alright", "hmm", "and", "thanks",
    // Turkish
    "tamam", "peki", "lütfen", "şimdi", "ya", "yani", "şey", "hadi", "ve", "artık", "teşekkürler",
];

/// Lowercase, strip punctuation, collapse repeats ("stop stop" → "stop"),
/// and drop filler words at either end.
pub fn normalize(text: &str) -> String {
    // Not `to_lowercase`: "İptal" would come out as "i ptal" (see `text::lower`).
    let cleaned: String = crate::text::lower(text)
        .replace('\u{2019}', "'")
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' || c == ' ' { c } else { ' ' })
        .collect();
    let mut words: Vec<&str> = Vec::new();
    for w in cleaned.split_whitespace() {
        if words.last() != Some(&w) {
            words.push(w);
        }
    }
    let known = |w: &[&str]| {
        let s = w.join(" ");
        [STOP, PAUSE, RESUME, YES, NO].iter().any(|l| crate::text::listed(l, &s))
    };
    while words.len() > 1 && crate::text::listed(FILLER, words[0]) && !known(&words) {
        words.remove(0);
    }
    while words.len() > 1 && crate::text::listed(FILLER, words[words.len() - 1]) && !known(&words) {
        words.pop();
    }
    words.join(" ")
}

/// Whether `word` is a word of a command the app acts on by itself, or
/// close to one: a word of a stop, a pause, a resume, a yes or a no ("go"
/// and "ahead" of "go ahead"), a word that begins as a one-word command
/// does ("durum" and "dur"), or one a letter away from it ("event" and
/// "evet"). Such a word is not given to a recogniser as a word to get
/// right. The written record of what the user says is what approves and
/// what stops, and a name is text that a program may have written. A
/// word in the list draws words that sound like it: with "rebase" in it,
/// "rate limit" was written "rebase". So "evet" in a title could make an
/// unclear word an approval, and "durum" could keep a "dur" from stopping.
pub fn command_word(word: &str) -> bool {
    let word = crate::text::lower(word).replace('\u{2019}', "'");
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    // A word with an ending after an apostrophe is that word too: "Evet'i".
    let stem = word.split('\'').next().unwrap_or(word);
    [STOP, PAUSE, RESUME, YES, NO].iter().flat_map(|list| list.iter()).any(|phrase| {
        let phrase = crate::text::lower(phrase);
        let alone = !phrase.contains(' ') && phrase.chars().count() >= 3;
        phrase.split_whitespace().any(|w| w == word || w == stem) || (alone && (word.starts_with(&phrase) || one_apart(word, &phrase)))
    })
}

/// Whether one letter changed, added or left out makes `a` into `b`.
fn one_apart(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    if long.len() - short.len() > 1 {
        return false;
    }
    let same = short.iter().zip(long.iter()).take_while(|(x, y)| x == y).count();
    if short.len() == long.len() {
        short[same..].iter().skip(1).eq(long[same..].iter().skip(1))
    } else {
        short[same..].iter().eq(long[same + 1..].iter())
    }
}

/// Verbs that ask Open Skydive to do something on the computer.
const ACTION_VERBS: &[&str] = &[
    "open", "launch", "start", "go", "navigate", "visit", "click", "tap", "press", "hit",
    "type", "enter", "search", "google", "find", "look", "browse", "play", "close", "quit",
    "scroll", "select", "copy", "paste", "send", "email", "message", "text", "reply", "book",
    "buy", "order", "download", "upload", "install", "sign", "log", "fill", "submit", "show",
    "switch", "move", "drag", "save", "delete", "remove", "create", "add", "set", "turn",
    "check", "read", "post", "share", "connect", "follow", "like", "comment", "apply", "schedule",
    "call", "join", "mute", "unmute", "minimize", "maximize", "zoom", "refresh", "reload",
    "bookmark", "pin", "rename", "edit", "change", "update", "upgrade", "fix", "run", "watch",
];

/// Words in front of the verb that don't change the request.
const LEAD_IN: &[&str] = &[
    "can", "could", "would", "will", "you", "please", "hey", "ok", "okay", "so", "and", "then",
    "now", "also", "just", "i", "want", "need", "to", "let's", "lets", "go", "ahead", "after",
    "that", "next", "first", "skydive", "um", "uh", "right", "alright", "quickly",
];

/// References to what is on screen.
const SCREEN_WORDS: &[&str] = &[
    "screen", "looking at", "this page", "this tab", "this window", "this site", "this app",
    "this email", "this file", "this document", "on here", "in chrome", "in safari",
    "browser", "my desktop", "this video", "this one",
];

/// Whether a request needs the computer (screen, mouse, keyboard) rather
/// than a text answer. Used to route speech and chat to the right mode.
pub fn wants_computer(text: &str) -> bool {
    // Not `normalize`: that drops "open" as filler around commands.
    let n: String = text
        .to_lowercase()
        .replace('\u{2019}', "'")
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' || c == '.' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if SCREEN_WORDS.iter().any(|w| n.contains(w)) {
        return true;
    }
    let words: Vec<&str> = n.split_whitespace().collect();
    // "go to linkedin": "go" is both a lead-in and a verb.
    if words
        .windows(2)
        .any(|w| w[0] == "go" && matches!(w[1], "to" | "back" | "into" | "onto"))
    {
        return true;
    }
    let verb = words.iter().find(|w| !LEAD_IN.contains(w));
    verb.is_some_and(|v| ACTION_VERBS.contains(v))
}

/// What a short utterance means, given what Open Skydive is doing.
/// `reviewing`: a sensitive action is waiting for approval.
pub fn classify(text: &str, reviewing: bool, paused: bool) -> Option<Intent> {
    let t = normalize(text);
    if t.is_empty() || t.split_whitespace().count() > 5 {
        return None;
    }
    let is = |list: &[&str]| crate::text::listed(list, &t);
    if reviewing {
        if is(NO) {
            return Some(Intent::No);
        }
        if is(YES) {
            return Some(Intent::Yes);
        }
    }
    if is(STOP) {
        return Some(Intent::Stop);
    }
    if is(PAUSE) {
        return Some(Intent::Pause);
    }
    if paused && (is(RESUME) || is(YES)) {
        return Some(Intent::Resume);
    }
    None
}

/// Act on `text` if it is a control command for the current task or reply.
/// Returns true when it was handled (and must not be sent to the model).
pub fn handle(shared: &Shared, agent: &Sender<AgentCmd>, text: &str) -> bool {
    let running = shared.running.load(Ordering::SeqCst);
    let chatting = shared.chatting.load(Ordering::SeqCst);
    if !running && !chatting {
        return false;
    }
    let status = shared.status();
    let reviewing = matches!(status, Status::Review(_));
    let paused = matches!(status, Status::Paused);
    let Some(intent) = classify(text, reviewing, paused) else { return false };
    log::info!("command {intent:?} from {text:?}");
    crate::speech::stop();
    match intent {
        Intent::Stop => {
            shared.request_stop();
            let _ = agent.send(AgentCmd::Stop);
        }
        Intent::Pause if running => {
            shared.voice_paused.store(true, Ordering::SeqCst);
            shared.takeover.store(true, Ordering::SeqCst);
            shared.set_status(Status::Paused);
        }
        Intent::Pause => {
            // A chat reply can't be paused; stop it instead.
            shared.request_stop();
            let _ = agent.send(AgentCmd::Stop);
        }
        Intent::Resume => {
            let _ = agent.send(AgentCmd::Resume);
        }
        Intent::Yes => {
            let _ = agent.send(AgentCmd::ApproveReview);
        }
        Intent::No => {
            let _ = agent.send(AgentCmd::CancelReview);
        }
    }
    shared.push_feed(FeedKind::User, text.trim().to_string());
    shared.repaint();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_of_a_command_or_close_to_one_is_known() {
        for word in ["evet", "Evet", "EVET'i", "İptal", "send", "Send.", "stop", "go", "ahead", "saniye", "don't", "yap", "dur"] {
            assert!(command_word(word), "{word}");
        }
        // One that begins as a one-word command does, or is a letter away from it.
        for word in ["Evetçi", "Gönderim", "Stopwatch", "durum", "sender", "event", "shop", "end", "yapay"] {
            assert!(command_word(word), "{word}");
        }
        // Words of names. A command of two letters counts only as itself.
        for word in ["rate", "limit", "login", "API", "shop-app", "Kubernetes", "notes", "backend", "security", "Redis", "OAuth", "retry", "cache", "golang"] {
            assert!(!command_word(word), "{word}");
        }
        assert!(one_apart("evet", "event") && one_apart("send", "end") && one_apart("stop", "shop") && one_apart("dur", "dur"));
        assert!(!one_apart("evet", "events") && !one_apart("stop", "post") && !one_apart("rate", "limit"));
    }

    #[test]
    fn natural_stops() {
        for s in ["Stop.", "stop stop stop", "Okay, stop!", "Never mind.", "hey stop please", "Cancel that.", "Stop it now"] {
            assert_eq!(classify(s, false, false), Some(Intent::Stop), "{s}");
        }
    }

    #[test]
    fn pauses_and_resumes() {
        assert_eq!(classify("Wait, wait.", false, false), Some(Intent::Pause));
        assert_eq!(classify("Hold on a sec", false, false), Some(Intent::Pause));
        assert_eq!(classify("hang on", false, false), Some(Intent::Pause));
        assert_eq!(classify("Okay, go ahead.", false, true), Some(Intent::Resume));
        assert_eq!(classify("go ahead", false, false), None); // not paused: not a command
        assert_eq!(classify("All good", false, true), Some(Intent::Resume));
    }

    #[test]
    fn reviews() {
        assert_eq!(classify("Yes, send it.", true, false), Some(Intent::Yes));
        assert_eq!(classify("No, don\u{2019}t.", true, false), Some(Intent::No));
        assert_eq!(classify("stop", true, false), Some(Intent::No));
        assert_eq!(classify("yes", false, false), None);
    }

    #[test]
    fn real_requests_are_not_commands() {
        for s in [
            "stop the timer",
            "wait for the page to load then click login",
            "cancel my 3pm meeting",
            "open safari",
            "Open Skydive",
        ] {
            assert_eq!(classify(s, false, false), None, "{s}");
        }
    }

    #[test]
    fn turkish_stops() {
        for s in ["Dur.", "dur dur dur", "Tamam, dur!", "DUR", "Hadi dur artık", "İptal.", "İPTAL ET", "Vazgeç", "Yeter", "Boş ver", "Durdur şunu"] {
            assert_eq!(classify(s, false, false), Some(Intent::Stop), "{s}");
        }
    }

    #[test]
    fn turkish_pauses_and_resumes() {
        for s in ["Bekle.", "Bekle, bekle", "Bir saniye", "bi dakika", "Dur bir saniye", "Biraz bekle", "1 saniye."] {
            assert_eq!(classify(s, false, false), Some(Intent::Pause), "{s}");
        }
        assert_eq!(classify("Devam et.", false, true), Some(Intent::Resume));
        assert_eq!(classify("Tamam, devam", false, true), Some(Intent::Resume));
        assert_eq!(classify("devam et", false, false), None); // not paused: not a command
    }

    #[test]
    fn turkish_reviews() {
        assert_eq!(classify("Evet, gönder.", true, false), Some(Intent::Yes));
        assert_eq!(classify("Onayla", true, false), Some(Intent::Yes));
        assert_eq!(classify("Hayır.", true, false), Some(Intent::No));
        assert_eq!(classify("HAYIR", true, false), Some(Intent::No));
        assert_eq!(classify("Yapma", true, false), Some(Intent::No));
        assert_eq!(classify("dur", true, false), Some(Intent::No));
        assert_eq!(classify("evet", false, false), None);
        // "Tamam" is "okay": too easily said to approve something that can't be undone.
        assert_eq!(classify("Tamam", true, false), None);
    }

    #[test]
    fn real_turkish_requests_are_not_commands() {
        for s in [
            "zamanlayıcıyı durdur",
            "saat üçteki toplantımı iptal et",
            "sayfa yüklenene kadar bekle sonra giriş yap",
            "Safari'yi aç",
            "durak listesini göster",
        ] {
            assert_eq!(classify(s, false, false), None, "{s}");
        }
    }

    #[test]
    fn routes_actions_to_computer() {
        assert!(wants_computer("Open Chrome"));
        assert!(wants_computer("and then open LinkedIn"));
        assert!(wants_computer("can you go to linkedin.com"));
        assert!(wants_computer("What am I looking at?"));
        assert!(wants_computer("please search for flights to Tokyo"));
        assert!(!wants_computer("what's the capital of France"));
        assert!(!wants_computer("tell me a joke"));
        assert!(!wants_computer("how are you doing today"));
    }
}
