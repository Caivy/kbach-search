//! Match representation shared by indexing and querying (port of kbach/textnorm.py).
//! Display text is never altered. `norm()` = NFC, case-folded, ZWSP/BOM/word-joiner dropped, and
//! whitespace between two Khmer characters dropped (PDF extractors and users put stray spaces there).
//! Khmer digits are NOT folded to ASCII digits.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

static ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z0-9]+(?:[-_/.][A-Za-z0-9]+)+|[A-Za-z]+[0-9]+[A-Za-z0-9]*").unwrap()
});
static ID_FULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z0-9]+(?:[-_/.][A-Za-z0-9]+)+|[A-Za-z]+[0-9]+[A-Za-z0-9]*)$").unwrap()
});

pub fn is_khmer(c: char) -> bool {
    ('\u{1780}'..='\u{17ff}').contains(&c)
}

fn zero_width(c: char) -> bool {
    matches!(c, '\u{200b}' | '\u{feff}' | '\u{2060}')
}

pub fn norm(text: &str) -> String {
    // Rust's to_lowercase is close to Python's casefold; they differ only for a few non-Khmer letters (ß, ﬁ…).
    let folded: Vec<char> = text
        .nfc()
        .filter(|c| !zero_width(*c))
        .flat_map(char::to_lowercase)
        .collect();
    let mut out = String::with_capacity(folded.len() * 3);
    let mut i = 0;
    while i < folded.len() {
        let c = folded[i];
        if c.is_whitespace() {
            let start = i;
            while i < folded.len() && folded[i].is_whitespace() {
                i += 1;
            }
            let khmer_gap =
                start > 0 && is_khmer(folded[start - 1]) && i < folded.len() && is_khmer(folded[i]);
            if !khmer_gap {
                out.extend(&folded[start..i]);
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Identifier-like tokens containing a digit (INV-2025-0042, EMP-0017, A12345), case-folded.
pub fn identifiers(text: &str) -> BTreeSet<String> {
    let t: String = text.nfc().collect();
    ID_RE
        .find_iter(&t)
        .map(|m| m.as_str())
        .filter(|s| s.chars().any(|c| c.is_ascii_digit()))
        .map(|s| s.to_lowercase().trim_end_matches('.').to_string())
        .collect()
}

/// Strict identifier query (Python `is_identifier_query`): these never fall back to embeddings.
pub fn is_identifier_query(q: &str) -> bool {
    let q = q.trim();
    ID_FULL.is_match(q) && q.chars().any(|c| c.is_ascii_digit())
}

/// DigUp's looser "ID-like" test that switches the score weights: digits and letters, or >= 4 digits.
pub fn is_id_like(q: &str) -> bool {
    let digits = q.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = q.chars().filter(|c| c.is_alphabetic()).count();
    (digits > 0 && letters > 0 && !q.trim().contains(' ')) || digits >= 4
}

const STOP: &[&str] = &[
    "a", "an", "and", "are", "at", "by", "for", "from", "in", "is", "of", "on", "or", "the", "to",
    "with",
];

/// Query terms for word coverage: whitespace/punctuation-separated, normalised, deduplicated.
/// A Khmer run has no spaces, so it stays one term (trigram FTS matches it anywhere inside a word).
pub fn terms(normed_query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in normed_query.split(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '|') {
        let t = raw.trim_matches(|c: char| !(c.is_alphanumeric() || is_khmer(c)));
        let short_latin = t.chars().count() < 2 && !t.chars().any(is_khmer);
        if t.is_empty() || short_latin || STOP.contains(&t) || out.iter().any(|o| o == t) {
            continue;
        }
        out.push(t.to_string());
    }
    out
}

/// DigUp `hasWords`: letters make up at least 20% of the non-space characters.
pub fn has_words(text: &str) -> bool {
    let (mut letters, mut nonspace) = (0usize, 0usize);
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        nonspace += 1;
        letters += c.is_alphabetic() as usize;
    }
    nonspace > 0 && letters * 5 >= nonspace
}

/// Approximate word count. Khmer has no spaces between words, so a Khmer run counts one word per
/// three base consonants (U+1780-U+17A2), a rough syllables-per-word ratio.
pub fn approx_words(text: &str) -> usize {
    text.split_whitespace()
        .map(|tok| {
            let k = tok
                .chars()
                .filter(|c| ('\u{1780}'..='\u{17a2}').contains(c))
                .count();
            if k > 0 {
                k.div_ceil(3)
            } else {
                tok.chars().any(char::is_alphabetic) as usize
            }
        })
        .sum()
}

pub fn clip(text: &str, n: usize) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n {
        t
    } else {
        t.chars().take(n - 1).collect::<String>() + "…"
    }
}

/// Snippet of `line` centred on the first occurrence of normalised `q` (falls back to the line start).
pub fn snippet_around(line: &str, q: &str, n: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= n || q.is_empty() {
        return clip(line, n);
    }
    // Find the match position by scanning normalised prefixes; lines are short (one unit), so this is cheap.
    let nl = norm(line);
    let Some(byte) = nl.find(q) else {
        return clip(line, n);
    };
    let frac = nl[..byte].chars().count() as f64 / nl.chars().count().max(1) as f64;
    let centre = (frac * chars.len() as f64) as usize;
    let start = centre.saturating_sub(n / 3);
    let end = (start + n).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if start > 0 {
        s = format!("…{s}");
    }
    if end < chars.len() {
        s.push('…');
    }
    clip(&s, n + 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_matches_python() {
        assert_eq!(norm("ផែនការ\u{200b}សុខភាព"), "ផែនការសុខភាព");
        assert_eq!(norm("ស្អា ត"), "ស្អាត");
        assert_eq!(norm("INV-2025 Report"), "inv-2025 report");
        assert_eq!(norm("ក  b"), "ក  b");
    }

    #[test]
    fn identifiers_and_queries() {
        let ids = identifiers("វិក្កយបត្រលេខ INV-2025-0042. EMP-0017 and A12345 but not ABC-DEF");
        assert!(
            ids.contains("inv-2025-0042") && ids.contains("emp-0017") && ids.contains("a12345")
        );
        assert!(!ids.iter().any(|i| i.contains("abc")));
        assert!(is_identifier_query("INV-2031-9999"));
        assert!(!is_identifier_query("travel-policy.txt"));
        assert!(!is_identifier_query("សន្យាជួល"));
    }

    #[test]
    fn skip_rules() {
        assert!(!has_words("00007164,03631920,35,USD,0,17/11/2023,70"));
        assert!(has_words("Business travel must be approved"));
        assert!(approx_words("កិច្ចសន្យាជួលផ្ទះ") >= 2);
        assert_eq!(approx_words("Sheet: Sheet10"), 2);
        assert_eq!(
            terms("software license terms of use"),
            vec!["software", "license", "terms", "use"]
        );
    }
}
