//! The Voice tab's Wake words section (`WakeWordsSection.tsx`): the words the
//! ambient listener wakes on, the first being primary (the assistant's name).
//!
//! The pure parts are `wakeWords.ts`'s: what to save (trimmed, blanks and
//! case-insensitive duplicates dropped), what is wrong with a list, make
//! primary, and the "Wake on voice" switch that remembers the list it emptied.
//! Core calls: `config::ambient()` reads, `config::save_ambient(&words)` writes,
//! what `update_config_ambient` calls (the web page then tells the Mac app when
//! it runs inside it; there is no such host here). Read and written off the
//! main thread, the write under the config write lock.
//!
//! **Not ported**: "Test my wake word" (it records the microphone and sends the
//! clip to naru-audio).

use super::{
    Save, button, error_label, heading_h, label, line_input, locked, muted, save_error, save_row,
};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
};
use gpui_component::input::{InputEvent, InputState};
use naru::core::config;

/// The list to save: each entry trimmed, blanks dropped, case-insensitive
/// duplicates dropped (the first kept).
pub fn words_to_save(draft: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    draft
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty() && seen.insert(w.to_lowercase()))
        .map(String::from)
        .collect()
}

/// Why `draft` cannot be saved, or `None`: an entry under 3 letters and digits
/// is too short to be heard, and one with anything but letters, digits, spaces,
/// `-` `'` and `.` (or over 40 characters) is refused, as the server's
/// `is_plain_wake_word` does.
pub fn words_error(draft: &[String]) -> Option<String> {
    let words = words_to_save(draft);
    if let Some(short) = words
        .iter()
        .find(|w| w.chars().filter(|c| c.is_alphanumeric()).count() < 3)
    {
        return Some(format!("\"{short}\" needs at least 3 letters or digits."));
    }
    words
        .iter()
        .find(|w| {
            w.chars().count() > 40
                || !w.chars().all(|c| {
                    c.is_alphanumeric() || matches!(c, ' ' | '\'' | '.' | '-') || is_mark(c)
                })
        })
        .map(|odd| {
            format!(
                "\"{odd}\" may hold only letters, digits, spaces, - ' and ., at most 40 characters."
            )
        })
}

/// A combining mark (`\p{M}`), approximated by the Unicode combining blocks.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Moves `word` to the front: the first entry is the primary wake word.
pub fn make_primary(draft: &[String], word: &str) -> Vec<String> {
    if !draft.iter().any(|w| w == word) {
        return draft.to_vec();
    }
    std::iter::once(word.to_string())
        .chain(draft.iter().filter(|w| *w != word).cloned())
        .collect()
}

/// The "Wake on voice" switch: off empties the draft and remembers the list it
/// had; on restores the remembered list, or `["Naru"]` when there is none.
/// Returns `(words, remembered)`.
pub fn toggle_wake(
    draft: &[String],
    remembered: &[String],
    on: bool,
) -> (Vec<String>, Vec<String>) {
    if !on {
        let keep = if draft.is_empty() { remembered } else { draft };
        return (Vec::new(), keep.to_vec());
    }
    if !draft.is_empty() {
        return (draft.to_vec(), remembered.to_vec());
    }
    if remembered.is_empty() {
        (vec!["Naru".to_string()], Vec::new())
    } else {
        (remembered.to_vec(), Vec::new())
    }
}

/// The switch is on iff there is at least one wake word.
pub fn wake_on(draft: &[String]) -> bool {
    !draft.is_empty()
}

/// The Wake words section's state.
#[derive(Default)]
pub struct Wake {
    seq: u64,
    /// The list as last read.
    loaded: Option<Result<Vec<String>, String>>,
    /// The list as edited; `None` while untouched.
    edited: Option<Vec<String>>,
    remembered: Vec<String>,
    entry: Option<Entity<InputState>>,
    status: Save,
    _sub: Option<Subscription>,
}

impl Wake {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
    /// The list as shown: the edit, else what was read.
    pub fn words(&self) -> Vec<String> {
        match (&self.edited, &self.loaded) {
            (Some(w), _) => w.clone(),
            (None, Some(Ok(w))) => w.clone(),
            _ => Vec::new(),
        }
    }
    pub fn dirty(&self) -> bool {
        self.edited.is_some()
    }
}

impl Main {
    pub(crate) fn load_wake(&mut self, window: &Window, cx: &mut Context<Self>) {
        // A save in flight re-reads when it lands; a read issued meanwhile could
        // see the file before the write and then win on its newer sequence.
        if self.prefs.wake.status == Save::Saving {
            return;
        }
        self.prefs.wake.seq += 1;
        let seq = self.prefs.wake.seq;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            config::ambient().map(|a| a.wake_words)
        });
        cx.spawn_in(window, async move |this, cx| {
            let read = task.await;
            this.update_in(cx, |this, window, cx| {
                this.wake_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn wake_read(
        &mut self,
        seq: u64,
        read: Result<Vec<String>, String>,
        // After a save: the list it wrote. The edit is dropped only if it is
        // still that list (words changed while the save ran stay as an edit).
        saved: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.wake.seq != seq {
            return;
        }
        let w = &mut self.prefs.wake;
        match read {
            Err(e) => match w.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: wake words reload failed: {e}"),
                _ => w.loaded = Some(Err(e)),
            },
            Ok(words) => {
                // An edit in progress is kept; a save's own answer replaces it only
                // if the edit is what was saved.
                if let Some(saved) = &saved
                    && w.edited.as_ref().is_none_or(|e| words_to_save(e) == *saved)
                {
                    w.edited = None;
                }
                w.loaded = Some(Ok(words));
            }
        }
        if w.entry.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("add a wake word"));
            w._sub =
                Some(
                    cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
                        if matches!(e, InputEvent::PressEnter { .. }) {
                            this.add_wake(window, cx);
                        }
                        cx.notify();
                    }),
                );
            w.entry = Some(input);
        }
        cx.notify();
    }

    fn change_wake(&mut self, words: Vec<String>, cx: &mut Context<Self>) {
        self.prefs.wake.edited = Some(words);
        if self.prefs.wake.status != Save::Saving {
            self.prefs.wake.status = Save::Idle;
        }
        cx.notify();
    }

    fn set_wake(&mut self, on: bool, cx: &mut Context<Self>) {
        let (words, remembered) =
            toggle_wake(&self.prefs.wake.words(), &self.prefs.wake.remembered, on);
        self.prefs.wake.remembered = remembered;
        self.change_wake(words, cx);
    }

    fn add_wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.prefs.wake.entry.clone() else {
            return;
        };
        let typed = entry.read(cx).value().to_string();
        let words = self.prefs.wake.words();
        let next = words_to_save(&[words.clone(), vec![typed]].concat());
        entry.update(cx, |i, cx| i.set_value("", window, cx));
        if next.len() != words_to_save(&words).len() {
            self.change_wake(next, cx);
        }
    }

    fn save_wake(&mut self, window: &Window, cx: &mut Context<Self>) {
        let w = &self.prefs.wake;
        if !w.loaded() || !w.dirty() || w.status == Save::Saving {
            return;
        }
        let words = words_to_save(&w.words());
        if words_error(&words).is_some() {
            return;
        }
        let saved = words.clone();
        self.prefs.wake.status = Save::Saving;
        self.prefs.wake.seq += 1;
        let seq = self.prefs.wake.seq;
        let task = cx.background_spawn(async move {
            crate::guard::check_config()?;
            locked(|| config::save_ambient(&words)).map_err(save_error)?;
            config::ambient().map(|a| a.wake_words)
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = task.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.wake.status = Save::Saved;
                    this.wake_read(seq, Ok(fresh), Some(saved), window, cx);
                }
                Err(e) => {
                    this.prefs.wake.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let w = &prefs.wake;
    let title = heading_h("Wake words", cx);
    let (Some(Ok(_)), Some(entry)) = (&w.loaded, &w.entry) else {
        let error = match &w.loaded {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        };
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(super::unloaded("prefs-wake", error, cx))
            .into_any_element();
    };
    let words = w.words();
    let on = wake_on(&words);
    let problem = words_error(&words);
    let typed = entry.read(cx).value().to_string();
    let toggle = main.clone();
    let rows = words.iter().enumerate().map(|(i, word)| {
        let (prim, rm) = (main.clone(), main.clone());
        let (a, b) = (word.clone(), word.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(label(&format!("prefs-wake-{i}"), word.clone()))
            .child(if i == 0 {
                muted("primary, the assistant's name", cx).into_any_element()
            } else {
                button(
                    format!("prefs-wake-{i}-primary"),
                    "make primary",
                    false,
                    true,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    let a = a.clone();
                    prim.update(cx, |m, cx| {
                        let next = make_primary(&m.prefs.wake.words(), &a);
                        m.change_wake(next, cx);
                    })
                    .ok();
                })
                .into_any_element()
            })
            .child(
                button(format!("prefs-wake-{i}-remove"), "remove", false, true, cx).on_click(
                    move |_, _, cx| {
                        let b = b.clone();
                        rm.update(cx, |m, cx| {
                            let next = m
                                .prefs
                                .wake
                                .words()
                                .into_iter()
                                .filter(|w| *w != b)
                                .collect();
                            m.change_wake(next, cx);
                        })
                        .ok();
                    },
                ),
            )
    });
    let (add, save) = (main.clone(), main.clone());
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "The ambient listener wakes when it hears one of these. The first is primary: the name \
             the assistant answers to and calls itself. Naru is just the default entry; remove it \
             to wake on something else. Hyphens count as spaces, a leading Hey/Hi/OK is optional, \
             and sound-alikes are accepted for words of 4 or more letters.",
            cx,
        ))
        .child(
            super::switch("prefs-wake-on", "Wake on voice", on, cx).on_click(move |_, _, cx| {
                toggle.update(cx, |m, cx| m.set_wake(!on, cx)).ok();
            }),
        )
        .child(div().flex().flex_col().gap_1().children(rows))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(gpui::px(240.)).child(line_input(
                    "prefs-wake-entry",
                    "new wake word",
                    entry,
                )))
                .child(
                    button(
                        "prefs-wake-add".to_string(),
                        "add",
                        false,
                        !typed.trim().is_empty(),
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        add.update(cx, |m, cx| m.add_wake(window, cx)).ok();
                    }),
                ),
        )
        .when_some(problem.clone(), |d, e| {
            d.child(error_label("prefs-wake-problem", e, cx))
        })
        .child(save_row(
            "prefs-wake",
            "save",
            w.dirty() && problem.is_none(),
            w.dirty(),
            &w.status,
            cx,
            move |window, cx| {
                save.update(cx, |m, cx| m.save_wake(window, cx)).ok();
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn the_saved_list_is_trimmed_and_deduplicated_ignoring_case() {
        assert_eq!(
            words_to_save(&v(&[" Naru ", "", "naru", "Jarvis", "JARVIS "])),
            ["Naru", "Jarvis"]
        );
        assert!(words_to_save(&[]).is_empty());
    }

    #[test]
    fn a_wake_word_needs_three_letters_and_a_plain_shape() {
        assert_eq!(words_error(&v(&["Naru", "Hey you"])), None);
        assert_eq!(words_error(&[]), None);
        assert_eq!(
            words_error(&v(&["ok", "Naru"])).as_deref(),
            Some("\"ok\" needs at least 3 letters or digits.")
        );
        assert_eq!(
            words_error(&v(&["a-b"])).as_deref(),
            Some("\"a-b\" needs at least 3 letters or digits.")
        );
        assert!(
            words_error(&v(&["no/way"]))
                .unwrap()
                .contains("may hold only letters")
        );
        assert!(
            words_error(&v(&[&"x".repeat(41)]))
                .unwrap()
                .contains("at most 40 characters")
        );
        assert_eq!(words_error(&v(&["O'Brien-Smith Jr."])), None);
        assert_eq!(words_error(&v(&["Zoë"])), None);
    }

    #[test]
    fn making_a_word_primary_moves_it_to_the_front() {
        assert_eq!(make_primary(&v(&["a", "b", "c"]), "c"), ["c", "a", "b"]);
        assert_eq!(make_primary(&v(&["a", "b"]), "z"), ["a", "b"]);
    }

    #[test]
    fn the_switch_remembers_the_list_it_emptied() {
        let (words, kept) = toggle_wake(&v(&["Naru", "Jarvis"]), &[], false);
        assert!(words.is_empty());
        assert_eq!(kept, ["Naru", "Jarvis"]);
        // Turning off an already-empty draft leaves the memory.
        let (words, kept) = toggle_wake(&[], &v(&["Naru", "Jarvis"]), false);
        assert!(words.is_empty());
        assert_eq!(kept, ["Naru", "Jarvis"]);
        let (words, kept) = toggle_wake(&[], &kept, true);
        assert_eq!(words, ["Naru", "Jarvis"]);
        assert!(kept.is_empty());
        // Nothing remembered: the default word.
        assert_eq!(toggle_wake(&[], &[], true).0, ["Naru"]);
        // Already on stays as it is.
        assert_eq!(
            toggle_wake(&v(&["x"]), &v(&["y"]), true),
            (v(&["x"]), v(&["y"]))
        );
        assert!(wake_on(&v(&["a"])));
        assert!(!wake_on(&[]));
    }
}
