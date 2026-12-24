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

/// The number that begins at `at`: its digits, what hangs on its last
/// token, how many tokens it takes, and whether it was said in words
/// ("on beş") and not written in digits.
fn number(tokens: &[String], at: usize) -> Option<(String, String, usize, bool)> {
    let token = tokens.get(at)?;
    if token.starts_with(|c: char| c.is_ascii_digit()) {
        let end = token.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(token.len());
        let digits = token[..end].trim_end_matches('.');
        return Some((digits.to_string(), token[digits.len()..].to_string(), 1, false));
    }
    let place = |list: &[&str], word: &str| list.iter().position(|w| *w == lower(word));
    let (word, hangs) = parts(token);
    if let Some(tens) = place(TENS, word) {
        // "on beş" is one number; "on" alone is one too.
        if let Some((next, next_hangs)) = tokens.get(at + 1).map(|t| parts(t)).filter(|_| hangs.is_empty())
            && let Some(ones) = place(ONES, next).filter(|ones| *ones > 0)
        {
            return Some((((tens + 1) * 10 + ones).to_string(), next_hangs.to_string(), 2, true));
        }
        return Some((((tens + 1) * 10).to_string(), hangs.to_string(), 1, true));
    }
    place(ONES, word).map(|ones| (ones.to_string(), hangs.to_string(), 1, true))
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
    "yla", "lik", "luk", "lük", "li", "lu", "lü", "si", "su", "sü", "ler", "lar",
];

/// Whether `word` is a number below a hundred with an ending on it:
/// "otuzda", "dörde". Such a word is not read as a number here. "onay" is
/// none: what follows its "on" is no ending.
fn with_ending(word: &str) -> bool {
    let stems = ONES[1..].iter().chain(TENS).chain(&["dörd"]);
    stems.into_iter().any(|stem| word.strip_prefix(stem).is_some_and(|rest| NUMBER_ENDINGS.contains(&rest)))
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
/// yirmi beş" is "24 Ocak 2025", "yüzde iki buçuk" is "yüzde 2,5" and
/// "doksan dokuz virgül dokuz" is "99,9".
///
/// A number of one word stays a word when it is small ("iki dosya", and
/// "bir", which is mostly the article), and when the word is also an
/// everyday one: "on" (and English "on"), "yüz", "bin".
///
/// `open` says that the line is still being said. Its last word may then
/// be half a word, and the next one may carry a number on: "dokuz bin" is
/// not yet 9000. Such a number waits, in words, for a whole word after it
/// or for a mark on its own last word.
fn in_digits(tokens: Vec<String>, open: bool) -> Vec<String> {
    let said: Vec<(String, String)> = tokens
        .iter()
        .map(|token| {
            let (word, hangs) = parts(token);
            // A mark or an ending may hang on a number: "kırk,", "yetmiş'i".
            // "kırk.rs" and "kırk/elli" are names, and no number at all.
            let name = hangs.chars().any(char::is_alphanumeric) && !hangs.starts_with(['\'', '’']);
            if name { (lower(token), String::new()) } else { (lower(word), hangs.to_string()) }
        })
        .collect();
    // The words from `from` up to the first one with something hanging on
    // it. A number ends there: "kırk, sekiz" is two numbers.
    let run = |from: usize| -> Vec<&str> {
        let limit = (from..said.len()).find(|i| !said[*i].1.is_empty()).map_or(said.len(), |i| i + 1);
        said.get(from..limit).unwrap_or_default().iter().map(|(word, _)| word.as_str()).collect()
    };
    let small = |words: &[&str]| words.len() == 1 && !(TENS.contains(&words[0]) && words[0] != "on");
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
    // Whether the number that ends with the token `last` can grow no more.
    let closed = |last: usize| !open || !said[last].1.is_empty() || last + 2 < said.len();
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
        // A number right after a said dot or comma belongs to what stands
        // before it, which was not written as one number: "18 nokta kırk".
        let after_mark = at > 0 && said[at - 1].1.is_empty() && matches!(said[at - 1].0.as_str(), "nokta" | "dot" | "virgül");
        if taken == 0 || in_words || after_mark {
            // "milyon" begins no number, but it carries one on.
            in_words = (taken > 0 || (in_words && said[at].0 == "milyon")) && said[at].1.is_empty();
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        let (number, end) = (&words[..taken], at + taken);
        // The word after the number, when nothing hangs on the number.
        let next = |i: usize| said.get(i).filter(|_| said[end - 1].1.is_empty()).map(|(word, _)| word.as_str());
        if next(end) == Some("buçuk") {
            // "saat dokuz buçuk" is half past nine, not 9,5.
            if at > 0 && said[at - 1] == ("saat".to_string(), String::new()) {
                in_words = true;
                out.push(tokens[at].clone());
                at += 1;
                continue;
            }
            if !closed(end) {
                break;
            }
            out.push(format!("{value},5{}", said[end].1));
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
            let zeros = after.iter().take_while(|word| **word == "sifir").count();
            let (part, further) = below_thousand(&after, zeros);
            let (count, last) = (zeros + further, end + zeros + further);
            let more = count > 0 && unread(&after[..count], last + 1);
            // "iki nokta beş" alone may be two dots and five of something.
            if count > 0 && !more && (mark == ',' || !small(number) || !small(&after[..count])) {
                if !closed(last) {
                    break;
                }
                let fraction = if further > 0 { part.to_string() } else { String::new() };
                out.push(format!("{value}{mark}{}{fraction}{}", "0".repeat(zeros), said[last].1));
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
        // "kırk beşte": the number goes on in a word with an ending, which
        // is not read here. Half of it in digits would be worse than none.
        if small(number) || unread(number, end) {
            in_words = said[at].1.is_empty();
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        if !closed(end - 1) {
            break;
        }
        out.push(format!("{}{}", grouped(value), said[end - 1].1));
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
    MARKS.iter().fold(text.to_string(), |text, mark| text.replace(mark, ""))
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
    // A dot between numbers, as often as it comes: 4.18.2.
    let mut at = 0;
    while at < tokens.len() {
        match dotted(&tokens, at) {
            Some((joined, count)) => {
                tokens.splice(at..at + count, [joined]);
            }
            None => at += 1,
        }
    }
    // Numbers said in words, after the versions above, which need the
    // words to tell a version from two numbers.
    let mut tokens = in_digits(tokens, open);
    // A dot before a file ending: cart.rs.
    let mut at = 0;
    while at + 2 < tokens.len() {
        if is_name(&tokens[at])
            && is_dot(&tokens[at + 1])
            && let Some((end, hangs, count)) = ending(&tokens, at + 2)
        {
            let joined = format!("{}.{end}{hangs}", tokens[at]);
            tokens.splice(at..at + 2 + count, [joined]);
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

#[cfg(test)]
mod tests {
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
        // The word after the number only looks like a number with an ending.
        assert_eq!(written("yirmi dört birim ve on iki yedik"), "24 birim ve 12 yedik");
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
    fn a_mark_of_emphasis_left_in_a_reply_is_taken_out() {
        assert_eq!(written("Yerel dalınız uzak</i> dallarından 2 commit önde."), "Yerel dalınız uzak dallarından 2 commit önde.");
        assert_eq!(written("Bu <b>önemli</b> bir not."), "Bu önemli bir not.");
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
        // Each of these may go on: "dokuz bin iki", "kırk beşte", "Tür".
        for same in ["Toplam dokuz bin", "Toplam dokuz bin iki yüz kırk Tür", "oran yüzde iki buçuk", "pi üç virgül on"] {
            assert_eq!(written_so_far(same), same);
        }
        assert_eq!(written_so_far("Toplam dokuz bin iki yüz kırk Türk Lir"), "Toplam 9240 Türk Lir");
        assert_eq!(written_so_far("oran yüzde iki buçuk ve pi üç virgül on dört civarı o"), "oran yüzde 2,5 ve pi 3,14 civarı o");
        // A mark on its last word closes a number, and so does the end of a line.
        assert_eq!(written_so_far("Toplam kırk sekiz."), "Toplam 48.");
        assert_eq!(written_so_far("Toplam kırk sekiz\nSonra yirmi"), "Toplam 48\nSonra yirmi");
        // The whole reply has nothing to wait for.
        assert_eq!(written("Toplam dokuz bin"), "Toplam 9000");
    }

    #[test]
    fn a_number_that_goes_on_in_a_word_with_an_ending_stays_words() {
        for same in [
            "Toplantı saat dokuz kırk beşte",
            "yüz kırk beşinci satır",
            "iki yüz elliye yakın",
            "dokuz bin iki yüze çıktı",
            "yirmi dörde kadar",
            // A time: the hour, and the minutes with an ending.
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
