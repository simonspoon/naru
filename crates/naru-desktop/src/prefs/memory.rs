//! The Settings screen's Memory tab: the live notebook, the bullets earlier
//! conversations left for later ones (`MemorySection`, task 1147). Not a config
//! section: the rows are in the db and each is its own record, so this is a
//! list with an inline edit and a delete per row and an add box, one write for
//! one entry.
//!
//! The pure parts are a port of `frontend/src/memoryDraft.ts`: the word count
//! and the budget meter (display only, a write is never refused for the
//! budget), the provenance line, and what a typed body may be.
//!
//! Core calls, the `Store` methods the `/api/live/memory` handlers call:
//! `list_notebook(false)` (active entries, oldest first), `add_notebook_entry`,
//! `replace_notebook_entry`, `delete_notebook_entry` (retires the entry; it
//! stays searchable). The handlers add nothing else: the access gate, and an
//! optional `category` the web page never sends (`validate_category` +
//! `set_notebook_category`), which this tab does not offer. A refusal (the
//! entry length, the removal guard) shows beside the row that asked. Reloads on
//! opening the tab, after each own write (success or failure) and on every
//! `Changes`.

use super::{Save, button, error_label, heading, label, muted, textarea};
use crate::Main;
use crate::board::describe;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, TextareaState};
use naru::core::LiveNotebookEntry;
use naru::core::live::{LIVE_NOTEBOOK_BUDGET_WORDS, LIVE_NOTEBOOK_ENTRY_MAX};

/// Whitespace-separated tokens (`core::live::word_count`, the rule the
/// server's budget uses).
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The active notebook's total words.
pub fn notebook_words(entries: &[LiveNotebookEntry]) -> usize {
    entries.iter().map(|e| word_count(&e.body)).sum()
}

/// The running meter, e.g. `120 / 1000 words`.
pub fn budget_meter(words: usize) -> String {
    format!("{words} / {LIVE_NOTEBOOK_BUDGET_WORDS} words")
}

/// Whether a notebook of `words` words is past the budget (strict). Display
/// only.
pub fn over_budget(words: usize) -> bool {
    words > LIVE_NOTEBOOK_BUDGET_WORDS
}

/// One entry's provenance line.
pub fn meta_line(entry: &LiveNotebookEntry) -> String {
    let added: String = entry.created_at.chars().take(10).collect();
    let from = entry
        .source_session_id
        .map_or("-".to_string(), |s| s.to_string());
    let used = entry
        .last_used_session_id
        .map_or("-".to_string(), |s| s.to_string());
    format!(
        "#{} · added {added} · from session {from} · last used session {used}",
        entry.id
    )
}

/// Whether a typed body is worth sending: non-blank and within the entry
/// length (characters of the trimmed text). The removal guard is the
/// server's.
pub fn is_sendable(body: &str) -> bool {
    let trimmed = body.trim();
    !trimmed.is_empty() && trimmed.chars().count() <= LIVE_NOTEBOOK_ENTRY_MAX
}

/// The complaint about a typed body, or `None`. Blank is not an error while
/// typing, it is just not sendable yet.
pub fn body_error(body: &str) -> Option<String> {
    let n = body.trim().chars().count();
    (n > LIVE_NOTEBOOK_ENTRY_MAX)
        .then(|| format!("an entry must be at most {LIVE_NOTEBOOK_ENTRY_MAX} characters ({n})"))
}

/// A write on its way.
enum Op {
    Add(String),
    Replace(i64, String),
    Delete(i64),
}

/// The Memory tab's state.
#[derive(Default)]
pub struct Memory {
    seq: u64,
    /// `None` until the first read answers.
    loaded: Option<Result<Vec<LiveNotebookEntry>, String>>,
    adding: Option<Entity<TextareaState>>,
    editing: Option<(i64, Entity<TextareaState>)>,
    row_error: Option<(i64, String)>,
    add_error: Option<String>,
    busy: bool,
    _subs: Vec<Subscription>,
    _edit_sub: Option<Subscription>,
}

impl Memory {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    /// The active entries as last read.
    pub fn entries(&self) -> &[LiveNotebookEntry] {
        match &self.loaded {
            Some(Ok(e)) => e,
            _ => &[],
        }
    }
    /// Whether a write is on its way.
    pub fn busy(&self) -> bool {
        self.busy
    }
    pub fn status(&self) -> Save {
        if self.busy { Save::Saving } else { Save::Idle }
    }
}

impl Main {
    pub(crate) fn load_memory(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.memory.seq += 1;
        let seq = self.prefs.memory.seq;
        let read = self.data.call(|store| store.list_notebook(false));
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await.map_err(|e| describe(&e));
            this.update_in(cx, |this, window, cx| {
                if this.prefs.memory.seq != seq {
                    return;
                }
                let m = &mut this.prefs.memory;
                match read {
                    // A failed read keeps what is loaded.
                    Err(e) => match m.loaded {
                        Some(Ok(_)) => eprintln!("naru-desktop: memory reload failed: {e}"),
                        _ => m.loaded = Some(Err(e)),
                    },
                    Ok(entries) => {
                        // An entry being edited that is gone closes its form.
                        if m.editing
                            .as_ref()
                            .is_some_and(|(id, _)| !entries.iter().any(|e| e.id == *id))
                        {
                            m.editing = None;
                            m._edit_sub = None;
                        }
                        m.loaded = Some(Ok(entries));
                    }
                }
                if this.prefs.memory.adding.is_none() {
                    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
                    this.prefs.memory._subs =
                        vec![cx.subscribe(&input, |this, _, e: &InputEvent, cx| {
                            if matches!(e, InputEvent::Change) {
                                this.prefs.memory.add_error = None;
                            }
                            cx.notify();
                        })];
                    this.prefs.memory.adding = Some(input);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_memory_edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(body) = self
            .prefs
            .memory
            .entries()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.body.clone())
        else {
            return;
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .default_value(body)
        });
        self.prefs.memory._edit_sub = Some(cx.subscribe(&input, |_, _, _: &InputEvent, cx| {
            cx.notify();
        }));
        self.prefs.memory.editing = Some((id, input));
        self.prefs.memory.row_error = None;
        cx.notify();
    }

    fn cancel_memory_edit(&mut self, cx: &mut Context<Self>) {
        self.prefs.memory.editing = None;
        self.prefs.memory._edit_sub = None;
        self.prefs.memory.row_error = None;
        cx.notify();
    }

    fn save_memory_edit(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((id, input)) = &self.prefs.memory.editing else {
            return;
        };
        let (id, body) = (*id, input.read(cx).value().to_string());
        if is_sendable(&body) {
            self.memory_write(Op::Replace(id, body), window, cx);
        }
    }

    fn add_memory(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(input) = &self.prefs.memory.adding else {
            return;
        };
        let body = input.read(cx).value().to_string();
        if is_sendable(&body) {
            self.memory_write(Op::Add(body), window, cx);
        }
    }

    /// One write for one entry, then a reload (success or failure, so the tab
    /// shows what the db holds).
    fn memory_write(&mut self, op: Op, window: &Window, cx: &mut Context<Self>) {
        if self.prefs.memory.busy {
            return;
        }
        self.prefs.memory.busy = true;
        self.prefs.memory.row_error = None;
        self.prefs.memory.add_error = None;
        let (id, add) = match &op {
            Op::Add(_) => (None, true),
            Op::Replace(id, _) | Op::Delete(id) => (Some(*id), false),
        };
        let write = self.data.call(move |store| match op {
            Op::Add(body) => store.add_notebook_entry(&body).map(drop),
            Op::Replace(id, body) => store.replace_notebook_entry(id, &body).map(drop),
            Op::Delete(id) => store.delete_notebook_entry(id).map(drop),
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = write.await.map_err(|e| describe(&e));
            this.update_in(cx, |this, window, cx| {
                let m = &mut this.prefs.memory;
                m.busy = false;
                match written {
                    Ok(()) => {
                        if add {
                            if let Some(input) = &m.adding {
                                input.update(cx, |i, cx| i.set_value("", window, cx));
                            }
                        } else if m.editing.as_ref().map(|(e, _)| *e) == id {
                            m.editing = None;
                            m._edit_sub = None;
                        }
                    }
                    Err(e) if add => m.add_error = Some(e),
                    Err(e) => m.row_error = id.map(|id| (id, e)),
                }
                this.load_memory(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn delete_memory(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.memory_write(Op::Delete(id), window, cx);
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let m = &prefs.memory;
    let theme = cx.theme();
    let title = heading("Memory");
    let entries = match &m.loaded {
        Some(Ok(e)) => e,
        other => {
            let error = match other {
                Some(Err(e)) => Some(e.as_str()),
                _ => None,
            };
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(super::unloaded("prefs-memory", error, cx))
                .into_any_element();
        }
    };
    let words = notebook_words(entries);
    let busy = m.busy;
    let rows = entries.iter().map(|entry| {
        let id = entry.id;
        let editing = m.editing.as_ref().filter(|(e, _)| *e == id);
        let (edit, delete, save, cancel) = (main.clone(), main.clone(), main.clone(), main.clone());
        div()
            .flex()
            .flex_col()
            .gap_1()
            .pb_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                label(&format!("prefs-memory-{id}-meta"), meta_line(entry))
                    .text_color(theme.muted_foreground),
            )
            .child(match editing {
                Some((_, input)) => {
                    let body = input.read(cx).value().to_string();
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(textarea(
                            &format!("prefs-memory-{id}-input"),
                            "Entry",
                            input,
                        ))
                        .when_some(body_error(&body), |d, e| {
                            d.child(error_label(
                                &format!("prefs-memory-{id}-field-error"),
                                e,
                                cx,
                            ))
                        })
                        .child(
                            div()
                                .flex()
                                .gap_1()
                                .child(
                                    button(
                                        format!("prefs-memory-{id}-save"),
                                        "save",
                                        false,
                                        !busy && is_sendable(&body),
                                        cx,
                                    )
                                    .on_click(
                                        move |_, window, cx| {
                                            save.update(cx, |m, cx| m.save_memory_edit(window, cx))
                                                .ok();
                                        },
                                    ),
                                )
                                .child(
                                    button(
                                        format!("prefs-memory-{id}-cancel"),
                                        "cancel",
                                        false,
                                        !busy,
                                        cx,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            cancel
                                                .update(cx, |m, cx| m.cancel_memory_edit(cx))
                                                .ok();
                                        },
                                    ),
                                ),
                        )
                        .into_any_element()
                }
                None => div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(&format!("prefs-memory-{id}"), entry.body.clone()))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                button(format!("prefs-memory-{id}-edit"), "edit", false, !busy, cx)
                                    .on_click(move |_, window, cx| {
                                        edit.update(cx, |m, cx| {
                                            m.start_memory_edit(id, window, cx)
                                        })
                                        .ok();
                                    }),
                            )
                            .child(
                                button(
                                    format!("prefs-memory-{id}-delete"),
                                    "delete",
                                    false,
                                    !busy,
                                    cx,
                                )
                                .on_click(move |_, window, cx| {
                                    delete
                                        .update(cx, |m, cx| m.delete_memory(id, window, cx))
                                        .ok();
                                }),
                            ),
                    )
                    .into_any_element(),
            })
            .when_some(
                m.row_error
                    .as_ref()
                    .filter(|(e, _)| *e == id)
                    .map(|(_, e)| e.clone()),
                |d, e| d.child(error_label(&format!("prefs-memory-{id}-error"), e, cx)),
            )
    });
    let add = main.clone();
    let adding = m.adding.as_ref();
    let typed = adding
        .map(|a| a.read(cx).value().to_string())
        .unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "The live notebook: what earlier conversations left for later ones — \
             preferences, working norms, the reasons behind decisions, pointers to task \
             ids. Every active entry is read by the agent holding the next conversation, \
             so it is budgeted: a write is never refused for the budget, and the tidy \
             pass between conversations brings the notebook back within it. Entries are \
             edited one at a time; a retired entry stays searchable with `naru live \
             memory search`.",
            cx,
        ))
        .child(
            label("prefs-memory-meter", budget_meter(words)).text_color(if over_budget(words) {
                theme.danger
            } else {
                theme.muted_foreground
            }),
        )
        .when(entries.is_empty(), |d| {
            d.child(
                label("prefs-memory-empty", "Nothing remembered yet.".to_string())
                    .text_color(theme.muted_foreground),
            )
        })
        .children(rows)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child("Add an entry")
                .child(muted(
                    "One bullet — something the person said outright. Never task status \
                     (tasks hold that), never a guess about the person.",
                    cx,
                ))
                .children(adding.map(|a| textarea("prefs-memory-add-input", "Add an entry", a)))
                .when_some(body_error(&typed), |d, e| {
                    d.child(error_label("prefs-memory-add-field-error", e, cx))
                })
                .child(
                    div().flex().child(
                        button(
                            "prefs-memory-add".to_string(),
                            "add entry",
                            false,
                            !busy && is_sendable(&typed),
                            cx,
                        )
                        .on_click(move |_, window, cx| {
                            add.update(cx, |m, cx| m.add_memory(window, cx)).ok();
                        }),
                    ),
                )
                .when_some(m.add_error.clone(), |d, e| {
                    d.child(error_label("prefs-memory-add-error", e, cx))
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: i64, body: &str) -> LiveNotebookEntry {
        LiveNotebookEntry {
            id,
            body: body.to_string(),
            created_at: "2026-05-01T10:00:00Z".to_string(),
            updated_at: "2026-05-01T10:00:00Z".to_string(),
            source_session_id: Some(7),
            last_used_session_id: None,
            retired_at: None,
            retired_reason: None,
            merged_into: None,
            project_id: None,
            last_used_at: None,
            kept_at: None,
            category: None,
        }
    }

    #[test]
    fn words_are_whitespace_separated_tokens() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("   \n "), 0);
        assert_eq!(word_count(" one  two\nthree\tfour "), 4);
        let entries = [entry(1, "a b c"), entry(2, "d e")];
        assert_eq!(notebook_words(&entries), 5);
        assert_eq!(budget_meter(5), "5 / 1000 words");
        assert!(!over_budget(1000));
        assert!(over_budget(1001));
    }

    #[test]
    fn an_entry_says_where_it_came_from() {
        assert_eq!(
            meta_line(&entry(3, "x")),
            "#3 · added 2026-05-01 · from session 7 · last used session -"
        );
    }

    #[test]
    fn a_body_is_sendable_when_non_blank_and_within_the_entry_length() {
        assert!(!is_sendable(""));
        assert!(!is_sendable("  \n "));
        assert!(is_sendable("  a  "));
        assert!(is_sendable(&"x".repeat(600)));
        assert!(!is_sendable(&"x".repeat(601)));
        // Characters, not bytes; the length is judged on the trimmed text.
        assert!(is_sendable(&"é".repeat(600)));
        assert!(is_sendable(&format!("  {}  ", "x".repeat(600))));
        assert_eq!(body_error("fine"), None);
        assert_eq!(body_error(""), None);
        assert_eq!(
            body_error(&"x".repeat(601)).as_deref(),
            Some("an entry must be at most 600 characters (601)")
        );
    }
}
