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

#[cfg(test)]
mod tests {
    use super::*;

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
