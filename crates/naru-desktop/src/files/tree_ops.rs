//! The Files tree's operations (task 2923): new file, new folder, rename,
//! "Move to…", delete with a confirmation, drag a row onto a folder to move
//! it, and files dropped in from Finder (or picked with Upload) written into
//! a folder. The web's `newFile.ts`, `treeMove.ts` and `fileUpload.ts` rules
//! are ported here as pure functions; the writes are the core functions the
//! web's routes call (`core::files::create_file`, `create_tree_dir`,
//! `rename_path`, `move_path`, `delete_path`, `upload_file`), run off the UI
//! thread. Every path they take is tree-relative: core resolves it inside the
//! project folder, nothing here joins paths onto the root.
//!
//! Ids: the tree's header buttons `files-tree-new-file`,
//! `files-tree-new-folder`, `files-tree-upload`, `files-tree-search`,
//! `files-tree-quick-open`; the row menu `files-tree-menu`
//! with `files-tree-menu-{new-file,new-folder,rename,move,delete}`; the inline
//! inputs `files-tree-new-input`, `files-tree-rename-input`,
//! `files-tree-move-input`; the delete prompt `files-tree-confirm` with
//! `files-tree-confirm-delete` / `files-tree-confirm-cancel`; a refusal
//! `files-tree-error`; an upload's summary `files-tree-upload-note`.
//!
//! Dragging a file out to Finder (task 2967) is `mod.rs`'s tree row
//! (`external_drag_payload`).

use super::{ProjectFiles, ROW_H, Root, panes, tabs, tree::Row};
use crate::Main;
use crate::panels::{tagged, tip};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, Render, Role, SharedString, StatefulInteractiveElement,
    Styled, Subscription, WeakEntity, Window, actions, div, px,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::{ActiveTheme, Sizable as _};
use naru::core::FileTreeEntry;
use naru::core::files::{
    CreateFileError, DeletePathError, MAX_UPLOAD_BYTES, MovePathError, RenamePathError,
    UploadFileError, create_file, create_tree_dir, delete_path, move_path, rename_path,
    upload_file,
};
use std::path::PathBuf;

actions!(naru_files_tree, [RenameEntry, DeleteEntry]);

/// The key context of the tree column, where Escape closes an open row.
pub const CONTEXT: &str = "FilesTree";

const MENU_W: f32 = 180.;
const MENU_ROW_H: f32 = 26.;

/// Escape in the tree; F2 renames and Cmd-Backspace deletes the open file.
pub fn key_bindings() -> Vec<gpui::KeyBinding> {
    vec![
        gpui::KeyBinding::new("escape", Escape, Some(CONTEXT)),
        gpui::KeyBinding::new("f2", RenameEntry, Some(panes::CONTEXT)),
        gpui::KeyBinding::new("cmd-backspace", DeleteEntry, Some(panes::CONTEXT)),
    ]
}

/// `newFilePath`: the tree-relative path a typed name makes under `parent`
/// (`""` is the root), or why it is not one name. The core re-checks.
pub fn new_entry_path(parent: &str, name: &str, folder: bool) -> Result<String, String> {
    let noun = if folder { "folder" } else { "file" };
    let name = name.trim();
    if name.is_empty() {
        return Err(format!("Enter a {noun} name."));
    }
    if name == "." || name == ".." {
        return Err(format!("A {noun} cannot be named . or .."));
    }
    if name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err(format!("Enter a single {noun} name, not a path."));
    }
    Ok(if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    })
}

/// The folder holding `path` (`""` for the root).
pub fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// The last component of `path`.
pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `isInside`: `path` is `root` or lies under it.
pub fn is_inside(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What moving an entry into a folder means (`treeMove.ts`).
#[derive(Clone, Debug, PartialEq)]
pub enum MoveDecision {
    /// Move; the entry's path afterwards.
    Move(String),
    /// Its own folder, or itself: nothing to do and nothing to say.
    Noop,
    Refused(&'static str),
}

/// `moveTarget`: moving `source` into `dest_dir` (`""` is the root).
pub fn move_target(source: &str, dest_dir: &str) -> MoveDecision {
    if source.is_empty() {
        return MoveDecision::Refused("Cannot move the project root.");
    }
    if dest_dir == source {
        return MoveDecision::Noop;
    }
    if is_inside(dest_dir, source) {
        return MoveDecision::Refused("Cannot move a folder into itself.");
    }
    if parent_of(source) == dest_dir {
        return MoveDecision::Noop;
    }
    let name = name_of(source);
    MoveDecision::Move(if dest_dir.is_empty() {
        name.to_string()
    } else {
        format!("{dest_dir}/{name}")
    })
}

/// `normalizeDestDir`: a typed "Move to…" folder as a tree-relative path.
/// Blank and `/` are the root; slashes around it are dropped.
pub fn normalize_dest_dir(typed: &str) -> Result<String, &'static str> {
    if typed.contains('\\') || typed.contains('\0') {
        return Err("Enter a folder path with / separators.");
    }
    let dir = typed.trim().trim_matches('/');
    if dir.is_empty() {
        return Ok(String::new());
    }
    if dir
        .split('/')
        .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err("A folder path cannot contain empty, . or .. parts.");
    }
    Ok(dir.to_string())
}

/// `uploadTargetDir`: a drop on a folder row is that folder, on a file row
/// its folder, anywhere else the root.
pub fn upload_target_dir(row: Option<(&str, bool)>) -> String {
    match row {
        None => String::new(),
        Some((path, true)) => path.to_string(),
        Some((path, false)) => parent_of(path).to_string(),
    }
}

/// The delete prompt's question; a folder's says it goes with its contents.
pub fn delete_prompt(name: &str, is_dir: bool) -> String {
    if is_dir {
        format!("Delete {name} and everything in it?")
    } else {
        format!("Delete {name}?")
    }
}

/// How much of `name` the rename input selects: the part before the
/// extension, so retyping keeps it (`.env` and `Makefile` whole).
pub fn rename_selection(name: &str) -> std::ops::Range<usize> {
    match name.rfind('.') {
        Some(dot) if dot > 0 => 0..dot,
        _ => 0..name.len(),
    }
}

/// `path` re-rooted from `from` onto `to` when it is `from` or under it.
pub fn rekey(path: &str, from: &str, to: &str) -> Option<String> {
    is_inside(path, from).then(|| format!("{to}{}", &path[from.len()..]))
}

/// `FOLDERS_UNSUPPORTED`.
pub const FOLDERS_UNSUPPORTED: &str = "Folders cannot be dropped yet.";

/// `SKIPPED`: an upload onto a taken name (the web asks to replace; here the
/// file is left as it is).
pub const SKIPPED: &str = "already exists and was not replaced.";

/// `uploadSizeProblem`'s words.
pub const TOO_LARGE: &str = "larger than the 25 MB upload limit.";

/// How one file of a drop ended: `None` uploaded, else why not.
pub type UploadResult = (String, Option<String>);

/// `summarizeUploads`: the ok line and one problem line per file that did not
/// go (plus one for dropped folders).
pub fn summarize_uploads(
    results: &[UploadResult],
    folders: usize,
) -> (Option<String>, Vec<String>) {
    let uploaded = results.iter().filter(|(_, e)| e.is_none()).count();
    let mut problems: Vec<String> = results
        .iter()
        .filter_map(|(name, e)| e.as_ref().map(|e| format!("{name}: {e}")))
        .collect();
    if folders > 0 {
        problems.push(FOLDERS_UNSUPPORTED.to_string());
    }
    let ok = match uploaded {
        0 => None,
        1 => Some("Uploaded 1 file.".to_string()),
        n => Some(format!("Uploaded {n} files.")),
    };
    (ok, problems)
}

/// The inline row the tree has open (the web's `TreeAction`): one at a time.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Naming a new file (or folder) in `parent` (`""` is the root).
    Create {
        parent: String,
        folder: bool,
    },
    Rename {
        path: String,
        is_dir: bool,
    },
    Move {
        path: String,
        is_dir: bool,
    },
    Delete {
        path: String,
        is_dir: bool,
    },
}

/// One drawn line of the tree: a row, or one of the inline rows an action
/// puts under it.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Row(Row),
    /// The naming row of a create.
    Create {
        depth: usize,
    },
    /// The "Move to…" input.
    MoveTo {
        depth: usize,
    },
    /// The delete prompt.
    Confirm {
        depth: usize,
        prompt: String,
    },
    /// A refusal under the open row (or above the tree with none open).
    Error {
        depth: usize,
        text: String,
    },
}

/// `rows` with `action`'s inline rows put in: a create's naming row first
/// under its folder (the root's at the top), a move's input or a delete's
/// prompt under its entry, and `error` under whichever is open. An error
/// with nothing open goes on top.
pub fn lines(rows: Vec<Row>, action: Option<&Action>, error: Option<&str>) -> Vec<Line> {
    let err = |depth| {
        error.map(|text| Line::Error {
            depth,
            text: text.to_string(),
        })
    };
    let mut out = Vec::with_capacity(rows.len() + 2);
    match action {
        None => out.extend(err(0)),
        Some(Action::Create { parent, .. }) if parent.is_empty() => {
            out.push(Line::Create { depth: 0 });
            out.extend(err(0));
        }
        _ => {}
    }
    for row in rows {
        let entry = match &row {
            Row::Entry { path, depth, .. } => Some((path.clone(), *depth)),
            Row::Note { .. } => None,
        };
        out.push(Line::Row(row));
        let (Some((path, depth)), Some(action)) = (entry, action) else {
            continue;
        };
        match action {
            Action::Create { parent, .. } if *parent == path => {
                out.push(Line::Create { depth: depth + 1 });
                out.extend(err(depth + 1));
            }
            Action::Move { path: p, .. } if *p == path => {
                out.push(Line::MoveTo { depth });
                out.extend(err(depth));
            }
            Action::Delete { path: p, is_dir } if *p == path => {
                out.push(Line::Confirm {
                    depth,
                    prompt: delete_prompt(name_of(p), *is_dir),
                });
                out.extend(err(depth));
            }
            Action::Rename { path: p, .. } if *p == path => out.extend(err(depth)),
            _ => {}
        }
    }
    out
}

/// What the core says about a refused write, worded as the web's API does.
pub fn create_error(e: CreateFileError, path: &str) -> String {
    match e {
        CreateFileError::NotFound => format!("file not found: {path}"),
        CreateFileError::Validation(m) => m.to_string(),
        CreateFileError::Conflict => format!("already exists: {path}"),
    }
}

pub fn rename_error(e: RenamePathError, path: &str, name: &str) -> String {
    match e {
        RenamePathError::NotFound => format!("file not found: {path}"),
        RenamePathError::Validation(m) => m.to_string(),
        RenamePathError::Conflict => format!("already exists: {name}"),
    }
}

pub fn move_error(e: MovePathError, path: &str) -> String {
    match e {
        MovePathError::NotFound => format!("file not found: {path}"),
        MovePathError::Validation(m) => m.to_string(),
        MovePathError::CrossDevice => "cannot move to a folder on a different filesystem".into(),
        MovePathError::Conflict => format!("already exists: {}", name_of(path)),
    }
}

pub fn delete_error(e: DeletePathError, path: &str) -> String {
    match e {
        DeletePathError::NotFound => format!("file not found: {path}"),
        DeletePathError::Validation(m) => m.to_string(),
    }
}

/// The refusal for renaming or moving an entry with unsaved edits under it.
pub const UNSAVED: &str = "Save or discard the unsaved changes first.";

/// What the tree's operations hold for one project.
#[derive(Default)]
pub(super) struct TreeOps {
    pub(super) action: Option<Action>,
    /// The open row's text field and its subscription.
    input: Option<(gpui::Entity<InputState>, Subscription)>,
    pub(super) error: Option<String>,
    /// An upload's ok line, until the next operation.
    pub(super) note: Option<String>,
    busy: bool,
    /// The row menu, while open.
    menu: Option<TreeMenu>,
}

/// The row menu: the entry it was raised on (`None`: the tree's empty area,
/// the root) and where it sits in the Files screen.
#[derive(Clone)]
struct TreeMenu {
    entry: Option<(String, bool)>,
    x: f32,
    y: f32,
}

/// A tree row being dragged.
#[derive(Clone)]
pub(super) struct DraggedEntry {
    pub(super) path: String,
}

/// What follows the pointer while a row is dragged.
pub(super) struct EntryGhost(pub(super) SharedString);

impl Render for EntryGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .child(self.0.clone())
    }
}

/// One write, as sent off the UI thread.
enum Op {
    CreateFile(String),
    CreateDir(String),
    Rename { path: String, name: String },
    Move { path: String, dest: String },
    Delete(String),
}

/// What a write did: the entry it touched and where it is now.
struct Done {
    from: String,
    to: String,
}

fn run(root: &str, op: Op) -> Result<Done, String> {
    match op {
        Op::CreateFile(rel) => create_file(root, &rel)
            .map(|()| Done {
                from: rel.clone(),
                to: rel.clone(),
            })
            .map_err(|e| create_error(e, &rel)),
        Op::CreateDir(rel) => create_tree_dir(root, &rel)
            .map(|e| Done {
                from: e.path.clone(),
                to: e.path,
            })
            .map_err(|e| create_error(e, &rel)),
        Op::Rename { path, name } => rename_path(root, &path, &name)
            .map(|e| Done {
                from: path.clone(),
                to: e.path,
            })
            .map_err(|e| rename_error(e, &path, &name)),
        Op::Move { path, dest } => move_path(root, &path, &dest)
            .map(|e: FileTreeEntry| Done {
                from: path.clone(),
                to: e.path,
            })
            .map_err(|e| move_error(e, &path)),
        Op::Delete(path) => delete_path(root, &path)
            .map(|e| Done {
                from: e.path.clone(),
                to: e.path,
            })
            .map_err(|e| delete_error(e, &path)),
    }
}

/// Uploads `paths` into `dir` one at a time; a folder is refused, a taken
/// name skipped.
fn upload_all(
    root: &str,
    dir: &str,
    paths: Vec<PathBuf>,
) -> (Vec<UploadResult>, usize, Vec<String>) {
    let (mut results, mut folders, mut uploaded) = (Vec::new(), 0, Vec::new());
    for path in paths {
        if path.is_dir() {
            folders += 1;
            continue;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let too_big = std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_UPLOAD_BYTES as u64);
        let outcome = if too_big {
            Some(TOO_LARGE.to_string())
        } else {
            match std::fs::read(&path) {
                Err(_) => Some("could not be read.".to_string()),
                Ok(bytes) => match upload_file(root, dir, &name, &bytes, false) {
                    Ok(entry) => {
                        uploaded.push(entry.path);
                        None
                    }
                    Err(UploadFileError::Conflict) => Some(SKIPPED.to_string()),
                    Err(UploadFileError::Validation(m)) => Some(m.to_string()),
                    Err(UploadFileError::NotFound) => Some("could not be uploaded.".to_string()),
                },
            }
        };
        results.push((name, outcome));
    }
    (results, folders, uploaded)
}

impl super::Files {
    /// The tree's refusal or problem line for `project`, while one shows.
    pub fn tree_error(&self, project: i64) -> Option<&str> {
        self.projects.get(&project)?.ops.error.as_deref()
    }
}

impl ProjectFiles {
    /// Whether an open file at or under `path` has unsaved edits.
    fn dirty_under(&self, path: &str) -> bool {
        self.docs
            .keys()
            .any(|k| is_inside(k, path) && self.is_dirty(k))
    }
}

impl Main {
    fn tree_ops(&mut self, project: i64) -> Option<&mut TreeOps> {
        Some(&mut self.files.projects.get_mut(&project)?.ops)
    }

    /// Opens the row menu at window point `at`; `entry` is the row's path and
    /// whether it is a folder, `None` for the tree's empty area.
    pub(super) fn open_tree_menu(
        &mut self,
        project: i64,
        entry: Option<(String, bool)>,
        at: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let area = self.files.area.get();
        let rows = match &entry {
            Some((_, true)) => 5.,
            Some((_, false)) => 3.,
            None => 2.,
        };
        let (x, y) = tabs::clamp_menu(
            f64::from(at.0 - f32::from(area.origin.x)),
            f64::from(at.1 - f32::from(area.origin.y)),
            f64::from(MENU_W),
            f64::from(MENU_ROW_H * rows),
            f64::from(f32::from(area.size.width)),
            f64::from(f32::from(area.size.height)),
        );
        if let Some(p) = self.files.projects.get_mut(&project) {
            p.menu = None;
            p.ops.menu = Some(TreeMenu {
                entry,
                x: x as f32,
                y: y as f32,
            });
            cx.notify();
        }
    }

    fn close_tree_menu(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(ops) = self.tree_ops(project)
            && ops.menu.take().is_some()
        {
            cx.notify();
        }
    }

    /// Opens `action`'s inline row, closing whatever was open; a create
    /// expands its folder first so the row has somewhere to go.
    pub(super) fn start_tree_action(
        &mut self,
        project: i64,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if !matches!(p.root, Root::Live(_)) {
            return;
        }
        p.ops.menu = None;
        p.ops.error = None;
        p.ops.note = None;
        p.ops.input = None;
        p.ops.action = Some(action.clone());
        if let Action::Create { parent, .. } = &action
            && !parent.is_empty()
            && !p.expanded.contains(parent)
        {
            self.toggle_dir(project, parent.clone(), window, cx);
        }
        let (value, placeholder) = match &action {
            Action::Create { folder: true, .. } => (String::new(), "new-folder"),
            Action::Create { .. } => (String::new(), "new-file.ts"),
            Action::Rename { path, .. } => (name_of(path).to_string(), ""),
            Action::Move { path, .. } => {
                (parent_of(path).to_string(), "folder (blank = project root)")
            }
            Action::Delete { .. } => {
                // The prompt takes Escape from the tree's focus.
                if let Some(f) = &self.files.tree_focus {
                    window.focus(f, cx);
                }
                cx.notify();
                return;
            }
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value.clone())
        });
        let selected = match &action {
            Action::Rename { .. } => rename_selection(&value),
            _ => 0..value.len(),
        };
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.set_selected_range(selected, cx);
        });
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::PressEnter { .. } => this.submit_tree_action(project, window, cx),
                InputEvent::Blur => this.cancel_tree_action(project, cx),
                _ => {}
            },
        );
        if let Some(ops) = self.tree_ops(project) {
            ops.input = Some((input, sub));
        }
        cx.notify();
    }

    /// Closes the open row and its message.
    pub(super) fn cancel_tree_action(&mut self, project: i64, cx: &mut Context<Self>) {
        if let Some(ops) = self.tree_ops(project) {
            if ops.busy {
                return;
            }
            let action = ops.action.take().is_some();
            let error = ops.error.take().is_some();
            ops.input = None;
            if action || error {
                cx.notify();
            }
        }
    }

    /// Escape in the tree: closes the open row and hands the keys back to
    /// the tree.
    pub(super) fn escape_tree(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tree_menu(project, cx);
        self.cancel_tree_action(project, cx);
        if let Some(f) = &self.files.tree_focus {
            window.focus(f, cx);
        }
    }

    /// F2 / Cmd-Backspace: rename or delete the open file.
    pub(super) fn key_tree_action(
        &mut self,
        project: i64,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.files.selected(project).map(String::from) else {
            return;
        };
        // The row has to be drawn for its input or prompt to show: open the
        // folders above it.
        let mut at = String::new();
        for part in path
            .split('/')
            .collect::<Vec<_>>()
            .split_last()
            .map_or(&[][..], |(_, a)| a)
        {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            if !self.files.is_expanded(project, &at) {
                self.toggle_dir(project, at.clone(), window, cx);
            }
        }
        let action = if delete {
            Action::Delete {
                path,
                is_dir: false,
            }
        } else {
            Action::Rename {
                path,
                is_dir: false,
            }
        };
        self.start_tree_action(project, action, window, cx);
    }

    /// Enter on the open row's input.
    fn submit_tree_action(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if p.ops.busy {
            return;
        }
        let (Some(action), Some((input, _))) = (p.ops.action.clone(), &p.ops.input) else {
            return;
        };
        let typed = input.read(cx).value().to_string();
        let refuse = |p: &mut ProjectFiles, text: String, cx: &mut Context<Self>| {
            p.ops.error = Some(text);
            cx.notify();
        };
        let op = match action {
            Action::Create { parent, folder } => match new_entry_path(&parent, &typed, folder) {
                Err(e) => return refuse(p, e, cx),
                Ok(rel) if folder => Op::CreateDir(rel),
                Ok(rel) => Op::CreateFile(rel),
            },
            Action::Rename { path, .. } => match new_entry_path(parent_of(&path), &typed, false) {
                Err(e) => return refuse(p, e, cx),
                Ok(rel) if rel == path => return self.cancel_tree_action(project, cx),
                Ok(_) if p.dirty_under(&path) => return refuse(p, UNSAVED.into(), cx),
                Ok(_) => Op::Rename {
                    path,
                    name: typed.trim().to_string(),
                },
            },
            Action::Move { path, .. } => match normalize_dest_dir(&typed) {
                Err(e) => return refuse(p, e.into(), cx),
                Ok(dest) => return self.move_entry(project, path, dest, true, window, cx),
            },
            Action::Delete { .. } => return,
        };
        self.run_tree_op(project, op, window, cx);
    }

    /// "delete" on the prompt.
    pub(super) fn confirm_tree_delete(
        &mut self,
        project: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get(&project) else {
            return;
        };
        if let Some(Action::Delete { path, .. }) = p.ops.action.clone()
            && !p.ops.busy
        {
            self.run_tree_op(project, Op::Delete(path), window, cx);
        }
    }

    /// Moves `path` into `dest` (a drop, or the "Move to…" input when
    /// `from_row`): its own folder is a quiet no-op, a folder into itself a
    /// refusal, both without a write.
    pub(super) fn move_entry(
        &mut self,
        project: i64,
        path: String,
        dest: String,
        from_row: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        if p.ops.busy {
            return;
        }
        if !from_row {
            p.ops.action = None;
            p.ops.input = None;
            p.ops.error = None;
        }
        match move_target(&path, &dest) {
            MoveDecision::Noop => {
                p.ops.action = None;
                p.ops.input = None;
                p.ops.error = None;
                cx.notify();
            }
            MoveDecision::Refused(why) => {
                p.ops.error = Some(why.to_string());
                cx.notify();
            }
            MoveDecision::Move(_) if p.dirty_under(&path) => {
                p.ops.error = Some(UNSAVED.to_string());
                cx.notify();
            }
            MoveDecision::Move(_) => self.run_tree_op(project, Op::Move { path, dest }, window, cx),
        }
    }

    /// Runs `op` against the project's folder off the UI thread, then
    /// follows it in the tree and the tabs.
    fn run_tree_op(&mut self, project: i64, op: Op, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        p.ops.busy = true;
        p.ops.note = None;
        let kind = match &op {
            Op::CreateFile(_) => Kind::File,
            Op::CreateDir(_) => Kind::Dir,
            Op::Rename { .. } | Op::Move { .. } => Kind::Moved,
            Op::Delete(_) => Kind::Deleted,
        };
        let dest = match &op {
            Op::Move { dest, .. } => Some(dest.clone()),
            _ => None,
        };
        let task = cx.background_executor().spawn({
            let root = root.clone();
            async move { run(&root, op) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, |this, window, cx| {
                let Some(p) = this.files.projects.get_mut(&project) else {
                    return;
                };
                p.ops.busy = false;
                if p.root != Root::Live(root) {
                    // The folder moved on: what was open belongs to the old one.
                    p.ops = TreeOps::default();
                    cx.notify();
                    return;
                }
                match done {
                    Err(e) => {
                        p.ops.error = Some(e);
                        cx.notify();
                    }
                    Ok(done) => {
                        p.ops.action = None;
                        p.ops.input = None;
                        p.ops.error = None;
                        this.follow_op(project, kind, done, dest, window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The tree and the tabs after a write: the levels it touched read again,
    /// a renamed or moved folder's open subfolders re-keyed, tabs re-pointed
    /// or closed, a new file opened.
    fn follow_op(
        &mut self,
        project: i64,
        kind: Kind,
        done: Done,
        dest: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let (from, to) = (done.from.as_str(), done.to.as_str());
        let next = match kind {
            Kind::File => Some(tabs::open_file(&p.tabs, to)),
            Kind::Dir => None,
            Kind::Moved => {
                p.expanded = std::mem::take(&mut p.expanded)
                    .into_iter()
                    .map(|k| rekey(&k, from, to).unwrap_or(k))
                    .collect();
                p.levels.retain(|k, _| !is_inside(k, from));
                if let Some(dest) = dest.filter(|d| !d.is_empty()) {
                    // Every folder down to where it landed, so it shows.
                    let mut at = String::new();
                    for part in dest.split('/') {
                        if !at.is_empty() {
                            at.push('/');
                        }
                        at.push_str(part);
                        p.expanded.insert(at.clone());
                    }
                }
                Some(tabs::rename_subtree(&p.tabs, from, to))
            }
            Kind::Deleted => {
                p.expanded.retain(|k| !is_inside(k, from));
                p.levels.retain(|k, _| !is_inside(k, from));
                Some(tabs::close_subtree(&p.tabs, from))
            }
        };
        if let Some(next) = next {
            self.set_tabs(project, next, window, cx);
        }
        self.load_files(window, cx);
        cx.notify();
    }

    /// The Upload button: a file picker, then the same upload a drop starts,
    /// into the root.
    fn pick_uploads(&mut self, project: i64, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update_in(cx, |this, window, cx| {
                    this.upload_paths(project, String::new(), paths, window, cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// Files dropped from Finder (or picked) written into `dir` through
    /// `core::files::upload_file`; the folder is then shown, and a single
    /// file opened.
    pub(super) fn upload_paths(
        &mut self,
        project: i64,
        dir: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.files.projects.get_mut(&project) else {
            return;
        };
        let Root::Live(root) = p.root.clone() else {
            return;
        };
        if p.ops.busy || paths.is_empty() {
            return;
        }
        p.ops.busy = true;
        p.ops.action = None;
        p.ops.input = None;
        p.ops.menu = None;
        p.ops.error = None;
        p.ops.note = Some(format!(
            "Uploading {} file{}…",
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        ));
        let task = cx.background_executor().spawn({
            let (root, dir) = (root.clone(), dir.clone());
            async move { upload_all(&root, &dir, paths) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (results, folders, uploaded) = task.await;
            this.update_in(cx, |this, window, cx| {
                let Some(p) = this.files.projects.get_mut(&project) else {
                    return;
                };
                p.ops.busy = false;
                if p.root != Root::Live(root) {
                    // The folder moved on: what was open belongs to the old one.
                    p.ops = TreeOps::default();
                    cx.notify();
                    return;
                }
                let (ok, problems) = summarize_uploads(&results, folders);
                p.ops.note = ok;
                p.ops.error = (!problems.is_empty()).then(|| problems.join("\n"));
                if !dir.is_empty() {
                    p.expanded.insert(dir.clone());
                }
                if let [one] = uploaded.as_slice() {
                    let next = tabs::open_file(&p.tabs, one);
                    this.set_tabs(project, next, window, cx);
                }
                this.load_files(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Kind {
    File,
    Dir,
    Moved,
    Deleted,
}

/// What the tree list's rows need of the open action, cloned out of the
/// state (the list builds its rows after the render that read it).
#[derive(Clone)]
pub(super) struct Inline {
    input: Option<gpui::Entity<InputState>>,
    folder: bool,
    renaming: Option<String>,
}

pub(super) fn inline(p: &ProjectFiles) -> Inline {
    Inline {
        input: p.ops.input.as_ref().map(|(i, _)| i.clone()),
        folder: matches!(p.ops.action, Some(Action::Create { folder: true, .. })),
        renaming: match &p.ops.action {
            Some(Action::Rename { path, .. }) => Some(path.clone()),
            _ => None,
        },
    }
}

/// The rename input standing in for row `path`'s name, while it is open.
pub(super) fn rename_input(inline: &Inline, path: &str) -> Option<AnyElement> {
    let input = inline.input.as_ref()?;
    (inline.renaming.as_deref() == Some(path)).then(|| {
        tagged(
            "files-tree-rename-input".to_string(),
            format!("Rename {path}"),
        )
        .flex_1()
        .min_w(px(0.))
        .child(Input::new(input).small().aria_label("Rename"))
        .into_any_element()
    })
}

/// An inline line (not a tree row) of the tree.
pub(super) fn line(
    main: &WeakEntity<Main>,
    project: i64,
    inline: &Inline,
    line: &Line,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let indent = |depth: usize| px(8. + 14. * depth as f32);
    let row = |id: &str, label: String, depth: usize| {
        tagged(id.to_string(), label)
            .h(px(ROW_H))
            .w_full()
            .overflow_hidden()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .pl(indent(depth))
            .pr_1()
    };
    let field = |id: &str, label: &str, depth: usize| {
        let el = row(id, label.to_string(), depth);
        match &inline.input {
            Some(input) => el.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(input).small().aria_label(label.to_string())),
            ),
            None => el,
        }
        .into_any_element()
    };
    match line {
        Line::Row(_) => div().into_any_element(),
        Line::Create { depth } => {
            let label = if inline.folder {
                "New folder name"
            } else {
                "New file name"
            };
            field("files-tree-new-input", label, *depth)
        }
        Line::MoveTo { depth } => field("files-tree-move-input", "Move to folder", *depth),
        Line::Error { depth, text } => row("files-tree-error", text.clone(), *depth)
            .role(Role::Label)
            .text_color(theme.danger)
            .truncate()
            .child(text.clone())
            .into_any_element(),
        Line::Confirm { depth, prompt } => {
            let (del, cancel) = (main.clone(), main.clone());
            let button = |id: &str, text: &str| {
                tagged(id.to_string(), text.to_string())
                    .flex_none()
                    .px_2()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_active))
                    .child(text.to_string())
            };
            row("files-tree-confirm", prompt.clone(), *depth)
                .role(Role::Group)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .truncate()
                        .child(prompt.clone()),
                )
                .child(
                    button("files-tree-confirm-delete", "delete")
                        .text_color(theme.danger)
                        .on_click(move |_, window, cx| {
                            del.update(cx, |m, cx| m.confirm_tree_delete(project, window, cx))
                                .ok();
                        }),
                )
                .child(
                    button("files-tree-confirm-cancel", "cancel").on_click(move |_, _, cx| {
                        cancel
                            .update(cx, |m, cx| m.cancel_tree_action(project, cx))
                            .ok();
                    }),
                )
                .into_any_element()
        }
    }
}

/// The tree's header: New file, New folder and Upload into the root, Search
/// in project files and Go to file, and an upload's summary line.
pub(super) fn header(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectFiles,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let hot = theme.list_active;
    let button = |id: &str, glyph: &str, label: &str| {
        tagged(id.to_string(), label.to_string())
            .flex_none()
            .px_1()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(move |s| s.bg(hot))
            .child(glyph.to_string())
    };
    let (file, folder, upload) = (main.clone(), main.clone(), main.clone());
    let (search, quick) = (main.clone(), main.clone());
    let searching = p.search.as_ref().is_some_and(|s| s.open);
    div()
        .flex()
        .flex_col()
        .flex_none()
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_1()
                .h(px(ROW_H))
                .px_1()
                .child(button("files-tree-new-file", "+", "New file").on_click(
                    move |_, window, cx| {
                        let a = Action::Create {
                            parent: String::new(),
                            folder: false,
                        };
                        file.update(cx, |m, cx| m.start_tree_action(project, a, window, cx))
                            .ok();
                    },
                ))
                .child(button("files-tree-new-folder", "⊞", "New folder").on_click(
                    move |_, window, cx| {
                        let a = Action::Create {
                            parent: String::new(),
                            folder: true,
                        };
                        folder
                            .update(cx, |m, cx| m.start_tree_action(project, a, window, cx))
                            .ok();
                    },
                ))
                .child(button("files-tree-upload", "↑", "Upload files").on_click(
                    move |_, window, cx| {
                        upload
                            .update(cx, |m, cx| m.pick_uploads(project, window, cx))
                            .ok();
                    },
                ))
                // The web's mouse routes to Cmd-Shift-F (a toggle) and Cmd-P.
                .child(
                    tip(
                        button("files-tree-search", "⌕", "Search in project files"),
                        "Search in project files (Cmd/Ctrl+Shift+F)",
                    )
                    .when(searching, |d| d.bg(hot))
                    .on_click(move |_, window, cx| {
                        search
                            .update(cx, |m, cx| {
                                if searching {
                                    m.close_search(project, window, cx)
                                } else {
                                    m.open_search(project, window, cx)
                                }
                            })
                            .ok();
                    }),
                )
                .child(
                    tip(
                        button("files-tree-quick-open", "⇢", "Go to file"),
                        "Go to file (Cmd/Ctrl+P)",
                    )
                    .on_click(move |_, window, cx| {
                        quick
                            .update(cx, |m, cx| m.open_quick_open(project, window, cx))
                            .ok();
                    }),
                ),
        )
        .when_some(p.ops.note.clone(), |d, note| {
            d.child(
                tagged("files-tree-upload-note".to_string(), note.clone())
                    .role(Role::Label)
                    .px_2()
                    .text_color(theme.muted_foreground)
                    .child(note),
            )
        })
        .into_any_element()
}

/// The row menu over the Files screen while it is open.
pub(super) fn menu(
    main: &WeakEntity<Main>,
    project: i64,
    p: &ProjectFiles,
    cx: &App,
) -> Option<AnyElement> {
    let m = p.ops.menu.as_ref()?;
    let theme = cx.theme();
    let hot = theme.list_active;
    let create = |parent: &str, folder| Action::Create {
        parent: parent.to_string(),
        folder,
    };
    let items: Vec<(&str, &str, Action)> = match &m.entry {
        None => vec![
            ("files-tree-menu-new-file", "New file", create("", false)),
            ("files-tree-menu-new-folder", "New folder", create("", true)),
        ],
        Some((path, is_dir)) => {
            let (path, is_dir) = (path.clone(), *is_dir);
            let mut items = Vec::new();
            if is_dir {
                items.push(("files-tree-menu-new-file", "New file", create(&path, false)));
                items.push((
                    "files-tree-menu-new-folder",
                    "New folder",
                    create(&path, true),
                ));
            }
            items.push((
                "files-tree-menu-rename",
                "Rename",
                Action::Rename {
                    path: path.clone(),
                    is_dir,
                },
            ));
            items.push((
                "files-tree-menu-move",
                "Move to…",
                Action::Move {
                    path: path.clone(),
                    is_dir,
                },
            ));
            items.push((
                "files-tree-menu-delete",
                "Delete",
                Action::Delete { path, is_dir },
            ));
            items
        }
    };
    let rows: Vec<AnyElement> = items
        .into_iter()
        .map(|(id, text, action)| {
            let main = main.clone();
            tagged(id.to_string(), text.to_string())
                .h(px(MENU_ROW_H))
                .flex_none()
                .flex()
                .items_center()
                .px_2()
                .cursor_pointer()
                .hover(move |s| s.bg(hot))
                .when(id == "files-tree-menu-delete", |d| {
                    d.text_color(theme.danger)
                })
                .child(text.to_string())
                .on_click(move |_, window, cx| {
                    let action = action.clone();
                    main.update(cx, |m, cx| m.start_tree_action(project, action, window, cx))
                        .ok();
                })
                .into_any_element()
        })
        .collect();
    let (down_l, down_r) = (main.clone(), main.clone());
    Some(
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .child(
                tagged("files-tree-menu-backdrop".to_string(), "Close the menu")
                    .absolute()
                    .size_full()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        down_l
                            .update(cx, |m, cx| m.close_tree_menu(project, cx))
                            .ok();
                    })
                    .on_mouse_down(MouseButton::Right, move |_, _, cx| {
                        down_r
                            .update(cx, |m, cx| m.close_tree_menu(project, cx))
                            .ok();
                    }),
            )
            .child(
                tagged("files-tree-menu".to_string(), "File tree menu")
                    .role(Role::Group)
                    .absolute()
                    .left(px(m.x))
                    .top(px(m.y))
                    .w(px(MENU_W))
                    .flex()
                    .flex_col()
                    .py_1()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_md()
                    .occlude()
                    .children(rows),
            )
            .into_any_element(),
    )
}
