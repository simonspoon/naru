//! The project board and its task panel (task 2894): the `projects/<id>`
//! screen. Four columns of the project's tasks and, beside them, the selected
//! task to edit.
//!
//! Reads are `Store::list_tasks` (the call `naru task list --project` makes);
//! every edit is `receipt::update_task` (the chokepoint the CLI and the API
//! both call), plus the dream pass a close triggers, as `src/cli.rs` does. The
//! data thread does not report the app's own commits, so a write reloads the
//! board itself; another process's commit arrives as a `Changes` and reloads
//! it too.
//!
//! `projects/<id>/create-task` (task 2913) is the board with the create-task
//! form in the panel's place (`CreateTaskPanel.tsx`): `receipt::create_task`,
//! the call `naru task create` and `POST /api/tasks` make. Closing or creating
//! returns to `projects/<id>`, as on the web.

#[path = "board_attach.rs"]
pub mod attach;

use crate::panels::tagged;
use crate::theme::{self, tokens};
use crate::{Main, route};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, BoxShadow, ClipboardItem, Context, Div, Entity, FocusHandle,
    Hsla, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Role, Stateful,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px, relative,
};
use gpui_component::input::{
    Escape, Input, InputEvent, InputState, Paste, Textarea, TextareaState,
};
use naru::core::{Priority, Project, Status, Task, TaskPatch};

/// The columns, left to right. `cancelled` has none, as on the web board.
pub const COLUMNS: [Status; 4] = [
    Status::Backlog,
    Status::Todo,
    Status::InProgress,
    Status::Done,
];

/// Every status the panel offers a button for.
const STATUSES: [Status; 5] = [
    Status::Backlog,
    Status::Todo,
    Status::InProgress,
    Status::Done,
    Status::Cancelled,
];

const PRIORITIES: [Priority; 3] = [Priority::Low, Priority::Medium, Priority::High];

/// How many `done` cards the board draws (`DONE_INITIAL` in
/// `frontend/src/boardView.ts`); the header still counts them all.
pub const DONE_SHOWN: usize = 20;

/// One board column: the cards drawn and how many tasks the status has.
#[derive(Debug, PartialEq)]
pub struct Column<'a> {
    pub status: Status,
    pub cards: Vec<&'a Task>,
    pub total: usize,
}

/// `tasks` (in the store's order: sort_order, id) split into the four
/// columns. `done` is newest-updated first and capped at [`DONE_SHOWN`];
/// cancelled tasks are in no column.
pub fn columns(tasks: &[Task]) -> Vec<Column<'_>> {
    COLUMNS
        .iter()
        .map(|&status| {
            let mut cards: Vec<&Task> = tasks.iter().filter(|t| t.status == status).collect();
            let total = cards.len();
            if status == Status::Done {
                // `updated_at` is SQLite `datetime` text, so it sorts as text;
                // the sort is stable, so ties keep the store's order.
                cards.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                cards.truncate(DONE_SHOWN);
            }
            Column {
                status,
                cards,
                total,
            }
        })
        .collect()
}

/// The projects whose tasks `id`'s board shows (`boardProjectIds` in
/// `frontend/src/projectTree.ts`, naru task 1916): `id` itself, then every
/// descendant with no archived project between it and `id` (itself included).
/// `projects` is every project, archived or not.
pub fn board_project_ids(projects: &[Project], id: i64) -> Vec<i64> {
    let parent = |p: i64| projects.iter().find(|x| x.id == p);
    let mut out = vec![id];
    let mut stack = vec![id];
    let mut seen = std::collections::HashSet::from([id]);
    let mut descendants = Vec::new();
    while let Some(at) = stack.pop() {
        for child in projects.iter().filter(|p| p.parent_id == Some(at)) {
            if seen.insert(child.id) {
                descendants.push(child.id);
                stack.push(child.id);
            }
        }
    }
    for d in descendants {
        // Walk up from `d` to `id`; any archived project on the way hides it.
        let mut cur = Some(d);
        let mut walked = std::collections::HashSet::new();
        let mut hidden = false;
        while let Some(c) = cur.filter(|&c| c != id && walked.insert(c)) {
            match parent(c) {
                Some(p) if !p.archived => cur = p.parent_id,
                _ => {
                    hidden = true;
                    break;
                }
            }
        }
        if !hidden {
            out.push(d);
        }
    }
    out
}

/// The tasks the board draws: no subtasks when `hide_subtasks`, none of a
/// child project's when `hide_children` (`hideSubtasks` /
/// `hideChildProjectTasks` in `frontend/src/boardView.ts`).
pub fn shown_tasks(
    tasks: &[Task],
    project: i64,
    hide_subtasks: bool,
    hide_children: bool,
) -> Vec<Task> {
    tasks
        .iter()
        .filter(|t| !hide_subtasks || t.parent_id.is_none())
        .filter(|t| !hide_children || t.project_id == project)
        .cloned()
        .collect()
}

/// The board toggles' keys in `layout.panels`: global and machine-local, as
/// the web's `localStorage` flags are.
pub const HIDE_SUBTASKS_KEY: &str = "board-hide-subtasks";
pub const HIDE_CHILD_PROJECTS_KEY: &str = "board-hide-child-projects";

/// "a, b , c" to `["a", "b", "c"]`; `""` to `[]` (`parseTags` in
/// `frontend/src/tags.ts`).
pub fn parse_tags(input: &str) -> Vec<String> {
    input
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// A failed write as the panel shows it: the error code, then the message.
pub(crate) fn describe(e: &crate::data::Error) -> String {
    use crate::data::Error::Store;
    use naru::core::Error as E;
    let code = match e {
        Store(E::NotFound(_)) => "not_found",
        Store(E::Validation(_)) => "validation",
        Store(E::Cycle(_)) => "cycle",
        Store(E::Conflict(_)) => "conflict",
        Store(E::Unavailable(_)) => "unavailable",
        _ => return e.to_string(),
    };
    format!("{code}: {e}")
}

/// The panel's two text fields and what they were last seeded with, so a
/// reload can tell an outside edit from the person's own typing.
struct Editor {
    id: i64,
    description: Entity<TextareaState>,
    tags: Entity<InputState>,
    seed_description: String,
    seed_tags: String,
}

/// The create-task form's fields (`CreateTaskPanel.tsx`).
struct CreateForm {
    /// Which opening of the form this is, so a create that answers after the
    /// form was closed (and maybe reopened) leaves the new one alone.
    seq: u64,
    project: i64,
    description: Entity<TextareaState>,
    tags: Entity<InputState>,
    priority: Priority,
    /// Files staged to upload once the task exists.
    staged: Vec<attach::Staged>,
    /// The task's id once it was created: a later submit only retries the
    /// staged files that are left, never creating a duplicate.
    created: Option<i64>,
    /// A create is on its way: the buttons do nothing.
    submitting: bool,
    /// Redraws the form as the description changes (the buttons dim on a
    /// blank one).
    _typed: Subscription,
}

/// Whether the form can create: a description that is not blank (the web's
/// `required` field and its disabled "create + send" button).
pub fn can_create(description: &str) -> bool {
    !description.trim().is_empty()
}

/// What `Main` holds for the open project screen.
pub struct Board {
    /// The project the state below belongs to.
    project: Option<i64>,
    /// `None` until the first load answers.
    tasks: Option<Result<Vec<Task>, String>>,
    selected: Option<Editor>,
    /// The last write's error, shown in the panel.
    error: Option<String>,
    /// Focus for the panel, so escape reaches it right after opening.
    focus: FocusHandle,
    /// A task to open the panel on once the tasks load (the Agent watcher's
    /// click, task 2906).
    pending: Option<i64>,
    /// The create-task form, while the route is `projects/<id>/create-task`.
    create: Option<CreateForm>,
    /// The last form's `seq`.
    create_seq: u64,
    /// The open project's app version (`core::version`, the web header's
    /// badge), for whichever of its tabs is open: `(project, version)`.
    version: Option<(i64, Option<String>)>,
}

impl Board {
    pub fn new(cx: &mut Context<Main>) -> Self {
        Board {
            project: None,
            tasks: None,
            selected: None,
            error: None,
            focus: cx.focus_handle(),
            pending: None,
            create: None,
            create_seq: 0,
            version: None,
        }
    }

    /// Opens the panel on task `id` as soon as the board's tasks are loaded.
    pub(crate) fn open_task_on_load(&mut self, id: i64) {
        self.pending = Some(id);
    }

    fn loaded(&self) -> &[Task] {
        match &self.tasks {
            Some(Ok(tasks)) => tasks,
            _ => &[],
        }
    }

    /// How many tasks the board holds; `None` while loading or after a
    /// failed load.
    pub fn task_count(&self) -> Option<usize> {
        self.tasks.as_ref()?.as_ref().ok().map(Vec::len)
    }

    /// The task the panel shows, if one is open.
    pub fn selected(&self) -> Option<i64> {
        self.selected.as_ref().map(|e| e.id)
    }

    /// The last write's error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The app version in project `id`'s folder, once it has been read.
    pub fn version(&self, id: i64) -> Option<&str> {
        match &self.version {
            Some((p, v)) if *p == id => v.as_deref(),
            _ => None,
        }
    }

    /// The project whose create-task form is open, if it is.
    pub fn creating(&self) -> Option<i64> {
        self.create.as_ref().map(|f| f.project)
    }
}

impl Main {
    /// Points the board at the open screen's project (dropping what it held
    /// when that changed) and loads its tasks.
    pub(crate) fn load_board(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.load_project_version(window, cx);
        // Only the board tab is the board: another tab of the project leaves
        // it unloaded.
        let want = route::project_id(&self.layout.screen)
            .filter(|_| route::project_tab(&self.layout.screen) == Some(""));
        if self.board.project != want {
            self.board.project = want;
            self.board.tasks = None;
            self.board.selected = None;
            self.board.error = None;
        }
        let creating = route::create_task_project(&self.layout.screen).filter(|_| want.is_some());
        if self.board.create.as_ref().map(|f| f.project) != creating {
            // Left the form's route (or moved to another project's): drop it.
            if self.board.create.take().is_some() {
                self.board.error = None;
            }
        }
        let Some(project) = want else { return };
        // A parent's board also shows its non-archived descendants' tasks
        // (naru task 1916); creating still targets this project.
        let tasks = self.data.call(move |store| {
            let ids = board_project_ids(&store.list_projects_all()?, project);
            let mut tasks = Vec::new();
            for id in ids {
                tasks.extend(store.list_tasks(Some(id))?);
            }
            Ok(tasks)
        });
        cx.spawn_in(window, async move |this, cx| {
            let tasks = tasks.await.map_err(|e| e.to_string());
            this.update_in(cx, |this, window, cx| {
                if this.board.project == Some(project) {
                    this.board_loaded(tasks, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Reads the open project's app version (any of its tabs), as the web's
    /// header does once per project page. Best-effort: no folder, no
    /// manifest or a failed read is no badge.
    fn load_project_version(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(project) = route::project_id(&self.layout.screen) else {
            self.board.version = None;
            return;
        };
        let read = self.data.call(move |store| {
            let path = store.get_project(project)?.local_path;
            Ok(path.and_then(|p| naru::core::version::version_of(&p).map(|(v, _)| v)))
        });
        cx.spawn_in(window, async move |this, cx| {
            // A failed read keeps the badge already shown.
            let Ok(version) = read.await else { return };
            this.update(cx, |this, cx| {
                if route::project_id(&this.layout.screen) == Some(project)
                    && this.board.version != Some((project, version.clone()))
                {
                    this.board.version = Some((project, version));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Flips one of the board's two toggles and keeps the setting.
    fn toggle_board_flag(&mut self, key: &'static str, cx: &mut Context<Self>) {
        let on = !self.board_flag(key);
        if on {
            self.layout
                .panels
                .insert(key.to_string(), serde_json::Value::Bool(true));
        } else {
            self.layout.panels.remove(key);
        }
        self.save();
        cx.notify();
    }

    fn board_flag(&self, key: &str) -> bool {
        self.layout.panels.get(key) == Some(&serde_json::Value::Bool(true))
    }

    fn board_loaded(
        &mut self,
        tasks: Result<Vec<Task>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A failed read keeps the board already loaded (and logs it).
        self.board.tasks = Some(match (tasks, self.board.tasks.take()) {
            (Err(e), Some(Ok(good))) => {
                eprintln!("naru-desktop: task reload failed: {e}");
                Ok(good)
            }
            (tasks, _) => tasks,
        });
        if let Some(editor) = self.board.selected.as_mut() {
            match self.board.tasks.as_ref().and_then(|t| t.as_ref().ok()) {
                // The task is gone: close its panel.
                Some(all) if !all.iter().any(|t| t.id == editor.id) => {
                    self.board.selected = None;
                    self.board.error = None;
                }
                Some(all) => {
                    let task = all.iter().find(|t| t.id == editor.id).expect("found above");
                    // An outside edit shows unless the person is typing over
                    // the old value.
                    let tags = task.tags.join(", ");
                    if task.description != editor.seed_description {
                        let untouched =
                            editor.description.read(cx).value() == editor.seed_description;
                        if untouched {
                            let text = task.description.clone();
                            editor
                                .description
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                        editor.seed_description = task.description.clone();
                    }
                    if tags != editor.seed_tags {
                        if editor.tags.read(cx).value() == editor.seed_tags {
                            let text = tags.clone();
                            editor
                                .tags
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                        editor.seed_tags = tags;
                    }
                }
                None => {}
            }
        }
        if let Some(id) = self.board.pending.take() {
            self.select_task(id, window, cx);
        }
        self.open_create_form(window, cx);
        cx.notify();
    }

    /// Opens the create-task form when the route asks for it and it is not
    /// open yet. Needs a `&mut Window` for its fields, so it runs when a
    /// board load answers rather than in `load_board`.
    fn open_create_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = route::create_task_project(&self.layout.screen)
            .filter(|p| self.board.project == Some(*p))
        else {
            return;
        };
        if self.board.create.is_some() {
            return;
        }
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder("what the task is — the first line becomes its name")
        });
        let tags = cx.new(|cx| InputState::new(window, cx).placeholder("tags, comma-separated"));
        // The form takes the panel's place, and its first field the focus.
        self.board.selected = None;
        self.board.error = None;
        description.update(cx, |s, cx| s.focus(window, cx));
        let typed = cx.subscribe(&description, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.board.create_seq += 1;
        self.board.create = Some(CreateForm {
            seq: self.board.create_seq,
            project,
            description,
            tags,
            priority: Priority::Medium,
            staged: Vec::new(),
            created: None,
            submitting: false,
            _typed: typed,
        });
    }

    /// Closes the create-task form without saving: back to the board.
    pub(crate) fn close_create_form(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(form) = &self.board.create {
            let to = route::project_route(form.project);
            self.open(to, window, cx);
        }
    }

    fn set_create_priority(&mut self, priority: Priority, cx: &mut Context<Self>) {
        if let Some(form) = self.board.create.as_mut().filter(|f| f.created.is_none()) {
            form.priority = priority;
            cx.notify();
        }
    }

    /// Creates the task through the chokepoint, `status` `backlog` (the
    /// web's create, the API's default) or `todo` (create + send to queued),
    /// then uploads the staged files to it. A success returns to the board;
    /// a failure keeps the form and shows its error. If the task exists but
    /// some uploads failed, the form stays with only those staged, so the next
    /// submit retries just them (`CreateTaskPanel.tsx`).
    fn create_task(&mut self, status: Status, window: &Window, cx: &mut Context<Self>) {
        let Some(form) = self.board.create.as_mut() else {
            return;
        };
        let description = form.description.read(cx).value().to_string();
        if form.submitting || !can_create(&description) {
            return;
        }
        form.submitting = true;
        self.board.error = None;
        let (project, priority, seq, existing) =
            (form.project, form.priority, form.seq, form.created);
        let tags = parse_tags(&form.tags.read(cx).value());
        let staged = form.staged.clone();
        let created = self.data.call(move |store| {
            let id = match existing {
                Some(id) => id,
                None => {
                    naru::core::receipt::create_task(
                        store,
                        project,
                        &description,
                        priority,
                        &tags,
                        None,
                        None,
                        None,
                        Some(status),
                    )?
                    .id
                }
            };
            Ok((id, attach::upload(store, id, &staged)))
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let created = created.await;
            this.update_in(cx, |this, window, cx| {
                let form = this.board.create.as_mut().filter(|f| f.seq == seq);
                match (form, created) {
                    // The form this create came from is still open.
                    (Some(form), Ok((id, failed))) => {
                        form.created = Some(id);
                        form.submitting = false;
                        let mut index = 0;
                        form.staged.retain(|_| {
                            index += 1;
                            failed.iter().any(|(i, _)| *i == index - 1)
                        });
                        if failed.is_empty() {
                            this.open(route::project_route(project), window, cx);
                        } else {
                            this.board.error = Some(attach::failure_line(failed.len()));
                        }
                    }
                    (Some(form), Err(e)) => {
                        form.submitting = false;
                        this.board.error = Some(describe(&e));
                    }
                    // It was closed meanwhile: just show the task.
                    (None, Ok(_)) => this.load_board(window, cx),
                    (None, Err(e)) => eprintln!("naru-desktop: create failed: {}", describe(&e)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the form takes new files: not while a create is on its way,
    /// nor once the task exists (only the failed ones are left to retry).
    fn create_stages(&self) -> bool {
        self.board
            .create
            .as_ref()
            .is_some_and(|f| !f.submitting && f.created.is_none())
    }

    /// Stages `files` on the form that opened as `seq`, if it still is open.
    fn stage_files(&mut self, seq: u64, files: Vec<attach::Staged>, cx: &mut Context<Self>) {
        if !self.create_stages() {
            return;
        }
        if let Some(form) = self.board.create.as_mut().filter(|f| f.seq == seq) {
            form.staged.extend(files);
            cx.notify();
        }
    }

    /// The "attach files" button: an open panel, then the picks stage.
    fn pick_attachments(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.create_stages() {
            return;
        }
        let seq = self.board.create_seq;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                this.update_in(cx, |this, _, cx| {
                    this.stage_files(seq, attach::staged_from_paths(paths), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    /// A paste anywhere in the form: an image on the clipboard stages as a
    /// file and returns `true` (the paste is taken); anything else is left to
    /// the focused field.
    fn paste_into_create(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        if !self.create_stages() {
            return false;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let files = attach::staged_from_clipboard(item, now);
        if files.is_empty() {
            return false;
        }
        let seq = self.board.create_seq;
        self.stage_files(seq, files, cx);
        true
    }

    /// Drops staged chip `index`.
    fn unstage(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.create_stages() {
            return;
        }
        if let Some(form) = self.board.create.as_mut()
            && index < form.staged.len()
        {
            form.staged.remove(index);
            cx.notify();
        }
    }

    /// Opens the panel on task `id`.
    pub(crate) fn select_task(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.board.loaded().iter().find(|t| t.id == id).cloned() else {
            return;
        };
        let tags = task.tags.join(", ");
        let description = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .default_value(task.description.clone())
        });
        let tags_input = cx.new(|cx| InputState::new(window, cx).default_value(tags.clone()));
        self.board.selected = Some(Editor {
            id,
            description,
            tags: tags_input,
            seed_description: task.description,
            seed_tags: tags,
        });
        self.board.error = None;
        window.focus(&self.board.focus, cx);
        cx.notify();
    }

    /// Closes the panel.
    pub(crate) fn close_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.board.selected.take().is_some() {
            self.board.error = None;
            window.focus(&self.nav_focus, cx);
            cx.notify();
        }
    }

    /// Applies `patch` to the open task through the chokepoint, then reloads.
    fn patch_task(&mut self, patch: TaskPatch, window: &Window, cx: &mut Context<Self>) {
        let Some(id) = self.board.selected() else {
            return;
        };
        let written = self.data.call(move |store| {
            let was_done = store.get_task(id)?.status == Status::Done;
            let task = naru::core::receipt::update_task(store, id, &patch)?;
            // A close is when an over-budget project notebook gets its dream
            // (as `naru task update` does): best-effort, never an error here.
            if !was_done
                && task.status == Status::Done
                && let Err(e) = naru::core::project_memory::dream_after_close(
                    &std::sync::Mutex::new(&mut *store),
                    task.project_id,
                )
            {
                eprintln!("project {}: no automatic dream pass: {e}", task.project_id);
            }
            Ok(task)
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            this.update_in(cx, |this, window, cx| {
                // Reload either way: the board shows what the db holds.
                this.board.error = written.err().map(|e| describe(&e));
                this.load_board(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_status(&mut self, status: Status, window: &Window, cx: &mut Context<Self>) {
        let patch = TaskPatch {
            status: Some(status),
            ..Default::default()
        };
        self.patch_task(patch, window, cx);
    }

    fn set_priority(&mut self, priority: Priority, window: &Window, cx: &mut Context<Self>) {
        let patch = TaskPatch {
            priority: Some(priority),
            ..Default::default()
        };
        self.patch_task(patch, window, cx);
    }

    fn save_description(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.board.selected else {
            return;
        };
        let patch = TaskPatch {
            description: Some(editor.description.read(cx).value().to_string()),
            ..Default::default()
        };
        self.patch_task(patch, window, cx);
    }

    fn save_tags(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.board.selected else {
            return;
        };
        let patch = TaskPatch {
            tags: Some(parse_tags(&editor.tags.read(cx).value())),
            ..Default::default()
        };
        self.patch_task(patch, window, cx);
    }

    /// The open project board's state.
    pub fn board(&self) -> &Board {
        &self.board
    }
}

/// A status as the board words it (`statusLabel` in
/// `frontend/src/taskStatus.ts`): the stored word, `todo` as "queued".
fn status_word(status: Status) -> &'static str {
    match status {
        Status::Todo => "queued",
        other => other.as_str(),
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Backlog => "Backlog",
        Status::Todo => "Todo",
        Status::InProgress => "In progress",
        Status::Done => "Done",
        Status::Cancelled => "Cancelled",
    }
}

/// A column's cards with each subtask directly under its parent and marked
/// `true` (`nestColumn` in `frontend/src/KanbanBoard.tsx`). A subtask whose
/// parent is not among `cards` stays where it was, at the top level; a
/// subtask's own subtasks follow it at the same one-level indent, so no card
/// is ever left out.
pub fn nested<'a>(cards: &[&'a Task]) -> Vec<(&'a Task, bool)> {
    fn under<'a>(parent: i64, cards: &[&'a Task], out: &mut Vec<(&'a Task, bool)>) {
        for &child in cards.iter().filter(|c| c.parent_id == Some(parent)) {
            out.push((child, true));
            under(child.id, cards, out);
        }
    }
    let here = |id: i64| cards.iter().any(|t| t.id == id);
    let mut out = Vec::with_capacity(cards.len());
    for &task in cards {
        if !task.parent_id.is_some_and(here) {
            out.push((task, false));
            under(task.id, cards, &mut out);
        }
    }
    out
}

/// A soft glow: a box-shadow with no offset.
fn glow(color: Hsla, blur: f32) -> BoxShadow {
    let mut s = BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

/// A small tagged button.
fn button(id: String, label: &str, on: bool, cx: &App) -> Stateful<Div> {
    theme::button(tagged(id, label.to_string()), on, true, cx).child(label.to_string())
}

/// The panel head's close button (`.panel-close`): the web's ✕ at
/// `.1rem .5rem`, still labelled "Close".
fn close_button(id: &str, cx: &App) -> Stateful<Div> {
    theme::button(tagged(id.to_string(), "Close"), false, true, cx)
        .px(tokens::SPACE_0_5)
        .py(px(1.6))
        .child("✕")
}

/// The web's `.badge`: 0.8rem in `color` on `--surface-raised`, `--r-sm`,
/// with a 1px `edge`.
fn badge(label: &'static str, color: Hsla, edge: Hsla, cx: &App) -> Div {
    div()
        .px(px(6.4))
        .rounded(tokens::RADIUS_SM)
        .border_1()
        .border_color(edge)
        .bg(theme::palette(cx).surface_raised)
        .text_size(px(12.8))
        .text_color(color)
        .child(label)
}

/// A card's priority badge (`.badge.priority-*`).
fn priority_badge(priority: Priority, cx: &App) -> Div {
    let p = theme::palette(cx);
    let (color, edge) = match priority {
        Priority::High => (p.red, p.red.opacity(0.6)),
        Priority::Medium => (p.amber, p.amber.opacity(0.5)),
        Priority::Low => (p.muted, p.border),
    };
    badge(priority.as_str(), color, edge, cx)
}

/// A section heading inside a panel: the web's `h2`.
fn heading(text: &'static str, cx: &App) -> Div {
    theme::h2_scale(div())
        .text_color(theme::palette(cx).text_h)
        .child(text)
}

/// The box both panels share (`.task-modal` / `.create-task-modal`):
/// `--panel`, `--border`, `--r-md`, the 32px cyan glow and
/// `.75rem 1rem 1.5rem` padding, with `.panel-form`'s 0.75rem between rows.
fn panel_box(el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let p = theme::palette(cx);
    el.role(Role::Group)
        .w(px(360.))
        .h_full()
        .overflow_y_scroll()
        .px(tokens::SPACE_1)
        .pt(tokens::SPACE_0_75)
        .pb(tokens::SPACE_1_5)
        .flex()
        .flex_col()
        .gap(tokens::SPACE_0_75)
        .rounded(tokens::RADIUS_MD)
        .border_1()
        .border_color(p.border)
        .bg(p.panel)
        .shadow(vec![glow(p.cyan.opacity(0.2), 32.)])
}

/// A panel's error line (`.error`).
fn error_line(id: &str, error: String, cx: &App) -> Stateful<Div> {
    tagged(id.to_string(), error.clone())
        .role(Role::Label)
        .text_color(theme::palette(cx).red)
        .child(error)
}

/// One board card (`.kanban-card`, `CardBody`): `--surface-raised` with the
/// `--edge-cyan` left edge, the small id over the cyan name over its badges.
fn card(main: &WeakEntity<Main>, task: &Task, sub: bool, open: bool, cx: &App) -> Stateful<Div> {
    let p = theme::palette(cx);
    let (id, main) = (task.id, main.clone());
    let hover = p.surface_hover;
    let edge = BoxShadow::new(px(2.), px(0.), p.edge_cyan).inset();
    tagged(format!("task-card-{id}"), task.name.clone())
        .px(tokens::SPACE_0_5)
        .py(px(6.4))
        .flex()
        .flex_col()
        .gap(tokens::SPACE_0_25)
        .rounded(tokens::RADIUS_MD)
        .bg(p.surface_raised)
        .border_1()
        .border_color(Hsla::transparent_black())
        .shadow(vec![edge.clone()])
        // `.subtask-card`: a 1rem indent and a 2px `--cyan-dim` left border.
        .when(sub, |d| {
            d.ml(tokens::SPACE_1)
                .border_0()
                .border_l_2()
                .border_color(p.cyan_dim)
        })
        // The open card wears the web's keyboard-focus ring (a cyan line and
        // a 16px `--cyan-dim` glow): the panel stays beside the board, so the
        // card it belongs to stays marked.
        .when(open, |d| {
            d.border_color(p.cyan)
                .shadow(vec![edge, glow(p.cyan_dim, 16.)])
        })
        .hover(move |s| s.bg(hover))
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.select_task(id, window, cx)).ok();
        })
        .child(
            div()
                .text_size(px(11.2))
                .line_height(relative(1.))
                .text_color(p.muted)
                .child(format!("#{id}")),
        )
        .child(div().text_color(p.cyan).child(task.name.clone()))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(tokens::SPACE_0_25)
                .child(priority_badge(task.priority, cx))
                .when(task.blocked, |d| {
                    d.child(badge("blocked", p.magenta, p.magenta.opacity(0.6), cx))
                }),
        )
}

/// The board of the open `projects/<id>` screen with its task panel, or
/// `None` on any other screen or tab.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    if route::project_tab(&state.screen()) != Some("") {
        return None;
    }
    let board = &state.board;
    let p = theme::palette(cx);
    let project = board.project?;
    let hide_subs = state.board_flag(HIDE_SUBTASKS_KEY);
    let hide_children = state.board_flag(HIDE_CHILD_PROJECTS_KEY);
    // The child-project toggle shows only while the board aggregates.
    let aggregates = board.loaded().iter().any(|t| t.project_id != project);
    let toggle = |key: &'static str, text: &'static str, on: bool| {
        let main = main.clone();
        let label = format!("{text} ({})", if on { "on" } else { "off" });
        // `.kanban-toolbar`: a checkbox row, .85rem, muted, .4rem apart.
        tagged(format!("board-toggle-{key}"), label)
            .flex()
            .items_center()
            .gap(px(6.4))
            .text_size(px(13.6))
            .text_color(p.muted)
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                main.update(cx, |m, cx| m.toggle_board_flag(key, cx)).ok();
            })
            .child(div().text_color(p.cyan).child(if on { "☑" } else { "☐" }))
            .child(text)
    };
    // `.kanban-toolbars`: the toggles in a wrapping row, 1rem apart.
    let toolbar = div()
        .flex()
        .flex_wrap()
        .gap_x(tokens::SPACE_1)
        .child(toggle(HIDE_SUBTASKS_KEY, "Hide subtasks", hide_subs))
        .when(aggregates, |d| {
            d.child(toggle(
                HIDE_CHILD_PROJECTS_KEY,
                "Hide child-project tasks",
                hide_children,
            ))
        });
    let body = match &board.tasks {
        None => div()
            .flex_1()
            .text_color(p.muted)
            .child("Loading…")
            .into_any_element(),
        Some(Err(e)) => div()
            .flex_1()
            .text_color(p.red)
            .child(format!("Could not load tasks: {e}"))
            .into_any_element(),
        Some(Ok(tasks)) => {
            let shown = shown_tasks(tasks, project, hide_subs, hide_children && aggregates);
            let columns = columns(&shown).into_iter().map(|column| {
                let label = format!("{} ({})", status_label(column.status), column.total);
                let cards = nested(&column.cards).into_iter().map(|(task, sub)| {
                    card(main, task, sub, board.selected() == Some(task.id), cx)
                });
                // `.kanban-column`: a `--surface` box, `--r-lg`, 0.5rem
                // padding, at least 8rem tall, on a 14rem basis so the row
                // wraps when the board is narrow (`.kanban`'s auto-fit grid).
                tagged(format!("board-column-{}", column.status.as_str()), label)
                    .role(Role::Group)
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .flex_basis(px(224.))
                    .min_w(px(0.))
                    .min_h(px(128.))
                    .p(tokens::SPACE_0_5)
                    .rounded(tokens::RADIUS_LG)
                    .bg(p.surface)
                    .flex()
                    .flex_col()
                    .gap(tokens::SPACE_0_5)
                    .child(
                        // `.kanban-column h2`: 0.75rem / 600 in `--text-h`,
                        // the count muted beside the status word.
                        div()
                            .flex()
                            .gap(tokens::SPACE_0_25)
                            .text_size(tokens::TEXT_XS)
                            .font_weight(tokens::WEIGHT_HEADING)
                            .line_height(relative(1.25))
                            .text_color(p.text_h)
                            .child(status_word(column.status))
                            .child(div().text_color(p.muted).child(column.total.to_string())),
                    )
                    .children(cards)
            });
            // The whole board scrolls, as the web's page does; a wrapped row
            // is as tall as its tallest column.
            tagged("board".to_string(), "Board")
                .role(Role::Group)
                .flex_1()
                .min_w(px(0.))
                .overflow_y_scroll()
                .flex()
                .flex_wrap()
                .content_start()
                .gap(tokens::SPACE_0_75)
                .children(columns)
                .into_any_element()
        }
    };
    let panel = match &board.create {
        Some(form) => Some(create_panel(main, board, form, cx)),
        None => board.selected.as_ref().and_then(|editor| {
            let task = board.loaded().iter().find(|t| t.id == editor.id)?;
            Some(task_panel(main, board, editor, task, cx))
        }),
    };
    Some(
        div()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .gap(tokens::SPACE_0_75)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(tokens::SPACE_0_5)
                    .child(toolbar)
                    .child(body),
            )
            .children(panel)
            .into_any_element(),
    )
}

/// The create-task form in the panel's place.
fn create_panel(main: &WeakEntity<Main>, board: &Board, form: &CreateForm, cx: &App) -> AnyElement {
    let p = theme::palette(cx);
    let ready = !form.submitting && can_create(&form.description.read(cx).value());
    let priorities = PRIORITIES.iter().map(|&priority| {
        let main = main.clone();
        button(
            format!("create-task-priority-{}", priority.as_str()),
            priority.as_str(),
            form.priority == priority,
            cx,
        )
        .on_click(move |_, _, cx| {
            main.update(cx, |m, cx| m.set_create_priority(priority, cx))
                .ok();
        })
    });
    // `enabled` is only the look (the web's `button:disabled` pair): a click
    // that cannot create is still dropped in `create_task`.
    let submit = |id: &str, label: &str, text: &str, status: Status, enabled: bool| {
        let main = main.clone();
        theme::button(
            tagged(id.to_string(), label.to_string()),
            false,
            enabled,
            cx,
        )
        .child(text.to_string())
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.create_task(status, window, cx))
                .ok();
        })
    };
    let (close, escape, pasted) = (main.clone(), main.clone(), main.clone());
    let locked = form.created.is_some();
    let chips = form.staged.iter().enumerate().map(|(i, file)| {
        let main = main.clone();
        let id = format!("create-task-staged-{i}");
        div()
            .id(id.clone())
            .role(Role::ListItem)
            .accessibility_id(id.clone())
            .aria_label(file.name.clone())
            .debug_selector(move || id)
            .flex()
            .items_center()
            .justify_between()
            .gap(tokens::SPACE_0_5)
            .px(tokens::SPACE_0_75)
            .py(tokens::SPACE_0_5)
            .rounded(tokens::RADIUS_MD)
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(p.surface)
            .child(
                div()
                    .min_w_0()
                    .text_color(p.text_h)
                    .child(file.name.clone()),
            )
            .child(
                button(format!("create-task-unstage-{i}"), "remove", false, cx).on_click(
                    move |_, _, cx| {
                        main.update(cx, |m, cx| m.unstage(i, cx)).ok();
                    },
                ),
            )
    });
    let picker = main.clone();
    div()
        .id("create-task-frame")
        .key_context("CreateTask")
        .track_focus(&board.focus)
        // Escape reaches here before a focused text field swallows it.
        .capture_action(move |_: &Escape, window, cx| {
            escape
                .update(cx, |m, cx| m.close_create_form(window, cx))
                .ok();
            cx.stop_propagation();
        })
        // A pasted image stages as a file; a paste with none falls through to
        // the focused field (`onPaste` on the web's `<form>`).
        .capture_action(move |_: &Paste, _, cx| {
            if let Some(item) = cx.read_from_clipboard()
                && pasted
                    .update(cx, |m, cx| m.paste_into_create(&item, cx))
                    .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        })
        .child(
            panel_box(tagged("create-task".to_string(), "New task"), cx)
                .child(div().flex().justify_end().child(
                    close_button("create-task-close", cx).on_click(move |_, window, cx| {
                        close
                            .update(cx, |m, cx| m.close_create_form(window, cx))
                            .ok();
                    }),
                ))
                .child(heading("New task", cx))
                .child(
                    div()
                        .debug_selector(|| "create-task-description".to_string())
                        .child(
                            Textarea::new(&form.description)
                                .disabled(locked)
                                .accessibility_id("create-task-description")
                                .aria_label("Description")
                                .bg(p.surface_field)
                                .text_size(tokens::TEXT_CONTROL),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(tokens::SPACE_0_25)
                        .children(priorities),
                )
                .child(
                    div()
                        .debug_selector(|| "create-task-tags".to_string())
                        .child(
                            Input::new(&form.tags)
                                .disabled(locked)
                                .accessibility_id("create-task-tags")
                                .aria_label("Tags")
                                .bg(p.surface_field)
                                .text_size(tokens::TEXT_CONTROL),
                        ),
                )
                .child(
                    button("create-task-attach".to_string(), "Attach files", false, cx).on_click(
                        move |_, window, cx| {
                            picker
                                .update(cx, |m, cx| m.pick_attachments(window, cx))
                                .ok();
                        },
                    ),
                )
                .when(!form.staged.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(tokens::SPACE_0_5)
                            .children(chips),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(tokens::SPACE_0_5)
                        .child(submit(
                            "create-task-submit",
                            "Create",
                            &attach::submit_label(locked, form.staged.len()),
                            Status::Backlog,
                            !form.submitting,
                        ))
                        .when(!locked, |d| {
                            d.child(submit(
                                "create-task-submit-todo",
                                "Create + send to queued",
                                "create + send to queued",
                                Status::Todo,
                                ready,
                            ))
                        }),
                )
                .when_some(board.error.clone(), |d, error| {
                    d.child(error_line("create-task-error", error, cx))
                }),
        )
        .into_any_element()
}

fn task_panel(
    main: &WeakEntity<Main>,
    board: &Board,
    editor: &Editor,
    task: &Task,
    cx: &App,
) -> AnyElement {
    let p = theme::palette(cx);
    let statuses = STATUSES.iter().map(|&status| {
        let main = main.clone();
        theme::button(
            tagged(format!("task-status-{}", status.as_str()), status.as_str()),
            task.status == status,
            true,
            cx,
        )
        .child(status_word(status))
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.set_status(status, window, cx))
                .ok();
        })
    });
    let priorities = PRIORITIES.iter().map(|&priority| {
        let main = main.clone();
        button(
            format!("task-priority-{}", priority.as_str()),
            priority.as_str(),
            task.priority == priority,
            cx,
        )
        .on_click(move |_, window, cx| {
            main.update(cx, |m, cx| m.set_priority(priority, window, cx))
                .ok();
        })
    });
    let (save_description, save_tags, close) = (main.clone(), main.clone(), main.clone());
    let escape = main.clone();
    div()
        .id("task-panel-frame")
        .key_context("TaskPanel")
        .track_focus(&board.focus)
        // Escape reaches here before a focused text field swallows it.
        .capture_action(move |_: &Escape, window, cx| {
            escape.update(cx, |m, cx| m.close_task(window, cx)).ok();
            cx.stop_propagation();
        })
        .child(
            panel_box(
                tagged("task-panel".to_string(), format!("Task {}", task.id)),
                cx,
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(
                        close_button("task-panel-close", cx).on_click(move |_, window, cx| {
                            close.update(cx, |m, cx| m.close_task(window, cx)).ok();
                        }),
                    ),
            )
            // The modal's title, the muted id then the task's name, at the
            // `h2` scale: the panel is 360px wide, not the modal's 64rem. The
            // status and priority chips and the description carry no label,
            // like the modal's selects and its rendered description.
            .child(
                theme::h2_scale(div())
                    .text_color(p.text_h)
                    .flex()
                    .flex_wrap()
                    .gap_x(tokens::SPACE_0_5)
                    .child(div().text_color(p.muted).child(format!("#{}", task.id)))
                    .child(div().min_w(px(0.)).child(task.name.clone())),
            )
            .when_some(board.error.clone(), |d, error| {
                d.child(error_line("task-panel-error", error, cx))
            })
            .child(
                div()
                    .debug_selector(|| "task-description".to_string())
                    .child(
                        Textarea::new(&editor.description)
                            .accessibility_id("task-description")
                            .aria_label("Description")
                            .bg(p.surface_field)
                            .text_size(tokens::TEXT_CONTROL),
                    ),
            )
            .child(div().flex().child(
                button("task-description-save".to_string(), "Save", false, cx).on_click(
                    move |_, window, cx| {
                        save_description
                            .update(cx, |m, cx| m.save_description(window, cx))
                            .ok();
                    },
                ),
            ))
            .child(
                tagged("task-panel-status".to_string(), task.status.as_str())
                    .role(Role::Group)
                    .flex()
                    .flex_wrap()
                    .gap(tokens::SPACE_0_25)
                    .children(statuses),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(tokens::SPACE_0_25)
                    .children(priorities),
            )
            .child(heading("Tags (comma separated)", cx))
            .child(
                div().debug_selector(|| "task-tags".to_string()).child(
                    Input::new(&editor.tags)
                        .accessibility_id("task-tags")
                        .aria_label("Tags")
                        .bg(p.surface_field)
                        .text_size(tokens::TEXT_CONTROL),
                ),
            )
            // A Save sits at the start of its row (`.panel-form
            // button[type='submit']`), not stretched like a field.
            .child(div().flex().child(
                button("task-tags-save".to_string(), "Save", false, cx).on_click(
                    move |_, window, cx| {
                        save_tags.update(cx, |m, cx| m.save_tags(window, cx)).ok();
                    },
                ),
            )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: i64, status: Status, updated_at: &str) -> Task {
        Task {
            id,
            project_id: 1,
            parent_id: None,
            name: format!("task {id}"),
            description: format!("task {id}"),
            status,
            priority: Priority::Medium,
            tags: Vec::new(),
            acceptance: None,
            artifact: None,
            result: None,
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: updated_at.into(),
            sort_order: id as f64,
            owner: None,
            claimed_at: None,
            blocked: false,
        }
    }

    fn ids(column: &Column) -> Vec<i64> {
        column.cards.iter().map(|t| t.id).collect()
    }

    #[test]
    fn tasks_land_in_their_columns_in_the_stores_order_and_cancelled_is_dropped() {
        let at = "2026-01-01 00:00:00";
        let tasks = vec![
            task(1, Status::Todo, at),
            task(2, Status::Backlog, at),
            task(3, Status::Cancelled, at),
            task(4, Status::Todo, at),
            task(5, Status::InProgress, at),
        ];
        let cols = columns(&tasks);
        let order: Vec<Status> = cols.iter().map(|c| c.status).collect();
        assert_eq!(order, COLUMNS);
        assert_eq!(ids(&cols[0]), [2]);
        assert_eq!(ids(&cols[1]), [1, 4]);
        assert_eq!(ids(&cols[2]), [5]);
        assert!(cols[3].cards.is_empty());
        assert_eq!(cols[1].total, 2);
    }

    #[test]
    fn done_is_newest_updated_first_and_capped_with_the_full_count() {
        let tasks: Vec<Task> = (1..=25)
            .map(|n| task(n, Status::Done, &format!("2026-01-01 00:00:{n:02}")))
            .collect();
        let done = &columns(&tasks)[3];
        assert_eq!(done.total, 25);
        assert_eq!(done.cards.len(), DONE_SHOWN);
        assert_eq!(done.cards[0].id, 25);
        assert_eq!(done.cards[DONE_SHOWN - 1].id, 6);
    }

    #[test]
    fn a_subtask_sits_under_its_parent_unless_the_parent_is_elsewhere() {
        let at = "2026-01-01 00:00:00";
        let child = |id, parent| Task {
            parent_id: Some(parent),
            ..task(id, Status::Todo, at)
        };
        // 2 is 4's child, 3's parent (9) is in another column.
        let tasks = [
            child(2, 4),
            child(3, 9),
            task(4, Status::Todo, at),
            task(5, Status::Todo, at),
        ];
        let cards: Vec<&Task> = tasks.iter().collect();
        let got: Vec<(i64, bool)> = nested(&cards).iter().map(|(t, s)| (t.id, *s)).collect();
        assert_eq!(got, [(3, false), (4, false), (2, true), (5, false)]);
        // A subtask's own subtask is kept, under it.
        let chain = [task(1, Status::Todo, at), child(2, 1), child(3, 2)];
        let cards: Vec<&Task> = chain.iter().collect();
        let got: Vec<(i64, bool)> = nested(&cards).iter().map(|(t, s)| (t.id, *s)).collect();
        assert_eq!(got, [(1, false), (2, true), (3, true)]);
    }

    fn project(id: i64, parent_id: Option<i64>, archived: bool) -> Project {
        Project {
            id,
            name: format!("p{id}"),
            description: None,
            root_commit: None,
            local_path: None,
            archived,
            sort_order: id as f64,
            parent_id,
            shared_notebook: false,
            previous_paths: Vec::new(),
            run_profile: None,
        }
    }

    #[test]
    fn a_board_takes_its_unarchived_descendants() {
        // 1 > 2 > 3, 1 > 4 (archived) > 5, 6 elsewhere.
        let projects = [
            project(1, None, false),
            project(2, Some(1), false),
            project(3, Some(2), false),
            project(4, Some(1), true),
            project(5, Some(4), false),
            project(6, None, false),
        ];
        let mut got = board_project_ids(&projects, 1);
        got[1..].sort();
        assert_eq!(got, [1, 2, 3]);
        assert_eq!(board_project_ids(&projects, 6), [6]);
        // An archived board still takes its own unarchived children.
        assert_eq!(board_project_ids(&projects, 4), [4, 5]);
    }

    #[test]
    fn the_toggles_drop_subtasks_and_child_project_tasks() {
        let at = "2026-01-01 00:00:00";
        let tasks = [
            task(1, Status::Todo, at),
            Task {
                parent_id: Some(1),
                ..task(2, Status::Todo, at)
            },
            Task {
                project_id: 7,
                ..task(3, Status::Todo, at)
            },
        ];
        let ids = |v: Vec<Task>| v.iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(shown_tasks(&tasks, 1, false, false)), [1, 2, 3]);
        assert_eq!(ids(shown_tasks(&tasks, 1, true, false)), [1, 3]);
        assert_eq!(ids(shown_tasks(&tasks, 1, false, true)), [1, 2]);
        assert_eq!(ids(shown_tasks(&tasks, 1, true, true)), [1]);
    }

    #[test]
    fn a_blank_description_cannot_create() {
        assert!(!can_create(""));
        assert!(!can_create("  \n\t "));
        assert!(can_create(" a task "));
    }

    #[test]
    fn tags_split_on_commas_trim_and_drop_empties() {
        assert_eq!(parse_tags("a, b , c"), ["a", "b", "c"]);
        assert_eq!(parse_tags(" ,, a,, "), ["a"]);
        assert!(parse_tags("").is_empty());
        assert!(parse_tags(" , ").is_empty());
    }
}
