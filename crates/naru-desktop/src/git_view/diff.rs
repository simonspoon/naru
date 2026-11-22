//! The Git tab's diff pane (task 2929): the picked file's diff of one side,
//! in gpui-component's `Diff` (split or inline), with the web's notes (no
//! hunks, truncated). See `docs/desktop.md`, "Git (phase 9)". The rules are
//! pure (`diffModel.ts`'s `emptyDiffReason` and `initialDiffMode`,
//! `gitWorktree.ts`'s `reconcileSelection`, the side choice of
//! `GitWorkingTree.tsx`) and covered by `tests/git_diff.rs`; the rest is the
//! pane's state and its render.
//!
//! The diff is `core::git::diff_and_digest` on a fresh `view_of` (the route
//! `get_project_git_diff`'s steps), read on the background executor whenever
//! the selection changes and whenever the tab reads again; an answer for an
//! earlier read is dropped.

use super::ProjectGit;
use super::hunks::{self, HunkModel};
use super::status::{Entry, Section};
use crate::Main;
use crate::panels::tagged;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::diff::{
    Diff, DiffEvent, DiffFile, DiffLineRange, DiffMode, DiffParseOptions, DiffState,
};
use naru::core::git::{diff_and_digest, view_of};

/// Where the picked mode lives in `Layout::panels` (`"split"` / `"inline"`),
/// where the web keeps `naru-git-diff-mode`.
pub const MODE_KEY: &str = "git-diff-mode";

/// The line `git.rs::capped` appends when it cuts a diff.
pub const TRUNCATED_NOTICE: &str = "[diff truncated]";

pub const TRUNCATED_WARNING: &str = "Diff truncated at 256 KiB; only the first part is shown.";
pub const NO_SELECTION: &str = "Select a file to see its diff.";
pub const UNTRACKED_FOLDER: &str =
    "An untracked folder: its files are listed once it is staged. Stage it to see them.";
pub const NO_DIFF: &str = "No diff.";
pub const LOADING: &str = "Loading diff…";

/// Split (old | new) or inline (one column).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Split,
    Inline,
}

impl Mode {
    /// A stored word; anything else is the default, split.
    pub fn parse(stored: Option<&str>) -> Mode {
        match stored {
            Some("inline") => Mode::Inline,
            _ => Mode::Split,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Mode::Split => "split",
            Mode::Inline => "inline",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Mode::Split => "Split",
            Mode::Inline => "Inline",
        }
    }

    pub(super) fn diff_mode(self) -> DiffMode {
        match self {
            Mode::Split => DiffMode::Split,
            Mode::Inline => DiffMode::Unified,
        }
    }
}

/// The side of the file a section's diff shows, as `diff_of_file`'s
/// `staged`: Staged the index's, Conflicts none (against HEAD), Changes and
/// Untracked the working tree's.
pub fn side_of(section: Section) -> Option<bool> {
    match section {
        Section::Staged => Some(true),
        Section::Conflicts => None,
        Section::Changes | Section::Untracked => Some(false),
    }
}

/// The word a pane's label gives the side.
pub fn side_word(section: Section) -> &'static str {
    match section {
        Section::Staged => "staged",
        Section::Conflicts => "conflict",
        Section::Changes => "unstaged",
        Section::Untracked => "untracked",
    }
}

/// The file whose diff is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub section: Section,
    pub path: String,
}

/// The selection after the file list changed: the same when its path is
/// still in its section; a file that moved to another section (a staged file
/// now only in Changes) is followed there; gone, `None`.
pub fn reconcile(sel: &Selection, sections: &[(Section, Vec<Entry>)]) -> Option<Selection> {
    let has = |s: Section| {
        sections
            .iter()
            .any(|(k, es)| *k == s && es.iter().any(|e| e.file.path == sel.path))
    };
    if has(sel.section) {
        return Some(sel.clone());
    }
    sections
        .iter()
        .map(|(k, _)| *k)
        .find(|k| has(*k))
        .map(|section| Selection {
            section,
            path: sel.path.clone(),
        })
}

/// Whether the text has a hunk header.
fn has_hunk(diff: &str) -> bool {
    diff.lines().any(|l| l.starts_with("@@"))
}

/// What a diff with no hunk says about the file (`emptyDiffReason`): the
/// header lines before where a hunk would be. Binary wins over the rest.
pub fn empty_reason(diff: &str) -> Option<String> {
    if has_hunk(diff) {
        return None;
    }
    let (mut binary, mut new, mut deleted) = (false, false, false);
    let (mut rename_from, mut rename_to) = (false, false);
    let (mut old_mode, mut new_mode): (Option<&str>, Option<&str>) = (None, None);
    for l in diff.lines() {
        if (l.starts_with("Binary files ") && l.ends_with(" differ"))
            || l.starts_with("GIT binary patch")
        {
            binary = true;
        } else if l.starts_with("new file mode") {
            new = true;
        } else if l.starts_with("deleted file mode") {
            deleted = true;
        } else if l.starts_with("rename from ") {
            rename_from = true;
        } else if l.starts_with("rename to ") {
            rename_to = true;
        } else if let Some(m) = l.strip_prefix("old mode ") {
            old_mode = Some(m.trim());
        } else if let Some(m) = l.strip_prefix("new mode ") {
            new_mode = Some(m.trim());
        }
    }
    if binary {
        Some("Binary file, no text diff.".into())
    } else if rename_from && rename_to {
        Some("Renamed without content changes.".into())
    } else if let (Some(a), Some(b)) = (old_mode, new_mode) {
        Some(format!(
            "File mode changed from {a} to {b}, no content change."
        ))
    } else if new {
        Some("Empty file added.".into())
    } else if deleted {
        Some("Empty file deleted.".into())
    } else {
        None
    }
}

/// Whether `capped` cut the diff.
pub fn is_truncated(diff: &str) -> bool {
    diff.ends_with(&format!("\n{TRUNCATED_NOTICE}")) || diff == TRUNCATED_NOTICE
}

/// A diff read, ready to show.
pub struct Parsed {
    /// The text read.
    pub text: String,
    /// Said instead of a diff: `No diff.`, the empty reason, or why the text
    /// could not be read.
    pub note: Option<String>,
    pub truncated: bool,
    /// Empty when there is a note.
    pub files: Vec<DiffFile>,
}

/// Parses the text of one file's diff.
pub fn analyze(diff: &str) -> Parsed {
    let truncated = is_truncated(diff);
    let body = diff
        .strip_suffix(TRUNCATED_NOTICE)
        .unwrap_or(diff)
        .trim_end_matches('\n');
    let note = |note: String| Parsed {
        text: diff.to_string(),
        note: Some(note),
        truncated,
        files: Vec::new(),
    };
    if body.trim().is_empty() {
        return note(NO_DIFF.into());
    }
    if !has_hunk(body) {
        return note(empty_reason(body).unwrap_or_else(|| NO_DIFF.into()));
    }
    let patch = format!("{body}\n");
    match DiffFile::parse_with(&patch, DiffParseOptions::new().truncated_hunks(true)) {
        Ok(files) if !files.is_empty() => Parsed {
            text: diff.to_string(),
            note: None,
            truncated,
            files,
        },
        Ok(_) => note(NO_DIFF.into()),
        Err(e) => note(format!("Could not read this diff: {e}")),
    }
}

/// The diff of `path` on one side of a fresh status and its hunk digest
/// (`diff_and_digest`, the route's); `""` when the file is not in it or git
/// failed (the route's `diff: ""`).
fn read_diff(dir: &str, path: &str, staged: Option<bool>) -> (String, Option<String>) {
    let Some(view) = view_of(dir) else {
        return (String::new(), None);
    };
    let Some(file) = view
        .files
        .iter()
        .find(|f| f.path == path || f.orig_path.as_deref() == Some(path))
    else {
        return (String::new(), None);
    };
    diff_and_digest(dir, file, path, staged).unwrap_or_default()
}

/// What the pane shows for one project.
#[derive(Default)]
pub(super) struct DiffSlot {
    pub sel: Option<Selection>,
    /// The note, truncation and whether hunks show, once read.
    shown: Option<Shown>,
    state: Option<Entity<DiffState>>,
    /// Bumped by every read; an answer for an earlier one is dropped.
    generation: u64,
    /// A read is running: the hunk controls are off until it lands.
    pub reading: bool,
    /// Re-renders the tab when the gutter's line pick changes.
    _sub: Option<Subscription>,
}

struct Shown {
    text: String,
    note: Option<String>,
    truncated: bool,
    /// The hunk digest of the text; `None` when it takes no hunk operations.
    digest: Option<String>,
    /// The text's hunks, read when it has a digest.
    model: Option<HunkModel>,
}

impl DiffSlot {
    /// The diff view, once there is one (the list keys focus it).
    pub fn view(&self) -> Option<&Entity<DiffState>> {
        self.state.as_ref()
    }

    /// Whether the diff (not a note) is showing.
    pub fn showing(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.note.is_none())
    }

    /// The digest of the diff shown, when it takes hunk operations.
    pub fn digest(&self) -> Option<&str> {
        self.shown.as_ref()?.digest.as_deref()
    }

    /// The hunks of the diff shown, when it takes hunk operations.
    pub fn model(&self) -> Option<&HunkModel> {
        self.shown.as_ref()?.model.as_ref()
    }

    /// The changed lines picked in the gutter, as `(hunk, idx)` keys.
    pub fn picked_lines(&self, cx: &App) -> Vec<(usize, usize)> {
        let (Some(model), Some(state)) = (self.model(), &self.state) else {
            return Vec::new();
        };
        match state.read(cx).selected_lines() {
            Some(range) => hunks::lines_in_range(model, &range),
            None => Vec::new(),
        }
    }

    /// Drops the gutter's line pick.
    pub fn clear_lines(&self, cx: &mut App) {
        if let Some(s) = &self.state {
            s.update(cx, |s, cx| s.set_selected_lines(None, cx));
        }
    }
}

impl Main {
    /// The picked mode, from the layout.
    pub fn diff_mode(&self) -> Mode {
        Mode::parse(self.layout.panels.get(MODE_KEY).and_then(|v| v.as_str()))
    }

    /// The file whose diff `project`'s tab shows.
    pub fn git_selection(&self, project: i64) -> Option<&Selection> {
        self.git.projects.get(&project)?.diff.sel.as_ref()
    }

    /// Whether `project`'s diff pane is showing a diff (not a note).
    pub fn git_diff_showing(&self, project: i64) -> bool {
        self.git
            .projects
            .get(&project)
            .is_some_and(|p| p.diff.showing())
    }

    /// The digest of the diff shown for `project`'s pick, for the tests.
    pub fn git_diff_digest(&self, project: i64) -> Option<&str> {
        self.git.projects.get(&project)?.diff.digest()
    }

    /// The changed lines picked in `project`'s diff gutter, for the tests.
    pub fn git_picked_lines(&self, project: i64, cx: &App) -> Vec<(usize, usize)> {
        self.git
            .projects
            .get(&project)
            .map(|p| p.diff.picked_lines(cx))
            .unwrap_or_default()
    }

    /// Sets `project`'s gutter line pick as a drag would, for the tests.
    pub fn git_pick_lines(&self, project: i64, range: Option<DiffLineRange>, cx: &mut App) {
        if let Some(s) = self
            .git
            .projects
            .get(&project)
            .and_then(|p| p.diff.state.clone())
        {
            s.update(cx, |s, cx| s.set_selected_lines(range, cx));
        }
    }

    /// The text of the diff read for `project`'s pick, for the tests.
    pub fn git_diff_text(&self, project: i64) -> Option<&str> {
        Some(
            self.git
                .projects
                .get(&project)?
                .diff
                .shown
                .as_ref()?
                .text
                .as_str(),
        )
    }

    /// Sets the list's selection (task 2966) and, when its primary row is
    /// another one, reads that row's diff. The diff shows the primary.
    pub(super) fn set_list_sel(
        &mut self,
        project: i64,
        sel: Option<super::tree::Sel>,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        let primary = super::tree::primary_of(sel.as_ref());
        p.list.sel = sel;
        if primary == p.diff.sel {
            cx.notify();
            return;
        }
        p.diff.sel = primary;
        p.diff.shown = None;
        self.load_diff(project, cx);
    }

    /// After a read of the tree: follows or drops the selection (and prunes a
    /// multi-selection to the rows shown), then reads its diff again.
    pub(super) fn reconcile_selection(&mut self, project: i64, cx: &mut Context<Self>) {
        let tree = self.git_tree_mode();
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        // A failed or non-repo read keeps the pick; only a read tree moves it.
        let Some((_, view)) = p.view() else {
            return;
        };
        let sections = super::status::split_sections(&view.files);
        let next = super::tree::reconcile_selection(p.list.sel.as_ref(), &sections);
        let next =
            super::tree::pruned(next.as_ref(), &super::tree::shown(&p.list, tree, &sections));
        let primary = super::tree::primary_of(next.as_ref());
        if primary != p.diff.sel {
            p.diff.shown = None;
        }
        p.diff.sel = primary;
        p.list.sel = next;
        self.load_diff(project, cx);
    }

    /// Reads the selected file's diff off the UI thread.
    fn load_diff(&mut self, project: i64, cx: &mut Context<Self>) {
        let mode = self.diff_mode();
        let Some(p) = self.git.projects.get_mut(&project) else {
            return;
        };
        p.diff.generation += 1;
        let generation = p.diff.generation;
        p.diff.reading = false;
        let (Some(sel), Some((dir, _))) = (p.diff.sel.clone(), p.view()) else {
            p.diff.shown = None;
            cx.notify();
            return;
        };
        if sel.path.ends_with('/') {
            // An untracked folder has no diff to read.
            p.diff.shown = None;
            cx.notify();
            return;
        }
        let dir = dir.to_string();
        let side = side_of(sel.section);
        p.diff.reading = true;
        let job = cx.background_executor().spawn(async move {
            let (text, digest) = read_diff(&dir, &sel.path, side);
            let parsed = analyze(&text);
            // Hunks only for a diff that takes hunk operations and shows.
            let digest = digest.filter(|_| parsed.note.is_none());
            let model = digest.as_ref().map(|_| hunks::parse_hunks(&text));
            (parsed, digest, model)
        });
        cx.spawn(async move |this, cx| {
            let (parsed, digest, model) = job.await;
            this.update(cx, |this, cx| {
                let Some(p) = this.git.projects.get_mut(&project) else {
                    return;
                };
                if p.diff.generation != generation {
                    return;
                }
                p.diff.reading = false;
                // The same text again (a re-read): keep the view's scroll and
                // expansions, which `set_files` would reset.
                let same = p.diff.state.is_some()
                    && p.diff.shown.as_ref().is_some_and(|s| s.text == parsed.text);
                p.diff.shown = Some(Shown {
                    text: parsed.text,
                    note: parsed.note,
                    truncated: parsed.truncated,
                    digest,
                    model,
                });
                if same {
                    cx.notify();
                    return;
                }
                let files = parsed.files;
                match p.diff.state.clone() {
                    Some(s) => s.update(cx, |s, cx| {
                        s.set_files(files, cx);
                        s.set_mode(mode.diff_mode(), cx);
                    }),
                    None => {
                        let s = cx.new(|cx| {
                            let mut s = DiffState::new(files, cx);
                            s.set_mode(mode.diff_mode(), cx);
                            s
                        });
                        // The lines bar counts the gutter's pick.
                        p.diff._sub = Some(cx.subscribe(&s, |_, _, _: &DiffEvent, cx| cx.notify()));
                        p.diff.state = Some(s);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Picks split or inline (kept in the layout).
    fn set_diff_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.layout.panels.insert(
            MODE_KEY.to_string(),
            serde_json::Value::String(mode.key().into()),
        );
        self.save();
        for p in self.git.projects.values() {
            // The History mode's commit-file diff takes the same mode.
            for s in p.diff.state.iter().chain(p.history.diff_state()) {
                s.update(cx, |s, cx| s.set_mode(mode.diff_mode(), cx));
            }
        }
        cx.notify();
    }
}

/// The pane: a placeholder with nothing picked, else the header (path, side,
/// Split | Inline), the note or the diff, and the truncation warning.
pub(super) fn render_pane(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectGit,
    mode: Mode,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let words = |id: &str, text: &str| {
        tagged(id.to_string(), text.to_string())
            .role(Role::Label)
            .text_color(muted)
            .child(text.to_string())
    };
    let pane = || {
        div()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_1()
    };
    let Some(sel) = &p.diff.sel else {
        return pane()
            .child(words("git-diff-empty", NO_SELECTION))
            .into_any_element();
    };
    // `.diff-view-head`: `--panel` with a hairline under it, the path mono
    // .85rem in `--text-h`.
    let pal = crate::theme::palette(cx);
    let header = div()
        .flex()
        .items_center()
        .gap(px(9.6))
        .px(px(12.))
        .py(px(6.4))
        .bg(pal.panel)
        .border_b_1()
        .border_color(pal.hairline)
        .text_size(px(12.8))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .font_family(theme.mono_font_family.clone())
                .text_size(crate::theme::tokens::TEXT_SM)
                .text_color(pal.text_h)
                .child(sel.path.clone()),
        )
        .child(
            div()
                .flex_none()
                .text_color(muted)
                .child(side_word(sel.section)),
        )
        .child(mode_chips(main, mode, cx));
    let note = if sel.path.ends_with('/') {
        Some(UNTRACKED_FOLDER.to_string())
    } else if let Some(shown) = &p.diff.shown {
        shown.note.clone()
    } else {
        Some(LOADING.to_string())
    };
    let body = match (&note, &p.diff.state) {
        (Some(text), _) => words("git-diff-note", text).into_any_element(),
        (None, Some(state)) => {
            let id = match mode {
                Mode::Split => "git-diff-split",
                Mode::Inline => "git-diff-unified",
            };
            tagged(id.to_string(), format!("{} diff", mode.title()))
                .role(Role::Group)
                .flex_1()
                .min_h(px(0.))
                .relative()
                .child(Diff::new(state).header_visible(false).size_full())
                .child(super::nav::focus_probe(&p.nav, state))
                .into_any_element()
        }
        (None, None) => words("git-diff-note", LOADING).into_any_element(),
    };
    let truncated = p.diff.shown.as_ref().is_some_and(|s| s.truncated).then(|| {
        tagged("git-diff-truncated".to_string(), TRUNCATED_WARNING)
            .role(Role::Label)
            .text_color(theme.warning)
            .child(TRUNCATED_WARNING)
    });
    tagged(
        "git-diff".to_string(),
        format!("Diff of {} ({})", sel.path, side_word(sel.section)),
    )
    .role(Role::Group)
    .flex_1()
    .min_w(px(0.))
    .min_h(px(0.))
    .flex()
    .flex_col()
    // `.git-diff-pane`: a `--surface` card at `--r-md`, no frame.
    .bg(pal.surface)
    .rounded(crate::theme::tokens::RADIUS_MD)
    .child(header)
    .children(truncated)
    .children(hunks::render_controls(main, project, p, cx))
    .child(body)
    .into_any_element()
}

/// Split | Inline (`git-diff-mode-<key>`), kept in the layout.
pub(super) fn mode_chips(main: &WeakEntity<Main>, mode: Mode, cx: &App) -> AnyElement {
    let chips = [Mode::Split, Mode::Inline].map(|m| {
        let on = m == mode;
        let label = if on {
            format!("{} (selected)", m.title())
        } else {
            m.title().to_string()
        };
        let main = main.clone();
        let tag = tagged(format!("git-diff-mode-{}", m.key()), label);
        let el = if on {
            super::filled(crate::theme::button(tag, false, false, cx), cx)
        } else {
            crate::theme::button(tag, false, true, cx)
        };
        el.flex_none()
            .text_size(px(12.8))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                main.update(cx, |m_, cx| m_.set_diff_mode(m, cx)).ok();
            })
            .child(m.title())
    });
    div()
        .flex_none()
        .flex()
        .gap_1()
        .children(chips)
        .into_any_element()
}
