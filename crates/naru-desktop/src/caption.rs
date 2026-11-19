//! Live captions (task 2896, part B): a Naru turn being spoken reveals word
//! by word in time with the voice. A port of `frontend/src/liveCaption.ts`
//! (`docs/live.md`, "Live captions"), by character length: the share of the
//! text shown is the share of the audio heard, never splitting a word. The
//! clock is the samples the output device has played.

/// Characters spoken per second, for a duration not yet known.
pub const CAPTION_CHARS_PER_SECOND: f64 = 14.0;

/// The most of the text an estimated duration may reveal; only the end of
/// playback shows the rest.
pub const CAPTION_ESTIMATE_CAP: f64 = 0.95;

/// The share of the text heard, 0..1: `duration` is trusted only when finite
/// and positive, otherwise it is estimated from the text; capped either way.
pub fn fraction(elapsed: Option<f64>, duration: Option<f64>, text: &str) -> f64 {
    let Some(elapsed) = elapsed.filter(|e| e.is_finite() && *e > 0.0) else {
        return 0.0;
    };
    if let Some(duration) = duration.filter(|d| d.is_finite() && *d > 0.0) {
        return (elapsed / duration).min(CAPTION_ESTIMATE_CAP);
    }
    let estimate = (text.chars().count() as f64 / CAPTION_CHARS_PER_SECOND).max(1.0);
    (elapsed / estimate).min(CAPTION_ESTIMATE_CAP)
}

/// How many characters of `text` show at `fraction`: the end of the last word
/// that has begun. 0 until the first word begins; all of it at 1 or more.
pub fn length(text: &str, fraction: f64) -> usize {
    let total = text.chars().count();
    if fraction >= 1.0 {
        return total;
    }
    if fraction <= 0.0 {
        return 0;
    }
    let reached = fraction * total as f64;
    let chars: Vec<char> = text.chars().collect();
    let (mut shown, mut i) = (0, 0);
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        if start as f64 > reached {
            break;
        }
        shown = i;
    }
    shown
}

/// `text` cut to the first `chars` characters.
pub fn prefix(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// Whether a turn this client will speak but has not taken in hand yet is
/// held back at zero characters rather than painted whole.
pub fn held(will_speak: bool, joined: bool, heard: bool, taken: bool, speaking_it: bool) -> bool {
    will_speak && joined && !heard && !taken && !speaking_it
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_duration_reveals_by_elapsed_share_and_is_capped() {
        assert_eq!(fraction(None, Some(4.0), "x"), 0.0);
        assert_eq!(fraction(Some(0.0), Some(4.0), "x"), 0.0);
        assert!((fraction(Some(1.0), Some(4.0), "x") - 0.25).abs() < 1e-9);
        assert_eq!(fraction(Some(9.0), Some(4.0), "x"), CAPTION_ESTIMATE_CAP);
    }

    #[test]
    fn an_unknown_duration_is_estimated_from_the_text() {
        let text = "x".repeat(28); // two seconds at 14 chars a second
        assert!((fraction(Some(1.0), None, &text) - 0.5).abs() < 1e-9);
        assert!((fraction(Some(1.0), Some(f64::INFINITY), &text) - 0.5).abs() < 1e-9);
        assert_eq!(fraction(Some(50.0), None, &text), CAPTION_ESTIMATE_CAP);
        // A short text is at least a second long.
        assert!((fraction(Some(0.5), None, "hi") - 0.5).abs() < 1e-9);
    }

    #[test]
    fn words_appear_whole_as_the_voice_reaches_them() {
        let text = "hello big world";
        assert_eq!(length(text, 0.0), 0);
        assert_eq!(length(text, 0.01), 5); // "hello" has begun
        assert_eq!(prefix(text, length(text, 0.5)), "hello big");
        assert_eq!(length(text, 0.95), 15);
        assert_eq!(length(text, 1.0), 15);
        assert_eq!(prefix("héllo wörld", length("héllo wörld", 0.1)), "héllo");
    }

    #[test]
    fn a_turn_to_be_spoken_is_held_until_taken() {
        assert!(held(true, true, false, false, false));
        assert!(!held(false, true, false, false, false));
        assert!(!held(true, false, false, false, false));
        assert!(!held(true, true, true, false, false));
        assert!(!held(true, true, false, true, false));
        assert!(!held(true, true, false, false, true));
    }
}
