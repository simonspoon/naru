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
use crate::theme;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, BoxShadow, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px, relative,
};
use gpui_component::text::TextView;
use naru::core::kb::{self, ListedNote, Note};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Unix seconds of a note's `updated` (an ISO timestamp, or a bare
/// `YYYY-MM-DD` read as UTC midnight, as `Date.parse` does); `None` when it
/// is neither.
fn updated_unix(updated: &str) -> Option<i64> {
    crate::cc::parse_iso_unix(updated).or_else(|| {
        (updated.len() == 10)
            .then(|| crate::cc::parse_iso_unix(&format!("{updated}T00:00:00Z")))
            .flatten()
    })
}

/// How many notes were added or updated in the 7 days before `now`
/// (`updatedThisWeek` in `frontend/src/kbFront.ts`).
pub fn updated_this_week(notes: &[ListedNote], now: i64) -> usize {
    notes
        .iter()
        .filter(|n| updated_unix(&n.info.updated).is_some_and(|t| now - t <= 7 * 86_400))
        .count()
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
    theme::button(tagged(id, label.to_string()), on, true, cx).child(label.to_string())
}

/// A `.kb-topic-chip`: the button, as a pill at 1rem with `.3rem .7rem`
/// padding, the count muted after the name; the picked one carries a 2px
/// `--cyan` ring, drawn as a border (gpui paints a box-shadow under the
/// element, where the translucent fill would show it as a fill).
fn topic_chip(
    id: String,
    name: &str,
    count: usize,
    on: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let p = theme::palette(cx);
    theme::button(tagged(id, format!("{name} ({count})")), false, true, cx)
        .gap(px(6.4))
        .px(px(11.2))
        .py(px(4.8))
        .rounded(theme::tokens::RADIUS_PILL)
        .text_size(px(16.))
        .when(on, |d| d.border_2().border_color(p.cyan))
        .child(name.to_string())
        .child(div().text_color(p.muted).child(count.to_string()))
}

/// A `.cc-panel`: `--surface`, a transparent border, `--r-md`, `1rem 1.1rem
/// 1.1rem` padding; its `h2` in `--text-h`.
fn panel(cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_5)
        .pt(theme::tokens::SPACE_1)
        .px(px(17.6))
        .pb(px(17.6))
        .rounded(theme::tokens::RADIUS_MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .bg(theme::palette(cx).surface)
}

fn panel_heading(text: &str, cx: &App) -> gpui::Div {
    theme::h2_scale(div())
        .text_color(theme::palette(cx).text_h)
        .child(text.to_string())
}

/// A `.kb-stat` card: `--surface`, `--r-md`, the `--ring` edge (as a 1px
/// border, for the reason `topic_chip` gives), a 2rem / 600
/// `--text-h` value over a 1rem muted label.
fn stat(value: String, label: &str, cx: &App) -> gpui::Div {
    let p = theme::palette(cx);
    div()
        .flex_1()
        .min_w(px(192.))
        .flex()
        .flex_col()
        .gap(px(3.2))
        .py(theme::tokens::SPACE_0_75)
        .px(theme::tokens::SPACE_1)
        .rounded(theme::tokens::RADIUS_MD)
        .bg(p.surface)
        .border_1()
        .border_color(p.ring)
        .child(
            div()
                .text_size(px(32.))
                .font_weight(theme::tokens::WEIGHT_HEADING)
                .text_color(p.text_h)
                .line_height(relative(1.1))
                .child(value),
        )
        .child(
            div()
                .text_size(px(16.))
                .text_color(p.muted)
                .child(label.to_string()),
        )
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
    let p = theme::palette(cx);
    let notes = match &kb.notes {
        None => {
            return div()
                .text_color(p.muted)
                .child("Loading…")
                .into_any_element();
        }
        Some(Err(e)) => {
            return div()
                .text_color(p.red)
                .child(format!("Could not read the knowledge base: {e}"))
                .into_any_element();
        }
        Some(Ok(notes)) => notes,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let all = main.clone();
    let mut chips = vec![
        topic_chip(
            "kb-topic-all".to_string(),
            "All",
            notes.len(),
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
            topic_chip(format!("kb-topic-{topic}"), &topic, count, on, cx).on_click(
                move |_, _, cx| {
                    let topic = topic.clone();
                    main.update(cx, |m, cx| m.kb_topic(Some(topic), cx)).ok();
                },
            ),
        );
    }
    let shown = shown(notes, kb.topic.as_deref());
    let last = shown.len().saturating_sub(1);
    // `.kb-note-list li`: title over meta, a `--hairline` rule between rows.
    let rows = shown
        .into_iter()
        .enumerate()
        .map(|(at, n)| {
            let (main, path) = (main.clone(), n.info.path.clone());
            let cyan = p.cyan;
            let meta = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme::tokens::SPACE_0_35)
                .text_size(px(14.4))
                .child(div().text_color(p.cyan).child(n.info.topic.clone()))
                .children(n.info.tags.iter().map(|t| {
                    div()
                        .px(px(7.2))
                        .py(px(0.8))
                        .rounded(theme::tokens::RADIUS_SM)
                        .bg(p.surface_raised)
                        .text_color(p.text)
                        .child(t.clone())
                }))
                .child(
                    div()
                        .text_color(p.muted)
                        .child(n.info.updated.chars().take(10).collect::<String>()),
                );
            tagged(format!("kb-note-{}", n.info.path), n.info.title.clone())
                .flex()
                .flex_col()
                .gap(px(3.2))
                .py(px(8.8))
                .when(at != last, |d| d.border_b_1().border_color(p.hairline))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    let path = path.clone();
                    main.update(cx, |m, cx| m.open_kb_note(path, window, cx))
                        .ok();
                })
                .child(
                    div()
                        .id(("kb-note-title", at))
                        .text_size(px(16.8))
                        .text_color(p.text_h)
                        .hover(move |s| s.text_color(cyan).underline())
                        .child(n.info.title.clone()),
                )
                .child(meta)
        })
        .collect::<Vec<_>>();
    let refresh = main.clone();
    // The empty state: a neutral `.tpl-callout` (`--surface`, `--r-md`, an
    // inset 3px `--muted` left edge, muted text).
    let notes_body = if rows.is_empty() {
        div()
            .py(theme::tokens::SPACE_0_5)
            .px(theme::tokens::SPACE_0_75)
            .rounded(theme::tokens::RADIUS_MD)
            .bg(p.surface)
            .shadow(vec![BoxShadow::new(px(3.), px(0.), p.muted).inset()])
            .text_color(p.muted)
            .child(if notes.is_empty() {
                "The knowledge base is empty."
            } else {
                "No notes."
            })
            .into_any_element()
    } else {
        div()
            .id("kb-list")
            .flex()
            .flex_col()
            .children(rows)
            .into_any_element()
    };
    tagged("kb".to_string(), "Knowledge base")
        .role(Role::Group)
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme::tokens::SPACE_0_75)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(theme::tokens::SPACE_0_75)
                .child(stat(notes.len().to_string(), "notes", cx))
                .child(stat(
                    updated_this_week(notes, now).to_string(),
                    "added or updated this week",
                    cx,
                )),
        )
        .child(
            panel(cx)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(panel_heading("Topics", cx))
                        .child(
                            chip("kb-refresh".to_string(), "Refresh", false, cx).on_click(
                                move |_, window, cx| {
                                    refresh.update(cx, |m, cx| m.load_kb(window, cx)).ok();
                                },
                            ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.8))
                        .text_color(p.muted)
                        .child("Pick a topic to see its notes."),
                )
                .child(div().flex().flex_wrap().gap(px(6.4)).children(chips))
                .child(notes_body),
        )
        .into_any_element()
}

fn note_page(
    main: &WeakEntity<Main>,
    path: &str,
    note: Option<&Result<Note, String>>,
    kb: &Kb,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx);
    let muted = p.muted;
    let back = main.clone();
    let info = kb
        .notes
        .as_ref()
        .and_then(|n| n.as_ref().ok())
        .and_then(|notes| notes.iter().find(|n| n.info.path == path));
    let title = info.map_or_else(|| path.to_string(), |n| n.info.title.clone());
    let content = match note {
        None => div().text_color(muted).child("Loading…").into_any_element(),
        Some(Err(e)) => div()
            .text_color(p.red)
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_h)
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
        .child(
            panel(cx)
                .child(
                    div()
                        .flex()
                        .child(chip("kb-back".to_string(), "Back", false, cx).on_click(
                            move |_, _, cx| {
                                back.update(cx, |m, cx| m.close_kb_note(cx)).ok();
                            },
                        )),
                )
                .child(
                    theme::h2_scale(tagged("kb-note-title".to_string(), title.clone()))
                        .role(Role::Label)
                        .text_color(p.text_h)
                        .child(title),
                )
                .when_some(meta, |d, meta| d.child(div().text_color(muted).child(meta)))
                .child(theme::mono_meta(div(), cx).child(path.to_string()))
                .child(content),
        )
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
    fn this_week_counts_notes_updated_in_the_last_seven_days() {
        // 2026-01-10T00:00:00Z.
        let now = crate::cc::parse_iso_unix("2026-01-10T00:00:00Z").unwrap();
        let notes = vec![
            note("a", "t", "2026-01-09T12:00:00Z"),
            note("b", "t", "2026-01-03"),
            note("c", "t", "2026-01-02T23:59:59Z"),
            note("d", "t", "not a date"),
        ];
        assert_eq!(updated_this_week(&notes, now), 2);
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
