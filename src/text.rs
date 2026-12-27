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

/// The hyphen or the underscore that was said from `at` on, and how many
/// tokens it takes: "tire" and "dash" for a hyphen, "underscore", "alt
/// çizgi" and "alt tire" for an underscore. The live model says these
/// inside a name: "old tire api nokta ts", "button alt çizgi group".
fn joint(tokens: &[String], at: usize) -> Option<(char, usize)> {
    let word = |at: usize| tokens.get(at).map(|token| lower(token));
    match word(at).as_deref() {
        Some("alt") if matches!(word(at + 1).as_deref(), Some("çizgi" | "tire")) => Some(('_', 2)),
        Some("underscore") => Some(('_', 1)),
        Some("tire" | "dash") => Some(('-', 1)),
        _ => None,
    }
}

/// The hour and the minutes of a time of day that was said as two
/// numbers after "saat": "saat 14 37" is 14:37. The hour is below 24 and
/// stands alone, the minutes are two digits below 60, and something may
/// hang on them ("37'de").
fn is_time(hour: &str, minutes: &str) -> bool {
    let digits = |word: &str, most: u32| word.chars().all(|c| c.is_ascii_digit()) && word.parse::<u32>().is_ok_and(|n| n <= most);
    let (word, _) = parts(minutes);
    (1..=2).contains(&hour.len()) && digits(hour, 23) && word.len() == 2 && digits(word, 59)
}

/// Whether a token begins a code with a hyphen in it, as "E" does in
/// "E-4071" and "ISO" in "ISO-8601": a few capital letters in ASCII.
fn is_code_letters(token: &str) -> bool {
    (1..=5).contains(&token.len()) && token.chars().all(|c| c.is_ascii_uppercase())
}

/// Whether a token is the number of such a code: digits, with or without
/// something hanging on them ("4071.", "4071'i").
fn is_code_number(token: &str) -> bool {
    let (word, _) = parts(token);
    !word.is_empty() && word.chars().all(|c| c.is_ascii_digit())
}

/// Whether the token at `at` is the name of a branch, or its last part:
/// the word after it says so ("kargo-takibi branch'indesiniz"). The name
/// is in ASCII and nothing hangs on it.
fn is_branch_at(tokens: &[String], at: usize) -> bool {
    let named = |token: &str| {
        !token.is_empty()
            && token.chars().all(|c| c.is_ascii_alphanumeric() || "_-./".contains(c))
            && token.chars().any(|c| c.is_ascii_alphabetic())
    };
    tokens.get(at).is_some_and(|token| named(token)) && tokens.get(at + 1).is_some_and(|next| lower(next).starts_with("branch"))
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

/// The method of a request, after which a slash that was said begins a
/// route: "POST slash api slash checkout". Nothing else says where a
/// route begins: "bölü" is also what one number is divided by.
fn is_method(token: &str) -> bool {
    matches!(token, "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS")
}

/// Whether a token can be a part of a route: "api", "orders", "42", "v2".
/// Routes are written in ASCII.
fn is_route_part(token: &str) -> bool {
    let (word, _) = parts(token);
    !word.is_empty() && word.is_ascii()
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

/// Folders that begin with a dot, and that are named with it: "nokta
/// github slash workflows". Only names that are seldom a folder without
/// the dot, so that "kritik nokta config/app.ts" stays a sentence.
const DOT_FOLDERS: &[&str] = &["github", "vscode", "husky", "claude", "cargo", "ssh", "venv"];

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

/// The words that stand right before a tool's name where the model speaks
/// of its own next step: "I will call `done`", "I will use the `done` tool".
const CALLS_IT: &[&str] = &["call", "called", "calling", "use", "used", "using", "invoke", "invoked", "invoking"];

/// A reply without the sentences in which the model speaks of its own
/// tools. Now and then the model says such a note aloud after its answer,
/// in English whatever the call's language: a call in Turkish showed
/// "Gönderildi.  I will use the `done` tool to complete the task." The
/// user asked for none of it and can do nothing with it.
///
/// A sentence is such a note only when all three hold:
///
/// - it has the English "I" as a word of its own;
/// - it has, between backticks, the name of a tool that this call has;
/// - "call" or "use" stands right before that name, or "tool" right after.
///
/// A sentence that only names a command from the screen stays: a terminal
/// may well show `find`, which is also the name of a tool. A reply with no
/// backtick in it is given back as it is.
pub fn without_tool_notes(text: &str, tools: &[String]) -> String {
    if !text.contains('`') {
        return text.to_string();
    }
    let sentences = sentences(text);
    if !sentences.iter().any(|sentence| is_tool_note(sentence, tools)) {
        return text.to_string();
    }
    let kept: String = sentences.into_iter().filter(|sentence| !is_tool_note(sentence, tools)).collect();
    kept.trim().to_string()
}

/// The sentences of a reply, each with the space after it: together they
/// are the reply again. A sentence ends at a new line, and at a mark that
/// ends one where a space follows it. A dot between backticks ends none.
fn sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut from, mut in_ticks, mut at_end, mut mark) = (0, false, false, false);
    for (at, c) in text.char_indices() {
        if at_end && !c.is_whitespace() {
            out.push(&text[from..at]);
            from = at;
            at_end = false;
        }
        match c {
            '\n' => (at_end, in_ticks, mark) = (true, false, false),
            c if c.is_whitespace() => (at_end, mark) = (at_end || mark, false),
            '`' => (in_ticks, mark) = (!in_ticks, false),
            '.' | '!' | '?' | '…' => mark = !in_ticks,
            // A mark that closes a quote or a bracket after the dot.
            '"' | '\'' | '”' | '’' | ')' | ']' => {}
            _ => mark = false,
        }
    }
    out.push(&text[from..]);
    out
}

fn is_tool_note(sentence: &str, tools: &[String]) -> bool {
    let bare = |word: &str| lower(word.trim_matches(|c: char| !c.is_alphanumeric()));
    let words: Vec<&str> = sentence.split_whitespace().collect();
    let of_itself = words.iter().any(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’');
        matches!(word, "I" | "I'll" | "I’ll" | "I've" | "I’ve" | "I'm" | "I’m")
    });
    of_itself
        && words.iter().enumerate().any(|(at, word)| {
            // The name between its backticks, whatever stands around them: "(`done`)."
            let Some(name) = word.find('`').zip(word.rfind('`')).filter(|(open, close)| open < close).map(|(open, close)| &word[open + 1..close])
            else {
                return false;
            };
            if !tools.iter().any(|tool| tool == name) {
                return false;
            }
            let before = words[..at].iter().rev().map(|word| bare(word)).find(|word| word != "the");
            let after = words.get(at + 1).map(|word| bare(word));
            after.as_deref() == Some("tool") || before.is_some_and(|word| CALLS_IT.contains(&word.as_str()))
        })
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
    // A route after the method of a request: POST /api/checkout. Each
    // slash that was said joins the part after it, up to a part that
    // something hangs on ("checkout'ta") or that is no part of a route.
    let mut at = 0;
    while at < tokens.len() {
        if is_method(&tokens[at]) {
            let mut route = String::new();
            let mut next = at + 1;
            loop {
                let said = slash(&tokens, next);
                let Some(part) = tokens.get(next + said).filter(|part| said > 0 && is_route_part(part)) else { break };
                route.push('/');
                route.push_str(part);
                next += said + 1;
                if !parts(part).1.is_empty() {
                    break;
                }
            }
            if !route.is_empty() {
                tokens.splice(at + 1..next, [route]);
            }
        }
        at += 1;
    }
    // A time of day after "saat": "saat 14 37" is saat 14:37, as the
    // screen has it. Not "saat 9 10 arası", which is between two hours.
    let mut at = 0;
    while at + 2 < tokens.len() {
        let between = tokens.get(at + 3).is_some_and(|next| lower(next).starts_with("aras"));
        // (In a line that is still being said, the word after the
        // minutes has to be there, unless something hangs on them.)
        let closed = !open || !parts(&tokens[at + 2]).1.is_empty() || whole(&tokens, at + 3);
        if lower(&tokens[at]) == "saat" && is_time(&tokens[at + 1], &tokens[at + 2]) && !between && closed {
            let joined = format!("{}:{}", tokens[at + 1], tokens[at + 2]);
            tokens.splice(at + 1..at + 3, [joined]);
        }
        at += 1;
    }
    // A code with a hyphen in it: "E tire 4071" is E-4071. Capital
    // letters, a said hyphen and a number in digits.
    let mut at = 0;
    while at + 2 < tokens.len() {
        if is_code_letters(&tokens[at])
            && joint(&tokens, at + 1) == Some(('-', 1))
            && is_code_number(&tokens[at + 2])
            // (In a line that is still being said, the number may grow
            // until a word follows it.)
            && (!open || whole(&tokens, at + 2))
        {
            let joined = format!("{}-{}", tokens[at], tokens[at + 2]);
            tokens.splice(at..at + 3, [joined]);
        }
        at += 1;
    }
    // A slash before a path, from the right, so that every folder joins.
    // A hyphen or an underscore that was said inside a name joins the
    // same way, also only before a path: "old tire api.ts" is old-api.ts,
    // and "ui tire kit slash button.tsx" is ui-kit/button.tsx.
    let mut at = tokens.len();
    while at > 0 {
        at -= 1;
        // The name of a branch takes its marks as a path does: "feature
        // slash kargo tire takibi branch'indesiniz".
        let is_path_at = |tokens: &[String], at: usize| tokens.get(at).is_some_and(|t| is_path(t)) || is_branch_at(tokens, at);
        // The transcript writes a slash twice now and then: "src bölü bölü
        // cart.rs". It is one slash, and the first "bölü" is no folder.
        let mut said = slash(&tokens, at + 1);
        if said > 0 {
            said += slash(&tokens, at + 1 + said);
        }
        let in_a_slash = slash(&tokens, at) > 0 || (at > 0 && slash(&tokens, at - 1) == 2);
        if said > 0 && !in_a_slash && is_name(&tokens[at]) && is_path_at(&tokens, at + 1 + said) {
            let joined = format!("{}/{}", tokens[at], tokens[at + 1 + said]);
            tokens.splice(at..at + 2 + said, [joined]);
            continue;
        }
        // "rex alt tire mcp.py" is rex_mcp.py: the "alt" belongs to the
        // underscore, and is no name before a hyphen.
        let of_an_underscore = at > 0 && joint(&tokens, at).is_some_and(|(mark, _)| mark == '_') && is_base(&tokens[at - 1]);
        if let Some((mark, said)) = joint(&tokens, at + 1)
            && !of_an_underscore
            && is_base(&tokens[at])
            && is_path_at(&tokens, at + 1 + said)
        {
            let joined = format!("{}{mark}{}", tokens[at], tokens[at + 1 + said]);
            tokens.splice(at..at + 2 + said, [joined]);
        }
    }
    // A folder that begins with a dot, said with it: .github/workflows/ci.yml.
    let mut at = 0;
    while at + 1 < tokens.len() {
        let first = tokens[at + 1].split('/').next().unwrap_or_default().to_ascii_lowercase();
        if is_dot(&tokens[at]) && tokens[at + 1].contains('/') && is_path(&tokens[at + 1]) && DOT_FOLDERS.contains(&first.as_str()) {
            let joined = format!(".{}", tokens[at + 1]);
            tokens.splice(at..at + 2, [joined]);
        }
        at += 1;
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
    /// The newest last.
    known: Vec<Name>,
}

struct Name {
    /// As it was read.
    text: String,
    /// Its parts in lower case: "src", "auth", "session", "ts".
    parts: Vec<String>,
    /// Where each part begins in `text`.
    at: Vec<usize>,
    /// The marks between one part and the next: "/", "/", ".".
    marks: Vec<String>,
}

fn is_mark(c: char) -> bool {
    matches!(c, '/' | '.' | '_' | '-')
}

/// [`lower`] for the parts of a name. A Greek sigma at the end of a word
/// is the same letter as one inside it: a word that grows by a letter
/// must still begin as it did.
fn fold(s: &str) -> String {
    lower(s).replace('ς', "σ")
}

/// The parts of a word between its marks, as (where a part begins, the
/// part as it stands).
fn pieces(word: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut begun = None;
    for (at, c) in word.char_indices() {
        match (begun, is_mark(c)) {
            (None, false) => begun = Some(at),
            (Some(from), true) => {
                found.push((from, &word[from..at]));
                begun = None;
            }
            _ => {}
        }
    }
    if let Some(from) = begun {
        found.push((from, &word[from..]));
    }
    found
}

/// A word as its parts in lower case and the marks between them. Marks
/// before the first part and after the last are left out.
fn spelled(word: &str) -> (Vec<String>, Vec<String>) {
    let pieces = pieces(word);
    let parts = pieces.iter().map(|(_, part)| fold(part)).collect();
    let marks = pieces.windows(2).map(|pair| word[pair[0].0 + pair[0].1.len()..pair[1].0].to_string()).collect();
    (parts, marks)
}

/// Endings that are words of their own in a sentence: "errors go away",
/// "the cargo lock". A name with such an ending is written from bare
/// words only where "dosya..." follows it, or where a Turkish ending
/// hangs on it ("main go'da").
const WORD_ENDINGS: &[&str] = &["go", "lock"];

/// The marks that a word has before its first part: "_" of "_app.tsx".
fn lead_of(word: &str) -> &str {
    &word[..word.find(|c: char| !is_mark(c)).unwrap_or(word.len())]
}

impl Name {
    /// A name of a file: parts joined by marks, the last a file's ending
    /// in small letters after a dot.
    fn of(text: &str) -> Option<Name> {
        let pieces = pieces(text);
        let (parts, marks) = spelled(text);
        let ending = parts.last()?;
        let file = parts.len() >= 2
            && listed(ENDINGS, ending)
            && marks.last().is_some_and(|mark| mark.ends_with('.'))
            && text.ends_with(ending.as_str())
            && parts.iter().map(|part| part.chars().count()).sum::<usize>() >= 4
            // `self.lock` is a field, not a file.
            && !matches!(parts[0].as_str(), "self" | "this" | "cls");
        file.then(|| Name { text: text.to_string(), at: pieces.iter().map(|(at, _)| *at).collect(), parts, marks })
    }

    /// The parts at which a reply may begin the name: its first, and each
    /// one after a slash. Of `src/auth/session.ts` a reply may say only
    /// "session ts".
    fn starts(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.parts.len() - 1).filter(|&part| part == 0 || self.marks[part - 1].contains('/'))
    }

    /// The name from one of its parts on, as it was read: from the
    /// slash before that part. Of "pages/_app.tsx" that is "_app.tsx".
    fn from(&self, part: usize) -> &str {
        if part == 0 {
            return &self.text;
        }
        let mark = &self.marks[part - 1];
        let after_slash = mark.rfind('/').map_or(mark.len(), |slash| mark.len() - slash - 1);
        &self.text[self.at[part] - after_slash..]
    }

    /// Whether two names are said with the same words: "old_name.ts" and
    /// "old-name.ts".
    fn sounds_like(&self, start: usize, other: &Name, from: usize) -> bool {
        self.parts[start..] == other.parts[from..]
    }
}

impl Names {
    /// How many names are kept. The one read longest ago goes first.
    const KEEPS: usize = 500;

    /// Take the names of files out of a text.
    pub fn learn(&mut self, text: &str) {
        let mut rest = text;
        while let Some(begin) = rest.find(|c: char| c.is_alphanumeric() || is_mark(c)) {
            let before = &rest[..begin];
            let mut word = &rest[begin..];
            if before.ends_with("\u{1b}[") {
                // A colour of a terminal, "ESC[35m": its digits and its
                // letter are no part of the word after it.
                let code = word.find(|c: char| c.is_ascii_alphabetic()).map_or(word.len(), |letter| letter + 1);
                word = &word[code..];
            } else if before.ends_with('\\') && word.starts_with(['n', 't', 'r']) {
                // A line's end or a tab as a text in JSON writes it: "\n", "\t".
                word = &word[1..];
            }
            let end = word.find(|c: char| !(c.is_alphanumeric() || is_mark(c))).unwrap_or(word.len());
            let (word, after) = word.split_at(end);
            rest = after;
            if before.ends_with('@') {
                // "name@mail.rs" is an address.
                continue;
            }
            if let Some(inside) = after.strip_prefix('(') {
                // `response.json()` is a call, not a file. A place in a
                // file is none: "session.ts(42,5): error".
                let inside = &inside[..inside.find(')').unwrap_or(inside.len())];
                if inside.is_empty() || !inside.chars().all(|c| c.is_ascii_digit() || c == ',' || c == ':') {
                    continue;
                }
            }
            // Dots in a row end a word: "Writing session.ts...done".
            for (nth, word) in word.split("..").enumerate() {
                // What follows such dots begins with none of them.
                self.learn_word(if nth > 0 { word.trim_start_matches('.') } else { word });
            }
        }
    }

    fn learn_word(&mut self, word: &str) {
        // "./todo.md", "../todo.md" and "/abs/todo.md" lose what stands
        // before the first folder, and so do the "a/" and "b/" of a diff.
        // One dot that begins a name stays: ".github/workflows/deploy.yml".
        let mut word = word.trim_end_matches(['.', '/', '-']);
        loop {
            let before = word;
            word = word.strip_prefix("./").or_else(|| word.strip_prefix("../")).unwrap_or(word);
            word = word.trim_start_matches(['/', '-']);
            if word.starts_with("..") {
                word = word.trim_start_matches('.');
            }
            if let Some((folder, inner)) = word.split_once('/')
                && folder.chars().count() == 1
                && folder.chars().all(char::is_alphabetic)
            {
                word = inner;
            }
            if word == before {
                break;
            }
        }
        if let Some(name) = Name::of(word) {
            self.keep(name);
        }
    }

    /// Take over the names of another list, which is left empty.
    pub fn take(&mut self, from: &mut Names) {
        for name in from.known.drain(..) {
            self.keep(name);
        }
    }

    /// A name that is read again counts as read now.
    fn keep(&mut self, name: Name) {
        self.known.retain(|known| known.text != name.text);
        if self.known.len() >= Self::KEEPS {
            self.known.remove(0);
        }
        self.known.push(name);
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
    let end = rest.find(|c: char| !(c.is_alphanumeric() || is_mark(c))).unwrap_or(rest.len());
    let word = rest[..end].trim_end_matches(is_mark);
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

/// Set the tokens from `at` on against a name from its part `start` on.
/// `open` says that the text is of a reply that is still being said: its
/// last word may grow, and more words may come.
fn fit(tokens: &[&str], at: usize, name: &Name, start: usize, open: bool) -> Fit {
    let (parts, marks) = (&name.parts[start..], &name.marks[start..]);
    let waits = |begun: bool| if open && begun { Fit::Begins } else { Fit::No };
    let (mut token, mut part) = (at, 0);
    // The token before was a word for a mark. The name's ending stood as
    // a word of its own, and with a Turkish ending on it.
    let (mut after_mark_word, mut bare_ending, mut suffixed) = (false, false, false);
    // Something hangs on the name's last word: "md,", "md'yi".
    let mut hangs = false;
    while part < parts.len() {
        let Some(&text) = tokens.get(token) else { return waits(part > 0) };
        let last = token + 1 == tokens.len();
        if text.is_empty() && last {
            // The text ends in a space: the next word is yet to come.
            return waits(part > 0);
        }
        let (before, word, after) = word_of(text);
        // A quote or a bracket may open the first word. Marks that are
        // joined to a word are its own: ".github", "-app".
        let joined = &before[before.trim_end_matches(is_mark).len()..];
        if token > at && !before.is_empty() {
            return Fit::No;
        }
        let grows = open && last;
        let (mut said, mut said_marks) = spelled(word);
        // Marks before the word are the name's own at that place, or
        // none: "_app" does not begin "app.ts".
        let own = if token == at { lead_of(name.from(start)) } else { &marks[part.saturating_sub(1)] };
        let lead = format!("{joined}{}", lead_of(word));
        if !lead.is_empty() && !(if token == at { lead == own } else { part > 0 && own.ends_with(&lead) }) {
            return Fit::No;
        }
        if said.is_empty() {
            // Marks alone, "_": a part may yet follow them.
            return waits(part > 0 && last && before.is_empty() && after.chars().all(is_mark));
        }
        if part > 0 && !after_mark_word && said.len() == 1 {
            if after.is_empty() && listed(MARK_WORDS, &said[0]) {
                // "src bölü auth": the word for a mark, between two parts.
                after_mark_word = true;
                token += 1;
                continue;
            }
            let joining = !after.is_empty() && after.chars().all(is_mark) && listed(MARK_WORDS, &said[0]);
            let partly = after.is_empty() && MARK_WORDS.iter().any(|mark| lower(mark).starts_with(&said[0]));
            if grows && (joining || partly) {
                // "src böl", "src bölü/": such a word that is not whole
                // yet, or that an earlier rule is joining to what follows.
                return Fit::Begins;
            }
        }
        if part > 0 && !after_mark_word && said.len() > 1 && listed(MARK_WORDS, &said[0]) {
            // "src bölü/auth/session.ts": joined on by an earlier rule.
            said.remove(0);
            said_marks.remove(0);
        }
        // The mark before this word was said: "package nokta json".
        let mark_said = std::mem::take(&mut after_mark_word);
        let count = said.len();
        if part + count > parts.len() || said[..count - 1] != parts[part..part + count - 1] || said_marks[..] != marks[part..part + count - 1] {
            // Not the name's parts, or with other marks between them than
            // the name has: "user-service.ts" is not "user/service.ts".
            return Fit::No;
        }
        let wanted = &parts[part + count - 1];
        if said[count - 1] != *wanted {
            // The last word of a reply that is still being said may grow.
            return waits(grows && after.is_empty() && wanted.starts_with(&said[count - 1]));
        }
        part += count;
        token += 1;
        if part == parts.len() {
            if token - at == 1 {
                // One word with its marks: it is left as it was said.
                return Fit::Whole(1);
            }
            bare_ending = count == 1 && !mark_said;
            hangs = !after.is_empty();
            if bare_ending && parts.len() == 2 && word.chars().any(char::is_uppercase) {
                // Two bare words, the second in capitals: "Server TS" is
                // a language, "index JS" a kind of file. An ending is
                // written down in small letters.
                return Fit::No;
            }
            if bare_ending && listed(WORD_ENDINGS, &parts[parts.len() - 1]) && !after.is_empty() {
                if !after.starts_with(['\'', '’']) {
                    // "Where should the config go?": a sentence.
                    return Fit::No;
                }
                // "main go'da": the ending of a Turkish word hangs on it.
                suffixed = true;
            }
            if grows && after.chars().all(is_mark) {
                // "todo md" may yet become "todo mdx", and "todo md."
                // "todo md.x".
                return Fit::Begins;
            }
        } else if grows && after.chars().all(is_mark) && marks[part - 1].starts_with(after) {
            // "session." may yet become "session.ts": the mark that
            // hangs on the word is the name's own.
            return Fit::Begins;
        } else if !after.is_empty() {
            // Something hangs on the word: the name does not go on.
            return Fit::No;
        }
    }
    if bare_ending && !suffixed && !hangs && (parts.len() == 2 || listed(WORD_ENDINGS, &parts[parts.len() - 1])) {
        // The word after the name can make it a sentence.
        let needs_file_word = listed(WORD_ENDINGS, &parts[parts.len() - 1]);
        // "limits md ve todo md dosyalarını": after a word that joins
        // two names, the files are these files.
        let in_list = at > 0 && (tokens[at - 1].ends_with(',') || matches!(lower(word_of(tokens[at - 1]).1).as_str(), "ve" | "veya" | "ile" | "da" | "and" | "or"));
        let of_a_kind = parts.len() == 2 && !in_list;
        let next = tokens.get(token).copied().unwrap_or("");
        let last = token + 1 >= tokens.len();
        let (before, word, after) = word_of(next);
        let word = lower(word);
        // The word may still grow, or is yet to come.
        let grows = open && last && before.is_empty() && after.chars().all(is_mark);
        if of_a_kind && word.starts_with("dosyalar") && before.is_empty() {
            // "test ts dosyalarını": files of a kind, not one file.
            return Fit::No;
        }
        if grows && ((of_a_kind && "dosyalar".starts_with(&word)) || (needs_file_word && "dosya".starts_with(&word))) {
            return Fit::Begins;
        }
        if needs_file_word && !(before.is_empty() && word.starts_with("dosya")) {
            // "errors go": an ending that is a word too. The words are a
            // name only before "dosyasında".
            return Fit::No;
        }
    }
    Fit::Whole(token - at)
}

/// Write the names of files as the call has read them: "src auth session
/// ts" becomes "src/auth/session.ts" when that name is in `names`, and
/// "todo md'yi" becomes "todo.md'yi". Words for the marks may stand
/// between the parts ("src bölü auth"), and a part of a path is written
/// as that part ("session ts" of the name above).
///
/// Nothing is written that was not read. A name is written only where
/// all of its parts stand in their order, next to each other, as words
/// of their own or with the name's own marks. A word that has its marks
/// already is left as it was said.
///
/// `open` is for a reply that is still being said. Words at its end that
/// begin a name wait until the name is whole or turns out to be something
/// else, so that no word is shown and then taken back. The first of them
/// is shown where the name begins with it. When the name is written, that
/// word gets the name's own marks and its letters their case: "readme"
/// becomes "README.md", and "github" ".github/workflows".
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
        let last = at + 1 == tokens.len();
        let (before, word, after) = word_of(tokens[at]);
        let Some(first) = spelled(word).0.into_iter().next() else {
            if open && last && !tokens[at].is_empty() {
                // Marks that open a word, with the word yet to come: "`"
                // before "src", "`_" before "discount". They wait for it.
                break;
            }
            out.push(tokens[at].to_string());
            at += 1;
            continue;
        };
        // The name with the most parts that is whole here, and the names
        // that may be on their way.
        let mut whole: Option<(usize, &Name, usize)> = None;
        let mut unclear = false;
        let mut coming: Vec<&str> = Vec::new();
        for name in &names.known {
            for start in name.starts() {
                let part = &name.parts[start];
                if !(*part == first || (open && last && part.starts_with(&first))) {
                    continue;
                }
                match fit(&tokens, at, name, start, open) {
                    Fit::Whole(taken) => match whole {
                        // Two names that are said with the same words,
                        // and written with other marks: which one was
                        // meant is not known.
                        Some((_, best, from)) if best.sounds_like(from, name, start) => unclear |= best.from(from) != name.from(start),
                        Some((_, best, from)) if best.parts.len() - from >= name.parts.len() - start => {}
                        _ => {
                            whole = Some((taken, name, start));
                            unclear = false;
                        }
                    },
                    Fit::Begins => coming.push(name.from(start)),
                    Fit::No => {}
                }
            }
        }
        // Which of two names was meant is not known: the words stay,
        // all of them, so that no end of one is written either.
        let skip = whole.filter(|(taken, ..)| unclear && *taken > 1 && coming.is_empty()).map(|(taken, ..)| taken);
        let whole = whole.filter(|(taken, ..)| *taken > 1 && !unclear).map(|(taken, name, start)| (taken, name.from(start)));
        if !coming.is_empty() {
            // What is said of the name waits. Its first word is shown
            // where every name it may become begins with that word. The
            // name may have marks before it, and its letters another case.
            let said = fold(&format!("{word}{after}"));
            let said = said.trim_start_matches(is_mark);
            if coming.iter().copied().chain(whole.map(|(_, text)| text)).all(|text| fold(text.trim_start_matches(is_mark)).starts_with(said)) {
                out.push(tokens[at].to_string());
            }
            break;
        }
        match whole {
            Some((taken, text)) => {
                let (.., hangs) = word_of(tokens[at + taken - 1]);
                // Marks that were joined to the first word are the name's.
                let opens = before.trim_end_matches(is_mark);
                out.push(format!("{opens}{text}{hangs}"));
                at += taken;
            }
            None => {
                let taken = skip.unwrap_or(1);
                out.extend(tokens[at..at + taken].iter().map(|token| token.to_string()));
                at += taken;
            }
        }
    }
    out.join(" ")
}

/// How "sekme" ends, and how "tab" ends in its place. "Sekme" ends in a
/// vowel and "tab" does not, so the letter between the word and its
/// ending goes, and the ending's vowels turn from "e" and "i" to "a" and
/// "ı". ("Sekmeden" is left out: it is also "without a bounce".)
const TAB_ENDINGS: &[(&str, &str)] = &[
    ("", ""),
    ("si", "'ı"),
    ("yi", "'ı"),
    ("ye", "'a"),
    ("nin", "'ın"),
    ("de", "'da"),
    ("deki", "'daki"),
    ("ler", "'lar"),
    ("leri", "'ları"),
    ("lerin", "'ların"),
    ("lerde", "'larda"),
    ("lerden", "'lardan"),
    ("lere", "'lara"),
    ("lerini", "'larını"),
    ("lerinde", "'larında"),
    ("sinde", "'ında"),
    ("sindeki", "'ındaki"),
    ("sini", "'ını"),
    ("sine", "'ına"),
    ("sinden", "'ından"),
    ("sinin", "'ının"),
    ("niz", "'ınız"),
    ("nizde", "'ınızda"),
    ("leriniz", "'larınız"),
];

/// The same for "uç nokta" and "endpoint".
const ENDPOINT_ENDINGS: &[(&str, &str)] = &[
    ("", ""),
    ("sı", "'i"),
    ("yı", "'i"),
    ("ya", "'e"),
    ("da", "'te"),
    ("dan", "'ten"),
    ("nın", "'in"),
    ("sında", "'inde"),
    ("sındaki", "'indeki"),
    ("sını", "'ini"),
    ("sına", "'ine"),
    ("sından", "'inden"),
    ("sının", "'inin"),
    ("lar", "'ler"),
    ("ları", "'leri"),
    ("ların", "'lerin"),
    ("larda", "'lerde"),
];

/// A mark that opens or closes words taken from somewhere else.
fn is_quote(c: char) -> bool {
    matches!(c, '"' | '`' | '“' | '”' | '«' | '»')
}

/// A word in small letters, with its Turkish letters as they are: "ı" is
/// not "i" here, because an ending is told by it.
fn small(word: &str) -> String {
    word.to_lowercase().replace('\u{307}', "")
}

/// A term of software in English, where the model wrote the Turkish word
/// for it in a Turkish reply. The prompt tells the model to keep such a
/// term as the user says it (`language_prompt` in the live call). With
/// that it still wrote "oturum" or "sekme" in about one answer of
/// twenty-three, and "kod kapsamı" for coverage. The user reads the
/// answers and says "session" and "tab".
///
/// The Turkish ending goes on the English word: "oturumu" becomes
/// "session'ı", "sekmesinde" "tab'ında", "uç noktası" "endpoint'i", and
/// "kod kapsamı" "kod coverage'ı".
///
/// Only the model's own words are changed:
/// - A word between quotation marks or backticks stays. It is what a
///   screen or a title says.
/// - "Oturum aç" and "oturumu kapat" stay. They are to sign in and to
///   sign out.
/// - "Kapsam" stays unless it stands after "kod" or "test": it is also
///   the scope of a piece of work.
/// - A form that is not known stays as it is.
///
/// `open` is for a reply that is still being said. Its last word may be
/// half a word, and the word before it may turn out to be "oturum" before
/// "aç", so both wait.
pub fn terms(text: &str, open: bool) -> String {
    let last = text.split('\n').count() - 1;
    text.split('\n').enumerate().map(|(at, line)| terms_line(line, open && at == last)).collect::<Vec<_>>().join("\n")
}

fn terms_line(line: &str, open: bool) -> String {
    let tokens: Vec<&str> = line.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut quoted = false;
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens[at];
        let free = !quoted && !token.chars().any(is_quote);
        for c in token.chars() {
            match c {
                '"' | '`' => quoted = !quoted,
                '“' | '«' => quoted = true,
                '”' | '»' => quoted = false,
                _ => {}
            }
        }
        let half = open && at + 1 == tokens.len();
        match (free && !half).then(|| term_at(&tokens, at, open)).flatten() {
            Some((term, took)) => {
                out.push(term);
                at += took;
            }
            None => {
                out.push(token.to_string());
                at += 1;
            }
        }
    }
    out.join(" ")
}

/// The English term for the word at `at` with what stood around it, and
/// how many tokens it stands for.
fn term_at(tokens: &[&str], at: usize, open: bool) -> Option<(String, usize)> {
    let (before, word, after) = word_of(tokens[at]);
    // A word in capitals is a title or a key, not a word of a sentence.
    if word.is_empty() || !word.chars().all(char::is_alphabetic) || word.chars().skip(1).any(char::is_uppercase) {
        return None;
    }
    let low = small(word);
    let next = tokens.get(at + 1).map(|token| small(word_of(token).1)).unwrap_or_default();
    // The next word is the last of a reply that is still being said: it
    // may be half a word.
    let next_half = open && at + 2 == tokens.len();
    let cased = |term: String| {
        let mut letters = term.chars();
        match letters.next() {
            Some(first) if word.chars().next().is_some_and(char::is_uppercase) => first.to_uppercase().collect::<String>() + letters.as_str(),
            _ => term,
        }
    };
    if let Some(ending) = low.strip_prefix("oturum") {
        // "Oturum açın" is to sign in, and "oturumu kapat" to sign out.
        // "Üç oturum açık" and "bu oturumu açtım" are about sessions.
        let bare = ending.is_empty();
        let sign_in = bare && next.starts_with("aç") && !next.starts_with("açık");
        let sign_out = (bare || ending == "u") && matches!(next.as_str(), "kapat" | "kapatın" | "kapatma" | "kapatmak");
        let signs = sign_in || sign_out;
        // While the next word has not begun, or may still become such a
        // verb, the word waits: it is not shown as a term and taken back.
        let may_sign = next_half && ((bare && "açı".starts_with(next.as_str())) || ((bare || ending == "u") && "kapat".starts_with(next.as_str())));
        if signs || may_sign || ending.chars().count() > 12 {
            return None;
        }
        // "Oturum" has a round vowel last and "session" does not: "-u" is "-ı".
        let ending = ending.replace('u', "ı");
        let term = if ending.is_empty() { "session".to_string() } else { format!("session'{ending}") };
        return Some((format!("{before}{}{after}", cased(term)), 1));
    }
    if let Some(ending) = low.strip_prefix("sekme") {
        let (_, ending) = TAB_ENDINGS.iter().find(|(from, _)| *from == ending)?;
        return Some((format!("{before}{}{after}", cased(format!("tab{ending}"))), 1));
    }
    if low == "uç" && after.is_empty() {
        let token = tokens.get(at + 1)?;
        let (next_before, next_word, next_after) = word_of(token);
        if next_half || !next_before.is_empty() || token.chars().any(is_quote) {
            return None;
        }
        let ending = small(next_word);
        let ending = ending.strip_prefix("nokta")?;
        let (_, ending) = ENDPOINT_ENDINGS.iter().find(|(from, _)| *from == ending)?;
        return Some((format!("{before}{}{next_after}", cased(format!("endpoint{ending}"))), 2));
    }
    if let Some(rest) = low.strip_prefix("kapsam") {
        let earlier = at.checked_sub(1).map(|i| small(word_of(tokens[i]).1)).unwrap_or_default();
        if !matches!(earlier.as_str(), "kod" | "test") || rest.chars().count() > 8 {
            return None;
        }
        // "Kapsama" and "kapsaması" are the same word with another ending.
        let ending = match rest {
            "a" => "",
            rest => rest.strip_prefix("as").unwrap_or(rest),
        };
        let term = if ending.is_empty() { "coverage".to_string() } else { format!("coverage'{ending}") };
        return Some((format!("{before}{}{after}", cased(term)), 1));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translated_term_is_written_back_in_english() {
        for (said, written) in [
            ("Şu an üç oturum açık.", "Şu an üç session açık."),
            ("Login oturumu sizi bekliyor.", "Login session'ı sizi bekliyor."),
            ("Oturumları listeledim.", "Session'ları listeledim."),
            ("Bu oturumda Claude bir soru soruyor.", "Bu session'da Claude bir soru soruyor."),
            ("Rate limit oturumuna geçtim.", "Rate limit session'ına geçtim."),
            ("O oturumundaki testler geçti, oturumlarınız hazır.", "O session'ındaki testler geçti, session'larınız hazır."),
            ("Claude'un \"Rebase\" adında bir oturumu görünmüyor.", "Claude'un \"Rebase\" adında bir session'ı görünmüyor."),
            (
                "Bu pencerede üç sekme var ve şu an \"Sepet indirimi\" sekmesi açık.",
                "Bu pencerede üç tab var ve şu an \"Sepet indirimi\" tab'ı açık.",
            ),
            ("İkinci sekmede zsh çalışıyor, sekmeleri saydım.", "İkinci tab'da zsh çalışıyor, tab'ları saydım."),
            ("En çok hata checkout uç noktasında.", "En çok hata checkout endpoint'inde."),
            ("Uç nokta 214 hata verdi (uç noktası: checkout).", "Endpoint 214 hata verdi (endpoint'i: checkout)."),
            ("Kod kapsamı yüzde 87.", "Kod coverage'ı yüzde 87."),
            ("Genel kod kapsamının yüzde 87 olduğunu söyledi.", "Genel kod coverage'ının yüzde 87 olduğunu söyledi."),
            ("Kod kapsaması yüzde 87, test kapsama oranı düşük.", "Kod coverage'ı yüzde 87, test coverage oranı düşük."),
            ("İlk satır.\nSonra bu oturumu açtım.", "İlk satır.\nSonra bu session'ı açtım."),
        ] {
            assert_eq!(terms(said, false), written);
        }
    }

    #[test]
    fn what_a_screen_says_and_what_is_no_term_stays() {
        for said in [
            // What a screen or a title says.
            "Ekranda \"Oturum süresi doldu\" yazıyor.",
            "Düğmenin üzerinde `Yeni sekme` yazıyor.",
            "Başlık “Oturum yönetimi” olarak görünüyor.",
            // To sign in and to sign out.
            "Devam etmek için oturum açmanız gerekiyor.",
            "Oturum açın ve tekrar deneyin.",
            "Oturumu kapat düğmesi sağ üstte.",
            "Oturum kapatma süresi 30 dakika.",
            // Other words that begin alike, and forms that are not known.
            "Bu işin kapsamı geniş.",
            "Top sekmeden kaleye girdi.",
            "Uç noktalarımızdan biri.",
            "OTURUM",
            // English already.
            "Session'ı öne getirdim, üç tab var.",
            "",
        ] {
            assert_eq!(terms(said, false), said);
        }
    }

    #[test]
    fn a_reply_that_is_still_being_said_waits_with_a_term() {
        // The last word may be half a word.
        assert_eq!(terms("Şu an üç oturum", true), "Şu an üç oturum");
        assert_eq!(terms("Şu an üç oturum v", true), "Şu an üç session v");
        assert_eq!(terms("Şu an üç oturum var", true), "Şu an üç session var");
        // The word after "oturum" may make it "to sign in".
        for so_far in ["Önce oturum ", "Önce oturum a", "Önce oturum aç", "Önce oturum açı", "Önce oturum açın", "Sonra oturumu kap", "Sonra oturumu kapat"] {
            assert_eq!(terms(so_far, true), so_far);
        }
        assert_eq!(terms("Üç oturum açık", true), "Üç session açık");
        assert_eq!(terms("Bir uç nokta", true), "Bir uç nokta");
        assert_eq!(terms("Bir uç nokta var", true), "Bir endpoint var");
        // No word is taken back once it has stood: the reply only grows.
        let whole = "Bu pencerede üç sekme var ve Login oturumu sizi bekliyor, kod kapsamı yüzde 87.";
        let mut before = String::new();
        for end in whole.char_indices().map(|(at, _)| at).chain([whole.len()]) {
            let shown = terms(&whole[..end], true);
            let settled = shown.rsplit_once(' ').map_or("", |(head, _)| head);
            let kept = before.rsplit_once(' ').map_or("", |(head, _)| head);
            let kept = kept.rsplit_once(' ').map_or("", |(head, _)| head);
            assert!(settled.starts_with(kept), "{before:?} then {shown:?}");
            before = shown;
        }
        assert_eq!(terms(whole, false), "Bu pencerede üç tab var ve Login session'ı sizi bekliyor, kod coverage'ı yüzde 87.");
    }

    fn read(text: &str) -> Names {
        let mut names = Names::default();
        names.learn(text);
        names
    }

    fn known(names: &Names) -> Vec<&str> {
        names.known.iter().map(|name| name.text.as_str()).collect()
    }

    /// A text without the marks of names and the case of letters: what
    /// may change in a word that was shown, when its name is written.
    fn plain(text: &str) -> String {
        fold(text).chars().filter(|c| !is_mark(*c)).collect()
    }

    #[test]
    fn the_names_of_files_are_taken_from_what_was_read() {
        let names = read(
            "Edit `src/auth/session.ts` (line 42) and ./todo.md, then ../README.md. See limits.md: it is long. \
             bitti.Sonra e.g. v2.1.0 at src/go, tests/payment.test.ts and .github/workflows/deploy.yml. Also özet.md, \
             ...notes.txt and /abs/.config/app.toml. ~/.claude/settings.json lib/__init__.py \
             src/cart/total.ts(42,5): error TS2345 and src/cart/tax.ts(7:2). db.py is short. \
             diff --git a/package.json b/package.json; Writing src/out.rs...done \
             {\"text\":\"modified:\\n\\tsrc/api/user.ts\\n\\tplan.md\"} \u{1b}[35msrc/red.ts\u{1b}[0m",
        );
        assert_eq!(
            known(&names),
            [
                "src/auth/session.ts", "todo.md", "README.md", "limits.md", "tests/payment.test.ts",
                ".github/workflows/deploy.yml", "özet.md", "notes.txt", "abs/.config/app.toml", ".claude/settings.json",
                "lib/__init__.py", "src/cart/total.ts", "src/cart/tax.ts", "db.py", "package.json", "src/out.rs",
                "src/api/user.ts", "plan.md", "src/red.ts",
            ]
        );
        // What ends like a file and is none: calls, and two sentences
        // with no space between them.
        let none = read(
            "const data = await response.json(); Open Settings.Go to Privacy. Run build.sh() now. SETUP.MD save.py(self) \
             john.doe@mail.rs self.lock this.json a.md",
        );
        assert!(known(&none).is_empty(), "{:?}", known(&none));
        // A name that is read again counts as read now.
        let mut names = read("alpha.rs beta.rs alpha.rs");
        assert_eq!(known(&names), ["beta.rs", "alpha.rs"]);
        // The list has an end.
        for n in 0..Names::KEEPS + 10 {
            names.learn(&format!("file{n}.rs"));
        }
        assert_eq!(names.known.len(), Names::KEEPS);
        assert_eq!(names.known.last().unwrap().text, format!("file{}.rs", Names::KEEPS + 9));
        // A path of many folders is one name. What was read before a long
        // listing is known until the list is full, and again once it is
        // read again.
        let said = "Hata src auth session ts dosyasında.";
        let mut names = read("src/auth/session.ts");
        for n in 0..Names::KEEPS - 1 {
            names.learn(&format!("modified: packages/app{n}/src/file{n}.ts"));
        }
        assert_eq!(named(said, &names, false), "Hata src/auth/session.ts dosyasında.");
        names.learn("packages/last/src/one.ts");
        assert_eq!(named(said, &names, false), said);
        names.learn("see src/auth/session.ts again");
        assert_eq!(named(said, &names, false), "Hata src/auth/session.ts dosyasında.");
        // One list takes over another.
        let (mut all, mut new) = (read("alpha.rs"), read("beta.rs alpha.rs"));
        all.take(&mut new);
        assert!(new.known.is_empty());
        assert_eq!(known(&all), ["beta.rs", "alpha.rs"]);
    }

    #[test]
    fn a_name_said_in_bare_words_is_written_as_it_was_read() {
        let names = read(
            "src/auth/session.ts todo.md README.md limits.md tests/payment.test.ts src/shipping/old-api.ts src/cart.rs \
             pages/_app.tsx .github/workflows/deploy.yml lib/__init__.py",
        );
        let named = |text: &str| super::named(text, &names, false);
        assert_eq!(named("Claude src auth session ts dosyasında hatayı buldu."), "Claude src/auth/session.ts dosyasında hatayı buldu.");
        // What hangs on the last word stays, and what stands before the first.
        assert_eq!(named("todo md'yi güncelledi."), "todo.md'yi güncelledi.");
        assert_eq!(named("(`limits md` ve \"todo md\")."), "(`limits.md` ve \"todo.md\").");
        assert_eq!(named("Seçenekler: limits md, todo md."), "Seçenekler: limits.md, todo.md.");
        // A part of a path is written as that part.
        assert_eq!(named("session ts'deki hata"), "session.ts'deki hata");
        assert_eq!(named("auth session ts dosyası"), "auth/session.ts dosyası");
        // Parts that have a mark already, where it is the name's own.
        assert_eq!(named("src auth session.ts dosyası"), "src/auth/session.ts dosyası");
        assert_eq!(named("src/cart rs ve src/shipping old api.ts"), "src/cart.rs ve src/shipping/old-api.ts");
        // Words for the marks, also where an earlier rule joined one on.
        assert_eq!(named("src bölü auth bölü session nokta ts"), "src/auth/session.ts");
        assert_eq!(named("src bölü/auth/session.ts, sonra"), "src/auth/session.ts, sonra");
        assert_eq!(named("tests payment test ts geçti"), "tests/payment.test.ts geçti");
        // The name as it was read: its letters' case, its marks, a dot
        // or a line that begins it.
        assert_eq!(named("readme md dosyası"), "README.md dosyası");
        assert_eq!(named("pages app tsx içinde"), "pages/_app.tsx içinde");
        assert_eq!(named("app tsx ve _app tsx içinde"), "_app.tsx ve _app.tsx içinde");
        assert_eq!(named("lib init py boş"), "lib/__init__.py boş");
        assert_eq!(named("github workflows deploy yml dosyasını açtım"), ".github/workflows/deploy.yml dosyasını açtım");
        assert_eq!(named("(.github workflows deploy yml)"), "(.github/workflows/deploy.yml)");
        // A path's ending may be in capitals: the words before it are
        // no sentence.
        assert_eq!(named("src auth session TS dosyası"), "src/auth/session.ts dosyası");
        // A word that has its marks already is left as it was said: also
        // one with other marks, which is another file.
        for same in [
            "src/auth/session.ts zaten doğru",
            "Session.TS ve README.MD",
            "Yeni auth-session.ts dosyasını oluşturdum.",
            "Yeni auth_session.ts dosyasını oluşturdum.",
            "src-auth/session.ts",
            "_todo md dosyası",
            "pages -app tsx",
        ] {
            assert_eq!(named(same), same);
        }
        // Not all parts, not in their order, or not next to each other: as it was said.
        for same in [
            "session dosyasında ts var", "ts session", "src ve auth ve session", "todo, md", "todo. Md dosyası", "bölü nokta",
            "auth nokta", "bir todo listesi", "md todo", "src nokta nokta auth", "",
        ] {
            assert_eq!(named(same), same);
        }
        // One word for a mark between two parts, not two.
        assert_eq!(named("src nokta nokta auth nokta nokta session ts"), "src nokta nokta auth nokta nokta session.ts");
        // A name that was not read is not written, however likely.
        assert_eq!(named("discount ts dosyası"), "discount ts dosyası");
        // Two names that are said with the same words: which one is not
        // known, and no end of one is written either.
        let alike = read("old_name.ts old-name.ts lib/util.ts app/util.ts src/user/service.ts src/user-service.ts");
        for said in ["old name ts dosyasını old name ts olarak yeniden adlandırdım.", "user service ts dosyası."] {
            assert_eq!(super::named(said, &alike, false), said);
        }
        // The same file in two folders is the same name where only the file is said.
        assert_eq!(super::named("util ts içinde", &alike, false), "util.ts içinde");
        // Lines are kept.
        assert_eq!(named("todo md\nlimits md\n"), "todo.md\nlimits.md\n");
        // With nothing read, nothing is done.
        assert_eq!(super::named("todo md", &Names::default(), false), "todo md");
    }

    #[test]
    fn words_that_are_a_sentence_stay_one() {
        let names = read(
            "internal/errors.go cmd/main.go cmd/server.go package.json data/response.json Cargo.lock Cargo.toml config.go \
             server.ts src/test.ts index.js bir.md Package.swift diff --git a/package.json b/README.md",
        );
        let named = |text: &str| super::named(text, &names, false);
        for same in [
            // An ending that is a word too.
            "These errors go away once the fix is in.",
            "Internal errors go to the log.",
            "The cargo lock is held by another process.",
            "errors go",
            "Where should the config go? Dosyalar src altında.",
            "Let the errors go. Dosya sayısı: 3.",
            "errors go file by file through the log.",
            // Two words, the second in capitals: a language, a kind of file.
            "Server Go ile yazılmış, client ise TypeScript.",
            "Server TS ile yazılmış, client ise JS.",
            "Yeni bir MD dosyası oluşturdum.",
            "Bütün test TS dosyalarını güncelledim.",
            "index JS tarafında bir sorun var",
            "API'den gelen response JSON formatında dönüyor.",
            // Files of a kind, not one file.
            "Bütün test ts dosyalarını güncelledim.",
            "errors go dosyalarını topladım",
        ] {
            assert_eq!(named(same), same);
        }
        // After a word that joins two names, the files are these files.
        let list = read("limits.md todo.md src/api/payment.ts tests/payment.test.ts");
        assert_eq!(
            super::named("limits md veya todo md dosyalarından hangisini, payment ts ile payment test ts dosyalarını", &list, false),
            "limits.md veya todo.md dosyalarından hangisini, payment.ts ile payment.test.ts dosyalarını"
        );
        assert_eq!(super::named("Bütün todo md dosyalarını sil", &list, false), "Bütün todo md dosyalarını sil");
        assert_eq!(super::named("limits md ve todo md ", &list, true), "limits.md ve todo.md ");
        // The "a/" and "b/" of a diff are no folders.
        assert_eq!(named("There is a package json at the root."), "There is a package.json at the root.");
        assert_eq!(named("Plan b readme md"), "Plan b README.md");
        // A Turkish ending on an ending that is a word too.
        assert_eq!(named("main go'da hata var."), "main.go'da hata var.");
        assert_eq!(named("Bu Package swift dosyasını içeriyor."), "Bu Package.swift dosyasını içeriyor.");
        // An ending in small letters that is no word of its own.
        assert_eq!(named("package json'ı da güncelledi, Cargo toml'a ekledi"), "package.json'ı da güncelledi, Cargo.toml'a ekledi");
        assert_eq!(named("server ts dosyasında"), "server.ts dosyasında");
        // One that is a word, before a word for a file.
        assert_eq!(named("errors go dosyasında bir hata var"), "errors.go dosyasında bir hata var");
        assert_eq!(named("internal errors go dosyası"), "internal/errors.go dosyası");
        assert_eq!(named("cargo lock dosyası değişti"), "Cargo.lock dosyası değişti");
        // With the dot said or written, the ending is no word of its own.
        assert_eq!(named("internal errors.go değişti"), "internal/errors.go değişti");
        assert_eq!(named("package nokta json değişti"), "package.json değişti");
        // While it is said, such words wait for the word after them, and
        // a sentence's end settles them at once.
        let so_far = |text: &str| super::named(text, &names, true);
        assert_eq!(so_far("These errors go"), "These errors");
        assert_eq!(so_far("These errors go "), "These errors");
        assert_eq!(so_far("These errors go a"), "These errors go a");
        assert_eq!(so_far("That is where the errors go."), "That is where the errors go.");
        assert_eq!(so_far("Bak errors go dos"), "Bak errors");
        assert_eq!(so_far("Bak errors go dosyasında"), "Bak errors.go dosyasında");
        assert_eq!(so_far("Server TS"), "Server TS");
        // Two bare words wait for the first letters of the next word:
        // it may make them files of a kind.
        assert_eq!(so_far("Bak server ts "), "Bak server");
        assert_eq!(so_far("Bak server ts dosya"), "Bak server");
        assert_eq!(so_far("Bak server ts dosyas"), "Bak server.ts dosyas");
        assert_eq!(so_far("Bak server ts dosyal"), "Bak server");
        assert_eq!(so_far("Bak server ts dosyalar"), "Bak server ts dosyalar");
        assert_eq!(so_far("Bak server ts v"), "Bak server.ts v");
        assert_eq!(so_far("Bak server ts,"), "Bak server.ts,");
    }

    #[test]
    fn a_name_that_is_still_being_said_waits_and_nothing_is_taken_back() {
        let names = read("src/auth/session.ts todo.md limits.md discount.ts discount.test.ts README.md app.ts .github/workflows/deploy.yml");
        let so_far = |text: &str| super::named(text, &names, true);
        // The first word of a name is shown. What follows waits, also a
        // last word that is not whole.
        assert_eq!(so_far("Claude src"), "Claude src");
        assert_eq!(so_far("Claude src auth sess"), "Claude src");
        assert_eq!(so_far("Claude src auth session ts"), "Claude src");
        // The name is whole when the next word comes, or a mark that is
        // none of a name's.
        assert_eq!(so_far("Claude src auth session ts dosyasında"), "Claude src/auth/session.ts dosyasında");
        assert_eq!(so_far("Claude src auth session ts'de"), "Claude src/auth/session.ts'de");
        assert_eq!(so_far("Claude todo md,"), "Claude todo.md,");
        assert_eq!(so_far("Claude todo md."), "Claude todo");
        assert_eq!(so_far("Claude todo md. "), "Claude todo.md. ");
        assert_eq!(so_far("Claude todo md "), "Claude todo");
        assert_eq!(so_far("Claude todo md i"), "Claude todo.md i");
        // It turns out to be something else: all of it is shown.
        assert_eq!(so_far("Claude src auth sessiz"), "Claude src auth sessiz");
        // The name is written in its own letters and with its own marks:
        // the word that was shown gets them.
        assert_eq!(so_far("Bak readme"), "Bak readme");
        assert_eq!(so_far("Bak readme md'ye"), "Bak README.md'ye");
        assert_eq!(so_far("Şimdi github workflows dep"), "Şimdi github");
        assert_eq!(so_far("Şimdi github workflows deploy yml dosyasını"), "Şimdi .github/workflows/deploy.yml dosyasını");
        // A word alone hides nothing: not at the end of a sentence, and
        // not a name that is written with its marks.
        assert_eq!(so_far("All tests pass in the app."), "All tests pass in the app.");
        assert_eq!(so_far("I am opening src/auth/session.ts."), "I am opening src/auth/session.ts.");
        assert_eq!(so_far("Bak: session."), "Bak: session.");
        assert_eq!(so_far("Bak: session.t"), "Bak: session.t");
        assert_eq!(so_far("to"), "to");
        // Also where a name with a line before it is known: "_app.tsx".
        let both = read("app.ts pages/_app.tsx");
        assert_eq!(super::named("in the app.", &both, true), "in the app.");
        assert_eq!(super::named("Hata pages _", &both, true), "Hata pages");
        assert_eq!(super::named("Hata pages _a", &both, true), "Hata pages");
        assert_eq!(super::named("Hata pages _app.tsx dosyasında", &both, true), "Hata pages/_app.tsx dosyasında");
        // A line before a word that the name has not: another file.
        assert_eq!(so_far("Bak _ap"), "Bak _ap");
        assert_eq!(so_far("Bak _app ts ve"), "Bak _app ts ve");
        // Only the last line is still being said.
        assert_eq!(so_far("todo md\ntodo md"), "todo.md\ntodo");
        // Marks that open a word wait for the word.
        assert_eq!(so_far("Claude, `"), "Claude,");
        assert_eq!(so_far("Claude, `x"), "Claude, `x");
        assert_eq!(so_far("POST /"), "POST");
        // The word for a mark, as an earlier rule joins it to what follows.
        assert_eq!(so_far("src bölü/"), "src");
        assert_eq!(so_far("src bölü/auth/session.ts'de"), "src/auth/session.ts'de");

        // Whatever the cut, no word that was shown is taken back. The
        // app gives this rule the text of the rule before it, so the cut
        // is made there. (Where that rule itself takes something back, a
        // number that turns from words into digits, nothing is asked.)
        for said in [
            "Claude src auth session ts dosyasında bir hata buldu ve todo md'yi güncelledi.",
            "Seçenekler: limits md, todo md. Sonra discount test ts ve discount ts geçti.",
            "Bak: session.ts, sonra README.md. To do listesi todo md içinde; src auth sessiz kaldı.",
            "src bölü auth bölü session nokta ts dosyası, readme md ve limits.\nYeni satır: todo md",
            "session. Sonra discount. Test ts değil. Limits MD; auth/session.ts.",
            "Claude, `src auth session ts` dosyasını ve \"todo md\" ile (limits md) dosyalarını okudu; POST /auth/session isteği.",
            "README.md, src bölü/auth/session.ts ve `_discount` ile `_todo md`; src bölü/ başka.",
            "All tests pass in the app. Hata src _auth.session ts dosyasında, src auth session ts ve app ts ile app.",
            "Yüzde seksen yedi ile src auth session ts ve kırk iki test; todo md yirmi satır.",
            "Şimdi github workflows deploy yml dosyasını, sonra readme md'yi açıyorum. Github workflows bitti.",
        ] {
            let (mut shown, mut given) = (String::new(), String::new());
            for (at, _) in said.char_indices().chain([(said.len(), ' ')]) {
                let text = written_so_far(&said[..at]);
                let now = so_far(&text);
                assert!(plain(&now).starts_with(plain(&shown).trim_end()) || !text.starts_with(given.trim_end()), "{:?} was shown, then {:?}", shown, now);
                (shown, given) = (now, text);
            }
            // At its end the reply is whole, and it holds what was shown.
            let whole = super::named(&written(said), &names, false);
            assert!(plain(&whole).starts_with(plain(&shown).trim_end()) || !written(said).starts_with(given.trim_end()), "{:?} was shown, the whole is {:?}", shown, whole);
        }
    }

    #[test]
    fn names_hold_their_promises_on_what_a_transcript_may_hold() {
        let names = read(
            "src/auth/session.ts todo.md a-b/c_d.e-f.rs çığ/öz.md x.y.z.json pages/_app.tsx .github/ab.yml errors.go ΑΣΑ.md app.ts App.tsx",
        );
        let pieces = [
            "src", "auth", "session", "ts", "todo", "md", ".", "/", "-", "_", "'", "`", "ç", "ığ", "öz", " ", "  ", "\n", "nokta", "bölü", "…", "\u{307}",
            "İ", "ı", "a-b", "c_d", "e-f", "rs", "x.y", "z.json", "(", ")", "\"", ",", "😀", "", "pages", "_app", "tsx", "errors", "go", "dosya", "file",
            "Α", "Σ", "app", "App", "TS", "github", "ab", "yml", "dosyalar", "dosyası", "'da",
        ];
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        let mut written_names = 0;
        for _ in 0..30_000 {
            let mut text = String::new();
            for _ in 0..12 {
                text.push_str(pieces[next() % pieces.len()]);
                if next() % 3 > 0 {
                    text.push(' ');
                }
            }
            // Nothing is written that was not read: a word that the text
            // did not have is a name of the list, or its end from a slash on.
            let whole = super::named(&text, &names, false);
            written_names += usize::from(whole != text);
            let given: Vec<&str> = text.split([' ', '\n']).collect();
            for token in whole.split([' ', '\n']).filter(|token| !given.contains(token)) {
                let (before, word, _) = word_of(token);
                let written = format!("{before}{word}");
                let read = names.known.iter().any(|name| name.starts().any(|start| written.ends_with(name.from(start))));
                assert!(read, "{:?} was written and not read, of {:?}", token, text);
            }
            // Whatever the cut, no word that was shown is taken back,
            // and no more waits than a name can hold.
            let mut shown = String::new();
            for (at, _) in text.char_indices().chain([(text.len(), ' ')]) {
                let now = super::named(&text[..at], &names, true);
                assert!(plain(&now).starts_with(plain(&shown).trim_end()), "{:?} was shown, then {:?}, of {:?}", shown, now, text);
                let waits = text[..at].split([' ', '\n']).count() - now.split([' ', '\n']).count();
                assert!(waits <= 16, "{waits} words wait of {:?}", &text[..at]);
                shown = now;
            }
            assert!(plain(&whole).starts_with(plain(&shown).trim_end()), "{:?} was shown, the whole is {:?}", shown, whole);
            let mut more = Names::default();
            more.learn(&text);
        }
        // The texts are not all of one kind: hundreds of them hold a name
        // that is written.
        assert!(written_names > 300, "{written_names}");
    }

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
        assert_eq!(written("Toplantı saat on dört otuz yedi'de"), "Toplantı saat 14:37'de");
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
    fn a_route_said_after_its_method_is_written_as_a_route() {
        // As the transcript had it in a call: the user read "POST slash api slash checkout".
        assert_eq!(
            written("En çok hata 214 adetle POST slash api slash checkout endpoint'inde görülüyor."),
            "En çok hata 214 adetle POST /api/checkout endpoint'inde görülüyor."
        );
        assert_eq!(written("GET slash api slash orders slash 42 isteği 404 dönüyor."), "GET /api/orders/42 isteği 404 dönüyor.");
        // The slash in Turkish, and what hangs on the last part.
        assert_eq!(written("DELETE bölü api bölü v2 bölü orders'ta hata var."), "DELETE /api/v2/orders'ta hata var.");
        assert_eq!(written("PUT eğik çizgi cart eğik çizgi items çağrısı"), "PUT /cart/items çağrısı");
        // A route that is still being said grows part by part.
        assert_eq!(written_so_far("POST slash api slash"), "POST /api slash");
        assert_eq!(written_so_far("POST slash api slash check"), "POST /api/check");
        // No method before it, a method written small as a word, or a part that is no part of a route: as it was said.
        for same in [
            "Sonuç 10 bölü 2 yani 5.",
            "api slash checkout endpoint'i",
            "post slash atmak istiyorum",
            "GET isteği atılıyor.",
            "POST bölü çıktı alınamadı.",
            "GET slash",
        ] {
            assert_eq!(written(same), same);
        }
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
            "alt", "underscore", "ALT", "github", "b.rs", "E", "ISO", "4071", "branch'te", "Branch",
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
    fn a_hyphen_or_an_underscore_said_inside_a_path_is_written() {
        // Each of these is the record of the live model's own voice.
        assert_eq!(written("lib bölü date tire utils nokta t s dir."), "lib/date-utils.ts dir.");
        assert_eq!(written("button underscore group nokta tsx"), "button_group.tsx");
        assert_eq!(
            written("packages slash ui tire kit slash src slash button alt çizgi group nokta tsx dosyasıdır."),
            "packages/ui-kit/src/button_group.tsx dosyasıdır."
        );
        assert_eq!(
            written("README.md, src/shipping/labels.ts ve src slash shipping slash old tire api.ts dosyalarında"),
            "README.md, src/shipping/labels.ts ve src/shipping/old-api.ts dosyalarında"
        );
        assert_eq!(written("src slash shipping slash old dash api.ts dosyasında"), "src/shipping/old-api.ts dosyasında");
        assert_eq!(written("rex alt tire mcp nokta py"), "rex_mcp.py");
        assert_eq!(written("user tire profile tire card nokta tsx"), "user-profile-card.tsx");
        // An "alt" with nothing before it is a name: alt-text.ts.
        assert_eq!(written("alt tire text nokta ts"), "alt-text.ts");
    }

    #[test]
    fn a_hyphen_is_written_only_inside_a_path() {
        for same in [
            // No path follows.
            "araya bir tire koy",
            "old tire api",
            "iki alt çizgi arasında",
            "underscore ile başlayan değişkenler",
            // Before the mark stands a word of the sentence, and no part of a name.
            "bir tire cart.rs",
            "Önemli tire cart.rs",
            "the dash app.py",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn a_time_of_day_after_its_word_gets_its_colon() {
        assert_eq!(written("Toplantı saat 14 37'de başlıyor."), "Toplantı saat 14:37'de başlıyor.");
        assert_eq!(written("Saat 18 00 uçağı"), "Saat 18:00 uçağı");
        assert_eq!(written("yarın saat 9 30 gibi"), "yarın saat 9:30 gibi");
        for same in [
            // Between two hours.
            "saat 9 10 arası boşsunuz",
            "saat 14 15 arasında",
            // No hour and minutes.
            "saat 25 10",
            "saat 14 75",
            "saat 14 3 kişi",
            "saat 14 370",
            // Not after the word for it.
            "toplam 14 37 kayıt",
            "3 saat 30 dakika",
            // It has its mark already.
            "saat 14.37'de",
            "saat 14:37'de",
        ] {
            assert_eq!(written(same), same);
        }
        // In a line that is still being said, the minutes wait for the
        // word after them: it may say that these are two hours.
        assert_eq!(written_so_far("saat 9 10"), "saat 9 10");
        assert_eq!(written_so_far("saat 9 10 ara"), "saat 9 10 ara");
        assert_eq!(written_so_far("saat 9 10 arası boş"), "saat 9 10 arası boş");
        assert_eq!(written_so_far("saat 9 10 gibi "), "saat 9:10 gibi ");
        assert_eq!(written_so_far("saat 14 37'de"), "saat 14:37'de");
    }

    #[test]
    fn a_code_with_a_hyphen_is_written() {
        assert_eq!(written("Hata kodu E tire 4071."), "Hata kodu E-4071.");
        assert_eq!(written("ISO dash 8601 biçiminde"), "ISO-8601 biçiminde");
        assert_eq!(written("Ekranda görünen hata kodu E tire 4071'dir."), "Ekranda görünen hata kodu E-4071'dir.");
        for same in [
            // No capital letters before, or no number after.
            "araya tire 4 koy",
            "e tire 4071",
            "E tire kodu",
            "Önce tire 3 yaz",
            // More than a few letters is a word.
            "TOPLAM tire 12",
        ] {
            assert_eq!(written(same), same);
        }
        // A number that is still being said waits for its end.
        assert_eq!(written_so_far("Hata kodu E tire 40"), "Hata kodu E tire 40");
        assert_eq!(written_so_far("Hata kodu E tire 4071 olarak"), "Hata kodu E-4071 olarak");
    }

    #[test]
    fn the_name_of_a_branch_takes_its_marks() {
        // Each of these is the record of the live model's own voice.
        assert_eq!(written("feature slash kargo tire takibi branch'indesiniz."), "feature/kargo-takibi branch'indesiniz.");
        assert_eq!(written("Feature slash kargo takibi branch'indesiniz."), "Feature slash kargo takibi branch'indesiniz.");
        assert_eq!(written("fix bölü login tire redirect branch'ini açtı"), "fix/login-redirect branch'ini açtı");
        assert_eq!(written("release slash v2.3.1 branch'i deploy edildi"), "release/v2.3.1 branch'i deploy edildi");
        for same in [
            // No word says that it is a branch.
            "kargo tire takibi özelliği",
            "feature slash kargo dalında",
            // Not a name in ASCII.
            "özellik bölü ödeme branch'i",
            // A word of the sentence before the hyphen.
            "ana tire yan branch'ler",
        ] {
            assert_eq!(written(same), same);
        }
    }

    #[test]
    fn a_slash_written_twice_is_one() {
        assert_eq!(written("src bölü bölü shipping bölü labels nokta ts"), "src/shipping/labels.ts");
        assert_eq!(written("src slash slash cart.rs"), "src/cart.rs");
        assert_eq!(written("src eğik çizgi eğik çizgi cart.rs"), "src/cart.rs");
        // And the word of a slash is never a folder itself.
        assert_eq!(written("bölü bölü cart.rs"), "bölü bölü cart.rs");
    }

    #[test]
    fn a_folder_said_with_its_dot_keeps_it() {
        assert_eq!(
            written("nokta github slash workflows slash ci tire linux nokta yml dosyasıdır."),
            ".github/workflows/ci-linux.yml dosyasıdır."
        );
        assert_eq!(written("nokta claude bölü settings nokta json"), ".claude/settings.json");
        // Not a folder that is as often named without a dot, and not a file alone.
        assert_eq!(written("kritik nokta config bölü app nokta ts"), "kritik nokta config/app.ts");
        assert_eq!(written("nokta github.md"), "nokta github.md");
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
    fn a_note_of_the_models_about_its_own_tool_is_not_shown() {
        let tools: Vec<String> = ["done", "find", "say", "rex__show", "rex__answer"].iter().map(|t| t.to_string()).collect();
        let shown = |text: &str| without_tool_notes(text, &tools);
        // From a call in Turkish: the answer, and then the note.
        assert_eq!(shown("Gönderildi.  I will use the `done` tool to complete the task."), "Gönderildi.");
        assert_eq!(shown("The task is complete. I will call `done`. Onayınızı Claude'a ilettim."), "The task is complete. Onayınızı Claude'a ilettim.");
        assert_eq!(shown("I called `rex__show` for session 2.\nÖdeme sayfası session'ı ekranda."), "Ödeme sayfası session'ı ekranda.");
        assert_eq!(shown("Tamam. (I'll use the `done` tool now.)"), "Tamam.");
        assert_eq!(shown("I’ll call `rex__answer` with `session=\"3\"`. İzin verildi."), "İzin verildi.");
        // A reply that is nothing but the note shows nothing.
        assert_eq!(shown("I will use the `done` tool to complete the task."), "");
        // While it is said, the note goes once the tool's name has come.
        assert_eq!(shown("Gönderildi.  I will use the"), "Gönderildi.  I will use the");
        assert_eq!(shown("Gönderildi.  I will use the `done"), "Gönderildi.  I will use the `done");
        assert_eq!(shown("Gönderildi.  I will use the `done` tool"), "Gönderildi.");

        // What only names a command or a name from the screen stays, word for word.
        for stays in [
            "Terminalde `find . -name \"*.rs\"` komutu çalışıyor.",
            "Terminalde `find` komutu çalışıyor. Sonuç yok.",
            "Kodda `quantity` değişkeni `u32` olarak tanımlanmış, ancak `item.weight * 1.5` işlemi `f64` üretiyor.",
            "The terminal shows the `find` call, and I see no result yet.",
            "I see that the call to `rex__show` failed in the log.",
            "Logda `rex__show` çağrısı başarısız olmuş. I harfi de var.",
            "Claude `done` yazmış, başka bir şey yok.",
            "I will use the `grep` tool. Then I look at `done`.",
            "Gönderildi.",
            "",
        ] {
            assert_eq!(shown(stays), stays);
        }
    }

    #[test]
    fn the_sentences_of_a_reply_are_the_reply_again() {
        for text in ["Bir. İki!  Üç?\nDört… Beş", "`a.b` c. (d.) e", "", "  . ", "tek"] {
            assert_eq!(sentences(text).concat(), text);
        }
        assert_eq!(sentences("Bir. İki!  Üç?\nDört… Beş"), ["Bir. ", "İki!  ", "Üç?\n", "Dört… ", "Beş"]);
        assert_eq!(sentences("`item.weight * 1.5` olur. Tamam (bitti.) Evet"), ["`item.weight * 1.5` olur. ", "Tamam (bitti.) ", "Evet"]);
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
