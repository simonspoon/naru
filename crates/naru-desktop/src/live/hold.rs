//! The silence hold on heard utterances: a port of `frontend/src/liveCapture.ts`
//! (`endsMidSentence`, `silenceWaitMs`). naru-audio ends an `utterance` at a
//! short pause; the web page holds each one and sends the joined text once the
//! person has been quiet for `live.auto-send-ms` (plus `live.fragment-grace-ms`
//! when the text ends mid-sentence), so one thought stays one turn.

const TRAILING_WORDS: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "nor", "because", "if", "than", "while", "although",
    "though", "unless", "whether", "to", "of", "in", "at", "for", "with", "from", "by", "about",
    "into", "onto", "as", "between", "through", "without", "how", "what", "which", "where", "when",
    "why", "who", "can", "could", "should", "would", "will", "my", "your", "our", "their", "um",
    "uh", "er",
];

/// Still hold a reply of three words or fewer ("The", "and um").
const SHORT_TRAILING_WORDS: &[&str] = &[
    "the", "an", "and", "but", "or", "of", "with", "from", "because", "my", "your", "our", "their",
    "um", "uh", "er",
];

/// Still hold a recording the transcriber closed with `.` or `?`.
const PUNCTUATED_TRAILING_WORDS: &[&str] = &[
    "a", "an", "the", "and", "but", "or", "because", "if", "can", "could", "should", "would",
    "will",
];

/// Whether held text reads as cut off mid-sentence. Only a positive signal
/// holds it, so a short complete reply ("yes", "2", "Can you?") never is.
pub fn ends_mid_sentence(text: &str) -> bool {
    let mut t = text
        .trim()
        .trim_end_matches(['"', '\'', '”', '’', '»', ')', ']', '}']);
    let Some(last) = t.chars().last() else {
        return false;
    };
    if matches!(last, '!' | '…') {
        return false;
    }
    if matches!(last, ',' | ';' | ':' | '-' | '–' | '—') {
        return true;
    }
    let punctuated = matches!(last, '.' | '?');
    if punctuated {
        t = t.trim_end_matches(['.', '?']);
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let raw: String = words
        .last()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_ascii_alphabetic() || *c == '\'')
                .collect()
        })
        .unwrap_or_default();
    if raw == "A" {
        return false;
    }
    let word = raw.to_lowercase();
    if words.len() <= 3 && !SHORT_TRAILING_WORDS.contains(&word.as_str()) {
        return false;
    }
    let set = if punctuated {
        PUNCTUATED_TRAILING_WORDS
    } else {
        TRAILING_WORDS
    };
    set.contains(&word.as_str())
}

/// The longest an ended segment's `utterance` is waited for (the web's
/// `FINAL_WAIT_MS` in `frontend/src/liveStream.ts`).
pub const FINAL_WAIT_MS: u64 = 10_000;

/// How long `held` must sit in silence before it is sent.
pub fn silence_wait_ms(held: &str, auto_send_ms: u32, grace_ms: u32) -> u64 {
    let grace = if ends_mid_sentence(held) { grace_ms } else { 0 };
    u64::from(auto_send_ms) + u64::from(grace)
}

/// `held` with one more heard `text` appended (one space, trimmed).
pub fn append(held: &str, text: &str) -> String {
    let text = text.trim();
    if held.is_empty() {
        text.to_string()
    } else {
        format!("{held} {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mid_sentence_matches_the_web_rules() {
        assert!(ends_mid_sentence("so I was thinking,"));
        assert!(ends_mid_sentence("Alright, so how can?"));
        assert!(ends_mid_sentence("but it was the"));
        assert!(ends_mid_sentence("and um"));
        assert!(!ends_mid_sentence("yes"));
        assert!(!ends_mid_sentence("2"));
        assert!(!ends_mid_sentence("Can you?"));
        assert!(!ends_mid_sentence("take option A."));
        assert!(!ends_mid_sentence("really!"));
        assert!(!ends_mid_sentence("  "));
    }

    #[test]
    fn the_wait_adds_grace_only_mid_sentence() {
        assert_eq!(silence_wait_ms("done.", 2000, 2500), 2000);
        assert_eq!(silence_wait_ms("and the", 2000, 2500), 4500);
    }

    #[test]
    fn append_joins_with_one_space() {
        assert_eq!(append("", " a "), "a");
        assert_eq!(append("a", "b"), "a b");
    }
}
