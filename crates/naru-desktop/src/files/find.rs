//! The Files editor's find and replace bar (task 2921): Cmd-F finds in the
//! open file, Cmd-Alt-F (the web's binding) opens the replace row too. Match
//! case, whole word and regex toggles, a `1 of 3` count, next/previous
//! (Enter, Shift-Enter, wrapping), Replace (the current match, then on to the
//! next) and Replace all (every match, one undo step); every match is filled
//! in the editor and the current one framed and selected. See
//! `docs/desktop.md`, "Files (phase 9)".
//!
//! The rules are a port of the web's `fileFind.ts`, in UTF-8 byte offsets
//! into the editor's text (what the editor's ranges take) where the web
//! counts UTF-16 units. gpui-component's own search panel is not used: it
//! has no whole-word or regex toggle and counts `1/3`. Its `cmd-f`
//! (`Search`) is answered here because the editor is not `searchable`; its
//! `cmd-shift-f` (`Replace`) is left alone, for project search (9F6).

use super::editor::CONTEXT;
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    actions, div, px,
};
use gpui_component::input::{
    EditorState, Escape, Input, InputEvent, InputState, RangeDecoration, RangeDecorationCollection,
    RangeDecorationStyle,
};
use gpui_component::{ActiveTheme, Sizable as _};
use std::ops::Range;

actions!(naru_files, [FindInFile, ReplaceInFile]);

/// The key context around the find bar, where Escape closes it.
pub const FIND_CONTEXT: &str = "FilesFind";

/// The most matches one search reports (`MAX_FIND_MATCHES`); past it the
/// count says `+`. Replace all is not held to it.
pub const MAX_FIND_MATCHES: usize = 2000;

/// The toggles the bar offers; all off is the plain case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
}

/// What a search answers (`FindResult`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FindResult {
    pub matches: Vec<Range<usize>>,
    /// The text holds more matches than were returned.
    pub capped: bool,
    /// The query is not a valid regular expression (regex mode only).
    pub error: Option<String>,
}

/// One replacement: `range` of the searched text becomes `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: String,
}

/// ASCII letters, digits and `_`: what a whole-word boundary is drawn
/// against (`isWordChar`).
fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn same_char(a: char, b: char, case_sensitive: bool) -> bool {
    a == b || (!case_sensitive && a.to_lowercase().eq(b.to_lowercase()))
}

/// The byte length of a literal match of `query` at `at`, if there is one.
/// Case is folded a character at a time, so a match's range is always exact
/// in the text even when the folded forms differ in length.
fn literal_at(text: &str, at: usize, query: &str, case_sensitive: bool) -> Option<usize> {
    let mut chars = text[at..].char_indices();
    let mut end = 0;
    for q in query.chars() {
        let (i, c) = chars.next()?;
        if !same_char(c, q, case_sensitive) {
            return None;
        }
        end = i + c.len_utf8();
    }
    Some(end)
}

/// Whether `range` passes the whole-word rule: a boundary is asked for only
/// on a side that is itself a word character (`wordBounded`), so `(x` still
/// finds `f(x)`.
fn word_bounded(text: &str, range: &Range<usize>) -> bool {
    let first = text[range.start..].chars().next();
    let before = text[..range.start].chars().next_back();
    let last = text[..range.end].chars().next_back();
    let after = text[range.end..].chars().next();
    !(is_word(first) && is_word(before)) && !(is_word(last) && is_word(after))
}

/// The query as a pattern: `^`/`$` per line, case folded unless asked.
fn compile(query: &str, case_sensitive: bool) -> Result<regex::Regex, String> {
    regex::RegexBuilder::new(query)
        .multi_line(true)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| e.to_string())
}

/// The next character boundary after `at`.
fn step(text: &str, at: usize) -> usize {
    at + text[at..].chars().next().map_or(1, char::len_utf8)
}

/// Every match of `query` in `text`, in order, never overlapping, at most
/// `limit` (`findMatches`). An empty query matches nothing; in regex mode an
/// empty match is skipped, and an invalid pattern is reported, not thrown.
pub fn find_matches(text: &str, query: &str, options: FindOptions, limit: usize) -> FindResult {
    let mut out = FindResult::default();
    if query.is_empty() {
        return out;
    }
    let push = |out: &mut FindResult, m: Range<usize>| {
        if out.matches.len() == limit {
            out.capped = true;
            return false;
        }
        out.matches.push(m);
        true
    };
    if options.regex {
        let re = match compile(query, options.case_sensitive) {
            Ok(re) => re,
            Err(e) => {
                out.error = Some(e);
                return out;
            }
        };
        let mut at = 0;
        while at <= text.len() {
            let Some(m) = re.find_at(text, at) else { break };
            let range = m.range();
            if range.is_empty() || (options.whole_word && !word_bounded(text, &range)) {
                if range.start >= text.len() {
                    break;
                }
                at = step(text, range.start);
                continue;
            }
            at = range.end;
            if !push(&mut out, range) {
                break;
            }
        }
        return out;
    }
    let mut at = 0;
    while at < text.len() {
        match literal_at(text, at, query, options.case_sensitive) {
            Some(len) if !options.whole_word || word_bounded(text, &(at..at + len)) => {
                if !push(&mut out, at..at + len) {
                    break;
                }
                at += len;
            }
            _ => at = step(text, at),
        }
    }
    out
}

/// A regex replacement template filled in (`expandReplacement`): `$1`..`$99`
/// are groups, `$&` the whole match, `$$` a dollar; a number naming no group
/// is left as typed, and a group that took no part is empty.
pub fn expand_replacement(template: &str, groups: &[Option<&str>]) -> String {
    let b = template.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let group = |n: usize| (n >= 1 && n < groups.len()).then(|| groups[n].unwrap_or(""));
    while i < b.len() {
        if b[i] == b'$' && i + 1 < b.len() {
            let next = b[i + 1];
            if next == b'$' {
                out.push('$');
                i += 2;
                continue;
            }
            if next == b'&' {
                out.push_str(groups.first().copied().flatten().unwrap_or(""));
                i += 2;
                continue;
            }
            if next.is_ascii_digit() {
                let one = (next - b'0') as usize;
                let two = b
                    .get(i + 2)
                    .filter(|d| d.is_ascii_digit())
                    .map(|d| one * 10 + (d - b'0') as usize);
                if let Some(g) = two.and_then(group) {
                    out.push_str(g);
                    i += 3;
                    continue;
                }
                if let Some(g) = group(one) {
                    out.push_str(g);
                    i += 2;
                    continue;
                }
            }
        }
        let c = template[i..].chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// The edits that replace matches of `query` with `replacement`: every match
/// (not held to `MAX_FIND_MATCHES`), or only `only` when it is still a real
/// match (`replaceEdits`). In regex mode `$` forms come from the match's own
/// groups; otherwise the replacement is verbatim.
pub fn replace_edits(
    text: &str,
    query: &str,
    replacement: &str,
    options: FindOptions,
    only: Option<Range<usize>>,
) -> Result<Vec<TextEdit>, String> {
    let found = find_matches(text, query, options, usize::MAX);
    if let Some(e) = found.error {
        return Err(e);
    }
    let targets = found
        .matches
        .into_iter()
        .filter(|m| only.as_ref().is_none_or(|o| o == m));
    if !options.regex {
        return Ok(targets
            .map(|range| TextEdit {
                range,
                text: replacement.to_string(),
            })
            .collect());
    }
    let re = compile(query, options.case_sensitive)?;
    Ok(targets
        .map(|range| {
            let text = match re.captures_at(text, range.start) {
                Some(caps) if caps.get(0).map(|m| m.range()) == Some(range.clone()) => {
                    let groups: Vec<Option<&str>> =
                        caps.iter().map(|g| g.map(|g| g.as_str())).collect();
                    expand_replacement(replacement, &groups)
                }
                _ => text[range.clone()].to_string(),
            };
            TextEdit { range, text }
        })
        .collect())
}

/// `text` with `edits` (ordered, non-overlapping) applied (`applyEdits`).
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for e in edits {
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The match a fresh search lands on from `offset`: the first at or after it
/// going forward, the last before it going back, wrapping when there is none
/// that way (`matchIndexFrom`).
pub fn match_index_from(matches: &[Range<usize>], offset: usize, forward: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(if forward {
        matches.iter().position(|m| m.start >= offset).unwrap_or(0)
    } else {
        matches
            .iter()
            .rposition(|m| m.start < offset)
            .unwrap_or(matches.len() - 1)
    })
}

/// Next or previous from `index`, wrapping at both ends; an index that is no
/// match enters at the near end for the direction (`stepMatch`).
pub fn step_match(total: usize, index: Option<usize>, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match index.filter(|&i| i < total) {
        None if forward => 0,
        None => total - 1,
        Some(i) if forward => (i + 1) % total,
        Some(i) => (i + total - 1) % total,
    })
}

/// The counter (`matchLabel`): `No results`, else `N of M`, `+` when capped.
pub fn match_label(index: Option<usize>, total: usize, capped: bool) -> String {
    if total == 0 {
        return "No results".into();
    }
    let shown = index.unwrap_or(0).min(total - 1) + 1;
    format!("{shown} of {total}{}", if capped { "+" } else { "" })
}

/// The bar's state, kept on the open editor across close and reopen (the
/// query and toggles survive, as the web's do).
pub(super) struct FindBar {
    pub(super) open: bool,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    replace_open: bool,
    options: FindOptions,
    found: FindResult,
    /// The current match, clamped into `found` when read.
    index: Option<usize>,
    /// Where a search runs from: the caret when the bar opened, then the
    /// match last stepped to (`anchorAfterStep`).
    anchor: usize,
    /// What the last Replace all said.
    note: Option<String>,
    all: RangeDecorationCollection,
    current: RangeDecorationCollection,
    _subs: Vec<Subscription>,
}

impl FindBar {
    fn current(&self) -> Option<usize> {
        let n = self.found.matches.len();
        (n > 0).then(|| self.index.unwrap_or(0).min(n - 1))
    }
}

/// One key binding per find action, bound with the editor's.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    vec![
        gpui::KeyBinding::new("cmd-f", FindInFile, Some(CONTEXT)),
        gpui::KeyBinding::new("cmd-alt-f", ReplaceInFile, Some(CONTEXT)),
        gpui::KeyBinding::new("escape", Escape, Some(FIND_CONTEXT)),
    ]
}

impl Main {
    fn find_bar(&mut self, project: i64) -> Option<(&Entity<EditorState>, &mut FindBar)> {
        let ed = self.files.projects.get_mut(&project)?.editor.as_mut()?;
        Some((&ed.state, ed.find.as_mut()?))
    }

    /// Opens the bar (Cmd-F; with `replace`, Cmd-Alt-F and its replace row)
    /// and focuses the query, all selected; on a bar already up, refocuses.
    pub(super) fn open_find(
        &mut self,
        project: i64,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.editor.as_mut())
        else {
            return;
        };
        if ed.find.is_none() {
            let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
            let (all, current) = ed.state.update(cx, |s, cx| {
                (
                    s.create_range_decorations_collection(vec![], cx),
                    s.create_range_decorations_collection(vec![], cx),
                )
            });
            let subs = vec![
                cx.subscribe_in(
                    &query,
                    window,
                    move |this, _, e: &InputEvent, window, cx| match e {
                        InputEvent::Change => this.run_find(project, true, cx),
                        InputEvent::PressEnter { shift, .. } => {
                            this.step_find(project, !shift, window, cx)
                        }
                        _ => {}
                    },
                ),
                cx.subscribe_in(
                    &replacement,
                    window,
                    move |this, _, e: &InputEvent, window, cx| {
                        if matches!(e, InputEvent::PressEnter { .. }) {
                            this.replace_one(project, window, cx);
                        }
                    },
                ),
            ];
            ed.find = Some(FindBar {
                open: false,
                query,
                replacement,
                replace_open: false,
                options: FindOptions::default(),
                found: FindResult::default(),
                index: None,
                anchor: 0,
                note: None,
                all,
                current,
                _subs: subs,
            });
        }
        let caret = ed.state.read(cx).selected_range().start;
        let bar = ed.find.as_mut().unwrap();
        let was_open = bar.open;
        bar.replace_open |= replace;
        let focus = if replace && was_open {
            bar.replacement.clone()
        } else {
            bar.query.clone()
        };
        focus.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        if !was_open {
            bar.open = true;
            bar.anchor = caret;
            self.run_find(project, true, cx);
        }
        cx.notify();
    }

    /// Searches again from the anchor (a query or toggle change, or opening)
    /// and lands on a match (`runFind`).
    fn run_find(&mut self, project: i64, forward: bool, cx: &mut Context<Self>) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        bar.found = search(state, bar, cx);
        bar.index = match_index_from(&bar.found.matches, bar.anchor, forward);
        bar.note = None;
        self.paint_find(project, true, cx);
    }

    /// Recounts after the text changed under an open bar, keeping the index.
    pub(super) fn refresh_find(&mut self, project: i64, cx: &mut Context<Self>) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        if !bar.open {
            return;
        }
        bar.found = search(state, bar, cx);
        self.paint_find(project, false, cx);
    }

    /// Next or previous match, wrapping (`stepMatch`); the anchor follows.
    pub(super) fn step_find(
        &mut self,
        project: i64,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, bar)) = self.find_bar(project) else {
            return;
        };
        bar.index = step_match(bar.found.matches.len(), bar.current(), forward);
        bar.query.update(cx, |s, cx| s.focus(window, cx));
        if let Some(m) = bar.index.and_then(|i| bar.found.matches.get(i)) {
            bar.anchor = m.start;
        }
        self.paint_find(project, true, cx);
    }

    /// Flips one toggle and searches again.
    fn toggle_find(
        &mut self,
        project: i64,
        flip: fn(&mut FindOptions),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, bar)) = self.find_bar(project) else {
            return;
        };
        flip(&mut bar.options);
        // A click on the bar leaves the field; the web hands it back too.
        bar.query.update(cx, |s, cx| s.focus(window, cx));
        self.run_find(project, true, cx);
    }

    /// Fills every match, frames the current one and, with `select`, selects
    /// it in the editor (which scrolls it into view). Focus stays in the bar.
    fn paint_find(&mut self, project: i64, select: bool, cx: &mut Context<Self>) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        let warning = cx.theme().warning;
        let current = bar.current().map(|i| bar.found.matches[i].clone());
        bar.all.set(
            bar.found
                .matches
                .iter()
                .map(|m| {
                    RangeDecoration::new(m.clone())
                        .with_style(RangeDecorationStyle::Fill)
                        .with_color(warning.opacity(0.3))
                })
                .collect(),
            cx,
        );
        bar.current.set(
            current
                .iter()
                .map(|m| RangeDecoration::new(m.clone()).with_color(warning))
                .collect(),
            cx,
        );
        if select && let Some(m) = current {
            state.update(cx, |s, cx| s.set_selected_range(m, cx));
        }
        cx.notify();
    }

    /// Closes the bar, keeping its query, and hands the caret back to the
    /// code with the last match still selected.
    pub(super) fn close_find(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        if !bar.open {
            return;
        }
        bar.open = false;
        bar.index = None;
        bar.all.clear(cx);
        bar.current.clear(cx);
        state.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Replaces the current match, then lands on the next one after what was
    /// put in, so a replacement that itself matches is not replaced again.
    pub(super) fn replace_one(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        bar.replacement.update(cx, |s, cx| s.focus(window, cx));
        let Some(m) = bar.current().map(|i| bar.found.matches[i].clone()) else {
            return;
        };
        let text = state.read(cx).value().to_string();
        let query = bar.query.read(cx).value().to_string();
        let replacement = bar.replacement.read(cx).value().to_string();
        let Ok(edits) = replace_edits(&text, &query, &replacement, bar.options, Some(m)) else {
            return;
        };
        let Some(edit) = edits.first() else { return };
        let anchor = edit.range.start + edit.text.len();
        state.update(cx, |s, cx| {
            s.set_selected_range(edit.range.clone(), cx);
            s.replace(edit.text.clone(), window, cx);
        });
        bar.anchor = anchor;
        bar.note = None;
        bar.found = search(state, bar, cx);
        bar.index = match_index_from(&bar.found.matches, anchor, true);
        self.paint_find(project, true, cx);
    }

    /// Replaces every match as one undoable edit and says how many.
    pub(super) fn replace_all(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((state, bar)) = self.find_bar(project) else {
            return;
        };
        bar.replacement.update(cx, |s, cx| s.focus(window, cx));
        let text = state.read(cx).value().to_string();
        let query = bar.query.read(cx).value().to_string();
        let replacement = bar.replacement.read(cx).value().to_string();
        let note = match replace_edits(&text, &query, &replacement, bar.options, None) {
            Err(_) => "Invalid regex".to_string(),
            Ok(edits) if edits.is_empty() => "Nothing to replace".to_string(),
            Ok(edits) => {
                let next = apply_edits(&text, &edits);
                // A whole-document replace resets the caret to the top; put
                // it back where it was, clamped, so the view keeps its place.
                state.update(cx, |s, cx| {
                    let caret = s.selected_range().start.min(next.len());
                    s.replace_all(next, window, cx);
                    s.set_selected_range(caret..caret, cx);
                });
                format!("Replaced {}", edits.len())
            }
        };
        bar.found = search(state, bar, cx);
        bar.index = None;
        bar.note = Some(note);
        self.paint_find(project, false, cx);
    }

    /// The find bar's count for `project`'s open file, while the bar is up.
    pub fn find_label(&self, project: i64) -> Option<String> {
        let bar = self
            .files
            .projects
            .get(&project)?
            .editor
            .as_ref()?
            .find
            .as_ref()?;
        bar.open
            .then(|| match_label(bar.current(), bar.found.matches.len(), bar.found.capped))
    }
}

/// The bar's matches over the editor's text now.
fn search(state: &Entity<EditorState>, bar: &FindBar, cx: &App) -> FindResult {
    let text = state.read(cx).value();
    let query = bar.query.read(cx).value();
    find_matches(&text, &query, bar.options, MAX_FIND_MATCHES)
}

/// The bar over the editor: query, count, toggles, prev/next, the replace
/// toggle and close; the replace row under it when open.
pub(super) fn render(
    main: &WeakEntity<Main>,
    project: i64,
    bar: &FindBar,
    cx: &App,
) -> Option<AnyElement> {
    if !bar.open {
        return None;
    }
    let theme = cx.theme();
    let (muted, border, active) = (theme.muted_foreground, theme.border, theme.list_active);
    let radius = theme.radius;
    let button = |id: &str, label: &str, text: &str, on: bool| {
        tagged(id.to_string(), label.to_string())
            .flex_none()
            .px_2()
            .rounded(radius)
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .when(on, |d| d.bg(active))
            .hover(|s| s.bg(active))
            .child(text.to_string())
    };
    let act = |id: &str,
               label: &str,
               text: &str,
               on: bool,
               f: fn(&mut Main, i64, &mut Window, &mut Context<Main>)| {
        let main = main.clone();
        button(id, label, text, on).on_click(move |_, window, cx| {
            main.update(cx, |m, cx| f(m, project, window, cx)).ok();
        })
    };
    let has_match = !bar.found.matches.is_empty();
    let count = match &bar.found.error {
        Some(_) => "Invalid regex".to_string(),
        None => match_label(bar.current(), bar.found.matches.len(), bar.found.capped),
    };
    let o = bar.options;
    let close = main.clone();
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            div()
                .w(px(220.))
                .child(Input::new(&bar.query).small().aria_label("Find in file")),
        )
        .child(
            tagged("file-find-count".to_string(), count.clone())
                .role(Role::Label)
                .min_w(px(72.))
                .text_color(muted)
                .child(count),
        )
        .child(act(
            "file-find-case",
            "Match case",
            "Aa",
            o.case_sensitive,
            |m, p, w, cx| m.toggle_find(p, |o| o.case_sensitive ^= true, w, cx),
        ))
        .child(act(
            "file-find-word",
            "Whole word",
            "|ab|",
            o.whole_word,
            |m, p, w, cx| m.toggle_find(p, |o| o.whole_word ^= true, w, cx),
        ))
        .child(act(
            "file-find-regex",
            "Regular expression",
            ".*",
            o.regex,
            |m, p, w, cx| m.toggle_find(p, |o| o.regex ^= true, w, cx),
        ))
        .child(act(
            "file-find-prev",
            "Previous match",
            "↑",
            false,
            |m, p, w, cx| m.step_find(p, false, w, cx),
        ))
        .child(act(
            "file-find-next",
            "Next match",
            "↓",
            false,
            |m, p, w, cx| m.step_find(p, true, w, cx),
        ))
        .child(act(
            "file-find-replace-toggle",
            "Replace",
            "Replace",
            bar.replace_open,
            |m, p, w, cx| m.toggle_replace(p, w, cx),
        ))
        .child(act(
            "file-find-close",
            "Close find",
            "×",
            false,
            |m, p, w, cx| m.close_find(p, w, cx),
        ));
    let replace = bar.replace_open.then(|| {
        let note = bar.note.clone().unwrap_or_default();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                div().w(px(220.)).child(
                    Input::new(&bar.replacement)
                        .small()
                        .aria_label("Replace with"),
                ),
            )
            .child(
                tagged("file-find-note".to_string(), note.clone())
                    .role(Role::Label)
                    .min_w(px(72.))
                    .text_color(muted)
                    .child(note),
            )
            .child(
                act(
                    "file-replace-one",
                    "Replace this match",
                    "Replace",
                    false,
                    |m, p, w, cx| m.replace_one(p, w, cx),
                )
                .when(!has_match, |d| d.opacity(0.5)),
            )
            .child(
                act(
                    "file-replace-all",
                    "Replace every match",
                    "Replace all",
                    false,
                    |m, p, w, cx| m.replace_all(p, w, cx),
                )
                .when(!has_match, |d| d.opacity(0.5)),
            )
    });
    Some(
        tagged("file-find".to_string(), "Find in file")
            .role(Role::Group)
            .key_context(FIND_CONTEXT)
            // Escape reaches here before the focused field swallows it.
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                close
                    .update(cx, |m, cx| m.close_find(project, window, cx))
                    .ok();
            })
            .flex()
            .flex_col()
            .gap_1()
            .text_sm()
            .child(row)
            .when_some(replace, |d, r| d.child(r))
            .into_any_element(),
    )
}

impl Main {
    /// The bar's Replace button: shows or hides the replace row.
    fn toggle_replace(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, bar)) = self.find_bar(project) else {
            return;
        };
        bar.replace_open = !bar.replace_open;
        let focus = if bar.replace_open {
            bar.replacement.clone()
        } else {
            bar.query.clone()
        };
        focus.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }
}
