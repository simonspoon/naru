//! The Files tab's Cmd-P "Go to file" box (task 2924): a port of the web's
//! `quickOpen.ts` (ranking a project's file paths against what was typed, the
//! recently opened list an empty query shows) and the overlay that hosts it.
//! See `docs/desktop.md`, "Files (phase 9)".
//!
//! The listing is `core::files::list_file_names` (what
//! `GET /api/projects/<id>/files/names` answers), read off the UI thread each
//! time the box opens; the last listing stays on screen meanwhile. Filtering
//! is in memory over that one capped list, as on the web.
//!
//! Ids: the box `files-quick-open`, its input `files-quick-open-input`, a
//! result row `quick-open-row-<index>` labelled with its path (` (selected)`
//! on the highlighted one), the notes `files-quick-open-note` (truncated
//! listing), `files-quick-open-error` (a pick that is gone) and
//! `files-quick-open-empty`.

use super::{ProjectFiles, Root, tabs};
use crate::Main;
use crate::panels::tagged;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Role, StatefulInteractiveElement, Styled, Subscription, WeakEntity,
    Window, actions, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use naru::core::files::list_file_names;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

actions!(naru_files_quick_open, [QuickOpenFile]);

/// The most rows the box renders for one query.
pub const MAX_QUICK_OPEN_RESULTS: usize = 100;

/// The most recently-opened paths remembered per project.
pub const MAX_RECENT_FILES: usize = 20;

/// Where the recently opened paths live in `Layout::panels`: a map from
/// project id to paths, most recent first (the web's `naru-recent-files`).
pub const RECENT_KEY: &str = "files-recent-files";

/// How well a path matched, best first: the query is the whole file name
/// (0), the start of it (1), scattered through it in order (2), or scattered
/// through the whole path in order (3).
pub type MatchTier = u8;

fn basename_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// True when every character of `needle` appears in `hay` in order.
fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut want = needle.chars().peekable();
    for c in hay.chars() {
        if want.peek() == Some(&c) {
            want.next();
        }
    }
    want.peek().is_none()
}

/// What is actually matched: the query without whitespace, and whether to
/// fold case — not when the query holds an uppercase letter (smart case).
fn normalize(query: &str) -> (String, bool) {
    let stripped: String = query.chars().filter(|c| !c.is_whitespace()).collect();
    let fold = stripped == stripped.to_lowercase();
    (stripped, fold)
}

fn tier_of(needle: &str, hay: &str) -> Option<MatchTier> {
    let base = basename_of(hay);
    if base == needle {
        Some(0)
    } else if base.starts_with(needle) {
        Some(1)
    } else if is_subsequence(needle, base) {
        Some(2)
    } else if is_subsequence(needle, hay) {
        Some(3)
    } else {
        None
    }
}

fn folded(path: &str, fold: bool) -> String {
    if fold {
        path.to_lowercase()
    } else {
        path.to_string()
    }
}

/// The tier `path` matches `query` at, or `None` for no match. An empty
/// query matches nothing here; the empty box is [`empty_query_paths`]'s job.
pub fn match_tier(query: &str, path: &str) -> Option<MatchTier> {
    let (needle, fold) = normalize(query);
    if needle.is_empty() {
        return None;
    }
    tier_of(&needle, &folded(path, fold))
}

/// The paths matching `query`, best first, at most `limit` of them: exact
/// file name > file-name prefix > file-name subsequence > path subsequence;
/// within a tier the shorter path wins, then plain string order. Lengths are
/// in UTF-16 units, as the web compares them.
pub fn rank_paths(query: &str, paths: &[String], limit: usize) -> Vec<String> {
    let (needle, fold) = normalize(query);
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(&String, MatchTier, usize)> = paths
        .iter()
        .filter_map(|p| {
            tier_of(&needle, &folded(p, fold)).map(|t| (p, t, p.encode_utf16().count()))
        })
        .collect();
    hits.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then(a.2.cmp(&b.2))
            .then_with(|| a.0.encode_utf16().cmp(b.0.encode_utf16()))
    });
    hits.into_iter().take(limit).map(|h| h.0.clone()).collect()
}

/// `path` moved to the front of the most-recently-opened list, capped.
pub fn record_recent(recent: &[String], path: &str, max: usize) -> Vec<String> {
    std::iter::once(path.to_string())
        .chain(recent.iter().filter(|p| *p != path).cloned())
        .take(max)
        .collect()
}

/// What the box lists before anything is typed: the recently opened files,
/// most recent first, then any other open tab, then the rest of the project
/// in walk order, at most `limit` in all. A remembered path that is neither
/// open nor in a complete listing drops out; a truncated listing proves
/// nothing, so then every remembered one stays.
pub fn empty_query_paths(
    paths: &[String],
    truncated: bool,
    open: &[String],
    recent: &[String],
    limit: usize,
) -> Vec<String> {
    let listed: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let open_set: HashSet<&str> = open.iter().map(String::as_str).collect();
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |p: &String, out: &mut Vec<String>| {
        if out.len() < limit && seen.insert(p.clone()) {
            out.push(p.clone());
        }
    };
    for p in recent {
        if truncated || open_set.contains(p.as_str()) || listed.contains(p.as_str()) {
            add(p, &mut out);
        }
    }
    for p in open {
        add(p, &mut out);
    }
    for p in paths {
        if out.len() >= limit {
            break;
        }
        add(p, &mut out);
    }
    out
}

/// `project`'s recently opened paths from the layout; anything malformed
/// reads as none.
pub fn load_recent(panels: &BTreeMap<String, Value>, project: i64) -> Vec<String> {
    panels
        .get(RECENT_KEY)
        .and_then(|all| all.get(project.to_string()))
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .take(MAX_RECENT_FILES)
                .collect()
        })
        .unwrap_or_default()
}

/// Stores `recent` as `project`'s list; true when `panels` changed.
pub fn save_recent(panels: &mut BTreeMap<String, Value>, project: i64, recent: &[String]) -> bool {
    let mut all = match panels.get(RECENT_KEY) {
        Some(Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let next = Value::from(recent.to_vec());
    if all.get(&project.to_string()) == Some(&next) {
        return false;
    }
    all.insert(project.to_string(), next);
    panels.insert(RECENT_KEY.to_string(), Value::Object(all));
    true
}

/// The open box.
pub(super) struct QuickOpen {
    project: i64,
    input: Entity<InputState>,
    query: String,
    selected: usize,
    /// The project's recent list as read when the box opened.
    recent: Vec<String>,
    busy: bool,
    error: Option<String>,
    /// Why the last pick did not open (the file is gone).
    open_error: Option<String>,
    _subs: Vec<Subscription>,
}

/// One key binding: Cmd-P on the Files screen.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    vec![gpui::KeyBinding::new(
        "cmd-p",
        QuickOpenFile,
        Some(super::panes::CONTEXT),
    )]
}

impl QuickOpen {
    /// What the box lists now.
    fn results(&self, p: &ProjectFiles) -> Vec<String> {
        let (paths, truncated) = match &p.names {
            Some(n) => (n.paths.as_slice(), n.truncated),
            None => (&[][..], false),
        };
        if self.query.trim().is_empty() {
            let open = tabs::open_paths(&p.tabs);
            empty_query_paths(
                paths,
                truncated,
                &open,
                &self.recent,
                MAX_QUICK_OPEN_RESULTS,
            )
        } else {
            rank_paths(&self.query, paths, MAX_QUICK_OPEN_RESULTS)
        }
    }

    fn current(&self, len: usize) -> usize {
        self.selected.min(len.saturating_sub(1))
    }
}

impl Main {
    /// Cmd-P: opens the box over `project`'s Files screen and lists its files
    /// again; from inside the box, selects what was typed.
    pub(super) fn open_quick_open(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A box left open on another project's screen is not this one's.
        if self
            .files
            .quick
            .as_ref()
            .is_some_and(|q| q.project != project)
        {
            self.files.quick = None;
        }
        if let Some(q) = &self.files.quick {
            q.input.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            });
            return;
        }
        let Some(Root::Live(root)) = self.files.projects.get(&project).map(|p| p.root.clone())
        else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Go to file…"));
        input.update(cx, |s, cx| s.focus(window, cx));
        let typed = cx.subscribe(&input, |this, input, e: &InputEvent, cx| {
            if let (InputEvent::Change, Some(q)) = (e, this.files.quick.as_mut()) {
                q.query = input.read(cx).value().to_string();
                q.selected = 0;
                cx.notify();
            }
        });
        self.files.quick = Some(QuickOpen {
            project,
            input,
            query: String::new(),
            selected: 0,
            recent: load_recent(&self.layout.panels, project),
            busy: true,
            error: None,
            open_error: None,
            _subs: vec![typed],
        });
        self.files.names_seq += 1;
        let seq = self.files.names_seq;
        let listing = cx.background_executor().spawn({
            let root = root.clone();
            async move { list_file_names(&root) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = listing.await;
            this.update(cx, |this, cx| {
                if this.files.names_seq != seq {
                    return;
                }
                if let Some(q) = this.files.quick.as_mut() {
                    q.busy = false;
                    if found.is_none() {
                        q.error = Some("Could not list files.".into());
                    }
                }
                if let (Some(names), Some(p)) = (found, this.files.projects.get_mut(&project))
                    && p.root == Root::Live(root)
                {
                    p.names = Some(names);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Closes the box; the caret goes back to the open file's editor, else
    /// to the Files screen.
    pub(super) fn close_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = self.files.quick.take() else {
            return;
        };
        self.files.names_seq += 1;
        let editor = self
            .files
            .projects
            .get(&q.project)
            .and_then(|p| p.active_editor())
            .map(|ed| ed.state.clone());
        match (editor, &self.files.focus) {
            (Some(state), _) => state.update(cx, |s, cx| s.focus(window, cx)),
            (None, Some(focus)) => window.focus(focus, cx),
            _ => {}
        }
        cx.notify();
    }

    fn quick_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(q) = &self.files.quick else { return };
        let Some(p) = self.files.projects.get(&q.project) else {
            return;
        };
        let len = q.results(p).len();
        let at = q.current(len);
        if let Some(q) = self.files.quick.as_mut() {
            q.selected = at.saturating_add_signed(by).min(len.saturating_sub(1));
            cx.notify();
        }
    }

    /// Opens the highlighted row (Enter; Cmd-Enter beside).
    fn quick_pick_selected(&mut self, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(q) = &self.files.quick else { return };
        let Some(p) = self.files.projects.get(&q.project) else {
            return;
        };
        let results = q.results(p);
        if let Some(path) = results.get(q.current(results.len())).cloned() {
            self.quick_pick(path, beside, window, cx);
        }
    }

    /// A row picked. The listing can be older than the disk: a file gone is a
    /// note in the box (and drops out of the list), never a tab that cannot
    /// load.
    fn quick_pick(
        &mut self,
        path: String,
        beside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.files.quick.as_ref().map(|q| q.project) else {
            return;
        };
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = &p.root else { return };
        if !Path::new(root).join(&path).is_file() {
            if let Some(names) = p.names.as_mut() {
                names.paths.retain(|n| *n != path);
            }
            if let Some(q) = self.files.quick.as_mut() {
                q.open_error = Some(format!(
                    "{path} no longer exists — it was moved or deleted."
                ));
            }
            cx.notify();
            return;
        }
        self.close_quick_open(window, cx);
        self.open_tab(project, path, beside, window, cx);
    }

    /// Puts `path` at the front of `project`'s recent list in the layout;
    /// true when it changed (the caller saves).
    pub(super) fn note_recent(&mut self, project: i64, path: &str) -> bool {
        let recent = load_recent(&self.layout.panels, project);
        if recent.first().map(String::as_str) == Some(path) {
            return false;
        }
        let next = record_recent(&recent, path, MAX_RECENT_FILES);
        save_recent(&mut self.layout.panels, project, &next)
    }

    /// The paths the box lists now, best first (empty when it is closed).
    pub fn quick_open_results(&self) -> Vec<String> {
        let Some(q) = &self.files.quick else {
            return Vec::new();
        };
        match self.files.projects.get(&q.project) {
            Some(p) => q.results(p),
            None => Vec::new(),
        }
    }

    /// Whether the box has its listing (and is open).
    pub fn quick_open_listed(&self) -> bool {
        self.files.quick.as_ref().is_some_and(|q| {
            !q.busy
                && self
                    .files
                    .projects
                    .get(&q.project)
                    .is_some_and(|p| p.names.is_some())
        })
    }
}

/// The box over the Files screen, while open.
pub(super) fn render(
    main: &WeakEntity<Main>,
    state: &Main,
    project: i64,
    cx: &App,
) -> Option<AnyElement> {
    let q = state
        .files
        .quick
        .as_ref()
        .filter(|q| q.project == project)?;
    let p = state.files.projects.get(&project)?;
    let theme = cx.theme();
    let (hot, border, popover, muted, danger) = (
        theme.list_active,
        theme.border,
        theme.popover,
        theme.muted_foreground,
        theme.danger,
    );
    let results = q.results(p);
    let current = q.current(results.len());
    let rows = results.iter().enumerate().map(|(i, path)| {
        let on = i == current;
        let label = if on {
            format!("{path} (selected)")
        } else {
            path.clone()
        };
        let (name, dir) = match path.rsplit_once('/') {
            Some((dir, name)) => (name.to_string(), dir.to_string()),
            None => (path.clone(), String::new()),
        };
        let (main, path) = (main.clone(), path.clone());
        tagged(format!("quick-open-row-{i}"), label)
            .h(px(26.))
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .rounded(theme.radius)
            .when(on, |d| d.bg(hot))
            .hover(move |s| s.bg(hot))
            .child(div().flex_none().child(name))
            .child(div().min_w(px(0.)).truncate().text_color(muted).child(dir))
            .on_click(move |e, window, cx| {
                let beside = e.modifiers().platform;
                let path = path.clone();
                main.update(cx, |m, cx| m.quick_pick(path, beside, window, cx))
                    .ok();
            })
    });
    let empty = results.is_empty().then(|| {
        let text = q.error.clone().unwrap_or_else(|| {
            if q.busy && p.names.is_none() {
                "Listing files…".into()
            } else if q.query.trim().is_empty() {
                "No files.".into()
            } else {
                "No matching files.".into()
            }
        });
        tagged("files-quick-open-empty".to_string(), text.clone())
            .role(Role::Label)
            .px_2()
            .text_color(muted)
            .child(text)
    });
    let note = |id: &str, text: String, color| {
        tagged(id.to_string(), text.clone())
            .role(Role::Label)
            .px_2()
            .text_sm()
            .text_color(color)
            .child(text)
    };
    let truncated = p.names.as_ref().is_some_and(|n| n.truncated);
    let (up, down, enter, esc, again, backdrop) = (
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
        main.clone(),
    );
    Some(
        div()
            .id("files-quick-open-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .pt(px(60.))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                backdrop
                    .update(cx, |m, cx| m.close_quick_open(window, cx))
                    .ok();
            })
            // The input swallows up, down, enter and escape, so they are
            // taken here first.
            .capture_action(move |_: &MoveUp, _, cx| {
                cx.stop_propagation();
                up.update(cx, |m, cx| m.quick_move(-1, cx)).ok();
            })
            .capture_action(move |_: &MoveDown, _, cx| {
                cx.stop_propagation();
                down.update(cx, |m, cx| m.quick_move(1, cx)).ok();
            })
            .capture_action(move |e: &Enter, window, cx| {
                cx.stop_propagation();
                let beside = e.secondary;
                enter
                    .update(cx, |m, cx| m.quick_pick_selected(beside, window, cx))
                    .ok();
            })
            .capture_action(move |_: &Escape, window, cx| {
                cx.stop_propagation();
                esc.update(cx, |m, cx| m.close_quick_open(window, cx)).ok();
            })
            .capture_action(move |_: &QuickOpenFile, window, cx| {
                cx.stop_propagation();
                again
                    .update(cx, |m, cx| m.open_quick_open(project, window, cx))
                    .ok();
            })
            .child(
                tagged("files-quick-open".to_string(), "Go to file")
                    .role(Role::Dialog)
                    // A click inside is not a click on the backdrop.
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .w(px(480.))
                    .max_h(px(420.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(popover)
                    .child(
                        Input::new(&q.input)
                            .accessibility_id("files-quick-open-input")
                            .aria_label("Go to file"),
                    )
                    .when_some(q.open_error.clone(), |d, e| {
                        d.child(note("files-quick-open-error", e, danger))
                    })
                    .when(truncated, |d| {
                        d.child(note(
                            "files-quick-open-note",
                            "This project has more files than the box lists — some may not appear."
                                .into(),
                            muted,
                        ))
                    })
                    .child(
                        div()
                            .id("files-quick-open-rows")
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows)
                            .children(empty),
                    ),
            )
            .into_any_element(),
    )
}
