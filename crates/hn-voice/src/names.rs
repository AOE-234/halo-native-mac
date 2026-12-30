//! From what macOS has heard to what can stand in a name.
use crate::{CHOICES, LETTERS};

/// The first [`CHOICES`] that differ, best first. One that has been used here before goes to the front, in the spelling
/// it had: "Allie" and "Ali" sound alike, and Ali has played before.
pub(crate) fn choices(heard: &[String], hints: &[String]) -> Vec<String> {
    let mut all: Vec<(bool, String)> = Vec::new();
    for name in heard.iter().filter_map(|h| tidy(h)) {
        let same = |other: &str| other.to_lowercase() == name.to_lowercase();
        if all.iter().any(|(_, n)| same(n)) {
            continue;
        }
        let known = hints.iter().filter_map(|h| spelled(h)).find(|h| same(h));
        all.push((known.is_some(), known.unwrap_or(name)));
    }
    // Keeps the order among equals.
    all.sort_by_key(|(known, _)| !known);
    all.into_iter()
        .take(CHOICES)
        .map(|(_, name)| name)
        .collect()
}

/// Only what a name may have, cut at its places.
fn spelled(text: &str) -> Option<String> {
    let mut plain = String::new();
    for c in text.chars() {
        match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' => plain.push(c),
            '\'' | '’' | '‘' => plain.push('\''),
            c if c.is_whitespace() => plain.push(' '),
            c => plain.push_str(without_accent(c)),
        }
    }
    let words: Vec<&str> = plain
        .split(' ')
        .map(|w| w.trim_matches(['-', '\'']))
        .filter(|w| !w.is_empty())
        .collect();
    // Letter by letter: "A L I" is one word.
    let spelled_out = words.len() > 1 && words.iter().all(|w| w.len() == 1);
    let name = words.join(if spelled_out { "" } else { " " });
    // Everything is ASCII here, so a byte is a letter.
    let name = name[..name.len().min(LETTERS)].trim_end_matches([' ', '-', '\'']);
    (!name.is_empty()).then(|| name.to_owned())
}

/// The same with a large letter first.
fn tidy(text: &str) -> Option<String> {
    let name = spelled(text)?;
    Some(name[..1].to_uppercase() + &name[1..])
}

/// The keyboard has no accents: José becomes Jose. Anything else goes.
fn without_accent(c: char) -> &'static str {
    match c {
        'à'..='å' => "a",
        'À'..='Å' => "A",
        'ç' => "c",
        'Ç' => "C",
        'è'..='ë' => "e",
        'È'..='Ë' => "E",
        'ì'..='ï' => "i",
        'Ì'..='Ï' => "I",
        'ñ' => "n",
        'Ñ' => "N",
        'ò'..='ö' | 'ø' => "o",
        'Ò'..='Ö' | 'Ø' => "O",
        'ù'..='ü' => "u",
        'Ù'..='Ü' => "U",
        'ý' | 'ÿ' => "y",
        'ß' => "ss",
        'æ' => "ae",
        'Æ' => "Ae",
        _ => "",
    }
}
