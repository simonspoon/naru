//! The Files tab's project-wide search (task 2924), Cmd-Shift-F: a port of
//! the web's search panel and its `fileSearch.ts` rules. The panel takes the
//! file tree's place, so the file beside it stays fully visible. See
//! `docs/desktop.md`, "Files (phase 9)".
//!
//! The matching is `core::files::search_files` (what
//! `GET /api/projects/<id>/files/search` runs), off the UI thread. A search
//! runs on Enter or a toggle, never per keystroke: it is a walk of the whole
//! project. A result opens its file the way a tree row does and puts the caret
//! on its line.
//!
//! Ids: the panel `files-search`, its input `files-search-input`, the toggles
//! `files-search-case` / `files-search-word`, close `files-search-close`, the
//! summary `files-search-summary`, the error `files-search-error`; a file's
//! heading `file-search-file-<path>` and its hits `file-search-hit-<path>-<i>`
//! (`i` the hit's index in that file), labelled `<line>: <snippet>`.

use super::find::{self, FindOptions};
use super::{ProjectFiles, Root};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    WeakEntity, Window, actions, div, px, uniform_list,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState, Position};
use gpui_component::{ActiveTheme, Sizable as _};
use naru::core::ProjectFileSearch;
use naru::core::files::{SearchOptions, search_files};
use std::sync::Arc;

actions!(naru_files_search, [SearchProject]);

/// The longest query sent: the mirror of `core::files::MAX_SEARCH_QUERY`.
pub const MAX_SEARCH_QUERY: usize = naru::core::files::MAX_SEARCH_QUERY;

const ROW_H: f32 = 22.;

/// The query to search for, or `None` when there is nothing to ask: empty is
/// the only refusal (never a trim, spaces are searchable text); over-long is
/// clamped to the first [`MAX_SEARCH_QUERY`] characters.
pub fn search_request_query(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    Some(raw.chars().take(MAX_SEARCH_QUERY).collect())
}

/// The line under the query box: what was found, in words. `None` (no search
/// yet) says nothing; a truncated result's counts carry a `+`.
pub fn search_summary(result: Option<&ProjectFileSearch>) -> String {
    let Some(r) = result else {
        return String::new();
    };
    if r.total_matches == 0 {
        return "No results".into();
    }
    let plus = if r.truncated { "+" } else { "" };
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let total = r.total_matches as usize;
    let files = r.files.len();
    format!(
        "{total}{plus} result{} in {files}{plus} file{}",
        s(total),
        s(files)
    )
}

/// One row of the result list: a file's heading or one of its hits.
#[derive(Clone, Debug, PartialEq)]
pub enum ResultRow {
    File {
        path: String,
        /// Its hit count, `+` when the file holds more.
        count: String,
        /// The line its first hit is on (the heading opens there).
        line: u32,
    },
    Hit {
        path: String,
        index: usize,
        line: u32,
        text: String,
    },
}

/// The result as rows, each file's heading before its hits.
pub fn result_rows(result: &ProjectFileSearch) -> Vec<ResultRow> {
    let mut rows = Vec::new();
    for f in &result.files {
        rows.push(ResultRow::File {
            path: f.path.clone(),
            count: format!("{}{}", f.matches.len(), if f.truncated { "+" } else { "" }),
            line: f.matches.first().map_or(1, |m| m.line),
        });
        rows.extend(
            f.matches
                .iter()
                .enumerate()
                .map(|(index, m)| ResultRow::Hit {
                    path: f.path.clone(),
                    index,
                    line: m.line,
                    text: m.text.clone(),
                }),
        );
    }
    rows
}

/// A snippet cut into `(text, matched)` runs for painting, by re-running the
/// in-file find bar's literal scan over it (`fileSearch.ts`'s
/// `snippetSegments`): no offsets travel with a hit.
pub fn snippet_segments(text: &str, query: &str, opts: SearchOptions) -> Vec<(String, bool)> {
    let options = FindOptions {
        case_sensitive: opts.case_sensitive,
        whole_word: opts.whole_word,
        regex: false,
    };
    let found = find::find_matches(text, query, options, usize::MAX);
    let mut out = Vec::new();
    let mut at = 0;
    for m in found.matches {
        if m.start > at {
            out.push((text[at..m.start].to_string(), false));
        }
        out.push((text[m.clone()].to_string(), true));
        at = m.end;
    }
    if at < text.len() || out.is_empty() {
        out.push((text[at..].to_string(), false));
    }
    out
}

/// A completed search: what was asked and the answer.
pub(super) struct SearchRun {
    query: String,
    opts: SearchOptions,
    data: ProjectFileSearch,
    rows: Arc<Vec<ResultRow>>,
}

/// A project's search panel; closing keeps the query and the results.
pub(super) struct SearchPanel {
    pub(super) open: bool,
    input: Entity<InputState>,
    opts: SearchOptions,
    run: Option<SearchRun>,
    busy: bool,
    error: Option<String>,
    /// Bumped per search; an answer for an earlier one is dropped.
    seq: u64,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

/// One key binding: Cmd-Shift-F on the Files screen.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    vec![gpui::KeyBinding::new(
        "cmd-shift-f",
        SearchProject,
        Some(super::panes::CONTEXT),
    )]
}

impl Main {
    /// Cmd-Shift-F: opens the panel and focuses its query, all selected.
    pub(super) fn open_search(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if !matches!(p.root, Root::Live(_)) {
            return;
        }
        if p.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search project"));
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, _, e: &InputEvent, window, cx| {
                    if matches!(e, InputEvent::PressEnter { .. }) {
                        this.run_search(project, window, cx);
                    }
                },
            );
            p.search = Some(SearchPanel {
                open: false,
                input,
                opts: SearchOptions::default(),
                run: None,
                busy: false,
                error: None,
                seq: 0,
                scroll: UniformListScrollHandle::new(),
                _subs: vec![sub],
            });
        }
        let s = p.search.as_mut().expect("made above");
        s.open = true;
        s.input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    /// Escape or ×: the panel goes, the tree is back; the caret goes to the
    /// open file's editor, else to the Files screen.
    pub(super) fn close_search(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Some(s) = p.search.as_mut() else { return };
        s.open = false;
        let editor = p.active_editor().map(|ed| ed.state.clone());
        match (editor, &self.files.focus) {
            (Some(state), _) => state.update(cx, |s, cx| s.focus(window, cx)),
            (None, Some(focus)) => window.focus(focus, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Runs the query as typed with the toggles as set, off the UI thread.
    fn run_search(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        let Some(s) = p.search.as_mut() else { return };
        s.seq += 1;
        let Some(query) = search_request_query(&s.input.read(cx).value()) else {
            s.run = None;
            s.error = None;
            s.busy = false;
            cx.notify();
            return;
        };
        let (seq, opts) = (s.seq, s.opts);
        s.busy = true;
        s.error = None;
        let walk = cx.background_executor().spawn({
            let (root, query) = (root.clone(), query.clone());
            async move { search_files(&root, &query, opts) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = walk.await;
            this.update(cx, |this, cx| {
                let Some(p) = this.files.projects.get_mut(&project) else {
                    return;
                };
                if p.root != Root::Live(root) {
                    return;
                }
                let Some(s) = p.search.as_mut().filter(|s| s.seq == seq) else {
                    return;
                };
                s.busy = false;
                match found {
                    Some(data) => {
                        s.run = Some(SearchRun {
                            rows: Arc::new(result_rows(&data)),
                            query,
                            opts,
                            data,
                        })
                    }
                    None => s.error = Some("Search failed.".into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A toggle flipped: a deliberate re-ask, so the search runs again; the
    /// caret goes back to the query.
    fn toggle_search(
        &mut self,
        project: i64,
        flip: fn(&mut SearchOptions),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self
            .files
            .projects
            .get_mut(&project)
            .and_then(|p| p.search.as_mut())
        else {
            return;
        };
        flip(&mut s.opts);
        s.input.update(cx, |s, cx| s.focus(window, cx));
        self.run_search(project, window, cx);
    }

    /// A result clicked: its file opens as a tree row opens it, with the
    /// caret on `line` (1-based).
    fn open_result(
        &mut self,
        project: i64,
        path: String,
        line: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.landing = Some((path.clone(), line));
        }
        self.open_tab(project, path, false, window, cx);
        self.land(project, window, cx);
    }

    /// Puts the caret on the waiting landing's line once its file is in an
    /// editor (now, or when the read lands); a read-only view scrolls there.
    pub(super) fn land(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Some((path, line)) = p.landing.clone() else {
            return;
        };
        let Some(doc) = p.docs.get(&path) else {
            p.landing = None;
            return;
        };
        let row = line.saturating_sub(1);
        if let Some(ed) = &doc.editor {
            let state = ed.state.clone();
            p.landing = None;
            state.update(cx, |s, cx| {
                s.set_cursor_position(Position::new(row, 0), window, cx)
            });
            cx.notify();
        } else if matches!(doc.view, super::View::Text { .. }) {
            doc.scroll
                .scroll_to_item(row as usize, gpui::ScrollStrategy::Top);
            p.landing = None;
            cx.notify();
        } else if matches!(doc.view, super::View::Failed(_)) {
            p.landing = None;
        }
    }

    /// Whether `project`'s search panel is up.
    pub fn search_open(&self, project: i64) -> bool {
        self.files
            .projects
            .get(&project)
            .and_then(|p| p.search.as_ref())
            .is_some_and(|s| s.open)
    }

    /// `project`'s search summary line, while the panel is up.
    pub fn search_label(&self, project: i64) -> Option<String> {
        let s = self.files.projects.get(&project)?.search.as_ref()?;
        Some(summary_line(s))
    }

    /// `project`'s result rows from the last search.
    pub fn search_rows(&self, project: i64) -> Vec<ResultRow> {
        self.files
            .projects
            .get(&project)
            .and_then(|p| p.search.as_ref())
            .and_then(|s| s.run.as_ref())
            .map(|r| r.rows.to_vec())
            .unwrap_or_default()
    }
}

fn summary_line(s: &SearchPanel) -> String {
    if s.busy {
        return "Searching…".into();
    }
    match search_summary(s.run.as_ref().map(|r| &r.data)) {
        t if t.is_empty() => "Press Enter to search".into(),
        t => t,
    }
}

/// The panel, in the tree's column, while it is up.
pub(super) fn render(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectFiles,
    cx: &App,
) -> Option<AnyElement> {
    let s = p.search.as_ref().filter(|s| s.open)?;
    let theme = cx.theme();
    let (muted, danger) = (theme.muted_foreground, theme.danger);
    let pal = crate::theme::palette(cx);
    let act = |id: &str,
               label: &str,
               text: &str,
               on: bool,
               f: fn(&mut Main, i64, &mut Window, &mut Context<Main>)| {
        let main = main.clone();
        // `.files-find-toggle`-sized shared buttons; a toggled one is held.
        crate::theme::button(tagged(id.to_string(), label.to_string()), on, true, cx)
            .flex_none()
            .text_size(px(12.))
            .cursor_pointer()
            .child(text.to_string())
            .on_click(move |_, window, cx| {
                main.update(cx, |m, cx| f(m, project, window, cx)).ok();
            })
    };
    // `.files-search-bar`: .35rem .5rem over a hairline.
    let bar = div()
        .flex()
        .items_center()
        .gap(px(6.4))
        .px(px(8.))
        .py(px(5.6))
        .border_b_1()
        .border_color(pal.hairline)
        .child(
            div().flex_1().min_w(px(0.)).child(
                Input::new(&s.input)
                    .small()
                    .accessibility_id("files-search-input")
                    .aria_label("Search in project files"),
            ),
        )
        .child(act(
            "files-search-case",
            "Match case",
            "Aa",
            s.opts.case_sensitive,
            |m, p, w, cx| m.toggle_search(p, |o| o.case_sensitive ^= true, w, cx),
        ))
        .child(act(
            "files-search-word",
            "Whole word",
            "|ab|",
            s.opts.whole_word,
            |m, p, w, cx| m.toggle_search(p, |o| o.whole_word ^= true, w, cx),
        ))
        .child(act(
            "files-search-close",
            "Close search",
            "×",
            false,
            |m, p, w, cx| m.close_search(p, w, cx),
        ));
    let summary = summary_line(s);
    let list = s.run.as_ref().map(|run| {
        let rows = run.rows.clone();
        let (query, opts) = (run.query.clone(), run.opts);
        let main = main.clone();
        uniform_list("files-search-rows", rows.len(), move |range, _, cx| {
            let pal = crate::theme::palette(cx);
            let (muted, hot, mark) = (pal.muted, pal.panel_raised, pal.amber);
            let (text_h, ink, edge) = (pal.text_h, pal.text, pal.border);
            range
                .map(|i| {
                    let (id, label, line, path, body): (String, String, u32, String, AnyElement) =
                        match &rows[i] {
                            ResultRow::File { path, count, line } => {
                                let (name, dir) = match path.rsplit_once('/') {
                                    Some((dir, name)) => (name.to_string(), dir.to_string()),
                                    None => (path.clone(), String::new()),
                                };
                                (
                                    format!("file-search-file-{path}"),
                                    format!("{path} ({count})"),
                                    *line,
                                    path.clone(),
                                    // `.files-search-file`: a 3px `--border` rule on
                                    // the left, the name mono in `--text-h`, the
                                    // directory .7rem muted, the count mono .7rem.
                                    div()
                                        .flex()
                                        .gap(px(6.4))
                                        .w_full()
                                        .pl(px(8.))
                                        .border_l(px(3.))
                                        .border_color(edge)
                                        .text_size(px(12.8))
                                        .text_color(text_h)
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_family(crate::theme::tokens::FONT_MONO)
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .truncate()
                                                .text_size(px(11.2))
                                                .text_color(muted)
                                                .child(dir),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .font_family(crate::theme::tokens::FONT_MONO)
                                                .text_size(px(11.2))
                                                .text_color(muted)
                                                .child(count.clone()),
                                        )
                                        .into_any_element(),
                                )
                            }
                            ResultRow::Hit {
                                path,
                                index,
                                line,
                                text,
                            } => {
                                let segs = snippet_segments(text, &query, opts).into_iter().map(
                                    |(t, on)| div().when(on, |d| d.bg(mark.opacity(0.28))).child(t),
                                );
                                (
                                    format!("file-search-hit-{path}-{index}"),
                                    format!("{line}: {text}"),
                                    *line,
                                    path.clone(),
                                    // `.files-search-hit`: mono .75rem, the line number
                                    // muted at .7, the text in `--text`.
                                    div()
                                        .flex()
                                        .gap(px(6.4))
                                        .pl(px(14.))
                                        .font_family(crate::theme::tokens::FONT_MONO)
                                        .text_size(px(12.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .min_w(px(30.))
                                                .flex()
                                                .justify_end()
                                                .opacity(0.7)
                                                .text_color(muted)
                                                .child(line.to_string()),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .min_w(px(0.))
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_color(ink)
                                                .children(segs),
                                        )
                                        .into_any_element(),
                                )
                            }
                        };
                    let main = main.clone();
                    tagged(id, label)
                        .h(px(ROW_H))
                        .flex_none()
                        .px_1()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .hover(move |s| s.bg(hot))
                        .child(body)
                        .on_click(move |_, window, cx| {
                            let path = path.clone();
                            main.update(cx, |m, cx| m.open_result(project, path, line, window, cx))
                                .ok();
                        })
                })
                .collect::<Vec<_>>()
        })
        .size_full()
        .track_scroll(&s.scroll)
    });
    let close = main.clone();
    Some(
        tagged("files-search".to_string(), "Search in project files")
            .role(Role::Group)
            // Escape reaches here before the focused field swallows it.
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                close
                    .update(cx, |m, cx| m.close_search(project, window, cx))
                    .ok();
            })
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            // `.files-search-panel`: a `--surface` card at `--r-md`.
            .bg(pal.surface)
            .rounded(crate::theme::tokens::RADIUS_MD)
            .overflow_hidden()
            .text_size(px(12.8))
            .child(bar)
            .child(
                tagged("files-search-summary".to_string(), summary.clone())
                    .role(Role::Label)
                    .px(px(9.6))
                    .py(px(4.))
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(summary),
            )
            .when_some(s.error.clone(), |d, e| {
                d.child(
                    tagged("files-search-error".to_string(), e.clone())
                        .role(Role::Label)
                        .text_color(danger)
                        .child(e),
                )
            })
            .when_some(list, |d, list| {
                d.child(div().flex_1().min_h(px(0.)).child(list))
            })
            .into_any_element(),
    )
}
