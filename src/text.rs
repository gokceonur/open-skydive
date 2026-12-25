//! Comparing labels and spoken words in a way that also works for Turkish.

/// Lowercase for comparing a label or a spoken phrase with a word list.
///
/// Rust lowercases without a locale. Turkish "İ" then becomes "i" followed
/// by a combining dot, and "I" becomes "i" where Turkish writes "ı". So
/// "SİL" does not equal "sil", and "SATIN AL" does not equal "satın al".
/// This drops the combining dot and reads "ı" as "i". Call it on both
/// sides of a comparison.
pub fn lower(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| *c != '\u{307}')
        .map(|c| if c == 'ı' { 'i' } else { c })
        .collect()
}

/// Whether `word` (already passed through [`lower`]) is in `list`.
pub fn listed(list: &[&str], word: &str) -> bool {
    list.iter().any(|w| lower(w) == word)
}

/// Whether `hay` (already passed through [`lower`]) contains one of `list`.
pub fn contains_any(list: &[&str], hay: &str) -> bool {
    list.iter().any(|p| hay.contains(&lower(p)))
}

/// File endings that are written after a dot when a name is said.
const ENDINGS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "py", "md", "json", "toml", "yaml", "yml", "html", "css", "swift", "kt", "go", "sh",
    "txt", "pdf", "png", "jpg", "csv", "sql", "xml", "lock",
];

/// A token as (what is said, what hangs on it): "ts'deki" is ("ts", "'deki").
fn parts(token: &str) -> (&str, &str) {
    let end = token.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').unwrap_or(token.len());
    token.split_at(end)
}

fn is_dot(token: &str) -> bool {
    matches!(lower(token).as_str(), "nokta" | "dot")
}

/// How many tokens from `at` on are a slash that was said: "slash", "bölü"
/// or "eğik çizgi". 0 when none is.
fn slash(tokens: &[String], at: usize) -> usize {
    match tokens.get(at).map(|t| lower(t)).as_deref() {
        Some("slash") | Some("bölü") => 1,
        Some("eğik") if tokens.get(at + 1).is_some_and(|t| lower(t) == "çizgi") => 2,
        _ => 0,
    }
}

/// The file ending that begins at `at`, and how many tokens it takes: "rs",
/// or its letters said one by one, "r s". What hangs on the last token
/// comes back too.
fn ending(tokens: &[String], at: usize) -> Option<(String, String, usize)> {
    // The letters one by one first: "t s x" is tsx, not ts and an x.
    for count in [3, 2] {
        let Some(said) = tokens.get(at..at + count) else { continue };
        let (last, hangs) = parts(&said[count - 1]);
        let single = |t: &str| t.chars().count() == 1 && t.chars().all(char::is_alphabetic);
        if said[..count - 1].iter().all(|t| single(t)) && single(last) {
            let joined = lower(&(said[..count - 1].concat() + last));
            if ENDINGS.contains(&joined.as_str()) {
                return Some((joined, hangs.to_string(), count));
            }
        }
    }
    let (word, hangs) = parts(tokens.get(at)?);
    let word = lower(word);
    ENDINGS.contains(&word.as_str()).then(|| (word, hangs.to_string(), 1))
}

/// Numbers below a hundred as Turkish says them, in the form [`lower`] gives.
const ONES: &[&str] = &["sifir", "bir", "iki", "üç", "dört", "beş", "alti", "yedi", "sekiz", "dokuz"];
const TENS: &[&str] = &["on", "yirmi", "otuz", "kirk", "elli", "altmiş", "yetmiş", "seksen", "doksan"];

/// A word as a number word is compared: in the form [`lower`] gives. A word
/// written with "i" where the Turkish number has "ı" is none: "Kirk" is a
/// name, and "kırk" is 40.
fn spoken(word: &str) -> String {
    let low = lower(word);
    let canon = match low.as_str() {
        "kirk" => "kırk",
        "alti" => "altı",
        "altmiş" => "altmış",
        "sifir" => "sıfır",
        _ => return low,
    };
    // Lower case as Turkish has it: "I" is "ı", and "İ" is "i".
    let turkish: String = word
        .chars()
        .flat_map(|c| match c {
            'I' => vec!['ı'],
            'İ' => vec!['i'],
            c => c.to_lowercase().collect(),
        })
        .collect();
    if turkish == canon { low } else { format!("\u{0}{low}") }
}

/// The number that begins at `at`: its digits, what hangs on its last
/// token, how many tokens it takes, and whether it was said in words
/// ("on beş") and not written in digits. A number in words can be of any
/// size, "yüz yirmi yedi", and have zeros in front, "sıfır dört" for 04.
fn number(tokens: &[String], at: usize) -> Option<(String, String, usize, bool)> {
    let token = tokens.get(at)?;
    if token.starts_with(|c: char| c.is_ascii_digit()) {
        let end = token.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(token.len());
        let digits = token[..end].trim_end_matches('.');
        return Some((digits.to_string(), token[digits.len()..].to_string(), 1, false));
    }
    // The words up to the first one with something hanging on it.
    let mut said = Vec::new();
    for token in &tokens[at..] {
        let (word, hangs) = parts(token);
        said.push(spoken(word));
        if !hangs.is_empty() {
            break;
        }
    }
    let words: Vec<&str> = said.iter().map(String::as_str).collect();
    let zeros = words.iter().take_while(|word| **word == "sifir").count();
    let (value, taken) = said_number(&words, zeros);
    let count = zeros + taken;
    if count == 0 {
        return None;
    }
    let digits = "0".repeat(zeros) + &if taken > 0 { value.to_string() } else { String::new() };
    Some((digits, parts(&tokens[at + count - 1]).1.to_string(), count, true))
}

/// Numbers with a said dot between them, from `at` on, as one written
/// number and the tokens it takes: "4 nokta 18 nokta 2" is ("4.18.2", 5).
/// Numbers said in words are joined only when there are three or more of
/// them, as in a version: "iki nokta beş" alone may be anything.
fn dotted(tokens: &[String], at: usize) -> Option<(String, usize)> {
    let (mut joined, mut hangs, mut count, mut words) = number(tokens, at)?;
    let mut dots = 0;
    while hangs.is_empty() && tokens.get(at + count).is_some_and(|t| is_dot(t)) {
        let Some((next, next_hangs, taken, in_words)) = number(tokens, at + count + 1) else { break };
        joined = format!("{joined}.{next}");
        hangs = next_hangs;
        count += 1 + taken;
        words |= in_words;
        dots += 1;
    }
    (dots >= if words { 2 } else { 1 }).then(|| (joined + &hangs, count))
}

/// A number written in digits with a said comma and its fraction, from
/// `at` on, as one written number and the tokens it takes: "1 virgül 4"
/// is ("1,4", 3). The fraction may be said in words: "0 virgül altı".
fn with_comma(tokens: &[String], at: usize) -> Option<(String, usize)> {
    let (whole, hangs, count, words) = number(tokens, at)?;
    if words || !hangs.is_empty() || whole.contains('.') || tokens.get(at + count).map(|t| lower(t)).as_deref() != Some("virgül") {
        return None;
    }
    let (fraction, hangs, taken, _) = number(tokens, at + count + 1)?;
    (!fraction.contains('.')).then(|| (format!("{whole},{fraction}{hangs}"), count + 1 + taken))
}

/// A number below a hundred that begins at `at`, as (value, words taken):
/// "kırk", "on dört", "yedi". (0, 0) when none begins there. The words are
/// in the form [`lower`] gives.
fn below_hundred(words: &[&str], at: usize) -> (u64, usize) {
    let place = |list: &[&str], word: Option<&&str>| word.and_then(|w| list.iter().position(|l| l == w));
    if let Some(tens) = place(TENS, words.get(at)) {
        return match place(ONES, words.get(at + 1)).filter(|ones| *ones > 0) {
            Some(ones) => ((tens as u64 + 1) * 10 + ones as u64, 2),
            None => ((tens as u64 + 1) * 10, 1),
        };
    }
    match place(ONES, words.get(at)).filter(|ones| *ones > 0) {
        Some(ones) => (ones as u64, 1),
        None => (0, 0),
    }
}

/// The same for a number below a thousand: "iki yüz kırk", "yüz".
fn below_thousand(words: &[&str], at: usize) -> (u64, usize) {
    let ones = |word: Option<&&str>| word.and_then(|w| ONES.iter().position(|l| l == w));
    let (value, taken) = if words.get(at) == Some(&"yüz") {
        (100, 1)
    } else if words.get(at + 1) == Some(&"yüz")
        && let Some(hundreds) = ones(words.get(at)).filter(|n| *n > 1)
    {
        (hundreds as u64 * 100, 2)
    } else {
        (0, 0)
    };
    let (more, further) = below_hundred(words, at + taken);
    // "üç yüz dört yüz": after a round hundred, a count that stands
    // before "yüz" begins the next number. Not before "yüzde", which is
    // the percent of what follows, and not "doksan beş yüz yirmi", which
    // is 95 and 120.
    let counts = taken > 0 && further == 1 && ONES.contains(&words[at + taken]);
    if counts && words.get(at + taken + 1).is_some_and(|next| next.starts_with("yüz") && *next != "yüzde") {
        return (value, taken);
    }
    (value + more, taken + further)
}

/// The one number that begins at `at`, as Turkish builds it: millions,
/// thousands, the rest. "on dört otuz yedi" is 14 and then 37, two
/// numbers, and not the sum of four words. (0, 0) when none begins there.
fn said_number(words: &[&str], at: usize) -> (u64, usize) {
    if words.get(at) == Some(&"sifir") {
        return (0, 1);
    }
    let (mut value, mut taken) = (0, 0);
    for (name, size) in [("milyon", 1_000_000), ("bin", 1_000)] {
        let (part, further) = below_thousand(words, at + taken);
        // "bin" alone is a thousand; "milyon" needs its count.
        if words.get(at + taken + further) == Some(&name) && (further > 0 || name == "bin") {
            value += part.max(1) * size;
            taken += further + 1;
        }
    }
    let (part, further) = below_thousand(words, at + taken);
    // "iki bin üç bin lira": the "üç" counts the thousands of the next
    // number. Not so in "bin dokuz yüz yirmi bin seksen", which is 1920
    // and 1080: there the second "bin" has a rest of its own.
    if taken > 0 && further > 0 {
        let after = at + taken + further;
        let big = words.get(after).is_some_and(|next| next.starts_with("bin") || next.starts_with("milyon"));
        if big && below_thousand(words, after + 1).1 == 0 {
            return (value, taken);
        }
    }
    (value + part, taken + further)
}

/// Whether `next` is a number word with an ending on it that carries on
/// `number`, the words of a number: "beşte" after "kırk", "elliye" after
/// "iki yüz". All are in the form [`lower`] gives.
fn goes_on(number: &[&str], next: &str) -> bool {
    let begins = |stems: &[&str]| stems.iter().any(|stem| next.len() > stem.len() && next.starts_with(stem));
    // "dört" is "dörd" before a vowel: "dörde", "dördüncü".
    let ones = || begins(&ONES[1..]) || begins(&["dörd"]);
    let Some((last, before)) = number.split_last() else { return false };
    match *last {
        "yüz" => begins(TENS) || ones(),
        "bin" | "milyon" => begins(&["yüz"]) || begins(TENS) || ones(),
        _ if TENS.contains(last) => ones(),
        // "iki yüze": only a count of hundreds goes on, and the "iki" of
        // "kırk iki" is not one.
        _ => before.last().is_none_or(|word| matches!(*word, "bin" | "milyon")) && begins(&["yüz"]),
    }
}

/// Endings that hang on a number word, in the form [`lower`] gives:
/// "otuzda", "beşinci", "ikişer".
const NUMBER_ENDINGS: &[&str] = &[
    "de", "da", "te", "ta", "den", "dan", "ten", "tan", "e", "a", "ye", "ya", "i", "u", "ü", "yi", "yu", "yü", "in", "un",
    "ün", "nin", "nun", "nün", "inci", "uncu", "üncü", "nci", "ncu", "ncü", "er", "ar", "şer", "şar", "le", "la", "yle",
    "yla", "lik", "luk", "lük", "li", "lu", "lü", "si", "su", "sü", "ler", "lar", "deki", "daki", "teki", "taki", "di",
    "du", "dü", "ti", "tu", "tü", "ydi", "ydu", "ydü", "dir", "dur", "dür", "tir", "tur", "tür", "lerde", "larda",
    "lerden", "lardan", "lere", "lara", "leri", "lari", "ine", "ina", "une", "una", "üne", "inde", "inda", "unda", "ünde",
    "inden", "indan", "undan", "ünden", "incisi", "uncusu", "üncüsü", "ncisi", "ncusu", "ncüsü",
];

/// Whether `word` is a number below a hundred with an ending on it:
/// "otuzda", "dörde". Such a word is not read as a number here. "onay" is
/// none: what follows its "on" is no ending.
fn with_ending(word: &str) -> bool {
    let stems = ONES[1..].iter().chain(TENS).chain(&["dörd"]);
    // "buçukta": the half of a time, with its ending.
    word.strip_prefix("buçuk").is_some_and(|rest| !rest.is_empty())
        || stems.into_iter().any(|stem| word.strip_prefix(stem).is_some_and(|rest| NUMBER_ENDINGS.contains(&rest)))
}

/// What a number and a half is counted in: "üç buçuk saat", "iki buçuk
/// katı". In the form [`lower`] gives.
const UNITS: &[&str] = &[
    "saat", "dakika", "saniye", "gün", "hafta", "ay", "yil", "sene", "kat", "milyon", "milyar", "bin", "lira", "tl",
    "dolar", "euro", "avro", "metre", "kilometre", "km", "santim", "cm", "kilo", "kg", "gram", "litre", "puan", "derece",
    "yaş", "kişi", "porsiyon", "misli", "gb", "mb", "kb", "tb", "bayt", "kilobayt", "megabayt", "gigabayt", "terabayt",
    "milisaniye", "ms", "piksel", "px", "inç",
];

fn is_unit(word: &str) -> bool {
    UNITS.iter().any(|unit| word.strip_prefix(unit).is_some_and(|rest| rest.is_empty() || NUMBER_ENDINGS.contains(&rest)))
}

/// Whether `word`, in the form [`lower`] gives, is a word a number is said
/// with.
fn is_number_word(word: &str) -> bool {
    ONES.contains(&word) || TENS.contains(&word) || matches!(word, "yüz" | "bin" | "milyon" | "buçuk" | "virgül" | "nokta" | "dot")
}

/// Whether `word` may still become a word a number is said with, or go on
/// from one: "be" on its way to "beş", "beşt" on its way to "beşte".
fn number_like(word: &str) -> bool {
    let stems = ONES.iter().chain(TENS).chain(&["yüz", "bin", "milyon", "buçuk", "virgül", "nokta", "dot", "dörd"]);
    stems.into_iter().any(|stem| stem.starts_with(word) || word.starts_with(stem))
}

/// Words that show a line to be English. None of them is a Turkish word.
const ENGLISH: &[&str] = &[
    "the", "is", "are", "of", "to", "and", "your", "this", "that", "for", "with", "was", "have", "not", "you", "we", "from",
    "by", "in",
];

/// Whether a line is English. Its "on" and "bin" are then no numbers:
/// "the recycle bin on the desktop". A line with a letter that only
/// Turkish has is Turkish, whatever English words it quotes.
fn is_english(tokens: &[String]) -> bool {
    let turkish = tokens.iter().any(|token| token.contains(['ç', 'ğ', 'ı', 'ö', 'ş', 'ü', 'Ç', 'Ğ', 'İ', 'Ö', 'Ş', 'Ü']));
    !turkish && tokens.iter().filter(|token| ENGLISH.contains(&parts(token).0.to_ascii_lowercase().as_str())).count() >= 2
}

/// The ordinals as Turkish says them, each with the number word it is made
/// of. Both in the form [`lower`] gives.
const ORDINALS: &[(&str, &str)] = &[
    ("birinci", "bir"),
    ("ikinci", "iki"),
    ("üçüncü", "üç"),
    ("dördüncü", "dört"),
    ("beşinci", "beş"),
    ("altinci", "alti"),
    ("yedinci", "yedi"),
    ("sekizinci", "sekiz"),
    ("dokuzuncu", "dokuz"),
    ("onuncu", "on"),
    ("yirminci", "yirmi"),
    ("otuzuncu", "otuz"),
    ("kirkinci", "kirk"),
    ("ellinci", "elli"),
    ("altmişinci", "altmiş"),
    ("yetmişinci", "yetmiş"),
    ("sekseninci", "seksen"),
    ("doksaninci", "doksan"),
    ("yüzüncü", "yüz"),
    ("bininci", "bin"),
];

/// The number that an ordinal at the start of `words` says, and the place
/// of its last word: "kırk ikinci" is (42, 1). None when no ordinal begins
/// there, and for a small one of one word: "ikinci seçenek" is how one
/// writes.
fn ordinal(words: &[&str]) -> Option<(u64, usize)> {
    let place = words.iter().position(|word| ORDINALS.iter().any(|(ordinal, _)| ordinal == word))?;
    let made_of = ORDINALS.iter().find(|(ordinal, _)| *ordinal == words[place])?.1;
    if place == 0 && (ONES.contains(&made_of) || made_of == "on") {
        return None;
    }
    let mut number = words[..place].to_vec();
    number.push(made_of);
    let (value, taken) = said_number(&number, 0);
    (taken == number.len()).then_some((value, place))
}

/// A number in digits as Turkish writes it: a dot between the thousands
/// from ten thousand on, "12.500". Below that none, so "2025" stays the
/// year that it may be.
fn grouped(value: u64) -> String {
    let digits = value.to_string();
    if digits.len() < 5 {
        return digits;
    }
    let mut out = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            out.push('.');
        }
        out.push(digit);
    }
    out
}

/// The tokens with the numbers they say in Turkish words written in
/// digits: "dokuz bin iki yüz kırk" is "9240", "yirmi dört Ocak iki bin
/// yirmi beş" is "24 Ocak 2025", "yüzde iki buçuk" is "yüzde 2,5",
/// "doksan dokuz virgül dokuz" is "99,9" and "kırk ikinci satır" is "42.
/// satır".
///
/// A number stays in words where digits would be wrong or half:
/// - one small word ("iki dosya", and "bir", which is mostly the article),
///   and a word that is also an everyday one: "on" (and English "on"),
///   "yüz", "bin", also with "bir" after it ("ön yüz bir uygulama");
/// - a number that goes on in a word with an ending ("kırk beşte"), or
///   that has a small number right after it ("yirmi dört yedi");
/// - what follows digits of the transcript's own ("9 bin iki yüz");
/// - a time: "dokuz buçuk gibi" is half past nine, and no 9,5.
///
/// `open` says that the line is still being said. Its last word may then
/// be half a word, and the next one may carry a number on: "dokuz bin" is
/// not yet 9000. Such a number waits, in words, until the number words
/// after it end at a whole word, or a mark closes it.
fn in_digits(tokens: Vec<String>, open: bool) -> Vec<String> {
    // What opens before a token, in bytes: the quote of "\"yüz yirmi üç".
    let opens: Vec<usize> =
        tokens.iter().map(|token| token.len() - token.trim_start_matches(['"', '“', '‘', '\'', '(', '«', '[']).len()).collect();
    let said: Vec<(String, String)> = tokens
        .iter()
        .zip(&opens)
        .map(|(token, open)| {
            let token = &token[*open..];
            let (word, hangs) = parts(token);
            // A mark or an ending may hang on a number: "kırk,", "yetmiş'i".
            // "kırk.rs" and "kırk/elli" are names, and no number at all.
            let name = hangs.chars().any(char::is_alphanumeric) && !hangs.starts_with(['\'', '’']);
            if name { (lower(token), String::new()) } else { (spoken(word), hangs.to_string()) }
        })
        .collect();
    // The words from `from` up to the first one with something hanging on
    // it, or before the next one that something opens before. A number
    // ends there: "kırk, sekiz" is two numbers, and so is "kırk (sekiz".
    let run = |from: usize| -> Vec<&str> {
        let hangs = (from..said.len()).find(|i| !said[*i].1.is_empty()).map_or(said.len(), |i| i + 1);
        let opened = (from + 1..said.len()).find(|i| opens[*i] > 0).unwrap_or(said.len());
        let limit = hangs.min(opened);
        said.get(from..limit).unwrap_or_default().iter().map(|(word, _)| word.as_str()).collect()
    };
    let small = |words: &[&str]| words.len() == 1 && !(TENS.contains(&words[0]) && words[0] != "on");
    // After "yüz" and "bin" alone, "bir" is mostly the article.
    let everyday = |words: &[&str]| matches!(words, ["yüz" | "bin", "bir"]);
    // Whether the numbers said after `number`, which ends before the token
    // `from`, run into a word that is not read as a number: "on dört otuz
    // yedide" is a time, and "14 otuz yedide" would be half of it.
    let unread = |number: &[&str], mut from: usize| -> bool {
        let mut number = number.to_vec();
        loop {
            let Some((word, _)) = said.get(from).filter(|_| from > 0 && said[from - 1].1.is_empty()) else { return false };
            if goes_on(&number, word) || with_ending(word) {
                return true;
            }
            let words = run(from);
            let (_, taken) = said_number(&words, 0);
            if taken == 0 {
                return false;
            }
            number = words[..taken].to_vec();
            from += taken;
        }
    };
    // Whether the token `i` is whole: a mark hangs on it, or a word follows.
    let whole = |i: usize| i + 1 < said.len() || said.get(i).is_some_and(|(_, hangs)| !hangs.is_empty());
    // Whether the number that ends with the token `last` can change no
    // more: the line is whole, a mark closes the number, or the number
    // words after it end at a whole word that is none.
    let closed = |last: usize| {
        if !open || !said[last].1.is_empty() {
            return true;
        }
        let mut next = last + 1;
        while said.get(next).is_some_and(|(word, hangs)| hangs.is_empty() && is_number_word(word)) {
            next += 1;
        }
        // A word that can be no number word any more ends the wait before
        // it is whole: "ma", on its way to "main.rs".
        next < said.len() && (whole(next) || !number_like(&said[next].0))
    };
    let mut out = Vec::with_capacity(tokens.len());
    // Whether the token before this one is a number that stayed a word.
    // The numbers right after it stay words too: "altı yedi yüz kişi" is
    // not "altı 700 kişi", and a number said digit by digit is not half
    // in digits.
    let mut in_words = false;
    let mut at = 0;
    while at < tokens.len() {
        let words = run(at);
        let (value, taken) = said_number(&words, 0);
        let before = at.checked_sub(1).map(|i| said[i].0.as_str()).filter(|_| said[at - 1].1.is_empty());
        // A number right after a said dot or comma belongs to what stands
        // before it, which was not written as one number: "18 nokta kırk".
        let after_mark = matches!(before, Some("nokta" | "dot" | "virgül"));
        // One right after digits is the rest of a number that the
        // transcript wrote half in digits: "9 bin iki yüz kırk".
        let after_digits = before.is_some_and(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()));
        // An ordinal is written as its number with a dot: "kırk ikinci
        // satır" is "42. satır".
        if !(in_words || after_mark || after_digits)
            && let Some((value, place)) = ordinal(&words)
        {
            let last = at + place;
            if open && !whole(last) {
                break;
            }
            // A full stop after it is the ordinal's own dot too.
            let hangs = said[last].1.strip_prefix('.').unwrap_or(&said[last].1);
            out.push(format!("{}{}.{hangs}", &tokens[at][..opens[at]], grouped(value)));
            at = last + 1;
            continue;
        }
        if taken == 0 || in_words || after_mark || after_digits {
            // "milyon" begins no number, but it carries one on. So does
            // the "buçuk" of a time: "dokuz buçuk on bir arası".
            let carries = (in_words || after_digits) && matches!(said[at].0.as_str(), "milyon" | "buçuk");
            in_words = (taken > 0 || carries) && said[at].1.is_empty();
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        let (number, end) = (&words[..taken], at + taken);
        // The word after the number, when nothing hangs on the number.
        let next = |i: usize| said.get(i).filter(|_| said[end - 1].1.is_empty()).map(|(word, _)| word.as_str());
        if next(end) == Some("buçuk") {
            // "Dokuz buçuk gibi" is half past nine. A number and a half
            // is one where a percent or a unit says so: "yüzde iki
            // buçuk", "üç buçuk saat".
            let percent = before == Some("yüzde");
            let unit = said[end].1.is_empty() && said.get(end + 1).is_some_and(|(word, _)| is_unit(word));
            if !percent && !unit {
                in_words = true;
                out.push(tokens[at].clone());
                at += 1;
                continue;
            }
            if open && !whole(if percent { end } else { end + 1 }) {
                break;
            }
            out.push(format!("{}{},5{}", &tokens[at][..opens[at]], grouped(value), said[end].1));
            at = end + 1;
            continue;
        }
        // A fraction after a said comma or dot: "üç virgül on dört".
        let mark = match next(end) {
            Some("virgül") => Some(','),
            Some("nokta" | "dot") => Some('.'),
            _ => None,
        };
        if let Some(mark) = mark.filter(|_| said[end].1.is_empty()) {
            let after = run(end + 1);
            // "sıfır beş" is 05.
            let zeros = after.iter().take_while(|word| **word == "sifir").count();
            let (part, further) = below_thousand(&after, zeros);
            let count = zeros + further;
            let digits = "0".repeat(zeros) + &if further > 0 { part.to_string() } else { String::new() };
            let last = end + count;
            // What follows the fraction, when nothing hangs on it. One
            // more said dot is a version whose parts are not all said
            // yet. One more digit leaves open what was meant: "dört
            // virgül beş beş" may be 4,55, or 4,5 and five of something.
            let then = said.get(last + 1).filter(|_| count > 0 && said[last].1.is_empty()).map(|(word, _)| word.as_str());
            let unclear = then.is_some_and(|word| matches!(word, "nokta" | "dot") || (ONES.contains(&word) && word != "bir"));
            let more = count > 0 && (unclear || unread(&after[..count], last + 1));
            // "iki nokta beş" alone may be two dots and five of something.
            if count > 0 && !more && (mark == ',' || !small(number) || !small(&after[..count])) {
                if !closed(last) {
                    break;
                }
                // A dot between the thousands would read as one more part of "12.500.50".
                let before_mark = if mark == ',' { grouped(value) } else { value.to_string() };
                out.push(format!("{}{before_mark}{mark}{digits}{}", &tokens[at][..opens[at]], said[last].1));
                at = last + 1;
                continue;
            }
            // With no fraction that can be written, "40 virgül beşte"
            // would be half a number: the words stay.
            in_words = taken > 1;
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        // One digit right after this number: "yirmi dört yedi" is said
        // digit by digit, and "24 yedi" would be half of it. Not "bir",
        // which is mostly the article: "dört yüz dört bir hatadır".
        let following = if said[end - 1].1.is_empty() { run(end) } else { Vec::new() };
        let (_, more) = said_number(&following, 0);
        let digit_by_digit = more == 1 && opens[end] == 0 && ONES.contains(&following[0]) && following[0] != "bir";
        // "kırk beşte": the number goes on in a word with an ending, which
        // is not read here. Half of it in digits would be worse than none.
        if small(number) || everyday(number) || digit_by_digit || unread(number, end) {
            in_words = said[at].1.is_empty();
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        if !closed(end - 1) {
            break;
        }
        out.push(format!("{}{}{}", &tokens[at][..opens[at]], grouped(value), said[end - 1].1));
        at = end;
    }
    // What a number that is not closed yet left over stays as it is.
    out.extend_from_slice(&tokens[at.min(tokens.len())..]);
    out
}

/// Whether a token is a path: a name with a known file ending, with or
/// without folders before it.
fn is_path(token: &str) -> bool {
    let end = token.find(|c: char| !c.is_alphanumeric() && !"_-./".contains(c)).unwrap_or(token.len());
    let name = token[..end].trim_end_matches('.');
    name.rsplit_once('.').is_some_and(|(before, after)| !before.is_empty() && ENDINGS.contains(&lower(after).as_str()))
}

fn is_name(token: &str) -> bool {
    let (word, hangs) = parts(token);
    hangs.is_empty() && word.chars().any(char::is_alphabetic)
}

/// Words that stand before "nokta" or "dot" where it is a word of the
/// sentence, and no dot of a file name: "kritik nokta", "ending in dot".
const NOT_NAMES: &[&str] = &[
    "kritik", "ana", "son", "sonu", "bir", "iki", "tek", "bu", "o", "her", "ilk", "birinci", "ikinci", "temel", "ortak",
    "tane", "olan", "eden", "edilecek", "gereken", "dikkat", "kilit", "ve", "ile", "da", "bile", "gibi", "kadar", "sonra",
    "yeni", "eski", "orta", "hangi", "ne", "nokta", "dot", "in", "a", "the", "one", "that", "this", "each", "every", "of",
    "to", "with", "single", "last", "first", "important", "another", "final",
];

/// Whether a token can be the part of a file name before a dot: "cart",
/// "vite", "README". File names are written in ASCII, so "Önemli nokta
/// JSON" is a sentence about JSON, and no file "Önemli.json".
fn is_base(token: &str) -> bool {
    let (word, hangs) = parts(token);
    hangs.is_empty()
        && word.is_ascii()
        && word.chars().any(|c| c.is_ascii_alphabetic())
        && !NOT_NAMES.contains(&word.to_ascii_lowercase().as_str())
}

/// Names of files that begin with a dot.
const DOTFILES: &[&str] = &[
    "env", "gitignore", "eslintrc", "prettierrc", "babelrc", "npmrc", "nvmrc", "editorconfig", "dockerignore",
    "gitattributes", "gitmodules", "zshrc", "bashrc",
];

/// A reply as it should be read, where the live model's words come as a
/// transcript of speech: a version and a file name are then often spelled
/// the way they are said. "4 nokta 18 nokta 2" becomes "4.18.2", "yedi
/// nokta on beş nokta üç" becomes "7.15.3", "cart nokta r s" becomes
/// "cart.rs", and "src slash cart.rs" becomes "src/cart.rs". A dot is
/// written only between numbers and before a known file ending, and a
/// slash only before a path, so that a sentence with the word "nokta" or
/// "bölü" in it stays as it is.
///
/// A number said in words is written in digits as well: see [`in_digits`].
pub fn written(text: &str) -> String {
    unmarked(text).lines().map(|line| written_line(line, false)).collect::<Vec<_>>().join("\n")
}

/// Marks of emphasis that the transcript now and then leaves in a reply.
/// A reader would see them as they are: "uzak</i> dallarından".
const MARKS: &[&str] = &["<i>", "</i>", "<b>", "</b>", "<em>", "</em>", "<strong>", "</strong>", "<u>", "</u>"];

fn unmarked(text: &str) -> String {
    // A mark that stood alone between two words leaves one space, not two.
    MARKS.iter().fold(text.to_string(), |text, mark| text.replace(&format!(" {mark} "), " ").replace(mark, ""))
}

/// The same for a reply that is still being said. A number at its end
/// stays in words until the words after it show that it is whole, so that
/// "dokuz bin iki yüz kırk" is never shown as 9000 on its way to 9240.
pub fn written_so_far(text: &str) -> String {
    let mut text = unmarked(text);
    // A mark that has only begun, "uzak</", waits until it is whole or
    // turns out to be something else.
    if let Some(at) = text.rfind('<')
        && MARKS.iter().any(|mark| mark.starts_with(&text[at..]))
    {
        text.truncate(at);
    }
    let last = text.lines().count().saturating_sub(1);
    text.lines().enumerate().map(|(at, line)| written_line(line, at == last)).collect::<Vec<_>>().join("\n")
}

fn written_line(line: &str, open: bool) -> String {
    let mut tokens: Vec<String> = line.split(' ').map(str::to_string).collect();
    // Whether the token `i` is whole: a mark hangs on it, or a word follows.
    let whole = |tokens: &[String], i: usize| i + 1 < tokens.len() || tokens.get(i).is_some_and(|t| !parts(t).1.is_empty());
    // Whether what ends with the token `last` can change no more. In a
    // line that is still being said the last word may be half a word, "js"
    // on its way to "json", and the one before it may go on in it, "yirmi"
    // before "bir". After a said dot the next part may still come: "3 dot
    // 2 dot" waits for it. A mark on the token closes it.
    let settled = |tokens: &[String], last: usize| {
        if !open || !parts(&tokens[last]).1.is_empty() {
            return true;
        }
        let dot = tokens.get(last + 1).is_some_and(|next| is_dot(next));
        whole(tokens, last + 1) && (!dot || whole(tokens, last + 2))
    };
    // A dot between numbers, as often as it comes: 4.18.2. And a comma
    // that was said after a number in digits: "yüzde 1 virgül 4".
    let mut at = 0;
    while at < tokens.len() {
        match dotted(&tokens, at).or_else(|| with_comma(&tokens, at)) {
            Some((joined, count)) if settled(&tokens, at + count - 1) => {
                tokens.splice(at..at + count, [joined]);
                // A fraction is whole: "1,4 nokta" joins nothing more.
                if tokens[at].contains(',') {
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    // Numbers said in words, after the versions above, which need the
    // words to tell a version from two numbers.
    let mut tokens = if is_english(&tokens) { tokens } else { in_digits(tokens, open) };
    // A dot before a file ending: cart.rs. Every dot of the name joins:
    // vite.config.ts, and .eslintrc.json with the dot it begins with.
    let mut at = 0;
    while at + 2 < tokens.len() {
        if is_base(&tokens[at])
            && is_dot(&tokens[at + 1])
            && let Some((end, hangs, count)) = ending(&tokens, at + 2)
            && settled(&tokens, at + 1 + count)
        {
            let mut joined = format!("{}.{end}{hangs}", tokens[at]);
            let mut from = at;
            while from >= 2 && is_dot(&tokens[from - 1]) && is_base(&tokens[from - 2]) {
                joined = format!("{}.{joined}", tokens[from - 2]);
                from -= 2;
            }
            let first = joined.split('.').next().unwrap_or_default().to_ascii_lowercase();
            if from >= 1 && is_dot(&tokens[from - 1]) && DOTFILES.contains(&first.as_str()) {
                joined = format!(".{joined}");
                from -= 1;
            }
            tokens.splice(from..at + 2 + count, [joined]);
            at = from;
        }
        at += 1;
    }
    // A dotfile said with its dot: .gitignore, .env. Not where one more
    // dot follows, as in "process nokta env nokta API_KEY". And "env" is
    // also a word of its own, "env değişkenleri": it is a file where the
    // sentence says so.
    let mut at = 0;
    while at + 1 < tokens.len() {
        let (name, hangs) = parts(&tokens[at + 1]);
        let name = name.to_ascii_lowercase();
        let next = tokens.get(at + 2).map(|next| lower(next)).unwrap_or_default();
        let file = name != "env" || hangs.starts_with(['\'', '’']) || next.starts_with("dosya") || next.starts_with("file");
        if is_dot(&tokens[at]) && DOTFILES.contains(&name.as_str()) && file && !is_dot(&next) && settled(&tokens, at + 1) {
            let joined = format!(".{}", tokens[at + 1]);
            tokens.splice(at..at + 2, [joined]);
        }
        at += 1;
    }
    // A slash before a path, from the right, so that every folder joins.
    let mut at = tokens.len();
    while at > 0 {
        at -= 1;
        let said = slash(&tokens, at + 1);
        if said > 0 && is_name(&tokens[at]) && tokens.get(at + 1 + said).is_some_and(|t| is_path(t)) {
            let joined = format!("{}/{}", tokens[at], tokens[at + 1 + said]);
            tokens.splice(at..at + 2 + said, [joined]);
        }
    }
    tokens.join(" ")
}

/// The names of files that a call has read: in a tool's result, in the
/// text of the window in front, in news of a server.
///
/// The transcript of speech drops the marks of a name. A reply that tells
/// of `src/auth/session.ts` is written down as "src auth session ts" in
/// about one answer in five that name a file. The marks cannot be guessed
/// from the words: a rule that tried was taken apart by a review. But the
/// call has read the name, with its marks, a moment before it speaks of
/// it. So the words are set against what was read (see [`named`]).
#[derive(Default)]
pub struct Names {
    /// Each name as it was read, and its parts in lower case.
    known: Vec<(String, Vec<String>)>,
}

/// The parts of a name between its marks, in lower case: "src", "auth",
/// "session", "ts".
fn name_parts(name: &str) -> Vec<String> {
    name.split(['/', '.', '_', '-']).filter(|part| !part.is_empty()).map(lower).collect()
}

impl Names {
    /// How many names are kept. The oldest goes first.
    const KEEPS: usize = 400;

    /// Take the names of files out of a text: words joined by marks that
    /// end in a dot and a file's ending. A path is kept with each of its
    /// ends, since a reply may say only "session.ts" of it.
    pub fn learn(&mut self, text: &str) {
        for word in text.split(|c: char| !(c.is_alphanumeric() || "_-/.".contains(c))) {
            let mut rest = word.trim_matches(['.', '/', '-']);
            loop {
                self.add(rest);
                match rest.split_once('/') {
                    Some((_, after)) => rest = after.trim_start_matches(['.', '/', '-']),
                    None => break,
                }
            }
        }
    }

    fn add(&mut self, name: &str) {
        let parts = name_parts(name);
        let Some(ending) = parts.last() else { return };
        let file = parts.len() >= 2
            && listed(ENDINGS, ending)
            && name.rsplit_once('.').is_some_and(|(_, after)| lower(after) == *ending)
            && parts.iter().map(|part| part.chars().count()).sum::<usize>() >= 5;
        if !file || self.known.iter().any(|(known, _)| known == name) {
            return;
        }
        if self.known.len() >= Self::KEEPS {
            self.known.remove(0);
        }
        self.known.push((name.to_string(), parts));
    }
}

/// Words that a speaker says for a mark inside a name.
const MARK_WORDS: &[&str] = &["nokta", "dot", "bölü", "slash", "tire"];

/// A token of a reply as (what stands before its word, the word, what
/// hangs on it): "`todo.md'yi" is ("`", "todo.md", "'yi"). A full stop at
/// the end is no part of the word.
fn word_of(token: &str) -> (&str, &str, &str) {
    let start = token.find(|c: char| c.is_alphanumeric() || c == '_').unwrap_or(token.len());
    let rest = &token[start..];
    let end = rest.find(|c: char| !(c.is_alphanumeric() || "_-/.".contains(c))).unwrap_or(rest.len());
    let word = rest[..end].trim_end_matches(['.', '-', '/']);
    (&token[..start], word, &rest[word.len()..])
}

/// How a name fits the tokens from one place on.
enum Fit {
    No,
    /// The name is there, in this many tokens.
    Whole(usize),
    /// The tokens up to the end of the text begin the name, and more may
    /// come: only in a reply that is still being said.
    Begins,
}

fn fit(tokens: &[&str], at: usize, parts: &[String], open: bool) -> Fit {
    let (mut token, mut part) = (at, 0);
    loop {
        if part == parts.len() {
            return Fit::Whole(token - at);
        }
        if token == tokens.len() {
            return if open && part > 0 { Fit::Begins } else { Fit::No };
        }
        let last = token + 1 == tokens.len();
        if tokens[token].is_empty() && last {
            // The text ends in a space: the next word is yet to come.
            return if open && part > 0 { Fit::Begins } else { Fit::No };
        }
        let (before, word, after) = word_of(tokens[token]);
        if word.is_empty() || (token > at && !before.is_empty()) {
            return Fit::No;
        }
        if part > 0 && after.is_empty() && listed(MARK_WORDS, &lower(word)) {
            // "src bölü auth": the word for a mark, between two parts.
            token += 1;
            continue;
        }
        if part > 0 && open && last && after.chars().all(|c| "./-".contains(c)) {
            let word = lower(word);
            if MARK_WORDS.iter().any(|mark| if after.is_empty() { lower(mark).starts_with(&word) } else { lower(mark) == word }) {
                // "src böl": the word for a mark that is not whole yet.
                // "src bölü/": one that an earlier rule is joining on.
                return Fit::Begins;
            }
        }
        let mut said = name_parts(word);
        while part > 0 && said.len() > 1 && listed(MARK_WORDS, &said[0]) {
            // "src bölü/auth/session.ts": an earlier rule has joined the
            // word for a mark to what came after it.
            said.remove(0);
        }
        if said.is_empty() || part + said.len() > parts.len() {
            return Fit::No;
        }
        let (whole, end) = said.split_at(said.len() - 1);
        if whole != &parts[part..part + whole.len()] {
            return Fit::No;
        }
        let wanted = &parts[part + whole.len()];
        // The last word of a reply that is still being said may grow,
        // also after a mark: "session." may become "session.ts".
        let may_grow = open && last && after.chars().all(|c| "./-".contains(c));
        if end[0] == *wanted {
            part += said.len();
            token += 1;
            if may_grow {
                return Fit::Begins;
            }
            if !after.is_empty() && part < parts.len() {
                // Something hangs on the word: the name does not go on.
                return Fit::No;
            }
        } else if may_grow && after.is_empty() && wanted.starts_with(&end[0]) {
            return Fit::Begins;
        } else {
            return Fit::No;
        }
    }
}

/// Write the names of files as the call has read them: "src auth session
/// ts" becomes "src/auth/session.ts" when that name is in `names`, and
/// "todo md'yi" becomes "todo.md'yi". Words for the marks may stand
/// between the parts ("src bölü auth"). Nothing is written that was not
/// read, and a name whose parts are not all there, in their order and as
/// words of their own, is left as it was said.
///
/// `open` is for a reply that is still being said. Words at its end that
/// begin a name wait until the name is whole or turns out to be something
/// else, so that no word is shown and then taken back.
pub fn named(text: &str, names: &Names, open: bool) -> String {
    if names.known.is_empty() {
        return text.to_string();
    }
    let last = text.split('\n').count() - 1;
    text.split('\n').enumerate().map(|(at, line)| named_line(line, names, open && at == last)).collect::<Vec<_>>().join("\n")
}

fn named_line(line: &str, names: &Names, open: bool) -> String {
    let tokens: Vec<&str> = line.split(' ').collect();
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if open && at + 1 == tokens.len() && !tokens[at].is_empty() && name_parts(word_of(tokens[at]).1).is_empty() {
            // Marks that open a word, with the word yet to come: "`"
            // before "src", "`_" before "discount". They wait for it.
            return out.join(" ");
        }
        // The name with the most parts that is whole here.
        let mut whole: Option<(usize, &str, usize)> = None;
        let mut begins = false;
        for (name, parts) in &names.known {
            match fit(&tokens, at, parts, open) {
                Fit::Whole(taken) if whole.is_none_or(|(_, _, most)| parts.len() > most) => whole = Some((taken, name, parts.len())),
                Fit::Begins => begins = true,
                _ => {}
            }
        }
        if begins {
            // A name may be on its way: what is said of it waits.
            return out.join(" ");
        }
        match whole {
            Some((taken, name, _)) => {
                let (before, ..) = word_of(tokens[at]);
                let (.., after) = word_of(tokens[at + taken - 1]);
                out.push(format!("{before}{name}{after}"));
                at += taken;
            }
            None => {
                out.push(tokens[at].to_string());
                at += 1;
            }
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    fn read(text: &str) -> super::Names {
        let mut names = super::Names::default();
        names.learn(text);
        names
    }

    #[test]
    fn the_names_of_files_are_taken_from_what_was_read() {
        let names = read(
            "Edit `src/auth/session.ts` (line 42) and ./todo.md, then README.md. See limits.md: it is long. \
             bitti.Sonra e.g. v2.1.0 at api.example.com, src/go and tests/payment.test.ts. Also özet.md.",
        );
        let known: Vec<&str> = names.known.iter().map(|(name, _)| name.as_str()).collect();
        // A path with each of its ends, and nothing that is no file.
        assert_eq!(
            known,
            [
                "src/auth/session.ts", "auth/session.ts", "session.ts", "todo.md", "README.md", "limits.md",
                "tests/payment.test.ts", "payment.test.ts", "özet.md",
            ]
        );
        // The same name twice is one name, and the list has an end.
        let mut names = read("a/todo.md todo.md todo.md");
        assert_eq!(names.known.len(), 2);
        for n in 0..super::Names::KEEPS + 10 {
            names.learn(&format!("file{n}.rs"));
        }
        assert_eq!(names.known.len(), super::Names::KEEPS);
        assert_eq!(names.known.last().unwrap().0, format!("file{}.rs", super::Names::KEEPS + 9));
    }

    #[test]
    fn a_name_said_in_bare_words_is_written_as_it_was_read() {
        let names = read("src/auth/session.ts todo.md README.md limits.md tests/payment.test.ts src/shipping/old-api.ts");
        let named = |text: &str| super::named(text, &names, false);
        assert_eq!(named("Claude src auth session ts dosyasında hatayı buldu."), "Claude src/auth/session.ts dosyasında hatayı buldu.");
        // What hangs on the last word stays, and what stands before the first.
        assert_eq!(named("todo md'yi güncelledi."), "todo.md'yi güncelledi.");
        assert_eq!(named("(`limits md` ve \"todo md\")."), "(`limits.md` ve \"todo.md\").");
        assert_eq!(named("Seçenekler: limits md, todo md."), "Seçenekler: limits.md, todo.md.");
        // A part of a path is written as that part.
        assert_eq!(named("session ts'deki hata"), "session.ts'deki hata");
        assert_eq!(named("auth session ts dosyası"), "auth/session.ts dosyası");
        // Parts that the earlier rules have joined already, and words for the marks.
        assert_eq!(named("src auth session.ts dosyası"), "src/auth/session.ts dosyası");
        assert_eq!(named("src bölü auth bölü session nokta ts"), "src/auth/session.ts");
        assert_eq!(named("tests payment test ts geçti"), "tests/payment.test.ts geçti");
        assert_eq!(named("src shipping old api ts"), "src/shipping/old-api.ts");
        assert_eq!(named("src bölü/auth/session.ts, sonra"), "src/auth/session.ts, sonra");
        // The name as it was read, also in its letters' case.
        assert_eq!(named("readme md dosyası ve Session.TS"), "README.md dosyası ve session.ts");
        // Written right already: nothing changes.
        assert_eq!(named("src/auth/session.ts zaten doğru"), "src/auth/session.ts zaten doğru");
        // Not all parts, not in their order, or not next to each other: as it was said.
        for same in [
            "session dosyasında ts var", "ts session", "src ve auth ve session", "todo, md", "todo. Md dosyası", "bölü nokta",
            "auth nokta", "bir todo listesi", "md todo", "",
        ] {
            assert_eq!(named(same), same);
        }
        // A name that was not read is not written, however likely.
        assert_eq!(named("cart rs dosyası"), "cart rs dosyası");
        // Lines are kept.
        assert_eq!(named("todo md\nlimits md\n"), "todo.md\nlimits.md\n");
        // With nothing read, nothing is done.
        assert_eq!(super::named("todo md", &super::Names::default(), false), "todo md");
    }

    #[test]
    fn a_name_that_is_still_being_said_waits_and_nothing_is_taken_back() {
        let names = read("src/auth/session.ts todo.md limits.md discount.ts discount.test.ts README.md");
        let so_far = |text: &str| super::named(text, &names, true);
        // Words that begin a name wait, also a last word that is not whole.
        assert_eq!(so_far("Claude src"), "Claude");
        assert_eq!(so_far("Claude src auth sess"), "Claude");
        assert_eq!(so_far("Claude src auth session ts"), "Claude");
        // The name is whole when the next word comes.
        assert_eq!(so_far("Claude src auth session ts dosyasında"), "Claude src/auth/session.ts dosyasında");
        assert_eq!(so_far("Claude src auth session ts'de"), "Claude src/auth/session.ts'de");
        // It turns out to be something else: all of it is shown.
        assert_eq!(so_far("Claude src auth sessiz"), "Claude src auth sessiz");
        assert_eq!(so_far("to"), "");
        assert_eq!(so_far("toplam"), "toplam");
        // A word that ends a sentence may still be a name's beginning.
        assert_eq!(so_far("Bak: session."), "Bak:");
        assert_eq!(so_far("Bak: session. Sonra"), "Bak: session. Sonra");
        assert_eq!(so_far("Bak: session.ts"), "Bak:");
        assert_eq!(so_far("Bak: session.ts var"), "Bak: session.ts var");
        // Only the last line is still being said.
        assert_eq!(so_far("todo md\ntodo md"), "todo.md\n");
        // A mark that opens a word waits for the word.
        assert_eq!(so_far("Claude, `"), "Claude,");
        assert_eq!(so_far("Claude, `x"), "Claude, `x");
        assert_eq!(so_far("POST /"), "POST");
        assert_eq!(so_far("ismini `_"), "ismini");
        assert_eq!(so_far("ismini `_discount"), "ismini");
        assert_eq!(so_far("ismini `_discount`"), "ismini `_discount`");
        // The word for a mark, as an earlier rule joins it to what follows.
        assert_eq!(so_far("src bölü/"), "");
        assert_eq!(so_far("src bölü/auth/session.ts'de"), "src/auth/session.ts'de");

        // Whatever the cut, what is shown is never taken back.
        for said in [
            "Claude src auth session ts dosyasında bir hata buldu ve todo md'yi güncelledi.",
            "Seçenekler: limits md, todo md. Sonra discount test ts ve discount ts geçti.",
            "Bak: session.ts, sonra README.md. To do listesi todo md içinde; src auth sessiz kaldı.",
            "src bölü auth bölü session nokta ts dosyası, readme md ve limits.\nYeni satır: todo md",
            "session. Sonra discount. Test ts değil. Limits MD; auth/session.ts.",
            "Claude, `src auth session ts` dosyasını ve \"todo md\" ile (limits md) dosyalarını okudu; POST /auth/session isteği.",
            "README.md, src bölü/auth/session.ts ve `_discount` ile `_todo md`; src bölü/ başka.",
        ] {
            let mut shown = String::new();
            for (at, _) in said.char_indices().chain([(said.len(), ' ')]) {
                let now = so_far(&said[..at]);
                assert!(now.starts_with(shown.trim_end()), "{:?} was shown, then {:?}", shown, now);
                shown = now;
            }
            // At its end the reply is whole, and it holds what was shown.
            let whole = super::named(said, &names, false);
            assert!(whole.starts_with(shown.trim_end()), "{:?} was shown, the whole is {:?}", shown, whole);
        }
    }

    #[test]
    fn names_never_panic_on_what_a_transcript_may_hold() {
        let names = read("src/auth/session.ts todo.md a-b/c_d.e-f.rs çığ/öz.md x.y.z.json");
        let pieces = [
            "src", "auth", "session", "ts", "todo", "md", ".", "/", "-", "_", "'", "`", "ç", "ığ", "öz", " ", "  ", "\n", "nokta", "bölü", "…", "\u{307}",
            "İ", "ı", "a-b", "c_d", "e-f", "rs", "x.y", "z.json", "(", ")", "\"", ",", "😀", "",
        ];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                text.push_str(pieces[(seed >> 33) as usize % pieces.len()]);
                if seed & 1 == 0 {
                    text.push(' ');
                }
            }
            let _ = super::named(&text, &names, false);
            let _ = super::named(&text, &names, true);
            let mut more = super::Names::default();
            more.learn(&text);
        }
    }

    use super::*;

    #[test]
    fn a_version_said_with_dots_is_written_with_dots() {
        assert_eq!(written("En altta yazan sürüm numarası 4 nokta 18 nokta 2."), "En altta yazan sürüm numarası 4.18.2.");
        assert_eq!(written("Version 7 dot 15 dot 3 is installed"), "Version 7.15.3 is installed");
        assert_eq!(written("Oran 2 nokta 5'e çıktı"), "Oran 2.5'e çıktı");
        assert_eq!(written("4.18 nokta 2 sürümü"), "4.18.2 sürümü");
    }

    #[test]
    fn a_version_said_in_words_is_written_in_digits() {
        assert_eq!(written("Sunucu sürümü yedi nokta on beş nokta üç."), "Sunucu sürümü 7.15.3.");
        assert_eq!(written("Sürüm yirmi bir nokta sıfır nokta altı'ya geçti"), "Sürüm 21.0.6'ya geçti");
        assert_eq!(written("on nokta 4 nokta kırk"), "10.4.40");
        // Two numbers in words with one dot between them may be anything.
        assert_eq!(written("Tek bir nokta üç kez tıklandı."), "Tek bir nokta üç kez tıklandı.");
        assert_eq!(written("iki nokta beş"), "iki nokta beş");
    }

    #[test]
    fn a_part_of_a_version_can_be_of_any_size_and_begin_with_zero() {
        assert_eq!(written("Localhost yüz yirmi yedi nokta sıfır nokta sıfır nokta bir adresinde"), "Localhost 127.0.0.1 adresinde");
        assert_eq!(written("IP adresi yüz doksan iki nokta yüz altmış sekiz nokta bir nokta bir."), "IP adresi 192.168.1.1.");
        assert_eq!(written("IntelliJ iki bin yirmi beş nokta bir nokta iki kurulu."), "IntelliJ 2025.1.2 kurulu.");
        assert_eq!(written("Ubuntu yirmi dört nokta sıfır dört nokta bir."), "Ubuntu 24.04.1.");
    }

    #[test]
    fn a_number_said_in_words_is_written_in_digits() {
        assert_eq!(
            written("Faturanın genel toplamı dokuz bin iki yüz kırk Türk Lirası."),
            "Faturanın genel toplamı 9240 Türk Lirası."
        );
        assert_eq!(written("KDV tutarı bin beş yüz kırk Türk Lirası."), "KDV tutarı 1540 Türk Lirası.");
        // A year gets no mark between its thousands.
        assert_eq!(written("Son ödeme tarihi yirmi dört Ocak iki bin yirmi beş."), "Son ödeme tarihi 24 Ocak 2025.");
        assert_eq!(written("aylık yüzde iki buçuk gecikme faizi"), "aylık yüzde 2,5 gecikme faizi");
        assert_eq!(written("kırk sekiz test geçti, coverage yüzde seksen yedi"), "48 test geçti, coverage yüzde 87");
        assert_eq!(written("üç milyon iki yüz bin kayıt ve yirmi dosya"), "3.200.000 kayıt ve 20 dosya");
        assert_eq!(written("on bin adım, port sekiz bin seksen"), "10.000 adım, port 8080");
        // One number is one well-formed number, not the sum of the words.
        assert_eq!(written("Toplantı saat on dört otuz yedi'de"), "Toplantı saat 14 37'de");
        assert_eq!(written("kırk, sekiz ve yüz elli"), "40, sekiz ve 150");
        assert_eq!(written("kırk sekiz onay ve otuz bine yakın satır"), "48 onay ve 30 bine yakın satır");
        // A dot between the thousands also where a fraction follows.
        assert_eq!(written("Toplam on iki bin beş yüz virgül elli lira."), "Toplam 12.500,50 lira.");
        // The word after the number only looks like a number with an ending.
        assert_eq!(written("yirmi dört birim ve on iki yedik"), "24 birim ve 12 yedik");
    }

    #[test]
    fn a_comma_said_after_a_number_in_digits_is_written() {
        assert_eq!(
            written("Hata oranı yüzde 1 virgül 4 olup geçen haftaya göre 0 virgül 6 puan artış göstermiştir."),
            "Hata oranı yüzde 1,4 olup geçen haftaya göre 0,6 puan artış göstermiştir."
        );
        assert_eq!(written("Oran 2 virgül beş'e çıktı, süre 12 virgül 25."), "Oran 2,5'e çıktı, süre 12,25.");
        // No number after the comma, or one that is no fraction: as it came.
        for same in ["1 virgül koy", "Sürüm 4.18 virgül 2", "2 virgül 4.18.2"] {
            assert_eq!(written(same), same);
        }
        // While it is said, the fraction may still grow.
        assert_eq!(written_so_far("yüzde 1 virgül 4"), "yüzde 1 virgül 4");
        assert_eq!(written_so_far("yüzde 1 virgül 4 olup g"), "yüzde 1,4 olup g");
    }

    #[test]
    fn a_fraction_said_with_a_comma_or_a_dot_is_written_with_it() {
        assert_eq!(written("yüzde doksan dokuz virgül dokuz"), "yüzde 99,9");
        assert_eq!(written("pi üç virgül on dört, oran sıfır virgül sıfır beş."), "pi 3,14, oran 0,05.");
        assert_eq!(written("bir virgül beş milyon satır"), "1,5 milyon satır");
        assert_eq!(written("Sürüm on sekiz nokta iki"), "Sürüm 18.2");
        // Two small numbers and a dot may be two dots and five of something.
        assert_eq!(written("iki nokta beş çizgi"), "iki nokta beş çizgi");
        assert_eq!(written("kırk virgül beşte"), "kırk virgül beşte");
        // Half in digits already: it is left as it came.
        assert_eq!(written("18 nokta kırk iki"), "18 nokta kırk iki");
    }

    #[test]
    fn half_past_the_hour_is_no_decimal() {
        for same in [
            "Yarın dokuz buçuk gibi toplantı var.",
            "Toplantı on iki buçuk gibi başlıyor.",
            "Saat: dokuz buçuk",
            "Dokuz buçuk on arası müsaitsin.",
            "Toplantı on iki buçukta başlıyor.",
        ] {
            assert_eq!(written(same), same);
        }
        // A percent or a unit makes it a number and a half.
        assert_eq!(written("Üç buçuk saat sürdü."), "3,5 saat sürdü.");
        assert_eq!(written("Bir buçuk yıldır, on iki buçuk milyon satır"), "1,5 yıldır, 12,5 milyon satır");
        assert_eq!(written("Dosya bir buçuk gigabayt."), "Dosya 1,5 gigabayt.");
        // A time goes on after its half: no "dokuz buçuk 11 arası".
        assert_eq!(written("Toplantı dokuz buçuk on bir arası."), "Toplantı dokuz buçuk on bir arası.");
        assert_eq!(written("Gecikme faizi oranı aylık yüzde iki buçuk."), "Gecikme faizi oranı aylık yüzde 2,5.");
    }

    #[test]
    fn an_everyday_word_joins_no_number() {
        for same in [
            "Ön yüz bir React uygulaması.",
            "Usr bin bir sistem dizinidir.",
            "bin bir türlü sorun çıktı",
            "Open the recycle bin on the desktop.",
            "The script lives in usr local bin on your PATH.",
            // Written with "i": a name, and not the number "kırk".
            "Kaptan Kirk geldi.",
        ] {
            assert_eq!(written(same), same);
        }
        assert_eq!(written("KIRK SEKİZ test"), "48 test");
        // A quote that opens before a number stays before its digits.
        assert_eq!(written("Mesajda \"yüz yirmi üç dosya değişti\" yazıyor."), "Mesajda \"123 dosya değişti\" yazıyor.");
        assert_eq!(written("kırk (sekiz dosya)"), "40 (sekiz dosya)");
        // English text that a Turkish sentence quotes does not make it English.
        assert_eq!(
            written("Terminalde Your branch is up to date with origin main yazıyor ve kırk iki dosya değişmiş."),
            "Terminalde Your branch is up to date with origin main yazıyor ve 42 dosya değişmiş."
        );
        // English words in a Turkish sentence do not make it English.
        assert_eq!(
            written("for döngüsünde this yüzünden kırk iki satırda hata var"),
            "for döngüsünde this yüzünden 42 satırda hata var"
        );
    }

    #[test]
    fn a_number_half_in_digits_already_keeps_its_value() {
        for same in [
            "Toplam 9 bin iki yüz kırk lira.",
            "Son ödeme 24 Ocak 2 bin yirmi beş.",
            "10 bin beş yüz lira",
            "3 milyon iki yüz bin kayıt",
        ] {
            assert_eq!(written(same), same);
        }
        assert_eq!(written("Son ödeme 24 Ocak iki bin yirmi beş."), "Son ödeme 24 Ocak 2025.");
    }

    #[test]
    fn two_round_numbers_in_a_row_are_two_numbers() {
        assert_eq!(written("Yaklaşık üç yüz dört yüz satır var."), "Yaklaşık 300 400 satır var.");
        assert_eq!(written("İki bin üç bin lira tutar."), "2000 3000 lira tutar.");
        assert_eq!(written("Yirmi bin otuz bin lira arası."), "20.000 30.000 lira arası.");
        assert_eq!(written("Yüz iki yüz kişi katılmış."), "Yüz iki yüz kişi katılmış.");
        assert_eq!(written("dokuz yüz doksan dokuz bin dokuz yüz doksan dokuz kayıt"), "999.999 kayıt");
        // The second number has an ending, which is not read: all of it stays words.
        for same in ["İki bin üç bine kadar çıkar.", "Üç yüz dört yüze yakın satır var."] {
            assert_eq!(written(same), same);
        }
        // Two numbers that are not round stay as they are said.
        assert_eq!(written("P doksan beş yüz yirmi milisaniye."), "P 95 120 milisaniye.");
        assert_eq!(written("Skor seksen beş yüz üzerinden."), "Skor 85 yüz üzerinden.");
        assert_eq!(written("Toplam yirmi bir yüz elli kayıt."), "Toplam 21 150 kayıt.");
        assert_eq!(written("Çözünürlük bin dokuz yüz yirmi bin seksen."), "Çözünürlük 1920 1080.");
        assert_eq!(written("Çözünürlük iki bin beş yüz altmış bin dört yüz kırk."), "Çözünürlük 2560 1440.");
        // "yüzde" is the percent of what follows, and no hundred.
        assert_eq!(written("Toplam üç yüz dört yüzde yirmi artış"), "Toplam 304 yüzde 20 artış");
    }

    #[test]
    fn a_number_said_digit_by_digit_stays_words() {
        for same in [
            "yirmi dört yedi açık",
            "On altı dokuz oranında bir video.",
            "saat on yedi sıfır sıfır",
            "Kod kırk iki sıfır yedi.",
        ] {
            assert_eq!(written(same), same);
        }
        // After a comma too: "dört virgül beş beş" may be 4,55, or 4,5
        // and five of something.
        for same in ["pi üç virgül bir dört", "Puan dört virgül beş beş üzerinden.", "Sürüm on sekiz nokta iki üç gün önce çıktı."] {
            assert_eq!(written(same), same);
        }
        // "bir" after a number is the article.
        assert_eq!(written("Dört yüz dört bir istemci hatasıdır."), "404 bir istemci hatasıdır.");
        assert_eq!(written("iOS on yedi nokta dört bir güvenlik güncellemesi içeriyor."), "iOS 17.4 bir güvenlik güncellemesi içeriyor.");
    }

    #[test]
    fn a_mark_of_emphasis_left_in_a_reply_is_taken_out() {
        assert_eq!(written("Yerel dalınız uzak</i> dallarından 2 commit önde."), "Yerel dalınız uzak dallarından 2 commit önde.");
        assert_eq!(written("Bu <b>önemli</b> bir not."), "Bu önemli bir not.");
        assert_eq!(written("Yerel dalınız uzak </i> dallarından"), "Yerel dalınız uzak dallarından");
        // What only looks like one stays.
        for same in ["a < b ve b > a", "Vec<u8> ve Option<T>", "<div> etiketi"] {
            assert_eq!(written(same), same);
        }
        // While the reply is said, a mark that has only begun is not shown.
        assert_eq!(written_so_far("Yerel dalınız uzak</"), "Yerel dalınız uzak");
        assert_eq!(written_so_far("Yerel dalınız uzak</i> dal"), "Yerel dalınız uzak dal");
        assert_eq!(written_so_far("a < b"), "a < b");
    }

    #[test]
    fn a_number_still_being_said_waits_in_words() {
        // Each of these may go on: "dokuz bin iki", "kırk beşte", "buçukta".
        for same in ["Toplam dokuz bin", "Toplam dokuz bin iki yüz kırk b", "oran yüzde iki buçuk", "pi üç virgül on"] {
            assert_eq!(written_so_far(same), same);
        }
        // "Tür" can be no number word any more: the number before it is whole.
        assert_eq!(written_so_far("Toplam dokuz bin iki yüz kırk Tür"), "Toplam 9240 Tür");
        assert_eq!(written_so_far("Toplam dokuz bin iki yüz kırk Türk Lir"), "Toplam 9240 Türk Lir");
        assert_eq!(written_so_far("oran yüzde iki buçuk ve pi üç virgül on dört civarı o"), "oran yüzde 2,5 ve pi 3,14 civarı o");
        // A version whose last part may go on, a time on its way to its
        // ending, and a file ending on its way to a longer one.
        for same in [
            "Sürüm iki nokta üç nokta yirmi",
            "Version 3 dot 2 dot ",
            "Version 3 dot 2 dot 1",
            "Toplantı on yedi kırk ",
            "Toplantı on yedi kırk beş",
            "package nokta js",
            "Button nokta t s ",
            "üç buçuk sa",
        ] {
            assert_eq!(written_so_far(same), same);
        }
        assert_eq!(written_so_far("Sürüm iki nokta üç nokta yirmi bir kurulu."), "Sürüm 2.3.21 kurulu.");
        assert_eq!(written_so_far("Toplantı on yedi kırk beşte ba"), "Toplantı on yedi kırk beşte ba");
        assert_eq!(written_so_far("Button nokta t s x dosyası a"), "Button.tsx dosyası a");
        assert_eq!(written_so_far("üç buçuk saat sü"), "3,5 saat sü");
        // Each of these showed digits, went back to words, and showed digits again.
        for (so_far, shown) in [
            ("Faiz yüzde iki buçuk pua", "Faiz yüzde 2,5 pua"),
            ("Faiz yüzde iki buçuk puan", "Faiz yüzde 2,5 puan"),
            ("Satır kırk iki main.", "Satır 42 main."),
            ("Satır kırk iki main.r", "Satır 42 main.r"),
            ("nokta eslintrc nokta json ", "nokta eslintrc nokta json "),
            ("nokta eslintrc nokta json dosyası a", ".eslintrc.json dosyası a"),
        ] {
            assert_eq!(written_so_far(so_far), shown);
        }
        // A mark on its last word closes a number, and so does the end of a line.
        assert_eq!(written_so_far("Toplam kırk sekiz."), "Toplam 48.");
        assert_eq!(written_so_far("Toplam kırk sekiz\nSonra yirmi"), "Toplam 48\nSonra yirmi");
        // The whole reply has nothing to wait for.
        assert_eq!(written("Toplam dokuz bin"), "Toplam 9000");
    }

    #[test]
    fn an_ordinal_is_written_as_its_number_with_a_dot() {
        assert_eq!(written("Hata src/cart.rs dosyasının kırk ikinci satırında yer alıyor."), "Hata src/cart.rs dosyasının 42. satırında yer alıyor.");
        assert_eq!(written("yüz kırk beşinci satır ve yirminci madde"), "145. satır ve 20. madde");
        assert_eq!(written("iki yüzüncü istek, bin birinci gece"), "200. istek, 1001. gece");
        // At the end of a sentence the full stop is not written twice.
        assert_eq!(written("Sıradaki on yedinci."), "Sıradaki 17.");
        assert_eq!(written("(on yedinci) ve on yedinci, sonra"), "(17.) ve 17., sonra");
        // A small ordinal of one word is how one writes.
        for same in ["ikinci seçenek", "Birinci nokta bu.", "onuncu yıl", "üçüncü ve dördüncü dosya"] {
            assert_eq!(written(same), same);
        }
        // While it is said, the ordinal waits until it is whole.
        for same in ["satır kırk ikinc", "satır kırk ikinci", "satır kırk ikincis"] {
            assert_eq!(written_so_far(same), same);
        }
        assert_eq!(written_so_far("satır kırk ikinci "), "satır 42. ");
        assert_eq!(written_so_far("satır kırk ikincisi "), "satır kırk ikincisi ");
    }

    #[test]
    fn a_number_that_goes_on_in_a_word_with_an_ending_stays_words() {
        for same in [
            "Toplantı saat dokuz kırk beşte",
            "yüz kırk beşincisi",
            "iki yüz elliye yakın",
            "dokuz bin iki yüze çıktı",
            "yirmi dörde kadar",
            // A time: the hour, and the minutes with an ending.
            "Yarın on dört otuzdaki toplantını iptal ettim.",
            "Toplantı on altı kırktaki slota alındı.",
            "Saat on dört otuzdu.",
            "Toplantılar on dört otuzlarda bitiyor.",
            "Toplantı saat on dört otuzda",
            "Toplantı on dört otuz yedide başlıyor",
            "on bir kırk beşte ve yirmi otuzda",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn a_small_number_and_an_everyday_word_stay_words() {
        for same in [
            "Bir şey bulamadım.",
            "iki dosya değişmiş",
            "Hata on satırda değil",
            "It is on the screen.",
            "Yüz yüze konuştuk",
            "Otobüse bin",
            "sıfır hata",
            "bir iki üç diye saydı",
            "Sıfır beş otuz iki ile başlayan numara",
            "Altı yedi yüz kişi vardı",
            "Toplantı saat dokuz kırk beş gibi",
            "Toplantı saat dokuz buçuk gibi",
            "kırk.rs ve kırk/elli",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn a_file_name_said_with_its_dot_is_written_as_a_name() {
        assert_eq!(
            written("Hata src slash cart nokta r s dosyasının 42. satırında yer alıyor."),
            "Hata src/cart.rs dosyasının 42. satırında yer alıyor."
        );
        assert_eq!(written("session nokta ts'deki fonksiyon"), "session.ts'deki fonksiyon");
        assert_eq!(written("Button nokta t s x dosyası"), "Button.tsx dosyası");
        assert_eq!(written("config dot json, then README nokta md."), "config.json, then README.md.");
    }

    #[test]
    fn every_dot_of_a_file_name_is_joined() {
        assert_eq!(written("vite nokta config nokta ts dosyası açık."), "vite.config.ts dosyası açık.");
        assert_eq!(written("payment nokta test nokta ts dosyasında hata var."), "payment.test.ts dosyasında hata var.");
        assert_eq!(written("index nokta d nokta ts"), "index.d.ts");
        assert_eq!(written("src slash vite nokta config nokta ts"), "src/vite.config.ts");
        // A name that begins with a dot.
        assert_eq!(written("nokta eslintrc nokta json ve nokta gitignore dosyaları"), ".eslintrc.json ve .gitignore dosyaları");
        assert_eq!(written("API key nokta env dosyasında"), "API key .env dosyasında");
        assert_eq!(written("en nokta json ve de nokta json"), "en.json ve de.json");
        // "env" as a word of its own, and a dot that belongs to another name.
        for same in [
            "Kritik nokta env değişkenlerinin eksik olması.",
            "process nokta env nokta API_KEY değeri boş.",
            "import nokta meta nokta env",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn a_point_of_the_sentence_is_no_dot_of_a_file_name() {
        for same in [
            "Önemli nokta JSON dosyasının bozuk olması.",
            "Buradaki kritik nokta SQL sorgusunun yavaş olması.",
            "Bir diğer nokta Go modüllerinin güncel olmaması.",
            "Uzantısı nokta json olan dosyalar.",
            "Bu klasörde üç tane nokta md dosyası var.",
            "Files ending in dot py are ignored.",
            "Sonu nokta ts ile biten dosyalar.",
            "Birinci nokta JSON dosyası, ikinci nokta CSS.",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn random_lines_never_panic() {
        // Words of every rule here, letters whose lower case has another
        // length in bytes, and marks glued between them. A cut at a byte
        // that is no start of a letter panics, and a review found one such
        // cut in a rule that was not merged.
        let words = [
            "slash", "bölü", "BÖLÜ", "Slash", "tire", "dash", "eğik", "çizgi", "nokta", "dot", "virgül", "buçuk", "yüzde", "saat",
            "sıfır", "bir", "iki", "on", "kırk", "KIRK", "yüz", "bin", "milyon", "ikinci", "kırkıncı", "beşte", "src", "api",
            "POST", "a.ts", "ts", "r", "s", "env", "eslintrc", "4", "18.", "9", "ı", "İ", "İİİ", "sınıfı", "ȺȺȺ", "ǅ", "ß",
            "i\u{307}", "e\u{301}", "🙂", "<i>", "</b>", "</", "<", "\"kırk", "(on", "the", "is", "",
        ];
        let glue = ["", "", " ", " ", " ", "/", ".", "'", "-", ",", "  ", "\n"];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for _ in 0..40_000 {
            let mut line = String::new();
            for _ in 0..next(9) {
                line.push_str(words[next(words.len())]);
                line.push_str(glue[next(glue.len())]);
            }
            let _ = written(&line);
            let _ = written_so_far(&line);
        }
    }

    #[test]
    fn every_folder_of_a_path_is_joined() {
        assert_eq!(written("src slash auth slash session nokta t s"), "src/auth/session.ts");
        assert_eq!(written("src eğik çizgi pages bölü Checkout nokta tsx"), "src/pages/Checkout.tsx");
        assert_eq!(written("tests slash payment.test.ts dosyasında"), "tests/payment.test.ts dosyasında");
    }

    #[test]
    fn a_sentence_with_these_words_in_it_stays_as_it_is() {
        for same in [
            "Bu noktada durmak en doğrusu.",
            "Son nokta bu, go ile devam edelim.",
            "10 bölü 2 beş eder.",
            "Sürüm 4 nokta build 7391 olarak görünüyor.",
            "Madde 3. Nokta atışı bir çözüm.",
            "A nokta B arası 5 kilometre.",
            "Slash komutlarını kullanabilirsin.",
            "",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn what_is_already_written_is_left_alone() {
        let same = "Hata src/cart.rs dosyasının 42. satırında, sürüm 4.18.2.\nİkinci satır.";
        assert_eq!(written(same), same);
    }

    #[test]
    fn turkish_capitals_match_their_small_letters() {
        assert_eq!(lower("SİL"), lower("sil"));
        assert_eq!(lower("İptal"), "iptal");
        assert_eq!(lower("SATIN AL"), lower("satın al"));
        assert_eq!(lower("HAYIR"), lower("hayır"));
        assert_eq!(lower("ŞİFRE"), lower("şifre"));
    }

    #[test]
    fn english_is_unchanged() {
        assert_eq!(lower("Send"), "send");
        assert_eq!(lower("PIN"), "pin");
        assert_eq!(lower("Delete conversation"), "delete conversation");
    }

    #[test]
    fn lists_are_compared_in_the_same_form() {
        assert!(listed(&["hayır", "yok"], &lower("HAYIR")));
        assert!(!listed(&["hayır"], &lower("evet")));
        assert!(contains_any(&["kart numarası"], &lower("KART NUMARASI")));
    }
}
