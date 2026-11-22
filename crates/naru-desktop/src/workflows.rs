//! The Workflows screens (task 2912, stage 1): the overview (`workflows` and
//! the Library's Workflows tab), a project's list (`projects/<id>/workflows`)
//! and a workflow's builder shell (`workflows/<id>`,
//! `projects/<id>/workflows/<wid>`), the port of `WorkflowsOverview.tsx`,
//! `WorkflowListView.tsx` and `WorkflowBuilderView.tsx` without the node
//! canvas, which plugs into [`canvas_slot`].
//!
//! The pure parts are ports of `workflowOverview.ts`, `workflowCreate.ts` and
//! `workflowRun.ts`, unit tested below.
//!
//! Every read and write is `core` on the data thread, the call the API handler
//! makes (`Store::list_workflows`, `get_workflow_view`, `create_workflow`,
//! `update_workflow`, `duplicate_workflow`, `delete_workflow`,
//! `list_workflow_runs`, `list_workflow_log`). A **run** is the one thing that
//! goes over HTTP: `core::memory_job::start_workflow_run` spawns the current
//! executable as the run's detached job, which in this app would launch a
//! second window, so serve starts it (`POST /api/workflows/{id}/run` with
//! `detach: true`, 202 `{run_id, status}`) and owns it past this window. The
//! run's progress is read from the db: every commit another connection makes
//! reloads the screen (`Changes`), and a poller re-reads it every second while
//! a run is going and every five seconds otherwise (`runPollMs`). Serve being
//! down shows in `wf-run-unavailable` (the builder) or on the row's summary;
//! everything else keeps working.
//!
//! Times are shown in UTC where they are absolute, as the Library does.

use crate::board::describe;
use crate::library::{act, group};
use crate::panels::tagged;
use crate::prefs::{button, error_label, label, line_input, muted, switch};
use crate::scripts::{format_clock, now_secs, parse_stamp};
use crate::serve::Serve;
use crate::{Main, route, theme};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, deferred, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState};
use naru::core::library as core_library;
use naru::core::workflow::{export_file_name, snapshot_lines};
use naru::core::{
    LibraryDiffKind, LibraryDiffLine, Project, Workflow, WorkflowEdge, WorkflowEdgeKind,
    WorkflowImportResult, WorkflowLogEntry, WorkflowPatch, WorkflowRevision, WorkflowRun,
    WorkflowRunStatus, WorkflowSnapshot, WorkflowStepStatus, WorkflowTrigger, WorkflowView,
};
use route::WorkflowsAt;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

/// Log lines the Log tab asks for (`LogPanel`).
const LOG_LINES: i64 = 50;

// --- pure: workflowOverview.ts, workflowCreate.ts, workflowRun.ts ------------

/// A workflow's own on/off switch (`enabled`).
pub fn state_label(w: &Workflow) -> &'static str {
    if w.enabled { "on" } else { "off" }
}

/// What the toggle says: the action it will take.
pub fn toggle_label(w: &Workflow) -> &'static str {
    if w.enabled { "turn off" } else { "turn on" }
}

/// Whether the server's timer fires this workflow: a `time` trigger that is
/// switched on.
pub fn is_scheduled(w: &Workflow) -> bool {
    w.enabled && w.trigger == Some(WorkflowTrigger::Time)
}

/// The project's name, or `—` for a global workflow.
pub fn project_label(w: &Workflow, projects: &[Project]) -> String {
    match w.project_id {
        None => "—".to_string(),
        Some(id) => projects
            .iter()
            .find(|p| p.id == id)
            .map_or_else(|| format!("project {id}"), |p| p.name.clone()),
    }
}

/// `time.ts::timeAgo` over epoch seconds: floors, and a future stamp is `just
/// now`. A stamp that does not parse is shown as it is.
pub fn time_ago(stamp: &str, now: i64) -> String {
    let Some(at) = parse_stamp(stamp) else {
        return stamp.to_string();
    };
    let secs = now - at;
    if secs < 60 {
        return "just now".to_string();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    format!("{}d ago", hours / 24)
}

/// `succeeded 3m ago` / `failed 1h ago` / `running 2m ago` / `never`.
pub fn last_run_label(w: &Workflow, now: i64) -> String {
    let Some(at) = &w.last_run_at else {
        return "never".to_string();
    };
    let status = w.last_run_status.map_or("ran", WorkflowRunStatus::as_str);
    format!("{status} {}", time_ago(at, now))
}

/// When the newest failed run started, as an age, or `—`.
pub fn last_failure_label(w: &Workflow, now: i64) -> String {
    w.last_failure_at
        .as_deref()
        .map_or_else(|| "—".to_string(), |at| time_ago(at, now))
}

/// The next scheduled run. Only an enabled time or cron-schedule workflow has
/// one: a time workflow that never ran on its timer, or whose stamp has
/// passed, is due on the watcher's next tick.
pub fn next_run_label(w: &Workflow, now: i64) -> String {
    // A cron `schedule` node has no `time` trigger, but the server gives it a stamp.
    if !is_scheduled(w) && w.next_run_at.is_none() {
        return "—".to_string();
    }
    let Some(at) = w.next_run_at.as_deref() else {
        return "due".to_string();
    };
    let secs = parse_stamp(at).map_or(0, |t| t - now);
    if secs <= 0 {
        return "due".to_string();
    }
    let mins = (secs + 59) / 60;
    if mins < 60 {
        return format!("in {mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("in {hours}h");
    }
    format!("in {}d", hours / 24)
}

/// The trimmed name, or `None` when nothing is left to create.
pub fn valid_workflow_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The step status each node of `run` ended with, keyed by node id. A node a
/// run did not record (added after it ran) is absent.
pub fn step_status_by_node(run: Option<&WorkflowRun>) -> HashMap<i64, WorkflowStepStatus> {
    run.map(|r| r.steps.iter().map(|s| (s.node_id, s.status)).collect())
        .unwrap_or_default()
}

/// The nodes whose step in `run` failed but was handled: the node has a wired
/// failure exit, so the run went on past it. Read from the graph as it is now.
pub fn handled_failures(run: Option<&WorkflowRun>, edges: &[WorkflowEdge]) -> HashSet<i64> {
    let Some(run) = run else {
        return HashSet::new();
    };
    run.steps
        .iter()
        .filter(|s| {
            s.status == WorkflowStepStatus::Failed
                && edges.iter().any(|e| {
                    e.from_node == s.node_id
                        && e.kind == WorkflowEdgeKind::Exec
                        && e.branch.as_deref() == Some("failure")
                })
        })
        .map(|s| s.node_id)
        .collect()
}

/// A run's steps counted by status: running, ok, skipped, failed.
pub fn step_counts(run: &WorkflowRun) -> [usize; 4] {
    let mut counts = [0; 4];
    for s in &run.steps {
        counts[match s.status {
            WorkflowStepStatus::Running => 0,
            WorkflowStepStatus::Ok => 1,
            WorkflowStepStatus::Skipped => 2,
            WorkflowStepStatus::Failed => 3,
        }] += 1;
    }
    counts
}

/// The run to show live: the newest `running` one (runs come newest first).
pub fn running_run_id(runs: &[WorkflowRun]) -> Option<i64> {
    runs.iter()
        .find(|r| r.status == WorkflowRunStatus::Running)
        .map(|r| r.id)
}

/// How often to re-read the runs: fast while this screen started a run or one
/// is `running` (CLI, watcher, voice), slow otherwise to notice a new one.
pub fn run_poll_ms(started_here: bool, running: Option<i64>) -> u64 {
    if started_here || running.is_some() {
        1000
    } else {
        5000
    }
}

/// A step's duration: whole milliseconds under a second, else seconds to one
/// decimal.
pub fn format_step_duration(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// One line for a run: `succeeded · 3 ok, 2 skipped`, or the failure.
pub fn run_summary(run: &WorkflowRun) -> String {
    let [running, ok, skipped, failed] = step_counts(run);
    let mut parts = vec![format!("{ok} ok")];
    if running > 0 {
        parts.push(format!("{running} running"));
    }
    if skipped > 0 {
        parts.push(format!("{skipped} skipped"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    let base = format!("{} · {}", run.status.as_str(), parts.join(", "));
    match run.error.as_deref() {
        Some(e) if !e.is_empty() => format!("{base} — {e}"),
        _ => base,
    }
}

/// What a workflow's trigger reads as in the list: its mode, plus the phrase a
/// voice request would say or an ambient trigger's events; `no trigger` when
/// the graph has none yet.
pub fn trigger_label(w: &Workflow) -> String {
    let Some(mode) = w.trigger else {
        return "no trigger".to_string();
    };
    let mode = mode.as_str();
    if mode == "ambient" && !w.trigger_events.is_empty() {
        return format!("ambient · {}", w.trigger_events.join(", "));
    }
    match w.trigger_phrase.as_deref() {
        Some(p) if !p.is_empty() => format!("{mode} · “{p}”"),
        _ => mode.to_string(),
    }
}

/// The run the Last run tab and the canvas show: the newest `running` one, else
/// the one the person opened (`shown`), else the newest.
pub fn display_run(runs: &[WorkflowRun], shown: Option<i64>) -> Option<&WorkflowRun> {
    running_run_id(runs)
        .and_then(|id| runs.iter().find(|r| r.id == id))
        .or_else(|| shown.and_then(|id| runs.iter().find(|r| r.id == id)))
        .or_else(|| runs.first())
}

// --- pure: workflowHistory.ts, workflowImport.ts -----------------------------

/// The line diff of `from` (older) to `to`: `-` (`MesaOnly`) only in from, `+`
/// (`DiskOnly`) only in to.
pub fn diff_revisions(from: &WorkflowSnapshot, to: &WorkflowSnapshot) -> Vec<LibraryDiffLine> {
    core_library::diff_lines(
        &snapshot_lines(from).join("\n"),
        &snapshot_lines(to).join("\n"),
    )
}

/// A line that is neither side's content: how a diff says it stopped.
fn is_marker(line: &LibraryDiffLine) -> bool {
    line.mesa_line.is_none() && line.disk_line.is_none()
}

/// True when a diff states no change.
pub fn is_unchanged(diff: &[LibraryDiffLine]) -> bool {
    diff.iter()
        .all(|l| l.kind == LibraryDiffKind::Context && !is_marker(l))
}

/// One row of the revision list.
#[derive(Clone, Debug, PartialEq)]
pub struct RevisionEntry {
    pub revision: WorkflowRevision,
    /// Lines added / removed against the previous revision; `None` for the
    /// oldest or when the diff is incomplete (a marker line).
    pub added: Option<usize>,
    pub removed: Option<usize>,
}

/// The list rows, in the order the revisions arrived (newest first).
pub fn revision_entries(revisions: &[WorkflowRevision]) -> Vec<RevisionEntry> {
    revisions
        .iter()
        .enumerate()
        .map(|(i, revision)| {
            let counts = revisions.get(i + 1).and_then(|older| {
                let diff = diff_revisions(&older.snapshot, &revision.snapshot);
                (!diff.iter().any(is_marker)).then(|| {
                    let n = |k| diff.iter().filter(|l| l.kind == k).count();
                    (n(LibraryDiffKind::DiskOnly), n(LibraryDiffKind::MesaOnly))
                })
            });
            RevisionEntry {
                revision: revision.clone(),
                added: counts.map(|c| c.0),
                removed: counts.map(|c| c.1),
            }
        })
        .collect()
}

/// A history row's one line: `#rev reason · author · age` and its counts.
pub fn revision_line(e: &RevisionEntry, now: i64) -> String {
    let r = &e.revision;
    let counts = match (e.added, e.removed) {
        (Some(a), Some(d)) => format!("  +{a} -{d}"),
        _ => String::new(),
    };
    format!(
        "#{} {} · {} · {}{counts}",
        r.rev,
        r.reason,
        r.author,
        time_ago(&r.created_at, now)
    )
}

/// The `format` a Naru workflow export carries.
pub const EXPORT_FORMAT: &str = "naru-workflow";

/// Cheap pre-flight on a picked file: JSON, an object, with the right
/// `format`. The store judges the rest and its message is shown as-is.
pub fn parse_export_file(text: &str) -> Result<serde_json::Value, String> {
    let doc: serde_json::Value = serde_json::from_str(text)
        .map_err(|_| "That file is not JSON, so it is not a Naru workflow export.".to_string())?;
    let Some(obj) = doc.as_object() else {
        return Err("That file is not a Naru workflow export (expected a JSON object).".into());
    };
    if obj.get("format").and_then(|f| f.as_str()) != Some(EXPORT_FORMAT) {
        return Err(format!(
            "That file is not a Naru workflow export (its \"format\" is not \"{EXPORT_FORMAT}\")."
        ));
    }
    Ok(doc)
}

/// One line per thing the imported graph names that this instance lacks.
pub fn missing_lines(result: &WorkflowImportResult) -> Vec<String> {
    result
        .missing
        .iter()
        .map(|m| {
            format!(
                "{} ({}): {} \"{}\" not found here",
                m.node_title,
                m.kind.as_str(),
                m.what,
                m.reference
            )
        })
        .collect()
}

/// The panel headline: what was created, and under what name.
pub fn import_headline(result: &WorkflowImportResult) -> String {
    let renamed = result
        .renamed_from
        .as_ref()
        .map(|from| format!(" — renamed from \"{from}\""))
        .unwrap_or_default();
    format!("Imported \"{}\" — disabled{renamed}", result.workflow.name)
}

/// Where the save panel opens: Downloads, else the home directory.
fn export_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home {
        Some(h) if h.join("Downloads").is_dir() => h.join("Downloads"),
        Some(h) => h,
        None => PathBuf::from("/"),
    }
}

// --- state -------------------------------------------------------------------

/// The builder's tabs, in tab-row order: id slug, label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Canvas,
    Steps,
    Runs,
    Log,
    History,
}

impl Tab {
    /// The tab row; History is reached from the `⋯` menu, as on the web.
    const ALL: [Tab; 4] = [Tab::Canvas, Tab::Steps, Tab::Runs, Tab::Log];

    pub fn slug(self) -> &'static str {
        match self {
            Tab::Canvas => "canvas",
            Tab::Steps => "last-run",
            Tab::Runs => "recent-runs",
            Tab::Log => "log",
            Tab::History => "history",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Canvas => "Canvas",
            Tab::Steps => "Last run",
            Tab::Runs => "Recent runs",
            Tab::Log => "Log",
            Tab::History => "History",
        }
    }
}

/// What a project list's row shows under its run button.
enum RowRun {
    Starting,
    /// Serve took the run; `record` is its latest read from the db.
    Started {
        run: i64,
        record: Option<WorkflowRun>,
        /// A load has tried to read the run: a record still missing then is
        /// not waited on.
        read: bool,
    },
    Failed(String),
}

impl RowRun {
    fn running(&self) -> bool {
        match self {
            RowRun::Starting => true,
            RowRun::Started { record, read, .. } => match record {
                Some(r) => r.status == WorkflowRunStatus::Running,
                None => !read,
            },
            RowRun::Failed(_) => false,
        }
    }

    /// The row's one line and whether it reads as a failure.
    fn line(&self) -> (String, bool) {
        match self {
            RowRun::Starting => ("running…".to_string(), false),
            RowRun::Started {
                record: None,
                read: true,
                run,
            } => (format!("run {run} started"), false),
            RowRun::Started { record: None, .. } => ("running…".to_string(), false),
            RowRun::Started {
                record: Some(r), ..
            } if r.status == WorkflowRunStatus::Running => ("running…".to_string(), false),
            RowRun::Started {
                record: Some(r), ..
            } => (run_summary(r), r.status == WorkflowRunStatus::Failed),
            RowRun::Failed(e) => (format!("could not run: {e}"), true),
        }
    }
}

/// The History tab: the revisions and what the person has picked.
#[derive(Default)]
struct History {
    /// `None` until the tab's first read answers.
    entries: Option<Result<Vec<RevisionEntry>, String>>,
    /// The revision on show (`None` = the newest).
    selected: Option<i64>,
    /// The revision it is diffed against (`None` = the previous one).
    compare: Option<i64>,
    full: bool,
    confirming: bool,
    restoring: bool,
    note: Option<String>,
    error: Option<String>,
}

/// The import control's state: the last pick's outcome.
#[derive(Default)]
struct Import {
    /// A pick or an import is in flight (from the open panel to the answer).
    busy: bool,
    error: Option<String>,
    result: Option<WorkflowImportResult>,
}

/// A name form: the overview's Add workflow, or a project list's create.
struct AddForm {
    /// The project the workflow is created in; `None` = a global one.
    project: Option<i64>,
    input: Entity<InputState>,
    error: Option<String>,
    busy: bool,
    _subs: Vec<Subscription>,
}

/// One workflow's builder shell. The canvas (stage 2) reads [`Builder::view`],
/// [`Builder::run`], [`Builder::step_status`] and [`Builder::handled`], and
/// after a write of its own calls `Main::reload_workflow`; it reports a
/// failure through `Main::set_workflow_error`.
pub struct Builder {
    id: i64,
    project: Option<i64>,
    /// `None` while loading.
    view: Option<Result<WorkflowView, String>>,
    /// The workflow's runs, newest first.
    runs: Vec<WorkflowRun>,
    tab: Tab,
    /// The run the person opened from Recent runs.
    shown: Option<i64>,
    input: Entity<InputState>,
    starting: bool,
    /// This screen started a run that has not been seen finished (poll fast).
    started_here: bool,
    /// A failed toggle, duplicate or delete.
    error: Option<String>,
    /// The last read's failure, cleared by the next good one.
    read_error: Option<String>,
    /// The run start's failure (`unavailable: <url>: <why>`).
    unavailable: Option<String>,
    delete_armed: bool,
    /// The `⋯` menu is open.
    menu: bool,
    /// Where the menu's keys land (Escape closes it).
    focus: FocusHandle,
    /// The tab History returns to.
    back_tab: Tab,
    /// The name or description being edited in place.
    edit: Option<Edit>,
    log: Vec<WorkflowLogEntry>,
    log_error: Option<String>,
    log_name: Entity<InputState>,
    log_every: bool,
    history: History,
    /// The last export: where it went, or why not.
    export: Option<Result<String, String>>,
    pub(crate) canvas: crate::workflow_canvas::Canvas,
    _subs: Vec<Subscription>,
}

/// Which header field an [`Edit`] is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EditField {
    Name,
    Description,
}

/// The web's `InlineEdit` open: a line box (name) or a text area
/// (description), the failure of its save, and whether a save is in flight.
struct Edit {
    field: EditField,
    line: Option<Entity<InputState>>,
    area: Option<Entity<TextareaState>>,
    error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

impl Edit {
    fn text(&self, cx: &App) -> String {
        match (&self.line, &self.area) {
            (Some(l), _) => l.read(cx).value().to_string(),
            (_, Some(a)) => a.read(cx).value().to_string(),
            _ => String::new(),
        }
    }
}

impl Builder {
    /// The loaded workflow with its nodes and edges, `None` while loading or
    /// when the read failed.
    pub fn view(&self) -> Option<&WorkflowView> {
        self.view.as_ref()?.as_ref().ok()
    }

    /// The run on show: the live one, else the one opened, else the newest.
    pub fn run(&self) -> Option<&WorkflowRun> {
        display_run(&self.runs, self.shown)
    }

    /// Each node's step status in [`Builder::run`], for painting the canvas.
    pub fn step_status(&self) -> HashMap<i64, WorkflowStepStatus> {
        step_status_by_node(self.run())
    }

    /// The nodes of [`Builder::run`] that failed but have a wired failure exit.
    pub fn handled(&self) -> HashSet<i64> {
        handled_failures(self.run(), self.view().map_or(&[], |v| &v.edges))
    }

    /// A built-in is read-only except its on/off switch.
    pub fn read_only(&self) -> bool {
        self.view().is_some_and(|v| v.workflow.builtin)
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    /// The canvas's state (pan, zoom, selection, its error line).
    pub fn canvas(&self) -> &crate::workflow_canvas::Canvas {
        &self.canvas
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn runs(&self) -> &[WorkflowRun] {
        &self.runs
    }

    /// The revision numbers the History tab lists, newest first; empty until
    /// the tab has read them.
    pub fn history_revs(&self) -> Vec<i64> {
        match &self.history.entries {
            Some(Ok(e)) => e.iter().map(|e| e.revision.rev).collect(),
            _ => Vec::new(),
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.read_error.as_deref())
    }

    /// The run start's failure line.
    pub fn unavailable(&self) -> Option<&str> {
        self.unavailable.as_deref()
    }
}

/// What `Main` holds for the Workflows screens.
#[derive(Default)]
pub struct Workflows {
    /// The list the open page shows: every workflow (overview) or the
    /// project's (list). `None` until the first load answers.
    list: Option<Result<Vec<Workflow>, String>>,
    /// Which page `list` belongs to.
    list_page: Option<Page>,
    load_error: Option<String>,
    /// A failed toggle, duplicate or delete on a list page.
    error: Option<String>,
    add: Option<AddForm>,
    /// The workflow whose delete is armed.
    armed: Option<i64>,
    row_runs: HashMap<i64, RowRun>,
    import: Import,
    pub(crate) builder: Option<Builder>,
    polling: bool,
}

impl Workflows {
    /// How many workflows the open list holds; `None` while loading or failed.
    pub fn count(&self) -> Option<usize> {
        self.list.as_ref()?.as_ref().ok().map(Vec::len)
    }

    pub fn list(&self) -> &[Workflow] {
        match &self.list {
            Some(Ok(l)) => l,
            _ => &[],
        }
    }

    /// What the list's error line shows.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.load_error.as_deref())
    }

    pub fn builder(&self) -> Option<&Builder> {
        self.builder.as_ref()
    }

    /// Whether a name form is open, and its failure line.
    pub fn add_form(&self) -> Option<Option<&str>> {
        self.add.as_ref().map(|a| a.error.as_deref())
    }

    /// The workflow whose delete is armed.
    pub fn armed(&self) -> Option<i64> {
        self.armed
    }

    /// The import result panel's headline, while it is shown.
    pub fn import_headline(&self) -> Option<String> {
        self.import.result.as_ref().map(import_headline)
    }

    /// The one line under a list row's run button.
    pub fn row_summary(&self, id: i64) -> Option<String> {
        self.row_runs.get(&id).map(|r| r.line().0)
    }
}

/// Which Workflows page is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Overview,
    List(i64),
    Builder(i64),
}

// --- loading and writes ------------------------------------------------------

/// What the builder's load reads, each part answering on its own.
struct BuilderRead {
    view: Result<WorkflowView, String>,
    runs: Result<Vec<WorkflowRun>, String>,
    log: Option<Result<Vec<WorkflowLogEntry>, String>>,
    revisions: Option<Result<Vec<RevisionEntry>, String>>,
}

impl Main {
    /// The Workflows state.
    pub fn workflows(&self) -> &Workflows {
        &self.workflows
    }

    /// The open builder's state: what the canvas plugs into.
    pub fn workflow_builder(&self) -> Option<&Builder> {
        self.workflows.builder.as_ref()
    }

    /// Reads the open page again (a write of the canvas's own does not
    /// move `Changes`).
    pub fn reload_workflow(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.load_workflows(window, cx);
    }

    /// Shows `message` in the builder's error line.
    pub fn set_workflow_error(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(b) = self.workflows.builder.as_mut() {
            b.error = Some(message);
            cx.notify();
        }
    }

    fn workflows_page(&self) -> Option<Page> {
        let screen = self.screen();
        if let Some(at) = route::library_route(&screen) {
            return (at.tab == "workflows").then_some(Page::Overview);
        }
        Some(match route::workflows_route(&screen)? {
            WorkflowsAt::Overview => Page::Overview,
            WorkflowsAt::List(p) => Page::List(p),
            WorkflowsAt::Builder { id, .. } => Page::Builder(id),
        })
    }

    /// Loads what the open Workflows page shows; nothing off them. The forms
    /// and the builder's inputs are built with a `&mut Window`, which a loader
    /// does not hold, so the read runs on the next turn of the app.
    pub(crate) fn load_workflows(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.workflows_page().is_none() {
            self.workflows.builder = None;
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            this.update_in(cx, |this, window, cx| this.read_workflows(window, cx))
                .ok();
        })
        .detach();
    }

    fn read_workflows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.workflows_page() else {
            self.workflows.builder = None;
            return;
        };
        self.sync_workflows(page, window, cx);
        self.start_workflows_poll(window, cx);
        match page {
            Page::Overview => self.db_call(
                window,
                cx,
                |store| store.list_workflows(None),
                move |this, got, _, cx| {
                    if this.workflows_page() == Some(Page::Overview) {
                        this.workflows_listed(Page::Overview, got);
                        cx.notify();
                    }
                },
            ),
            Page::List(project) => {
                let started: Vec<(i64, i64)> = self
                    .workflows
                    .row_runs
                    .iter()
                    .filter_map(|(w, r)| match r {
                        RowRun::Started { run, .. } => Some((*w, *run)),
                        _ => None,
                    })
                    .collect();
                self.db_call(
                    window,
                    cx,
                    move |store| {
                        let list = store.list_workflows(Some(project))?;
                        let runs: Vec<(i64, i64, Option<WorkflowRun>)> = started
                            .into_iter()
                            .map(|(w, r)| (w, r, store.get_workflow_run(r).ok()))
                            .collect();
                        Ok((list, runs))
                    },
                    move |this, got, _, cx| {
                        if this.workflows_page() != Some(Page::List(project)) {
                            return;
                        }
                        let got = got.map(|(list, runs)| {
                            for (w, run, record) in runs {
                                if let Some(RowRun::Started {
                                    record: slot, read, ..
                                }) = this.workflows.row_runs.get_mut(&w)
                                {
                                    *read = true;
                                    if record.as_ref().map(|r| r.id) == Some(run) {
                                        *slot = record;
                                    }
                                }
                            }
                            list
                        });
                        this.workflows_listed(Page::List(project), got);
                        cx.notify();
                    },
                );
            }
            Page::Builder(id) => {
                let Some(b) = self.workflows.builder.as_ref() else {
                    return;
                };
                let history = b.tab == Tab::History;
                let log = (b.tab == Tab::Log).then(|| {
                    let name = b.log_name.read(cx).value().trim().to_string();
                    (name, b.log_every)
                });
                self.db_call(
                    window,
                    cx,
                    move |store| {
                        let describe = |e| describe(&crate::data::Error::Store(e));
                        Ok(BuilderRead {
                            view: store.get_workflow_view(id).map_err(describe),
                            runs: store.list_workflow_runs(id).map_err(describe),
                            log: log.map(|(name, every)| {
                                let name = (!name.is_empty()).then_some(name);
                                store
                                    .list_workflow_log(
                                        name.as_deref(),
                                        (!every).then_some(id),
                                        LOG_LINES,
                                    )
                                    .map_err(describe)
                            }),
                            revisions: history.then(|| {
                                store
                                    .list_workflow_revisions(id)
                                    .map(|r| revision_entries(&r))
                                    .map_err(describe)
                            }),
                        })
                    },
                    move |this, got, window, cx| {
                        match got {
                            Ok(read) => {
                                this.builder_read(id, read);
                                this.sync_canvas(window, cx);
                            }
                            Err(e) => this.builder_read_failed(id, e),
                        }
                        cx.notify();
                    },
                );
            }
        }
    }

    /// Points the state at the open page: a form that belongs to another one
    /// goes, the project list's create form and the builder are built.
    fn sync_workflows(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let w = &mut self.workflows;
        if w.list_page != Some(page) {
            w.list_page = Some(page);
            w.list = None;
            w.load_error = None;
            w.error = None;
            w.armed = None;
            // The web remounts the list empty: no row keeps an old run line.
            w.row_runs.clear();
            // An import in flight keeps its busy flag; its answer is judged by `page`.
            if !w.import.busy {
                w.import = Import::default();
            }
        }
        match page {
            Page::List(p) => {
                if w.add.as_ref().map(|a| a.project) != Some(Some(p)) {
                    self.open_add(Some(p), window, cx);
                }
            }
            Page::Overview | Page::Builder(_) => {
                if w.add.as_ref().is_some_and(|a| a.project.is_some()) {
                    w.add = None;
                }
            }
        }
        match page {
            Page::Builder(id) => {
                if self.workflows.builder.as_ref().map(|b| b.id) != Some(id) {
                    let mut b = Self::new_builder(id, window, cx);
                    b.canvas = crate::workflow_canvas::Canvas::restored(&self.layout, id);
                    self.workflows.builder = Some(b);
                }
            }
            _ => self.workflows.builder = None,
        }
        if let Some(b) = self.workflows.builder.as_mut()
            && let Some(WorkflowsAt::Builder { project, .. }) =
                route::workflows_route(&self.layout.screen)
        {
            b.project = project;
        }
    }

    fn new_builder(id: i64, window: &mut Window, cx: &mut Context<Self>) -> Builder {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("run input (optional)"));
        let log_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("log name (blank = every log)"));
        let subs = vec![
            cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe_in(&log_name, window, |this, _, e: &InputEvent, window, cx| {
                let on_log = this
                    .workflows
                    .builder
                    .as_ref()
                    .is_some_and(|b| b.tab == Tab::Log);
                if matches!(e, InputEvent::Change) && on_log {
                    this.load_workflows(window, cx);
                }
            }),
        ];
        Builder {
            id,
            project: None,
            view: None,
            runs: Vec::new(),
            tab: Tab::Canvas,
            shown: None,
            input,
            starting: false,
            started_here: false,
            error: None,
            read_error: None,
            unavailable: None,
            delete_armed: false,
            menu: false,
            focus: cx.focus_handle(),
            back_tab: Tab::Canvas,
            edit: None,
            log: Vec::new(),
            log_error: None,
            log_name,
            log_every: false,
            history: History::default(),
            export: None,
            canvas: crate::workflow_canvas::Canvas::default(),
            _subs: subs,
        }
    }

    fn workflows_listed(&mut self, page: Page, got: Result<Vec<Workflow>, String>) {
        let w = &mut self.workflows;
        if w.list_page != Some(page) {
            return;
        }
        // A failed read keeps the list already loaded, and says so.
        match got {
            Ok(list) => {
                w.load_error = None;
                w.list = Some(Ok(list));
            }
            Err(e) => {
                w.load_error = Some(match w.list {
                    Some(Ok(_)) => format!("Could not reload workflows: {e}"),
                    _ => format!("Could not load workflows: {e}"),
                });
                if w.list.is_none() {
                    w.list = Some(Err(e));
                }
            }
        }
        // A deleted workflow's armed delete goes with it.
        let ids: Vec<i64> = w.list().iter().map(|x| x.id).collect();
        if w.armed.is_some_and(|id| !ids.contains(&id)) {
            w.armed = None;
        }
    }

    /// The data-thread call itself failed (the store would not open).
    fn builder_read_failed(&mut self, id: i64, e: String) {
        let Some(b) = self.workflows.builder.as_mut().filter(|b| b.id == id) else {
            return;
        };
        if b.view.is_none() {
            b.view = Some(Err(e));
        } else {
            b.read_error = Some(format!("Could not reload: {e}"));
        }
    }

    fn builder_read(&mut self, id: i64, read: BuilderRead) {
        let Some(b) = self.workflows.builder.as_mut().filter(|b| b.id == id) else {
            return;
        };
        // What a failed read says is kept apart from a write's failure, so a
        // later good read clears its own line only.
        let mut failed = None;
        match read.view {
            Ok(view) => b.view = Some(Ok(view)),
            // A failed read keeps the graph already loaded.
            Err(e) if b.view().is_some() => failed = Some(format!("Could not reload: {e}")),
            Err(e) => b.view = Some(Err(e)),
        }
        match read.runs {
            Ok(runs) => b.runs = runs,
            Err(e) => failed = Some(format!("Could not reload runs: {e}")),
        }
        if let Some(log) = read.log {
            match log {
                Ok(lines) => {
                    b.log = lines;
                    b.log_error = None;
                }
                Err(e) => b.log_error = Some(e),
            }
        }
        if let Some(revisions) = read.revisions {
            match revisions {
                Ok(entries) => b.history.entries = Some(Ok(entries)),
                // A failed read keeps the revisions already loaded.
                Err(e) if !matches!(b.history.entries, Some(Ok(_))) => {
                    b.history.entries = Some(Err(e))
                }
                Err(e) => failed = Some(format!("Could not reload revisions: {e}")),
            }
        }
        b.read_error = failed;
        // A run this screen started and has seen end is no longer waited on.
        if b.started_here && !b.starting && running_run_id(&b.runs).is_none() {
            b.started_here = false;
        }
    }

    /// One poller per visit: re-reads the page every [`run_poll_ms`] until a
    /// Workflows page is no longer open.
    fn start_workflows_poll(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.workflows.polling {
            return;
        }
        self.workflows.polling = true;
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(ms) = this.update(cx, |this, _| {
                    let b = this.workflows.builder.as_ref();
                    let rows = this.workflows.row_runs.values().any(RowRun::running);
                    run_poll_ms(
                        rows || b.is_some_and(|b| b.started_here),
                        b.and_then(|b| running_run_id(&b.runs)),
                    )
                }) else {
                    break;
                };
                executor.timer(Duration::from_millis(ms)).await;
                let on = this.update_in(cx, |this, window, cx| {
                    if this.workflows_page().is_none() {
                        this.workflows.polling = false;
                        return false;
                    }
                    this.load_workflows(window, cx);
                    true
                });
                if !matches!(on, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // --- the name forms ---

    /// Opens the name form: the overview's Add workflow (`None`) or a project
    /// list's create (`Some(project)`); Enter saves.
    fn open_add(&mut self, project: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("new workflow name"));
        let subs = vec![
            cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.save_add(window, cx);
                }
                cx.notify();
            }),
        ];
        if project.is_none() {
            input.update(cx, |i, cx| i.focus(window, cx));
        }
        self.workflows.add = Some(AddForm {
            project,
            input,
            error: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_add(&mut self, cx: &mut Context<Self>) {
        self.workflows.add = None;
        cx.notify();
    }

    /// Creates the workflow through `Store` and opens its builder; a failure
    /// (a duplicate name is `conflict`) shows under the form.
    fn save_add(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(a) = self.workflows.add.as_mut() else {
            return;
        };
        let Some(name) = valid_workflow_name(a.input.read(cx).value().as_ref()) else {
            return;
        };
        if a.busy {
            return;
        }
        a.busy = true;
        a.error = None;
        let project = a.project;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| store.create_workflow(project, &name, None),
            move |this, made, window, cx| {
                match made {
                    Ok(w) => {
                        this.workflows.add = None;
                        this.open(route::workflow_route(project, w.id), window, cx);
                    }
                    Err(e) => {
                        if let Some(a) = this.workflows.add.as_mut() {
                            a.busy = false;
                            a.error = Some(e);
                        }
                        this.load_workflows(window, cx);
                    }
                }
                cx.notify();
            },
        );
    }

    // --- writes on a workflow ---

    /// `Store::update_workflow` with `enabled` flipped; a failure shows on the
    /// page it was made from.
    fn toggle_workflow(&mut self, id: i64, enabled: bool, window: &Window, cx: &mut Context<Self>) {
        self.db_call(
            window,
            cx,
            move |store| {
                store.update_workflow(
                    id,
                    WorkflowPatch {
                        enabled: Some(!enabled),
                        ..WorkflowPatch::default()
                    },
                )
            },
            move |this, done, window, cx| {
                this.workflow_failed(id, done.err(), cx);
                this.load_workflows(window, cx);
                cx.notify();
            },
        );
    }

    /// `Store::duplicate_workflow` (a disabled copy), then opens the copy.
    fn duplicate_workflow(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.db_call(
            window,
            cx,
            move |store| store.duplicate_workflow(id, None),
            move |this, done, window, cx| match done {
                Ok(v) => {
                    this.workflow_failed(id, None, cx);
                    this.open(
                        route::workflow_route(v.workflow.project_id, v.workflow.id),
                        window,
                        cx,
                    );
                }
                Err(e) => {
                    this.workflow_failed(id, Some(e), cx);
                    cx.notify();
                }
            },
        );
    }

    /// `Store::delete_workflow`, then back to the list it was on.
    fn delete_workflow(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        self.workflows.armed = None;
        if let Some(b) = self.workflows.builder.as_mut() {
            b.delete_armed = false;
        }
        self.db_call(
            window,
            cx,
            move |store| store.delete_workflow(id).map(|v| v.workflow.project_id),
            move |this, done, window, cx| match done {
                Ok(project) => {
                    this.workflows.row_runs.remove(&id);
                    if this.workflows.builder.as_ref().map(|b| b.id) == Some(id) {
                        this.open(route::workflows_list_route(project), window, cx);
                    } else {
                        this.workflow_failed(id, None, cx);
                        this.load_workflows(window, cx);
                    }
                }
                Err(e) => {
                    this.workflow_failed(id, Some(e), cx);
                    cx.notify();
                }
            },
        );
    }

    /// Records (or clears) the error of a write on workflow `id`: the open
    /// builder's own line, or the list's.
    fn workflow_failed(&mut self, id: i64, error: Option<String>, cx: &mut Context<Self>) {
        match self.workflows.builder.as_mut().filter(|b| b.id == id) {
            Some(b) => b.error = error,
            None => self.workflows.error = error,
        }
        cx.notify();
    }

    // --- running ---

    /// `POST /api/workflows/{id}/run` on serve with `detach`: serve creates the
    /// run and a detached job owns it. Answers the run's id.
    fn post_run(cx: &mut Context<Self>, id: i64, input: String) -> gpui::Task<Result<i64, String>> {
        let body = json!({ "input": input, "detach": true });
        cx.background_spawn(async move {
            let base = crate::serve::base_url();
            crate::guard::check_serve(&base)?;
            let started = Serve::new(&base).post(&format!("/api/workflows/{id}/run"), &body)?;
            started["run_id"]
                .as_i64()
                .ok_or_else(|| format!("{base}: the answer has no run_id"))
        })
    }

    /// The builder's ▶ Run.
    fn run_builder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_mut() else {
            return;
        };
        if b.starting || running_run_id(&b.runs).is_some() {
            return;
        }
        let (id, input) = (b.id, b.input.read(cx).value().to_string());
        b.starting = true;
        b.error = None;
        b.unavailable = None;
        cx.notify();
        let task = Self::post_run(cx, id, input);
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, move |this, window, cx| {
                if let Some(b) = this.workflows.builder.as_mut().filter(|b| b.id == id) {
                    b.starting = false;
                    match done {
                        Ok(run) => {
                            b.started_here = true;
                            b.shown = Some(run);
                        }
                        Err(e) => b.unavailable = Some(format!("unavailable: {e}")),
                    }
                }
                this.load_workflows(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A project list row's run.
    fn run_row(&mut self, id: i64, window: &Window, cx: &mut Context<Self>) {
        if self
            .workflows
            .row_runs
            .get(&id)
            .is_some_and(RowRun::running)
        {
            return;
        }
        self.workflows.row_runs.insert(id, RowRun::Starting);
        cx.notify();
        let task = Self::post_run(cx, id, String::new());
        cx.spawn_in(window, async move |this, cx| {
            let done = task.await;
            this.update_in(cx, move |this, window, cx| {
                this.workflows.row_runs.insert(
                    id,
                    match done {
                        Ok(run) => RowRun::Started {
                            run,
                            record: None,
                            read: false,
                        },
                        Err(e) => RowRun::Failed(format!("unavailable: {e}")),
                    },
                );
                this.load_workflows(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_tab(&mut self, tab: Tab, window: &Window, cx: &mut Context<Self>) {
        if let Some(b) = self.workflows.builder.as_mut() {
            b.tab = tab;
            cx.notify();
        }
        if tab == Tab::Log || tab == Tab::History {
            self.load_workflows(window, cx);
        }
    }

    /// The `⋯` menu: opens (focus on it, for Escape) or closes. Closing
    /// disarms an armed delete.
    fn toggle_menu(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.workflows.builder.as_mut() {
            b.menu = open;
            if open {
                window.focus(&b.focus, cx);
            } else {
                b.delete_armed = false;
            }
            cx.notify();
        }
    }

    /// The menu's History item: opens the history over the tab row, or
    /// returns to the tab it came from.
    fn toggle_wf_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_mut() else {
            return;
        };
        if b.tab == Tab::History {
            let back = b.back_tab;
            self.set_tab(back, window, cx);
        } else {
            b.back_tab = b.tab;
            self.set_tab(Tab::History, window, cx);
        }
    }

    /// Opens the inline edit on the name or description, focused.
    fn begin_edit(&mut self, field: EditField, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_ref() else {
            return;
        };
        // An open edit keeps its draft until it is saved or cancelled.
        if b.edit.is_some() {
            return;
        }
        let Some(wf) = b.view().map(|v| &v.workflow).filter(|w| !w.builtin) else {
            return;
        };
        let (line, area, subs) = match field {
            EditField::Name => {
                let i = cx.new(|cx| InputState::new(window, cx).default_value(wf.name.clone()));
                i.update(cx, |i, cx| i.focus(window, cx));
                let subs = vec![cx.subscribe_in(&i, window, Self::edit_event)];
                (Some(i), None, subs)
            }
            EditField::Description => {
                let a = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .auto_grow(2, 8)
                        .default_value(wf.description.clone().unwrap_or_default())
                });
                a.update(cx, |a, cx| a.focus(window, cx));
                let subs = vec![cx.subscribe_in(&a, window, Self::edit_event)];
                (None, Some(a), subs)
            }
        };
        if let Some(b) = self.workflows.builder.as_mut() {
            b.edit = Some(Edit {
                field,
                line,
                area,
                error: None,
                saving: false,
                _subs: subs,
            });
        }
        cx.notify();
    }

    /// Enter saves the name (the description's Enter is a new line); the key
    /// box owns Escape.
    fn edit_event(
        &mut self,
        _: &Entity<impl gpui::EventEmitter<InputEvent>>,
        e: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .workflows
            .builder
            .as_ref()
            .and_then(|b| b.edit.as_ref())
            .is_some_and(|e| e.field == EditField::Name);
        if name && matches!(e, InputEvent::PressEnter { .. }) {
            self.save_edit(window, cx);
        }
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(b) = self.workflows.builder.as_mut() {
            b.edit = None;
            cx.notify();
        }
    }

    /// `Store::update_workflow` with the edited `name` or `description` (an
    /// emptied description clears it); a failure stays under the box. An
    /// unchanged value just closes it.
    fn save_edit(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_mut() else {
            return;
        };
        let (id, Some(edit), Some(view)) = (b.id, b.edit.as_mut(), b.view.as_ref()) else {
            return;
        };
        let Ok(view) = view else {
            return;
        };
        if edit.saving {
            return;
        }
        let text = edit.text(cx);
        let mut patch = WorkflowPatch::default();
        match edit.field {
            EditField::Name => {
                if text == view.workflow.name {
                    b.edit = None;
                    cx.notify();
                    return;
                }
                patch.name = Some(text);
            }
            EditField::Description => {
                if text == view.workflow.description.clone().unwrap_or_default() {
                    b.edit = None;
                    cx.notify();
                    return;
                }
                patch.description = Some((!text.is_empty()).then_some(text));
            }
        }
        edit.saving = true;
        edit.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| store.update_workflow(id, patch),
            move |this, done, window, cx| {
                if let Some(b) = this.workflows.builder.as_mut().filter(|b| b.id == id) {
                    match done {
                        Ok(_) => b.edit = None,
                        Err(e) => {
                            if let Some(edit) = b.edit.as_mut() {
                                edit.saving = false;
                                edit.error = Some(e);
                            }
                        }
                    }
                }
                this.load_workflows(window, cx);
                cx.notify();
            },
        );
    }

    // --- history ---

    /// Picks a revision on the History tab; the compare, confirm, note and
    /// error of the one before go.
    fn pick_revision(&mut self, rev: i64, cx: &mut Context<Self>) {
        if let Some(b) = self.workflows.builder.as_mut() {
            let h = &mut b.history;
            h.selected = Some(rev);
            h.compare = None;
            h.confirming = false;
            h.error = None;
            h.note = None;
            cx.notify();
        }
    }

    /// `Store::restore_workflow_revision`: the graph goes back as a new
    /// `restore of N` revision. Refused on the newest revision and on a
    /// built-in.
    fn restore_revision(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_mut() else {
            return;
        };
        let Some(Ok(entries)) = b.history.entries.as_ref() else {
            return;
        };
        let newest = entries.first().map(|e| e.revision.rev);
        let rev = b.history.selected.or(newest);
        let total = entries.len();
        let Some(rev) = rev else {
            return;
        };
        if b.history.restoring || b.read_only() || Some(rev) == newest {
            return;
        }
        let id = b.id;
        b.history.restoring = true;
        b.history.error = None;
        cx.notify();
        self.db_call(
            window,
            cx,
            move |store| store.restore_workflow_revision(id, rev).map(drop),
            move |this, done, window, cx| {
                if let Some(b) = this.workflows.builder.as_mut().filter(|b| b.id == id) {
                    let h = &mut b.history;
                    h.restoring = false;
                    match done {
                        Ok(()) => {
                            h.confirming = false;
                            h.selected = None;
                            h.compare = None;
                            h.note = Some(format!("Restored #{rev} as #{}", total + 1));
                        }
                        Err(e) => h.error = Some(e),
                    }
                }
                this.load_workflows(window, cx);
                cx.notify();
            },
        );
    }

    // --- export and import ---

    /// The builder's `export`: the native save panel, then the file.
    fn export_workflow_file(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(b) = self.workflows.builder.as_ref() else {
            return;
        };
        let Some(view) = b.view() else {
            return;
        };
        let (id, name) = (b.id, export_file_name(&view.workflow.name));
        let picked = cx.prompt_for_new_path(&export_dir(), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.export_to(id, path, window, cx))
                .ok();
        })
        .detach();
    }

    /// `Store::export_workflow` written to `path` as pretty JSON; the
    /// serialising and the write run off the UI thread.
    fn export_to(&mut self, id: i64, path: PathBuf, window: &Window, cx: &mut Context<Self>) {
        self.db_call(
            window,
            cx,
            move |store| store.export_workflow(id),
            move |_, got, window, cx| {
                let write = got.map(|doc| {
                    let shown = path.display().to_string();
                    cx.background_spawn(async move {
                        let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
                        std::fs::write(&path, text).map_err(|e| format!("{shown}: {e}"))?;
                        Ok(format!("Exported to {shown}"))
                    })
                });
                cx.spawn_in(window, async move |this, cx| {
                    let status = match write {
                        Ok(task) => task.await,
                        Err(e) => Err(e),
                    };
                    this.update(cx, |this, cx| {
                        if let Some(b) = this.workflows.builder.as_mut().filter(|b| b.id == id) {
                            b.export = Some(status);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            },
        );
    }

    /// `import…`: the native open panel (one file), then [`Main::import_from`].
    /// `project` binds the workflow to a project list's project. The control
    /// is busy from the click to the answer.
    fn import_workflow_file(
        &mut self,
        project: Option<i64>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.workflows.import.busy {
            return;
        }
        self.workflows.import = Import {
            busy: true,
            ..Import::default()
        };
        cx.notify();
        let page = self.workflows_page();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import workflow".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(e)) => {
                    this.update(cx, |this, cx| {
                        this.workflows.import.busy = false;
                        this.workflows.import.error =
                            Some(format!("Could not open the panel: {e}"));
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            this.update_in(cx, |this, window, cx| match path {
                Some(path) => this.import_from(project, page, path, window, cx),
                None => {
                    this.workflows.import.busy = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Reads (off the UI thread), checks and imports the export file at
    /// `path`, picked on `page` (`Store::import_workflow`: disabled, renamed on a clash); the
    /// result panel stays until dismissed, a failure shows inline.
    fn import_from(
        &mut self,
        project: Option<i64>,
        page: Option<Page>,
        path: PathBuf,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.workflows.import = Import {
            busy: true,
            ..Import::default()
        };
        cx.notify();
        let read = cx.background_spawn(async move {
            std::fs::read_to_string(&path)
                .map_err(|e| format!("{}: {e}", path.display()))
                .and_then(|text| parse_export_file(&text))
        });
        cx.spawn_in(window, async move |this, cx| {
            let doc = read.await;
            this.update_in(cx, move |this, window, cx| match doc {
                Err(e) => this.import_landed(page, Err(e), window, cx),
                Ok(doc) => this.db_call(
                    window,
                    cx,
                    move |store| store.import_workflow(&doc, project),
                    move |this, done, window, cx| this.import_landed(page, done, window, cx),
                ),
            })
            .ok();
        })
        .detach();
    }

    /// An import's answer: shown when its page is still open, else dropped.
    fn import_landed(
        &mut self,
        page: Option<Page>,
        got: Result<WorkflowImportResult, String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.workflows.import = if self.workflows_page() != page {
            Import::default()
        } else {
            match got {
                Ok(result) => Import {
                    result: Some(result),
                    ..Import::default()
                },
                Err(error) => Import {
                    error: Some(error),
                    ..Import::default()
                },
            }
        };
        self.load_workflows(window, cx);
        cx.notify();
    }
}

// --- rendering ---------------------------------------------------------------

/// A Workflows screen of the shell (the global overview, a global builder, a
/// project's list or builder), or `None` on any other route.
pub fn render(main: &WeakEntity<Main>, state: &Main, cx: &App) -> Option<AnyElement> {
    let screen = state.screen();
    let at = route::workflows_route(&screen)?;
    let body = match at {
        WorkflowsAt::Overview => overview(main, state, cx),
        WorkflowsAt::List(p) => project_list(main, state, p, cx),
        WorkflowsAt::Builder { .. } => builder(main, state, cx),
    };
    Some(
        div()
            .id("workflows-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(body)
            .into_any_element(),
    )
}

/// The overview table (also the Library's Workflows tab).
pub fn overview(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let w = &state.workflows;
    let projects = state.project_list();
    let theme = cx.theme();
    let (border, danger) = (theme.border, theme.danger);
    let now = now_secs();
    let head =
        |id: &str, text: &str, width: f32| label(id, text.to_string()).w(px(width)).flex_none();
    let rows = w.list().iter().map(|wf| {
        let id = wf.id;
        let base = format!("workflows-row-{id}");
        let open = route::workflow_route(wf.project_id, id);
        let failed = wf.last_run_status == Some(WorkflowRunStatus::Failed);
        let enabled = wf.enabled;
        div()
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .border_t_1()
            .border_color(border)
            .child(
                group(&base, &wf.name)
                    .flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .w(px(260.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                button(format!("{base}-name"), &wf.name, false, true, cx).on_click(
                                    act(main, move |m, window, cx| {
                                        m.open(open.clone(), window, cx)
                                    }),
                                ),
                            )
                            .children(
                                wf.builtin
                                    .then(|| label(&format!("{base}-builtin"), "built-in".into())),
                            ),
                    )
                    .child(
                        label(&format!("{base}-project"), project_label(wf, projects))
                            .w(px(140.))
                            .flex_none(),
                    )
                    .child(
                        div().w(px(60.)).flex_none().child(
                            switch(&format!("{base}-enabled"), "On", wf.enabled, cx)
                                .on_click(act(main, move |m, window, cx| {
                                    m.toggle_workflow(id, enabled, window, cx)
                                })),
                        ),
                    )
                    .child(
                        label(&format!("{base}-last-run"), last_run_label(wf, now))
                            .w(px(170.))
                            .flex_none()
                            .when(failed, |d| d.text_color(danger)),
                    )
                    .child(
                        label(&format!("{base}-last-failure"), last_failure_label(wf, now))
                            .w(px(100.))
                            .flex_none(),
                    )
                    .child(
                        label(&format!("{base}-next-run"), next_run_label(wf, now))
                            .w(px(90.))
                            .flex_none(),
                    ),
            )
    });
    let table = match &w.list {
        None => muted("Loading…", cx).into_any_element(),
        Some(Err(_)) => div().into_any_element(),
        Some(Ok(l)) if l.is_empty() => label("workflows-empty", "No workflows yet.".into())
            .text_color(theme.muted_foreground)
            .into_any_element(),
        Some(Ok(_)) => div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .pb_1()
                    .text_color(theme.muted_foreground)
                    .child(head("workflows-head-name", "Workflow", 260.))
                    .child(head("workflows-head-project", "Project", 140.))
                    .child(head("workflows-head-enabled", "On", 60.))
                    .child(head("workflows-head-last-run", "Last run", 170.))
                    .child(head("workflows-head-last-failure", "Last failure", 100.))
                    .child(head("workflows-head-next-run", "Next run", 90.)),
            )
            .children(rows)
            .into_any_element(),
    };
    let add = w.add.as_ref().filter(|a| a.project.is_none());
    group("workflows", "Workflows")
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .gap_2()
                .children(add.is_none().then(|| {
                    button("workflows-add".to_string(), "Add workflow", false, true, cx)
                        .on_click(act(main, |m, window, cx| m.open_add(None, window, cx)))
                }))
                .child(import_button(main, w, None, cx)),
        )
        .children(import_panel(main, w, cx))
        .children(add.map(|a| name_form(main, a, "workflows-add", true, cx)))
        .child(muted(
            "Every workflow across all projects. A workflow that is on fires from its trigger \
             (a time one runs on the server's timer); off, it only runs when asked.",
            cx,
        ))
        .when_some(w.error().map(String::from), |d, e| {
            d.child(error_label("workflows-error", e, cx))
        })
        .child(table)
        .into_any_element()
}

/// The name form: `<base>-input`, `-save`, `-cancel` (when `cancel`), `-error`.
fn name_form(
    main: &WeakEntity<Main>,
    a: &AddForm,
    base: &str,
    cancel: bool,
    cx: &App,
) -> AnyElement {
    let savable = valid_workflow_name(a.input.read(cx).value().as_ref()).is_some() && !a.busy;
    let escape = main.clone();
    div()
        .key_context("WorkflowAdd")
        .capture_action(move |_: &Escape, _, cx| {
            if cancel {
                escape.update(cx, |m, cx| m.close_add(cx)).ok();
                cx.stop_propagation();
            }
        })
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    // `input`: `--surface-field` fill on the theme's `--ring` edge.
                    div()
                        .debug_selector({
                            let id = format!("{base}-input");
                            move || id
                        })
                        .w(px(320.))
                        .child(
                            Input::new(&a.input)
                                .accessibility_id(format!("{base}-input"))
                                .aria_label("New workflow name")
                                .bg(theme::palette(cx).surface_field),
                        ),
                )
                .child(
                    button(format!("{base}-save"), "create", false, savable, cx)
                        .on_click(act(main, |m, window, cx| m.save_add(window, cx))),
                )
                .children(cancel.then(|| {
                    button(format!("{base}-cancel"), "cancel", false, true, cx)
                        .on_click(act(main, |m, _, cx| m.close_add(cx)))
                })),
        )
        .children(
            a.error
                .clone()
                .map(|e| error_label(&format!("{base}-error"), e, cx)),
        )
        .into_any_element()
}

/// A project's workflows: trigger, run, toggle, duplicate, delete.
fn project_list(main: &WeakEntity<Main>, state: &Main, project: i64, cx: &App) -> AnyElement {
    let w = &state.workflows;
    let theme = cx.theme();
    let (muted_color, bad) = (theme.muted_foreground, theme.danger);
    let p = theme::palette(cx).clone();
    let now = now_secs();
    let list = match &w.list {
        None => muted("Loading…", cx).into_any_element(),
        Some(Err(_)) => div().into_any_element(),
        Some(Ok(l)) if l.is_empty() => label("workflows-empty", "No workflows yet.".into())
            .text_color(muted_color)
            .into_any_element(),
        Some(Ok(l)) => div()
            .flex()
            .flex_col()
            .gap_2()
            .children(l.iter().map(|wf| {
                let id = wf.id;
                let base = format!("workflows-item-{id}");
                let open = route::workflow_route(Some(project), id);
                let row_run = w.row_runs.get(&id);
                let running = row_run.is_some_and(RowRun::running);
                let delete: AnyElement = if wf.builtin {
                    div().into_any_element()
                } else if w.armed == Some(id) {
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            danger(
                                format!("{base}-delete-confirm"),
                                "Delete this workflow? Confirm",
                                cx,
                            )
                            .on_click(act(main, move |m, window, cx| {
                                m.delete_workflow(id, window, cx)
                            })),
                        )
                        .child(
                            button(format!("{base}-delete-cancel"), "Cancel", false, true, cx)
                                .on_click(act(main, |m, _, cx| {
                                    m.workflows.armed = None;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                } else {
                    danger(format!("{base}-delete"), "delete", cx)
                        .on_click(act(main, move |m, _, cx| {
                            m.workflows.armed = Some(id);
                            cx.notify();
                        }))
                        .into_any_element()
                };
                // `.card-list li.workflow-row`: a borderless `--surface` card
                // (r-md, .5rem .75rem; hover `--border-bright` + a 10px glow),
                // one row: the title block grows, the actions sit right.
                let (hover_edge, hover_glow) = (p.border_bright, glow(p.cyan.opacity(0.1), 10.));
                let title = tagged(format!("{base}-name"), wf.name.clone())
                    .text_color(p.cyan)
                    .font_weight(theme::tokens::WEIGHT_HEADING)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child(wf.name.clone())
                    .on_click(act(main, move |m, window, cx| {
                        m.open(open.clone(), window, cx)
                    }));
                group(&base, &wf.name)
                    .px(theme::tokens::SPACE_0_75)
                    .py(theme::tokens::SPACE_0_5)
                    .flex()
                    .items_center()
                    .gap(theme::tokens::SPACE_1)
                    .rounded(theme::tokens::RADIUS_MD)
                    // Opaque, as the artifact cards: the hover glow sits under it.
                    .bg(p.bg.blend(p.surface))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .hover(move |s| s.border_color(hover_edge).shadow(vec![hover_glow]))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(theme::tokens::SPACE_0_25)
                                    .child(title)
                                    .children(wf.builtin.then(|| {
                                        badge(
                                            label(&format!("{base}-builtin"), "built-in".into()),
                                            cx,
                                        )
                                    }))
                                    .children((!wf.enabled).then(|| {
                                        tagged(format!("{base}-disabled"), "disabled")
                                            .role(gpui::Role::Label)
                                            .text_color(muted_color)
                                            .child("· disabled")
                                    })),
                            )
                            .children(wf.description.clone().filter(|d| !d.is_empty()).map(|d| {
                                label(&format!("{base}-description"), first_line(&d))
                                    .mt(px(2.4))
                                    .text_color(muted_color)
                            }))
                            .child(
                                label(
                                    &format!("{base}-trigger"),
                                    format!(
                                        "{} · updated {}",
                                        trigger_label(wf),
                                        time_ago(&wf.updated_at, now)
                                    ),
                                )
                                .text_size(theme::tokens::TEXT_XS)
                                .text_color(muted_color),
                            )
                            .children(row_run.map(|r| {
                                let (line, failed) = r.line();
                                let l = label(&format!("{base}-summary"), line)
                                    .text_size(theme::tokens::TEXT_XS);
                                if failed {
                                    l.text_color(bad)
                                } else {
                                    l.text_color(muted_color)
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(theme::tokens::SPACE_0_5)
                            .child(
                                run_pill(format!("{base}-run"), !running, cx)
                                    .on_click(act(main, move |m, window, cx| {
                                        m.run_row(id, window, cx)
                                    })),
                            )
                            .child(
                                button(format!("{base}-toggle"), toggle_label(wf), false, true, cx)
                                    .on_click(act(main, {
                                        let enabled = wf.enabled;
                                        move |m, window, cx| {
                                            m.toggle_workflow(id, enabled, window, cx)
                                        }
                                    })),
                            )
                            .child(
                                button(
                                    format!("{base}-duplicate"),
                                    duplicate_label(wf),
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(act(main, move |m, window, cx| {
                                    m.duplicate_workflow(id, window, cx)
                                })),
                            )
                            .child(delete),
                    )
            }))
            .into_any_element(),
    };
    group("workflows-list", "Workflows")
        .flex()
        .flex_col()
        .gap_2()
        .children(
            w.add
                .as_ref()
                .filter(|a| a.project == Some(project))
                .map(|a| name_form(main, a, "workflows-create", false, cx)),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(import_button(main, w, Some(project), cx)),
        )
        .children(import_panel(main, w, cx))
        .when_some(w.error().map(String::from), |d, e| {
            d.child(error_label("workflows-error", e, cx))
        })
        .child(list)
        .into_any_element()
}

/// A `0 0 <blur>px <color>` glow.
fn glow(color: gpui::Hsla, blur: f32) -> gpui::BoxShadow {
    let mut s = gpui::BoxShadow::new(px(0.), px(0.), color);
    s.blur_radius = px(blur);
    s
}

/// `button.danger`: `--red` text on a red .1 fill; hover .18 with a 12px red
/// .25 glow; otherwise [`theme::button`]'s padding, radius and type. Built on
/// the disabled base, which carries no hover (GPUI allows one per element).
pub(crate) fn danger(id: String, label: &str, cx: &App) -> gpui::Stateful<Div> {
    let red = theme::palette(cx).red;
    theme::button(tagged(id, label.to_string()), false, false, cx)
        .flex_none()
        .bg(red.opacity(0.1))
        .text_color(red)
        .hover(move |s| {
            s.bg(red.opacity(0.18))
                .shadow(vec![glow(red.opacity(0.25), 12.)])
        })
        .child(label.to_string())
}

/// `.workflow-run-btn`: a `--wf-run` pill with `--text-h` text and a play
/// glyph; disabled (a row run in flight) it is the muted disabled button. The
/// accessibility label stays `run`.
fn run_pill(id: String, enabled: bool, cx: &App) -> gpui::Stateful<Div> {
    let p = theme::palette(cx);
    let (fill, hover) = (p.wf.run, p.wf.run.opacity(0.85));
    // The disabled base when enabled too: it has no hover to clash with this one.
    theme::button(tagged(id, "run"), false, false, cx)
        .flex_none()
        .gap(theme::tokens::SPACE_0_35)
        .rounded(theme::tokens::RADIUS_PILL)
        .when(enabled, |d| {
            d.bg(fill)
                .text_color(p.text_h)
                .hover(move |s| s.bg(hover).shadow(vec![glow(fill.opacity(0.35), 12.)]))
        })
        .child(crate::icons::Glyph::WfPlay.icon(12.))
        .child("run")
}

/// `.library-badge`: a .65rem `--amber` pill on `--surface-raised`.
fn badge(el: gpui::Stateful<Div>, cx: &App) -> gpui::Stateful<Div> {
    let p = theme::palette(cx);
    el.px(px(6.4))
        .rounded(theme::tokens::RADIUS_PILL)
        .bg(p.surface_raised)
        .text_color(p.amber)
        .text_size(px(10.4))
}

/// `workflowBuiltin.ts::duplicateLabel`.
fn duplicate_label(w: &Workflow) -> &'static str {
    if w.builtin {
        "Duplicate to customise"
    } else {
        "duplicate"
    }
}

/// A description cut to its first line.
fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").to_string()
}

/// The builder shell: header, tab row and the open tab.
fn builder(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    let Some(b) = state.workflows.builder.as_ref() else {
        return muted("Loading…", cx).into_any_element();
    };
    let theme = cx.theme();
    let (border, accent, hot, muted_color) = (
        theme.border,
        theme.primary,
        theme.list_active,
        theme.muted_foreground,
    );
    let back = route::workflows_list_route(b.project);
    // The web's `.workflow-back`: the arrow alone, titled; the accessible
    // label stays `← workflows`.
    let back_button = theme::button(
        crate::panels::tip(
            tagged("wf-back".to_string(), "← workflows"),
            "Back to workflows",
        ),
        false,
        true,
        cx,
    )
    .flex_none()
    .child("←")
    .on_click(act(main, move |m, window, cx| {
        m.open(back.clone(), window, cx)
    }));
    let view = match &b.view {
        None => return muted("Loading…", cx).into_any_element(),
        Some(Err(e)) => {
            let missing = e.starts_with("not_found");
            return group("wf-page", "Workflow")
                .flex()
                .flex_col()
                .gap_2()
                .child(back_button)
                .child(if missing {
                    error_label("wf-missing", format!("No workflow {}.", b.id), cx)
                } else {
                    error_label("wf-error", e.clone(), cx)
                })
                .into_any_element();
        }
        Some(Ok(v)) => v,
    };
    let wf = &view.workflow;
    let id = b.id;
    let running = running_run_id(&b.runs).is_some();
    let busy = b.starting || running;
    let enabled = wf.enabled;
    // The web's `ConfirmDelete` inside the menu.
    let delete: Option<AnyElement> = if wf.builtin {
        None
    } else if b.delete_armed {
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    label(
                        "wf-delete-message",
                        format!(
                            "Deletes this workflow with its {} node(s), {} edge(s) and its run \
                             history. Entries it wrote to logs are kept.",
                            view.nodes.len(),
                            view.edges.len()
                        ),
                    )
                    .max_w(px(260.))
                    .text_color(muted_color),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            button("wf-delete-confirm".to_string(), "Delete", false, true, cx)
                                .text_color(theme.danger)
                                .on_click(act(main, move |m, window, cx| {
                                    m.delete_workflow(id, window, cx)
                                })),
                        )
                        .child(
                            button("wf-delete-cancel".to_string(), "Cancel", false, true, cx)
                                .on_click(act(main, |m, _, cx| {
                                    if let Some(b) = m.workflows.builder.as_mut() {
                                        b.delete_armed = false;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    } else {
        Some(
            menu_item("wf-delete", "delete workflow", false, cx)
                .on_click(act(main, |m, _, cx| {
                    if let Some(b) = m.workflows.builder.as_mut() {
                        b.delete_armed = true;
                    }
                    cx.notify();
                }))
                .into_any_element(),
        )
    };
    let history_open = b.tab == Tab::History;
    let open = b.menu;
    let menu_list = b.menu.then(|| {
        let enabled_tip = if enabled {
            "Enabled: fires from its trigger"
        } else {
            "Disabled: only runs when asked"
        };
        deferred(
            div()
                .absolute()
                .top(px(30.))
                .right_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .min_w(px(180.))
                .p_1()
                .flex()
                .flex_col()
                .gap_1()
                .bg(theme.popover)
                .border_1()
                .border_color(border)
                .rounded(theme.radius)
                .child(
                    crate::panels::tip(
                        menu_item("wf-toggle", toggle_label(wf), false, cx),
                        enabled_tip,
                    )
                    .on_click(act(main, move |m, window, cx| {
                        m.toggle_menu(false, window, cx);
                        m.toggle_workflow(id, enabled, window, cx)
                    })),
                )
                .child(
                    menu_item("wf-history", "History", history_open, cx)
                        .aria_label("Workflow history")
                        .on_click(act(main, |m, window, cx| {
                            m.toggle_menu(false, window, cx);
                            m.toggle_wf_history(window, cx)
                        })),
                )
                .child(
                    menu_item("wf-duplicate", duplicate_label(wf), false, cx).on_click(act(
                        main,
                        move |m, window, cx| {
                            m.toggle_menu(false, window, cx);
                            m.duplicate_workflow(id, window, cx)
                        },
                    )),
                )
                .child(menu_item("wf-export", "export", false, cx).on_click(act(
                    main,
                    |m, window, cx| {
                        m.toggle_menu(false, window, cx);
                        m.export_workflow_file(window, cx)
                    },
                )))
                .children(delete),
        )
        .with_priority(2)
    });
    let backdrop = b.menu.then(|| {
        deferred(
            div()
                .id("wf-menu-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, {
                    let close = main.clone();
                    move |_, window, cx| {
                        close
                            .update(cx, |m, cx| m.toggle_menu(false, window, cx))
                            .ok();
                    }
                }),
        )
        .with_priority(1)
    });
    let menu = div()
        .relative()
        .flex_none()
        .child(
            crate::panels::tip(
                tagged("wf-menu".to_string(), "More workflow actions"),
                "More actions",
            )
            .child("⋯")
            .on_click(act(main, move |m, window, cx| {
                m.toggle_menu(!open, window, cx)
            })),
        )
        .children(menu_list);
    let head = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(back_button)
        .child(editable(main, b, EditField::Name, wf, cx))
        .children(
            wf.builtin
                .then(|| label("wf-builtin", "built-in".into()).text_color(muted_color)),
        )
        .children(
            (!enabled).then(|| label("wf-disabled", "disabled".into()).text_color(muted_color)),
        )
        .child(editable(main, b, EditField::Description, wf, cx));
    let controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(line_input("wf-run-input", "Run input", &b.input).w(px(260.)))
        .child(
            // The web's `<PlayIcon /> Run`: the ported glyph, then the word
            // (the accessible label stays `▶ Run`).
            theme::button(
                tagged(
                    "wf-run".to_string(),
                    if busy { "running…" } else { "▶ Run" },
                ),
                false,
                !busy,
                cx,
            )
            .flex_none()
            .gap(px(4.))
            .child(crate::icons::Glyph::WfPlay.icon(14.4))
            .child(if busy { "running…" } else { "Run" })
            .on_click(act(main, |m, window, cx| m.run_builder(window, cx))),
        )
        .child(menu);
    let display = b.run();
    let tabs = Tab::ALL.iter().map(|&t| {
        let on = t == b.tab;
        let text = if on {
            format!("{} (selected)", t.label())
        } else {
            t.label().to_string()
        };
        tagged(format!("wf-tab-{}", t.slug()), text)
            .px_2()
            .h(px(26.))
            .flex()
            .items_center()
            .rounded(theme.radius)
            .border_1()
            .border_color(if on { accent } else { border })
            .when(on, |d| d.bg(hot))
            .hover(move |s| s.bg(hot))
            .on_click(act(main, move |m, window, cx| m.set_tab(t, window, cx)))
            .child(t.label())
    });
    // The web swaps the tab row and body for `← graph` and the history.
    let body: AnyElement = match b.tab {
        Tab::Canvas => canvas_slot(main, state, cx),
        Tab::Steps => run_steps(display, &view.edges, cx),
        Tab::Runs => recent_runs(main, b, cx),
        Tab::Log => log_panel(main, b, cx),
        Tab::History => div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                button("wf-history-back".to_string(), "← graph", false, true, cx)
                    .on_click(act(main, |m, window, cx| m.toggle_wf_history(window, cx))),
            )
            .child(history_panel(main, b, cx))
            .into_any_element(),
    };
    let key_main = main.clone();
    group("wf-page", &wf.name)
        .track_focus(&b.focus)
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                key_main
                    .update(cx, |m, cx| {
                        if m.workflows.builder.as_ref().is_some_and(|b| b.menu) {
                            m.toggle_menu(false, window, cx);
                            cx.stop_propagation();
                        }
                    })
                    .ok();
            }
        })
        .flex()
        .flex_col()
        .gap_2()
        .child(head)
        .child(controls)
        .children(backdrop)
        .children(
            b.unavailable
                .clone()
                .map(|e| error_label("wf-run-unavailable", e, cx)),
        )
        .children(
            b.error
                .clone()
                .or_else(|| b.read_error.clone())
                .map(|e| error_label("wf-error", e, cx)),
        )
        .children(b.export.as_ref().map(|r| {
            match r {
                Ok(done) => label("wf-export-status", done.clone())
                    .text_color(muted_color)
                    .into_any_element(),
                Err(e) => error_label("wf-export-error", e.clone(), cx).into_any_element(),
            }
        }))
        .children(display.map(|r| {
            let (state_word, summary) = (r.status.as_str().to_string(), run_summary(r));
            div()
                .flex()
                .gap_2()
                .child(
                    label("wf-run-state", state_word)
                        .when(r.status == WorkflowRunStatus::Failed, |d| {
                            d.text_color(theme.danger)
                        }),
                )
                .child(label("wf-run-summary", summary).text_color(muted_color))
        }))
        .children((!history_open).then(|| div().flex().flex_wrap().gap_1().children(tabs)))
        .child(body)
        .into_any_element()
}

/// One `⋯` menu row; `on` marks it selected.
fn menu_item(id: &str, text: &str, on: bool, cx: &App) -> gpui::Stateful<Div> {
    let aria = if on {
        format!("{text} (selected)")
    } else {
        text.to_string()
    };
    theme::button(tagged(id.to_string(), aria), on, true, cx)
        .w_full()
        .justify_start()
        .child(text.to_string())
}

/// The header's name or description: the web's `InlineEdit`. A built-in is a
/// plain label; otherwise a click opens the box (`<id>-input`) with `-save` and
/// `-cancel`; Enter (name) saves, Escape cancels, and a failed save stays
/// under it.
fn editable(
    main: &WeakEntity<Main>,
    b: &Builder,
    field: EditField,
    wf: &Workflow,
    cx: &App,
) -> AnyElement {
    let muted_color = cx.theme().muted_foreground;
    let (id, aria) = match field {
        EditField::Name => ("wf-name", "Workflow name"),
        EditField::Description => ("wf-description", "Workflow description"),
    };
    if let Some(edit) = b.edit.as_ref().filter(|e| e.field == field) {
        let input_id = format!("{id}-input");
        let boxed: AnyElement = match (&edit.line, &edit.area) {
            (Some(l), _) => Input::new(l)
                .accessibility_id(input_id.clone())
                .aria_label(aria)
                .into_any_element(),
            (_, Some(a)) => Textarea::new(a)
                .accessibility_id(input_id.clone())
                .aria_label(aria)
                .into_any_element(),
            _ => div().into_any_element(),
        };
        let cancel = main.clone();
        return div()
            .key_context("WorkflowAdd")
            .capture_action(move |_: &Escape, _, cx| {
                cancel.update(cx, |m, cx| m.cancel_edit(cx)).ok();
                cx.stop_propagation();
            })
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .debug_selector(move || input_id)
                    .min_w(px(260.))
                    .child(boxed),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        button(format!("{id}-save"), "save", false, !edit.saving, cx)
                            .on_click(act(main, |m, window, cx| m.save_edit(window, cx))),
                    )
                    .child(
                        button(format!("{id}-cancel"), "cancel", false, !edit.saving, cx)
                            .on_click(act(main, |m, _, cx| m.cancel_edit(cx))),
                    ),
            )
            .children(
                edit.error
                    .clone()
                    .map(|e| error_label(&format!("{id}-error"), e, cx)),
            )
            .into_any_element();
    }
    let text = match field {
        EditField::Name => wf.name.clone(),
        EditField::Description => wf.description.clone().unwrap_or_default(),
    };
    let shown = match field {
        _ if wf.builtin => text.clone(),
        EditField::Description if text.is_empty() => "no description — click to add".to_string(),
        _ => text.clone(),
    };
    if shown.is_empty() {
        return div().into_any_element();
    }
    let el = label(id, shown).when(field == EditField::Name, |d| d.text_lg());
    if wf.builtin {
        return el
            .when(field == EditField::Description, |d| {
                d.text_color(muted_color)
            })
            .into_any_element();
    }
    crate::panels::tip(el, "click to edit")
        .when(field == EditField::Description, |d| {
            d.text_color(muted_color)
        })
        .on_click(act(main, move |m, window, cx| {
            m.begin_edit(field, window, cx)
        }))
        .into_any_element()
}

/// The canvas tab's body (`workflow_canvas.rs`).
pub fn canvas_slot(main: &WeakEntity<Main>, state: &Main, cx: &App) -> AnyElement {
    crate::workflow_canvas::render(main, state, cx)
}

/// One run, step by step: status, timing and what each node produced or why
/// it failed (`RunSteps`).
fn run_steps(run: Option<&WorkflowRun>, edges: &[WorkflowEdge], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (border, muted_color, danger) = (theme.border, theme.muted_foreground, theme.danger);
    let Some(run) = run else {
        return label("wf-steps-empty", "Run it to see each step here.".into())
            .text_color(muted_color)
            .into_any_element();
    };
    let handled = handled_failures(Some(run), edges);
    let steps = run.steps.iter().map(|s| {
        let base = format!("wf-step-{}", s.node_id);
        let word = if handled.contains(&s.node_id) {
            format!("{} · handled", s.status.as_str())
        } else {
            s.status.as_str().to_string()
        };
        group(&base, &s.title)
            .p_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(label(&format!("{base}-status"), word).when(
                        s.status == WorkflowStepStatus::Failed && !handled.contains(&s.node_id),
                        |d| d.text_color(danger),
                    ))
                    .child(label(&format!("{base}-title"), s.title.clone()))
                    .child(
                        label(
                            &format!("{base}-duration"),
                            format!(
                                "{} · {}",
                                s.kind.as_str(),
                                format_step_duration(s.duration_ms)
                            ),
                        )
                        .text_color(muted_color),
                    ),
            )
            .children(
                s.error
                    .clone()
                    .filter(|e| !e.is_empty())
                    .map(|e| error_label(&format!("{base}-error"), e, cx)),
            )
            .children(
                (!s.output.is_empty()).then(|| label(&format!("{base}-output"), s.output.clone())),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            label(
                "wf-run-header",
                format!(
                    "run #{} · {} · {}",
                    run.id,
                    run.trigger.as_str(),
                    run_summary(run)
                ),
            )
            .text_color(if run.status == WorkflowRunStatus::Failed {
                danger
            } else {
                muted_color
            }),
        )
        .children((!run.input.is_empty()).then(|| {
            label("wf-run-input-echo", format!("input: {}", run.input)).text_color(muted_color)
        }))
        .children(steps)
        .into_any_element()
}

/// The run list; a click opens one in the Last run tab (`RecentRuns`).
fn recent_runs(main: &WeakEntity<Main>, b: &Builder, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (danger, muted_color) = (theme.danger, theme.muted_foreground);
    let now = now_secs();
    if b.runs.is_empty() {
        return label("wf-runs-empty", "No runs yet.".into())
            .text_color(muted_color)
            .into_any_element();
    }
    let shown = b.run().map(|r| r.id);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(b.runs.iter().map(|r| {
            let rid = r.id;
            let text = format!(
                "#{rid} {} {} · {}",
                run_summary(r),
                r.trigger.as_str(),
                time_ago(&r.started_at, now)
            );
            button(
                format!("wf-run-row-{rid}"),
                &text,
                shown == Some(rid),
                true,
                cx,
            )
            .when(r.status == WorkflowRunStatus::Failed, |d| {
                d.text_color(danger)
            })
            .on_click(act(main, move |m, _, cx| {
                if let Some(b) = m.workflows.builder.as_mut() {
                    b.shown = Some(rid);
                    b.tab = Tab::Steps;
                }
                cx.notify();
            }))
        }))
        .into_any_element()
}

/// What `output` nodes with `target: log` have written (`LogPanel`).
fn log_panel(main: &WeakEntity<Main>, b: &Builder, cx: &App) -> AnyElement {
    let muted_color = cx.theme().muted_foreground;
    let now_clock =
        |stamp: &str| parse_stamp(stamp).map_or_else(|| stamp.to_string(), format_clock);
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(line_input("wf-log-name", "Log name", &b.log_name).w(px(260.)))
                .child(
                    switch("wf-log-every", "every workflow", b.log_every, cx).on_click(act(
                        main,
                        |m, window, cx| {
                            if let Some(b) = m.workflows.builder.as_mut() {
                                b.log_every = !b.log_every;
                            }
                            m.load_workflows(window, cx);
                            cx.notify();
                        },
                    )),
                ),
        )
        .children(
            b.log_error
                .clone()
                .map(|e| error_label("wf-log-error", e, cx)),
        )
        .child(if b.log.is_empty() && b.log_error.is_none() {
            label("wf-log-empty", "Nothing logged.".into())
                .text_color(muted_color)
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(b.log.iter().map(|l| {
                    label(
                        &format!("wf-log-row-{}", l.id),
                        format!("{} · {} · {}", now_clock(&l.created_at), l.log, l.text),
                    )
                }))
                .into_any_element()
        })
        .into_any_element()
}

/// `import…` (`WorkflowImportControl`): `project` binds the import to a
/// project list's project.
fn import_button(
    main: &WeakEntity<Main>,
    w: &Workflows,
    project: Option<i64>,
    cx: &App,
) -> gpui::Stateful<Div> {
    let busy = w.import.busy;
    button(
        "wf-import".to_string(),
        if busy { "importing…" } else { "import…" },
        false,
        !busy,
        cx,
    )
    .on_click(act(main, move |m, window, cx| {
        m.import_workflow_file(project, window, cx)
    }))
}

/// The import's error line or result panel: what was created, what it names
/// that this instance lacks, until dismissed.
fn import_panel(main: &WeakEntity<Main>, w: &Workflows, cx: &App) -> Option<AnyElement> {
    let imp = &w.import;
    if let Some(e) = &imp.error {
        return Some(error_label("wf-import-error", e.clone(), cx).into_any_element());
    }
    let r = imp.result.as_ref()?;
    let theme = cx.theme();
    let muted_color = theme.muted_foreground;
    let open = route::workflow_route(r.workflow.project_id, r.workflow.id);
    let missing = missing_lines(r);
    Some(
        group("wf-import-panel", "Import result")
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(label("wf-import-headline", import_headline(r)))
                    .child(
                        button("wf-import-open".to_string(), "open", false, true, cx).on_click(
                            act(main, move |m, window, cx| m.open(open.clone(), window, cx)),
                        ),
                    )
                    .child(
                        button("wf-import-dismiss".to_string(), "dismiss", false, true, cx)
                            .on_click(act(main, |m, _, cx| {
                                m.workflows.import.result = None;
                                cx.notify();
                            })),
                    ),
            )
            .children(r.warnings.iter().enumerate().map(|(i, text)| {
                label(&format!("wf-import-warning-{i}"), text.clone()).text_color(muted_color)
            }))
            .child(if missing.is_empty() {
                label("wf-import-none-missing", "No missing references.".into())
                    .text_color(muted_color)
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        label(
                            "wf-import-missing-head",
                            "Missing here — fix these before enabling:".into(),
                        )
                        .text_color(muted_color),
                    )
                    .children(missing.into_iter().enumerate().map(|(i, l)| {
                        label(&format!("wf-import-missing-{i}"), l).text_color(muted_color)
                    }))
                    .into_any_element()
            })
            .into_any_element(),
    )
}

/// A workflow's version history (`WorkflowHistory`): the revisions down the
/// left, newest first, and beside them the picked one's diff against the
/// previous revision (or the chosen one) or its whole graph as text.
fn history_panel(main: &WeakEntity<Main>, b: &Builder, cx: &App) -> AnyElement {
    let h = &b.history;
    let muted_color = cx.theme().muted_foreground;
    let entries = match &h.entries {
        None => return muted("Loading…", cx).into_any_element(),
        Some(Err(e)) => return error_label("wf-history-error", e.clone(), cx).into_any_element(),
        Some(Ok(e)) if e.is_empty() => {
            return label("wf-history-empty", "No history yet.".into())
                .text_color(muted_color)
                .into_any_element();
        }
        Some(Ok(e)) => e,
    };
    let now = now_secs();
    let index = h
        .selected
        .and_then(|rev| entries.iter().position(|e| e.revision.rev == rev))
        .unwrap_or(0);
    let entry = &entries[index];
    let rev = entry.revision.rev;
    let latest = index == 0;
    // What the shown revision is diffed against: the chosen one, else the
    // previous (older) revision, else nothing (the oldest).
    let other = entries
        .iter()
        .find(|e| Some(e.revision.rev) == h.compare && e.revision.rev != rev)
        .or_else(|| entries.get(index + 1))
        .map(|e| &e.revision);
    // `-` is always the older of the two, `+` the newer.
    let pair = other.map(|o| {
        if o.rev > rev {
            (&entry.revision, o)
        } else {
            (o, &entry.revision)
        }
    });
    let diff = pair.map(|(older, newer)| diff_revisions(&older.snapshot, &newer.snapshot));

    let list = entries.iter().map(|e| {
        let r = e.revision.rev;
        button(
            format!("wf-history-rev-{r}"),
            &revision_line(e, now),
            r == rev,
            true,
            cx,
        )
        .on_click(act(main, move |m, _, cx| m.pick_revision(r, cx)))
    });
    let mode = |id: &str, text: &str, on: bool, full: bool| {
        button(id.to_string(), text, on, true, cx).on_click(act(main, move |m, _, cx| {
            if let Some(b) = m.workflows.builder.as_mut() {
                b.history.full = full;
                cx.notify();
            }
        }))
    };
    let compare = |id: String, text: &str, on: bool, with: Option<i64>| {
        button(id, text, on, true, cx).on_click(act(main, move |m, _, cx| {
            if let Some(b) = m.workflows.builder.as_mut() {
                b.history.compare = with;
                cx.notify();
            }
        }))
    };
    let readonly = b.read_only();
    let can_restore = !latest && !h.restoring && !readonly;
    let restore: AnyElement = if h.confirming {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(muted(
                format!("Restore #{rev}? Creates a new revision; nothing is deleted."),
                cx,
            ))
            .child(
                button(
                    "wf-history-confirm".to_string(),
                    if h.restoring {
                        "restoring…"
                    } else {
                        "confirm"
                    },
                    false,
                    !h.restoring,
                    cx,
                )
                .on_click(act(main, |m, window, cx| m.restore_revision(window, cx))),
            )
            .child(
                button(
                    "wf-history-cancel".to_string(),
                    "cancel",
                    false,
                    !h.restoring,
                    cx,
                )
                .on_click(act(main, |m, _, cx| {
                    if let Some(b) = m.workflows.builder.as_mut()
                        && !b.history.restoring
                    {
                        b.history.confirming = false;
                        cx.notify();
                    }
                })),
            )
            .into_any_element()
    } else {
        button(
            "wf-history-restore".to_string(),
            "restore",
            false,
            can_restore,
            cx,
        )
        .on_click(act(main, move |m, _, cx| {
            if can_restore && let Some(b) = m.workflows.builder.as_mut() {
                b.history.confirming = true;
                cx.notify();
            }
        }))
        .into_any_element()
    };
    let body: AnyElement = match (&diff, h.full) {
        (Some(d), false) if !is_unchanged(d) => diff_block("wf-history-body", d, cx),
        (Some(_), false) => label("wf-history-unchanged", "No differences.".into())
            .text_color(muted_color)
            .into_any_element(),
        _ => text_block(
            "wf-history-body",
            &snapshot_lines(&entry.revision.snapshot).join("\n"),
            cx,
        ),
    };
    div()
        .flex()
        .gap_3()
        .items_start()
        .child(
            div()
                .w(px(340.))
                .flex_none()
                .flex()
                .flex_col()
                .gap_1()
                .children(list),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(mode("wf-history-diff", "diff", !h.full, false))
                        .child(mode("wf-history-full", "full", h.full, true))
                        .child(muted("compare with…", cx))
                        .child(compare(
                            "wf-history-compare-previous".into(),
                            "previous",
                            h.compare.is_none(),
                            None,
                        ))
                        .children(entries.iter().filter(|e| e.revision.rev != rev).map(|e| {
                            let r = e.revision.rev;
                            compare(
                                format!("wf-history-compare-{r}"),
                                &format!("#{r}"),
                                h.compare == Some(r),
                                Some(r),
                            )
                        }))
                        .child(restore),
                )
                .children(
                    h.note
                        .clone()
                        .map(|n| label("wf-history-note", n).text_color(muted_color)),
                )
                .children(
                    h.error
                        .clone()
                        .map(|e| error_label("wf-history-error", e, cx)),
                )
                .children((!h.full).then_some(pair).flatten().map(|(older, newer)| {
                    label(
                        "wf-history-versus",
                        format!("#{} vs #{} (- older, + newer)", newer.rev, older.rev),
                    )
                    .text_color(muted_color)
                }))
                .children((diff.is_none() && !h.full).then(|| {
                    label("wf-history-initial", "Initial revision".into()).text_color(muted_color)
                }))
                .child(body),
        )
        .into_any_element()
}

/// A scrolling monospace text block whose accessibility label is its text.
fn text_block(id: &str, text: &str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    group(id, text)
        .max_h(px(360.))
        .overflow_y_scroll()
        .p_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .font_family(theme.mono_font_family.clone())
        .text_sm()
        .flex()
        .flex_col()
        .children(text.lines().map(|l| div().child(l.to_string())))
        .into_any_element()
}

/// A line diff, `-` red and `+` green, labelled with its own text.
fn diff_block(id: &str, diff: &[LibraryDiffLine], cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (red, green) = {
        let p = theme::palette(cx);
        (p.red, p.green)
    };
    let mark = |l: &LibraryDiffLine| match l.kind {
        LibraryDiffKind::MesaOnly => "-",
        LibraryDiffKind::DiskOnly => "+",
        LibraryDiffKind::Context => " ",
    };
    let lines: Vec<String> = diff
        .iter()
        .map(|l| format!("{} {}", mark(l), l.text))
        .collect();
    group(id, &lines.join("\n"))
        .max_h(px(360.))
        .overflow_y_scroll()
        .p_1()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .font_family(theme.mono_font_family.clone())
        .text_sm()
        .flex()
        .flex_col()
        .children(diff.iter().zip(lines).map(|(l, text)| {
            let line = div().child(text);
            match l.kind {
                LibraryDiffKind::MesaOnly => line.text_color(red).bg(red.opacity(0.1)),
                LibraryDiffKind::DiskOnly => line.text_color(green).bg(green.opacity(0.1)),
                LibraryDiffKind::Context => line,
            }
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::{WorkflowNodeKind, WorkflowStep};

    // 2026-01-01 12:00:00 UTC.
    const NOW: i64 = 1_767_268_800;

    fn wf(f: impl FnOnce(&mut Workflow)) -> Workflow {
        let mut w = Workflow {
            id: 7,
            project_id: Some(3),
            name: "w".into(),
            description: None,
            trigger: Some(WorkflowTrigger::Manual),
            trigger_phrase: None,
            trigger_events: vec![],
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: "2026-01-01 00:00:00".into(),
            last_run_at: None,
            last_run_status: None,
            last_failure_at: None,
            next_run_at: None,
            enabled: true,
            types: vec![],
            builtin: false,
            builtin_updated: false,
        };
        f(&mut w);
        w
    }

    fn step(node_id: i64, status: WorkflowStepStatus) -> WorkflowStep {
        WorkflowStep {
            node_id,
            title: format!("n{node_id}"),
            kind: WorkflowNodeKind::Cli,
            status,
            output: String::new(),
            error: None,
            duration_ms: 5,
            started_at: None,
            log: None,
        }
    }

    fn run(steps: Vec<WorkflowStep>, f: impl FnOnce(&mut WorkflowRun)) -> WorkflowRun {
        let mut r = WorkflowRun {
            id: 1,
            workflow_id: 1,
            trigger: WorkflowTrigger::Manual,
            input: String::new(),
            status: WorkflowRunStatus::Succeeded,
            steps,
            error: None,
            started_at: String::new(),
            finished_at: None,
        };
        f(&mut r);
        r
    }

    fn edge(from: i64, branch: Option<&str>, kind: WorkflowEdgeKind) -> WorkflowEdge {
        serde_json::from_value(json!({
            "id": 1, "workflow_id": 1, "from_node": from, "to_node": 99,
            "branch": branch, "from_pin": null, "to_pin": null,
            "kind": kind.as_str(),
        }))
        .unwrap()
    }

    #[test]
    fn on_off_names_the_toggle_action() {
        assert_eq!(state_label(&wf(|_| {})), "on");
        assert_eq!(state_label(&wf(|w| w.enabled = false)), "off");
        assert_eq!(toggle_label(&wf(|_| {})), "turn off");
        assert_eq!(toggle_label(&wf(|w| w.enabled = false)), "turn on");
        let off_time = wf(|w| {
            w.trigger = Some(WorkflowTrigger::Time);
            w.enabled = false;
        });
        assert_eq!(next_run_label(&off_time, NOW), "—");
    }

    #[test]
    fn only_an_enabled_time_trigger_is_scheduled() {
        let t = |trigger, enabled| {
            is_scheduled(&wf(|w| {
                w.trigger = trigger;
                w.enabled = enabled;
            }))
        };
        assert!(t(Some(WorkflowTrigger::Time), true));
        assert!(!t(Some(WorkflowTrigger::Time), false));
        assert!(!t(Some(WorkflowTrigger::Voice), true));
        assert!(!t(None, true));
    }

    #[test]
    fn the_project_is_named_or_a_dash_for_a_global_workflow() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = naru::core::Store::open(&tmp.path().join("naru.db")).unwrap();
        let p = store
            .create_project("Alpha", None, None, None, None)
            .unwrap();
        let projects = [p.clone()];
        assert_eq!(
            project_label(&wf(|w| w.project_id = Some(p.id)), &projects),
            "Alpha"
        );
        assert_eq!(project_label(&wf(|w| w.project_id = None), &projects), "—");
        assert_eq!(
            project_label(&wf(|w| w.project_id = Some(99)), &projects),
            "project 99"
        );
    }

    #[test]
    fn an_age_floors_and_a_future_stamp_is_just_now() {
        assert_eq!(time_ago("2026-01-01 11:59:30", NOW), "just now");
        assert_eq!(time_ago("2026-01-01 12:00:30", NOW), "just now");
        assert_eq!(time_ago("2026-01-01 11:55:00", NOW), "5m ago");
        assert_eq!(time_ago("2026-01-01 09:00:00", NOW), "3h ago");
        assert_eq!(time_ago("2025-12-30 12:00:00", NOW), "2d ago");
        assert_eq!(time_ago("not a stamp", NOW), "not a stamp");
    }

    #[test]
    fn the_last_run_and_failure_are_labelled() {
        assert_eq!(last_run_label(&wf(|_| {}), NOW), "never");
        let failed = wf(|w| {
            w.last_run_at = Some("2026-01-01 11:55:00".into());
            w.last_run_status = Some(WorkflowRunStatus::Failed);
        });
        assert_eq!(last_run_label(&failed, NOW), "failed 5m ago");
        assert_eq!(last_failure_label(&wf(|_| {}), NOW), "—");
        let f = wf(|w| w.last_failure_at = Some("2026-01-01 09:00:00".into()));
        assert_eq!(last_failure_label(&f, NOW), "3h ago");
    }

    #[test]
    fn the_next_run_exists_for_a_scheduled_workflow_only() {
        let next = |trigger: Option<WorkflowTrigger>, at: Option<&str>| {
            next_run_label(
                &wf(|w| {
                    w.trigger = trigger;
                    w.next_run_at = at.map(String::from);
                }),
                NOW,
            )
        };
        let (manual, time) = (Some(WorkflowTrigger::Manual), Some(WorkflowTrigger::Time));
        assert_eq!(next(manual, None), "—");
        // A cron schedule node: no time trigger, but the server stamped a next run.
        assert_eq!(next(manual, Some("2026-01-01 13:00:00")), "in 1h");
        assert_eq!(next(time, None), "due");
        assert_eq!(next(time, Some("2026-01-01 11:00:00")), "due");
        assert_eq!(next(time, Some("2026-01-01 12:05:00")), "in 5m");
        assert_eq!(next(time, Some("2026-01-01 15:00:00")), "in 3h");
        assert_eq!(next(time, Some("2026-01-04 12:00:00")), "in 3d");
        // Minutes round up, as the web's `Math.ceil`.
        assert_eq!(next(time, Some("2026-01-01 12:00:01")), "in 1m");
    }

    #[test]
    fn a_name_is_trimmed_and_may_not_be_empty() {
        assert_eq!(
            valid_workflow_name("  Nightly  ").as_deref(),
            Some("Nightly")
        );
        assert_eq!(valid_workflow_name(""), None);
        assert_eq!(valid_workflow_name("   "), None);
    }

    #[test]
    fn each_recorded_step_maps_to_its_node() {
        let r = run(
            vec![
                step(1, WorkflowStepStatus::Ok),
                step(2, WorkflowStepStatus::Skipped),
                step(3, WorkflowStepStatus::Failed),
            ],
            |_| {},
        );
        let m = step_status_by_node(Some(&r));
        assert_eq!(m.get(&1), Some(&WorkflowStepStatus::Ok));
        assert_eq!(m.get(&2), Some(&WorkflowStepStatus::Skipped));
        assert_eq!(m.get(&3), Some(&WorkflowStepStatus::Failed));
        assert_eq!(m.get(&4), None);
        assert!(step_status_by_node(None).is_empty());
    }

    #[test]
    fn a_failed_step_with_a_wired_failure_exit_is_handled() {
        let r = run(
            vec![
                step(1, WorkflowStepStatus::Failed),
                step(2, WorkflowStepStatus::Ok),
                step(3, WorkflowStepStatus::Failed),
                step(4, WorkflowStepStatus::Ok),
            ],
            |_| {},
        );
        let edges = [
            edge(1, Some("failure"), WorkflowEdgeKind::Exec),
            edge(3, None, WorkflowEdgeKind::Exec),
            edge(3, Some("failure"), WorkflowEdgeKind::Data),
            edge(4, Some("failure"), WorkflowEdgeKind::Exec),
        ];
        assert_eq!(handled_failures(Some(&r), &edges), HashSet::from([1]));
        assert!(handled_failures(None, &edges).is_empty());
    }

    #[test]
    fn a_run_is_counted_and_summarised() {
        let r = run(
            vec![
                step(1, WorkflowStepStatus::Ok),
                step(2, WorkflowStepStatus::Failed),
                step(3, WorkflowStepStatus::Skipped),
            ],
            |r| {
                r.status = WorkflowRunStatus::Failed;
                r.error = Some("node \"b\" failed".into());
            },
        );
        assert_eq!(step_counts(&r), [0, 1, 1, 1]);
        assert_eq!(
            run_summary(&r),
            "failed · 1 ok, 1 skipped, 1 failed — node \"b\" failed"
        );
        let ok = run(vec![step(1, WorkflowStepStatus::Ok)], |_| {});
        assert_eq!(run_summary(&ok), "succeeded · 1 ok");
        let live = run(
            vec![
                step(1, WorkflowStepStatus::Ok),
                step(2, WorkflowStepStatus::Running),
            ],
            |r| r.status = WorkflowRunStatus::Running,
        );
        assert_eq!(step_counts(&live)[0], 1);
        assert_eq!(run_summary(&live), "running · 1 ok, 1 running");
    }

    #[test]
    fn a_duration_switches_to_seconds_at_one_second() {
        assert_eq!(format_step_duration(420), "420 ms");
        assert_eq!(format_step_duration(1234), "1.2 s");
    }

    #[test]
    fn the_trigger_says_what_starts_it() {
        let t = |trigger, phrase: Option<&str>, events: &[&str]| {
            trigger_label(&wf(|w| {
                w.trigger = trigger;
                w.trigger_phrase = phrase.map(String::from);
                w.trigger_events = events.iter().map(|e| e.to_string()).collect();
            }))
        };
        assert_eq!(t(None, None, &[]), "no trigger");
        assert_eq!(t(Some(WorkflowTrigger::Time), None, &[]), "time");
        assert_eq!(
            t(Some(WorkflowTrigger::Voice), Some("capture"), &[]),
            "voice · “capture”"
        );
        assert_eq!(
            t(Some(WorkflowTrigger::Ambient), None, &["idea", "wake"]),
            "ambient · idea, wake"
        );
        assert_eq!(t(Some(WorkflowTrigger::Ambient), None, &[]), "ambient");
    }

    #[test]
    fn the_live_run_is_the_newest_running_one_and_polling_follows_it() {
        let mk = |id, status| {
            run(vec![], |r| {
                r.id = id;
                r.status = status;
            })
        };
        let none = [
            mk(3, WorkflowRunStatus::Succeeded),
            mk(2, WorkflowRunStatus::Failed),
        ];
        assert_eq!(running_run_id(&[]), None);
        assert_eq!(running_run_id(&none), None);
        let two = [
            mk(4, WorkflowRunStatus::Running),
            mk(3, WorkflowRunStatus::Running),
        ];
        assert_eq!(running_run_id(&two), Some(4));
        assert_eq!(run_poll_ms(false, None), 5000);
        assert_eq!(run_poll_ms(true, None), 1000);
        assert_eq!(run_poll_ms(false, Some(7)), 1000);
    }

    #[test]
    fn the_shown_run_is_the_live_one_then_the_opened_one_then_the_newest() {
        let mk = |id, status| {
            run(vec![], |r| {
                r.id = id;
                r.status = status;
            })
        };
        let runs = [
            mk(3, WorkflowRunStatus::Succeeded),
            mk(2, WorkflowRunStatus::Failed),
        ];
        assert_eq!(display_run(&runs, None).map(|r| r.id), Some(3));
        assert_eq!(display_run(&runs, Some(2)).map(|r| r.id), Some(2));
        assert_eq!(display_run(&runs, Some(9)).map(|r| r.id), Some(3));
        let live = [
            mk(4, WorkflowRunStatus::Running),
            mk(3, WorkflowRunStatus::Succeeded),
        ];
        assert_eq!(display_run(&live, Some(3)).map(|r| r.id), Some(4));
        assert!(display_run(&[], None).is_none());
    }

    #[test]
    fn a_description_is_cut_to_its_first_line() {
        assert_eq!(first_line("one\ntwo"), "one");
        assert_eq!(first_line(""), "");
    }

    fn snap(description: Option<&str>, titles: &[&str]) -> WorkflowSnapshot {
        let nodes: Vec<_> = titles
            .iter()
            .enumerate()
            .map(|(i, t)| {
                json!({"id": i + 1, "kind": "cli", "title": t, "config": {}, "x": 0.0, "y": 0.0})
            })
            .collect();
        serde_json::from_value(json!({
            "name": "w", "description": description, "enabled": true,
            "types": [], "nodes": nodes, "edges": [],
        }))
        .unwrap()
    }

    fn rev(n: i64, snapshot: WorkflowSnapshot) -> WorkflowRevision {
        WorkflowRevision {
            id: n,
            workflow_id: 7,
            rev: n,
            author: "cli".into(),
            reason: "edit".into(),
            created_at: "2026-01-01 11:00:00".into(),
            snapshot,
        }
    }

    #[test]
    fn revision_entries_count_lines_against_the_older_revision() {
        // Newest first, as the store answers.
        let entries = revision_entries(&[
            rev(3, snap(Some("d"), &["a", "b"])),
            rev(2, snap(None, &["a", "b"])),
            rev(1, snap(None, &["a"])),
        ]);
        assert_eq!(entries.len(), 3);
        // 3 vs 2: the description line is new.
        assert_eq!((entries[0].added, entries[0].removed), (Some(1), Some(0)));
        // 2 vs 1: one node (two lines: header and config) is new.
        assert_eq!(entries[1].removed, Some(0));
        assert!(entries[1].added.unwrap() >= 1);
        // The oldest has nothing before it.
        assert_eq!((entries[2].added, entries[2].removed), (None, None));
        assert!(revision_entries(&[]).is_empty());
    }

    #[test]
    fn a_diff_is_unchanged_only_when_every_line_is_context() {
        let same = diff_revisions(&snap(None, &["a"]), &snap(None, &["a"]));
        assert!(is_unchanged(&same));
        let changed = diff_revisions(&snap(None, &["a"]), &snap(None, &["b"]));
        assert!(!is_unchanged(&changed));
        assert!(changed.iter().any(|l| l.kind == LibraryDiffKind::MesaOnly));
        assert!(changed.iter().any(|l| l.kind == LibraryDiffKind::DiskOnly));
    }

    #[test]
    fn a_history_row_reads_rev_reason_author_age_and_counts() {
        let e = RevisionEntry {
            revision: rev(4, snap(None, &[])),
            added: Some(2),
            removed: Some(1),
        };
        // The revision is an hour old at NOW.
        assert_eq!(revision_line(&e, NOW), "#4 edit · cli · 1h ago  +2 -1");
        let oldest = RevisionEntry {
            added: None,
            removed: None,
            ..e
        };
        assert_eq!(revision_line(&oldest, NOW), "#4 edit · cli · 1h ago");
    }

    #[test]
    fn an_export_file_must_be_a_json_object_with_the_right_format() {
        assert!(parse_export_file("nope").unwrap_err().contains("not JSON"));
        assert!(
            parse_export_file("[1]")
                .unwrap_err()
                .contains("expected a JSON object")
        );
        assert!(
            parse_export_file("{\"format\": \"other\"}")
                .unwrap_err()
                .contains("\"naru-workflow\"")
        );
        assert!(parse_export_file("{}").is_err());
        let doc = parse_export_file("{\"format\": \"naru-workflow\", \"x\": 1}").unwrap();
        assert_eq!(doc["x"], 1);
    }

    fn imported(renamed_from: Option<&str>) -> WorkflowImportResult {
        WorkflowImportResult {
            workflow: wf(|w| w.name = "Nightly".into()),
            nodes: vec![],
            edges: vec![],
            renamed_from: renamed_from.map(String::from),
            missing: vec![naru::core::WorkflowMissingRef {
                node_id: 2,
                node_title: "ask".into(),
                kind: WorkflowNodeKind::Agent,
                what: "agent".into(),
                reference: "ghost".into(),
            }],
            warnings: vec![],
        }
    }

    #[test]
    fn the_import_headline_names_the_workflow_and_a_rename() {
        assert_eq!(
            import_headline(&imported(None)),
            "Imported \"Nightly\" — disabled"
        );
        assert_eq!(
            import_headline(&imported(Some("Old"))),
            "Imported \"Nightly\" — disabled — renamed from \"Old\""
        );
    }

    #[test]
    fn a_missing_reference_is_one_line_and_none_is_empty() {
        assert_eq!(
            missing_lines(&imported(None)),
            vec!["ask (agent): agent \"ghost\" not found here".to_string()]
        );
        let mut none = imported(None);
        none.missing.clear();
        assert!(missing_lines(&none).is_empty());
    }
}
