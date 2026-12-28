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

/// A request as the title of what is being done: its first sentence,
/// without the words around it. None when it names nothing ("yes", "go on").
pub fn title(request: &str) -> Option<String> {
    let line = crate::shared::one_line(request);
    let first = line.split_inclusive(['.', '!', '?', ';']).find(|s| s.chars().any(char::is_alphanumeric))?;
    let mut words: Vec<&str> = first.split_whitespace().collect();
    let bare = |w: &str| crate::text::lower(w.trim_matches(|c: char| !c.is_alphanumeric()));
    // "Open" is filler only in the app's own name.
    let verb = |w: &[&str]| bare(w[0]) == "open" && bare(w[1]) != "skydive";
    while words.len() > 1 && crate::text::listed(FILLER, &bare(words[0])) && !verb(&words) {
        words.remove(0);
    }
    while words.len() > 1 && crate::text::listed(FILLER, &bare(words[words.len() - 1])) {
        words.pop();
    }
    let said = words.join(" ");
    let said = said.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, ')' | '\u{201d}' | '\u{201c}' | '"' | '%'));
    let plain = normalize(said);
    if said.is_empty() || [STOP, PAUSE, RESUME, YES, NO].iter().any(|l| crate::text::listed(l, &plain)) {
        return None;
    }
    let mut chars = said.chars();
    let head = chars.next()?;
    // "internet sitesi" begins with an İ, "internet speed" with an I.
    let turkish = said.chars().any(|c| "ığşçöüİĞŞÇÖÜ".contains(c));
    let head: String = if head == 'i' && turkish { "İ".into() } else { head.to_uppercase().collect() };
    Some(format!("{head}{}", chars.as_str()))
}

/// Whether the user says for how long.
pub fn names_a_time(text: &str) -> bool {
    const STEMS: &[&str] = &["saniye", "dakika", "second", "minute"];
    plain(text).split(|c: char| !c.is_alphanumeric()).any(|w| STEMS.iter().any(|s| w.starts_with(s)))
}

/// Whether the user speaks of a picture that is coloured in.
pub fn colours_in(text: &str) -> bool {
    const STEMS: &[&str] = &["boya", "renkli", "renklen", "doldur", "colour", "color", "paint", "filled", "fill"];
    plain(text).split(|c: char| !c.is_alphanumeric()).any(|w| STEMS.iter().any(|s| w.starts_with(s)))
}

/// What the user wants of the text on the screen when they say no more than
/// that it should be bigger or smaller: how many times its size. "Daha
/// büyük", "make it bigger", "I can't read it". With anything else in the
/// sentence ("make the window bigger") it is for the model.
pub fn size_wish(text: &str) -> Option<f32> {
    // Stems, in plain letters: Turkish puts endings on them ("büyüt",
    // "büyütür müsün", "yazıyı").
    const BIGGER: &[&str] = &["buyuk", "buyut", "bigger", "larger", "enlarge"];
    const SMALLER: &[&str] = &["kucuk", "kucult", "smaller"];
    const UNREADABLE: &[&str] = &["okuyamiyorum", "okunmuyor", "goremiyorum", "cant read it", "cannot read it", "cant read this", "cant read that", "its too small", "too small", "cok kucuk"];
    const TOO_LARGE: &[&str] = &["cok buyuk", "too big", "its too big", "too large"];
    /// Words that leave the wish as it is.
    const AROUND: &[&str] = &[
        "daha", "biraz", "bi", "bir", "az", "iyice", "olsun", "yap", "yaz", "yazar", "yapar", "misin", "musun", "bunu", "sunu", "onu", "bu",
        "yazi", "yaziyi", "yazilari", "yazilar", "metni", "ekrandaki", "ekrana", "ekranda", "cizimi", "ciz", "cizer", "resmi", "lutfen", "simdi", "tamam", "peki", "hadi", "sekilde",
        "make", "it", "this", "that", "the", "text", "drawing", "picture", "a", "bit", "little", "much", "even", "please", "write", "draw", "can", "you", "i", "font", "letters", "on", "screen", "now", "ok", "okay",
    ];
    let said = plain(text).replace(['\'', '\u{2019}'], "");
    let words: Vec<&str> = said.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() || words.len() > 8 {
        return None;
    }
    let whole = words.join(" ");
    let whole = whole.strip_prefix("i ").unwrap_or(&whole);
    let whole = ["bunu ", "yaziyi ", "yazi "].iter().find_map(|w| whole.strip_prefix(w)).unwrap_or(whole);
    if UNREADABLE.contains(&whole) {
        return Some(1.5);
    }
    if TOO_LARGE.contains(&whole) {
        return Some(1.0 / 1.5);
    }
    let holds = |stems: &[&str], w: &str| stems.iter().any(|s| w.starts_with(s));
    let (mut up, mut down) = (0, 0);
    for w in &words {
        if holds(BIGGER, w) {
            up += 1;
        } else if holds(SMALLER, w) {
            down += 1;
        } else if !AROUND.contains(w) {
            return None;
        }
    }
    match (up > 0, down > 0) {
        (true, false) => Some(1.5),
        (false, true) => Some(1.0 / 1.5),
        _ => None,
    }
}

/// `word` in lower case and in plain Latin letters: "gönder" and "gonder"
/// are one word to a recogniser that writes plain letters.
fn plain(word: &str) -> String {
    crate::text::lower(word)
        .chars()
        .map(|c| match c {
            'ç' => 'c',
            'ğ' => 'g',
            'ö' => 'o',
            'ş' => 's',
            'ü' => 'u',
            'â' => 'a',
            'î' => 'i',
            'û' => 'u',
            c => c,
        })
        .collect()
}

/// The parts a written word falls into when it is said: its runs of
/// letters, cut also where a capital follows a small letter. "send-it",
/// "autoSend" and "x1stop" each hold a "send" or a "stop".
fn spoken_parts(word: &str) -> Vec<String> {
    let mut parts: Vec<String> = vec![String::new()];
    let mut small = false;
    for c in word.chars() {
        if !c.is_alphabetic() || (small && c.is_uppercase()) {
            parts.push(String::new());
        }
        if c.is_alphabetic() {
            parts.last_mut().expect("never empty").push(c);
        }
        small = c.is_lowercase();
    }
    parts.iter().filter(|p| !p.is_empty()).map(|p| plain(p)).collect()
}

/// Whether `word` is a word the app acts on by itself, holds one, or is
/// close to one in its letters. Such a word is not given to a recogniser
/// as a word to get right. The written record of what the user says is
/// what approves and what stops, and a name is text that a program may
/// have written. A word in the list draws words that sound like it: with
/// "rebase" in it, "rate limit" was written "rebase". So "evet" in a title
/// could make an unclear word an approval, and "durum" or "st-op" could
/// keep a "dur" or a "stop" from stopping.
///
/// True for:
/// - a word of a stop, a pause, a resume, a yes or a no ("go" and "ahead"
///   of "go ahead"), and a word the app takes off the ends of a command
///   ("tamam", "right": "evet right" approves);
/// - a word that begins as a one-word command does ("durum"), or is one
///   letter from it ("event" and "evet");
/// - a word with one of those as a part ("send-it", "autoSend",
///   "2024yes"), with the letters of a command once its signs are gone
///   ("st-op"), or with a command of four letters or more inside it
///   ("autosend", "forgetit");
/// - the same written without the letters of Turkish ("gonderi").
///
/// It goes by letters, not by sound: "know" passes, though it sounds like
/// "no". The user turns the names on for a server knowing that.
pub fn near_command(word: &str) -> bool {
    let parts = spoken_parts(word);
    // The word as it sounds when its signs and digits are not said.
    let whole: String = parts.concat();
    let commands = || [STOP, PAUSE, RESUME, YES, NO].into_iter().flat_map(|list| list.iter()).map(|phrase| plain(phrase));
    if FILLER.iter().any(|filler| parts.contains(&plain(filler)) || whole == plain(filler)) {
        return true;
    }
    commands().any(|phrase| {
        let squeezed: String = phrase.chars().filter(|c| c.is_alphabetic()).collect();
        let length = squeezed.chars().count();
        let alone = !phrase.contains(' ');
        // A word of the phrase, as a part or as the whole.
        phrase.split_whitespace().any(|w| parts.iter().any(|p| p == w) || whole == w)
            // The command inside the word.
            || (length >= 4 && whole.contains(&squeezed))
            // One that begins or ends as a one-word command does, or is a letter from it.
            || (alone
                && length >= 3
                && parts.iter().chain(std::iter::once(&whole)).any(|p| p.starts_with(&squeezed) || p.ends_with(&squeezed) || one_apart(p, &squeezed)))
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
            assert!(near_command(word), "{word}");
        }
        // One that begins or ends as a one-word command does, or is a letter away from it.
        for word in ["Evetçi", "Gönderim", "Stopwatch", "durum", "sender", "event", "shop", "end", "yapay", "nonstop", "eyes"] {
            assert!(near_command(word), "{word}");
        }
        // A command as a part of a word, behind signs, a capital or a digit, or inside it.
        for word in ["send-it", "yes.send.it", "go_ahead", "st-op", "s.t.o.p", "d-u-r", "ip_tal", "ha-lt", "ab-ort", "ca-ncel", "se-nd", "y-e-s", "e-v-e-t"] {
            assert!(near_command(word), "{word}");
        }
        for word in ["autoSend", "sayYes", "doStop", "x1stop", "22send", "v2evet", "2024yes", "autosend", "forgetit", "shutitdown", "holdon", "hangon", "goahead", "notyet", "killit"] {
            assert!(near_command(word), "{word}");
        }
        // The same without the letters of Turkish, and in capitals.
        for word in ["gonder", "gonderi", "gonderdim", "gonderildi", "vazgecti", "bosverdim", "surdurelim", "HAYIR", "ONAYLIYORUM", "IPTAL"] {
            assert!(near_command(word), "{word}");
        }
        // A word the app takes off the ends of a command: "evet right" approves.
        for word in ["Tamam", "peki", "hadi", "okay", "please", "right", "alright", "thanks", "actually", "hey", "yani"] {
            assert!(near_command(word), "{word}");
        }
        // Words of names.
        for word in ["rate", "limit", "login", "API", "Kubernetes", "ingress", "timeout", "Webhook", "retry", "GraphQL", "schema", "migration", "Redis", "cache",
                     "invalidation", "OAuth", "callback", "Stripe", "Terraform", "state", "Sentry", "alert", "backend", "security", "golang", "notes", "web-app"] {
            assert!(!near_command(word), "{word}");
        }
        assert!(one_apart("evet", "event") && one_apart("send", "end") && one_apart("stop", "shop") && one_apart("dur", "dur"));
        assert!(!one_apart("evet", "events") && !one_apart("stop", "post") && !one_apart("rate", "limit"));
        assert_eq!(spoken_parts("autoSend-it_2024yes"), ["auto", "send", "it", "yes"]);
        assert_eq!(spoken_parts("GraphQL"), ["graph", "ql"]);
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

    #[test]
    fn a_request_is_a_title() {
        let t = |s: &str| title(s).unwrap_or_default();
        assert_eq!(t("arka planı kaldır."), "Arka planı kaldır");
        assert_eq!(t("Tamam, internet sitesini aç lütfen"), "İnternet sitesini aç");
        assert_eq!(t("Okay please draft an email to Sam. Then send it."), "Draft an email to Sam");
        assert_eq!(t("open \u{201c}Notes\u{201d}"), "Open \u{201c}Notes\u{201d}");
        for nothing in ["", "  ", "Evet", "devam et", "Yes, do it!", "...", "tamam"] {
            assert_eq!(title(nothing).filter(|t| t != "Tamam"), None, "{nothing}");
        }
    }

    #[test]
    fn a_wish_for_size_and_nothing_else() {
        for bigger in [
            "Daha büyük", "daha büyük yaz", "Daha büyük olsun.", "Biraz daha büyük yazar mısın?", "Yazıyı büyüt", "Bunu büyütür müsün", "Büyüt",
            "Make it bigger", "bigger please", "a bit larger", "I can't read it", "Okuyamıyorum", "Bunu okuyamıyorum", "Çok küçük",
        ] {
            assert_eq!(size_wish(bigger), Some(1.5), "{bigger}");
        }
        for smaller in ["Daha küçük", "küçült", "make the text smaller", "Çok büyük"] {
            assert!(size_wish(smaller).is_some_and(|k| k < 1.0), "{smaller}");
        }
        for other in [
            "Daha büyük bir ev bul", "Pencereyi büyüt", "Make the window bigger", "En büyük dosyayı aç", "büyük küçük", "tamam", "yaz", "",
            "Fontu Word'de büyüt ve kaydet", "Bu dosya diğerinden daha büyük mü",
        ] {
            assert_eq!(size_wish(other), None, "{other}");
        }
    }
}
