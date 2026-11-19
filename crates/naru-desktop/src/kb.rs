//! The knowledge base screen (task 2895): the `kb` route. The note list
//! (every note, newest `updated` first, filterable by topic) and a note's
//! page: its title, topic, tags, sessions and its markdown body.
//!
//! Reads are `core::kb::list` and `core::kb::show` over `core::kb::kb_dir()`
//! (the calls `naru kb list` / `naru kb show` make), off the main thread. The
//! kb is files, not the db, so a `Changes` does not reload it; opening the
//! screen, or the Refresh button, does. Read only: ask, merge and add stay on
//! the CLI and the web page.
//!
//! A note's headings are drawn by this screen, not inside the markdown view,
//! so each is an element with its own accessibility node (role heading,
//! label = its text) a live check can read; the text between them is
//! gpui-component's markdown view.

use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::text::TextView;
use naru::core::kb::{self, ListedNote, Note};
use std::collections::BTreeMap;

pub const ROUTE: &str = "kb";

/// A note body cut at its headings.
#[derive(Debug, PartialEq)]
pub enum Block {
    Heading { level: u8, text: String },
    Markdown(String),
}

/// An ATX heading line (`## Text ##`, up to three spaces of indent), as
/// `(level, text)`.
fn heading(line: &str) -> Option<(u8, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let after = &rest[level..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    // A closing run of `#` goes when a space precedes it (or it is all).
    let text = after.trim();
    let stripped = text.trim_end_matches('#');
    let text = if stripped.is_empty() || stripped.ends_with([' ', '\t']) {
        stripped.trim_end()
    } else {
        text
    };
    // Drawn as plain text: code and emphasis markers go.
    let text: String = text.chars().filter(|c| !matches!(c, '`' | '*')).collect();
    Some((level as u8, text))
}

/// A code fence line (up to three spaces of indent, then three or more of
/// one of ` or ~), as `(char, run length, what follows)`. A backtick
/// fence's info string may not hold a backtick.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = rest.len() - rest.trim_start_matches(c).len();
    let after = &rest[run..];
    (run >= 3 && !(c == '`' && after.contains('`'))).then_some((c, run, after))
}

/// `body` as headings and the markdown between them. Lines inside a fenced
/// code block are never headings; the block closes only on a fence of the
/// same character, at least as long, with nothing after it (CommonMark).
/// Blank-only stretches are dropped.
pub fn blocks(body: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut open: Option<(char, usize)> = None;
    let flush = |text: &mut String, out: &mut Vec<Block>| {
        if !text.trim().is_empty() {
            out.push(Block::Markdown(text.trim_end().to_string()));
        }
        text.clear();
    };
    for line in body.lines() {
        match (open, fence(line)) {
            (Some((c, n)), Some((d, m, after))) if c == d && m >= n && after.trim().is_empty() => {
                open = None
            }
            (Some(_), _) => {}
            (None, Some((c, n, _))) => open = Some((c, n)),
            (None, None) => {
                if let Some((level, heading)) = heading(line) {
                    flush(&mut text, &mut out);
                    out.push(Block::Heading {
                        level,
                        text: heading,
                    });
                    continue;
                }
            }
        }
        text.push_str(line);
        text.push('\n');
    }
    flush(&mut text, &mut out);
    out
}

/// Every topic with its note count, by name.
pub fn topics(notes: &[ListedNote]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for n in notes {
        *counts.entry(&n.info.topic).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(t, n)| (t.to_string(), n))
        .collect()
}

/// The notes the list shows: `topic`'s (all with `None`), newest `updated`
/// first, ties by path.
pub fn shown<'a>(notes: &'a [ListedNote], topic: Option<&str>) -> Vec<&'a ListedNote> {
    let mut out: Vec<&ListedNote> = notes
        .iter()
        .filter(|n| topic.is_none_or(|t| n.info.topic == t))
        .collect();
    out.sort_by(|a, b| {
        b.info
            .updated
            .cmp(&a.info.updated)
            .then_with(|| a.info.path.cmp(&b.info.path))
    });
    out
}

/// What `Main` holds for the knowledge base screen.
pub struct Kb {
    /// `None` until the first load answers.
    notes: Option<Result<Vec<ListedNote>, String>>,
    topic: Option<String>,
    /// The open note's path and, once read, the note.
    note: Option<(String, Option<Result<Note, String>>)>,
}

impl Kb {
    pub fn new() -> Self {
        Kb {
            notes: None,
            topic: None,
            note: None,
        }
    }

    /// How many notes the list holds; `None` while loading or after a
    /// failed load.
    pub fn note_count(&self) -> Option<usize> {
        self.notes.as_ref()?.as_ref().ok().map(Vec::len)
    }

    /// The open note's path.
    pub fn open_note(&self) -> Option<&str> {
        self.note.as_ref().map(|(p, _)| p.as_str())
    }

    /// Whether the open note has been read.
    pub fn note_loaded(&self) -> bool {
        matches!(self.note, Some((_, Some(_))))
    }
}

impl Default for Kb {
    fn default() -> Self {
        Self::new()
    }
}

impl Main {
    /// Reads the note list when the kb is the open screen.
    pub(crate) fn load_kb(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.screen() != ROUTE {
            return;
        }
        let notes = cx
            .background_executor()
            .spawn(async { kb::list(&kb::kb_dir(), None, None).map_err(|e| e.to_string()) });
        cx.spawn_in(window, async move |this, cx| {
            let notes = notes.await;
            this.update(cx, |this, cx| {
                this.kb.notes = Some(match (notes, this.kb.notes.take()) {
                    (Err(e), Some(Ok(good))) => {
                        eprintln!("naru-desktop: kb reload failed: {e}");
                        Ok(good)
                    }
                    (notes, _) => notes,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
        if let Some((path, _)) = &self.kb.note {
            self.open_kb_note(path.clone(), window, cx);
        }
    }

    fn kb_topic(&mut self, topic: Option<String>, cx: &mut Context<Self>) {
        self.kb.topic = topic;
        cx.notify();
    }

    /// Opens the note at `path` (a `topics/<t>/<s>.md` path from the list).
    fn open_kb_note(&mut self, path: String, window: &Window, cx: &mut Context<Self>) {
        self.kb.note = Some((path.clone(), None));
        cx.notify();
        let read = path.clone();
        let note = cx
            .background_executor()
            .spawn(async move { kb::show(&kb::kb_dir(), &read).map_err(|e| e.to_string()) });
        cx.spawn_in(window, async move |this, cx| {
            let note = note.await;
            this.update(cx, |this, cx| {
                if let Some((open, slot)) = this.kb.note.as_mut()
                    && *open == path
                {
                    *slot = Some(note);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn close_kb_note(&mut self, cx: &mut Context<Self>) {
        self.kb.note = None;
        cx.notify();
    }

    /// The knowledge base screen's state.
    pub fn kb(&self) -> &Kb {
        &self.kb
    }
}

fn chip(id: String, label: &str, on: bool, cx: &App) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (hot, border, accent) = (theme.list_active, theme.border, theme.primary);
    tagged(id, label.to_string())
        .px_2()
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(if on { accent } else { border })
        .when(on, |d| d.bg(hot))
        .hover(move |s| s.bg(hot))
        .child(label.to_string())
}

/// The knowledge base screen, or `None` on any other screen.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if state.screen() != ROUTE {
        return None;
    }
    let kb = &state.kb;
    let body = match &kb.note {
        Some((path, note)) => note_page(main, path, note.as_ref(), kb, cx),
        None => list(main, kb, cx),
    };
    Some(body)
}

fn list(main: &WeakEntity<Main>, kb: &Kb, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (border, muted) = (theme.border, theme.muted_foreground);
    let notes = match &kb.notes {
        None => return div().child("Loading…").into_any_element(),
        Some(Err(e)) => {
            return div()
                .child(format!("Could not read the knowledge base: {e}"))
                .into_any_element();
        }
        Some(Ok(notes)) => notes,
    };
    let all = main.clone();
    let mut chips = vec![
        chip(
            "kb-topic-all".to_string(),
            &format!("All ({})", notes.len()),
            kb.topic.is_none(),
            cx,
        )
        .on_click(move |_, _, cx| {
            all.update(cx, |m, cx| m.kb_topic(None, cx)).ok();
        }),
    ];
    for (topic, count) in topics(notes) {
        let main = main.clone();
        let on = kb.topic.as_deref() == Some(topic.as_str());
        chips.push(
            chip(
                format!("kb-topic-{topic}"),
                &format!("{topic} ({count})"),
                on,
                cx,
            )
            .on_click(move |_, _, cx| {
                let topic = topic.clone();
                main.update(cx, |m, cx| m.kb_topic(Some(topic), cx)).ok();
            }),
        );
    }
    let rows = shown(notes, kb.topic.as_deref())
        .into_iter()
        .map(|n| {
            let (main, path) = (main.clone(), n.info.path.clone());
            let mut meta = vec![n.info.topic.clone(), n.info.updated.clone()];
            if !n.info.tags.is_empty() {
                meta.push(n.info.tags.join(", "));
            }
            tagged(format!("kb-note-{}", n.info.path), n.info.title.clone())
                .p_2()
                .flex()
                .flex_col()
                .rounded(theme.radius)
                .border_1()
                .border_color(border)
                .hover(|s| s.bg(theme.list_active))
                .on_click(move |_, window, cx| {
                    let path = path.clone();
                    main.update(cx, |m, cx| m.open_kb_note(path, window, cx))
                        .ok();
                })
                .child(n.info.title.clone())
                .child(div().text_color(muted).child(meta.join(" · ")))
        })
        .collect::<Vec<_>>();
    let refresh = main.clone();
    tagged("kb".to_string(), "Knowledge base")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .flex()
        .flex_col()
        .gap_3()
        .child(div().flex().flex_wrap().gap_1().children(chips).child(
            chip("kb-refresh".to_string(), "Refresh", false, cx).on_click(move |_, window, cx| {
                refresh.update(cx, |m, cx| m.load_kb(window, cx)).ok();
            }),
        ))
        .child(if rows.is_empty() {
            div()
                .text_color(muted)
                .child("No notes.")
                .into_any_element()
        } else {
            div()
                .id("kb-list")
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .children(rows)
                .into_any_element()
        })
        .into_any_element()
}

fn note_page(
    main: &WeakEntity<Main>,
    path: &str,
    note: Option<&Result<Note, String>>,
    kb: &Kb,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let back = main.clone();
    let info = kb
        .notes
        .as_ref()
        .and_then(|n| n.as_ref().ok())
        .and_then(|notes| notes.iter().find(|n| n.info.path == path));
    let title = info.map_or_else(|| path.to_string(), |n| n.info.title.clone());
    let content = match note {
        None => div().child("Loading…").into_any_element(),
        Some(Err(e)) => div()
            .child(format!("Could not read the note: {e}"))
            .into_any_element(),
        Some(Ok(note)) => {
            let mut heading_at = 0;
            let parts = blocks(&note.body)
                .into_iter()
                .enumerate()
                .map(|(at, block)| match block {
                    Block::Heading { level, text } => {
                        heading_at += 1;
                        let el = tagged(format!("kb-heading-{heading_at}"), text.clone())
                            .role(Role::Heading)
                            .font_weight(FontWeight::BOLD)
                            .mt_2();
                        match level {
                            1 => el.text_2xl(),
                            2 => el.text_xl(),
                            3 => el.text_lg(),
                            _ => el,
                        }
                        .child(text)
                        .into_any_element()
                    }
                    Block::Markdown(text) => TextView::markdown(("kb-note-body", at as u64), text)
                        .selectable(true)
                        .into_any_element(),
                });
            let sessions = (!note.sessions.is_empty())
                .then(|| format!("sessions: {}", note.sessions.join(", ")));
            div()
                .flex()
                .flex_col()
                .gap_2()
                .when_some(sessions, |d, s| d.child(div().text_color(muted).child(s)))
                .children(parts)
                .into_any_element()
        }
    };
    let meta = info.map(|n| {
        let mut meta = vec![n.info.topic.clone(), n.info.updated.clone()];
        if !n.info.tags.is_empty() {
            meta.push(n.info.tags.join(", "));
        }
        meta.join(" · ")
    });
    tagged("kb-note".to_string(), title.clone())
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .child(
                    chip("kb-back".to_string(), "Back", false, cx).on_click(move |_, _, cx| {
                        back.update(cx, |m, cx| m.close_kb_note(cx)).ok();
                    }),
                ),
        )
        .child(
            tagged("kb-note-title".to_string(), title.clone())
                .role(Role::Label)
                .text_lg()
                .child(title),
        )
        .when_some(meta, |d, meta| d.child(div().text_color(muted).child(meta)))
        .child(div().text_color(muted).child(path.to_string()))
        .child(content)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::kb::NoteInfo;

    fn h(level: u8, text: &str) -> Block {
        Block::Heading {
            level,
            text: text.into(),
        }
    }

    fn md(text: &str) -> Block {
        Block::Markdown(text.into())
    }

    #[test]
    fn a_body_splits_at_its_atx_headings() {
        let body = "intro line\n\n# Title\npara one\n\n## Sub ##\n- a\n- b\n   ### Deep\n";
        assert_eq!(
            blocks(body),
            [
                md("intro line"),
                h(1, "Title"),
                md("para one"),
                h(2, "Sub"),
                md("- a\n- b"),
                h(3, "Deep"),
            ]
        );
    }

    #[test]
    fn hashes_that_are_not_headings_stay_text() {
        let body = "#tag not a heading\n    # indented code\n####### seven\n```\n# in a fence\n```\nC# rocks";
        assert_eq!(blocks(body), [md(body)]);
    }

    #[test]
    fn a_closing_run_needs_a_space_and_an_empty_heading_is_kept() {
        assert_eq!(heading("# C#"), Some((1, "C#".into())));
        assert_eq!(heading("## a ##"), Some((2, "a".into())));
        assert_eq!(heading("#"), Some((1, String::new())));
        assert_eq!(heading("# #"), Some((1, String::new())));
        assert_eq!(heading("~~~ # x"), None);
        assert_eq!(
            heading("## Using `foo` and **bar**"),
            Some((2, "Using foo and bar".into()))
        );
    }

    #[test]
    fn a_fence_closes_only_on_a_matching_bare_run_at_least_as_long() {
        // A shorter run, or one with an info string, does not close it.
        let body = "````\n```\n# code\n```rust\n# code\n````\n# Real";
        assert_eq!(
            blocks(body),
            [md("````\n```\n# code\n```rust\n# code\n````"), h(1, "Real")]
        );
        // Inline code with backticks is not a fence.
        let body = "```inline``` text\n# Real";
        assert_eq!(blocks(body), [md("```inline``` text"), h(1, "Real")]);
        // Four spaces is code, not a fence.
        assert_eq!(fence("    ```"), None);
    }

    #[test]
    fn a_tilde_fence_is_closed_only_by_tildes() {
        let body = "~~~\n```\n# still code\n~~~\n# Real";
        assert_eq!(
            blocks(body),
            [md("~~~\n```\n# still code\n~~~"), h(1, "Real")]
        );
    }

    fn note(path: &str, topic: &str, updated: &str) -> ListedNote {
        ListedNote {
            info: NoteInfo {
                path: path.into(),
                id: None,
                topic: topic.into(),
                title: path.into(),
                tags: Vec::new(),
                updated: updated.into(),
                sessions: Vec::new(),
            },
            first_seen: None,
            last_seen: None,
            seen: 0,
        }
    }

    #[test]
    fn topics_count_by_name_and_the_list_is_newest_first() {
        let notes = vec![
            note("topics/b/x.md", "b", "2026-01-02"),
            note("topics/a/y.md", "a", "2026-01-01"),
            note("topics/b/z.md", "b", "2026-01-03"),
            note("topics/b/w.md", "b", "2026-01-03"),
        ];
        assert_eq!(topics(&notes), [("a".into(), 1), ("b".into(), 3)]);
        let paths = |v: Vec<&ListedNote>| v.iter().map(|n| n.info.path.clone()).collect::<Vec<_>>();
        assert_eq!(
            paths(shown(&notes, None)),
            [
                "topics/b/w.md",
                "topics/b/z.md",
                "topics/b/x.md",
                "topics/a/y.md"
            ]
        );
        assert_eq!(paths(shown(&notes, Some("a"))), ["topics/a/y.md"]);
    }
}
